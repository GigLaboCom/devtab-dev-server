//! The update's work: the clock's tick, the check, the download and the preparation, the quiet moment, the hand-over,
//! and what the next start finds. One at a time (`Updates::turn`): the clock's thread skips a tick while the person's
//! request runs, and the person's request waits for the clock's.
//!
//! The journal (spec §5.5), channel `companion` for the clock's work and `devtab` for the person's (`"via":
//! "menu-bar"` from the menu bar), never a path, a file name or an address:
//!
//! | Method | Outcome | Detail |
//! |---|---|---|
//! | `update-check` | `ok`, `failed`, or why nothing was asked (`no-keys`, `no-addresses`, …) | `verdict` (`newer`, `nothing-newer`, `failed`, `refused`), `version`, `source`, `fellOver`, `failed` (each source's reason) |
//! | `update-refused` | the reason (`signature`, `key`, `platform`, `downgrade`, `rolled-back`, an unpacking's or a check's word) | `version`, `source` |
//! | `update-download` | `ok` or `disk-low`, `failed`, … | `version`, `size`, `source` |
//! | `update-install` | `handed-over`, `ok` (the next start runs it), `not-swapped`, or why the hand-over failed | `from`, `to`, `by` |
//! | `update-rollback` | the reason (`not-healthy`, `restart-failed`, `swap-failed`, `interrupted`) | `version` |
//! | `update-setting` | `ok`, `not-understood`, `beta-not-built` | `what`, `value` (a known word only) |

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, TryLockError};
use std::time::Duration;

use devtab_companion_api::updates::{UpdateChecked, UpdateStarted, UpdateWaits};
use devtab_update::check::{Outcome, Verdict};
use devtab_update::install::apply::{HandOverError, Recovered};
use devtab_update::install::{EXIT_RESTART_FOR_UPDATE, NeverInstalls};
use devtab_update::settings::{Mode, Settings};
use devtab_update::state::{Handed, UpdateState};
use devtab_update::{DownloadError, Network, Proxy, Refusal, Version};
use serde_json::{Value, json};

use super::shown::{self, checked_of, refusal_code};
use super::{Found, Stage, UpdateSystem, schedule};
use crate::state::{Supervisor, lock};

/// Who asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// The clock's tick.
    Clock,
    /// The person: `cli` (`devtab update`) or `menu-bar`.
    Person(&'static str),
    /// A page of the extension (`update.check`, `update.restart`): the person's click there.
    Page,
}

impl Asker {
    /// The person, by the word of the request's `via`.
    pub fn via(word: Option<&str>) -> Asker {
        match word {
            Some("menu-bar") => Asker::Person("menu-bar"),
            _ => Asker::Person("cli"),
        }
    }

    fn channel(self) -> &'static str {
        match self {
            Asker::Clock => "companion",
            Asker::Person(_) => "devtab",
            Asker::Page => "browser",
        }
    }

    /// Who handed over: `companion`, `cli`, `menu-bar` or `page`.
    pub fn by(self) -> &'static str {
        match self {
            Asker::Clock => "companion",
            Asker::Person(via) => via,
            Asker::Page => "page",
        }
    }
}

/// Why nothing was handed over.
#[derive(Debug)]
pub enum InstallRefused {
    /// Nothing was asked: no key, no address, no build for this system.
    Refusal(Refusal),
    /// `update-state.json` cannot be read: without it the guard against a downgrade would be lifted.
    State(String),
    /// No source answered (each source's reason).
    Failed(String),
    /// This installation never installs a version itself.
    Never(NeverInstalls),
    /// The download or the preparation failed (its word), or nothing is ready.
    NotReady(String),
    /// Terminal sessions, git operations or a confirmation hold it, and the person did not say to end them.
    Busy(UpdateWaits),
    HandOver(HandOverError),
}

