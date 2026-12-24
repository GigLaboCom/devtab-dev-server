//! The menu bar program's Cocoa module on macOS: what both implementations use — the system's notifications, the
//! about panel, the logs folder in Finder — and the **alternative implementation** (feature `appkit`, D57), kept as
//! it was before the GPUI one became the default: the program on Cocoa's own event loop, with no window and no
//! shortcut. Build it with `cargo build -p devtab-menubar --no-default-features --features appkit`.
//!
//! The alternative: an application without a window (`LSUIElement` in its bundle; `Accessory` when run bare, for
//! development), whose status item is the template image of `packaging/icons/` — painted by the system
//! for the light and the dark menu bar, dimmed (`appearsDisabled`) while the supervisor does not answer — and whose
//! menu `model::shown` words. Every half second the main thread looks at what the worker found ([`Shared`]): it
//! rebuilds the menu when that changed, posts the notifications waiting, and ends after Quit.
//!
//! Notifications go through `UNUserNotificationCenter`, which shows them under the bundle's name and icon. It works
//! only inside the application bundle (`DevTab.Dev Companion.app`): run bare, the program prints them on its standard
//! error instead. Authorization is asked once, when the program starts; the person answers in the system's prompt
//! and may change it in System Settings → Notifications. When the system does not know the bundle, the centre raises
//! an exception: it is caught, and the program goes on without notifications.
//!
//! A terminal's notification carries the id of the companion's in its `userInfo` (`{"notice": "n_…"}`), so a click
//! on one posted before the program restarted still names it; the delegate of the notification centre (`Clicks`)
//! sends the worker `Job::Reveal` with it.
//!
//! The one module of the program with `unsafe`: defining the delegate classes, the delayed call of the next look,
//! reading an `NSError` the system hands to a block, and the framework's constant for a click on a notification.

#![allow(unsafe_code)]

use crate::worker::Job;
use block2::RcBlock;
use devtab_companion_api::admin::Notice;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSModalResponse, NSModalResponseOK, NSOpenPanel,
    NSRunningApplication, NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::{NSBundle, NSDictionary, NSError, NSObject, NSString, NSURL, ns_string};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationDefaultActionIdentifier,
    UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::cell::Cell;
use std::path::Path;
use std::sync::mpsc::Sender;

#[cfg(feature = "appkit")]
pub use alternative::run;

