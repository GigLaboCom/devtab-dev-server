//! The menu bar program as a GPUI application (feature `gpui`, the default; D57) on macOS, Linux and Windows: the
//! status item and its menu inside GPUI's loop (the menu bar's on macOS, without a Dock icon; the tray's on Linux and
//! Windows), a settings window, and the system-wide shortcuts "open a file" and "new scratch". What it needs of each
//! system beyond GPUI is [`system`]'s; nothing else here names a system.
//!
//! The menu, its words and its requests are the ones the alternative implementation has (`model`, `worker`,
//! `client`): every half second the main thread looks at what the worker found ([`Shared`]), redraws the menu when
//! it changed, posts the notifications waiting, and quits after Quit. `muda` hands a click to a callback with nothing
//! of GPUI in scope, so the callback sends the choice on a channel and the acting happens in GPUI's loop.
//!
//! "Open File in DevTab.Dev…" — from the menu or the shortcut, whatever application is in front, Chrome with the
//! page too — remembers the application in front (macOS), brings the program forward (`activateIgnoringOtherApps`,
//! which macOS 14 and later still grant a program the person just pressed a key for), and shows the system's window
//! to choose one file ([`system::FilePanel`]: an `NSOpenPanel` that also comes over a full-screen browser on macOS,
//! the desktop's file chooser through xdg-desktop-portal on Linux, `IFileOpenDialog` on Windows). Cancel gives the
//! keyboard back to the application that had it. A file chosen goes to the worker: it lets the browser the page is
//! expected in come in front ([`system::yield_to`]), then sends the request `devtab open <file>` sends, so the supervisor applies
//! the same rules of open files and does the same when no page is open (tells the page, or starts the browser, or
//! notifies). Which window, profile and tab the page opens in is the supervisor's and the extension's, as for
//! `devtab open`. A second press while the window is open brings it in front.
//!
//! "Add Project…" shows the same window for a folder, and sends the request `devtab add <folder>` sends; with several
//! browser profiles the item is a submenu of them, so that the profile is chosen before the folder. A page may ask for
//! that window too (`project.chooseFolder`; `folder::run` waits for it on a thread of its own): the window then says so,
//! and the keyboard goes back to the browser when it closes. One window at a time, whoever asked for it.
//!
//! "New Scratch…" — from the menu or its shortcut — opens the program's window to choose the scratch's language
//! (`picker`, D62): the languages of the page's editor, the recent ones first. Enter brings the program forward (so
//! that it may hand its activation on), and the worker yields the activation to the browser the page is expected in,
//! then sends the request `devtab scratch new --language` sends: the supervisor makes an empty scratch on disk and
//! starts the page on it. The shortcut pressed again while the window is open closes it. While the settings window
//! records a shortcut, both are released, so the window does not open from a press then.

#[cfg(not(target_os = "macos"))]
pub mod about;
pub mod hotkey;
pub mod keys;
pub mod picker;
pub mod recorder;
pub mod settings;
pub mod system;

use crate::folder::{self, Asker};
use crate::model::{self, Action, Click, Shown};
use crate::tray_look::Look;
use crate::worker::{self, Job, Shared};
use devtab_companion_api::admin::Notice;
use devtab_companion_api::folder_window::FolderAnswer;
use devtab_companion_api::layout::Layout;
use devtab_companion_api::menubar::{
    Hotkey, MenuBarSettings, Shortcut, ShortcutAction, TrayIconStyle,
};
use gpui::{App, AppContext as _, Entity, Global, QuitMode};
use hotkey::{Registrar, Registration};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use system::{Choose, FilePanel, Notifier};
use tray_icon::{TrayIcon, TrayIconBuilder};

/// How often the main thread looks at what the worker found.
const LOOK: Duration = Duration::from_millis(500);

/// The shortcuts' settings, what the system said about each, and where they are kept: one entity the menu and the
/// settings window both read.
pub struct Shortcuts {
    file: PathBuf,
    pub settings: MenuBarSettings,
    /// What the system said, per action (in the order of `ShortcutAction::ALL`).
    registrations: Vec<(ShortcutAction, Registration)>,
    /// The file could not be read (the defaults are used) or written: its sentence.
    pub file_problem: Option<String>,
    /// The settings window is recording: the registrations are released meanwhile.
    recording: bool,
}

impl Shortcuts {
    /// The shortcut of `action` in effect (none when an action before it has the same chord).
    pub fn chord(&self, action: ShortcutAction) -> Option<Hotkey> {
        self.settings.effective(action)
    }

