//! The system-wide shortcuts (Open File, New Scratch): what a keystroke means while the settings window records one,
//! and the registration with the system.
//!
//! The shortcut itself — its file spelling (`CmdOrCtrl+Ctrl+Alt+O` on macOS), its keys, the rule that it needs
//! Control or the system key — is `devtab_companion_api::menubar`, which `devtab menubar status` reads too. Here is
//! what needs GPUI or the system: the keystroke the window hears (a *character*: GPUI reports ⇧7 as `&` with Shift
//! folded in, and [`meaning`] folds it back out) and the registration (a key *position* plus modifier bits:
//! `global-hotkey` on macOS is Carbon's `RegisterEventHotKey`, which needs no Accessibility permission and is matched
//! on the physical key, so a person on another layout presses the key they recorded; on Windows `RegisterHotKey`; on
//! Linux a grab of the key on X11's root window — Wayland gives a program none, and the window says so).
//!
//! A shortcut the system refused is said so in the settings window and in the menu, never silently dropped.
//!
//! Origin: adapted from the shortcut module of an earlier GPUI menu bar application by the same author (FSL-1.1-ALv2), carried
//! here under this repository's licence.

use devtab_companion_api::menubar::{Hotkey, Key, Named, ShortcutAction};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui::{Keystroke, Modifiers};

/// What a keystroke means to the recorder while it listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meaning {
    /// A shortcut this build can register: record it.
    Chord(Hotkey),
    /// Escape with nothing held: stop listening, keep what was there.
    Cancel,
    /// Backspace or Delete with nothing held: no shortcut.
    Clear,
    /// A modifier on its own: wait for the key.
    Modifier,
    /// A key with no modifier, or with Shift only: wait, and say why.
    NeedsModifier,
    /// A key this build cannot name: wait, and say why.
    Unrecordable,
}

/// The modifiers GPUI reports: the same four keys as a shortcut's, its `platform` being the system key (⌘ on macOS,
/// Super or Win elsewhere).
pub fn held(modifiers: &Modifiers) -> Hotkey {
    Hotkey {
        control: modifiers.control,
        alt: modifiers.alt,
        shift: modifiers.shift,
        system: modifiers.platform,
        key: Key::Named(Named::Space),
    }
}

/// What one keystroke means to a recorder that listens.
pub fn meaning(keystroke: &Keystroke) -> Meaning {
    // A modifier pressed and let go on its own comes as a keystroke named after it.
    if matches!(
        keystroke.key.as_str(),
        "shift" | "control" | "ctrl" | "alt" | "platform" | "cmd" | "function" | "fn"
    ) {
        return Meaning::Modifier;
    }
    let mut chord = held(&keystroke.modifiers);
    let bare = !(chord.control || chord.alt || chord.shift || chord.system);
    if bare {
        match keystroke.key.as_str() {
            "escape" => return Meaning::Cancel,
            "backspace" | "delete" => return Meaning::Clear,
            _ => {}
        }
    }
    let Some((key, shifted)) = Key::from_keystroke_key(&keystroke.key) else {
        return Meaning::Unrecordable;
    };
    chord.key = key;
    chord.shift |= shifted;
    if chord.usable() {
        Meaning::Chord(chord)
    } else {
        Meaning::NeedsModifier
    }
}

/// The shortcut as a GPUI keystroke: what the settings window paints (`keys`).
pub fn keystroke(chord: Hotkey) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            control: chord.control,
            alt: chord.alt,
            shift: chord.shift,
            platform: chord.system,
            function: false,
        },
        key: chord.key.keystroke_key(),
        key_char: None,
    }
}

/// What the system said when it was asked for the shortcut.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Registration {
    /// No shortcut is set: nothing was asked.
    #[default]
    Unset,
    /// The system delivers it.
    Registered,
    /// The system refused, in its words (another application holds it, most often).
    Refused(String),
    /// Released while the settings window records a new one, so the keys reach the window.
    Paused,
    /// This process has no registrar: the system refused one, or the desktop gives a program none (Wayland); why.
    Unavailable(String),
}

impl Registration {
    /// The sentence under the field in the settings window.
    pub fn sentence(&self) -> String {
        match self {
            Registration::Unset => "No shortcut: choose one in the field above.".into(),
            Registration::Registered => "Active: works in every application.".into(),
            Registration::Refused(why) => format!(
                "Not registered: the system refused it ({why}). Another application may hold it: choose \
                 another."
            ),
            Registration::Paused => "Not active while you record a new one.".into(),
            Registration::Unavailable(why) => {
                format!("Not registered: {why}. It is kept and tried at the next start.")
            }
        }
    }
}

/// The registration of the shortcuts, on the main thread: Carbon and `RegisterHotKey` answer at once (X11's grab
/// within its thread's next turn), and `global-hotkey`'s manager is not `Send`. A press comes back on the channel
/// [`Registrar::install`] gave, as the action whose shortcut it was.
pub struct Registrar {
    manager: GlobalHotKeyManager,
    live: Vec<(ShortcutAction, HotKey)>,
    /// The action of each registered shortcut's id, read by the system's event handler.
    actions: std::sync::Arc<std::sync::Mutex<Vec<(u32, ShortcutAction)>>>,
}

