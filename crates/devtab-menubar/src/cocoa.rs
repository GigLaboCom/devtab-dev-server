//! The menu bar program on macOS: an application without a window (`LSUIElement` in its bundle; `Accessory` when
//! run bare, for development), whose status item is the template image of `packaging/icons/` — painted by the system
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
//! The one module of the program with `unsafe`: defining the delegate class, the delayed call of the next look, and
//! reading an `NSError` the system hands to a block.

#![allow(unsafe_code)]

use crate::model::{self, Action, Shown};
use crate::worker::{self, Shared};
use block2::RcBlock;
use devtab_companion_api::admin::Notice;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSWorkspace,
};
use objc2_foundation::{
    NSBundle, NSError, NSNotification, NSObject, NSObjectNSDelayedPerforming, NSString, NSURL,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
    UNUserNotificationCenter,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// How often the main thread looks at what the worker found.
const LOOK_S: f64 = 0.5;

/// The template image, 44 by 44 RGBA pixels (`build.rs`): 22 points at twice the resolution.
static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/template-44.rgba"));
const TEMPLATE_SIDE: u32 = 44;

struct Ivars {
    shared: Arc<Mutex<Shared>>,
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
            *self.ivars().notifier.borrow_mut() = Notifier::new();
            self.look();
            self.again();
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, shared: Arc<Mutex<Shared>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            shared,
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
                None => eprintln!(
                    "devtab-menubar: a notification (not shown outside the application bundle): {}: {}",
                    notice.title, notice.body
                ),
            }
        }
        let shown = model::shown(&link, now_ms());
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
                    eprintln!("devtab-menubar: the menu bar's image cannot be used: {e}");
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
                    eprintln!("devtab-menubar: the status item cannot be made: {e}");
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
            Some((action, enabled)) => menu.append(&MenuItem::with_id(
                action.id(),
                action.label(),
                *enabled,
                None,
            )),
        };
    }
    menu
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The system's notifications, from the application bundle.
struct Notifier {
    center: Retained<UNUserNotificationCenter>,
    next: Cell<u64>,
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
    fn new() -> Option<Self> {
        let bundle = NSBundle::mainBundle();
        let in_bundle = bundle.bundleIdentifier().is_some()
            && Path::new(&bundle.bundlePath().to_string())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
        if !in_bundle {
            eprintln!(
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
                eprintln!(
                    "devtab-menubar: the system's notifications are not available to this bundle: {}",
                    e.map_or_else(|| "no reason given".to_owned(), |e| format!("{e:?}"))
                );
                return None;
            }
        };
        let answered = RcBlock::new(|granted: Bool, error: *mut NSError| {
            if !granted.as_bool() {
                eprintln!(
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
        Some(Self {
            center,
            next: Cell::new(0),
        })
    }

    fn post(&self, notice: &Notice) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        let n = self.next.get();
        self.next.set(n + 1);
        let id = NSString::from_str(&format!("dev.devtab.menubar.{}.{n}", std::process::id()));
        let request =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        let done = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                eprintln!(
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
fn about(mtm: MainThreadMarker) {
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
fn open_folder(path: &Path) -> bool {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let url =
        NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), true);
    NSWorkspace::sharedWorkspace().openURL(&url)
}

/// What a click does: the program's own choices here, on the main thread (where the menu calls this); the others
/// go to the worker.
fn chosen(action: Action, logs: &Path, choices: &Sender<Action>, shared: &Mutex<Shared>) {
    match action {
        Action::About => {
            if let Some(mtm) = MainThreadMarker::new() {
                about(mtm);
            }
        }
        Action::OpenLogs => {
            if !open_folder(logs) {
                worker::lock(shared).notices.push(Notice {
                    title: "DevTab.Dev".into(),
                    body: "The companion has written no logs yet.".into(),
                });
            }
        }
        _ => {
            let _ = choices.send(action);
        }
    }
}

/// Runs the menu bar program until Quit.
pub fn run(layout: devtab_companion_api::layout::Layout) -> ExitCode {
    let Some(mtm) = MainThreadMarker::new() else {
        return ExitCode::from(1);
    };
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (choices, received) = std::sync::mpsc::channel::<Action>();
    let logs: PathBuf = layout.logs();
    {
        let shared = shared.clone();
        std::thread::spawn(move || worker::run(&layout, &received, &shared));
    }
    {
        let shared = shared.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(action) = Action::from_id(&event.id.0) {
                chosen(action, &logs, &choices, &shared);
            }
        }));
    }
    let application = NSApplication::sharedApplication(mtm);
    // In the bundle `LSUIElement` already says so; run bare (development), this keeps it out of the Dock.
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::new(mtm, shared);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
    ExitCode::SUCCESS
}
