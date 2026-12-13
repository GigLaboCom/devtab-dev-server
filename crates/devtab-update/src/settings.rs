//! `[update]` of `config.toml` and `DEVTAB_UPDATE_SOURCE`: the mode, the channel and the order of the sources, where
//! each comes from, and what was not understood (spec §5.1).
//!
//! ```toml
//! [update]
//! mode = "auto"      # auto | notify | off
//! channel = "stable" # stable | beta
//! source = "auto"    # auto: the release service, then GitHub | github: GitHub, then the release service
//! ```
//!
//! A value that is not understood never stops the companion: it is said once in the journal and in `devtab update
//! status`, and the setting takes a value that neither installs by itself nor stops asking:
//!
//! - `mode`: `notify` — the person wrote something, so the default `auto` is not assumed, and `off` would stop the
//!   checks they did not ask to stop;
//! - `channel`: `stable`. `beta` is understood and offers exactly what `stable` offers while no beta is built (spec
//!   §10, question 7), said once;
//! - `source`: `auto` (spec §5.1), whether it came from the variable or the file.
//!
//! The section keeps keys it does not know (a newer version's, after a rollback), so that writing a setting does not
//! drop them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::endpoints::{SourceFrom, SourceSetting};

pub use devtab_companion_api::updates::UpdateMode as Mode;

/// `[update]` as the file has it: each value as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Keys this version does not know, kept as they are.
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

impl Section {
    /// Nothing set: the section is not written.
    pub fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self.channel.is_none()
            && self.source.is_none()
            && self.other.is_empty()
    }
}

/// `[update] channel`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Channel {
    #[default]
    Stable,
    /// Understood, and offers what `stable` offers while no beta is built.
    Beta,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Stable, Channel::Beta];

    pub fn key(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
        }
    }

    /// `stable` or `beta`, in any case, white space around allowed.
    pub fn parse(text: &str) -> Option<Channel> {
        let text = text.trim();
        Channel::ALL
            .into_iter()
            .find(|channel| channel.key().eq_ignore_ascii_case(text))
    }
}

/// A value of the settings that was not understood, or not built yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// `mode` is not `auto`, `notify` or `off`: `notify` is used.
    Mode,
    /// `channel` is not `stable` or `beta`: `stable` is used.
    Channel,
    /// `channel = "beta"`: no beta is built yet, so it offers what `stable` offers.
    Beta,
    /// `source` (the file's, or `DEVTAB_UPDATE_SOURCE` when it is `from`) is not `auto` or `github`: `auto` is used.
    Source(SourceFrom),
}

impl Warning {
    /// The setting it is about: `mode`, `channel` or `source`.
    pub fn what(&self) -> &'static str {
        match self {
            Warning::Mode => "mode",
            Warning::Channel | Warning::Beta => "channel",
            Warning::Source(_) => "source",
        }
    }

    /// The word of the journal's `update-setting` line.
    pub fn code(&self) -> &'static str {
        match self {
            Warning::Beta => "beta-not-built",
            _ => "not-understood",
        }
    }
}

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Warning::Mode => f.write_str(
                "[update] mode in config.toml is not auto, notify or off: notify is used (`devtab update mode` sets it)",
            ),
            Warning::Channel => f.write_str(
                "[update] channel in config.toml is not stable or beta: stable is used (`devtab update channel` sets it)",
            ),
            Warning::Beta => f.write_str(
                "the beta channel has no versions yet: it offers the stable versions until there are",
            ),
            Warning::Source(SourceFrom::Env) => f.write_str(
                "DEVTAB_UPDATE_SOURCE is not auto or github: auto is used",
            ),
            Warning::Source(_) => f.write_str(
                "[update] source in config.toml is not auto or github: auto is used (`devtab update source` sets it)",
            ),
        }
    }
}

/// The settings in effect, where each came from, and what was not understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    /// `Config` or `Default` (the mode has no variable).
    pub mode_from: SourceFrom,
    pub channel: Channel,
    pub channel_from: SourceFrom,
    pub source: SourceSetting,
    pub warnings: Vec<Warning>,
}

