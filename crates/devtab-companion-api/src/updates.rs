//! The companion's update as `admin.sock` shows it to the person's programs (`devtab update …`, `devtab status`, the
//! menu bar's items and its submenu Updates). Words and versions only: no path, no address with parameters, no
//! file of the person's. The page has none of these requests; what it may ask of the update comes later and never
//! changes the mode, the channel or the source.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `[update] mode` (`devtab update mode`, the menu bar's submenu Updates).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Checks once a day, downloads and prepares a newer version, and installs it when no terminal session is busy.
    #[default]
    Auto,
    /// Checks once a day, downloads and prepares a newer version, tells the person once, and installs it only when
    /// asked.
    Notify,
    /// Asks nothing unless the person does (`devtab update`, "Check for Updates…").
    Off,
}

impl UpdateMode {
    pub const ALL: [UpdateMode; 3] = [UpdateMode::Auto, UpdateMode::Notify, UpdateMode::Off];

    /// The word of the file, the command and the journal.
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateMode::Auto => "auto",
            UpdateMode::Notify => "notify",
            UpdateMode::Off => "off",
        }
    }

    /// `auto`, `notify` or `off`, in any case, white space around allowed; `None` for anything else.
    pub fn parse(text: &str) -> Option<UpdateMode> {
        let text = text.trim();
        UpdateMode::ALL
            .into_iter()
            .find(|mode| mode.as_str().eq_ignore_ascii_case(text))
    }
}

/// What holds an installation back: the quiet moment has not come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWaits {
    /// Terminal sessions whose shell runs another program.
    pub sessions: u32,
    /// Projects with a git operation running (commit, rollback, undo, push, fetch, pull).
    pub git: u32,
    /// A confirmation waits for the person's answer.
    pub confirmation: bool,
    /// The person typed into a session of the page, or the page asked to write, within the last ten minutes: a
    /// shell at its prompt is not busy, and the person may be between two commands.
    #[serde(default)]
    pub page_active: bool,
}

impl UpdateWaits {
    /// Nothing holds it: the quiet moment.
    pub fn is_empty(&self) -> bool {
        self.sessions == 0 && self.git == 0 && !self.confirmation && !self.page_active
    }