    /// What the system said about `action`'s shortcut.
    pub fn registration(&self, action: ShortcutAction) -> Registration {
        self.registrations
            .iter()
            .find(|(a, _)| *a == action)
            .map_or(Registration::Unset, |(_, r)| r.clone())
    }

    /// Keeps a new setting of `action`: written to the file, then registered (unless the window is still
    /// recording).
    pub fn set(
        &mut self,
        action: ShortcutAction,
        shortcut: Shortcut,
        cx: &mut gpui::Context<Self>,
    ) {
        *self.settings.shortcut_mut(action) = shortcut;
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

    /// The tray icon setting changed in the settings window: written to the file; the next look shows it.
    pub fn set_tray_icon(&mut self, style: TrayIconStyle, cx: &mut gpui::Context<Self>) {
        self.settings.tray_icon = style;
        self.file_problem = self
            .settings
            .write(&self.file)
            .err()
            .map(|e| format!("The setting was not saved: {e}"));
        cx.notify();
    }

    /// A language was chosen in the window of New Scratch… and its scratch made: first among the recent ones, kept
    /// in the file.
    pub fn remember_language(&mut self, language: &str, cx: &mut gpui::Context<Self>) {
        self.settings.remember_language(language);
        self.file_problem = self
            .settings
            .write(&self.file)
            .err()
            .map(|e| format!("The setting was not saved: {e}"));
        cx.notify();
    }

    /// The settings window started (`true`) or stopped recording: the shortcuts are released meanwhile, so their
    /// keys reach the window, and asked for again after.
    pub fn recording(&mut self, recording: bool, cx: &mut gpui::Context<Self>) {
        self.recording = recording;
        if recording {
            if let Some(registrar) = registrar(cx) {
                registrar.assign(&[]);
            }
            self.registrations = ShortcutAction::ALL
                .iter()
                .map(|a| (*a, Registration::Paused))
                .collect();
        } else {
            self.register(cx);
        }
        cx.notify();
    }

    fn register(&mut self, cx: &mut gpui::Context<Self>) {
        let wanted: Vec<(ShortcutAction, Option<Hotkey>)> = ShortcutAction::ALL
            .iter()
            .map(|a| (*a, self.chord(*a)))
            .collect();
        let missing = missing(cx);
        self.registrations = match registrar(cx) {
            Some(registrar) => registrar.assign(&wanted),
            None => wanted
                .iter()
                .map(|(a, chord)| {
                    (
                        *a,
                        if chord.is_none() {
                            Registration::Unset
                        } else {
                            Registration::Unavailable(missing.clone())
                        },
                    )
                })
                .collect(),
        };
        for (action, registration) in &self.registrations {
            if let Registration::Refused(why) = registration {
                crate::say!(
                    "devtab-menubar: the shortcut of {} was not registered: {why}",
                    action.label()
                );
            }
        }
    }
}

/// The registrar, on the main thread; `None` when the system gave none, and then why (its words).
struct Hotkeys {
    registrar: Option<Registrar>,
    missing: String,
}

impl Global for Hotkeys {}

fn registrar(cx: &mut App) -> Option<&mut Registrar> {
    if cx.has_global::<Hotkeys>() {
        cx.global_mut::<Hotkeys>().registrar.as_mut()
    } else {
        None
    }
}

/// Why there is no registrar.
fn missing(cx: &App) -> String {
    cx.try_global::<Hotkeys>()
        .map_or_else(|| system::NO_REGISTRAR.to_owned(), |h| h.missing.clone())
}

/// What the main thread keeps between looks.
struct Bar {
    tray: Option<TrayIcon>,
    drawn: Option<(Shown, Vec<(Action, Hotkey)>)>,
    /// The image in the status item and whether it is lit (the supervisor answers), once shown.
    look: Option<(Look, bool)>,
    notifier: Option<Notifier>,
}

/// The window to choose a file or a folder, while it is open.
#[derive(Default)]
struct Choosing(Option<FilePanel>);

impl Global for Choosing {}

/// Runs the menu bar program until Quit; `open_settings`: with the Settings window open (`--settings`).
#[allow(clippy::too_many_lines)] // the start, in order: the worker, GPUI, the settings, the three loops
pub fn run(layout: Layout, open_settings: bool) -> ExitCode {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (jobs, received) = std::sync::mpsc::channel::<Job>();
    let logs = layout.logs();
    let settings_file = layout.menu_bar_settings();
    let folder_layout = layout.clone();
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
    // The pages' requests for the window to choose a folder: the browser profile's name, and where the answer goes.
    let (folders_tx, folders) =
        async_channel::unbounded::<(Option<String>, std::sync::mpsc::Sender<FolderAnswer>)>();
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            folder::run(&folder_layout, &shared, &|profile| {
                let (answer, answered) = std::sync::mpsc::channel();
                if folders_tx.send_blocking((profile, answer)).is_err() {
                    return FolderAnswer::NoWindow;
                }
                answered.recv().unwrap_or(FolderAnswer::NoWindow)
            });
        });
    }
    system::application()
        // Closing the settings window leaves the program running; Quit ends it.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            system::started(cx);
            gpui_component::init(cx);
            system::keep_font(cx);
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
            let (presses_tx, presses) = async_channel::unbounded::<ShortcutAction>();
            // No registrar where the desktop gives a program no system-wide shortcuts (Wayland), and then why.
            let hotkeys = match system::shortcuts_unavailable(cx) {
                Some(missing) => Hotkeys {
                    registrar: None,
                    missing,
                },
                None => Hotkeys {
                    registrar: Registrar::install(presses_tx),
                    missing: system::NO_REGISTRAR.to_owned(),
                },
            };
            cx.set_global(hotkeys);
            cx.set_global(Choosing::default());
            let shortcuts = cx.new(|cx| {
                let mut s = Shortcuts {
                    file: settings_file,
                    settings,
                    registrations: Vec::new(),
                    file_problem,
                    recording: false,
                };
                s.register(cx);
                s
            });

            let (clicks_tx, clicks) = async_channel::unbounded::<Click>();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if let Some(click) = Click::from_id(&event.id.0) {
                    let _ = clicks_tx.try_send(click);
                }
            }));

            let bar = std::rc::Rc::new(std::cell::RefCell::new(Bar {
                tray: None,
                drawn: None,
                look: None,
                notifier: Notifier::new(cx, jobs.clone()),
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
                    while let Ok(click) = clicks.recv().await {
                        cx.update(|cx| match click {
                            Click::Choice(action) => {
                                chosen(action, &logs, &jobs, &shared, &shortcuts, cx);
                            }
                            Click::AddTo(profile) => add_project(Some(profile), &jobs, &shared, cx),
                        });
                    }
                })
                .detach();
            }

            // The window to choose a folder, for a page.
            cx.spawn(async move |cx| {
                while let Ok((profile, answer)) = folders.recv().await {
                    cx.update(|cx| choose_for_page(profile.as_deref(), &answer, cx));
                }
            })
            .detach();

            // The yields of activation the worker asks for.
            cx.spawn(async move |_| {
                while let Ok((bundle, done)) = yields.recv().await {
                    system::yield_to(&bundle);
                    let _ = done.send(());
                }
            })
            .detach();

            let companion = settings::Companion {
                shared: shared.clone(),
                jobs: jobs.clone(),
            };

            // The shortcuts' presses. None comes while the settings window records (the shortcuts are released then);
            // one that was on its way is dropped.
            {
                let shared = shared.clone();
                let shortcuts = shortcuts.clone();
                cx.spawn(async move |cx| {
                    while let Ok(action) = presses.recv().await {
                        cx.update(|cx| {
                            if shortcuts.read(cx).recording {
                                return;
                            }
                            match action {
                                ShortcutAction::OpenFile => open_file(&jobs, &shared, cx),
                                ShortcutAction::NewScratch => {
                                    new_scratch(&jobs, &shared, &shortcuts, cx);
                                }
                            }
                        });
                    }
                })
                .detach();
            }

            if open_settings {
                settings::open(shortcuts, companion, cx);
            }
        });
    ExitCode::SUCCESS
}

