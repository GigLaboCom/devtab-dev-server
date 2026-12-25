//! The terminal's sessions (D79): a pseudo terminal and the program in it live in the supervisor, so a closed tab
//! harms nothing — the program goes on and is attached to again. A session is the page's shell (`page`) or the copy
//! of a `devtab run` the person started in their own terminal (`person`, a mirror). Each keeps the last
//! `RING_BYTES` of its output with offsets; each attachment gets that output in frames that join small pieces
//! (`coalesce`), never more than its credit ahead of what it acknowledged; the reader of a page's PTY reads only
//! while every attachment that is not lagging has room (the gate), so a program writing faster than a viewer reads
//! stops on its own writes, as in any terminal.
//!
//! Nothing here takes a program, an argument, a variable or an absolute path from anyone: the shell is the person's
//! by the companion's rule (`shell`), and the only folder from outside is `Start::Folder`, which the method layer
//! builds after the policy of paths checked it. No byte of output, title, program name or path is journaled.
//!
//! The one setting that guards all of it — the terminal's position — is kept by `switch`. A running session of the
//! page with no view left is kept until the setting of `lost` ends it; `lease` takes away the views of pages that
//! are gone.

pub mod attach;
pub mod coalesce;
pub mod find_path;
pub mod image;
pub mod images;
pub mod local_path;
pub mod notice;
pub mod path_worker;
pub mod paths;
pub mod policy;
pub mod pty;
pub mod ring;
mod session;
pub mod shell;
pub mod shell_marks;
pub mod switch;

pub mod lease;
pub mod lost;

#[cfg(test)]
mod find_path_tests;
#[cfg(test)]
mod real_tests;
#[cfg(test)]
mod tests;

pub use attach::Attachment;

use crate::clock::Clock;
use devtab_companion_api::admin::TerminalPosition;
use lost::{LostAfter, LostPolicy, WallAndAwake, WithoutView};
use policy::{EndOnOff, LatestInput, PositionPolicy, SharedSizePolicy};
use pty::{Pty, PtyHost, PtyRequest, PtyStage};
use session::{DROPPED, Life, Session, State};
use shell::{Background, Launch};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Live sessions of both origins together.
pub const MAX_TERMINAL_SESSIONS: u32 = 20;
/// Exited sessions kept for their last screen.
pub const MAX_EXITED_KEPT: u32 = 10;
/// A session's ring of output.
pub const RING_BYTES: usize = 4_194_304;
/// An exited session's ring is cut to its last 256 KiB.
pub const EXITED_RING_BYTES: usize = 262_144;
/// An exited session is kept 30 minutes.
pub const EXITED_KEEP_MS: u64 = 1_800_000;
/// Pieces of output within this time go as one frame (the server's terminal's batch interval).
pub const COALESCE_MS: u64 = 4;
/// The most output of one frame and of one read (the server's terminal's batch size).
pub const FRAME_DATA_BYTES: usize = 65_536;
/// How far an attachment may be sent ahead of what it acknowledged.
pub const CREDIT_WINDOW_BYTES: u64 = 262_144;
/// A frozen tab does not hold a program for ever: an attachment holding the gate this long becomes lagging.
pub const VIEWER_STALL_MS: u64 = 10_000;
/// After a hang-up, a kill (the server's terminal's kill grace).
pub const KILL_GRACE_MS: u64 = 1_500;
/// After the program's end, what is left is read for this long (the server's terminal's exit drain).
pub const EXIT_DRAIN_MS: u64 = 250;
/// Bytes of one input.
pub const MAX_INPUT_BYTES: usize = 65_536;
pub const MAX_COLUMNS: u16 = 500;
pub const MAX_ROWS: u16 = 300;
/// Attachments of one session.
pub const MAX_VIEWERS: u32 = 8;

/// The limits the registry works by: the constants above, or smaller ones a test sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalLimits {
    pub max_terminal_sessions: u32,
    pub max_exited_kept: u32,
    pub ring_bytes: usize,
    pub exited_ring_bytes: usize,
    pub exited_keep_ms: u64,
    pub coalesce_ms: u64,
    pub frame_data_bytes: usize,
    pub credit_window_bytes: u64,
    pub viewer_stall_ms: u64,
    pub kill_grace_ms: u64,
    pub exit_drain_ms: u64,
    pub max_input_bytes: usize,
    pub max_columns: u16,
    pub max_rows: u16,
    pub max_viewers: u32,
}

impl Default for TerminalLimits {
    fn default() -> Self {
        Self {
            max_terminal_sessions: MAX_TERMINAL_SESSIONS,
            max_exited_kept: MAX_EXITED_KEPT,
            ring_bytes: RING_BYTES,
            exited_ring_bytes: EXITED_RING_BYTES,
            exited_keep_ms: EXITED_KEEP_MS,
            coalesce_ms: COALESCE_MS,
            frame_data_bytes: FRAME_DATA_BYTES,
            credit_window_bytes: CREDIT_WINDOW_BYTES,
            viewer_stall_ms: VIEWER_STALL_MS,
            kill_grace_ms: KILL_GRACE_MS,
            exit_drain_ms: EXIT_DRAIN_MS,
            max_input_bytes: MAX_INPUT_BYTES,
            max_columns: MAX_COLUMNS,
            max_rows: MAX_ROWS,
            max_viewers: MAX_VIEWERS,
        }
    }
}

impl TerminalLimits {
    /// The limits `welcome.limits` announces (the supervisor's configuration), the others the constants'.
    pub fn from_limits(limits: &devtab_companion_api::limits::Limits) -> Self {
        let defaults = Self::default();
        let u32_of = |v: u64, d: u32| u32::try_from(v).unwrap_or(d);
        let usize_of = |v: u64, d: usize| usize::try_from(v).unwrap_or(d);
        let u16_of = |v: u64, d: u16| u16::try_from(v).unwrap_or(d);
        Self {
            max_terminal_sessions: u32_of(
                limits.max_terminal_sessions,
                defaults.max_terminal_sessions,
            ),
            ring_bytes: usize_of(limits.terminal_ring_bytes, defaults.ring_bytes),
            frame_data_bytes: usize_of(limits.terminal_frame_bytes, defaults.frame_data_bytes),
            credit_window_bytes: limits.terminal_credit_bytes,
            max_input_bytes: usize_of(limits.max_terminal_input_bytes, defaults.max_input_bytes),
            max_columns: u16_of(limits.max_terminal_columns, defaults.max_columns),
            max_rows: u16_of(limits.max_terminal_rows, defaults.max_rows),
            max_viewers: u32_of(limits.max_terminal_viewers, defaults.max_viewers),
            ..defaults
        }
    }
}

