//! The hand-over, the helper's installation, and what the next start finds (spec §4.1 steps 3–6, §4.2, §4.3).
//!
//! - [`hand_over`] (the supervisor): writes the job, starts `devtab update apply <version>` apart from itself — the
//!   installed `bin/devtab` on macOS and Linux (the running program keeps its file through the swap), a copy of it in
//!   `updates/<version>/` on Windows (a running program's file cannot be replaced) — and returns
//!   [`EXIT_RESTART_FOR_UPDATE`] for the supervisor to leave with.
//! - [`apply`] (the helper): waits for that supervisor to be gone, checks the archive's sha256 again, keeps the small
//!   state files the new version may rewrite ([`state_before`]), swaps `bin`, restarts the service, waits
//!   [`HEALTH_WAIT_MS`] (120 s: a real start of the server fits in it) for the new version to answer on `admin.sock`
//!   with its server running — then the highest installed version rises, the menu bar program starts again, the
//!   "Open With" helpers are copied again as `devtab init` does, and the kept files and older leftovers go; or the
//!   swap goes back, the kept files are put back, the version is refused from then on (`refused_versions`, the reason a
//!   word for the journal's `update-rollback`), and the service starts again. The refusal is written before that start,
//!   which may hang and which reads it.
//! - [`recover`] (the supervisor, at every start): finishes what a helper that died left — installed when the new
//!   version is the one that runs, swapped back otherwise.
//!
//! Every wait is on [`Clock`]: a test's clock moves when the helper pauses, and nothing waits for real.

use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use devtab_companion_api::layout::Layout;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::EXIT_RESTART_FOR_UPDATE;
use super::job::{Job, Refusal, Step};
use super::state_before;
use super::swap::{self, Folders, Mode, Point, Stop, SwapError, marker, prepared_bin};
use super::sys;
use super::unpack::remove_all;
use crate::Version;
use crate::check::Offer;
use crate::state::UpdateState;

/// How long the helper waits for the new version to answer (spec §4.1 step 4).
pub const HEALTH_WAIT_MS: u64 = 120_000;

/// How long the helper waits for the supervisor that handed over to be gone.
pub const GONE_WAIT_MS: u64 = 60_000;

/// How often the helper asks.
pub const POLL_MS: u64 = 250;

/// How long one question to the supervisor may take, all of it: the connection, the question and the whole answer. A
/// version that hangs may take the connection and never answer; the waits above go on, and end, without it.
pub const ASK_WAIT_MS: u64 = 5_000;

/// How long one command the helper runs may take (the service manager's, the menu bar program's), and the renewing of
/// the "Open With" helpers, which the supervisor does while the helper waits. A command that takes longer is ended.
pub const COMMAND_WAIT_MS: u64 = 120_000;

/// The name of the helper's copy in `updates/<version>/` where a running program's file cannot be replaced.
pub const HELPER_COPY: &str = "devtab-update-helper";

/// The time and the pauses of the helper's waits.
pub trait Clock {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// Lets `ms` pass.
    fn pause(&self, ms: u64);
}

/// The system's clock; in a debug build, the test's clock in the file `DEVTAB_TEST_CLOCK` names.
pub struct SystemClock {
    file: Option<PathBuf>,
}

impl SystemClock {
    pub fn new() -> SystemClock {
        SystemClock {
            file: devtab_companion_api::test_clock::file_of(std::env::var_os(
                devtab_companion_api::test_clock::VAR,
            )),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock::new()
    }
}

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        match &self.file {
            Some(file) => devtab_companion_api::test_clock::read(file),
            None => devtab_companion_api::test_clock::system_ms(),
        }
    }

    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// What the supervisor on `admin.sock` says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub version: String,
    pub pid: u32,
    /// Its server runs (`status.serverState` is `running`): a supervisor whose server cannot start answers for a
    /// moment and then ends, so an answer alone is not health (research §3.9).
    pub server_running: bool,
}

/// What a question to the supervisor came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Answered(Answer),
    /// Something is there and did not answer within [`ASK_WAIT_MS`]: not healthy, and not gone either.
    Silent,
    /// None is there.
    Nobody,
}

/// The supervisor, asked over `admin.sock` (`status`).
pub trait Supervisor {
    /// Asks it once, for no longer than [`ASK_WAIT_MS`].
    fn ask(&self) -> Asked;
}