/// The alternative implementation (feature `appkit`): the menu on Cocoa's own loop.
#[cfg(feature = "appkit")]
mod alternative {
    use super::{Notifier, about, now_ms, open_folder, open_url};
    use crate::model::{self, Action, Shown};
    use crate::worker::{self, Job, Shared};
    use crate::{TEMPLATE, TEMPLATE_SIDE};
    use devtab_companion_api::admin::Notice;
    use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate};
    use objc2_foundation::{NSNotification, NSObject, NSObjectNSDelayedPerforming};
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    /// How often the main thread looks at what the worker found.
    const LOOK_S: f64 = 0.5;

    struct Ivars {
        shared: Arc<Mutex<Shared>>,
        jobs: Sender<Job>,
        tray: RefCell<Option<TrayIcon>>,
        shown: RefCell<Option<Shown>>,
        notifier: RefCell<Option<Notifier>>,
    }

    define_class!(
        // SAFETY: `NSObject` has no subclassing requirements, and `Delegate` does not implement `Drop`.
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[name = "DevTabMenuBarDelegate"]
        #[ivars = Ivars]
        struct Delegate;

        impl Delegate {
            // SAFETY: the signature matches the selector, called by `performSelector:withObject:afterDelay:` with nil.
            #[unsafe(method(look:))]
            fn look_selector(&self, _argument: Option<&AnyObject>) {
                self.look();
                self.again();
            }
        }

        // SAFETY: `NSObjectProtocol` has no safety requirements.
        unsafe impl NSObjectProtocol for Delegate {}

        // SAFETY: `NSApplicationDelegate` has no safety requirements; the signature matches the protocol's method.
        unsafe impl NSApplicationDelegate for Delegate {
            #[unsafe(method(applicationDidFinishLaunching:))]
            fn did_finish_launching(&self, _notification: &NSNotification) {
                *self.ivars().notifier.borrow_mut() = Notifier::new(self.ivars().jobs.clone());
                self.look();
                self.again();
            }
        }
    );

    impl Delegate {
        fn new(
            mtm: MainThreadMarker,
            shared: Arc<Mutex<Shared>>,
            jobs: Sender<Job>,
        ) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars {
                shared,
                jobs,
                tray: RefCell::new(None),
                shown: RefCell::new(None),
                notifier: RefCell::new(None),
            });
            // SAFETY: `init` of `NSObject` has this signature.
            unsafe { msg_send![super(this), init] }
        }

        /// Asks to be called again in [`LOOK_S`].
        fn again(&self) {
            // SAFETY: `look:` is a method of this class taking one object argument; nil is passed.
            unsafe { self.performSelector_withObject_afterDelay(sel!(look:), None, LOOK_S) };
        }

        /// Looks at what the worker found: ends after Quit, posts the notifications waiting, redraws the menu when it
        /// changed.
        fn look(&self) {
            let (link, notices, quit) = {
                let mut shared = worker::lock(&self.ivars().shared);
                (
                    shared.link.clone(),
                    std::mem::take(&mut shared.notices),
                    shared.quit,
                )
            };
            if quit {
                NSApplication::sharedApplication(self.mtm()).terminate(None);
                return;
            }
            for notice in &notices {
                match self.ivars().notifier.borrow().as_ref() {
                    Some(n) => n.post(notice),
                    // A terminal's notification without its words: they may be a program's own.
                    None if notice.reveal.is_some() => crate::say!(
                        "devtab-menubar: a terminal's notification (not shown outside the application bundle)"
                    ),
                    None => crate::say!(
                        "devtab-menubar: a notification (not shown outside the application bundle): {}: {}",
                        notice.title,
                        notice.body
                    ),
                }
            }
            let shown = model::shown(&link, now_ms(), false);
            if self.ivars().shown.borrow().as_ref() == Some(&shown) {
                return;
            }
            self.draw(&shown);
            *self.ivars().shown.borrow_mut() = Some(shown);
        }

        /// Puts the menu, the tooltip and the icon's look in the menu bar (the status item is made the first time).
        fn draw(&self, shown: &Shown) {
            let menu = menu(shown);
            let mut tray = self.ivars().tray.borrow_mut();
            if let Some(tray) = tray.as_ref() {
                tray.set_menu(Some(Box::new(menu)));
                let _ = tray.set_tooltip(Some(&shown.tooltip));
            } else {
                let icon = match Icon::from_rgba(TEMPLATE.to_vec(), TEMPLATE_SIDE, TEMPLATE_SIDE) {
                    Ok(icon) => icon,
                    Err(e) => {
                        crate::say!("devtab-menubar: the menu bar's image cannot be used: {e}");
                        return;
                    }
                };
                match TrayIconBuilder::new()
                    .with_id("dev.devtab.menubar")
                    .with_icon_templated(icon)
                    .with_tooltip(&shown.tooltip)
                    .with_menu(Box::new(menu))
                    .build()
                {
                    Ok(t) => *tray = Some(t),
                    Err(e) => {
                        crate::say!("devtab-menubar: the status item cannot be made: {e}");
                        return;
                    }
                }
            }
            // Dimmed while the supervisor does not answer: the same template, as the system draws a disabled one.
            if let Some(button) = tray
                .as_ref()
                .and_then(TrayIcon::ns_status_item)
                .and_then(|item| item.button(self.mtm()))
            {
                button.setAppearsDisabled(!shown.connected);
            }
        }
    }

    /// The menu: the lines of state greyed, then the choices.
    fn menu(shown: &Shown) -> Menu {
        let menu = Menu::new();
        for line in &shown.lines {
            let _ = menu.append(&MenuItem::new(line, false, None));
        }
        for item in &shown.items {
            let _ = match item {
                None => menu.append(&PredefinedMenuItem::separator()),
                Some((Action::TerminalLostAfterMenu, enabled)) => {
                    menu.append(&lost_after_menu(shown, *enabled))
                }
                Some((Action::UpdatesMenu, enabled)) => menu.append(&updates_menu(shown, *enabled)),
                Some((action, enabled)) => menu.append(&MenuItem::with_id(
                    action.id(),
                    shown.label(*action),
                    *enabled,
                    None,
                )),
            };
        }
        menu
    }

    /// The submenu "End Sessions Without a View After": the setting now marked.
    fn lost_after_menu(shown: &Shown, enabled: bool) -> Submenu {
        let action = Action::TerminalLostAfterMenu;
        let sub = Submenu::with_id(action.id(), action.label(), enabled);
        for (choice, marked) in &shown.lost_after {
            let _ = sub.append(&CheckMenuItem::with_id(
                choice.id(),
                choice.label(),
                true,
                *marked,
                None,
            ));
        }
        sub
    }

    /// The submenu "Updates": the mode now marked, then "Prefer GitHub" marked when it is the setting.
    fn updates_menu(shown: &Shown, enabled: bool) -> Submenu {
        let action = Action::UpdatesMenu;
        let sub = Submenu::with_id(action.id(), action.label(), enabled);
        for (choice, marked) in &shown.updates {
            if *choice == Action::PreferGithub {
                let _ = sub.append(&PredefinedMenuItem::separator());
            }
            let _ = sub.append(&CheckMenuItem::with_id(
                choice.id(),
                choice.label(),
                true,
                *marked,
                None,
            ));
        }
        sub
    }

    /// What a click does: the program's own choices here, on the main thread (where the menu calls this); the others
    /// go to the worker.
    fn chosen(action: Action, logs: &Path, jobs: &Sender<Job>, shared: &Mutex<Shared>) {
        match action {
            Action::About => {
                if let Some(mtm) = MainThreadMarker::new() {
                    about(mtm);
                }
            }
            // The product's links: the browser opens the build's address (the item is there only with one).
            Action::Website | Action::Source | Action::ReportProblem => {
                if let Some(url) = action.url(&devtab_companion_api::links::Links::built()) {
                    open_url(url);
                }
            }
            Action::OpenLogs => {
                if !open_folder(logs) {
                    worker::lock(shared).notices.push(Notice {
                        title: "DevTab.Dev".into(),
                        body: "The companion has written no logs yet.".into(),
                        reveal: None,
                    });
                }
            }
            // Not in this implementation's menu; a submenu is not chosen, its choices are.
            Action::OpenFile
            | Action::NewScratch
            | Action::AddProject
            | Action::AddProjectTo
            | Action::Settings
            | Action::TerminalLostAfterMenu
            | Action::UpdatesMenu => {}
            _ => {
                let _ = jobs.send(Job::Act(action));
            }
        }
    }

    /// Runs the menu bar program until Quit.
    pub fn run(layout: devtab_companion_api::layout::Layout) -> ExitCode {
        let Some(mtm) = MainThreadMarker::new() else {
            return ExitCode::from(1);
        };
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (jobs, received) = std::sync::mpsc::channel::<Job>();
        let clicks = jobs.clone();
        let logs: PathBuf = layout.logs();
        {
            let shared = shared.clone();
            std::thread::spawn(move || worker::run(&layout, &received, &shared, &|_| {}));
        }
        {
            let shared = shared.clone();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if let Some(action) = Action::from_id(&event.id.0) {
                    chosen(action, &logs, &jobs, &shared);
                }
            }));
        }
        let application = NSApplication::sharedApplication(mtm);
        // In the bundle `LSUIElement` already says so; run bare (development), this keeps it out of the Dock.
        application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let delegate = Delegate::new(mtm, shared, clicks);
        application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        application.run();
        ExitCode::SUCCESS
    }
}

