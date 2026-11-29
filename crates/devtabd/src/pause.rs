//! The pause of writing (§3, §9.1): one switch for the whole supervisor. While it is on, every method of the
//! allowlist's `PAUSED_WRITES` answers `paused` before its handler runs (`api::call`), and any other write path asks
//! [`Pause::on`]. The page may switch it on (`companion.pause`: it only takes rights away), only the terminal
//! switches it off (`devtab resume`). It is kept in `pause.json` (0600) — absent when writing is on — so that a
//! restart of the supervisor keeps it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// Who paused writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PausedBy {
    /// `devtab pause`.
    Terminal,
    /// The page's `companion.pause`.
    Browser,
}

impl PausedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            PausedBy::Terminal => "terminal",
            PausedBy::Browser => "browser",
        }
    }
}

/// A pause as kept in `pause.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Paused {
    pub since_ms: u64,
    pub by: PausedBy,
}

/// What switching changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    /// The pause now (on pause) or the pause that ended (on resume); `None`: there was none to end.
    pub pause: Option<Paused>,
    /// Whether the switch moved.
    pub changed: bool,
    /// The state could not be kept on disk.
    pub warning: Option<String>,
}

/// The switch.
pub struct Pause {
    path: PathBuf,
    on: AtomicBool,
    state: Mutex<Option<Paused>>,
}

impl Pause {
    /// The switch as `pause.json` left it. A file that is there but cannot be read keeps writing paused (by the
    /// terminal, since the epoch): the second value is the problem to tell the person.
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let (state, problem) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Paused>(&bytes) {
                Ok(p) => (Some(p), None),
                Err(_) => (
                    Some(Paused {
                        since_ms: 0,
                        by: PausedBy::Terminal,
                    }),
                    Some(
                        "pause.json could not be read: writing stays paused until `devtab resume`"
                            .to_owned(),
                    ),
                ),
            },
            Err(_) => (None, None),
        };
        (
            Self {
                path,
                on: AtomicBool::new(state.is_some()),
                state: Mutex::new(state),
            },
            problem,
        )
    }

    /// Whether writing is paused.
    pub fn on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// The pause, if writing is paused.
    pub fn current(&self) -> Option<Paused> {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Pauses writing (an existing pause is kept as it is). Paused in memory at once, even when the file cannot be
    /// written (then `warning` says it lasts only until the supervisor stops).
    pub fn pause(&self, by: PausedBy, now_ms: u64) -> Switched {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(p) = *state {
            return Switched {
                pause: Some(p),
                changed: false,
                warning: None,
            };
        }
        let p = Paused {
            since_ms: now_ms,
            by,
        };
        *state = Some(p);
        self.on.store(true, Ordering::SeqCst);
        let warning = serde_json::to_vec(&p)
            .ok()
            .and_then(|bytes| crate::dirs::write_private(&self.path, &bytes).ok())
            .is_none()
            .then(|| {
                "pause.json could not be written: writing is paused only until the companion stops"
                    .to_owned()
            });
        Switched {
            pause: Some(p),
            changed: true,
            warning,
        }
    }

    /// Turns writing on again. Writing stays paused when `pause.json` cannot be removed (a restart would pause
    /// again): `Err` with the reason.
    pub fn resume(&self) -> Result<Switched, String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(p) = *state else {
            return Ok(Switched {
                pause: None,
                changed: false,
                warning: None,
            });
        };
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err(
                    "pause.json could not be removed: writing stays paused; check the state folder's permissions (`devtab doctor`)"
                        .to_owned(),
                );
            }
        }
        *state = None;
        self.on.store(false, Ordering::SeqCst);
        Ok(Switched {
            pause: Some(p),
            changed: true,
            warning: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_kept_in_its_file_and_an_unreadable_file_keeps_writing_paused() {
        let dir = std::env::temp_dir().join(format!("devtabd-pause-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pause.json");
        let _ = std::fs::remove_file(&path);
        let (pause, problem) = Pause::load(path.clone());
        assert!(!pause.on() && problem.is_none());
        let s = pause.pause(PausedBy::Browser, 7);
        assert!(s.changed && s.warning.is_none());
        assert!(!pause.pause(PausedBy::Terminal, 9).changed);
        let (again, _) = Pause::load(path.clone());
        assert_eq!(
            again.current(),
            Some(Paused {
                since_ms: 7,
                by: PausedBy::Browser
            })
        );
        let ended = again.resume().unwrap();
        assert!(ended.changed && !again.on() && !path.exists());
        assert!(!again.resume().unwrap().changed);
        std::fs::write(&path, b"not json").unwrap();
        let (broken, problem) = Pause::load(path.clone());
        assert!(broken.on() && problem.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