/// The service manager and the programs around the supervisor.
pub trait Service {
    /// The supervisor's agent started again (launchd `kickstart -k`, `systemctl --user restart`, the task ended and
    /// run), each command within [`COMMAND_WAIT_MS`].
    fn restart_companion(&self) -> Result<(), String>;
    /// The menu bar program started again on its new file, when it runs (or its agent is loaded). Best effort: it
    /// always returns, each command within [`COMMAND_WAIT_MS`].
    fn restart_menu_bar(&self);
    /// The "Open With" helpers' copies renewed as `devtab init` does (`integrate-refresh`). Best effort: it always
    /// returns, within [`COMMAND_WAIT_MS`].
    fn refresh_helpers(&self);
}

/// Starts the helper.
pub trait Launch {
    fn launch(&self, program: &Path, args: &[String]) -> io::Result<()>;
}

/// The system's: apart from the supervisor ([`sys::launch_detached`]). `env`, when given, is the helper's whole
/// environment: the supervisor hands the one it was started with (launchd's, systemd's, the Task Scheduler's, with
/// what `systemctl --user` needs), since its own process's is its server's.
#[derive(Debug, Clone, Default)]
pub struct Detached {
    pub env: Option<Vec<(std::ffi::OsString, std::ffi::OsString)>>,
}

impl Launch for Detached {
    fn launch(&self, program: &Path, args: &[String]) -> io::Result<()> {
        sys::launch_detached(program, args, self.env.as_deref())
    }
}

/// Why the supervisor did not hand over. Nothing changed.
#[derive(Debug)]
pub enum HandOverError {
    /// `versions/<version>/bin` is not that version, prepared.
    NotPrepared,
    /// The job could not be written.
    Job(io::Error),
    /// The helper could not be started (or, on Windows, copied).
    Helper(io::Error),
}

impl std::fmt::Display for HandOverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HandOverError::NotPrepared => f.write_str("the new version is not prepared"),
            HandOverError::Job(e) => write!(f, "the job cannot be written: {e}"),
            HandOverError::Helper(e) => write!(f, "the helper cannot be started: {e}"),
        }
    }
}

impl std::error::Error for HandOverError {}

/// The program that runs the helper for `version`: `bin/devtab`, or its copy in `updates/<version>/` on Windows.
pub fn helper_program(layout: &Layout, version: &Version) -> PathBuf {
    let exe = std::env::consts::EXE_SUFFIX;
    if sys::HELPER_COPIED {
        layout
            .updates()
            .join(version.to_string())
            .join(format!("{HELPER_COPY}{exe}"))
    } else {
        layout.bin().join(format!("devtab{exe}"))
    }
}

/// After [`hand_over`] (the real supervisor only): waits up to `limit` for the helper to hold its lock, so that the
/// supervisor leaves only once its helper works — a supervisor the service manager starts again meanwhile then
/// leaves the job to it. `false`: the helper did not start; the job is removed and the supervisor stays.
pub fn helper_took_over(layout: &Layout, version: &Version, limit: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    loop {
        if super::job::helper_running(layout) {
            return true;
        }
        if started.elapsed() >= limit {
            let _ = Job::remove(layout, version);
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The supervisor's side (spec §4.1 step 3): the job of installing the prepared `offer` over `from` (the
/// supervisor's own version, `supervisor_pid` its pid), and the helper started. Returns the exit code to leave with.
pub fn hand_over(
    layout: &Layout,
    offer: &Offer,
    from: &Version,
    supervisor_pid: u32,
    launch: &dyn Launch,
) -> Result<u8, HandOverError> {
    let version = offer.version.to_string();
    if marker(&prepared_bin(layout, &offer.version)).as_deref() != Some(version.as_str()) {
        return Err(HandOverError::NotPrepared);
    }
    let job = Job {
        version: offer.version.clone(),
        from: from.clone(),
        file: offer.file().to_owned(),
        sha256: offer.statement.sha256.clone(),
        supervisor_pid,
        step: Step::HandedOver,
        mode: None,
        replaced: Vec::new(),
        added: Vec::new(),
        refused: None,
    };
    job.write(layout).map_err(HandOverError::Job)?;
    let program = helper_program(layout, &offer.version);
    let started = (|| {
        if sys::HELPER_COPIED {
            fs::copy(
                layout
                    .bin()
                    .join(format!("devtab{}", std::env::consts::EXE_SUFFIX)),
                &program,
            )?;
        }
        launch.launch(
            &program,
            &["update".to_owned(), "apply".to_owned(), version.clone()],
        )
    })();
    if let Err(e) = started {
        let _ = Job::remove(layout, &offer.version);
        return Err(HandOverError::Helper(e));
    }
    Ok(EXIT_RESTART_FOR_UPDATE)
}

/// Why the update was undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rollback {
    /// The new version did not answer with its server running in [`HEALTH_WAIT_MS`].
    NotHealthy,
    /// The service manager did not start the service, or did not end within [`COMMAND_WAIT_MS`].
    RestartFailed(String),
    /// `bin` could not be swapped all the way.
    SwapFailed(String),
    /// A helper stopped halfway, and the old version is the one that runs.
    Interrupted,
}

impl Rollback {
    /// The word of the journal's `update-rollback` and of `refused_versions`.
    pub fn code(&self) -> &'static str {
        match self {
            Rollback::NotHealthy => "not-healthy",
            Rollback::RestartFailed(_) => "restart-failed",
            Rollback::SwapFailed(_) => "swap-failed",
            Rollback::Interrupted => "interrupted",
        }
    }
}

/// What the helper ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Installed { version: Version },
    RolledBack { version: Version, reason: Rollback },
}

