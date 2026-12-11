//! What the update shows: the line of `status`, the menu bar and `doctor`; `devtab update status`; the answer of a
//! check; the setting of the mode, the channel and the source; the person's notifications. Words and versions only.

use devtab_companion_api::admin::Check;
use devtab_companion_api::updates::{UpdateChecked, UpdateLine, UpdateRefusedVersion, UpdateShown};
use devtab_update::check::Outcome;
use devtab_update::install::NeverInstalls;
use devtab_update::settings::{Channel, Mode, Settings};
use devtab_update::state::UpdateState;
use devtab_update::{Refusal, Version};
use serde_json::json;

use super::{Asker, Stage};
use crate::state::{Supervisor, lock};

/// The word of a refusal before anything is asked.
pub fn refusal_code(r: &Refusal) -> &'static str {
    r.code()
}

/// What the person can do when this installation never installs a version itself.
pub fn never_remedy(never: &NeverInstalls) -> &'static str {
    match never {
        NeverInstalls::Development => "build and install the new version yourself",
        NeverInstalls::NotThisInstall => "install the new version the way you installed this one",
        NeverInstalls::NotWritable => {
            "make the companion's folder writable again (`devtab doctor` names it), then run `devtab update`"
        }
        NeverInstalls::NoServiceManager => {
            "run `devtab init` to start the companion as a service, then `devtab update`"
        }
        NeverInstalls::NotSigned => "download the new version and install it yourself",
    }
}

/// The notification of a version this installation does not install itself (once per version).
pub fn never_message(version: &Version, never: &NeverInstalls) -> String {
    format!(
        "DevTab.Dev Companion {version} is available. This installation does not update itself ({never}): {}.",
        never_remedy(never)
    )
}

/// The notification of a version ready in the mode `notify` (once per version).
pub fn ready_message(version: &Version) -> String {
    format!(
        "DevTab.Dev Companion {version} is ready to install. Choose \"Update to {version}…\" in the menu, or run `devtab update`."
    )
}

/// The notification after the mode `auto` installed a version (the new version's first start).
pub fn installed_message(version: &Version) -> String {
    format!("DevTab.Dev Companion was updated to {version}.")
}

/// The notification after a version was taken back (the old version's start).
pub fn taken_back_message(version: &Version, running: &Version) -> String {
    format!(
        "DevTab.Dev Companion {version} did not start properly and was taken back; {running} runs again. It is not installed again by itself."
    )
}

/// A check's answer.
pub fn checked_of(running: String, outcome: &Outcome) -> UpdateChecked {
    outcome.shown(running)
}

impl Supervisor {
    /// The update in one line (`status`, `menu-bar`, `doctor`).
    pub fn update_line(&self) -> UpdateLine {
        let system = self.update_system();
        let settings = self.update_settings();
        let built = system.built();
        let state = UpdateState::read(&self.layout.root).ok();
        let unavailable = if built.keys == 0 {
            Some("no-keys")
        } else if built.service.is_none() && built.github.is_none() && built.loopback.is_none() {
            Some("no-addresses")
        } else {
            system.platform().err().map(|r| refusal_code(&r))
        };
        let (found, failed_ms) = {
            let inner = lock(&self.updates.inner);
            (inner.found.clone(), inner.failed_ms)
        };
        let ready = found.as_ref().is_some_and(|f| f.stage == Stage::Ready);
        UpdateLine {
            mode: settings.mode,
            prefer_github: settings.source.source == devtab_update::Source::Github,
            state: found.as_ref().map(|f| f.stage.word().to_owned()),
            version: found.as_ref().map(|f| f.offer.version.to_string()),
            source: found.as_ref().map(|f| f.offer.source.key().to_owned()),
            never: found
                .as_ref()
                .and_then(|f| f.never.as_ref())
                .map(|n| n.code().to_owned()),
            waits_for: (ready && settings.mode == Mode::Auto).then(|| self.update_waits()),
            checked_ms: state
                .as_ref()
                .and_then(|s| s.last_check.as_ref())
                .map(|c| c.at_ms),
            failed_ms,
            unavailable: unavailable.map(str::to_owned),
        }
    }

