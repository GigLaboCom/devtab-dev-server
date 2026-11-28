//! The helper as an application: started by Launch Services inside `DevTab.Dev Open.app` or `DevTab.Dev Link.app`
//! (`LSUIElement`: no window, no Dock icon), it receives the "open documents" and "get URL" Apple events through
//! `AppKit` (`application:openURLs:`), hands each file — or, in the bundle of links, each link of the companion's
//! scheme — to the supervisor and, once the supervisor accepted an opening, yields its activation to the browser the
//! supervisor names (`yieldActivationToApplicationWithBundleIdentifier:`, macOS 14 and later; earlier systems let
//! the browser come forward by itself). Each bundle takes only its own entry: the bundle of "Open With" ignores
//! links, the bundle of links ignores files. A file or link opened while it runs arrives as another event and is
//! handled the same way; it quits after two seconds without an event.
//!
//! The one module of the helper with `unsafe`: defining the delegate class and the delayed call to quit.

#![allow(unsafe_code)]

use crate::args::BundleEntry;
use crate::send::What;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{
    NSArray, NSNotification, NSObject, NSObjectNSDelayedPerforming, NSString, NSURL,
};
use std::cell::Cell;
use std::process::ExitCode;
use std::time::Instant;

/// It quits after this long without an event.
const IDLE_S: f64 = 2.0;

struct Ivars {
    last: Cell<Instant>,
    entry: BundleEntry,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements, and `Delegate` does not implement `Drop`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "DevTabOpenDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    impl Delegate {
        // SAFETY: the signature matches the selector, called by `performSelector:withObject:afterDelay:` with nil.
        #[unsafe(method(quitIfIdle:))]
        fn quit_if_idle(&self, _argument: Option<&AnyObject>) {
            if self.ivars().last.get().elapsed().as_secs_f64() + 0.05 >= IDLE_S {
                NSApplication::sharedApplication(self.mtm()).terminate(None);
            }
        }
    }

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: `NSApplicationDelegate` has no safety requirements; the signatures match the protocol's methods.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            self.touch();
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, application: &NSApplication, urls: &NSArray<NSURL>) {
            for url in urls {
                match self.ivars().entry {
                    BundleEntry::OpenWith if url.isFileURL() => {
                        if let Some(path) = url.path() {
                            open_one(application, What::File(&path.to_string()));
                        }
                    }
                    BundleEntry::Link if !url.isFileURL() => {
                        let ours = url.scheme().is_some_and(|s| {
                            s.to_string()
                                .eq_ignore_ascii_case(devtab_companion_api::open::LINK_SCHEME)
                        });
                        if let (true, Some(link)) = (ours, url.absoluteString()) {
                            open_one(application, What::Link(&link.to_string()));
                        }
                    }
                    _ => {}
                }
            }
            self.touch();
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, entry: BundleEntry) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            last: Cell::new(Instant::now()),
            entry,
        });
        // SAFETY: `init` of `NSObject` has this signature.
        unsafe { msg_send![super(this), init] }
    }

    /// Notes an event and asks to be called again once it may have been idle long enough.
    fn touch(&self) {
        self.ivars().last.set(Instant::now());
        // SAFETY: `quitIfIdle:` is a method of this class taking one object argument; nil is passed.
        unsafe { self.performSelector_withObject_afterDelay(sel!(quitIfIdle:), None, IDLE_S) };
    }
}

/// Hands one file or link to the supervisor and yields activation to the browser it names. Nothing is shown: what
/// went wrong goes to the standard error, which the system keeps in its log.
fn open_one(application: &NSApplication, what: What<'_>) {
    let Some(layout) = crate::layout() else {
        eprintln!("devtab-open: HOME is not set");
        return;
    };
    let checked = match what {
        What::File(path) => devtab_companion_api::open::check_path(path),
        What::Link(link) => devtab_companion_api::open::parse_link(link).map(|_| ()),
    };
    if let Err(message) = checked {
        eprintln!("devtab-open: {message}");
        return;
    }
    let outcome = crate::send::open(&layout, what, &mut |activate| {
        if let Some(bundle) = activate {
            yield_to(application, bundle);
        }
    });
    if let Err(failure) = outcome {
        eprintln!("devtab-open: {}", failure.message);
    }
}

/// Lets the browser make itself active (cooperative activation, macOS 14 and later): the helper the person just
/// started is the active application, and only it can hand that on.
fn yield_to(application: &NSApplication, bundle: &str) {
    if application.respondsToSelector(sel!(yieldActivationToApplicationWithBundleIdentifier:)) {
        application.yieldActivationToApplicationWithBundleIdentifier(&NSString::from_str(bundle));
    }
}

/// Runs the application of one bundle's entry until it has been idle for [`IDLE_S`].
pub fn run(entry: BundleEntry) -> ExitCode {
    let Some(mtm) = MainThreadMarker::new() else {
        return ExitCode::from(1);
    };
    let application = NSApplication::sharedApplication(mtm);
    let delegate = Delegate::new(mtm, entry);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
    ExitCode::SUCCESS
}