/// Why the helper did nothing (or, in a test, stopped).
#[derive(Debug)]
pub enum ApplyError {
    /// No job for this version.
    NoJob,
    /// The job could not be read or written.
    Job(io::Error),
    /// The archive's sha256 is no longer the signed one.
    Sha256,
    /// `versions/<version>/bin` is not that version, prepared.
    NotPrepared,
    /// The supervisor that handed over still answers after [`GONE_WAIT_MS`].
    SupervisorStays,
    /// A test stopped the helper here, as if it died.
    Stopped(Point),
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::NoJob => f.write_str("no update was handed over for this version"),
            ApplyError::Job(e) => write!(f, "the update's job cannot be read or written: {e}"),
            ApplyError::Sha256 => {
                f.write_str("the downloaded archive is not the signed one any more")
            }
            ApplyError::NotPrepared => f.write_str("the new version is not prepared"),
            ApplyError::SupervisorStays => {
                f.write_str("the companion that handed over did not end")
            }
            ApplyError::Stopped(point) => write!(f, "stopped at {point}"),
        }
    }
}

impl std::error::Error for ApplyError {}

/// The seams of the helper.
pub struct Seams<'a> {
    pub service: &'a dyn Service,
    pub supervisor: &'a dyn Supervisor,
    pub clock: &'a dyn Clock,
    pub folders: &'a dyn Folders,
}

/// The helper (spec §4.1 steps 4–6): installs the handed-over `version` in `mode` ([`sys::swap_mode`]). `stop` ends it
/// at a named point, as a helper that dies there.
pub fn apply(
    layout: &Layout,
    version: &Version,
    mode: Mode,
    seams: &Seams<'_>,
    stop: Stop<'_>,
) -> Result<Applied, ApplyError> {
    // Held for as long as this helper works: a supervisor that starts meanwhile leaves the job alone.
    let _held = super::job::hold_helper_lock(layout).map_err(ApplyError::Job)?;
    let mut job = Job::read(layout, version)
        .map_err(ApplyError::Job)?
        .ok_or(ApplyError::NoJob)?;
    let archive = layout.updates().join(version.to_string()).join(&job.file);
    if sha256_of(&archive).as_deref() != Some(job.sha256.as_str()) {
        return Err(ApplyError::Sha256);
    }
    if marker(&prepared_bin(layout, version)).as_deref() != Some(version.to_string().as_str()) {
        return Err(ApplyError::NotPrepared);
    }
    wait_gone(job.supervisor_pid, seams)?;
    if stop("after-gone") {
        return Err(ApplyError::Stopped("after-gone"));
    }
    // The files the new version may rewrite at its start, for a rollback to put back (nothing swapped yet).
    if let Err(e) = state_before::keep(layout, version) {
        return roll_back(
            layout,
            &mut job,
            seams,
            Rollback::SwapFailed(format!("the state files could not be kept: {e}")),
            stop,
        );
    }
    match swap::swap_in(layout, &mut job, mode, seams.folders, &mut *stop) {
        Ok(()) => {}
        Err(SwapError::Stopped(point)) => return Err(ApplyError::Stopped(point)),
        Err(e) => {
            return roll_back(
                layout,
                &mut job,
                seams,
                Rollback::SwapFailed(e.to_string()),
                stop,
            );
        }
    }
    if let Err(why) = seams.service.restart_companion() {
        return roll_back(layout, &mut job, seams, Rollback::RestartFailed(why), stop);
    }
    // Before the step is written: whoever sees the step knows that the wait has begun.
    let deadline = seams.clock.now_ms().saturating_add(HEALTH_WAIT_MS);
    job.at(Step::Restarted, layout).map_err(ApplyError::Job)?;
    if stop("after-restart") {
        return Err(ApplyError::Stopped("after-restart"));
    }
    if healthy(version, seams, deadline) {
        Ok(installed(layout, version, seams))
    } else {
        roll_back(layout, &mut job, seams, Rollback::NotHealthy, stop)
    }
}