/// Whose a session is: a shell opened for the page, or the mirror of a `devtab run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Page,
    Person,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Page => "page",
            Origin::Person => "person",
        }
    }
}

/// Where a page's shell starts: the home folder, a folder the method layer checked, or where the program in front
/// of another session is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Home,
    Folder(PathBuf),
    Like(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub session: String,
    pub title: String,
    /// Whether the shell marks its prompts and commands (`shell_marks`).
    pub marks: devtab_companion_api::methods::ShellMarksState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermError {
    /// No such session or attachment ("t_…" or "a_…"), or it ended.
    SessionGone(String),
    /// A person's session: no input, size or end from the page.
    ReadOnly(String),
    TooMany {
        limit: u32,
        /// For sessions: how many of the running ones are the page's without a view (they count too). `None` for
        /// views of one session.
        without_view: Option<u32>,
    },
    PtyFailed(PtyStage),
    Invalid {
        field: &'static str,
    },
}

impl std::fmt::Display for TermError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TermError::SessionGone(id) => write!(f, "{id} is gone"),
            TermError::ReadOnly(id) => write!(f, "{id} is read-only"),
            TermError::TooMany { limit, .. } => write!(f, "too many (the limit is {limit})"),
            TermError::PtyFailed(PtyStage::Open) => {
                f.write_str("the pseudo terminal could not be opened")
            }
            TermError::PtyFailed(PtyStage::Spawn) => f.write_str("the shell could not be started"),
            TermError::Invalid { field } => write!(f, "invalid {field}"),
        }
    }
}

impl std::error::Error for TermError {}

/// One part of an attachment's stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachPart {
    Start {
        attachment: String,
        session: String,
        from: u64,
        end: u64,
        truncated: bool,
        columns: u16,
        rows: u16,
        input: bool,
        lead: bool,
    },
    Output {
        offset: u64,
        data: Vec<u8>,
    },
    Resize {
        columns: u16,
        rows: u16,
    },
    Input {
        input: bool,
    },
    Lead {
        lead: bool,
    },
    Lagging,
    Skip {
        to: u64,
    },
}

/// Why a stream ended: the program exited; the session was ended (or the attachment detached); the position
/// became `off`; the companion dropped an exited session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    Exited,
    Ended,
    Position,
    Dropped,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::Exited => "exited",
            EndReason::Ended => "ended",
            EndReason::Position => "position",
            EndReason::Dropped => "dropped",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachEnd {
    pub reason: EndReason,
    /// The exit code ([`pty::exit_code`]).
    pub code: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachStep {
    Part(AttachPart),
    End(AttachEnd),
}

/// Why the companion closed a mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorClosed {
    Position,
    Ended,
}

/// A session as `terminal.state` and `devtab terminal` show it: no path, no argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLine {
    pub session: String,
    /// `page` or `person`.
    pub origin: &'static str,
    /// The browser profile that sees it; `None`: every one.
    pub owner: Option<String>,
    /// `running` or `exited`.
    pub state: &'static str,
    pub code: Option<i64>,
    pub title: String,
    pub columns: u16,
    pub rows: u16,
    pub started_ms: u64,
    pub viewers: u32,
    pub busy: bool,
    pub end: u64,
    /// Since when a running session of the page has had no view; `None` while it has one, for a person's session,
    /// an exited one or one that is ending.
    pub without_view: Option<WithoutView>,
    /// When it ends by the setting of sessions without a view, at the earliest (`None`: never, or not without a view).
    pub ends_at_ms: Option<u64>,
}

/// What the registry tells the journal and the pages: a program's end, an end the companion made itself, a session
/// without a view that ran out of time, a running session whose views went to none or from none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Exited {
        session: String,
        code: Option<i64>,
    },
    Ended {
        session: String,
        by: EndedBy,
    },
    /// Ended by the setting of sessions without a view (`after_ms`); whether a program other than the shell ran.
    Lost {
        session: String,
        after_ms: u64,
        busy: bool,
    },
    /// Its views went to none, or from none (not journaled; the pages are told).
    Views {
        session: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    Position,
    Stop,
    /// `devtab terminal end`, the menu bar's End Page Sessions.
    Devtab,
}

impl EndedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            EndedBy::Position => "position",
            EndedBy::Stop => "stop",
            EndedBy::Devtab => "devtab",
        }
    }
}

type NoteSink = Arc<dyn Fn(&Note) + Send + Sync>;

/// The body of one of a page's session's threads.
type SessionThread = fn(&Arc<Inner>, &Arc<Session>, &Arc<dyn Pty>);

/// The registry of sessions.
pub struct Terminals {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pty: Mutex<Arc<dyn PtyHost>>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) limits: TerminalLimits,
    registry: Mutex<Registry>,
    /// Set by a test; without it each session asks for its own ([`Launch::now`]).
    launch: Mutex<Option<Launch>>,
    position: Mutex<Arc<dyn PositionPolicy>>,
    size: Mutex<Arc<dyn SharedSizePolicy>>,
    notes: Mutex<Option<NoteSink>>,
    /// How a page's shell is made to mark its prompts when the page asks (`shell_marks`).
    shell_marks: Mutex<Arc<dyn shell_marks::ShellMarks>>,
    /// Steps of the acknowledgements (`ack_is_constant_work`).
    ack_steps: AtomicU64,
}

#[derive(Default)]
struct Registry {
    sessions: Vec<Arc<Session>>,
    attachments: HashMap<String, Arc<Session>>,
    /// After how long a session without a view ends (the supervisor's setting; `None`: the default, 24 hours).
    lost_after: Option<LostAfter>,
    /// When it has waited long enough (`None`: [`WallAndAwake`]).
    lost_policy: Option<Arc<dyn LostPolicy>>,
}

impl Registry {
    fn lost_after(&self) -> LostAfter {
        self.lost_after.unwrap_or(LostAfter::DEFAULT)
    }