impl Registrar {
    /// Connects to the system's shortcuts; `None` when it refuses (said in the window, never a failed start). Call
    /// once, on the main thread, inside GPUI's run: `global-hotkey` keeps one event handler for the process.
    pub fn install(presses: async_channel::Sender<ShortcutAction>) -> Option<Self> {
        let manager = match GlobalHotKeyManager::new() {
            Ok(manager) => manager,
            Err(e) => {
                crate::say!("devtab-menubar: no system-wide shortcuts: {e}");
                return None;
            }
        };
        let actions =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<(u32, ShortcutAction)>::new()));
        let known = actions.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            // A press and a release are two events; the shortcut is the press.
            if event.state() != HotKeyState::Pressed {
                return;
            }
            let action = known
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .find(|(id, _)| *id == event.id())
                .map(|(_, action)| *action);
            if let Some(action) = action {
                let _ = presses.try_send(action);
            }
        }));
        Some(Self {
            manager,
            live: Vec::new(),
            actions,
        })
    }

    /// Asks the system for each action's chord, releasing every one held before (first, whatever the new ones turn
    /// out to be: a released field must not leave the old keys working). `None` releases that action's.
    pub fn assign(
        &mut self,
        wanted: &[(ShortcutAction, Option<Hotkey>)],
    ) -> Vec<(ShortcutAction, Registration)> {
        for (_, previous) in self.live.drain(..) {
            if let Err(e) = self.manager.unregister(previous) {
                crate::say!("devtab-menubar: a previous shortcut was not released: {e}");
            }
        }
        let mut answers = Vec::new();
        for &(action, chord) in wanted {
            let registration = match chord {
                None => Registration::Unset,
                Some(chord) => match chord.to_string().parse::<HotKey>() {
                    // Unreachable while `every_key_is_one_the_registrar_parses` passes; said rather than panicked on.
                    Err(e) => Registration::Refused(e.to_string()),
                    Ok(hotkey) => match self.manager.register(hotkey) {
                        Ok(()) => {
                            self.live.push((action, hotkey));
                            Registration::Registered
                        }
                        Err(e) => Registration::Refused(e.to_string()),
                    },
                },
            };
            answers.push((action, registration));
        }
        *self
            .actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            self.live.iter().map(|(a, h)| (h.id(), *a)).collect();
        answers
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;
    use devtab_companion_api::menubar::System;

    fn stroke(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn a_press_with_a_modifier_is_a_chord_and_shift_folded_into_a_character_is_unfolded() {
        // GPUI's `cmd` is the system key on every system (⌘, Super, Win); spelled here as macOS writes it, so the
        // test reads the same everywhere.
        let Meaning::Chord(chord) = meaning(&stroke("cmd-alt-o")) else {
            panic!("not a chord");
        };
        assert_eq!(chord.spelled_on(System::MacOs), "CmdOrCtrl+Alt+O");
        assert_eq!(chord.spelled_on(System::Linux), "Alt+Super+O");
        // ⇧⌘7 comes as `&` without Shift.
        let Meaning::Chord(chord) = meaning(&Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "&".into(),
            key_char: None,
        }) else {
            panic!("not a chord");
        };
        assert_eq!(chord.spelled_on(System::MacOs), "CmdOrCtrl+Shift+7");
    }

    #[test]
    fn escape_cancels_backspace_clears_and_a_bare_or_shifted_key_needs_a_modifier() {
        assert_eq!(meaning(&stroke("escape")), Meaning::Cancel);
        assert_eq!(meaning(&stroke("backspace")), Meaning::Clear);
        assert_eq!(meaning(&stroke("delete")), Meaning::Clear);
        assert_eq!(meaning(&stroke("o")), Meaning::NeedsModifier);
        assert_eq!(meaning(&stroke("shift-o")), Meaning::NeedsModifier);
        // ⌥ alone is not enough: macOS 15 and later refuse it to a program like this one.
        assert_eq!(meaning(&stroke("alt-shift-o")), Meaning::NeedsModifier);
        assert_eq!(meaning(&stroke("shift")), Meaning::Modifier);
        assert_eq!(
            meaning(&Keystroke {
                modifiers: Modifiers {
                    platform: true,
                    ..Modifiers::default()
                },
                key: "é".into(),
                key_char: None,
            }),
            Meaning::Unrecordable
        );
    }

    #[test]
    fn a_chord_painted_as_a_keystroke_reads_back_as_the_same_chord() {
        for text in [
            "CmdOrCtrl+Ctrl+Alt+O",
            "CmdOrCtrl+Shift+F5",
            "Ctrl+Alt+Space",
            "Ctrl+Backslash",
        ] {
            // Read as macOS words them: `CmdOrCtrl` with `Ctrl` names one key twice elsewhere.
            let chord = Hotkey::read(System::MacOs, text).unwrap();
            assert_eq!(meaning(&keystroke(chord)), Meaning::Chord(chord), "{text}");
        }
    }

    /// Every key the window can record is one the registrar and the menu's accelerator parse, in every system's
    /// words (the crates read the same words on every system: `Ctrl`, `Alt`, `Shift`, `Super`, `CmdOrCtrl`).
    #[test]
    fn every_key_is_one_the_registrar_parses() {
        let mut keys: Vec<Key> = Named::ALL.into_iter().map(Key::Named).collect();
        keys.extend(('a'..='z').map(Key::Letter));
        keys.extend(('0'..='9').map(Key::Digit));
        keys.extend((1..=24).map(Key::Function));
        for key in keys {
            let chord = Hotkey {
                control: true,
                alt: true,
                shift: true,
                system: true,
                key,
            };
            for system in System::ALL {
                let text = chord.spelled_on(system);
                assert!(text.parse::<HotKey>().is_ok(), "global-hotkey: {text}");
                assert!(
                    text.parse::<muda::accelerator::Accelerator>().is_ok(),
                    "muda: {text}"
                );
            }
        }
    }
}
