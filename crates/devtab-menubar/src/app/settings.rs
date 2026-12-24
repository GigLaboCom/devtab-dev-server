//! The settings window (D57, D58): the shortcuts "Open File in DevTab.Dev…" and "New Scratch…" — each recorded in a
//! field, kept in `menubar.toml` (`devtab_companion_api::menubar`), with what the system said about it — and the
//! scratches' folder, the one setting of the companion's here: it is shown and changed with the request `devtab
//! scratch dir` sends (the worker's [`FolderJob`]), the folder chosen in the system's window. Nothing else the
//! menu bar may not do. One window; "Settings…" again brings it in front.
//!
//! The menu bar shows no path, but this one: the scratches' folder, which the person chose here or with `devtab`,
//! in a window the person opened (`~/…`).

use crate::app::Shortcuts;
use crate::app::hotkey::Registration;
use crate::app::recorder::{Recorder, RecorderEvent};
use crate::app::system::{self, Choose, FilePanel};
use crate::worker::{self, Folder, FolderJob, Job, Shared};
use devtab_companion_api::autostart;
use devtab_companion_api::menubar::{Shortcut, ShortcutAction, System, TrayIconStyle, known_use};
use devtab_companion_api::scratch::{ScratchDirShown, ScratchDirSource};
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, Global, SharedString, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Root, Sizable as _, Theme, h_flex, v_flex,
};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The settings window, if one is open.
#[derive(Default)]
struct Open {
    window: Option<WindowHandle<Root>>,
    /// Asked for and not there yet: GPUI opens a window a moment later.
    coming: bool,
}

impl Global for Open {}

/// How often the window looks for the worker's answer about the scratches' folder.
const FOLDER_LOOK: Duration = Duration::from_millis(250);

/// What the window needs of the program besides the shortcuts: the worker's findings and its jobs.
#[derive(Clone)]
pub struct Companion {
    pub shared: Arc<Mutex<Shared>>,
    pub jobs: Sender<Job>,
}