    fn lost_policy(&self) -> Arc<dyn LostPolicy> {
        self.lost_policy
            .clone()
            .unwrap_or_else(|| Arc::new(WallAndAwake))
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits on `cv` at most `ms` milliseconds of real time.
pub(crate) fn wait_ms<'a, T>(cv: &Condvar, guard: MutexGuard<'a, T>, ms: u64) -> MutexGuard<'a, T> {
    cv.wait_timeout(guard, Duration::from_millis(ms.max(1)))
        .map_or_else(|e| e.into_inner().0, |(g, _)| g)
}

impl Terminals {
    pub fn new(pty: Arc<dyn PtyHost>, clock: Arc<dyn Clock>, limits: TerminalLimits) -> Self {
        Self {
            inner: Arc::new(Inner {
                pty: Mutex::new(pty),
                clock,
                limits,
                registry: Mutex::new(Registry::default()),
                launch: Mutex::new(None),
                position: Mutex::new(Arc::new(EndOnOff)),
                size: Mutex::new(Arc::new(LatestInput)),
                notes: Mutex::new(None),
                shell_marks: Mutex::new(Arc::new(shell_marks::NoMarks)),
                ack_steps: AtomicU64::new(0),
            }),
        }
    }

    /// The supervisor's registry: the system's PTYs, the limits it announces, the shell's marks from the companion's
    /// scripts in `shell_dir` (`Layout::shell`).
    pub fn system(
        clock: Arc<dyn Clock>,
        limits: &devtab_companion_api::limits::Limits,
        shell_dir: PathBuf,
    ) -> Self {
        let terminals = Self::new(
            Arc::new(pty::PortablePtyHost),
            clock,
            TerminalLimits::from_limits(limits),
        );
        terminals.set_shell_marks(Arc::new(shell_marks::CompanionScripts::new(shell_dir)));
        terminals
    }

    pub fn limits(&self) -> TerminalLimits {
        self.inner.limits
    }

    /// The environment every shell is built from, instead of [`Launch::now`] (a test's, with a temporary home).
    pub fn set_launch(&self, launch: Launch) {
        *lock(&self.inner.launch) = Some(launch);
    }

    /// Where the PTYs of the page's sessions come from (a test's supervisor: [`pty::FakePtyHost`]).
    pub fn set_pty_host(&self, host: Arc<dyn PtyHost>) {
        *lock(&self.inner.pty) = host;
    }

    pub fn set_position_policy(&self, policy: Arc<dyn PositionPolicy>) {
        *lock(&self.inner.position) = policy;
    }

    pub fn set_size_policy(&self, policy: Arc<dyn SharedSizePolicy>) {
        *lock(&self.inner.size) = policy;
    }

    /// How a page's shell marks its prompts (the supervisor's: the companion's scripts in its state folder).
    pub fn set_shell_marks(&self, marks: Arc<dyn shell_marks::ShellMarks>) {
        *lock(&self.inner.shell_marks) = marks;
    }

    /// Who hears of a program's end and of an end the companion made itself (the journal).
    pub fn on_note(&self, sink: Box<dyn Fn(&Note) + Send + Sync>) {
        *lock(&self.inner.notes) = Some(Arc::from(sink));
    }

    /// Opens the person's shell in a new PTY.
    pub fn open(&self, start: Start, columns: u16, rows: u16) -> Result<Opened, TermError> {
        self.open_with(None, start, columns, rows, None, false)
    }

    /// [`Terminals::open`] for a page of the browser profile `owner`, with the page's theme, for `COLORFGBG`, and with
    /// the shell's marks when `shell_marks`.
    pub fn open_with(
        &self,
        owner: Option<String>,
        start: Start,
        columns: u16,
        rows: u16,
        background: Option<Background>,
        shell_marks: bool,
    ) -> Result<Opened, TermError> {
        let inner = &self.inner;
        inner.check_size(columns, rows)?;
        let set = lock(&inner.launch).clone();
        let launch = set.unwrap_or_else(Launch::now);
        let cwd = {
            let mut reg = lock(&inner.registry);
            inner.prune(&mut reg);
            inner.check_room(&reg)?;
            match start {
                Start::Home => launch.home(),
                Start::Folder(folder) => folder,
                Start::Like(id) => {
                    let other = find(&reg, &id).ok_or(TermError::SessionGone(id))?;
                    front_cwd(&other).unwrap_or_else(|| launch.home())
                }
            }
        };
        let mut request = shell::shell_request_in(&launch, cwd, columns, rows, background);
        let title = shell::shell_name(&request.program);
        // The scripts are written, when they must be, outside the registry's lock.
        let marks = if shell_marks {
            let way = lock(&inner.shell_marks).clone();
            way.apply(&mut request)
        } else {
            devtab_companion_api::methods::ShellMarksState::Off
        };
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        inner.check_room(&reg)?;
        let mut opened = inner.spawn_page(&mut reg, &request, title, owner)?;
        opened.marks = marks;
        Ok(opened)
    }

    /// Runs `request` as a page's session: the tests' programs (`head`, `sh -c …`); the product opens only shells.
    #[cfg(test)]
    pub(crate) fn open_request(&self, request: &PtyRequest) -> Result<Opened, TermError> {
        let mut reg = lock(&self.inner.registry);
        self.inner.check_room(&reg)?;
        self.inner
            .spawn_page(&mut reg, request, shell::shell_name(&request.program), None)
    }

    /// The mirror of `devtab run`: a person's session fed by [`Mirror::push`].
    pub fn add_mirror(&self, title: String, columns: u16, rows: u16) -> Result<Mirror, TermError> {
        let inner = &self.inner;
        inner.check_size(columns, rows)?;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        inner.check_room(&reg)?;
        let id = new_id(&reg, crate::config::new_terminal_id, "t_");
        let session = Arc::new(Session {
            id,
            origin: Origin::Person,
            owner: None,
            started_ms: inner.clock.now_ms(),
            title,
            pty: None,
            state: Mutex::new(State::new(inner.limits.ring_bytes, columns, rows, false)),
            changed: Condvar::new(),
        });
        reg.sessions.push(session.clone());
        Ok(Mirror {
            inner: inner.clone(),
            session,
        })
    }

