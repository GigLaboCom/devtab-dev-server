//! The window of "New Scratch…" (D62): a search field with the keyboard at once, the languages of the page's editor
//! under it (the recent ones first), the arrows and Enter, the mouse; Escape, losing the keyboard or the shortcut
//! pressed again closes it, leaving nothing behind. Enter makes the scratch with the request `devtab scratch new
//! --language` sends; the window stays until the companion answers, then closes, or says in itself what went wrong
//! (notifications may be off) and lets the person choose again.
//!
//! What it shows and does is the model `crate::picker::Picker`, tested on its own; here it is only drawn and handed
//! the keys.
//!
//! On macOS the window is a non-activating panel (GPUI's `PopUp`), floated over the application in front, a
//! full-screen browser too, on the display the pointer is on (`cocoa::float`, `cocoa::pointer_display`): the
//! application in front stays active and gets the keyboard back when the window goes. Only Enter brings the program
//! forward, so that it may hand its activation to the browser, as "Open File…" does. The window itself is GPUI's
//! and gpui-component's and draws the same elsewhere; what it needs of each system to float and take the keyboard is
//! only in `cocoa`.

use crate::app::Shortcuts;
use crate::cocoa;
use crate::picker::{Answer, Picker, Stage};
use crate::worker::{self, Job, Shared};
use devtab_companion_api::scratch::builtin_languages;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, DisplayId, Entity, Global, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    px, size, uniform_list,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_component::{ActiveTheme as _, Root, Theme, h_flex, v_flex};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The open window, if one is, and the application that was in front when it opened.
#[derive(Default)]
struct Open(Option<(WindowHandle<Root>, Option<Previous>)>);

/// The application in front before the window, to give the keyboard back to.
type Previous = objc2::rc::Retained<objc2_app_kit::NSRunningApplication>;

impl Global for Open {}

/// How often the window looks for the worker's answers (the languages, the scratch made).
const LOOK: Duration = Duration::from_millis(100);

/// The window's size.
const WIDTH: f32 = 440.;
const HEIGHT: f32 = 400.;
/// One row's height.
const ROW: f32 = 30.;

/// What the window needs of the program: the worker's findings and its jobs, and the settings (the recent languages
/// are kept there).
#[derive(Clone)]
pub struct Companion {
    pub shared: Arc<Mutex<Shared>>,
    pub jobs: Sender<Job>,
    pub shortcuts: Entity<Shortcuts>,
}

/// Opens the window of New Scratch…, or closes it when it is open (the shortcut pressed again, as a palette does).
pub fn toggle(companion: Companion, cx: &mut App) {
    if let Some(handle) = cx
        .try_global::<Open>()
        .and_then(|o| o.0.as_ref().map(|o| o.0))
        && handle.update(cx, |_, window, cx| close(window, cx)).is_ok()
    {
        return;
    }
    open(companion, cx);
}

