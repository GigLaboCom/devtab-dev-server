//! The menu bar program as a GPUI application (feature `gpui`, the default; D57): no Dock icon (`LSUIElement` in the
//! bundle; GPUI's headless windowing, which is the `Accessory` policy, when run bare), the status item and its menu
//! inside GPUI's loop, a settings window, and the system-wide shortcut "open a file".
//!
//! The menu, its words and its requests are the ones the alternative implementation has (`model`, `worker`,
//! `client`): every half second the main thread looks at what the worker found ([`Shared`]), redraws the menu when
//! it changed, posts the notifications waiting, and quits after Quit. `muda` hands a click to a callback with nothing
//! of GPUI in scope, so the callback sends the choice on a channel and the acting happens in GPUI's loop.
//!
//! "Open File in DevTab.Dev…" — from the menu or the shortcut, whatever application is in front, Chrome with the
//! page too — remembers the application in front, brings the program forward (`activateIgnoringOtherApps`, which
//! macOS 14 and later still grant a program the person just pressed a key for), and shows the system's window to
//! choose one file (`cocoa::FilePanel`, an `NSOpenPanel` that also comes over a full-screen browser). Cancel gives
//! the keyboard back to the application that had it. A file chosen goes to the worker: it yields the activation to
//! the browser the page is expected in, then sends the request `devtab open <file>` sends, so the supervisor applies
//! the same rules of open files and does the same when no page is open (tells the page, or starts the browser, or
//! notifies). Which window, profile and tab the page opens in is the supervisor's and the extension's, as for
//! `devtab open`. A second press while the window is open brings it in front.

pub mod hotkey;
pub mod keys;
pub mod recorder;
pub mod settings;

use crate::cocoa::{self, Notifier};
use crate::model::{self, Action, Shown};
use crate::worker::{self, Job, Shared};
use crate::{TEMPLATE, TEMPLATE_SIDE};
use devtab_companion_api::admin::Notice;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::menubar::{DEFAULT_OPEN_FILE, Hotkey, MenuBarSettings, Shortcut};
use gpui::{App, AppContext as _, Entity, Global, QuitMode, WindowingRequest};
use hotkey::{Registrar, Registration};
use muda::accelerator::Accelerator;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// How often the main thread looks at what the worker found.
const LOOK: Duration = Duration::from_millis(500);

/// The shortcuts' setting, what the system said about it, and where it is kept: one entity the menu and the
/// settings window both read.
pub struct Shortcuts {
    file: PathBuf,
    pub settings: MenuBarSettings,
    pub registration: Registration,
    /// The file could not be read (the defaults are used) or written: its sentence.
    pub file_problem: Option<String>,
    /// The settings window is recording: the registration is released meanwhile.
    recording: bool,
}

impl Shortcuts {
    /// The shortcut "open a file" in effect.
    pub fn open_file(&self) -> Option<Hotkey> {
        self.settings.open_file.effective(DEFAULT_OPEN_FILE)
    }

    /// Keeps a new setting: written to the file, then registered (unless the window is still recording).
    pub fn set_open_file(&mut self, shortcut: Shortcut, cx: &mut gpui::Context<Self>) {
        self.settings.open_file = shortcut;
        self.file_problem = self
            .settings
            .write(&self.file)
            .err()
            .map(|e| format!("The setting was not saved: {e}"));
        if !self.recording {
            self.register(cx);
        }
        cx.notify();
    }

    /// The settings window started (`true`) or stopped recording: the shortcut is released meanwhile, so its keys
    /// reach the window, and asked for again after.
    pub fn recording(&mut self, recording: bool, cx: &mut gpui::Context<Self>) {
        self.recording = recording;
        if recording {
            if let Some(registrar) = registrar(cx) {
                registrar.assign(None);
            }
            self.registration = Registration::Paused;
        } else {
            self.register(cx);
        }
        cx.notify();
    }

    fn register(&mut self, cx: &mut gpui::Context<Self>) {
        let chord = self.open_file();
        self.registration = match registrar(cx) {
            Some(registrar) => registrar.assign(chord),
            None if chord.is_none() => Registration::Unset,
            None => Registration::Unavailable,
        };
        if let Registration::Refused(why) = &self.registration {
            eprintln!("devtab-menubar: the shortcut was not registered: {why}");
        }
    }
}

/// The registrar, on the main thread; `None` when the system gave none.
struct Hotkeys(Option<Registrar>);

impl Global for Hotkeys {}

fn registrar(cx: &mut App) -> Option<&mut Registrar> {
    if cx.has_global::<Hotkeys>() {
        cx.global_mut::<Hotkeys>().0.as_mut()
    } else {
        None
    }
}

/// What the main thread keeps between looks.
struct Bar {
    tray: Option<TrayIcon>,
    drawn: Option<(Shown, Option<String>)>,
    notifier: Option<Notifier>,
}

