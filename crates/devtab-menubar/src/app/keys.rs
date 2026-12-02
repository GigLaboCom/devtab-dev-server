//! A shortcut, painted: the badge it is shown in, with what goes between its keys handed in. The keys' own names
//! (⏎, ⎋, ←, Page Down) are gpui-component's `Kbd::format`; the four modifiers are spelled here, because they are
//! the part a divider goes between: ⌃ + ⌥ + ⌘ + O reads at the size of a field, ⌃⌥⌘O run together does not.
//!
//! Origin: adapted from the keys painter of an earlier GPUI menu bar application by the same author (FSL-1.1-ALv2), carried
//! here under this repository's licence.

use devtab_companion_api::menubar::System;
use gpui::prelude::*;
use gpui::{App, Keystroke, Modifiers, SharedString, Window, div, relative};
use gpui_component::ActiveTheme as _;
use gpui_component::kbd::Kbd;

/// One shortcut for a person: the system's names and order (⌃⌥⇧⌘ on macOS, Ctrl Alt Shift Super on Linux), the key in
/// `Kbd`'s spelling, `divider` between.
/// An empty key is the modifiers alone, which the field shows while they are held.
pub fn spelled(stroke: &Keystroke, divider: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let held = [
        stroke.modifiers.control,
        stroke.modifiers.alt,
        stroke.modifiers.shift,
        stroke.modifiers.platform,
    ];
    for (on, name) in held.into_iter().zip(System::CURRENT.modifier_names()) {
        if on {
            parts.push(name.to_owned());
        }
    }
    if !stroke.key.is_empty() {
        parts.push(Kbd::format(&Keystroke {
            modifiers: Modifiers::default(),
            key: stroke.key.clone(),
            key_char: None,
        }));
    }
    parts.join(divider)
}

/// The badge a shortcut is shown in: `Kbd`'s look, with the divider handed in.
#[derive(IntoElement)]
pub struct Keys {
    stroke: Keystroke,
    divider: SharedString,
}

impl Keys {
    pub fn new(stroke: Keystroke, divider: impl Into<SharedString>) -> Self {
        Self {
            stroke,
            divider: divider.into(),
        }
    }
}

impl RenderOnce for Keys {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().muted)
            .py_0p5()
            .px_1p5()
            .rounded(cx.theme().radius)
            .line_height(relative(1.2))
            .text_sm()
            .flex_shrink_0()
            .child(spelled(&self.stroke, &self.divider))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test code
mod tests {
    use super::*;

    #[test]
    fn the_divider_goes_between_the_keys_only_and_adds_nothing_else() {
        for text in ["cmd-ctrl-alt-o", "shift-pagedown", "cmd-enter", "alt-f12"] {
            let stroke = Keystroke::parse(text).unwrap();
            let spaced = spelled(&stroke, " + ");
            assert!(
                !spaced.starts_with(' ') && !spaced.ends_with(' '),
                "{spaced}"
            );
            assert_eq!(spaced.replace(" + ", ""), spelled(&stroke, ""), "{text}");
        }
        if cfg!(target_os = "macos") {
            let stroke = Keystroke::parse("cmd-ctrl-alt-o").unwrap();
            assert_eq!(spelled(&stroke, " + "), "⌃ + ⌥ + ⌘ + O");
        }
        let held = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: String::new(),
            key_char: None,
        };
        assert!(!spelled(&held, " + ").contains('+'));
    }
}