/// One look: quits after Quit or when asked from outside (`true`; Windows: `devtab menubar off`), posts the
/// notifications waiting, redraws the menu when it changed.
fn look(shared: &Mutex<Shared>, shortcuts: &Entity<Shortcuts>, bar: &mut Bar, cx: &App) -> bool {
    let (link, notices, quit) = {
        let mut shared = worker::lock(shared);
        (
            shared.link.clone(),
            std::mem::take(&mut shared.notices),
            shared.quit,
        )
    };
    if quit || system::asked_to_quit() {
        // The icon goes now, by the program: not left for the shell to notice once the process is gone.
        bar.tray = None;
        return true;
    }
    for notice in &notices {
        // Always in the log too: the system drops a notification silently when they are off. A terminal's
        // notification is noted without its words: they may be a program's own.
        let words = if notice.reveal.is_some() {
            "a terminal's (its words are not logged)".to_owned()
        } else {
            format!("{}: {}", notice.title, notice.body)
        };
        match &bar.notifier {
            Some(n) => {
                crate::say!("devtab-menubar: notification: {words}");
                n.post(notice, cx);
            }
            None => crate::say!(
                "devtab-menubar: a notification (not shown outside the application bundle): {words}"
            ),
        }
    }
    let shown = model::shown(&link, crate::now_ms(), true);
    // The shortcuts beside "Open File…" and "New Scratch", while the system delivers them.
    let hints: Vec<(Action, Hotkey)> = {
        let s = shortcuts.read(cx);
        [
            (Action::OpenFile, ShortcutAction::OpenFile),
            (Action::NewScratch, ShortcutAction::NewScratch),
        ]
        .into_iter()
        .filter(|(_, a)| s.registration(*a) == Registration::Registered)
        .filter_map(|(item, a)| s.chord(a).map(|c| (item, c)))
        .collect()
    };
    // The image for the tray icon setting and, on Automatic, what the system reports now (the taskbar's or the
    // desktop's theme): read at every look, so a change of either is followed within half a second.
    let look = system::look(shortcuts.read(cx).settings.tray_icon, cx);
    let drawn = (shown, hints);
    if bar.drawn.as_ref() != Some(&drawn) {
        draw(bar, &drawn.0, &drawn.1, look);
        bar.drawn = Some(drawn);
    }
    let wanted = (look, bar.drawn.as_ref().is_some_and(|d| d.0.connected));
    if let Some(tray) = bar.tray.as_ref()
        && bar.look != Some(wanted)
    {
        // Dimmed while the supervisor does not answer (macOS: the template as the system draws a disabled one;
        // elsewhere: the grey or faded drawing of the same look).
        system::show(tray, wanted.0, wanted.1);
        if bar.look.map(|l| l.0) != Some(look) {
            crate::say!("devtab-menubar: tray icon: {}", look.name());
        }
        bar.look = Some(wanted);
    }
    false
}

