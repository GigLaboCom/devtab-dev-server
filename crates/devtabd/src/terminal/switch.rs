//! The terminal's position (D79): one setting for the whole supervisor — `off`, `watch` (only watch), `allow`. The
//! person switches it (`devtab terminal`, the menu bar), and so may the extension's page (`SetBy::Page`); raising it
//! from `admin.sock` needs a caller the system said is not sandboxed (`admin::may_raise_terminal`). It is kept in
//! `terminal.json` (0600) — absent until it is first set — so that a restart of the supervisor keeps it. Made like
//! the pause of writing (`crate::pause`).

use devtab_companion_api::admin::TerminalPosition;
use devtab_companion_api::later::Word;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// The position until the person chooses one (the owner's question; D79: "not allowed" until he says).
pub const DEFAULT_POSITION: TerminalPosition = TerminalPosition::Off;

/// The problem `devtab status` and `devtab doctor` show for a `terminal.json` that cannot be read.
pub const UNREADABLE: &str =
    "terminal.json could not be read: the terminal stays off until `devtab terminal` sets it";

/// Who set the position last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetBy {
    /// `devtab terminal`.
    Terminal,
    /// The menu bar program.
    MenuBar,
    /// The extension's page (`terminal.setPosition`).
    Page,
    /// Nobody: the default.
    Default,
}

impl SetBy {
    pub fn as_str(self) -> &'static str {
        match self {
            SetBy::Terminal => "terminal",
            SetBy::MenuBar => "menu-bar",
            SetBy::Page => "page",
            SetBy::Default => "default",
        }
    }
}

/// Who set it, from a file: a later version's word is nobody this version knows, and changes nothing else.
pub fn set_by<'de, D: serde::Deserializer<'de>>(from: D) -> Result<SetBy, D::Error> {
    Ok(Word::<SetBy>::deserialize(from)?
        .known()
        .copied()
        .unwrap_or(SetBy::Default))
}

/// The position as kept in `terminal.json`, and nothing else: anything more in it may be a restriction of a later
/// version, so the terminal is off until the person sets the position again, which writes the file anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chosen {
    pub position: TerminalPosition,
    /// Milliseconds since the epoch; 0 for the default.
    pub since_ms: u64,
    #[serde(deserialize_with = "set_by")]
    pub by: SetBy,
}

/// What setting changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    pub before: TerminalPosition,
    pub after: TerminalPosition,
    /// Whether the switch moved.
    pub changed: bool,
    /// The position could not be kept on disk.
    pub warning: Option<String>,
    /// Sessions the move ended: the switch ends none itself; the supervisor counts what the sessions' rule did
    /// (`Supervisor::set_terminal_position`).
    pub ended: u32,
}

/// The switch.
pub struct TerminalSwitch {
    path: PathBuf,
    chosen: Mutex<Chosen>,
}

const DEFAULT: Chosen = Chosen {
    position: DEFAULT_POSITION,
    since_ms: 0,
    by: SetBy::Default,
};