    /// Attaches to a session: its stream starts with `Start`, then the output from `from` (the ring's start when
    /// none or older), within the credit.
    pub fn attach(
        &self,
        session: &str,
        from: Option<u64>,
        input_allowed: bool,
    ) -> Result<Attachment, TermError> {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let s = find(&reg, session).ok_or_else(|| TermError::SessionGone(session.to_owned()))?;
        let id = new_id(&reg, crate::config::new_attachment_id, "a_");
        let mut st = lock(&s.state);
        if st.viewers.len() >= inner.limits.max_viewers as usize {
            return Err(TermError::TooMany {
                limit: inner.limits.max_viewers,
                without_view: None,
            });
        }
        let (start, end) = (st.ring.start(), st.ring.end());
        let (from, truncated) = match from {
            None => (start, false),
            Some(f) if f > end => return Err(TermError::Invalid { field: "from" }),
            Some(f) if f < start => (start, true),
            Some(f) => (f, false),
        };
        let lead = st.viewers.is_empty();
        if lead {
            st.lead = Some(id.clone());
        }
        let input = input_allowed && s.origin == Origin::Page;
        let ended = match st.life {
            Life::Exited { code, .. } => Some(AttachEnd {
                reason: EndReason::Exited,
                code,
            }),
            Life::Running => None,
        };
        let first = AttachPart::Start {
            attachment: id.clone(),
            session: s.id.clone(),
            from,
            end,
            truncated,
            columns: st.columns,
            rows: st.rows,
            input,
            lead,
        };
        // A running session that had no view has one now.
        let first_view = st.running() && !st.ending && st.views() == 0;
        st.without_view = None;
        st.viewers.push(session::Viewer {
            id: id.clone(),
            sent: from,
            acked: from,
            lagging: false,
            held_since: None,
            input,
            parts: std::iter::once(first).collect(),
            end: ended,
        });
        s.changed.notify_all();
        drop(st);
        reg.attachments.insert(id.clone(), s.clone());
        drop(reg);
        if first_view {
            inner.note(&Note::Views {
                session: s.id.clone(),
            });
        }
        Ok(Attachment {
            id,
            inner: inner.clone(),
            session: s,
        })
    }

    /// The attachment acknowledges `bytes` more of what it was sent.
    pub fn ack(&self, attachment: &str, bytes: u64) -> Result<(), TermError> {
        let inner = &self.inner;
        let s = inner.session_of(attachment)?;
        let mut st = lock(&s.state);
        let end = st.ring.end();
        let mut found = None;
        for (i, v) in st.viewers.iter().enumerate() {
            inner.ack_steps.fetch_add(1, Ordering::Relaxed);
            if v.id == attachment {
                found = Some(i);
                break;
            }
        }
        let i = found.ok_or_else(|| TermError::SessionGone(attachment.to_owned()))?;
        let window = inner.limits.credit_window_bytes;
        let v = &mut st.viewers[i];
        if bytes == 0 || bytes > v.sent - v.acked {
            return Err(TermError::Invalid { field: "bytes" });
        }
        v.acked += bytes;
        if v.lagging && end - v.acked < window {
            v.lagging = false;
        }
        s.changed.notify_all();
        Ok(())
    }

    /// Input from an attachment, which becomes the lead.
    pub fn input(&self, attachment: &str, bytes: &[u8]) -> Result<(), TermError> {
        let inner = &self.inner;
        let s = inner.session_of(attachment)?;
        let pty = {
            let mut st = lock(&s.state);
            if !st.viewers.iter().any(|v| v.id == attachment) {
                return Err(TermError::SessionGone(attachment.to_owned()));
            }
            if s.origin == Origin::Person {
                return Err(TermError::ReadOnly(s.id.clone()));
            }
            if !st.running() || st.ending {
                return Err(TermError::SessionGone(s.id.clone()));
            }
            if bytes.is_empty() || bytes.len() > inner.limits.max_input_bytes {
                return Err(TermError::Invalid { field: "data" });
            }
            if st.lead.as_deref() != Some(attachment) {
                let before = st.lead.replace(attachment.to_owned());
                for v in &mut st.viewers {
                    if v.id == attachment {
                        v.parts.push_back(AttachPart::Lead { lead: true });
                    } else if before.as_deref() == Some(v.id.as_str()) {
                        v.parts.push_back(AttachPart::Lead { lead: false });
                    }
                }
                s.changed.notify_all();
            }
            s.pty.clone()
        };
        let pty = pty.ok_or_else(|| TermError::ReadOnly(s.id.clone()))?;
        pty.write(bytes)
            .map_err(|_| TermError::SessionGone(s.id.clone()))
    }

    /// A new size from an attachment; `false` when the shared-size rule does not take it (not the lead).
    pub fn resize(&self, attachment: &str, columns: u16, rows: u16) -> Result<bool, TermError> {
        let inner = &self.inner;
        let s = inner.session_of(attachment)?;
        let mut st = lock(&s.state);
        if !st.viewers.iter().any(|v| v.id == attachment) {
            return Err(TermError::SessionGone(attachment.to_owned()));
        }
        if s.origin == Origin::Person {
            return Err(TermError::ReadOnly(s.id.clone()));
        }
        inner.check_size(columns, rows)?;
        if !st.running() {
            return Err(TermError::SessionGone(s.id.clone()));
        }
        let is_lead = st.lead.as_deref() == Some(attachment);
        if !lock(&inner.size).applies(is_lead) {
            return Ok(false);
        }
        if let Some(pty) = &s.pty {
            pty.resize(columns, rows)
                .map_err(|_| TermError::SessionGone(s.id.clone()))?;
        }
        set_size(&mut st, columns, rows);
        s.changed.notify_all();
        Ok(true)
    }

    /// Takes an attachment away; its credit no longer holds the gate. The session lives on without it.
    pub fn detach(&self, attachment: &str) {
        self.inner.detach(attachment);
    }

    /// Ends a page's session: a hang-up, a kill after `KILL_GRACE_MS`; its attachments end with `Ended`. An exited
    /// one: `false`, and its record goes.
    pub fn end(&self, session: &str) -> Result<bool, TermError> {
        self.end_noted(session, None)
    }

    /// [`Terminals::end`] asked by someone other than the page (`devtab terminal end`): the journal hears of it.
    pub fn end_as(&self, session: &str, by: EndedBy) -> Result<bool, TermError> {
        self.end_noted(session, Some(by))
    }

