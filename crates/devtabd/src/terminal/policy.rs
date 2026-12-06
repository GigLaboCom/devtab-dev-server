//! The seams of what the terminal's position does to the sessions and whose size a shared session takes
//! (`docs/replaceable-behaviors.md`).

use devtab_companion_api::admin::TerminalPosition;

pub trait PositionPolicy: Send + Sync {
    /// What a change of the position does to the sessions.
    fn on_change(&self, before: TerminalPosition, after: TerminalPosition) -> PositionEffect;
}

/// What a change of the position does: end the page's sessions, close the mirrors of `devtab run`, and turn typing
/// on or off for the attachments of the page's sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PositionEffect {
    pub end_page: bool,
    pub close_mirrors: bool,
    pub input: Option<bool>,
}

/// The default: `off` ends the page's sessions and closes the mirrors; `allow` to `watch` turns typing off; to
/// `allow` turns it on.
pub struct EndOnOff;

impl PositionPolicy for EndOnOff {
    fn on_change(&self, before: TerminalPosition, after: TerminalPosition) -> PositionEffect {
        match after {
            TerminalPosition::Off => PositionEffect {
                end_page: true,
                close_mirrors: true,
                input: None,
            },
            TerminalPosition::Allow if before != TerminalPosition::Allow => PositionEffect {
                input: Some(true),
                ..PositionEffect::default()
            },
            TerminalPosition::Watch if before == TerminalPosition::Allow => PositionEffect {
                input: Some(false),
                ..PositionEffect::default()
            },
            TerminalPosition::Allow | TerminalPosition::Watch => PositionEffect::default(),
        }
    }
}

pub trait SharedSizePolicy: Send + Sync {
    /// Whether a resize from this attachment applies.
    fn applies(&self, is_lead: bool) -> bool;
}

/// The default: only the lead's size applies — the attachment that typed last.
pub struct LatestInput;

impl SharedSizePolicy for LatestInput {
    fn applies(&self, is_lead: bool) -> bool {
        is_lead
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TerminalPosition::{Allow, Off, Watch};

    #[test]
    fn the_default_ends_on_off_and_turns_typing_with_allow() {
        let p = EndOnOff;
        for before in [Off, Watch, Allow] {
            let off = p.on_change(before, Off);
            assert!(off.end_page && off.close_mirrors && off.input.is_none());
        }
        assert_eq!(p.on_change(Allow, Watch).input, Some(false));
        assert_eq!(p.on_change(Watch, Allow).input, Some(true));
        assert_eq!(p.on_change(Off, Allow).input, Some(true));
        assert_eq!(p.on_change(Off, Watch), PositionEffect::default());
        assert_eq!(p.on_change(Allow, Allow), PositionEffect::default());
        assert!(LatestInput.applies(true) && !LatestInput.applies(false));
    }
}