    /// "2 busy terminal sessions", "a git operation", "a confirmation", joined with "and".
    pub fn words(&self) -> String {
        let mut parts = Vec::new();
        match self.sessions {
            0 => {}
            1 => parts.push("1 busy terminal session".to_owned()),
            n => parts.push(format!("{n} busy terminal sessions")),
        }
        match self.git {
            0 => {}
            1 => parts.push("a git operation".to_owned()),
            n => parts.push(format!("{n} git operations")),
        }
        if self.confirmation {
            parts.push("a confirmation".to_owned());
        }
        if self.page_active {
            parts.push("10 quiet minutes in the page".to_owned());
        }
        match parts.as_slice() {
            [] => "nothing".to_owned(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }
}

/// A source as the person reads it.
pub fn source_words(source: &str) -> &'static str {
    match source {
        "github" => "GitHub",
        _ => "the release service",
    }
}

/// The update in one line: `devtab status`, `devtab doctor` and the menu bar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLine {
    pub mode: UpdateMode,
    /// GitHub is asked first (`[update] source = "github"` or `DEVTAB_UPDATE_SOURCE=github`): the menu bar's "Prefer
    /// GitHub".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prefer_github: bool,
    /// What it does with a newer version: `found` (verified, not downloaded), `downloading`, `ready` (downloaded,
    /// unpacked and checked), `installing`; absent while no newer version is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The newer version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Where it came from: `service` or `github`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Why this installation never installs a version itself (`development`, `not-this-install`, `not-writable`,
    /// `no-service-manager`, `not-signed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never: Option<String>,
    /// What the installation waits for, while a ready version waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<UpdateWaits>,
    /// When a source last answered a check (milliseconds since the epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<u64>,
    /// When the last check failed, if it failed after the last one a source answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_ms: Option<u64>,
    /// Why this build checks nothing: `no-keys`, `no-addresses`, `bad-address`, `no-build`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

impl UpdateLine {
    /// "Updates: auto · 0.2.1 ready (GitHub), waits for 2 busy terminal sessions" and the other states.
    pub fn words(&self) -> String {
        let mode = self.mode.as_str();
        if let Some(why) = &self.unavailable {
            return format!("Updates: none in this build ({})", unavailable_words(why));
        }
        let from = self
            .source
            .as_deref()
            .map_or_default(|s| format!(" ({})", source_words(s)));
        match (self.state.as_deref(), self.version.as_deref()) {
            (Some("installing"), Some(v)) => format!("Updates: installing {v}"),
            (Some("downloading"), Some(v)) => format!("Updates: {mode} · downloading {v}{from}"),
            (Some(_), Some(v)) if self.never.is_some() => {
                format!("Updates: {mode} · {v} is available{from}; install it by hand")
            }
            (Some("ready"), Some(v)) => match (self.mode, &self.waits_for) {
                (UpdateMode::Auto, Some(waits)) if !waits.is_empty() => {
                    format!(
                        "Updates: auto · {v} ready{from}, waits for {}",
                        waits.words()
                    )
                }
                (UpdateMode::Auto, _) => format!("Updates: auto · {v} ready{from}, installs now"),
                _ => format!("Updates: {mode} · {v} ready{from}: `devtab update` installs it"),
            },
            (Some(_), Some(v)) => format!("Updates: {mode} · {v} is available{from}"),
            _ if self.failed_ms.is_some() => {
                format!("Updates: {mode} · the last check failed: `devtab update --check`")
            }
            _ if self.mode == UpdateMode::Off => {
                "Updates: off — run `devtab update --check` to check".to_owned()
            }
            _ if self.checked_ms.is_some() => format!("Updates: {mode} · no newer version"),
            _ => format!("Updates: {mode} · not checked yet"),
        }
    }
}

/// Why a build checks nothing, in words.
pub fn unavailable_words(code: &str) -> &'static str {
    match code {
        "no-keys" => "it carries no update key",
        "no-addresses" => "it was given no update address",
        "bad-address" => "its update address is not one",
        "no-build" => "no release is built for this system",
        _ => "it cannot check",
    }
}

/// `update-status` (`devtab update status`): the settings and where each comes from, what the build was given, the
/// state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateShown {
    pub line: UpdateLine,
    /// The running version.
    pub running: String,
    /// Where the mode comes from: `config` or `default`.
    pub mode_from: String,
    /// `stable` or `beta` (a beta setting offers what `stable` offers while no beta is built).
    pub channel: String,
    pub channel_from: String,
    /// `auto` (the release service first) or `github` (GitHub first).
    pub source: String,
    /// `env` (`DEVTAB_UPDATE_SOURCE`), `config` or `default`.
    pub source_from: String,
    /// What the settings say that was not understood, in sentences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub built: UpdateBuilt,
    /// Whether the requests go through the proxy the environment snapshot names (`devtab env capture`).
    pub proxy: bool,
    /// The source of the last check a source answered, and why the first was left when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_over: Option<String>,
    /// The highest version this installation installed itself: nothing below it is offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest_installed: Option<String>,
    /// Versions this installation took back, with why: an automatic check passes them over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_versions: Vec<UpdateRefusedVersion>,
}

/// A version this installation took back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRefusedVersion {
    pub version: String,
    pub reason: String,
    pub at_ms: u64,
}

/// What the build was given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBuilt {
    /// The release workflow's build (`DEVTAB_RELEASE=1`).
    pub release: bool,
    /// The release service's host, when the build was given its base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// The GitHub repository (`<owner>/<name>`), when the build was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    /// How many update keys the build carries.
    pub keys: usize,
    /// A debug build pointed at a loopback stand-in (`DEVTAB_UPDATE_BASE`): its port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loopback: Option<u16>,
}

/// One source asked by a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAsked {
    pub source: String,
    /// Why it was left, or gave nothing (`timeout`, `dns`, `http-503`, `rate-limited`, `bad-body`, `refused`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// A newer version a source announced and the check did not offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePassed {
    pub version: String,
    pub source: String,
    /// `signature`, `key`, `platform`, `downgrade`, `rolled-back`, …
    pub why: String,
}