/// Opens the settings window, or brings the open one in front.
pub fn open(shortcuts: Entity<Shortcuts>, companion: Companion, cx: &mut App) {
    // A program without a Dock icon is never active by itself.
    cx.activate(true);
    let open = cx.default_global::<Open>();
    if open.coming {
        return;
    }
    if let Some(handle) = open.window
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(520.), px(1000.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("DevTab.Dev Settings".into()),
            ..TitlebarOptions::default()
        }),
        focus: true,
        show: true,
        is_resizable: true,
        is_minimizable: false,
        window_min_size: Some(size(px(420.), px(240.))),
        ..WindowOptions::default()
    };
    let opens = cx.open_window(options, move |window, cx| {
        // Light or dark as the system is, and when it changes.
        Theme::sync_system_appearance(Some(window), cx);
        let view = cx.new(|cx| SettingsView::new(shortcuts, companion, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    cx.default_global::<Open>().coming = true;
    cx.spawn(async move |cx| {
        let opened = opens.await;
        cx.update(|cx| {
            let window = opened
                .inspect_err(|e| {
                    crate::say!("devtab-menubar: the settings window could not be opened: {e}");
                })
                .ok();
            cx.set_global(Open {
                window,
                coming: false,
            });
            if let Some(handle) = window {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        });
    })
    .detach();
}

/// What the window shows.
pub struct SettingsView {
    shortcuts: Entity<Shortcuts>,
    /// One field per action, in the order of `ShortcutAction::ALL`.
    recorders: Vec<(ShortcutAction, Entity<Recorder>)>,
    companion: Companion,
    /// The scratches' folder as last shown, the last refusal or failure, the answers seen, whether a change is on its
    /// way, and the system's window to choose a folder while it is open.
    folder: Option<ScratchDirShown>,
    folder_failed: Option<String>,
    folder_seen: u64,
    folder_busy: bool,
    choosing: Option<FilePanel>,
    /// Start at login as the system has it, read when the window opens and after each change; the last failure.
    autostart: Option<AutostartEntry>,
    autostart_failed: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// What the window knows of start at login: the state folder, this program and what the system has.
struct AutostartEntry {
    layout: devtab_companion_api::layout::Layout,
    program: std::path::PathBuf,
    entry: autostart::OsEntry,
}

impl AutostartEntry {
    /// Asks the system; `None` without a home folder or a path of this program.
    fn read() -> Option<Self> {
        let layout = crate::layout()?;
        let me = std::env::current_exe().ok()?;
        let program = devtab_companion_api::platform::canonicalize(&me).unwrap_or(me);
        let entry = autostart::os::read(&layout, &program);
        Some(Self {
            layout,
            program,
            entry,
        })
    }
}

/// What a section says under its title.
fn description(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::OpenFile => {
            "Shows the system's window to choose a file, then opens it in the DevTab.Dev page's editor, as \
             `devtab open` does (the browser starts when no page is open)."
        }
        ShortcutAction::NewScratch => {
            "Shows a window to choose the scratch's language (the recent ones first), then makes an empty scratch \
             on disk and opens the DevTab.Dev page on it, as `devtab scratch new --language` does. Pressed again, \
             it closes the window."
        }
    }
}

impl SettingsView {
    fn new(
        shortcuts: Entity<Shortcuts>,
        companion: Companion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut recorders = Vec::new();
        let mut subscriptions = Vec::new();
        for action in ShortcutAction::ALL {
            // The keys set for it, also when an action above has the same ones (the window says so).
            let value = shortcuts
                .read(cx)
                .settings
                .shortcut(action)
                .effective(action.default_chord());
            let recorder = cx.new(|cx| Recorder::new(value, window, cx));
            subscriptions.push(cx.subscribe(
                &recorder,
                move |this, _, event: &RecorderEvent, cx| {
                    this.shortcuts.update(cx, |s, cx| match *event {
                        RecorderEvent::Changed(Some(chord)) => {
                            s.set(action, Shortcut::Set(chord), cx);
                        }
                        RecorderEvent::Changed(None) => s.set(action, Shortcut::Off, cx),
                        RecorderEvent::Listening(listening) => s.recording(listening, cx),
                    });
                },
            ));
            recorders.push((action, recorder));
        }
        subscriptions.push(cx.observe(&shortcuts, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        }));
        // When the window closes, a recording in it ends and the window is forgotten.
        subscriptions.push(cx.on_release(|this, cx| {
            this.shortcuts.update(cx, |s, cx| {
                if s.recording {
                    s.recording(false, cx);
                }
            });
            cx.default_global::<Open>().window = None;
        }));
        // The folder in effect, then a look for the answer until the window closes.
        let folder_seen = worker::lock(&companion.shared).folder_answers;
        let _ = companion.jobs.send(Job::ScratchFolder(FolderJob::Show));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLDER_LOOK).await;
                if this.update(cx, SettingsView::look_folder).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            shortcuts,
            recorders,
            companion,
            folder: None,
            folder_failed: None,
            folder_seen,
            folder_busy: true,
            choosing: None,
            autostart: AutostartEntry::read(),
            autostart_failed: None,
            _subscriptions: subscriptions,
        }
    }

    /// Takes the worker's new answer about the scratches' folder, if there is one.
    fn look_folder(&mut self, cx: &mut Context<Self>) {
        let shared = worker::lock(&self.companion.shared);
        if shared.folder_answers == self.folder_seen {
            return;
        }
        self.folder_seen = shared.folder_answers;
        match shared.folder.clone() {
            Some(Folder::Shown(shown)) => {
                self.folder = Some(shown);
                self.folder_failed = None;
            }
            Some(Folder::Failed(message)) => self.folder_failed = Some(message),
            None => {}
        }
        drop(shared);
        self.folder_busy = false;
        cx.notify();
    }

    fn send_folder(&mut self, job: FolderJob, cx: &mut Context<Self>) {
        if self.companion.jobs.send(Job::ScratchFolder(job)).is_ok() {
            self.folder_busy = true;
            cx.notify();
        }
    }

    /// "Choose…": the system's window to choose (or make) a folder; a folder chosen goes to the worker.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.choosing {
            panel.front();
            return;
        }
        let (answer, answered) = async_channel::bounded::<system::Chosen>(1);
        let Some(panel) = FilePanel::show("Use for Scratches", Choose::Folder, cx, move |dir| {
            let _ = answer.try_send(dir);
        }) else {
            self.folder_failed = Some("The window to choose a folder could not be made.".into());
            cx.notify();
            return;
        };
        self.choosing = Some(panel);
        cx.spawn(async move |this, cx| {
            let dir = answered.recv().await.unwrap_or(Ok(None));
            let _ = this.update(cx, |view, cx| {
                view.choosing = None;
                match dir {
                    Ok(Some(dir)) => view.send_folder(FolderJob::Set(dir), cx),
                    Ok(None) => cx.notify(),
                    Err(why) => {
                        view.folder_failed = Some(format!(
                            "The window to choose a folder could not be shown: {why}"
                        ));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The scratches' folder: where it is and where that comes from, Choose… and Use the default, what the last
    /// change did, and what the person should know about the folder.
    fn folder_section(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger, success, warning, border) = (
            theme.muted_foreground,
            theme.danger,
            theme.success,
            theme.warning,
            theme.border,
        );
        let shown = self.folder.clone();
        let chosen = shown
            .as_ref()
            .is_some_and(|f| f.source == ScratchDirSource::Setting);
        let place: SharedString = match &shown {
            Some(f) => f.display_path.clone().into(),
            None if self.folder_busy => "Asking the companion…".into(),
            None => "Not known".into(),
        };
        let (from, done, left) = shown.as_ref().map_or((None, None, None), folder_words);
        let warnings: Vec<SharedString> = shown
            .as_ref()
            .map_or_default(|f| f.warnings.iter().cloned().map(SharedString::from).collect());
        let failed = self.folder_failed.clone().map(SharedString::from);
        let busy = self.folder_busy;
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_lg().child("Scratches folder"))
                    .when(chosen, |row| {
                        row.child(
                            Button::new("scratches-default")
                                .small()
                                .ghost()
                                .label("Use the default")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.send_folder(FolderJob::Default, cx);
                                })),
                        )
                    }),
            )
            .child(div().text_sm().text_color(muted).child(
                "Where the companion keeps the page's scratches on disk, as `devtab scratch dir` sets it. A new \
                 folder takes the scratches with it; the page never chooses or sees it.",
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(border)
                            .rounded_md()
                            .text_sm()
                            .overflow_hidden()
                            .child(place),
                    )
                    .child(
                        Button::new("scratches-choose")
                            .small()
                            .label("Choose…")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                    ),
            )
            .children(from.map(|t| div().text_sm().text_color(muted).child(t)))
            .children(done.map(|t| div().text_sm().text_color(success).child(t)))
            .children(left.map(|t| div().text_sm().text_color(danger).child(t)))
            .children(
                warnings
                    .into_iter()
                    .map(move |t| div().text_sm().text_color(warning).child(t)),
            )
            .children(failed.map(|t| div().text_sm().text_color(danger).child(t)))
    }

    fn use_default(&self, action: ShortcutAction, cx: &mut Context<Self>) {
        self.shortcuts
            .update(cx, |s, cx| s.set(action, Shortcut::Default, cx));
        if let Some((_, recorder)) = self.recorders.iter().find(|(a, _)| *a == action) {
            recorder.update(cx, |r, cx| r.show(Some(action.default_chord()), cx));
        }
    }

    /// One action's section: its title and what it does, the field, what the system said, and every warning.
    fn section(
        &self,
        action: ShortcutAction,
        recorder: &Entity<Recorder>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let s = self.shortcuts.read(cx);
        let setting = s.settings.shortcut(action).clone();
        let wanted = setting.effective(action.default_chord());
        let chord = s.chord(action);
        let registration = s.registration(action);
        let status_color = match registration {
            Registration::Registered => success,
            Registration::Refused(_) | Registration::Unavailable(_) => danger,
            Registration::Unset | Registration::Paused => muted,
        };
        let status: SharedString = registration.sentence().into();
        let taken = chord.and_then(known_use).map(|whose| {
            SharedString::from(format!(
                "{whose} uses this shortcut too: while it is set here, {whose} does not get it."
            ))
        });
        // The same chord as an action above: that one has it.
        let twice = (wanted.is_some() && chord.is_none()).then(|| {
            SharedString::from(
                "Another action above has this shortcut: it works there, not here. Choose another.",
            )
        });
        let unreadable = match &setting {
            Shortcut::Unreadable(raw) => Some(SharedString::from(match setting.problem() {
                Some(why) => format!(
                    "The settings file holds \"{raw}\", which is not a shortcut this program can use: {why}."
                ),
                None => format!(
                    "The settings file holds \"{raw}\", which is not a shortcut this program can use."
                ),
            })),
            _ => None,
        };
        let is_default = setting == Shortcut::Default;
        let default = action.default_chord();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().child(action.label()))
                    .when(!is_default, |row| {
                        row.child(
                            Button::new(SharedString::from(format!(
                                "use-default-{}",
                                action.key()
                            )))
                            .small()
                            .ghost()
                            .label(format!("Use the default ({})", default.symbols()))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.use_default(action, cx);
                                },
                            )),
                        )
                    }),
            )
            .child(div().text_sm().text_color(muted).child(description(action)))
            .child(recorder.clone())
            // Not registered because another action has the keys: that is said below, not "No shortcut".
            .when(twice.is_none(), |section| {
                section.child(div().text_sm().text_color(status_color).child(status))
            })
            .children(taken.map(|t| div().text_sm().text_color(danger).child(t)))
            .children(twice.map(|t| div().text_sm().text_color(danger).child(t)))
            .children(unreadable.map(|t| div().text_sm().text_color(danger).child(t)))
    }
}