/// Milliseconds since the epoch (the crate's, kept here for the alternative's look).
pub use crate::now_ms;

/// The system's notifications, from the application bundle.
pub struct Notifier {
    center: Retained<UNUserNotificationCenter>,
    next: Cell<u64>,
    /// The centre's delegate, kept: the centre holds it weakly.
    _clicks: Retained<Clicks>,
}

/// The key of `userInfo` with the id of the companion's notification a terminal's one shows.
fn notice_key() -> &'static NSString {
    ns_string!("notice")
}

/// What the delegate of the notification centre needs for a click: the worker.
struct ClickIvars {
    jobs: Sender<Job>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements, and `Clicks` does not implement `Drop`.
    #[unsafe(super = NSObject)]
    #[name = "DevTabMenuBarNotificationClicks"]
    #[ivars = ClickIvars]
    struct Clicks;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for Clicks {}

    // SAFETY: `UNUserNotificationCenterDelegate` has no safety requirements; the signature matches the protocol's
    // method.
    unsafe impl UNUserNotificationCenterDelegate for Clicks {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            // SAFETY: a constant string of the framework, there for the life of the program.
            let body = unsafe { UNNotificationDefaultActionIdentifier };
            if response.actionIdentifier().isEqualToString(body) {
                let info = response.notification().request().content().userInfo();
                let notice = info
                    .objectForKey(notice_key())
                    .and_then(|value| value.downcast::<NSString>().ok());
                if let Some(notice) = notice {
                    let _ = self.ivars().jobs.send(Job::Reveal(notice.to_string()));
                }
            }
            completion.call(());
        }
    }
);