/// Puts the menu, the tooltip and the icon's look in the menu bar or the tray (the status item is made the first
/// time, with the system's image).
fn draw(bar: &mut Bar, shown: &Shown, hints: &[(Action, Hotkey)], look: Look) {
    let menu = menu(shown, hints);
    if let Some(tray) = bar.tray.as_ref() {
        tray.set_menu(Some(Box::new(menu)));
        let _ = tray.set_tooltip(Some(&shown.tooltip));
    } else {
        let builder = TrayIconBuilder::new()
            .with_id("dev.devtab.menubar")
            .with_tooltip(&shown.tooltip)
            .with_menu(Box::new(menu));
        match system::new_tray(builder, look) {
            Ok(t) => {
                bar.tray = Some(t);
                bar.look = None;
            }
            Err(e) => crate::say!("devtab-menubar: {e}"),
        }
    }
}

/// The menu: the lines of state greyed, then the choices; the shortcuts shown beside "Open File…" and "New Scratch"
/// as the system's menus show them ([`system::menu_item`]).
fn menu(shown: &Shown, hints: &[(Action, Hotkey)]) -> Menu {
    let menu = Menu::new();
    for line in &shown.lines {
        let _ = menu.append(&MenuItem::new(line, false, None));
    }
    for item in &shown.items {
        match item {
            None => {
                let _ = menu.append(&PredefinedMenuItem::separator());
            }
            Some((Action::AddProjectTo, enabled)) => {
                let _ = menu.append(&add_to_menu(shown, *enabled));
            }
            Some((Action::TerminalLostAfterMenu, enabled)) => {
                let _ = menu.append(&lost_after_menu(shown, *enabled));
            }
            Some((Action::UpdatesMenu, enabled)) => {
                let _ = menu.append(&updates_menu(shown, *enabled));
            }
            Some((action, enabled)) => {
                let hint = hints.iter().find(|(a, _)| a == action).map(|(_, h)| *h);
                let (label, accelerator) = system::menu_item(&shown.label(*action), hint);
                let with = MenuItem::with_id(action.id(), &label, *enabled, accelerator);
                // A shortcut the system's menu cannot show never costs the item.
                if menu.append(&with).is_err() {
                    let _ = menu.append(&MenuItem::with_id(action.id(), &label, *enabled, None));
                }
            }
        }
    }
    menu
}

