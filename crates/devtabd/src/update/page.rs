//! The update as the pages see it (spec §5.4, research §3.11): `update.status` and its event `update.changed`,
//! `update.check` (the person's check, at most once per `limits.minUpdateCheckIntervalMs` from the pages together),
//! `update.restart` (the restart into the version already ready — the one the mode `auto` would install — once per
//! version from the pages; busy sessions refuse it unless the page says the person agreed). Nothing here changes the
//! mode, the channel or the source, and nothing names a path, an address, a host of the build or a file.

use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::updates::{UpdateChecked, UpdatePageStatus, UpdateTakenBack};
use devtab_update::install::NeverInstalls;
use devtab_update::state::UpdateState;
use devtab_update::{SourceId, Version};
use serde_json::json;

use super::Stage;
use super::flow::{Asker, InstallRefused};
use crate::state::{Supervisor, lock};

/// The refusal of `update.restart`, with its `reason` (and what holds it, for `busy`).
fn unavailable(reason: &str, message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::UpdateUnavailable, message).with_data(json!({ "reason": reason }))
}

impl Supervisor {
    /// Why this installation never installs a version itself: looked at once, then kept (the download and the
    /// hand-over look again).
    pub(crate) fn update_never_now(&self) -> Option<NeverInstalls> {
        let never = self.update_system().never_installs(&self.layout);
        lock(&self.updates.inner).never_seen = Some(never.clone().map_or(Ok(()), Err));
        never
    }

    fn update_never_seen(&self) -> Option<NeverInstalls> {
        if let Some(seen) = lock(&self.updates.inner).never_seen.clone() {
            return seen.err();
        }
        self.update_never_now()
    }

    /// `update.status` and the data of `update.changed`.
    pub fn update_page_status(&self) -> UpdatePageStatus {
        let system = self.update_system();
        let settings = self.update_settings();
        let line = self.update_line();
        let state = UpdateState::read(&self.layout.root).unwrap_or_default();
        let never = self.update_never_seen();
        let restartable = lock(&self.updates.inner).found.as_ref().is_some_and(|f| {
            f.stage == Stage::Ready && state.page_restarted.as_ref() != Some(&f.offer.version)
        }) && never.is_none();
        UpdatePageStatus {
            running: system.running().to_string(),
            mode: settings.mode,
            mode_from: settings.mode_from.key().into(),
            channel: settings.channel.key().into(),
            channel_from: settings.channel_from.key().into(),
            source: settings.source.source.key().into(),
            source_from: settings.source.from.key().into(),
            state: line.state,
            version: line.version,
            version_source: line.source,
            waits_for: line.waits_for,
            checked_ms: line.checked_ms,
            checked_source: state
                .last_check
                .as_ref()
                .map(|c| SourceId::from(c.source).key().to_owned()),
            fell_over: state.last_check.as_ref().and_then(|c| c.fell_over.clone()),
            failed_ms: line.failed_ms,
            never: never.map(|n| n.code().to_owned()),
            unavailable: line.unavailable,
            taken_back: state
                .refused_versions
                .iter()
                .map(|r| UpdateTakenBack {
                    version: r.version.to_string(),
                    reason: r.reason.clone(),
                    at_ms: r.at_ms,
                })
                .collect(),
            restartable,
        }
    }

    /// Every page hears `update.changed` when what `update.status` answers changed since it was last looked at (never
    /// the same twice). The first look only notes the state: a page reads `update.status` when it connects.
    pub fn update_tell_pages(&self) {
        let Ok(data) = serde_json::to_value(self.update_page_status()) else {
            return;
        };
        let first = {
            let mut told = lock(&self.updates.told);
            if told.as_ref() == Some(&data) {
                return;
            }
            told.replace(data.clone()).is_none()
        };
        if !first {
            self.hub
                .broadcast_changed("update.changed", |_| data.clone());
        }
    }

    /// `update.check`: the person's check from a page, at most once per `limits.minUpdateCheckIntervalMs` from the
    /// pages together. The answer carries no sentence of a refusal (it may hold the build's address): its code only.
    pub fn update_page_check(&self) -> Result<UpdateChecked, ErrorBody> {
        let now = self.clock.now_ms();
        let interval = lock(&self.config).limits.min_update_check_interval_ms;
        {
            let mut inner = lock(&self.updates.inner);
            if let Some(at) = inner.page_checked_ms
                && now.saturating_sub(at) < interval
            {
                let wait = interval - now.saturating_sub(at);
                return Err(ErrorBody::new(
                    ErrorCode::RateLimited,
                    "a page asked for a check a moment ago; ask again later",
                )
                .with_data(json!({ "retryAfterMs": wait })));
            }
            inner.page_checked_ms = Some(now);
        }
        let mut checked = self.update_check_now(Asker::Page);
        checked.refusal_words = None;
        Ok(checked)
    }

    /// `update.restart`: the version already ready handed over, once per version from the pages; sessions that run
    /// programs, a git operation or a waiting confirmation refuse it unless `end_busy` (the person said yes in the
    /// page's window). The version and the code to leave with once the answer is written.
    pub fn update_page_restart(&self, end_busy: bool) -> Result<(Version, u8), ErrorBody> {
        let asked = UpdateState::read(&self.layout.root)
            .ok()
            .and_then(|s| s.page_restarted);
        let ready = lock(&self.updates.inner)
            .found
            .as_ref()
            .filter(|f| f.stage == Stage::Ready)
            .map(|f| f.offer.version.clone())
            .map(|v| (asked.as_ref() == Some(&v), v));
        let Some((again, version)) = ready else {
            return Err(unavailable(
                "not-ready",
                "no newer version is downloaded, unpacked and checked yet",
            ));
        };
        if again {
            return Err(unavailable(
                "again",
                "a page already asked to restart into this version",
            ));
        }
        let handed = {
            let _turn = lock(&self.updates.turn);
            self.update_install_held(Asker::Page, end_busy)
        };
        let result = match handed {
            Ok((version, code)) => {
                if let Ok(mut state) = UpdateState::read(&self.layout.root) {
                    state.page_restarted = Some(version.clone());
                    if let Err(e) = state.write(&self.layout.root) {
                        tracing::warn!("update-state.json: {}", e.kind());
                    }
                }
                Ok((version, code))
            }
            Err(InstallRefused::Busy(waits)) => Err(ErrorBody::new(
                ErrorCode::UpdateUnavailable,
                format!(
                    "the companion waits for {}; ask the person, then call again with endBusySessions",
                    waits.words()
                ),
            )
            .with_data(json!({ "reason": "busy", "waitsFor": waits }))),
            Err(InstallRefused::Never(never)) => Err(unavailable(
                "never",
                &format!("{never}, so it does not install updates itself"),
            )),
            Err(InstallRefused::NotReady(_)) => Err(unavailable(
                "not-ready",
                &format!("{version} is not ready to install"),
            )),
            Err(other) => {
                tracing::warn!("update.restart: {}", other.sentence());
                Err(unavailable("failed", "the update could not be handed over"))
            }
        };
        self.update_tell_pages();
        result
    }
}