/// The window to choose a file, while it is open.
#[derive(Default)]
struct Choosing(Option<cocoa::FilePanel>);

impl Global for Choosing {}

/// Runs the menu bar program until Quit; `open_settings`: with the Settings window open (`--settings`).
#[allow(clippy::too_many_lines)] // the start, in order: the worker, GPUI, the settings, the three loops
pub fn run(layout: Layout, open_settings: bool) -> ExitCode {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (jobs, received) = std::sync::mpsc::channel::<Job>();
    let logs = layout.logs();
    let settings_file = layout.menu_bar_settings();
    // The worker hands the browser's bundle identifier to the main thread, which yields its activation to it, and
    // waits for that (a moment at most) before it sends the opening.
    let (yields_tx, yields) = async_channel::unbounded::<(String, std::sync::mpsc::Sender<()>)>();
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let yield_to = |bundle: &str| {
                let (done, wait) = std::sync::mpsc::channel();
                if yields_tx.send_blocking((bundle.to_owned(), done)).is_ok() {
                    let _ = wait.recv_timeout(Duration::from_secs(1));
                }
            };
            worker::run(&layout, &received, &shared, &yield_to);
        });
    }
    gpui_platform::application()
        // No Dock icon and no menu of its own, also run bare: the `Accessory` policy, before the loop starts.
        .with_windowing(WindowingRequest::Headless)
        // Closing the settings window leaves the program running; Quit ends it.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            gpui_component::Theme::sync_system_appearance(None, cx);

            let (settings, file_problem) = match MenuBarSettings::read(&settings_file) {
                Ok(settings) => (settings, None),
                Err(e) => (
                    MenuBarSettings::default(),
                    Some(format!(
                        "The settings file is not understood ({}); the defaults are used.",
                        e.0
                    )),
                ),
            };
            let (presses_tx, presses) = async_channel::unbounded::<()>();
            cx.set_global(Hotkeys(Registrar::install(presses_tx)));
            cx.set_global(Choosing::default());
            let shortcuts = cx.new(|cx| {
                let mut s = Shortcuts {
                    file: settings_file,
                    settings,
                    registration: Registration::Unset,
                    file_problem,
                    recording: false,
                };
                s.register(cx);
                s
            });

            let (clicks_tx, clicks) = async_channel::unbounded::<Action>();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if let Some(action) = Action::from_id(&event.id.0) {
                    let _ = clicks_tx.try_send(action);
                }
            }));

            let bar = std::rc::Rc::new(std::cell::RefCell::new(Bar {
                tray: None,
                drawn: None,
                notifier: Notifier::new(),
            }));

            // The looks.
            {
                let shared = shared.clone();
                let shortcuts = shortcuts.clone();
                let bar = bar.clone();
                cx.spawn(async move |cx| {
                    loop {
                        let quit =
                            cx.update(|cx| look(&shared, &shortcuts, &mut bar.borrow_mut(), cx));
                        if quit {
                            cx.update(|cx| cx.quit());
                            return;
                        }
                        cx.background_executor().timer(LOOK).await;
                    }
                })
                .detach();
            }

            // The clicks.
            {
                let shared = shared.clone();
                let shortcuts = shortcuts.clone();
                let jobs = jobs.clone();
                cx.spawn(async move |cx| {
                    while let Ok(action) = clicks.recv().await {
                        cx.update(|cx| chosen(action, &logs, &jobs, &shared, &shortcuts, cx));
                    }
                })
                .detach();
            }

            // The yields of activation the worker asks for.
            cx.spawn(async move |_| {
                while let Ok((bundle, done)) = yields.recv().await {
                    cocoa::yield_to(&bundle);
                    let _ = done.send(());
                }
            })
            .detach();

            // The shortcut's presses.
            {
                let shared = shared.clone();
                cx.spawn(async move |cx| {
                    while presses.recv().await.is_ok() {
                        cx.update(|cx| open_file(&jobs, &shared, cx));
                    }
                })
                .detach();
            }

            if open_settings {
                settings::open(shortcuts, cx);
            }
        });
    ExitCode::SUCCESS
}