    fn end_noted(&self, session: &str, by: Option<EndedBy>) -> Result<bool, TermError> {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let s = find(&reg, session).ok_or_else(|| TermError::SessionGone(session.to_owned()))?;
        if s.origin == Origin::Person {
            return Err(TermError::ReadOnly(s.id.clone()));
        }
        let exited = matches!(lock(&s.state).life, Life::Exited { .. });
        if exited {
            drop_session(&mut reg, &s, ENDED);
            return Ok(false);
        }
        let asked = inner.end_session(&s, EndReason::Ended);
        drop(reg);
        if let (true, Some(by)) = (asked, by) {
            inner.note(&Note::Ended {
                session: s.id.clone(),
                by,
            });
        }
        Ok(true)
    }

    /// Ends every running session of the page, asked `by` someone other than the page; how many.
    pub fn end_page_sessions(&self, by: EndedBy) -> u32 {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let page: Vec<Arc<Session>> = reg
            .sessions
            .iter()
            .filter(|s| s.origin == Origin::Page)
            .cloned()
            .collect();
        let ended: Vec<String> = page
            .iter()
            .filter(|s| inner.end_session(s, EndReason::Ended))
            .map(|s| s.id.clone())
            .collect();
        drop(reg);
        for session in &ended {
            inner.note(&Note::Ended {
                session: session.clone(),
                by,
            });
        }
        u32::try_from(ended.len()).unwrap_or(u32::MAX)
    }

    /// The home folder of the sessions' start environment: where `~/…` of a link in their output points.
    pub fn home(&self) -> PathBuf {
        let set = lock(&self.inner.launch).clone();
        set.unwrap_or_else(Launch::inherited).home()
    }

    /// Where a relative path in a session's output starts: the folder of the program in front of it now (else of its
    /// own program), as for a start `like` it. `Ok(None)` when that cannot be told — a person's session (its PTY is in
    /// `devtab run`), an exited one, a folder the system does not give; `SessionGone` when there is no such session.
    pub fn folder_of(&self, session: &str) -> Result<Option<PathBuf>, TermError> {
        let mut reg = lock(&self.inner.registry);
        self.inner.prune(&mut reg);
        let s = find(&reg, session).ok_or_else(|| TermError::SessionGone(session.to_owned()))?;
        drop(reg);
        if lock(&s.state).life != Life::Running {
            return Ok(None);
        }
        Ok(front_cwd(&s))
    }

    /// Every session, by start and id.
    pub fn list(&self) -> Vec<SessionLine> {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let (after, policy) = (reg.lost_after(), reg.lost_policy());
        let (now, awake) = (inner.clock.now_ms(), inner.clock.awake_ms());
        let mut lines: Vec<SessionLine> = reg.sessions.iter().map(|s| line(s)).collect();
        for l in &mut lines {
            l.ends_at_ms = l
                .without_view
                .and_then(|w| policy.ends_at(&w, after, now, awake));
        }
        lines.sort_by(|a, b| {
            a.started_ms
                .cmp(&b.started_ms)
                .then_with(|| a.session.cmp(&b.session))
        });
        lines
    }

    /// One session's line, while the registry has it (running, or ended and not yet dropped).
    pub fn line_of(&self, session: &str) -> Option<SessionLine> {
        let mut reg = lock(&self.inner.registry);
        self.inner.prune(&mut reg);
        find(&reg, session).map(|s| line(&s))
    }

