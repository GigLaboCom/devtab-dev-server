//! The settings window (D57, D58): the shortcuts "Open File in DevTab.Dev…" and "New Scratch" — each recorded in a
//! field, kept in `menubar.toml` (`devtab_companion_api::menubar`), with what the system said about it — and nothing
//! the menu bar may not do: no setting of the companion's (those are `devtab`'s). One window; "Settings…" again
//! brings it in front.

use crate::app::Shortcuts;
use crate::app::hotkey::Registration;
use crate::app::recorder::{Recorder, RecorderEvent};
use devtab_companion_api::menubar::{Shortcut, ShortcutAction, known_use};
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, Global, SharedString, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Root, Sizable as _, Theme, h_flex, v_flex};

/// The open settings window, if one is.
#[derive(Default)]
struct Open(Option<WindowHandle<Root>>);

impl Global for Open {}

/// Opens the settings window, or brings the open one in front.
pub fn open(shortcuts: Entity<Shortcuts>, cx: &mut App) {
    // A program without a Dock icon is never active by itself.
    cx.activate(true);
    if let Some(handle) = cx.try_global::<Open>().and_then(|o| o.0)
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(520.), px(560.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("DevTab.Dev Settings".into()),
            ..TitlebarOptions::default()
        }),
        focus: true,
        show: true,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        // Light or dark as the system is, and when it changes.
        Theme::sync_system_appearance(Some(window), cx);
        let view = cx.new(|cx| SettingsView::new(shortcuts, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    match opened {
        Ok(handle) => {
            cx.set_global(Open(Some(handle)));
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        Err(e) => eprintln!("devtab-menubar: the settings window could not be opened: {e}"),
    }
}

/// What the window shows.
pub struct SettingsView {
    shortcuts: Entity<Shortcuts>,
    /// One field per action, in the order of `ShortcutAction::ALL`.
    recorders: Vec<(ShortcutAction, Entity<Recorder>)>,
    _subscriptions: Vec<Subscription>,
}

/// What a section says under its title.
fn description(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::OpenFile => {
            "Shows the system's window to choose a file, then opens it in the DevTab.Dev page's editor, as \
             `devtab open` does (the browser starts when no page is open)."
        }
        ShortcutAction::NewScratch => {
            "Makes an empty scratch on disk and opens the DevTab.Dev page on it, as `devtab scratch new` does."
        }
    }
}

impl SettingsView {
    fn new(shortcuts: Entity<Shortcuts>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            cx.set_global(Open(None));
        }));
        Self {
            shortcuts,
            recorders,
            _subscriptions: subscriptions,
        }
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
            Registration::Refused(_) | Registration::Unavailable => danger,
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
            Shortcut::Unreadable(raw) => Some(SharedString::from(format!(
                "The settings file holds \"{raw}\", which is not a shortcut this program can use."
            ))),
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

        v_flex()
            .size_full()
            .bg(background)
            .text_color(foreground)
            .p_5()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_lg().child("Shortcuts"))
                    .child(div().text_sm().text_color(muted).child(
                        "System-wide: they work in every application, Chrome too, while the menu bar program runs.",
                    )),
            )
            .children(sections)
            .children(problem.map(|t| div().text_sm().text_color(danger).child(t)))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Kept for this user of the Mac; `devtab menubar status` shows them."),
            )
    }
}
