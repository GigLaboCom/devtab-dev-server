//! `update-state.json` in the state folder: what the update remembers between runs (spec §1.3, §3 step 4, §4.1).
//!
//! ```json
//! {
//!   "highest_installed": "0.2.0",
//!   "refused_versions": [{ "version": "0.2.1", "reason": "health", "at_ms": 1765000000000 }],
//!   "last_check": { "at_ms": 1765000000000, "source": "github", "fell_over": "timeout" },
//!   "waiting": { "version": "0.2.2", "file": "devtab-0.2.2-macos-arm64.tar.gz", "source": "github", "fell_over": "timeout" },
//!   "handed": { "from": "0.2.0", "to": "0.2.2", "at_ms": 1765000000000, "by": "companion" },
//!   "told": "0.2.2"
//! }
//! ```
//!
//! - `highest_installed`: the highest version this installation installed itself — nothing below it is offered, even
//!   by hand (the guard against a downgrade). It only rises.
//! - `refused_versions`: versions this installation rolled back; an automatic check passes them over. One installed
//!   after all (by hand) goes from the list.
//! - `last_check`: the last check a source answered, which source, and why the first was left when it was.
//! - `waiting`: the version found and not yet installed, and the source it came from.
//! - `handed`: the supervisor handed over to its helper, from which version to which; the next start says how it
//!   ended (the journal's `update-install` or `update-rollback`) and removes it.
//! - `told`: the last version the person was told of, so that each is told once.
//!
//! Written as the companion writes its other state files: a temporary file beside it (0600), flushed, renamed over
//! it. Fields this version does not know — a newer version's, after a rollback — are kept as they are.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Platform;
use crate::Version;
use crate::check::{Outcome, Verdict, Wanted};
use crate::endpoints::SourceId;

/// The file's name in the state folder.
pub const STATE_FILE: &str = "update-state.json";

/// What the update remembers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest_installed: Option<Version>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_versions: Vec<RefusedVersion>,
    /// This one and `waiting` are made again by the next check: a part of a later version's shape is none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "devtab_companion_api::later::or_none"
    )]
    pub last_check: Option<LastCheck>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "devtab_companion_api::later::or_none"
    )]
    pub waiting: Option<Waiting>,
    /// The hand-over the supervisor made, read by the next start: running `to`, the version was installed; running
    /// `from`, it was taken back. Then it goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed: Option<Handed>,
    /// The version the person was last told of (in the mode `notify`, or by an installation that does not install
    /// itself): each version is told once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told: Option<Version>,
    /// The version a page last asked to restart into (`update.restart`): a page asks once per version, across
    /// restarts too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_restarted: Option<Version>,
    /// Fields of a newer version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// A version this installation rolled back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedVersion {
    pub version: Version,
    /// Why, in the journal's word.
    pub reason: String,
    pub at_ms: u64,
}

/// The last check a source answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastCheck {
    pub at_ms: u64,
    pub source: StateSource,
    /// Why the first source was left, when it was ([`crate::Reason::code`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_over: Option<String>,
}

/// The version found and not yet installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub version: Version,
    pub file: String,
    pub source: StateSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_over: Option<String>,
}

/// A hand-over to the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handed {
    pub from: Version,
    pub to: Version,
    pub at_ms: u64,
    /// Who asked: `companion` (the mode `auto` at a quiet moment), `devtab` or `menu-bar`.
    pub by: String,
}

/// A source as the file names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StateSource {
    Service,
    Github,
}

impl From<SourceId> for StateSource {
    fn from(source: SourceId) -> Self {
        match source {
            SourceId::Service => StateSource::Service,
            SourceId::Github => StateSource::Github,
        }
    }
}

impl From<StateSource> for SourceId {
    fn from(source: StateSource) -> Self {
        match source {
            StateSource::Service => SourceId::Service,
            StateSource::Github => SourceId::Github,
        }
    }
}

