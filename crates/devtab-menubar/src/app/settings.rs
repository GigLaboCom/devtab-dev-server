//! The settings window (D57): the shortcut "Open File in DevTab.Dev…" — recorded in a field, kept in `menubar.toml`
//! (`devtab_companion_api::menubar`), with what the system said about it — and nothing the menu bar may not do: no
//! setting of the companion's (those are `devtab`'s). One window; "Settings…" again brings it in front.

use crate::app::Shortcuts;
use crate::app::hotkey::Registration;
use crate::app::recorder::{Recorder, RecorderEvent};
use devtab_companion_api::menubar::{DEFAULT_OPEN_FILE, Shortcut, known_use};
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
    let bounds = Bounds::centered(None, size(px(520.), px(330.)), cx);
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
    recorder: Entity<Recorder>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    fn new(shortcuts: Entity<Shortcuts>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = shortcuts.read(cx).open_file();
        let recorder = cx.new(|cx| Recorder::new(value, window, cx));
        let mut subscriptions = vec![
            cx.subscribe(&recorder, |this, _, event: &RecorderEvent, cx| {
                this.shortcuts.update(cx, |s, cx| match *event {
                    RecorderEvent::Changed(Some(chord)) => {
                        s.set_open_file(Shortcut::Set(chord), cx);
                    }
                    RecorderEvent::Changed(None) => s.set_open_file(Shortcut::Off, cx),
                    RecorderEvent::Listening(listening) => s.recording(listening, cx),
                });
            }),
            cx.observe(&shortcuts, |_, _, cx| cx.notify()),
            cx.observe_window_appearance(window, |_, window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            }),
        ];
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
            recorder,
            _subscriptions: subscriptions,
        }
    }

    fn use_default(&self, cx: &mut Context<Self>) {
        self.shortcuts
            .update(cx, |s, cx| s.set_open_file(Shortcut::Default, cx));
        self.recorder
            .update(cx, |r, cx| r.show(Some(DEFAULT_OPEN_FILE), cx));
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted, danger, success, background) = (
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
            theme.success,
            theme.background,
        );
        let s = self.shortcuts.read(cx);
        let registration = s.registration.clone();
        let status_color = match registration {
            Registration::Registered => success,
            Registration::Refused(_) | Registration::Unavailable => danger,
            Registration::Unset | Registration::Paused => muted,
        };
        let status: SharedString = registration.sentence().into();
        let taken = s.open_file().and_then(known_use).map(|whose| {
            SharedString::from(format!(
                "{whose} uses this shortcut too: while it is set here, {whose} does not get it."
            ))
        });
        let unreadable = match &s.settings.open_file {
            Shortcut::Unreadable(raw) => Some(SharedString::from(format!(
                "The settings file holds \"{raw}\", which is not a shortcut this program can use."
            ))),
            _ => None,
        };
        let problem = s.file_problem.clone().map(SharedString::from);
        let is_default = s.settings.open_file == Shortcut::Default;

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
            .child(
                v_flex()
                    .gap_2()
                    .child(div().child("Open File in DevTab.Dev…"))
                    .child(div().text_sm().text_color(muted).child(
                        "Shows the system's window to choose a file, then opens it in the DevTab.Dev page's editor, \
                         as `devtab open` does (the browser starts when no page is open).",
                    ))
                    .child(self.recorder.clone())
                    .child(div().text_sm().text_color(status_color).child(status))
                    .children(taken.map(|t| div().text_sm().text_color(danger).child(t)))
                    .children(unreadable.map(|t| div().text_sm().text_color(danger).child(t)))
                    .children(problem.map(|t| div().text_sm().text_color(danger).child(t))),
            )
            .child(
                h_flex().justify_between().items_center().child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Kept for this user of the Mac; `devtab menubar status` shows it."),
                )
                .when(!is_default, |row| {
                    row.child(
                        Button::new("use-default")
                            .small()
                            .ghost()
                            .label(format!("Use the default ({})", DEFAULT_OPEN_FILE.symbols()))
                            .on_click(cx.listener(|this, _, _, cx| this.use_default(cx))),
                    )
                }),
            )
    }
}