    /// Sessions running whose program runs another (`busy` of `terminal.state`: on unix a process group other than
    /// the shell's in front; on Windows a child of the shell), of both origins: what holds an update's installation.
    pub fn busy_count(&self) -> u32 {
        let mut reg = lock(&self.inner.registry);
        self.inner.prune(&mut reg);
        let n = reg
            .sessions
            .iter()
            .filter(|s| {
                lock(&s.state).life == Life::Running
                    && s.pty.as_ref().is_some_and(|p| busy(p.as_ref()))
            })
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Sessions running, of both origins.
    pub fn live_count(&self) -> u32 {
        let mut reg = lock(&self.inner.registry);
        self.inner.prune(&mut reg);
        live(&reg)
    }

    /// Whose the running sessions are ([`SessionLine::owner`]): how many each browser profile sees.
    pub fn live_owners(&self) -> Vec<Option<String>> {
        let mut reg = lock(&self.inner.registry);
        self.inner.prune(&mut reg);
        reg.sessions
            .iter()
            .filter(|s| lock(&s.state).life == Life::Running)
            .map(|s| s.owner.clone())
            .collect()
    }

    /// What a change of the terminal's position does, by the position policy; how many sessions it ended.
    pub fn on_position(&self, before: TerminalPosition, after: TerminalPosition) -> u32 {
        let inner = &self.inner;
        let effect = lock(&inner.position).on_change(before, after);
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let mut ended = Vec::new();
        let position = AttachEnd {
            reason: EndReason::Position,
            code: None,
        };
        for s in reg.sessions.clone() {
            match s.origin {
                Origin::Page if effect.end_page => {
                    if inner.end_session(&s, EndReason::Position) {
                        ended.push(s.id.clone());
                    }
                    drop_session(&mut reg, &s, position);
                }
                Origin::Person if effect.close_mirrors => {
                    lock(&s.state).mirror_closed = Some(MirrorClosed::Position);
                    drop_session(&mut reg, &s, position);
                }
                Origin::Page => {
                    if let Some(input) = effect.input {
                        let mut st = lock(&s.state);
                        for v in st.viewers.iter_mut().filter(|v| v.end.is_none()) {
                            v.input = input;
                            v.parts.push_back(AttachPart::Input { input });
                        }
                        s.changed.notify_all();
                    }
                }
                Origin::Person => {}
            }
        }
        drop(reg);
        for session in &ended {
            inner.note(&Note::Ended {
                session: session.clone(),
                by: EndedBy::Position,
            });
        }
        u32::try_from(ended.len()).unwrap_or(u32::MAX)
    }

    /// The setting of sessions without a view (the supervisor's, from `terminal-lost.json`).
    pub fn set_lost_after(&self, after: LostAfter) {
        lock(&self.inner.registry).lost_after = Some(after);
    }

    pub fn lost_after(&self) -> LostAfter {
        lock(&self.inner.registry).lost_after()
    }

    /// When a session without a view has waited long enough (the default: [`WallAndAwake`]).
    pub fn set_lost_policy(&self, policy: Arc<dyn LostPolicy>) {
        lock(&self.inner.registry).lost_policy = Some(policy);
    }

    /// Ends every running session of the page that has no view now, asked `by` someone other than the page; how
    /// many.
    pub fn end_without_view(&self, by: EndedBy) -> u32 {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let lost: Vec<Arc<Session>> = reg
            .sessions
            .iter()
            .filter(|s| s.origin == Origin::Page && without_a_view(&lock(&s.state)))
            .cloned()
            .collect();
        let ended: Vec<String> = lost
            .iter()
            .filter(|s| inner.end_session(s, EndReason::Ended))
            .map(|s| s.id.clone())
            .collect();
        drop(reg);
        for session in &ended {
            inner.note(&Note::Ended {
                session: session.clone(),
                by,
            });
        }
        u32::try_from(ended.len()).unwrap_or(u32::MAX)
    }

    /// The minute's look at the clocks of the sessions without a view: each that ran out of time by the setting
    /// ends, as `terminal.end` ends it, whether a program runs in it or not (the owner's decision); the journal hears
    /// of it. The ids ended, each with whether a program other than the shell ran.
    pub fn end_ran_out(&self) -> Vec<(String, bool)> {
        let inner = &self.inner;
        let mut reg = lock(&inner.registry);
        inner.prune(&mut reg);
        let (after, policy) = (reg.lost_after(), reg.lost_policy());
        let Some(after_ms) = after.ms() else {
            return Vec::new();
        };
        let (now, awake) = (inner.clock.now_ms(), inner.clock.awake_ms());
        let due: Vec<Arc<Session>> = reg
            .sessions
            .iter()
            .filter(|s| {
                let st = lock(&s.state);
                s.origin == Origin::Page
                    && without_a_view(&st)
                    && st
                        .without_view
                        .is_some_and(|w| policy.ran_out(&w, after, now, awake))
            })
            .cloned()
            .collect();
        let mut ended = Vec::new();
        for s in due {
            let was_busy = s.pty.as_ref().is_some_and(|p| busy(p.as_ref()));
            if inner.end_session(&s, EndReason::Ended) {
                ended.push((s.id.clone(), was_busy));
            }
        }
        drop(reg);
        for (session, busy) in &ended {
            inner.note(&Note::Lost {
                session: session.clone(),
                after_ms,
                busy: *busy,
            });
        }
        ended
    }

    /// The supervisor stops: every program hung up, then killed without waiting; the mirrors closed.
    pub fn stop_all(&self) {
        let inner = &self.inner;
        let sessions = std::mem::take(&mut lock(&inner.registry).sessions);
        let mut ended = Vec::new();
        for s in &sessions {
            let mut st = lock(&s.state);
            if s.origin == Origin::Person {
                st.mirror_closed = Some(MirrorClosed::Ended);
            } else if st.running() && !st.ending {
                ended.push(s.id.clone());
            }
            st.ending = true;
            st.removed = true;
            st.end_viewers(ENDED);
            s.changed.notify_all();
        }
        for pty in sessions.iter().filter_map(|s| s.pty.as_ref()) {
            pty.hang_up();
        }
        for pty in sessions.iter().filter_map(|s| s.pty.as_ref()) {
            pty.kill();
        }
        for session in ended {
            inner.note(&Note::Ended {
                session,
                by: EndedBy::Stop,
            });
        }
    }

    /// The memory the sessions hold: their rings (allocated, not used), arrival marks and readers' buffers.
    pub fn heap_bytes(&self) -> usize {
        let reg = lock(&self.inner.registry);
        reg.sessions
            .iter()
            .map(|s| lock(&s.state).heap_bytes(&self.inner.limits))
            .sum()
    }

    /// Waits (against a hang only) until `ok` holds for the state of `session`.
    #[cfg(test)]
    pub(crate) fn wait_state(&self, session: &str, what: &str, ok: impl Fn(&State) -> bool) {
        let s = find(&lock(&self.inner.registry), session).expect("the session");
        wait_on(&s, what, ok);
    }

    /// The memory of a session's ring.
    #[cfg(test)]
    pub(crate) fn ring_heap(&self, session: &str) -> usize {
        let s = find(&lock(&self.inner.registry), session).expect("the session");
        lock(&s.state).ring.heap_bytes()
    }

    /// A page's session's program and the process in front of it.
    #[cfg(test)]
    pub(crate) fn pids(&self, session: &str) -> (Option<u32>, Option<u32>) {
        let s = find(&lock(&self.inner.registry), session).expect("the session");
        s.pty
            .as_ref()
            .map_or((None, None), |p| (p.pid(), p.foreground()))
    }

    #[cfg(test)]
    pub(crate) fn ack_steps(&self) -> u64 {
        self.inner.ack_steps.load(Ordering::Relaxed)
    }
}

/// Nobody can reach the sessions of a registry that is gone: they end with it.
impl Drop for Terminals {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// Waits (against a hang only: `PATIENCE`) until `ok` holds for the state of `s`.
#[cfg(test)]
pub(crate) fn wait_on(s: &Session, what: &str, ok: impl Fn(&State) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut st = lock(&s.state);
    while !ok(&st) {
        assert!(std::time::Instant::now() < deadline, "{what}");
        st = wait_ms(&s.changed, st, session::LOOK_MS);
    }
}

const ENDED: AttachEnd = AttachEnd {
    reason: EndReason::Ended,
    code: None,
};

/// The copy of a `devtab run`: the person's terminal feeds it; the companion only keeps and shows it.
pub struct Mirror {
    inner: Arc<Inner>,
    session: Arc<Session>,
}

impl Mirror {
    pub fn id(&self) -> &str {
        &self.session.id
    }

    pub fn push(&self, bytes: &[u8]) {
        let mut st = lock(&self.session.state);
        if st.running() {
            st.push(bytes, self.inner.clock.now_ms());
            self.session.changed.notify_all();
        }
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        let mut st = lock(&self.session.state);
        if st.running() {
            set_size(&mut st, columns, rows);
            self.session.changed.notify_all();
        }
    }

    /// `bytes` of output the copy missed: the offsets move on without data; attachments get `Skip`.
    pub fn gap(&self, bytes: u64) {
        let mut st = lock(&self.session.state);
        if st.running() {
            st.ring.skip(bytes);
            self.session.changed.notify_all();
        }
    }