/// Waits until the supervisor `pid` is gone: none is there, or another one answers. One that is silent may be it.
fn wait_gone(pid: u32, seams: &Seams<'_>) -> Result<(), ApplyError> {
    let deadline = seams.clock.now_ms().saturating_add(GONE_WAIT_MS);
    loop {
        match seams.supervisor.ask() {
            Asked::Nobody => return Ok(()),
            Asked::Answered(answer) if answer.pid != pid => return Ok(()),
            Asked::Answered(_) | Asked::Silent => {}
        }
        if seams.clock.now_ms() >= deadline {
            return Err(ApplyError::SupervisorStays);
        }
        seams.clock.pause(POLL_MS);
    }
}

/// Whether `version` answers with its server running before `deadline`, [`HEALTH_WAIT_MS`] after its start was asked (a
/// start of the server fits in it).
fn healthy(version: &Version, seams: &Seams<'_>, deadline: u64) -> bool {
    let expected = version.to_string();
    loop {
        if let Asked::Answered(answer) = seams.supervisor.ask()
            && answer.version == expected
            && answer.server_running
        {
            return true;
        }
        if seams.clock.now_ms() >= deadline {
            return false;
        }
        seams.clock.pause(POLL_MS);
    }
}

/// The new version answers: it is installed.
fn installed(layout: &Layout, version: &Version, seams: &Seams<'_>) -> Applied {
    remember(layout, |state| state.installed(version));
    seams.service.restart_menu_bar();
    seams.service.refresh_helpers();
    finish(layout, version);
    Applied::Installed {
        version: version.clone(),
    }
}

/// Back to the old version: the swap undone, the state files it had put back, the version refused and its job over, and
/// only then the service started again: that command may hang, and the version it starts reads how the update ended.
/// The job says from the first step on why the version is refused, so a helper that dies here leaves the next start
/// ([`recover`]) the same refusal to write, never a second one.
fn roll_back(
    layout: &Layout,
    job: &mut Job,
    seams: &Seams<'_>,
    reason: Rollback,
    stop: Stop<'_>,
) -> Result<Applied, ApplyError> {
    let refusal = Refusal {
        reason,
        at_ms: seams.clock.now_ms(),
    };
    job.refused = Some(refusal.clone());
    let _ = swap::swap_back(layout, job, seams.folders);
    if stop("back-swapped") {
        return Err(ApplyError::Stopped("back-swapped"));
    }
    let _ = state_before::restore(layout, &job.version);
    refuse(layout, &job.version, &refusal);
    if stop("back-refused") {
        return Err(ApplyError::Stopped("back-refused"));
    }
    drop_refused(layout, &job.version);
    if stop("back-dropped") {
        return Err(ApplyError::Stopped("back-dropped"));
    }
    let _ = seams.service.restart_companion();
    Ok(Applied::RolledBack {
        version: job.version.clone(),
        reason: refusal.reason,
    })
}

/// The refusal in `update-state.json`; written twice, it is still one.
fn refuse(layout: &Layout, version: &Version, refusal: &Refusal) {
    remember(layout, |state| {
        state.refuse(version, refusal.reason.code(), refusal.at_ms);
    });
}