/// What the folder section says of an answer: where the folder comes from, what a change moved, what stayed.
fn folder_words(
    f: &ScratchDirShown,
) -> (
    Option<SharedString>,
    Option<SharedString>,
    Option<SharedString>,
) {
    let from = match f.source {
        ScratchDirSource::Default => "The default, in the companion's own folder.".to_owned(),
        ScratchDirSource::Setting => format!(
            "Chosen (config.toml, [scratches] dir); the default is {}.",
            f.default_display_path
        ),
    };
    let done = f.changed.then(|| {
        let what = if f.moved == 1 { "scratch" } else { "scratches" };
        let deleted = match f.moved_deleted {
            0 => String::new(),
            1 => " and 1 deleted one".into(),
            n => format!(" and {n} deleted ones"),
        };
        SharedString::from(format!("Moved {} {what}{deleted} there.", f.moved))
    });
    let left = f.left_in.as_ref().map(|at| {
        SharedString::from(format!(
            "{} stayed in {at}, untouched: `devtab scratch dir`, in a terminal, names them.",
            f.left.len()
        ))
    });
    (Some(from.into()), done, left)
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted, danger, background) = (
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
            theme.background,
        );
        let problem = self
            .shortcuts
            .read(cx)
            .file_problem
            .clone()
            .map(SharedString::from);
        let sections: Vec<_> = self
            .recorders
            .clone()
            .iter()
            .map(|(action, recorder)| self.section(*action, recorder, cx))
            .collect();

        // Scrolls when the window is shorter than its content: a Linux desktop (Wayland) may give the window less
        // than the height asked for, and the person may make it smaller.
        v_flex()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .bg(background)
            .text_color(foreground)
            .p_5()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_lg().child("Shortcuts"))
                    .child(div().text_sm().text_color(muted).child(SharedString::from(format!(
                        "System-wide: they work in every application, Chrome too, while {} runs.",
                        system::PROGRAM
                    )))),
            )
            .children(sections)
            .children(problem.map(|t| div().text_sm().text_color(danger).child(t)))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(SharedString::from(format!(
                        "Kept for this user of the {}; `devtab menubar status` shows them.",
                        system::MACHINE
                    ))),
            )
            .child(self.folder_section(cx))
            .child(self.tray_icon_section(cx))
            .child(self.autostart_section(cx))
    }
}

