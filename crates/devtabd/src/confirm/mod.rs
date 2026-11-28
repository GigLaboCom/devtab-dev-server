//! Confirmations (§3.3): the seam `Confirmer`. When the page asks for more than it may decide alone (a project
//! outside trusted folders, a writable class, capturing the environment), or `devtab` asks for another folder
//! than its own, the person decides outside the browser — in a window the supervisor draws, or on the terminal.
//! The page has no way to answer: nothing in the API answers a confirmation.
//!
//! Implementations:
//! - `UnavailableConfirmer` — no window (this version has none yet; also no graphical session): the page gets
//!   `confirmation-unavailable` with the command to run in a terminal instead;
//! - `TtyConfirmer` — `devtab` on a terminal: the person types the folder's name; without a terminal, refused;
//! - `ScriptedConfirmer` — tests: yes, no, time out, wait, as scripted.
//!
//! The companion's own window (`CFUserNotification`, the person's probe D1 first) is one more file here and one
//! line in [`window`]. The limits against nagging are in `limits.rs`, the content of every confirmation (what the
//! person reads, S13) in `render.rs`.

pub mod limits;
pub mod render;
pub mod scripted;
pub mod tty;
pub mod unavailable;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub use render::Prompt;
pub use scripted::ScriptedConfirmer;
pub use tty::TtyConfirmer;
pub use unavailable::UnavailableConfirmer;

/// Who asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Browser,
    Terminal,
}

/// What a confirmation is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Add a project (read-only, or writable through a trusted folder the person ticks).
    AddProject,
    /// Make a project writable.
    MakeWritable,
    /// Trust a folder, or make a trusted folder writable.
    TrustFolder,
    /// Run the login shell to capture the environment.
    CaptureEnv,
    /// Change what git and the hooks of a project run with (`devtab env path-add|keep --project`).
    ChangeEnv,
    /// Delete a project's local history (`history.requestPurge`, `devtab history purge`).
    PurgeHistory,
}

/// One confirmation: what was asked, by whom, and what the person reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub origin: Origin,
    pub asked: Asked,
    pub prompt: Prompt,
}

/// The person's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Confirmed. `trust_parent`: the box "trust all projects in the parent folder" was ticked (only offered when
    /// the prompt offers it); `capture_env`: the box "capture the environment now".
    Yes {
        trust_parent: bool,
        capture_env: bool,
    },
    /// Declined (Cancel, Esc, a wrong name on the terminal).
    No,
    /// Not answered in time (120 seconds): a decline.
    TimedOut,
    /// The page cancelled its call while the window was open.
    Cancelled,
    /// No window can be shown, no terminal to ask on.
    Unavailable,
}

impl Outcome {
    /// A plain yes, without the boxes.
    pub const YES: Outcome = Outcome::Yes {
        trust_parent: false,
        capture_env: false,
    };
}

/// How long a confirmation waits for the person.
pub const ANSWER_WITHIN_MS: u64 = 120_000;

/// Something that asks the person.
pub trait Confirmer: Send + Sync {
    /// Whether it can ask at all (a window can be shown, a terminal is there).
    fn available(&self) -> bool;
    /// Asks and waits for the answer; `cancel` set by the page's `cancel` frame closes the question.
    fn confirm(&self, request: &Request, cancel: &AtomicBool) -> Outcome;
}

/// The companion's own window, when it can show one. This version has none: the native window comes after the
/// person's probe D1 (its file goes next to these, and it is chosen here).
fn window() -> Option<Arc<dyn Confirmer>> {
    None
}

/// The confirmer of the page's requests: the companion's window, or none.
pub fn for_browser() -> Arc<dyn Confirmer> {
    window().unwrap_or_else(|| Arc::new(UnavailableConfirmer))
}

/// The confirmer of a `devtab` request: the companion's window, or the terminal `devtab` runs in.
pub fn for_terminal(tty: TtyConfirmer) -> Arc<dyn Confirmer> {
    window().unwrap_or_else(|| Arc::new(tty))
}