/// What a refused version leaves: its programs, its job and its download.
fn drop_refused(layout: &Layout, version: &Version) {
    let _ = remove_all(&layout.versions().join(version.to_string()));
    finish(layout, version);
}

/// The job and the download of `version` removed, and older leftovers.
fn finish(layout: &Layout, version: &Version) {
    let _ = Job::remove(layout, version);
    let _ = remove_all(&layout.updates().join(version.to_string()));
    swap::tidy(layout);
}

/// `update-state.json` changed by `change`. A state that cannot be read is left as it is: writing over it would lose
/// the guard against a downgrade.
fn remember(layout: &Layout, change: impl FnOnce(&mut UpdateState)) {
    if let Ok(mut state) = UpdateState::read(&layout.root) {
        change(&mut state);
        let _ = state.write(&layout.root);
    }
}

/// The sha256 of the file at `path`, lowercase hex.
fn sha256_of(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(crate::hex(&hasher.finalize()[..]))
}

/// What the start found of an installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovered {
    /// No installation was under way.
    Nothing,
    /// The helper is still at work: nothing is touched.
    Underway { version: Version },
    /// A version was handed over and never swapped in: it stays prepared.
    NotSwapped { version: Version },
    /// The new version is the one that runs: installed.
    Installed { version: Version },
    /// The old version is the one that runs (or `bin` was half swapped): swapped back and refused.
    RolledBack { version: Version, reason: Rollback },
}

/// What the supervisor does at every start, `running` its own version: finishes an installation a helper left
/// halfway, then removes leftovers. A version that runs while its swap is unfinished is installed (it started, so it
/// answers); any other half state is swapped back.
pub fn recover(
    layout: &Layout,
    running: &Version,
    folders: &dyn Folders,
    at_ms: u64,
) -> io::Result<Recovered> {
    let Some(mut job) = Job::find(layout)? else {
        swap::tidy(layout);
        return Ok(Recovered::Nothing);
    };
    let version = job.version.clone();
    // Its helper still works (this is the old supervisor, started again by the service manager after it left).
    if super::job::helper_running(layout) {
        return Ok(Recovered::Underway { version });
    }
    if job.step == Step::HandedOver {
        Job::remove(layout, &version)?;
        return Ok(Recovered::NotSwapped { version });
    }
    let live = swap::live_version(layout);
    if job.step != Step::SwappingBack
        && live.as_deref() == Some(version.to_string().as_str())
        && *running == version
    {
        complete(layout, &job, folders);
        remember(layout, |state| state.installed(&version));
        finish(layout, &version);
        return Ok(Recovered::Installed { version });
    }
    let step = job.step;
    let _ = swap::swap_back(layout, &mut job, folders);
    // Stopped before anything of `bin` moved: the version is still prepared, and nothing is refused.
    let untouched = job.replaced.is_empty()
        && job.added.is_empty()
        && marker(&prepared_bin(layout, &version)).as_deref() == Some(version.to_string().as_str());
    if step == Step::Swapping && untouched {
        Job::remove(layout, &version)?;
        return Ok(Recovered::NotSwapped { version });
    }
    let _ = state_before::restore(layout, &version);
    // The helper's own refusal, when it had decided to take the version back before it died.
    let refusal = job.refused.unwrap_or(Refusal {
        reason: Rollback::Interrupted,
        at_ms,
    });
    refuse(layout, &version, &refusal);
    drop_refused(layout, &version);
    Ok(Recovered::RolledBack {
        version,
        reason: refusal.reason,
    })
}

/// What a swap that stopped after `bin` held the new version had left to do: the old folder to `bin.previous`.
fn complete(layout: &Layout, job: &Job, folders: &dyn Folders) {
    let previous = layout.bin_previous();
    match job.mode {
        Some(Mode::Exchange) => {
            let old = prepared_bin(layout, &job.version);
            if old.is_dir() && !previous.exists() {
                let _ = fs::rename(&old, &previous);
            }
        }
        Some(Mode::Link) => {
            let _ = remove_all(&layout.root.join("bin.next"));
            if fs::symlink_metadata(&previous).is_err() {
                let _ = folders.symlink(
                    &Path::new("versions").join(job.from.to_string()).join("bin"),
                    &previous,
                );
            }
        }
        Some(Mode::Files) | None => {}
    }
}

#[cfg(test)]
mod tests;