impl SettingsView {
    /// Turns start at login on or off, the person's own choice (an off switch of the system's list goes too), then
    /// reads the system again.
    fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(a) = &self.autostart {
            self.autostart_failed = autostart::os::write(&a.layout, &a.program, on, true)
                .err()
                .map(|e| format!("Not changed: {e}"));
        }
        self.autostart = AutostartEntry::read();
        cx.notify();
    }

    /// "Start at login": On and Off, the state in effect primary, and what the system has in words.
    fn autostart_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let starts = self.autostart.as_ref().map(|a| a.entry.starts());
        let mut row = h_flex().gap_2();
        for (on, label) in [(true, "On"), (false, "Off")] {
            let view = cx.entity();
            let button = Button::new(SharedString::from(format!("autostart-{label}")))
                .small()
                .label(label)
                .disabled(starts.is_none())
                .on_click(move |_, _, cx| view.update(cx, |v, cx| v.set_autostart(on, cx)));
            row = row.child(if starts == Some(on) {
                button.primary()
            } else {
                button.ghost()
            });
        }
        let state = self.autostart.as_ref().map_or_else(
            || SharedString::from("The system cannot be asked: no home folder."),
            |a| {
                SharedString::from(format!(
                    "Now: {} ({}). `devtab menubar autostart` does the same in a terminal.",
                    a.entry.words(),
                    autostart::os::place(&a.layout)
                ))
            },
        );
        let words = match System::CURRENT {
            System::MacOs => {
                "Starts the menu bar icon when you log in (its launchd agent; Off keeps it from starting)."
            }
            System::Windows => {
                "Starts the tray icon when you sign in (Startup apps in Windows' Settings and Task Manager list it; \
                 turned off there, it shows Off here)."
            }
            System::Linux => {
                "Starts the tray icon when you log in, once the desktop is up (its autostart entry; turned off in \
                 the desktop's startup applications, it shows Off here)."
            }
        };
        v_flex()
            .gap_2()
            .child(div().text_lg().child("Start at login"))
            .child(div().text_sm().text_color(muted).child(words))
            .child(row)
            .child(div().text_xs().text_color(muted).child(state))
            .children(self.autostart_failed.clone().map(|t| {
                div()
                    .text_sm()
                    .text_color(danger)
                    .child(SharedString::from(t))
            }))
    }
}