impl Settings {
    /// The settings of `section`, with `DEVTAB_UPDATE_SOURCE` as `variable` (the caller reads it: the supervisor
    /// from the environment it was started with).
    pub fn resolve(section: &Section, variable: Option<&str>) -> Settings {
        let mut warnings = Vec::new();
        let (mode, mode_from) = match section.mode.as_deref() {
            None => (Mode::default(), SourceFrom::Default),
            Some(text) => {
                let mode = Mode::parse(text).unwrap_or_else(|| {
                    warnings.push(Warning::Mode);
                    Mode::Notify
                });
                (mode, SourceFrom::Config)
            }
        };
        let (channel, channel_from) = match section.channel.as_deref() {
            None => (Channel::default(), SourceFrom::Default),
            Some(text) => {
                let channel = Channel::parse(text).unwrap_or_else(|| {
                    warnings.push(Warning::Channel);
                    Channel::Stable
                });
                (channel, SourceFrom::Config)
            }
        };
        if channel == Channel::Beta {
            warnings.push(Warning::Beta);
        }
        let source = SourceSetting::resolve(variable, section.source.as_deref());
        if source.unknown.is_some() {
            warnings.push(Warning::Source(source.from));
        }
        Settings {
            mode,
            mode_from,
            channel,
            channel_from,
            source,
            warnings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoints::Source;

    fn section(mode: Option<&str>, channel: Option<&str>, source: Option<&str>) -> Section {
        Section {
            mode: mode.map(str::to_owned),
            channel: channel.map(str::to_owned),
            source: source.map(str::to_owned),
            other: BTreeMap::new(),
        }
    }

    #[test]
    fn nothing_set_is_auto_stable_and_the_service_first() {
        let s = Settings::resolve(&Section::default(), None);
        assert_eq!(
            (s.mode, s.mode_from, s.channel, s.channel_from),
            (
                Mode::Auto,
                SourceFrom::Default,
                Channel::Stable,
                SourceFrom::Default
            )
        );
        assert_eq!(s.source.source, Source::Auto);
        assert_eq!(s.source.from, SourceFrom::Default);
        assert!(s.warnings.is_empty());
    }

    #[test]
    fn the_file_sets_each_and_the_variable_overrides_the_source() {
        let s = Settings::resolve(&section(Some("off"), Some("stable"), Some("github")), None);
        assert_eq!((s.mode, s.mode_from), (Mode::Off, SourceFrom::Config));
        assert_eq!(s.channel_from, SourceFrom::Config);
        assert_eq!(
            (s.source.source, s.source.from),
            (Source::Github, SourceFrom::Config)
        );
        let s = Settings::resolve(&section(None, None, Some("github")), Some("auto"));
        assert_eq!(
            (s.source.source, s.source.from),
            (Source::Auto, SourceFrom::Env)
        );
        assert!(s.warnings.is_empty());
    }

    /// What is not understood takes the value that neither installs by itself nor stops asking, and is said.
    #[test]
    fn values_not_understood_are_said_and_replaced() {
        let s = Settings::resolve(
            &section(Some("of"), Some("nightly"), Some("releases")),
            None,
        );
        assert_eq!(s.mode, Mode::Notify);
        assert_eq!(s.channel, Channel::Stable);
        assert_eq!(s.source.source, Source::Auto);
        assert_eq!(
            s.warnings,
            [
                Warning::Mode,
                Warning::Channel,
                Warning::Source(SourceFrom::Config)
            ]
        );
        let s = Settings::resolve(&Section::default(), Some("mirror"));
        assert_eq!(s.warnings, [Warning::Source(SourceFrom::Env)]);
        assert_eq!(
            s.warnings[0].to_string(),
            "DEVTAB_UPDATE_SOURCE is not auto or github: auto is used"
        );
        for w in &s.warnings {
            assert_eq!((w.what(), w.code()), ("source", "not-understood"));
        }
    }

    /// `beta` is understood, said once, and offers what `stable` offers (the check reads `stable` only).
    #[test]
    fn beta_is_understood_and_said() {
        let s = Settings::resolve(&section(None, Some(" Beta "), None), None);
        assert_eq!(
            (s.channel, s.channel_from),
            (Channel::Beta, SourceFrom::Config)
        );
        assert_eq!(s.warnings, [Warning::Beta]);
        assert_eq!(
            (s.warnings[0].what(), s.warnings[0].code()),
            ("channel", "beta-not-built")
        );
        assert_eq!(crate::CHANNEL, "stable");
    }

    /// Keys of a newer version stay through a read and a write.
    #[test]
    fn keys_of_a_newer_version_are_kept() {
        let s: Section = serde_json::from_value(serde_json::json!({
            "mode": "notify", "promote": true
        }))
        .unwrap();
        assert_eq!(s.mode.as_deref(), Some("notify"));
        assert_eq!(s.other.get("promote"), Some(&serde_json::json!(true)));
        assert!(!s.is_empty());
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!({"mode": "notify", "promote": true})
        );
        assert!(Section::default().is_empty());
    }
}
