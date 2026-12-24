//! The shortcut field: clicked, then pressed into. Click it and it listens; hold modifiers and it shows them; press
//! a key and it records the shortcut and stops; Escape keeps what was there, Backspace or Delete leave no shortcut,
//! a click anywhere else is Escape. Escape and Tab cannot be pressed into it (they cancel and move focus), so while
//! it listens they are buttons under it, recorded with whatever is held.
//!
//! **Why the keys are intercepted.** GPUI gives a keystroke to the key bindings first and to an element's
//! `on_key_down` only if no binding took it, so a field that only listened would never hear ⌘W (the window closes on
//! it) or Tab (gpui-component's focus traversal). `App::intercept_keystrokes` runs before the bindings, and
//! `stop_propagation` inside it keeps them from firing. While the field listens it holds an interceptor; dropping it
//! gives the keyboard back. Modifiers changing alone do not reach interceptors: the preview comes from
//! `on_modifiers_changed` on the focused field.
//!
//! **The shortcut is over when the modifiers are up.** A key held starts repeating: if listening stopped the moment
//! the key was recorded, the repeat of ⌘W would reach the window's binding with the hand still on the keys. After a
//! shortcut is taken the field goes on swallowing keystrokes until every modifier is released.
//!
//! Origin: adapted from the shortcut recorder of an earlier GPUI menu bar application by the same author (FSL-1.1-ALv2), carried
//! here under this repository's licence.

use crate::app::hotkey::{self, Meaning};
use crate::app::keys;
use devtab_companion_api::menubar::{Hotkey, Key, Named, System};
use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Keystroke,
    Modifiers, ModifiersChangedEvent, MouseDownEvent, SharedString, Subscription, Window, div,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Sizable as _, Size, StyleSized as _, h_flex, v_flex};

/// What goes between the keys of a shortcut in the field.
const BETWEEN: &str = " + ";

/// The two keys offered as buttons while the field listens.
const SPECIAL: [Named; 2] = [Named::Escape, Named::Tab];

/// What the field tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderEvent {
    /// A shortcut was recorded, or the field cleared.
    Changed(Option<Hotkey>),
    /// The field started listening (`true`) or gave the keyboard back (`false`). While it listens the owner
    /// releases the registered shortcut, so its keys reach the field; afterwards it asks for what the field holds.
    /// `Changed` comes before the `false`.
    Listening(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Showing the value.
    Idle,
    /// Clicked, waiting for a shortcut: every keystroke is the field's.
    Listening,
    /// A shortcut was taken and modifiers are still down: still the field's, so a repeat cannot reach the window.
    Settling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    NeedsModifier,
    Unrecordable,
}

/// What the field says to a key pressed with Alt or Shift only, in this system's names of the keys.
fn needs_modifier() -> SharedString {
    if System::CURRENT == System::MacOs {
        return "Hold ⌘ or ⌃ with the key (⌥ or Shift alone are not enough).".into();
    }
    let [control, alt, shift, key] = System::CURRENT.modifier_names();
    format!("Hold {control} or {key} with the key ({alt} or {shift} alone are not enough).").into()
}

/// The field.
pub struct Recorder {
    focus: FocusHandle,
    value: Option<Hotkey>,
    phase: Phase,
    held: Modifiers,
    note: Option<Note>,
    intercept: Option<Subscription>,
    _blur: Subscription,
}

impl EventEmitter<RecorderEvent> for Recorder {}

impl Recorder {
    pub fn new(value: Option<Hotkey>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        // Focus going anywhere else ends the listening: a field that kept the keyboard after the caret moved away
        // would be typing where nobody looks.
        let blur = cx.on_focus_out(&focus, window, |recorder, _, _, cx| recorder.cancel(cx));
        Self {
            focus,
            value,
            phase: Phase::Idle,
            held: Modifiers::default(),
            note: None,
            intercept: None,
            _blur: blur,
        }
    }

    /// Shows `value`, set from elsewhere; nothing is emitted.
    pub fn show(&mut self, value: Option<Hotkey>, cx: &mut Context<Self>) {
        if self.value != value {
            self.value = value;
            cx.notify();
        }
    }