    /// `devtab update status`.
    pub fn update_shown(&self) -> UpdateShown {
        let system = self.update_system();
        let settings = self.update_settings();
        let state = UpdateState::read(&self.layout.root);
        let mut warnings: Vec<String> = settings.warnings.iter().map(ToString::to_string).collect();
        if let Err(e) = &state {
            warnings.push(format!("{e}: nothing is installed until it can be read"));
        }
        let state = state.unwrap_or_default();
        UpdateShown {
            line: self.update_line(),
            running: system.running().to_string(),
            mode_from: settings.mode_from.key().into(),
            channel: settings.channel.key().into(),
            channel_from: settings.channel_from.key().into(),
            source: settings.source.source.key().into(),
            source_from: settings.source.from.key().into(),
            warnings,
            built: system.built(),
            proxy: self.update_network().proxy.is_some(),
            last_source: state
                .last_check
                .as_ref()
                .map(|c| devtab_update::SourceId::from(c.source).key().to_owned()),
            fell_over: state.last_check.as_ref().and_then(|c| c.fell_over.clone()),
            highest_installed: state.highest_installed.as_ref().map(ToString::to_string),
            refused_versions: state
                .refused_versions
                .iter()
                .map(|r| UpdateRefusedVersion {
                    version: r.version.to_string(),
                    reason: r.reason.clone(),
                    at_ms: r.at_ms,
                })
                .collect(),
        }
    }

    /// `devtab update mode|channel|source` and the menu bar's submenu: each value one of its words (a `beta` channel
    /// is taken, and offers the stable versions while there is no beta), written to `config.toml`, journaled
    /// (`update-setting`, with who: `cli` or `menu-bar`). Refused, changing nothing: a word that is not one of them.
    pub fn update_set(
        &self,
        mode: Option<Mode>,
        channel: Option<&str>,
        source: Option<&str>,
        asker: Asker,
    ) -> Result<UpdateShown, (String, String)> {
        let channel = channel
            .map(|c| {
                Channel::parse(c).ok_or_else(|| {
                    (
                        "invalid-params".to_owned(),
                        format!("{c:?} is not a channel: stable or beta"),
                    )
                })
            })
            .transpose()?;
        let source = source
            .map(|s| {
                devtab_update::Source::parse(s).ok_or_else(|| {
                    (
                        "invalid-params".to_owned(),
                        format!("{s:?} is not a source: auto or github"),
                    )
                })
            })
            .transpose()?;
        let changes: Vec<(&str, &str)> = [
            mode.map(|m| ("mode", m.as_str())),
            channel.map(|c| ("channel", c.key())),
            source.map(|s| ("source", s.key())),
        ]
        .into_iter()
        .flatten()
        .collect();
        {
            let mut config = lock(&self.config);
            let mut next = config.clone();
            for (what, value) in &changes {
                let slot = match *what {
                    "mode" => &mut next.update.mode,
                    "channel" => &mut next.update.channel,
                    _ => &mut next.update.source,
                };
                *slot = Some((*value).to_owned());
            }
            next.save(&self.layout).map_err(|e| {
                (
                    "internal".to_owned(),
                    format!("config.toml could not be written: {}", e.kind()),
                )
            })?;
            *config = next;
        }
        for (what, value) in changes {
            let mut detail = json!({"what": what, "value": value, "by": asker.by()});
            if asker == Asker::Person("menu-bar") {
                detail["via"] = json!("menu-bar");
            }
            self.journal
                .record_detail("devtab", "update-setting", None, "ok", 0, Some(detail));
        }
        Ok(self.update_shown())
    }

    /// `devtab doctor`'s line of the update.
    pub fn update_check_line(&self) -> Check {
        let line = self.update_line();
        let settings: Settings = self.update_settings();
        let level = if UpdateState::read(&self.layout.root).is_err() || line.failed_ms.is_some() {
            "warn"
        } else {
            "ok"
        };
        let mut detail = line.words();
        if let Some(w) = settings.warnings.first() {
            detail = format!("{detail}; {w}");
        }
        Check {
            level: if settings.warnings.is_empty() {
                level
            } else {
                "warn"
            }
            .into(),
            name: "updates".into(),
            detail: detail
                .strip_prefix("Updates: ")
                .map_or_else(|| detail.clone(), str::to_owned),
        }
    }
}