/// `update-check` (`devtab update --check`, "Check for Updates…") and the page's `update.check`: what the sources
/// answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateChecked {
    /// The running version.
    pub running: String,
    /// `newer`, `nothing-newer`, `failed` (no source answered) or `refused` (nothing was asked: see `refusal`).
    pub verdict: String,
    /// The newer version, verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The source the answer rests on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Why the first source was left for the second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_over: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<UpdateAsked>,
    /// Newer versions refused: their signature, key, platform.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<UpdatePassed>,
    /// The newest verified version held back (below the highest installed, or taken back before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<UpdatePassed>,
    /// Why nothing was asked (`no-keys`, `no-addresses`, …), with the sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_words: Option<String>,
    /// Why this installation does not install a newer version itself, when it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never_words: Option<String>,
}

impl UpdateChecked {
    /// The exit code of `devtab update --check`: 0 nothing newer, 1 a newer version, 2 the check failed or was
    /// refused.
    pub fn exit_code(&self) -> u8 {
        match self.verdict.as_str() {
            "nothing-newer" => 0,
            "newer" => 1,
            _ => 2,
        }
    }
}

/// `update` (`devtab update`, the menu bar's "Restart to Update"): what was done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStarted {
    /// `nothing-newer`: nothing to install; `handed-over`: the companion leaves now and its helper installs
    /// `version`.
    pub outcome: String,
    pub running: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// A version this installation took back, as a page sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTakenBack {
    pub version: String,
    /// `not-healthy` (it did not answer with its server running in time), `restart-failed`, `swap-failed` or
    /// `interrupted` (its helper stopped halfway).
    pub reason: String,
    /// When, in milliseconds since the epoch.
    pub at_ms: u64,
}

/// `update.status` and the data of `update.changed`: what a page may know of the companion's update. Words, versions
/// and times only — no path, no address, no host the build was given, no file name. Every setting is read-only here:
/// the person changes it with the command beside it (`devtab update mode|channel|source`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePageStatus {
    /// The running version.
    pub running: String,
    pub mode: UpdateMode,
    /// Where the mode comes from: `config` (`devtab update mode`) or `default`.
    pub mode_from: String,
    /// `stable` or `beta` (a beta setting offers the stable versions while no beta is published).
    pub channel: String,
    pub channel_from: String,
    /// `auto` (the release service first) or `github` (GitHub first).
    pub source: String,
    /// `env` (`DEVTAB_UPDATE_SOURCE` in the companion's environment), `config` or `default`.
    pub source_from: String,
    /// What the update does with a newer version: `found` (verified, not downloaded), `downloading`, `ready`
    /// (downloaded, unpacked and checked), `installing`; absent while no newer version is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The newer version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Where it came from: `service` or `github`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_source: Option<String>,
    /// What a ready version waits for (the mode `auto` installs it once nothing does).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<UpdateWaits>,
    /// When a source last answered a check, and which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_source: Option<String>,
    /// Why the first source was left for the other at that check (`timeout`, `dns`, `http-503`, `rate-limited`,
    /// `bad-body`, `refused`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fell_over: Option<String>,
    /// When the last check failed, if it failed after the last one a source answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_ms: Option<u64>,
    /// Why this installation never installs a version itself: `development`, `not-this-install`, `not-writable`,
    /// `no-service-manager`, `not-signed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub never: Option<String>,
    /// Why this build checks nothing: `no-keys`, `no-addresses`, `bad-address`, `no-build`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Versions this installation took back; none is installed again by itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_back: Vec<UpdateTakenBack>,
    /// Whether `update.restart` would hand over now: a version is ready, this installation installs itself, and no
    /// page asked for this version yet (busy sessions aside: `waitsFor`).
    pub restartable: bool,
}

/// `update.restart`'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateRestartParams {
    /// End terminal sessions that run programs (and do not wait for a git operation or a confirmation): send it
    /// only after the person said yes in the page's own window.
    #[serde(default)]
    pub end_busy_sessions: bool,
}