/// The submenu "Add Project To": the browser profiles, the one a folder goes to when none is named marked.
fn add_to_menu(shown: &Shown, enabled: bool) -> Submenu {
    let action = Action::AddProjectTo;
    let sub = Submenu::with_id(action.id(), action.label(), enabled);
    for to in &shown.add_to {
        let _ = sub.append(&CheckMenuItem::with_id(
            to.id(),
            to.label(),
            true,
            to.marked,
            None,
        ));
    }
    sub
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

/// What a click does: the program's own choices here; the others go to the worker.
fn chosen(
    action: Action,
    logs: &std::path::Path,
    jobs: &Sender<Job>,
    shared: &Arc<Mutex<Shared>>,
    shortcuts: &Entity<Shortcuts>,
    cx: &mut App,
) {
    match action {
        Action::About => system::about(cx),
        // The product's links: the browser opens the build's address (the item is there only with one).
        Action::Website | Action::Source | Action::ReportProblem => {
            if let Some(url) = action.url(&devtab_companion_api::links::Links::built()) {
                cx.open_url(url);
            }
        }
        Action::OpenLogs => {
            if !system::open_folder(logs, cx) {
                tell(shared, "The companion has written no logs yet.");
            }
        }
        Action::OpenFile => open_file(jobs, shared, cx),
        Action::NewScratch => new_scratch(jobs, shared, shortcuts, cx),
        Action::AddProject => add_project(None, jobs, shared, cx),
        Action::Settings => settings::open(
            shortcuts.clone(),
            settings::Companion {
                shared: shared.clone(),
                jobs: jobs.clone(),
            },
            cx,
        ),
        // The terminal's items too: `devtab terminal …`; a refusal comes back as a notification.
        Action::OpenPage
        | Action::Pause
        | Action::Resume
        | Action::TerminalAllow
        | Action::TerminalWatch
        | Action::TerminalOff
        | Action::TerminalEndPage
        | Action::TerminalEndWithoutView
        | Action::TerminalLostAfter(_)
        | Action::CheckForUpdates
        | Action::UpdateNow
        | Action::UpdateMode(_)
        | Action::PreferGithub
        | Action::Quit => {
            let _ = jobs.send(Job::Act(action));
        }
        // A submenu is not chosen; its choices are.
        Action::AddProjectTo | Action::TerminalLostAfterMenu | Action::UpdatesMenu => {}
    }
}

fn tell(shared: &Mutex<Shared>, body: &str) {
    worker::lock(shared).notices.push(Notice {
        title: "DevTab.Dev".into(),
        body: body.into(),
        reveal: None,
    });
}

/// "New Scratch…": the window to choose the scratch's language, or closed when it is open (`picker`). Without the
/// companion running the window opens all the same and says so in itself (D62: notifications may be off).
fn new_scratch(
    jobs: &Sender<Job>,
    shared: &Arc<Mutex<Shared>>,
    shortcuts: &Entity<Shortcuts>,
    cx: &mut App,
) {
    picker::toggle(
        picker::Companion {
            shared: shared.clone(),
            jobs: jobs.clone(),
            shortcuts: shortcuts.clone(),
        },
        cx,
    );
}

/// How a request for the window to choose ended before the person could choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotShown {
    /// Another one is open: now in front.
    Open,
    /// The system made none.
    Failed,
}

/// Shows the system's window to choose a file or a folder over the application in front, one at a time. `done` gets
/// what the person chose and the application that was in front.
fn choose(
    button: &str,
    what: Choose<'_>,
    cx: &mut App,
    done: impl FnOnce(system::Chosen, Option<system::Frontmost>) + 'static,
) -> Result<(), NotShown> {
    if let Some(panel) = cx.global::<Choosing>().0.as_ref() {
        cx.activate(true);
        panel.front();
        return Err(NotShown::Open);
    }
    let previous = system::frontmost();
    // A program without a Dock icon is never active by itself; the window must come in front of the browser.
    cx.activate(true);
    let (answer, answered) = async_channel::bounded::<system::Chosen>(1);
    let Some(panel) = FilePanel::show(button, what, cx, move |chosen| {
        let _ = answer.try_send(chosen);
    }) else {
        crate::say!("devtab-menubar: the window to choose could not be made");
        return Err(NotShown::Failed);
    };
    cx.set_global(Choosing(Some(panel)));
    cx.spawn(async move |cx| {
        let chosen = answered.recv().await.unwrap_or(Ok(None));
        cx.update(|cx| cx.set_global(Choosing(None)));
        if let Err(why) = &chosen {
            crate::say!("devtab-menubar: the window to choose could not be shown: {why}");
        }
        done(chosen, previous);
    })
    .detach();
    Ok(())
}