    /// The program ended. Nothing for a mirror the companion closed: its session is gone already.
    pub fn exit(&self, code: Option<i64>) {
        if lock(&self.session.state).removed {
            return;
        }
        self.inner.finish(&self.session, code);
    }

    /// Whether the companion closed it, and why.
    pub fn closed(&self) -> Option<MirrorClosed> {
        lock(&self.session.state).mirror_closed
    }

    /// Waits until the companion closes the mirror (why) or its session ends otherwise (`None`).
    pub fn wait_closed(&self) -> Option<MirrorClosed> {
        let mut st = lock(&self.session.state);
        while st.mirror_closed.is_none() && st.life == Life::Running && !st.removed {
            st = self
                .session
                .changed
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
        st.mirror_closed
    }
}

fn find(reg: &Registry, id: &str) -> Option<Arc<Session>> {
    reg.sessions.iter().find(|s| s.id == id).cloned()
}

fn live(reg: &Registry) -> u32 {
    let n = reg
        .sessions
        .iter()
        .filter(|s| lock(&s.state).life == Life::Running)
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Whether a session runs, is not being ended, and has no view (the person's sessions are left out by the callers).
fn without_a_view(st: &State) -> bool {
    st.running() && !st.ending && st.views() == 0
}

/// The running sessions of the page without a view.
fn lost_count(reg: &Registry) -> u32 {
    let n = reg
        .sessions
        .iter()
        .filter(|s| s.origin == Origin::Page && without_a_view(&lock(&s.state)))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// One of `config`'s makers of ids.
type MakeId = fn(&dyn Fn(&str) -> bool) -> std::io::Result<String>;

/// A new id with `make` (the system's random source); a counter's when the system gives no random bytes.
fn new_id(reg: &Registry, make: MakeId, prefix: &str) -> String {
    let taken = |id: &str| find(reg, id).is_some() || reg.attachments.contains_key(id);
    make(&taken).unwrap_or_else(|_| {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let id = format!("{prefix}{}", base32_10(n));
            if !taken(&id) {
                return id;
            }
        }
    })
}

fn base32_10(mut n: u64) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = [b'a'; 10];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[usize::try_from(n % 32).unwrap_or(0)];
        n /= 32;
    }
    out.iter().map(|&b| char::from(b)).collect()
}

fn set_size(st: &mut State, columns: u16, rows: u16) {
    st.columns = columns;
    st.rows = rows;
    for v in st.viewers.iter_mut().filter(|v| v.end.is_none()) {
        v.parts.push_back(AttachPart::Resize { columns, rows });
    }
}

/// Takes a session out of the registry: its attachments end with `end`, its output goes.
fn drop_session(reg: &mut Registry, s: &Arc<Session>, end: AttachEnd) {
    reg.sessions.retain(|other| !Arc::ptr_eq(other, s));
    let mut st = lock(&s.state);
    st.removed = true;
    st.ring = ring::Ring::new(1);
    st.marks = session::Marks::default();
    for v in &mut st.viewers {
        // An exited session's pending end gives way: its output is gone.
        if v.end.is_none_or(|e| e.reason == EndReason::Exited) {
            v.end = Some(end);
        }
    }
    s.changed.notify_all();
}

/// The process in front of a session (else its program), as a pid of the system.
fn front_pid(pty: &dyn Pty) -> Option<i32> {
    pty.foreground()
        .or_else(|| pty.pid())
        .and_then(|p| i32::try_from(p).ok())
}

/// Where the program in front of a session is.
fn front_cwd(s: &Session) -> Option<PathBuf> {
    let pty = s.pty.as_ref()?;
    crate::sys::process_cwd(front_pid(pty.as_ref())?)
}

/// The longest title shown.
const MAX_TITLE_CHARS: usize = 64;

fn line(s: &Session) -> SessionLine {
    let st = lock(&s.state);
    let running = st.life == Life::Running;
    let (title, busy) = match (&s.pty, running) {
        (Some(pty), true) => (
            front_title(pty.as_ref()).unwrap_or_else(|| s.title.clone()),
            busy(pty.as_ref()),
        ),
        _ => (s.title.clone(), false),
    };
    let (state, code) = match st.life {
        Life::Running => ("running", None),
        Life::Exited { code, .. } => ("exited", code),
    };
    SessionLine {
        session: s.id.clone(),
        origin: s.origin.as_str(),
        owner: s.owner.clone(),
        state,
        code,
        title,
        columns: st.columns,
        rows: st.rows,
        started_ms: s.started_ms,
        viewers: u32::try_from(st.viewers.iter().filter(|v| v.end.is_none()).count())
            .unwrap_or(u32::MAX),
        busy,
        end: st.ring.end(),
        without_view: if s.origin == Origin::Page && without_a_view(&st) {
            st.without_view
        } else {
            None
        },
        ends_at_ms: None,
    }
}

/// The name of the program in front: its executable's file name without control characters, at most 64 characters.
/// None on Windows, which has no process in front: there the title stays the shell's name.
fn front_title(pty: &dyn Pty) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    let path = crate::sys::process_path(front_pid(pty)?)?;
    let title: String = path
        .file_name()?
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    (!title.is_empty()).then_some(title)
}

/// Whether the session's program runs another: on unix a process group other than the program's is in front; on
/// Windows, which has no foreground group, the shell has a child process that still runs.
fn busy(pty: &dyn Pty) -> bool {
    #[cfg(unix)]
    {
        matches!((pty.foreground(), pty.pid()), (Some(front), Some(own)) if front != own)
    }
    #[cfg(windows)]
    {
        pty.pid().is_some_and(crate::sys::has_child_processes)
    }
}

impl Inner {
    fn note(&self, note: &Note) {
        let sink = lock(&self.notes).clone();
        if let Some(sink) = sink {
            sink(note);
        }
    }

    fn check_size(&self, columns: u16, rows: u16) -> Result<(), TermError> {
        if !(2..=self.limits.max_columns).contains(&columns) {
            return Err(TermError::Invalid { field: "columns" });
        }
        if !(1..=self.limits.max_rows).contains(&rows) {
            return Err(TermError::Invalid { field: "rows" });
        }
        Ok(())
    }