impl TerminalSwitch {
    /// The switch as `terminal.json` left it: no file — [`DEFAULT_POSITION`] (by `Default`, since 0); a file that
    /// cannot be read — `Off`, with the problem for `devtab status`.
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let (chosen, problem) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Chosen>(&bytes) {
                Ok(c) => (c, None),
                Err(_) => (
                    Chosen {
                        position: TerminalPosition::Off,
                        ..DEFAULT
                    },
                    Some(UNREADABLE.to_owned()),
                ),
            },
            Err(_) => (DEFAULT, None),
        };
        (
            Self {
                path,
                chosen: Mutex::new(chosen),
            },
            problem,
        )
    }

    pub fn current(&self) -> Chosen {
        *self.chosen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the position; keeps it in terminal.json (0600, written as a new file renamed over the old). In memory at
    /// once even when the file cannot be written (then `warning`).
    pub fn set(&self, position: TerminalPosition, by: SetBy, now_ms: u64) -> Switched {
        let (Ok(s) | Err(s)) = self.set_within(position, by, now_ms, true);
        s
    }

    /// [`Self::set`], unless the move is a raise and `may_raise` is false: then nothing changes and `Err` says so.
    /// The position is compared and set under one lock, so that a lowering is never turned into a raise by a change
    /// that came in between.
    pub fn set_within(
        &self,
        position: TerminalPosition,
        by: SetBy,
        now_ms: u64,
        may_raise: bool,
    ) -> Result<Switched, Switched> {
        let mut chosen = self.chosen.lock().unwrap_or_else(PoisonError::into_inner);
        let before = chosen.position;
        if position > before && !may_raise {
            return Err(Switched {
                before,
                after: before,
                changed: false,
                warning: None,
                ended: 0,
            });
        }
        if before == position {
            return Ok(Switched {
                before,
                after: position,
                changed: false,
                warning: None,
                ended: 0,
            });
        }
        let next = Chosen {
            position,
            since_ms: now_ms,
            by,
        };
        *chosen = next;
        let warning = serde_json::to_vec(&next)
            .ok()
            .and_then(|bytes| crate::dirs::write_private(&self.path, &bytes).ok())
            .is_none()
            .then(|| {
                "terminal.json could not be written: the terminal's position lasts only until the companion stops"
                    .to_owned()
            });
        Ok(Switched {
            before,
            after: position,
            changed: true,
            warning,
            ended: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("devtabd-terminal-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("terminal.json")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_file_means_the_default() {
        let dir = Dir::new("none");
        let (switch, problem) = TerminalSwitch::load(dir.file());
        assert!(problem.is_none());
        assert_eq!(
            switch.current(),
            Chosen {
                position: TerminalPosition::Off,
                since_ms: 0,
                by: SetBy::Default
            }
        );
        assert_eq!(DEFAULT_POSITION, TerminalPosition::Off);
    }

    #[test]
    fn the_position_is_kept_in_its_file() {
        let dir = Dir::new("kept");
        let (switch, _) = TerminalSwitch::load(dir.file());
        let s = switch.set(TerminalPosition::Allow, SetBy::Terminal, 7);
        assert_eq!(
            s,
            Switched {
                before: TerminalPosition::Off,
                after: TerminalPosition::Allow,
                changed: true,
                warning: None,
                ended: 0
            }
        );
        let (again, problem) = TerminalSwitch::load(dir.file());
        assert!(problem.is_none());
        assert_eq!(
            again.current(),
            Chosen {
                position: TerminalPosition::Allow,
                since_ms: 7,
                by: SetBy::Terminal
            }
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.file()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Nothing but the position in the file.
        let kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({"position": "allow", "sinceMs": 7, "by": "terminal"})
        );
        assert!(again.set(TerminalPosition::Watch, SetBy::Page, 9).changed);
        let (third, _) = TerminalSwitch::load(dir.file());
        let c = third.current();
        assert_eq!(
            (c.position, c.since_ms, c.by),
            (TerminalPosition::Watch, 9, SetBy::Page)
        );
        // What `devtab terminal status` says of it.
        let shown = devtab_companion_api::admin::TerminalShown {
            position: c.position,
            since_ms: c.since_ms,
            by: c.by.as_str().to_owned(),
            changed: false,
            ended: 0,
            sessions: Vec::new(),
            warning: None,
            lost_after: None,
        };
        assert!(
            shown
                .sentence("14:05")
                .ends_with("set by the extension's page."),
            "{}",
            shown.sentence("14:05")
        );
    }

    #[test]
    fn an_unreadable_file_keeps_it_off() {
        let dir = Dir::new("unreadable");
        std::fs::write(dir.file(), b"not json").unwrap();
        let (switch, problem) = TerminalSwitch::load(dir.file());
        assert_eq!(switch.current().position, TerminalPosition::Off);
        assert_eq!(problem.as_deref(), Some(UNREADABLE));
        // A field the file may not have is not read either.
        std::fs::write(
            dir.file(),
            br#"{"position":"allow","sinceMs":7,"by":"terminal","lostAfter":"1h"}"#,
        )
        .unwrap();
        let (switch, problem) = TerminalSwitch::load(dir.file());
        assert_eq!(switch.current().position, TerminalPosition::Off);
        assert!(problem.is_some());
    }

    #[test]
    fn setting_the_same_changes_nothing() {
        let dir = Dir::new("same");
        let (switch, _) = TerminalSwitch::load(dir.file());
        let s = switch.set(TerminalPosition::Off, SetBy::Terminal, 5);
        assert!(!s.changed && s.warning.is_none());
        assert!(!dir.file().exists(), "the default is not written");
        assert_eq!(switch.current().by, SetBy::Default);
        assert!(
            switch
                .set(TerminalPosition::Allow, SetBy::Terminal, 6)
                .changed
        );
        let modified = std::fs::metadata(dir.file()).unwrap().modified().unwrap();
        let bytes = std::fs::read(dir.file()).unwrap();
        let s = switch.set(TerminalPosition::Allow, SetBy::MenuBar, 8);
        assert!(!s.changed);
        assert_eq!(
            std::fs::metadata(dir.file()).unwrap().modified().unwrap(),
            modified
        );
        assert_eq!(std::fs::read(dir.file()).unwrap(), bytes);
        assert_eq!(switch.current().since_ms, 6);
    }

    #[test]
    fn without_the_right_to_raise_only_a_lowering_moves_it() {
        let dir = Dir::new("within");
        let (switch, _) = TerminalSwitch::load(dir.file());
        for wanted in [TerminalPosition::Watch, TerminalPosition::Allow] {
            let refused = switch
                .set_within(wanted, SetBy::Terminal, 1, false)
                .unwrap_err();
            assert_eq!(
                (refused.before, refused.after, refused.changed),
                (TerminalPosition::Off, TerminalPosition::Off, false)
            );
        }
        assert!(!dir.file().exists());
        assert!(
            switch
                .set(TerminalPosition::Allow, SetBy::Terminal, 2)
                .changed
        );
        let lowered = switch
            .set_within(TerminalPosition::Watch, SetBy::Terminal, 3, false)
            .unwrap();
        assert!(lowered.changed && lowered.after == TerminalPosition::Watch);
        assert!(
            switch
                .set_within(TerminalPosition::Allow, SetBy::Terminal, 4, false)
                .is_err()
        );
        assert!(
            switch
                .set_within(TerminalPosition::Watch, SetBy::Terminal, 5, false)
                .is_ok_and(|s| !s.changed)
        );
    }

    #[test]
    fn a_file_that_cannot_be_written_keeps_the_position_in_memory() {
        let dir = Dir::new("unwritable");
        let (switch, _) = TerminalSwitch::load(dir.0.join("missing-folder").join("terminal.json"));
        let s = switch.set(TerminalPosition::Watch, SetBy::Terminal, 3);
        assert!(s.changed && s.warning.is_some());
        assert_eq!(switch.current().position, TerminalPosition::Watch);
    }

    #[test]
    fn who_set_it_may_be_a_later_version_s_word() {
        let dir = Dir::new("later-by");
        std::fs::write(
            dir.file(),
            br#"{"position":"allow","sinceMs":7,"by":"a-later-one"}"#,
        )
        .unwrap();
        let (switch, problem) = TerminalSwitch::load(dir.file());
        assert_eq!(problem, None);
        assert_eq!(switch.current().position, TerminalPosition::Allow);
        assert_eq!(switch.current().by, SetBy::Default);
    }
}