fn give_back(previous: Option<system::Frontmost>) {
    if let Some(previous) = previous {
        system::give_back(&previous);
    }
}

/// Whether the companion is there; without it the person is told how to start it, before any window.
fn running(shared: &Mutex<Shared>, then: &str) -> bool {
    if matches!(worker::lock(shared).link, model::Link::Connected(_)) {
        return true;
    }
    tell(
        shared,
        &format!(
            "The DevTab.Dev companion is not running: start it with `devtab start`, then {then}."
        ),
    );
    false
}

/// "Open File in DevTab.Dev…": the application in front remembered, the program forward, the system's window to
/// choose one file; Cancel gives the keyboard back, a file goes to the worker, which sends it as `devtab open` does.
/// Without the companion running there is nothing to open it: said at once, before the window.
fn open_file(jobs: &Sender<Job>, shared: &Arc<Mutex<Shared>>, cx: &mut App) {
    if cx.global::<Choosing>().0.is_none() && !running(shared, "open the file again") {
        return;
    }
    let jobs = jobs.clone();
    let shared = shared.clone();
    let _ = choose(
        "Open in DevTab.Dev",
        Choose::File,
        cx,
        move |file, previous| match file {
            Ok(Some(file)) => {
                let _ = jobs.send(Job::Open(file));
            }
            Ok(None) => give_back(previous),
            Err(_) => tell(
                &shared,
                "The system's window to choose a file could not be shown: `devtab open <file>`, in a terminal, opens \
             one.",
            ),
        },
    );
}

/// "Add Project…" and an item of "Add Project To" (`profile`: its id): the system's window to choose the folder, which
/// the worker sends as `devtab add` does. The keyboard goes back to the application that had it: what came of it is a
/// notification, and the page shows the project.
fn add_project(
    profile: Option<String>,
    jobs: &Sender<Job>,
    shared: &Arc<Mutex<Shared>>,
    cx: &mut App,
) {
    if cx.global::<Choosing>().0.is_none() && !running(shared, "add the folder again") {
        return;
    }
    let name = match &worker::lock(shared).link {
        model::Link::Connected(state) => state
            .profiles
            .iter()
            .find(|p| Some(&p.id) == profile.as_ref())
            .map(|p| p.name.clone()),
        _ => None,
    };
    let words = folder::words(Asker::Menu, name.as_deref());
    let jobs = jobs.clone();
    let shared = shared.clone();
    let _ = choose(
        &words.button,
        Choose::ExistingFolder(&words.sentence),
        cx,
        move |folder, previous| {
            give_back(previous);
            match folder {
                Ok(Some(folder)) => {
                    let _ = jobs.send(Job::AddProject { folder, profile });
                }
                Ok(None) => {}
                Err(_) => tell(
                    &shared,
                    "The system's window to choose a folder could not be shown: `devtab add`, in the folder, in a \
                     terminal, adds it.",
                ),
            }
        },
    );
}

/// A page asked for the window: the same one. The page hears how it ended through the supervisor.
fn choose_for_page(
    profile: Option<&str>,
    answer: &std::sync::mpsc::Sender<FolderAnswer>,
    cx: &mut App,
) {
    let words = folder::words(Asker::Page, profile);
    let ended = answer.clone();
    let shown = choose(
        &words.button,
        Choose::ExistingFolder(&words.sentence),
        cx,
        move |folder, previous| {
            give_back(previous);
            let _ = ended.send(match folder {
                Ok(Some(folder)) => FolderAnswer::Chosen {
                    path: folder.to_string_lossy().into_owned(),
                },
                Ok(None) => FolderAnswer::Cancelled,
                Err(_) => FolderAnswer::NoWindow,
            });
        },
    );
    let _ = match shown {
        Ok(()) => Ok(()),
        Err(NotShown::Open) => answer.send(FolderAnswer::Busy),
        Err(NotShown::Failed) => answer.send(FolderAnswer::NoWindow),
    };
}