impl Clicks {
    fn new(jobs: Sender<Job>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ClickIvars { jobs });
        // SAFETY: `init` of `NSObject` has this signature.
        unsafe { msg_send![super(this), init] }
    }
}

/// An `NSError` the system handed to a block, in words ("" for none).
fn described(error: *mut NSError) -> String {
    if error.is_null() {
        return String::new();
    }
    // SAFETY: a non-null error pointer passed to a completion handler is a valid `NSError` for the call.
    let error = unsafe { &*error };
    format!(": {}", error.localizedDescription())
}

impl Notifier {
    /// The notification centre of this bundle, authorization asked; `None` outside an application bundle, where the
    /// centre would raise an exception.
    pub fn new(jobs: Sender<Job>) -> Option<Self> {
        let bundle = NSBundle::mainBundle();
        let in_bundle = bundle.bundleIdentifier().is_some()
            && Path::new(&bundle.bundlePath().to_string())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
        if !in_bundle {
            crate::say!(
                "devtab-menubar: not inside DevTab.Dev Companion.app: notifications are printed here instead"
            );
            return None;
        }
        // The centre raises an exception when the system does not know the bundle; caught, the program goes on
        // without notifications rather than ending.
        let center = match objc2::exception::catch(
            UNUserNotificationCenter::currentNotificationCenter,
        ) {
            Ok(center) => center,
            Err(e) => {
                crate::say!(
                    "devtab-menubar: the system's notifications are not available to this bundle: {}",
                    e.map_or_else(|| "no reason given".to_owned(), |e| format!("{e:?}"))
                );
                return None;
            }
        };
        let answered = RcBlock::new(|granted: Bool, error: *mut NSError| {
            if !granted.as_bool() {
                crate::say!(
                    "devtab-menubar: notifications are not allowed (System Settings → Notifications → \
                     DevTab.Dev){}",
                    described(error)
                );
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &answered,
        );
        let clicks = Clicks::new(jobs);
        center.setDelegate(Some(ProtocolObject::from_ref(&*clicks)));
        Some(Self {
            center,
            next: Cell::new(0),
            _clicks: clicks,
        })
    }

    pub fn post(&self, notice: &Notice) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        let n = self.next.get();
        self.next.set(n + 1);
        if let Some(reveal) = &notice.reveal {
            let info: Retained<NSDictionary<NSString, NSString>> =
                NSDictionary::from_slices(&[notice_key()], &[&*NSString::from_str(reveal)]);
            // SAFETY: a dictionary of strings is a valid `userInfo` (property-list types only).
            unsafe { content.setUserInfo(info.cast_unchecked()) };
        }
        let id = NSString::from_str(&format!("dev.devtab.menubar.{}.{n}", std::process::id()));
        let request =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        let done = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                crate::say!(
                    "devtab-menubar: the notification was not posted{}",
                    described(error)
                );
            }
        });
        self.center
            .addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
}