fn open(companion: Companion, cx: &mut App) {
    let display = cocoa::pointer_display()
        .map(|n| DisplayId::new(u64::from(n)))
        .filter(|id| cx.displays().iter().any(|d| d.id() == *id));
    let bounds = Bounds::centered(display, size(px(WIDTH), px(HEIGHT)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        // A panel that takes the keyboard without bringing the program forward (macOS); `cocoa::float` shows it.
        kind: WindowKind::PopUp,
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display,
        ..WindowOptions::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        Theme::sync_system_appearance(Some(window), cx);
        let view = cx.new(|cx| PickerView::new(companion, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    let handle = match opened {
        Ok(handle) => handle,
        Err(e) => {
            crate::say!("devtab-menubar: the window of New Scratch… could not be opened: {e}");
            return;
        }
    };
    cx.set_global(Open(Some((handle, cocoa::frontmost()))));
    let native = handle
        .update(cx, |_, window, _| cocoa::native_window(window))
        .ok()
        .flatten();
    match native {
        // After this update has returned: AppKit tells GPUI of the key window at once.
        Some(native) => cx
            .foreground_executor()
            .spawn(async move { cocoa::float(&native) })
            .detach(),
        None => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }
}

/// What the window draws.
pub struct PickerView {
    picker: Picker,
    input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    companion: Companion,
    /// The worker's answers seen when the window opened (a new one is this window's).
    languages_seen: u64,
    scratch_seen: u64,
    _subscriptions: Vec<Subscription>,
}

impl PickerView {
    fn new(companion: Companion, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Language of the new scratch"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let (languages, link, languages_seen, scratch_seen) = {
            let shared = worker::lock(&companion.shared);
            (
                shared.languages.clone(),
                shared.link.clone(),
                shared.language_answers,
                shared.scratch_answers,
            )
        };
        let recent = companion
            .shortcuts
            .read(cx)
            .settings
            .recent_languages
            .clone();
        let mut picker = Picker::new(languages.unwrap_or_else(builtin_languages), recent);
        // Said at once when the menu bar already knows the companion is not running; Enter still tries.
        if matches!(link, crate::model::Link::NotRunning) {
            picker.answered(&Answer::NotRunning);
        }
        // The page's list as the companion keeps it now.
        let _ = companion.jobs.send(Job::Languages);
        let mut subscriptions = vec![cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value();
                    this.picker.set_query(&query);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.choose(window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )];
        // Losing the keyboard closes it, as a palette does; not while the scratch is being made (the browser takes
        // the keyboard as the page opens).
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            // In the log: whether the window got the keyboard is the one thing a person cannot tell from a
            // screenshot, and the system decides it.
            crate::say!(
                "devtab-menubar: the window of New Scratch… {} the keyboard",
                if active { "has" } else { "lost" }
            );
            if !active && this.picker.closes_on_blur() {
                close(window, cx);
            }
        }));
        // Forgotten when it goes, unless another window of New Scratch… has opened meanwhile.
        let me = window.window_handle();
        subscriptions.push(cx.on_release(move |_, cx| {
            let mine = cx
                .try_global::<Open>()
                .and_then(|o| o.0.as_ref())
                .is_some_and(|o| gpui::AnyWindowHandle::from(o.0) == me);
            if mine {
                cx.set_global(Open(None));
            }
        }));
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update_in(cx, Self::look).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            picker,
            input,
            scroll: UniformListScrollHandle::new(),
            companion,
            languages_seen,
            scratch_seen,
            _subscriptions: subscriptions,
        }
    }

    /// Takes the worker's new answers: the companion's list of languages, the scratch made.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (languages, scratch) = {
            let shared = worker::lock(&self.companion.shared);
            let languages = (shared.language_answers != self.languages_seen)
                .then(|| (shared.language_answers, shared.languages.clone()));
            let scratch = (shared.scratch_answers != self.scratch_seen)
                .then(|| (shared.scratch_answers, shared.scratch.clone()));
            (languages, scratch)
        };
        if let Some((seen, list)) = languages {
            self.languages_seen = seen;
            if let Some(list) = list {
                self.picker.set_languages(list);
                cx.notify();
            }
        }
        if let Some((seen, Some(answer))) = scratch {
            self.scratch_seen = seen;
            if !matches!(self.picker.stage(), Stage::Making(_)) {
                return;
            }
            if answer.made()
                && let Some(language) = self.chosen_id()
            {
                self.companion.shortcuts.update(cx, |s, cx| {
                    s.remember_language(&language, cx);
                });
            }
            if self.picker.answered(&answer) {
                // The browser takes the keyboard as the page opens (the worker handed it the activation).
                window.remove_window();
                return;
            }
            if let Stage::Failed(sentence) = self.picker.stage() {
                crate::say!("devtab-menubar: New Scratch…: {sentence}");
            }
            // In front again with the keyboard, so that the sentence is read and Escape reaches the window.
            if let Some(native) = cocoa::native_window(window) {
                cx.foreground_executor()
                    .spawn(async move { cocoa::raise(&native) })
                    .detach();
            }
            cx.notify();
        }
    }

    fn chosen_id(&self) -> Option<String> {
        self.picker.chosen().map(|l| l.id.clone())
    }

    /// Enter or a click: the scratch of the chosen language. The program comes forward first, so that the worker can
    /// hand the activation to the browser (only the active application may), as for "Open File…".
    fn choose(&mut self, _window: &Window, cx: &mut Context<Self>) {
        let Some(language) = self.picker.choose() else {
            return;
        };
        cx.activate(true);
        if self.companion.jobs.send(Job::NewScratch(language)).is_err() {
            self.picker.answered(&Answer::NotRunning);
        }
        cx.notify();
    }

    fn moved(&self, cx: &mut Context<Self>) {
        self.scroll
            .scroll_to_item(self.picker.selected(), ScrollStrategy::Nearest);
        cx.notify();
    }
}