impl InstallRefused {
    /// The error code of the answer on `admin.sock`.
    pub fn code(&self) -> &'static str {
        match self {
            InstallRefused::Refusal(_) | InstallRefused::State(_) | InstallRefused::Never(_) => {
                "refused"
            }
            InstallRefused::Failed(_) => "update-failed",
            InstallRefused::NotReady(_) | InstallRefused::HandOver(_) => "update-not-ready",
            InstallRefused::Busy(_) => "busy",
        }
    }

    /// What the person reads.
    pub fn sentence(&self) -> String {
        match self {
            InstallRefused::Refusal(r) => format!("no update is asked for: {r}"),
            InstallRefused::State(why) => format!("{why}; `devtab doctor` says more"),
            InstallRefused::Failed(failed) => {
                format!("no update source answered ({failed}); try again later")
            }
            InstallRefused::Never(never) => format!(
                "{never}, so it does not install updates itself: {}",
                shown::never_remedy(never)
            ),
            InstallRefused::NotReady(word) => format!(
                "the new version could not be made ready ({word}); `devtab journal` has the details"
            ),
            InstallRefused::Busy(waits) => format!(
                "the companion waits for {}; they end when it restarts. `devtab update --yes` installs now anyway",
                waits.words()
            ),
            InstallRefused::HandOver(e) => {
                format!("the update could not be handed over: {e}")
            }
        }
    }
}

/// The word of a download's failure.
fn download_word(e: &DownloadError) -> &'static str {
    match e {
        DownloadError::DiskLow { .. } => "disk-low",
        DownloadError::FreeSpace(_) => "free-space",
        DownloadError::Write(_) => "write",
        DownloadError::Cancelled => "cancelled",
        DownloadError::Failed(_) => "failed",
    }
}

fn hand_over_word(e: &HandOverError) -> &'static str {
    match e {
        HandOverError::NotPrepared => "not-prepared",
        HandOverError::Job(_) => "job",
        HandOverError::Helper(_) => "helper",
    }
}

/// The proxy the environment snapshot names (`devtab env capture`, when the person kept these names).
pub fn proxy_of(vars: Option<&std::collections::BTreeMap<String, String>>) -> Option<Proxy> {
    Proxy::from_vars(vars)
}

impl Supervisor {
    /// Puts another system under the update (tests).
    pub fn set_update_system(&self, system: Arc<dyn UpdateSystem>) {
        *lock(&self.updates.system) = system;
    }

    pub fn update_system(&self) -> Arc<dyn UpdateSystem> {
        lock(&self.updates.system).clone()
    }

    /// The settings in effect: `[update]` of `config.toml`, `DEVTAB_UPDATE_SOURCE`.
    pub fn update_settings(&self) -> Settings {
        let variable = self.update_system().source_variable();
        Settings::resolve(&lock(&self.config).update, variable.as_deref())
    }

    /// The network's settings: the proxy of the environment snapshot, the timeouts of the specification.
    pub(crate) fn update_network(&self) -> Network {
        let config = lock(&self.config);
        Network {
            proxy: proxy_of(config.env.as_ref().map(|e| &e.vars)),
            ..Network::default()
        }
    }

    /// What holds an installation now: terminal sessions whose shell runs another program, the companion's git
    /// operations running, a confirmation waiting. Empty: the quiet moment.
    pub fn update_waits(&self) -> UpdateWaits {
        let awake = self.clock.awake_ms();
        UpdateWaits {
            sessions: self.terminals.busy_count(),
            git: self.git_running(),
            confirmation: self.requests.confirming(),
            page_active: lock(&self.updates.activity_awake)
                .is_some_and(|at| awake.saturating_sub(at) < super::QUIET_AFTER_MS),
        }
    }

    /// The page was typed into or asked to write just now.
    pub fn update_activity(&self) {
        *lock(&self.updates.activity_awake) = Some(self.clock.awake_ms());
    }