/// One look: quits after Quit (`true`), posts the notifications waiting, redraws the menu when it changed.
fn look(shared: &Mutex<Shared>, shortcuts: &Entity<Shortcuts>, bar: &mut Bar, cx: &App) -> bool {
    let (link, notices, quit) = {
        let mut shared = worker::lock(shared);
        (
            shared.link.clone(),
            std::mem::take(&mut shared.notices),
            shared.quit,
        )
    };
    if quit {
        return true;
    }
    for notice in &notices {
        match &bar.notifier {
            Some(n) => n.post(notice),
            None => eprintln!(
                "devtab-menubar: a notification (not shown outside the application bundle): {}: {}",
                notice.title, notice.body
            ),
        }
    }
    let shown = model::shown(&link, cocoa::now_ms(), true);
    // The shortcut beside "Open File…", while the system delivers it.
    let hint = {
        let s = shortcuts.read(cx);
        (s.registration == Registration::Registered)
            .then(|| s.open_file().map(|c| c.to_string()))
            .flatten()
    };
    let drawn = (shown, hint);
    if bar.drawn.as_ref() != Some(&drawn) {
        draw(bar, &drawn.0, drawn.1.as_deref());
        bar.drawn = Some(drawn);
    }
    false
}

/// Puts the menu, the tooltip and the icon's look in the menu bar (the status item is made the first time).
fn draw(bar: &mut Bar, shown: &Shown, hint: Option<&str>) {
    let menu = menu(shown, hint);
    if let Some(tray) = bar.tray.as_ref() {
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
            Ok(t) => bar.tray = Some(t),
            Err(e) => {
                eprintln!("devtab-menubar: the status item cannot be made: {e}");
                return;
            }
        }
    }
    // Dimmed while the supervisor does not answer: the same template, as the system draws a disabled one.
    if let Some(tray) = bar.tray.as_ref() {
        cocoa::dim(tray, !shown.connected);
    }
}

/// The menu: the lines of state greyed, then the choices; the shortcut shown beside "Open File…".
fn menu(shown: &Shown, hint: Option<&str>) -> Menu {
    let menu = Menu::new();
    for line in &shown.lines {
        let _ = menu.append(&MenuItem::new(line, false, None));
    }
    for item in &shown.items {
        let _ = match item {
            None => menu.append(&PredefinedMenuItem::separator()),
            Some((action, enabled)) => {
                let accelerator = (*action == Action::OpenFile)
                    .then_some(hint)
                    .flatten()
                    .and_then(|h| h.parse::<Accelerator>().ok());
                menu.append(&MenuItem::with_id(
                    action.id(),
                    action.label(),
                    *enabled,
                    accelerator,
                ))
            }
        };
    }
    menu
}

/// What a click does: the program's own choices here; the others go to the worker.
fn chosen(
    action: Action,
    logs: &std::path::Path,
    jobs: &Sender<Job>,
    shared: &Mutex<Shared>,
    shortcuts: &Entity<Shortcuts>,
    cx: &mut App,
) {
    match action {
        Action::About => {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                cocoa::about(mtm);
            }
        }
        Action::OpenLogs => {
            if !cocoa::open_folder(logs) {
                tell(shared, "The companion has written no logs yet.");
            }
        }
        Action::OpenFile => open_file(jobs, shared, cx),
        Action::Settings => settings::open(shortcuts.clone(), cx),
        Action::OpenPage | Action::Pause | Action::Resume | Action::Quit => {
            let _ = jobs.send(Job::Act(action));
        }
    }
}

fn tell(shared: &Mutex<Shared>, body: &str) {
    worker::lock(shared).notices.push(Notice {
        title: "DevTab.Dev".into(),
        body: body.into(),
    });
}

/// "Open File in DevTab.Dev…": the application in front remembered, the program forward, the system's window to
/// choose one file; Cancel gives the keyboard back, a file goes to the worker, which sends it as `devtab open` does.
/// Without the companion running there is nothing to open it: said at once, before the window.
fn open_file(jobs: &Sender<Job>, shared: &Mutex<Shared>, cx: &mut App) {
    if let Some(panel) = cx.global::<Choosing>().0.as_ref() {
        cx.activate(true);
        panel.front();
        return;
    }
    if !matches!(worker::lock(shared).link, model::Link::Connected(_)) {
        tell(
            shared,
            "The DevTab.Dev companion is not running: start it with `devtab start`, then open the file again.",
        );
        return;
    }
    let previous = cocoa::frontmost();
    // A program without a Dock icon is never active by itself; the window must come in front of the browser.
    cx.activate(true);
    let (answer, answered) = async_channel::bounded::<Option<PathBuf>>(1);
    let panel = cocoa::FilePanel::show("Open in DevTab.Dev", move |file| {
        let _ = answer.try_send(file);
    });
    let Some(panel) = panel else {
        eprintln!("devtab-menubar: the window to choose a file could not be made");
        return;
    };
    cx.set_global(Choosing(Some(panel)));
    let jobs = jobs.clone();
    cx.spawn(async move |cx| {
        let file = answered.recv().await.ok().flatten();
        cx.update(|cx| cx.set_global(Choosing(None)));
        match file {
            Some(file) => {
                let _ = jobs.send(Job::Open(file));
            }
            None => {
                if let Some(previous) = previous {
                    cocoa::give_back(&previous);
                }
            }
        }
    })
    .detach();
}