/// Closes the window; nothing stays behind. When the program is the active application then (Enter brought it
/// forward and the page did not open, then Escape), the keyboard goes back to the application that had it; when
/// another application took the keyboard, it keeps it.
fn close(window: &mut Window, cx: &mut App) {
    window.remove_window();
    let previous = cx
        .try_global::<Open>()
        .and_then(|o| o.0.as_ref())
        .and_then(|o| o.1.clone());
    cx.set_global(Open(None));
    if cocoa::is_active()
        && let Some(previous) = previous
    {
        cocoa::give_back(&previous);
    }
}

impl Render for PickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted, danger, background, border, active, hover) = (
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
            theme.popover,
            theme.border,
            theme.list_active,
            theme.list_hover,
        );
        let count = self.picker.rows().len();
        let line: Option<(SharedString, bool)> = match self.picker.stage() {
            Stage::Choosing if count == 0 => Some(("No language matches.".into(), false)),
            Stage::Choosing => None,
            Stage::Making(label) => Some((format!("Making a {label} scratch…").into(), false)),
            Stage::Failed(sentence) => Some((sentence.clone().into(), true)),
        };
        let view = cx.entity();
        let list = uniform_list("languages", count, move |range, _window, cx| {
            let this = view.read(cx);
            let selected = this.picker.selected();
            range
                .filter_map(|at| {
                    let row = this.picker.rows().get(at)?;
                    let language = this.picker.language(row);
                    let extensions: SharedString = language
                        .extensions
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                        .into();
                    let label: SharedString = language.label.clone().into();
                    let view = view.clone();
                    Some(
                        h_flex()
                            .id(at)
                            .w_full()
                            .h(px(ROW))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .rounded_md()
                            .when(at == selected, |row| row.bg(active))
                            .when(at != selected, |row| row.hover(|s| s.bg(hover)))
                            .child(div().flex_1().child(label))
                            .when(row.recent, |r| {
                                r.child(div().text_xs().text_color(muted).child("recent"))
                            })
                            .child(div().text_xs().text_color(muted).child(extensions))
                            .on_click(move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    this.picker.select(at);
                                    this.choose(window, cx);
                                });
                            }),
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1();

        v_flex()
            .key_context("NewScratch")
            .size_full()
            .bg(background)
            .text_color(foreground)
            .border_1()
            .border_color(border)
            .rounded_lg()
            .p_2()
            .gap_2()
            // The field takes the arrows for itself (a single line does nothing with them): they move the row here.
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.picker.up();
                this.moved(cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.picker.down();
                this.moved(cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|_, _: &Escape, window, cx| close(window, cx)))
            .child(Input::new(&self.input))
            .children(line.map(|(text, failed)| {
                div()
                    .px_2()
                    .text_sm()
                    .text_color(if failed { danger } else { muted })
                    .child(text)
            }))
            .child(list)
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(muted)
                    .child("↑↓ to choose · Enter to make the scratch and open it · Esc to close"),
            )
    }
}