/// The standard about panel, from the bundle's `Info.plist` and icon, in front: the program is never the active
/// application by itself.
pub fn about(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    if app.respondsToSelector(sel!(activate)) {
        app.activate();
    } else {
        #[allow(deprecated)] // `activate` is macOS 14 and later
        app.activateIgnoringOtherApps(true);
    }
    app.orderFrontStandardAboutPanel(None);
}

/// Opens the companion's logs folder in Finder; `false` when there is none yet.
pub fn open_folder(path: &Path) -> bool {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let url =
        NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), true);
    NSWorkspace::sharedWorkspace().openURL(&url)
}

/// Opens a web address in the browser the system has for it; false when it is not one. The GPUI implementation has
/// GPUI's own.
#[cfg(feature = "appkit")]
pub fn open_url(address: &str) -> bool {
    NSURL::URLWithString(&NSString::from_str(address))
        .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

/// Dims the status item while the supervisor does not answer: the same template, as the system draws a disabled one.
#[cfg(feature = "gpui")]
pub fn dim(tray: &tray_icon::TrayIcon, dimmed: bool) {
    if let Some(mtm) = MainThreadMarker::new()
        && let Some(button) = tray.ns_status_item().and_then(|item| item.button(mtm))
    {
        button.setAppearsDisabled(dimmed);
    }
}

/// The application in front now (before the menu bar program asks for the keyboard), to give it back after a
/// cancelled window.
pub fn frontmost() -> Option<Retained<NSRunningApplication>> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .filter(|app| !app.isEqual(Some(&NSRunningApplication::currentApplication())))
}

/// Whether the program is the active application now.
pub fn is_active() -> bool {
    MainThreadMarker::new().is_some_and(|mtm| NSApplication::sharedApplication(mtm).isActive())
}

/// Gives the keyboard back to `previous` (cooperative activation, macOS 14 and later: the active application yields,
/// the other activates).
pub fn give_back(previous: &NSRunningApplication) {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        if app.respondsToSelector(sel!(yieldActivationToApplication:)) {
            app.yieldActivationToApplication(previous);
        }
    }
    previous.activateWithOptions(NSApplicationActivationOptions::empty());
}

/// Lets the browser make itself active once the page asks (`windows.update`): only the active application — the
/// menu bar program, after its window — can hand that on (as the helper of "Open With" does).
pub fn yield_to(bundle: &str) {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        if app.respondsToSelector(sel!(yieldActivationToApplicationWithBundleIdentifier:)) {
            app.yieldActivationToApplicationWithBundleIdentifier(&NSString::from_str(bundle));
        }
    }
}

/// The system's window to choose one file, while it is open: a second press brings it in front rather than opening
/// another.
pub struct FilePanel {
    panel: Retained<NSOpenPanel>,
}

impl FilePanel {
    /// Shows the window (files only, one) over the space in front, a full-screen browser's too
    /// (`FullScreenAuxiliary`, `MoveToActiveSpace`); `done` gets the chosen file, or `None` for Cancel.
    pub fn show(prompt: &str, done: impl Fn(Option<std::path::PathBuf>) + 'static) -> Option<Self> {
        Self::shown(prompt, None, false, done)
    }

    /// The same window to choose one folder, with a sentence above the folders. Without a sentence the person may also
    /// make a folder there (the settings window's scratches' folder); a project's is there already.
    pub fn show_folder(
        prompt: &str,
        sentence: Option<&str>,
        done: impl Fn(Option<std::path::PathBuf>) + 'static,
    ) -> Option<Self> {
        Self::shown(prompt, sentence, true, done)
    }

