//! The companion's update in the supervisor (spec §4.1 steps 2–3, §4.2, §4.4, §5.1–§5.3, §5.5; research §3.2, §3.4,
//! §3.7): the crate `devtab_update` proves a newer version, fetches and installs it; this module decides when, says
//! what happened, and hands over.
//!
//! - **The clock** ([`schedule`]): a tick 5–15 minutes after the start, then every hour; it asks when 24 hours have
//!   passed since the last check a source answered, or when a version found before this start has not been seen
//!   again. A check that failed is asked again at the next tick, and a run of failures for the same reason is one
//!   line of the journal, not one per tick. A development build never asks by itself.
//! - **The modes** (`[update] mode`, [`devtab_update::settings`]): `auto` checks, downloads, unpacks and checks the
//!   new version, then hands over at the quiet moment; `notify` does the same up to the hand-over and tells the
//!   person once; `off` asks nothing unless the person does. The page changes none of them.
//! - **The quiet moment** ([`crate::state::Supervisor::update_waits`]): no terminal session whose shell runs another
//!   program, no git operation of the companion's running, no confirmation waiting for the person. The person's
//!   `devtab update` does not wait for it, and asks first when sessions are busy.
//! - **What never installs** ([`devtab_update::install::NeverInstalls`]): it is told once per version, with what the
//!   person can do.
//! - **The hand-over**: the helper `devtab update apply <version>` is started apart and the supervisor leaves with
//!   [`devtab_update::install::EXIT_RESTART_FOR_UPDATE`]; the next start says how it ended
//!   ([`crate::state::Supervisor::update_started`]).
//!
//! Everything outside — the network, this program's facts, the free space, the system's checks, the helper, the
//! person's notifications, the exit — is [`system::UpdateSystem`]. The work runs on a thread of its own
//! ([`crate::state::Supervisor::start_update_worker`]); tests call [`crate::state::Supervisor::update_tick`] with a
//! `ManualClock` instead.

pub mod flow;
pub mod page;
pub mod schedule;
pub mod shown;
pub mod system;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use devtab_update::check::Offer;

pub use flow::{Asker, InstallRefused, proxy_of};

/// How long the page must have been quiet — no typing into a session of the page, no write asked — before the clock
/// installs (research §3.7, item 3). On the awake clock: a machine asleep is not a person gone.
pub const QUIET_AFTER_MS: u64 = 10 * 60_000;

/// Whether a method of the page counts as the person working in it: typing into a session, and every write
/// (`allowlist::PAUSED_WRITES`).
pub fn is_activity(method: &str) -> bool {
    method == "terminal.input" || crate::policy::allowlist::paused_write(method)
}
pub use system::{SystemUpdates, TEST_VERSION_VARIABLE, UpdateSystem, companion_version};

/// What a helper left, finished (`apply::recover`): the first thing `devtabd` does, before it reads `config.toml`, so
/// that the files a rollback puts back are the ones it reads. A helper still at work is left alone. Journaled by
/// [`crate::state::Supervisor::update_started`] once the supervisor is made.
pub fn recover_at_start(
    layout: &devtab_companion_api::layout::Layout,
) -> std::io::Result<devtab_update::install::apply::Recovered> {
    use devtab_update::install::{apply, swap};
    let running = SystemUpdates.running();
    apply::recover(
        layout,
        &running,
        &swap::System,
        crate::clock::for_process().now_ms(),
    )
}

/// The update's state in the supervisor.
pub struct Updates {
    pub(crate) system: Mutex<Arc<dyn UpdateSystem>>,
    pub(crate) inner: Mutex<Inner>,
    /// One check, download, preparation or hand-over at a time: the clock's and the person's.
    pub(crate) turn: Mutex<()>,
    pub(crate) worker: AtomicBool,
    /// The code to leave with once the answer to the person's `update` is written (`sockets`).
    pub(crate) leave_after_reply: Mutex<Option<u8>>,
    /// When the page was last typed into or asked to write, on the awake clock.
    pub(crate) activity_awake: Mutex<Option<u64>>,
    /// What `update.changed` last told the pages; the first look tells nothing (a page reads `update.status` when it
    /// connects).
    pub(crate) told: Mutex<Option<serde_json::Value>>,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            system: Mutex::new(Arc::new(SystemUpdates)),
            inner: Mutex::new(Inner::default()),
            turn: Mutex::new(()),
            worker: AtomicBool::new(false),
            leave_after_reply: Mutex::new(None),
            activity_awake: Mutex::new(None),
            told: Mutex::new(None),
        }
    }
}

impl Updates {
    /// The code to leave with after the answer just written, taken.
    pub fn take_leave(&self) -> Option<u8> {
        crate::state::lock(&self.leave_after_reply).take()
    }
}

/// What the update knows in this process.
#[derive(Default)]
pub(crate) struct Inner {
    pub schedule: schedule::Schedule,
    /// The newer version known, and how far it got.
    pub found: Option<Found>,
    /// The failure of the run of failed checks going on, as the journal said it; `None` after a check a source
    /// answered.
    pub failing: Option<String>,
    /// When the last check failed, after the last a source answered.
    pub failed_ms: Option<u64>,
    /// The warnings of the settings and the refusals already said in this process.
    pub said: std::collections::BTreeSet<String>,
    /// The person's check found a version: the clock's thread downloads and prepares it.
    pub follow: bool,
    /// This process started while the helper that installed it was still at work: how the hand-over ended is said
    /// once the helper has ended.
    pub handed_pending: bool,
    /// Why this installation never installs itself, once it was looked at (it does not change while the process
    /// runs but for the permissions, looked at again at each download and hand-over).
    /// `Ok`: it installs itself; `Err`: why not; `None`: not looked at yet.
    pub never_seen: Option<Result<(), devtab_update::install::NeverInstalls>>,
    /// When a page last asked for a check (`update.check`, `limits.minUpdateCheckIntervalMs`).
    pub page_checked_ms: Option<u64>,
}

/// A newer version found, verified.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub offer: Offer,
    pub stage: Stage,
    /// Why this installation does not install it itself (known once it was followed).
    pub never: Option<devtab_update::install::NeverInstalls>,
}

/// How far a found version got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Verified; not downloaded.
    Found,
    Downloading,
    /// Downloaded, unpacked and checked: `versions/<version>/` is ready.
    Ready,
    /// The download or the preparation failed (its word); the next check tries again.
    Failed(String),
    /// Handed over to the helper.
    Installing,
}

impl Stage {
    /// The word of [`devtab_companion_api::updates::UpdateLine::state`].
    pub fn word(&self) -> &'static str {
        match self {
            Stage::Found | Stage::Failed(_) => "found",
            Stage::Downloading => "downloading",
            Stage::Ready => "ready",
            Stage::Installing => "installing",
        }
    }
}