    fn listen(&mut self, held: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase == Phase::Listening {
            return;
        }
        self.focus.focus(window, cx);
        let was = self.phase;
        self.phase = Phase::Listening;
        if was == Phase::Idle {
            cx.emit(RecorderEvent::Listening(true));
        }
        self.held = held;
        self.note = None;
        if self.intercept.is_none() {
            let this = cx.weak_entity();
            self.intercept = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let Some(recorder) = this.upgrade() else {
                    return;
                };
                // The interceptor hears every window: only a keystroke aimed at this field is its to take.
                if !recorder.read(cx).focus.is_focused(window) {
                    return;
                }
                cx.stop_propagation();
                let keystroke = event.keystroke.clone();
                recorder.update(cx, |recorder, cx| recorder.heard(&keystroke, cx));
            }));
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        self.release(cx);
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Idle {
            return;
        }
        self.phase = Phase::Idle;
        self.held = Modifiers::default();
        self.intercept = None;
        cx.emit(RecorderEvent::Listening(false));
        cx.notify();
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        if self.held.modified() {
            self.phase = Phase::Settling;
            cx.notify();
        } else {
            self.release(cx);
        }
    }

    fn heard(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        if self.phase != Phase::Listening {
            // Idle: not ours. Settling: the repeat of the shortcut just taken, swallowed.
            return;
        }
        match hotkey::meaning(keystroke) {
            Meaning::Chord(chord) => self.change(Some(chord), cx),
            Meaning::Cancel => self.cancel(cx),
            Meaning::Clear => self.change(None, cx),
            Meaning::Modifier => {}
            Meaning::NeedsModifier => {
                self.note = Some(Note::NeedsModifier);
                cx.notify();
            }
            Meaning::Unrecordable => {
                self.note = Some(Note::Unrecordable);
                cx.notify();
            }
        }
    }

    fn modifiers_changed(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        match self.phase {
            Phase::Idle => {}
            Phase::Listening => {
                self.held = modifiers;
                cx.notify();
            }
            Phase::Settling => {
                self.held = modifiers;
                if !modifiers.modified() {
                    self.release(cx);
                }
            }
        }
    }

    fn special(&mut self, key: Named, cx: &mut Context<Self>) {
        if self.phase != Phase::Listening {
            return;
        }
        let mut chord = hotkey::held(&self.held);
        chord.key = Key::Named(key);
        if chord.usable() {
            self.change(Some(chord), cx);
        } else {
            self.note = Some(Note::NeedsModifier);
            cx.notify();
        }
    }

    fn change(&mut self, value: Option<Hotkey>, cx: &mut Context<Self>) {
        self.value = value;
        self.note = None;
        cx.emit(RecorderEvent::Changed(value));
        self.settle(cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.value.is_none() {
            return;
        }
        self.value = None;
        self.note = None;
        cx.emit(RecorderEvent::Changed(None));
        self.release(cx);
    }

    fn prompt(&self) -> Option<SharedString> {
        match self.phase {
            Phase::Listening if self.held.modified() => Some(
                keys::spelled(
                    &Keystroke {
                        modifiers: self.held,
                        key: "…".to_owned(),
                        key_char: None,
                    },
                    BETWEEN,
                )
                .into(),
            ),
            Phase::Listening => Some("Press the keys…".into()),
            Phase::Idle | Phase::Settling => self
                .value
                .is_none()
                .then(|| "No shortcut: click to record one".into()),
        }
    }
}

impl Focusable for Recorder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Recorder {
    #[allow(clippy::too_many_lines)] // one element tree, the field and what is under it
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let listening = self.phase == Phase::Listening;
        let border = if listening {
            theme.ring
        } else if self.focus.is_focused(window) {
            theme.ring.opacity(0.6)
        } else {
            theme.input
        };
        let muted = theme.muted_foreground;
        let ring = theme.ring;
        let danger = theme.danger;
        let radius = theme.radius;
        let background = theme.input_background();
        let prompt = self.prompt();
        let showing = self.value.filter(|_| !listening);

        let field = h_flex()
            .id("shortcut-field")
            .track_focus(&self.focus)
            .w_full()
            .input_h(Size::Medium)
            .input_px(Size::Medium)
            .gap_1()
            .items_center()
            .justify_between()
            .rounded(radius)
            .bg(background)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .on_click(cx.listener(|recorder, event: &ClickEvent, window, cx| {
                recorder.listen(event.modifiers(), window, cx);
            }))
            // Enter or Space on the focused field is the keyboard's click.
            .on_key_down(cx.listener(|recorder, event: &KeyDownEvent, window, cx| {
                if recorder.phase == Phase::Idle
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    cx.stop_propagation();
                    recorder.listen(Modifiers::default(), window, cx);
                }
            }))
            .on_modifiers_changed(
                cx.listener(|recorder, event: &ModifiersChangedEvent, _, cx| {
                    recorder.modifiers_changed(event.modifiers, cx);
                }),
            )
            .child(match (showing, prompt) {
                (Some(chord), _) => {
                    keys::badge(&hotkey::keystroke(chord), BETWEEN, cx).into_any_element()
                }
                (None, Some(prompt)) => div()
                    .text_sm()
                    .text_color(if listening { ring } else { muted })
                    .child(prompt)
                    .into_any_element(),
                (None, None) => div().into_any_element(),
            })
            .when(showing.is_some(), |field| {
                field.child(
                    Button::new("shortcut-clear")
                        .small()
                        .ghost()
                        .label("Clear")
                        .on_click(cx.listener(|recorder, _, _, cx| {
                            // The field around the button listens on a click; clearing is not an invitation to record.
                            cx.stop_propagation();
                            recorder.clear(cx);
                        })),
                )
            });

        let note = self.note.map(|note| {
            div().text_sm().text_color(danger).child(match note {
                Note::NeedsModifier => needs_modifier(),
                Note::Unrecordable => {
                    SharedString::from("This key cannot be used for a shortcut: choose another.")
                }
            })
        });

        v_flex()
            .id("shortcut-control")
            .gap_1()
            .w_full()
            // A click anywhere but on this control is Escape; on the whole control, so its buttons are inside.
            .when(listening, |control| {
                control.on_mouse_down_out(cx.listener(|recorder, _: &MouseDownEvent, _, cx| {
                    recorder.cancel(cx);
                }))
            })
            .child(field)
            .when(listening, |control| {
                control.child(h_flex().justify_end().gap_1().children(SPECIAL.map(|key| {
                    Button::new(key.spelling())
                        .xsmall()
                        .ghost()
                        .label(keys::spelled(
                            &Keystroke {
                                modifiers: Modifiers::default(),
                                key: key.keystroke_key().to_owned(),
                                key_char: None,
                            },
                            "",
                        ))
                        .on_click(cx.listener(move |recorder, _, _, cx| {
                            cx.stop_propagation();
                            recorder.special(key, cx);
                        }))
                })))
            })
            .children(note)
    }
}