/// `update.restart`'s answer: the companion leaves for its helper after this answer and the event
/// `companion.restarting`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateRestarting {
    /// The version it restarts into.
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_three_words() {
        for mode in UpdateMode::ALL {
            assert_eq!(UpdateMode::parse(mode.as_str()), Some(mode));
            assert_eq!(
                serde_json::to_value(mode).unwrap(),
                serde_json::json!(mode.as_str())
            );
        }
        assert_eq!(UpdateMode::parse(" Notify "), Some(UpdateMode::Notify));
        assert_eq!(UpdateMode::parse("of"), None);
        assert_eq!(UpdateMode::default(), UpdateMode::Auto);
    }

    #[test]
    fn what_holds_an_installation_in_words() {
        let waits = |sessions, git, confirmation| UpdateWaits {
            sessions,
            git,
            confirmation,
            page_active: false,
        };
        assert!(waits(0, 0, false).is_empty());
        assert_eq!(waits(1, 0, false).words(), "1 busy terminal session");
        assert_eq!(waits(2, 0, false).words(), "2 busy terminal sessions");
        assert_eq!(
            waits(2, 1, false).words(),
            "2 busy terminal sessions and a git operation"
        );
        assert_eq!(
            waits(1, 2, true).words(),
            "1 busy terminal session, 2 git operations and a confirmation"
        );
        let typed = UpdateWaits {
            page_active: true,
            ..UpdateWaits::default()
        };
        assert!(!typed.is_empty());
        assert_eq!(typed.words(), "10 quiet minutes in the page");
    }

    /// The line of `devtab status` in each state.
    #[test]
    fn the_line_in_each_state() {
        let line = |change: &dyn Fn(&mut UpdateLine)| {
            let mut l = UpdateLine::default();
            change(&mut l);
            l.words()
        };
        assert_eq!(line(&|_| {}), "Updates: auto · not checked yet");
        assert_eq!(
            line(&|l| l.checked_ms = Some(1)),
            "Updates: auto · no newer version"
        );
        assert_eq!(
            line(&|l| l.mode = UpdateMode::Off),
            "Updates: off — run `devtab update --check` to check"
        );
        assert_eq!(
            line(&|l| {
                l.checked_ms = Some(1);
                l.failed_ms = Some(2);
            }),
            "Updates: auto · the last check failed: `devtab update --check`"
        );
        let ready = |l: &mut UpdateLine| {
            l.state = Some("ready".into());
            l.version = Some("0.2.1".into());
            l.source = Some("github".into());
        };
        assert_eq!(
            line(&|l| {
                ready(l);
                l.waits_for = Some(UpdateWaits {
                    sessions: 2,
                    ..UpdateWaits::default()
                });
            }),
            "Updates: auto · 0.2.1 ready (GitHub), waits for 2 busy terminal sessions"
        );
        assert_eq!(
            line(&ready),
            "Updates: auto · 0.2.1 ready (GitHub), installs now"
        );
        assert_eq!(
            line(&|l| {
                ready(l);
                l.mode = UpdateMode::Notify;
            }),
            "Updates: notify · 0.2.1 ready (GitHub): `devtab update` installs it"
        );
        assert_eq!(
            line(&|l| {
                ready(l);
                l.never = Some("no-service-manager".into());
            }),
            "Updates: auto · 0.2.1 is available (GitHub); install it by hand"
        );
        assert_eq!(
            line(&|l| {
                ready(l);
                l.state = Some("downloading".into());
                l.source = Some("service".into());
            }),
            "Updates: auto · downloading 0.2.1 (the release service)"
        );
        assert_eq!(
            line(&|l| {
                ready(l);
                l.state = Some("installing".into());
            }),
            "Updates: installing 0.2.1"
        );
        assert_eq!(
            line(&|l| l.unavailable = Some("no-keys".into())),
            "Updates: none in this build (it carries no update key)"
        );
    }

    #[test]
    fn a_checks_exit_code() {
        let checked = |verdict: &str| UpdateChecked {
            verdict: verdict.into(),
            ..UpdateChecked::default()
        };
        assert_eq!(checked("nothing-newer").exit_code(), 0);
        assert_eq!(checked("newer").exit_code(), 1);
        assert_eq!(checked("failed").exit_code(), 2);
        assert_eq!(checked("refused").exit_code(), 2);
    }
}