impl SettingsView {
    /// The tray icon setting: one button per style this system offers, the chosen one primary.
    fn tray_icon_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let chosen = self
            .shortcuts
            .read(cx)
            .settings
            .tray_icon
            .on(System::CURRENT);
        let mut row = h_flex().gap_2();
        for &style in TrayIconStyle::offered_on(System::CURRENT) {
            let shortcuts = self.shortcuts.clone();
            let button = Button::new(SharedString::from(format!("tray-icon-{}", style.key())))
                .small()
                .label(style.label())
                .on_click(move |_, _, cx| {
                    shortcuts.update(cx, |s, cx| s.set_tray_icon(style, cx));
                });
            row = row.child(if style == chosen {
                button.primary()
            } else {
                button.ghost()
            });
        }
        let words = match System::CURRENT {
            System::MacOs => {
                "Automatic: the menu bar paints the icon for its own colour. Colour: the companion's colour icon."
            }
            System::Windows => {
                "Automatic: white on a dark taskbar, black on a light one, following Windows' theme. White or \
                 Black: always that. Colour: the companion's colour icon."
            }
            System::Linux => {
                "Automatic: white on GNOME, elsewhere white on a dark colour scheme and black on a light one. \
                 Nothing tells a program the panel's colour: if the icon disappears, choose White or Black. \
                 Colour: the companion's colour icon."
            }
        };
        v_flex()
            .gap_2()
            .child(div().text_lg().child("Tray icon"))
            .child(div().text_sm().text_color(muted).child(words))
            .child(row)
    }
}