    /// Room for one more session; the sessions without a view count too, and none is ended to make room (the
    /// seam of the limit: refuse, saying how many have no view; the other way would end the oldest of them).
    fn check_room(&self, reg: &Registry) -> Result<(), TermError> {
        if live(reg) >= self.limits.max_terminal_sessions {
            return Err(TermError::TooMany {
                limit: self.limits.max_terminal_sessions,
                without_view: Some(lost_count(reg)),
            });
        }
        Ok(())
    }

    /// Now, on both clocks: since when a session that loses its last view now has had none.
    fn without_view_now(&self) -> WithoutView {
        WithoutView {
            since_wall_ms: self.clock.now_ms(),
            since_awake_ms: self.clock.awake_ms(),
        }
    }

    /// Drops the exited sessions kept longer than `EXITED_KEEP_MS`.
    fn prune(&self, reg: &mut Registry) {
        let now = self.clock.now_ms();
        let keep = self.limits.exited_keep_ms;
        let old: Vec<Arc<Session>> = reg
            .sessions
            .iter()
            .filter(|s| {
                matches!(lock(&s.state).life, Life::Exited { at_ms, .. } if now.saturating_sub(at_ms) >= keep)
            })
            .cloned()
            .collect();
        for s in old {
            drop_session(reg, &s, DROPPED);
        }
    }

    fn spawn_page(
        self: &Arc<Self>,
        reg: &mut Registry,
        request: &PtyRequest,
        title: String,
        owner: Option<String>,
    ) -> Result<Opened, TermError> {
        let host = lock(&self.pty).clone();
        let pty: Arc<dyn Pty> = Arc::from(host.spawn(request).map_err(TermError::PtyFailed)?);
        let id = new_id(reg, crate::config::new_terminal_id, "t_");
        let session = Arc::new(Session {
            id: id.clone(),
            origin: Origin::Page,
            owner,
            started_ms: self.clock.now_ms(),
            title: title.clone(),
            pty: Some(pty.clone()),
            state: Mutex::new(State::new(
                self.limits.ring_bytes,
                request.columns,
                request.rows,
                true,
            )),
            changed: Condvar::new(),
        });
        let threads = [
            ("devtabd-term-read", session::read_loop as SessionThread),
            ("devtabd-term-wait", session::wait_loop),
        ];
        for (name, body) in threads {
            let (inner, s, p) = (self.clone(), session.clone(), pty.clone());
            let started = std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || body(&inner, &s, &p));
            if started.is_err() {
                lock(&session.state).removed = true;
                session.changed.notify_all();
                pty.kill();
                return Err(TermError::PtyFailed(PtyStage::Spawn));
            }
        }
        // No view yet: should the page never attach, the session's clock runs from its start.
        lock(&session.state).without_view = Some(self.without_view_now());
        reg.sessions.push(session);
        Ok(Opened {
            session: id,
            title,
            marks: devtab_companion_api::methods::ShellMarksState::Off,
        })
    }

    fn session_of(&self, attachment: &str) -> Result<Arc<Session>, TermError> {
        lock(&self.registry)
            .attachments
            .get(attachment)
            .cloned()
            .ok_or_else(|| TermError::SessionGone(attachment.to_owned()))
    }

    /// Takes an attachment away. When it was the last view of a running session, the session is without a view
    /// from now (its clock starts, for a session of the page) and the pages are told.
    pub(crate) fn detach(&self, attachment: &str) {
        let s = lock(&self.registry).attachments.remove(attachment);
        let Some(s) = s else {
            return;
        };
        let mut st = lock(&s.state);
        if !st.remove_viewer(attachment) {
            return;
        }
        s.changed.notify_all();
        let last = !st.ending && st.running() && st.views() == 0;
        if !last {
            return;
        }
        if s.origin == Origin::Page {
            st.without_view = Some(self.without_view_now());
        }
        drop(st);
        self.note(&Note::Views {
            session: s.id.clone(),
        });
    }

    pub(crate) fn forget_attachment(&self, attachment: &str) {
        lock(&self.registry).attachments.remove(attachment);
    }

    /// Asks a running page's program to end: its attachments end with `reason`, a hang-up now, a kill after the
    /// grace. False when it was not running or already asked.
    fn end_session(self: &Arc<Self>, s: &Arc<Session>, reason: EndReason) -> bool {
        let Some(pty) = s.pty.clone() else {
            return false;
        };
        {
            let mut st = lock(&s.state);
            if st.life != Life::Running || st.ending {
                return false;
            }
            st.ending = true;
            st.end_viewers(AttachEnd { reason, code: None });
            s.changed.notify_all();
        }
        let deadline = self
            .clock
            .now_ms()
            .saturating_add(self.limits.kill_grace_ms);
        pty.hang_up();
        let (inner, s2, p) = (self.clone(), s.clone(), pty.clone());
        if std::thread::Builder::new()
            .name("devtabd-term-end".to_owned())
            .spawn(move || session::kill_after_grace(&inner, &s2, &p, deadline))
            .is_err()
        {
            pty.kill();
        }
        true
    }

    /// A session's program ended: its attachments get the rest and `Exited`, its ring is cut, and the oldest exited
    /// session beyond `MAX_EXITED_KEPT` is dropped.
    pub(crate) fn finish(&self, s: &Arc<Session>, code: Option<i64>) {
        let mut reg = lock(&self.registry);
        let now = self.clock.now_ms();
        {
            let mut st = lock(&s.state);
            if st.life != Life::Running {
                return;
            }
            st.life = Life::Exited { code, at_ms: now };
            st.ring.trim_to(self.limits.exited_ring_bytes);
            // Nothing more comes: the arrival times no longer matter (the rest is sent at once).
            st.marks = session::Marks::default();
            st.end_viewers(AttachEnd {
                reason: EndReason::Exited,
                code,
            });
            s.changed.notify_all();
        }
        let mut exited: Vec<(u64, Arc<Session>)> = reg
            .sessions
            .iter()
            .filter_map(|other| match lock(&other.state).life {
                Life::Exited { at_ms, .. } => Some((at_ms, other.clone())),
                Life::Running => None,
            })
            .collect();
        exited.sort_by_key(|(at, _)| *at);
        let over = exited
            .len()
            .saturating_sub(self.limits.max_exited_kept as usize);
        for (_, old) in exited.into_iter().take(over) {
            drop_session(&mut reg, &old, DROPPED);
        }
        drop(reg);
        self.note(&Note::Exited {
            session: s.id.clone(),
            code,
        });
    }
}