/// Why `update-state.json` could not be read. The caller decides; it never reads as empty silently, since an empty
/// state would lift the guard against a downgrade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    Io(io::ErrorKind),
    /// Not JSON, or not this shape.
    NotJson(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::Io(kind) => write!(f, "{STATE_FILE} could not be read: {kind:?}"),
            StateError::NotJson(why) => write!(f, "{STATE_FILE} is not readable: {why}"),
        }
    }
}

impl std::error::Error for StateError {}

impl UpdateState {
    /// `<state>/update-state.json`.
    pub fn path(state: &Path) -> PathBuf {
        state.join(STATE_FILE)
    }

    /// The file in the state folder `state`; empty when there is none yet.
    pub fn read(state: &Path) -> Result<UpdateState, StateError> {
        match fs::read(UpdateState::path(state)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| StateError::NotJson(error.to_string())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(UpdateState::default()),
            Err(error) => Err(StateError::Io(error.kind())),
        }
    }

    /// Write it to the state folder `state`: a temporary file (0600), flushed, renamed over the file.
    pub fn write(&self, state: &Path) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        text.push('\n');
        let path = UpdateState::path(state);
        let temporary = state.join(format!(".{STATE_FILE}.{}.tmp", std::process::id()));
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let written = (|| {
            let mut file = devtab_companion_api::platform::with_mode(
                fs::OpenOptions::new().write(true).create_new(true),
                0o600,
            )
            .open(&temporary)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })();
        written
            .and_then(|()| fs::rename(&temporary, &path))
            .inspect_err(|_| {
                let _ = fs::remove_file(&temporary);
            })
    }

    /// What an automatic check (or one the person asked for) looks for, by this state.
    pub fn wanted(&self, running: Version, platform: Platform, automatic: bool) -> Wanted {
        Wanted {
            running,
            platform,
            highest_installed: self.highest_installed.clone(),
            rolled_back: self.rolled_back(),
            automatic,
        }
    }

    /// The versions this installation rolled back.
    pub fn rolled_back(&self) -> Vec<Version> {
        self.refused_versions
            .iter()
            .map(|refused| refused.version.clone())
            .collect()
    }

    /// A check's outcome at `at_ms`: when a source answered, the last check and its source; the version found, or
    /// none when nothing is newer. A check that failed changes nothing.
    pub fn checked(&mut self, outcome: &Outcome, at_ms: u64) {
        let Some(source) = outcome.answered_by() else {
            return;
        };
        // The first source was left for the one that answered.
        let second = matches!(outcome.asked.as_slice(), [_, last] if last.source == source);
        self.last_check = Some(LastCheck {
            at_ms,
            source: source.into(),
            fell_over: outcome
                .fell_over()
                .filter(|_| second)
                .map(|reason| reason.code()),
        });
        self.waiting = match &outcome.verdict {
            Verdict::Offer(offer) => Some(Waiting {
                version: offer.version.clone(),
                file: offer.file().to_owned(),
                source: offer.source.into(),
                fell_over: offer.fell_over.map(|reason| reason.code()),
            }),
            _ => None,
        };
    }

    /// `version` was installed: the highest installed rises to it (never falls), it no longer waits, and a refusal of
    /// it from before is over.
    pub fn installed(&mut self, version: &Version) {
        if self
            .highest_installed
            .as_ref()
            .is_none_or(|highest| version > highest)
        {
            self.highest_installed = Some(version.clone());
        }
        self.refused_versions
            .retain(|refused| refused.version != *version);
        if self.waiting.as_ref().is_some_and(|w| w.version == *version) {
            self.waiting = None;
        }
    }

    /// `version` was rolled back for `reason` at `at_ms`: an automatic check passes it over from now on.
    pub fn refuse(&mut self, version: &Version, reason: &str, at_ms: u64) {
        self.refused_versions
            .retain(|refused| refused.version != *version);
        self.refused_versions.push(RefusedVersion {
            version: version.clone(),
            reason: reason.to_owned(),
            at_ms,
        });
        if self.waiting.as_ref().is_some_and(|w| w.version == *version) {
            self.waiting = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Asked, Offer};
    use crate::fetch::Reason;
    use crate::testing::{Release, TempDir, https_endpoints};

    #[test]
    fn no_file_is_an_empty_state() {
        let dir = TempDir::new("state-none");
        assert_eq!(UpdateState::read(dir.path()), Ok(UpdateState::default()));
    }

    /// Written and read again; 0600; the temporary file gone; the names the specification gives.
    #[test]
    fn the_state_round_trips_in_its_file() {
        let dir = TempDir::new("state-round");
        let mut state = UpdateState::default();
        state.installed(&Version::new(0, 2, 0));
        state.refuse(&Version::new(0, 2, 1), "health", 7);
        state.last_check = Some(LastCheck {
            at_ms: 9,
            source: StateSource::Github,
            fell_over: Some("timeout".into()),
        });
        state.write(dir.path()).expect("written");
        assert_eq!(UpdateState::read(dir.path()), Ok(state.clone()));
        let text = fs::read_to_string(UpdateState::path(dir.path())).unwrap();
        for name in [
            "\"highest_installed\": \"0.2.0\"",
            "\"refused_versions\"",
            "\"last_check\"",
            "\"source\": \"github\"",
            "\"fell_over\": \"timeout\"",
        ] {
            assert!(text.contains(name), "{name} in {text}");
        }
        let meta = fs::metadata(UpdateState::path(dir.path())).unwrap();
        assert_eq!(
            devtab_companion_api::platform::mode_bits(&meta) & 0o777,
            0o600
        );
        let names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [STATE_FILE]);
        // Written again over itself.
        state.installed(&Version::new(0, 3, 0));
        state.write(dir.path()).unwrap();
        assert_eq!(
            UpdateState::read(dir.path()).unwrap().highest_installed,
            Some(Version::new(0, 3, 0))
        );
    }

    /// A newer version's fields survive this version's write.
    #[test]
    fn fields_this_version_does_not_know_are_kept() {
        let dir = TempDir::new("state-other");
        fs::write(
            UpdateState::path(dir.path()),
            r#"{"highest_installed":"0.2.0","channel_seen":"beta","future":{"a":1}}"#,
        )
        .unwrap();
        let mut state = UpdateState::read(dir.path()).unwrap();
        assert_eq!(state.other.len(), 2);
        state.installed(&Version::new(0, 2, 1));
        state.write(dir.path()).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(UpdateState::path(dir.path())).unwrap())
                .unwrap();
        assert_eq!(value["channel_seen"], "beta");
        assert_eq!(value["future"]["a"], 1);
        assert_eq!(value["highest_installed"], "0.2.1");
    }

    /// A file that is not the state is an error, never an empty state: that would lift the guard.
    #[test]
    fn a_state_that_is_not_json_is_refused() {
        let dir = TempDir::new("state-bad");
        for text in ["", "{", "[]", r#"{"highest_installed":"two"}"#] {
            fs::write(UpdateState::path(dir.path()), text).unwrap();
            assert!(
                matches!(UpdateState::read(dir.path()), Err(StateError::NotJson(_))),
                "{text}"
            );
        }
        // The last check and the version that waits come again with the next check: one of a later version's shape is
        // none, and the guard stays.
        fs::write(
            UpdateState::path(dir.path()),
            r#"{"highest_installed":"0.3.0","last_check":{"at_ms":1,"source":"ftp"},"waiting":{"a":1}}"#,
        )
        .unwrap();
        let read = UpdateState::read(dir.path()).unwrap();
        assert_eq!(read.highest_installed, Some("0.3.0".parse().unwrap()));
        assert!(read.last_check.is_none() && read.waiting.is_none());
        let file = TempDir::new("state-file");
        let not_a_folder = file.path().join("x");
        fs::write(&not_a_folder, "x").unwrap();
        let read = UpdateState::read(&not_a_folder);
        if cfg!(windows) {
            // Windows says "path not found" below a file, as below no folder at all: no state. The guard is not
            // lifted by it: where the state folder is no folder there are no programs either, and nothing is kept.
            assert!(read.is_ok_and(|s| s.highest_installed.is_none()));
        } else {
            assert!(matches!(read, Err(StateError::Io(_))));
        }
        assert!(UpdateState::default().write(&not_a_folder).is_err());
    }

    /// The highest installed only rises; a rolled-back version is remembered once and no longer waits.
    #[test]
    fn the_highest_installed_only_rises() {
        let mut state = UpdateState::default();
        state.installed(&Version::new(0, 3, 0));
        state.installed(&Version::new(0, 2, 0));
        assert_eq!(state.highest_installed, Some(Version::new(0, 3, 0)));
        state.waiting = Some(Waiting {
            version: Version::new(0, 4, 0),
            file: "f".into(),
            source: StateSource::Service,
            fell_over: None,
        });
        state.refuse(&Version::new(0, 4, 0), "health", 1);
        state.refuse(&Version::new(0, 4, 0), "health", 2);
        assert_eq!(state.waiting, None);
        assert_eq!(state.rolled_back(), [Version::new(0, 4, 0)]);
        assert_eq!(state.refused_versions[0].at_ms, 2);
        let wanted = state.wanted(Version::new(0, 3, 0), Platform::LinuxX64, true);
        assert_eq!(wanted.highest_installed, Some(Version::new(0, 3, 0)));
        assert_eq!(wanted.rolled_back, [Version::new(0, 4, 0)]);
        assert!(wanted.automatic);
    }

    /// A version taken back and then installed by hand is not among the refused any more; another one stays.
    #[test]
    fn an_installed_version_is_refused_no_more() {
        let mut state = UpdateState::default();
        state.refuse(&Version::new(0, 4, 0), "not-healthy", 1);
        state.refuse(&Version::new(0, 5, 0), "not-healthy", 2);
        state.installed(&Version::new(0, 4, 0));
        assert_eq!(state.rolled_back(), [Version::new(0, 5, 0)]);
        assert_eq!(state.highest_installed, Some(Version::new(0, 4, 0)));
    }

    /// A check remembers its source and why the first was left; the version found waits; nothing newer clears it; a
    /// failed check changes nothing.
    #[test]
    fn a_check_is_remembered_with_its_source() {
        let release = Release::new("0.2.0", Platform::LinuxX64, b"x");
        let offer = Offer {
            version: Version::new(0, 2, 0),
            platform: Platform::LinuxX64,
            statement: release.statement(),
            sha256: release.sha256(),
            key: crate::testing::Signer::new().id(),
            source: SourceId::Github,
            location: https_endpoints().manifest_url().unwrap(),
            fell_over: Some(Reason::Timeout),
        };
        let asked = vec![
            Asked {
                source: SourceId::Service,
                failed: Some(Reason::Timeout),
            },
            Asked {
                source: SourceId::Github,
                failed: None,
            },
        ];
        let mut state = UpdateState::default();
        state.checked(
            &Outcome {
                verdict: Verdict::Offer(Box::new(offer)),
                asked: asked.clone(),
                refused: Vec::new(),
                held: None,
            },
            5,
        );
        assert_eq!(
            state.last_check,
            Some(LastCheck {
                at_ms: 5,
                source: StateSource::Github,
                fell_over: Some("timeout".into()),
            })
        );
        assert_eq!(
            state
                .waiting
                .as_ref()
                .map(|w| (w.version.to_string(), w.source, w.fell_over.clone())),
            Some((
                "0.2.0".to_owned(),
                StateSource::Github,
                Some("timeout".to_owned())
            ))
        );

        let failed = Outcome {
            verdict: Verdict::Failed,
            asked: asked.clone(),
            refused: Vec::new(),
            held: None,
        };
        let before = state.clone();
        state.checked(&failed, 6);
        assert_eq!(state, before);

        state.checked(
            &Outcome {
                verdict: Verdict::NothingNewer {
                    source: SourceId::Service,
                },
                asked: vec![Asked {
                    source: SourceId::Service,
                    failed: None,
                }],
                refused: Vec::new(),
                held: None,
            },
            7,
        );
        assert_eq!(state.waiting, None);
        assert_eq!(
            state.last_check,
            Some(LastCheck {
                at_ms: 7,
                source: StateSource::Service,
                fell_over: None,
            })
        );
        assert_eq!(SourceId::from(StateSource::Github), SourceId::Github);
    }
}