    /// Starts the thread that runs the update's tick every second.
    pub fn start_update_worker(self: &Arc<Self>) {
        if self.updates.worker.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("update".into())
            .spawn(move || {
                loop {
                    let Some(sup) = weak.upgrade() else { return };
                    if sup.stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    sup.update_tick();
                    drop(sup);
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
    }

    /// One look of the clock's thread: the settings' warnings said once; a check when a tick is due and the day has
    /// passed (a release build, a mode other than `off`); a version the person's check found downloaded and
    /// prepared; in the mode `auto`, a ready version handed over at the quiet moment (and the supervisor leaves).
    pub fn update_tick(&self) {
        let system = self.update_system();
        let settings = self.update_settings();
        self.say_update_settings(&settings);
        // The helper that installed this process has ended: how it ended is said now.
        if lock(&self.updates.inner).handed_pending
            && !devtab_update::install::job::helper_running(&self.layout)
        {
            lock(&self.updates.inner).handed_pending = false;
            self.update_handed_ended(&system.running(), None);
        }
        let due = lock(&self.updates.inner)
            .schedule
            .due(self.clock.awake_ms(), &|span| system.chance(span));
        let turn = match self.updates.turn.try_lock() {
            Ok(turn) => turn,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        let asks = system.release() && settings.mode != Mode::Off;
        let mut checked = false;
        if due && asks && self.update_asks_now(&system) {
            let outcome = self.update_check_held(super::Asker::Clock);
            checked = outcome.is_ok();
            if outcome.is_ok_and(|outcome| outcome.offer().is_some()) {
                let _ = self.update_follow_held(super::Asker::Clock);
            }
        }
        let follow = std::mem::take(&mut lock(&self.updates.inner).follow);
        if follow && settings.mode != Mode::Off {
            let _ = self.update_follow_held(super::Asker::Clock);
        }
        self.update_tell_pages();
        let ready = lock(&self.updates.inner)
            .found
            .as_ref()
            .is_some_and(|f| f.stage == Stage::Ready);
        // A version that waited for this moment is asked about once more, unless this tick just did.
        if settings.mode == Mode::Auto
            && ready
            && self.update_waits().is_empty()
            && (checked || self.update_still_offered(super::Asker::Clock))
            && let Ok((_, code)) = self.update_install_held(super::Asker::Clock, false)
        {
            drop(turn);
            self.update_tell_pages();
            system.leave(self, code);
        }
    }

    /// Right before a ready version that waited is handed over (research §4.8, item 2): the sources asked once more.
    /// They offer it still, or no source answers (being offline is no reason to keep an old version): it stays
    /// ready. They offer nothing newer: it was dropped (`withdrawn`). They offer another: that one is downloaded and
    /// prepared now (the old one `superseded`). Whether a version is ready to hand over now.
    fn update_still_offered(&self, asker: Asker) -> bool {
        let still = match self.update_check_held(asker) {
            Err(_) => true,
            Ok(outcome) => match &outcome.verdict {
                Verdict::Failed => true,
                Verdict::NothingNewer { .. } => false,
                Verdict::Offer(_) => self.update_follow_held(asker).is_ok(),
            },
        };
        still
            && lock(&self.updates.inner)
                .found
                .as_ref()
                .is_some_and(|f| f.stage == Stage::Ready)
    }

    /// Whether a due tick asks: a day since the last check a source answered, or a version found before this
    /// start that this process has not seen yet.
    fn update_asks_now(&self, system: &Arc<dyn UpdateSystem>) -> bool {
        let Ok(state) = UpdateState::read(&self.layout.root) else {
            return true;
        };
        let unseen = lock(&self.updates.inner).found.is_none()
            && state
                .waiting
                .as_ref()
                .is_some_and(|w| w.version > system.running());
        unseen
            || schedule::gate_open(
                state.last_check.as_ref().map(|c| c.at_ms),
                self.clock.now_ms(),
            )
    }

    /// A line of the update's journal; the menu bar's requests say so.
    fn update_journal(&self, asker: Asker, method: &str, outcome: &str, mut detail: Value) {
        if let (Asker::Person("menu-bar"), Some(map)) = (asker, detail.as_object_mut()) {
            map.insert("via".into(), json!("menu-bar"));
        }
        self.journal
            .record_detail(asker.channel(), method, None, outcome, 0, Some(detail));
    }

    /// What the settings say that was not understood (and `beta`), once per process.
    fn say_update_settings(&self, settings: &Settings) {
        for warning in &settings.warnings {
            let key = format!("setting:{}:{}", warning.what(), warning.code());
            if lock(&self.updates.inner).said.insert(key) {
                tracing::warn!("update: {warning}");
                self.journal.record_detail(
                    "companion",
                    "update-setting",
                    None,
                    warning.code(),
                    0,
                    Some(json!({ "what": warning.what() })),
                );
            }
        }
    }

    /// A refusal before anything is asked: the clock says each once per process, the person's request every time.
    fn say_update_refusal(&self, asker: Asker, code: &str) {
        if asker == Asker::Clock
            && !lock(&self.updates.inner)
                .said
                .insert(format!("refusal:{code}"))
        {
            return;
        }
        self.update_journal(asker, "update-check", code, json!({ "verdict": "refused" }));
    }

    /// The check, the turn held: the sources asked, `update-state.json` told, the journal written.
    pub(crate) fn update_check_held(&self, asker: Asker) -> Result<Outcome, InstallRefused> {
        let system = self.update_system();
        let refused = |r: Refusal| {
            self.say_update_refusal(asker, refusal_code(&r));
            InstallRefused::Refusal(r)
        };
        let platform = system.platform().map_err(refused)?;
        let state = UpdateState::read(&self.layout.root).map_err(|e| {
            self.say_update_refusal(asker, "state");
            InstallRefused::State(e.to_string())
        })?;
        let updater = system
            .updater(&self.update_settings(), &self.update_network())
            .map_err(refused)?;
        let wanted = state.wanted(system.running(), platform, asker == Asker::Clock);
        let outcome = updater.check(&wanted);
        let now = self.clock.now_ms();
        match UpdateState::read(&self.layout.root) {
            Ok(mut fresh) => {
                fresh.checked(&outcome, now);
                if let Err(e) = fresh.write(&self.layout.root) {
                    tracing::warn!("update-state.json: {}", e.kind());
                }
            }
            Err(e) => tracing::warn!("{e}"),
        }
        self.journal_check(asker, &outcome);
        if let Some((version, why, was_ready)) = self.note_check(&outcome, now) {
            // A version prepared before that no source offers now: its files go.
            devtab_update::install::prepare::forget(&self.layout, &version);
            if was_ready {
                self.update_journal(
                    asker,
                    "update-refused",
                    why,
                    json!({ "version": version.to_string() }),
                );
            }
        }
        Ok(outcome)
    }

    fn journal_check(&self, asker: Asker, outcome: &Outcome) {
        let failed: Vec<String> = outcome
            .asked
            .iter()
            .filter_map(|a| a.failed.map(|r| format!("{}:{}", a.source.key(), r.code())))
            .collect();
        let mut detail = json!({});
        let verdict = match &outcome.verdict {
            Verdict::Offer(offer) => {
                detail["version"] = json!(offer.version.to_string());
                "newer"
            }
            Verdict::NothingNewer { .. } => "nothing-newer",
            Verdict::Failed => "failed",
        };
        detail["verdict"] = json!(verdict);
        if let Some(source) = outcome.answered_by() {
            detail["source"] = json!(source.key());
        }
        if let Some(reason) = outcome.fell_over() {
            detail["fellOver"] = json!(reason.code());
        }
        if !failed.is_empty() {
            detail["failed"] = json!(failed);
        }
        // A run of failures for the same reasons is one line: the clock asks again every hour.
        let said = if verdict == "failed" && asker == Asker::Clock {
            let key = failed.join(",");
            let mut inner = lock(&self.updates.inner);
            let again = inner.failing.as_deref() == Some(key.as_str());
            inner.failing = Some(key);
            again
        } else {
            false
        };
        if !said {
            let result = if verdict == "failed" { "failed" } else { "ok" };
            self.update_journal(asker, "update-check", result, detail);
        }
        for r in &outcome.refused {
            self.update_journal(
                asker,
                "update-refused",
                r.why.code(),
                json!({"version": r.version.to_string(), "source": r.source.key()}),
            );
        }
        if let Some(h) = &outcome.held {
            self.update_journal(
                asker,
                "update-refused",
                h.why.code(),
                json!({"version": h.version.to_string(), "source": h.source.key()}),
            );
        }
    }

    /// What the check found, remembered: the newer version (kept as far as it got when it is the same one). A
    /// version downloaded before that the sources no longer offer is dropped: returned with why (`withdrawn`: nothing
    /// newer is offered; `superseded`: another version is) and whether it was ready.
    fn note_check(&self, outcome: &Outcome, now: u64) -> Option<(Version, &'static str, bool)> {
        let mut inner = lock(&self.updates.inner);
        let (replaced, why) = match &outcome.verdict {
            Verdict::Offer(offer) => {
                inner.failing = None;
                inner.failed_ms = None;
                match inner.found.as_mut() {
                    Some(found) if found.offer.version == offer.version => {
                        found.offer = (**offer).clone();
                        (None, "")
                    }
                    _ => (
                        inner.found.replace(Found {
                            offer: (**offer).clone(),
                            stage: Stage::Found,
                            never: None,
                        }),
                        "superseded",
                    ),
                }
            }
            Verdict::NothingNewer { .. } => {
                inner.failing = None;
                inner.failed_ms = None;
                if inner
                    .found
                    .as_ref()
                    .is_some_and(|f| f.stage == Stage::Installing)
                {
                    (None, "")
                } else {
                    (inner.found.take(), "withdrawn")
                }
            }
            Verdict::Failed => {
                inner.failed_ms = Some(now);
                (None, "")
            }
        };
        replaced
            .filter(|old| !matches!(old.stage, Stage::Found | Stage::Installing))
            .map(|old| (old.offer.version, why, old.stage == Stage::Ready))
    }

    fn set_update_stage(&self, version: &Version, stage: Stage) {
        if let Some(found) = lock(&self.updates.inner)
            .found
            .as_mut()
            .filter(|f| f.offer.version == *version)
        {
            found.stage = stage;
        }
    }

    /// Tells the person once per version (`update-state.json` keeps which).
    fn update_tell_once(&self, version: &Version, body: &str) {
        let Ok(mut state) = UpdateState::read(&self.layout.root) else {
            return;
        };
        if state.told.as_ref() == Some(version) {
            return;
        }
        self.update_system().notify("DevTab.Dev", body);
        state.told = Some(version.clone());
        if let Err(e) = state.write(&self.layout.root) {
            tracing::warn!("update-state.json: {}", e.kind());
        }
    }

    /// The found version downloaded, unpacked and checked (the turn held); told to the person when this
    /// installation never installs it, or in the mode `notify` once it is ready.
    pub(crate) fn update_follow_held(&self, asker: Asker) -> Result<(), InstallRefused> {
        let system = self.update_system();
        let Some(found) = lock(&self.updates.inner).found.clone() else {
            return Err(InstallRefused::NotReady("nothing-found".into()));
        };
        if matches!(found.stage, Stage::Ready | Stage::Installing) {
            return Ok(());
        }
        let version = found.offer.version.clone();
        if let Some(never) = self.update_never_now() {
            if let Some(f) = lock(&self.updates.inner).found.as_mut() {
                f.never = Some(never.clone());
            }
            if asker == Asker::Clock {
                self.update_tell_once(&version, &shown::never_message(&version, &never));
            }
            return Err(InstallRefused::Never(never));
        }
        self.set_update_stage(&version, Stage::Downloading);
        let settings = self.update_settings();
        let updater = system
            .updater(&settings, &self.update_network())
            .map_err(|r| {
                self.set_update_stage(&version, Stage::Failed(refusal_code(&r).into()));
                InstallRefused::Refusal(r)
            })?;
        let free = |path: &Path| system.free_bytes(path);
        let detail = json!({"version": version.to_string(), "size": found.offer.size()});
        let downloaded = match updater.download(
            &found.offer,
            &self.layout.root,
            &free,
            &mut |_, _| {},
            &self.stopping,
        ) {
            Ok(downloaded) => {
                let mut detail = detail;
                detail["source"] = json!(downloaded.source.key());
                self.update_journal(asker, "update-download", "ok", detail);
                downloaded
            }
            Err(e) => {
                let word = download_word(&e);
                self.update_journal(asker, "update-download", word, detail);
                self.set_update_stage(&version, Stage::Failed(word.into()));
                return Err(InstallRefused::NotReady(word.into()));
            }
        };
        if let Err(e) = system.prepare(&self.layout, &found.offer, &downloaded.path) {
            let word = e.code();
            self.update_journal(
                asker,
                "update-refused",
                word,
                json!({"version": version.to_string(), "source": found.offer.source.key()}),
            );
            self.set_update_stage(&version, Stage::Failed(word.to_owned()));
            return Err(InstallRefused::NotReady(word.to_owned()));
        }
        self.set_update_stage(&version, Stage::Ready);
        if settings.mode == Mode::Notify && asker == Asker::Clock {
            self.update_tell_once(&version, &shown::ready_message(&version));
        }
        Ok(())
    }

    /// The ready version handed over (the turn held): refused while something holds it unless `end_busy`. The
    /// hand-over is written to `update-state.json` first, for the next start to say how it ended. The code to
    /// leave with.
    pub(crate) fn update_install_held(
        &self,
        asker: Asker,
        end_busy: bool,
    ) -> Result<(Version, u8), InstallRefused> {
        let system = self.update_system();
        let found = lock(&self.updates.inner)
            .found
            .clone()
            .filter(|f| f.stage == Stage::Ready)
            .ok_or_else(|| InstallRefused::NotReady("not-ready".into()))?;
        if let Some(never) = self.update_never_now() {
            return Err(InstallRefused::Never(never));
        }
        // The clock waits for the quiet moment; the person's own request only for what it would cut off.
        let mut waits = self.update_waits();
        if asker != Asker::Clock {
            waits.page_active = false;
        }
        if !waits.is_empty() && !end_busy {
            return Err(InstallRefused::Busy(waits));
        }
        let (from, to) = (system.running(), found.offer.version.clone());
        let mut state = UpdateState::read(&self.layout.root)
            .map_err(|e| InstallRefused::State(e.to_string()))?;
        state.handed = Some(Handed {
            from: from.clone(),
            to: to.clone(),
            at_ms: self.clock.now_ms(),
            by: asker.by().to_owned(),
        });
        state
            .write(&self.layout.root)
            .map_err(|e| InstallRefused::State(format!("update-state.json: {}", e.kind())))?;
        let detail = json!({"from": from.to_string(), "to": to.to_string(), "by": asker.by()});
        match system.hand_over(&self.layout, &found.offer, &from) {
            Ok(code) => {
                self.set_update_stage(&to, Stage::Installing);
                self.update_journal(asker, "update-install", "handed-over", detail);
                // Every page hears it before the supervisor leaves (`UpdateSystem::leave` waits for it to be written).
                self.hub.broadcast(
                    "companion.restarting",
                    json!({"reason": "update", "to": to.to_string()}),
                );
                Ok((to, code))
            }
            Err(e) => {
                if let Ok(mut state) = UpdateState::read(&self.layout.root) {
                    state.handed = None;
                    let _ = state.write(&self.layout.root);
                }
                self.update_journal(asker, "update-install", hand_over_word(&e), detail);
                Err(InstallRefused::HandOver(e))
            }
        }
    }

    /// `devtab update --check`, "Check for Updates…": the sources asked now; a version found is downloaded and
    /// prepared by the clock's thread afterwards, unless the mode is `off`.
    pub fn update_check_now(&self, asker: Asker) -> UpdateChecked {
        let checked = self.update_check_turn(asker);
        self.update_tell_pages();
        checked
    }

    fn update_check_turn(&self, asker: Asker) -> UpdateChecked {
        let _turn = lock(&self.updates.turn);
        let running = self.update_system().running().to_string();
        match self.update_check_held(asker) {
            Err(InstallRefused::Refusal(r)) => UpdateChecked {
                running,
                verdict: "refused".into(),
                refusal: Some(refusal_code(&r).into()),
                refusal_words: Some(r.to_string()),
                ..UpdateChecked::default()
            },
            Err(other) => UpdateChecked {
                running,
                verdict: "refused".into(),
                refusal: Some("state".into()),
                refusal_words: Some(other.sentence()),
                ..UpdateChecked::default()
            },
            Ok(outcome) => {
                let mut checked = checked_of(running, &outcome);
                if outcome.offer().is_some() {
                    let never = self.update_never_now();
                    if let Some(never) = &never {
                        checked.never = Some(never.code().into());
                        checked.never_words =
                            Some(format!("{never}: {}", shown::never_remedy(never)));
                    }
                    if never.is_none() && self.update_settings().mode != Mode::Off {
                        lock(&self.updates.inner).follow = true;
                    }
                }
                checked
            }
        }
    }

    /// `devtab update`, "Restart to Update": a version ready already, or one checked, downloaded and prepared
    /// now, handed over; the supervisor leaves once the answer is written (`sockets`).
    pub fn update_now(
        &self,
        asker: Asker,
        end_busy: bool,
    ) -> Result<UpdateStarted, InstallRefused> {
        let started = self.update_now_turn(asker, end_busy);
        self.update_tell_pages();
        started
    }

    fn update_now_turn(
        &self,
        asker: Asker,
        end_busy: bool,
    ) -> Result<UpdateStarted, InstallRefused> {
        let _turn = lock(&self.updates.turn);
        let running = self.update_system().running().to_string();
        let ready = || {
            lock(&self.updates.inner)
                .found
                .as_ref()
                .is_some_and(|f| f.stage == Stage::Ready)
        };
        // Asked every time: a version ready since earlier is checked again (dropped when no longer offered, installed
        // anyway when no source answers).
        match self.update_check_held(asker) {
            Err(_) if ready() => {}
            Err(e) => return Err(e),
            Ok(outcome) => match &outcome.verdict {
                Verdict::Failed if ready() => {}
                Verdict::Failed => {
                    let failed: Vec<String> = outcome
                        .asked
                        .iter()
                        .filter_map(|a| {
                            a.failed
                                .map(|r| format!("{}: {}", a.source.key(), r.code()))
                        })
                        .collect();
                    return Err(InstallRefused::Failed(failed.join(", ")));
                }
                Verdict::NothingNewer { source } => {
                    return Ok(UpdateStarted {
                        outcome: "nothing-newer".into(),
                        running,
                        version: None,
                        source: Some(source.key().into()),
                    });
                }
                Verdict::Offer(_) => self.update_follow_held(asker)?,
            },
        }
        let source = lock(&self.updates.inner)
            .found
            .as_ref()
            .map(|f| f.offer.source.key().to_owned());
        let (version, code) = self.update_install_held(asker, end_busy)?;
        *lock(&self.updates.leave_after_reply) = Some(code);
        Ok(UpdateStarted {
            outcome: "handed-over".into(),
            running,
            version: Some(version.to_string()),
            source,
        })
    }

    /// First thing at every start (once the supervisor is made): what the recovery before it found
    /// ([`super::recover_at_start`], which runs before `config.toml` is read, so that a rollback's files are the ones
    /// read), journaled; and how the hand-over before this start ended, journaled and, in the mode `auto`, told. The code to leave with when the program running is a
    /// version just taken back (Windows: the swap went back under it), so that the service manager starts the one
    /// in `bin`.
    pub fn update_started(&self, recovered: std::io::Result<Recovered>) -> Option<u8> {
        let running = self.update_system().running();
        let (handled, leave) = match recovered {
            Ok(Recovered::Nothing) => (None, None),
            Ok(Recovered::Underway { version }) => {
                tracing::info!("update: the helper installing {version} is at work");
                lock(&self.updates.inner).handed_pending = true;
                return None;
            }
            Ok(Recovered::NotSwapped { version }) => {
                self.journal_started("update-install", "not-swapped", &version);
                (None, None)
            }
            Ok(Recovered::Installed { version }) => {
                self.journal_started("update-install", "ok", &version);
                (Some(version), None)
            }
            Ok(Recovered::RolledBack { version, reason }) => {
                self.journal_started("update-rollback", reason.code(), &version);
                let leave = (version == running).then_some(EXIT_RESTART_FOR_UPDATE);
                (Some(version), leave)
            }
            Err(e) => {
                tracing::warn!(
                    "update: what a helper left could not be finished: {}",
                    e.kind()
                );
                (None, None)
            }
        };
        if leave.is_some() {
            return leave;
        }
        self.update_handed_ended(&running, handled.as_ref());
        None
    }

    fn journal_started(&self, method: &str, outcome: &str, version: &Version) {
        self.journal.record_detail(
            "companion",
            method,
            None,
            outcome,
            0,
            Some(json!({ "to": version.to_string(), "recovered": true })),
        );
    }

    /// The hand-over before this start: installed when this is its version, taken back otherwise.
    fn update_handed_ended(&self, running: &Version, handled: Option<&Version>) {
        let Ok(mut state) = UpdateState::read(&self.layout.root) else {
            return;
        };
        let Some(previous) = state.handed.take() else {
            return;
        };
        let auto = self.update_settings().mode == Mode::Auto;
        let said = handled == Some(&previous.to);
        let detail = json!({"from": previous.from.to_string(), "to": previous.to.to_string(), "by": previous.by});
        if *running == previous.to {
            if !said {
                self.journal.record_detail(
                    "companion",
                    "update-install",
                    None,
                    "ok",
                    0,
                    Some(detail),
                );
            }
            if auto {
                self.update_system()
                    .notify("DevTab.Dev", &shown::installed_message(&previous.to));
            }
        } else {
            // A refusal from before this hand-over is an earlier installation's.
            let reason = state
                .refused_versions
                .iter()
                .find(|r| r.version == previous.to && r.at_ms >= previous.at_ms)
                .map_or_else(|| "not-installed".to_owned(), |r| r.reason.clone());
            if !said {
                self.journal.record_detail(
                    "companion",
                    "update-rollback",
                    None,
                    &reason,
                    0,
                    Some(json!({ "version": previous.to.to_string() })),
                );
            }
            if auto {
                self.update_system().notify(
                    "DevTab.Dev",
                    &shown::taken_back_message(&previous.to, running),
                );
            }
        }
        if let Err(e) = state.write(&self.layout.root) {
            tracing::warn!("update-state.json: {}", e.kind());
        }
    }
}