    fn shown(
        prompt: &str,
        sentence: Option<&str>,
        folders: bool,
        done: impl Fn(Option<std::path::PathBuf>) + 'static,
    ) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        // AppKit may return nil here despite the annotation of the binding (as GPUI notes); asked as an optional.
        // SAFETY: `openPanel` is a class method of NSOpenPanel returning a retained panel or nil.
        let panel: Option<Retained<NSOpenPanel>> =
            unsafe { objc2::msg_send![objc2::class!(NSOpenPanel), openPanel] };
        let panel = panel?;
        let _ = mtm;
        panel.setCanChooseFiles(!folders);
        panel.setCanChooseDirectories(folders);
        panel.setCanCreateDirectories(folders && sentence.is_none());
        panel.setAllowsMultipleSelection(false);
        panel.setResolvesAliases(true);
        panel.setPrompt(Some(&NSString::from_str(prompt)));
        panel.setMessage(sentence.map(NSString::from_str).as_deref());
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::MoveToActiveSpace,
        );
        let answered = panel.clone();
        let handler = RcBlock::new(move |response: NSModalResponse| {
            let file = (response == NSModalResponseOK)
                .then(|| answered.URLs().firstObject())
                .flatten()
                .and_then(|url| url.path())
                .map(|path| std::path::PathBuf::from(path.to_string()));
            done(file);
        });
        panel.beginWithCompletionHandler(&handler);
        panel.makeKeyAndOrderFront(None);
        panel.orderFrontRegardless();
        Some(Self { panel })
    }

    /// In front again (a second press while it is open).
    pub fn front(&self) {
        self.panel.makeKeyAndOrderFront(None);
        self.panel.orderFrontRegardless();
    }
}

/// The `NSWindow` of a GPUI window (the window of New Scratch…), to set what GPUI does not: `None` when it has none.
#[cfg(feature = "gpui")]
pub fn native_window(window: &gpui::Window) -> Option<Retained<objc2_app_kit::NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: the pointer is the `NSView` GPUI opened this window with, alive while the window is, borrowed on the
    // main thread for this call only.
    let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    view.window()
}

/// Puts the window of New Scratch… over the application in front, a full-screen one too, on the space the person
/// is on, with the keyboard: it is a non-activating panel (GPUI's `PopUp`), so the application in front stays
/// active and gets the keyboard back when the panel goes. Called after GPUI's update returned: the system
/// answers a key window at once, and GPUI must not be borrowed then.
#[cfg(feature = "gpui")]
pub fn float(native: &objc2_app_kit::NSWindow) {
    native.setHidesOnDeactivate(false);
    // On every space, a full-screen application's too. GPUI's pop-up already joins all spaces, which the system
    // refuses together with `MoveToActiveSpace` (it raises an exception).
    native.setCollectionBehavior(
        (native.collectionBehavior() & !NSWindowCollectionBehavior::MoveToActiveSpace)
            | NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    raise(native);
}

/// In front again, with the keyboard (after the page did not open, so that the window's sentence is read and
/// Escape reaches it).
#[cfg(feature = "gpui")]
pub fn raise(native: &objc2_app_kit::NSWindow) {
    native.orderFrontRegardless();
    native.makeKeyWindow();
}

/// The display the pointer is on (the menu bar is on every display; the pointer says where the person looks), as the
/// number GPUI names a display by (`CGDirectDisplayID`).
#[cfg(feature = "gpui")]
pub fn pointer_display() -> Option<u32> {
    use objc2_app_kit::{NSEvent, NSScreen};
    use objc2_foundation::{NSNumber, ns_string};
    let mtm = MainThreadMarker::new()?;
    // Both in AppKit's global space (bottom-left origin, one plane across the displays).
    let at = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let screen = screens.iter().find(|s| {
        let f = s.frame();
        at.x >= f.origin.x
            && at.x < f.origin.x + f.size.width
            && at.y >= f.origin.y
            && at.y < f.origin.y + f.size.height
    })?;
    let number: Retained<NSNumber> = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?
        .downcast()
        .ok()?;
    Some(number.unsignedIntValue())
}
