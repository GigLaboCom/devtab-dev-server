//! The mirror of `devtab run`: the connection on `admin.sock` that carries a copy of the program's output to the
//! companion (`terminal-mirror`, then `MirrorFrame` frames). The copy goes through a queue of `MIRROR_QUEUE_BYTES`
//! and a thread of its own: when the queue is full the copy is left out and the companion is told how much (`gap`) —
//! the person's terminal never waits for the browser. Nothing comes back but one `closed` frame when the companion
//! closes the mirror itself: there is no input from the companion.

use devtab_companion_api::admin::{
    AdminRequest, AdminResponse, MIRROR_DATA_BYTES, MirrorClosed, MirrorFrame,
};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, Layout, connect_in};
use devtab_companion_api::test_clock;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The queue of the copy to the companion; when it is full, the copy is left out, the terminal does not wait.
pub const MIRROR_QUEUE_BYTES: usize = 1_048_576;

/// The largest frame either way.
const MAX_FRAME_BYTES: usize = 1 << 20;

/// How often a wait on [`WaitClock`] looks at its time again.
pub const WAIT_SLICE_MS: u64 = 50;

/// The clock of `devtab run`'s waits after the program's end: the system's, or in a debug build the test clock's
/// (`DEVTAB_TEST_CLOCK`, `devtab_companion_api::test_clock`). A test that holds it still has those waits end only by
/// what they wait for — the program's terminal closed, the end sent to the companion — never by how long a slow
/// machine took.
#[derive(Debug, Clone)]
pub struct WaitClock(Option<PathBuf>);

impl WaitClock {
    pub fn from_env() -> Self {
        Self(test_clock::file_of(std::env::var_os(test_clock::VAR)))
    }

    pub fn now_ms(&self) -> u64 {
        self.0
            .as_deref()
            .map_or_else(test_clock::system_ms, test_clock::read)
    }
}

/// One piece of the copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Output(Vec<u8>),
    Resize { columns: u16, rows: u16 },
    Gap(u64),
    Exit(Option<i64>),
}

impl Piece {
    fn frame(self) -> MirrorFrame {
        match self {
            Piece::Output(bytes) => MirrorFrame::Output {
                data: devtab_companion_api::base64::encode(&bytes),
            },
            Piece::Resize { columns, rows } => MirrorFrame::Resize { columns, rows },
            Piece::Gap(bytes) => MirrorFrame::Gap { bytes },
            Piece::Exit(code) => MirrorFrame::Exit { code },
        }
    }
}

/// The queue of the copy: output while it fits in `capacity` bytes, a gap for what does not, in the order it came.
pub struct MirrorQueue {
    capacity: usize,
    queued: usize,
    pieces: VecDeque<Piece>,
}

impl MirrorQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            queued: 0,
            pieces: VecDeque::new(),
        }
    }

    /// The program's output, in pieces of at most `MIRROR_DATA_BYTES`; a piece that does not fit is left out.
    pub fn output(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(MIRROR_DATA_BYTES) {
            if self.queued + chunk.len() <= self.capacity {
                self.queued += chunk.len();
                self.pieces.push_back(Piece::Output(chunk.to_vec()));
            } else if let Some(Piece::Gap(missed)) = self.pieces.back_mut() {
                *missed += chunk.len() as u64;
            } else {
                self.pieces.push_back(Piece::Gap(chunk.len() as u64));
            }
        }
    }

    /// A new size or the end: always queued (they are small).
    pub fn push(&mut self, piece: Piece) {
        self.pieces.push_back(piece);
    }

    pub fn take(&mut self) -> Option<Piece> {
        let piece = self.pieces.pop_front()?;
        if let Piece::Output(bytes) = &piece {
            self.queued -= bytes.len();
        }
        Some(piece)
    }

    fn clear(&mut self) {
        self.pieces.clear();
        self.queued = 0;
    }
}

/// Why the mirror closed while the program ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// The terminal was turned off.
    Position,
    /// The companion stopped, or the connection broke.
    Stopped,
}

/// Why no mirror was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpened {
    /// The companion does not answer on its socket.
    NotRunning,
    /// It refused: its code and message.
    Refused { code: String, message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// The copy goes.
    Open,
    /// The program ended and `exit` is queued: a close now is no news.
    Finishing,
    /// `exit` went out.
    Sent,
    /// Closed or broken: nothing more goes.
    Off,
}

struct State {
    queue: MirrorQueue,
    link: Link,
    /// Frames written, so that the end waits only while the copy moves.
    written: u64,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// Tells the person once that the browser no longer shows the session.
    tell: Box<dyn Fn(Lost) + Send + Sync>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lose(&self, why: Lost) {
        let mut st = self.lock();
        let was = st.link;
        if matches!(was, Link::Open | Link::Finishing) {
            st.link = Link::Off;
            st.queue.clear();
            self.changed.notify_all();
        }
        drop(st);
        if was == Link::Open {
            (self.tell)(why);
        }
    }
}

/// An open mirror.
pub struct Mirror {
    shared: Arc<Shared>,
    pub session: String,
}

impl Mirror {
    /// Opens a mirror of `title` at this size; `tell` says (once) that the browser stopped showing it.
    pub fn open(
        layout: &Layout,
        title: &str,
        (columns, rows): (u16, u16),
        tell: Box<dyn Fn(Lost) + Send + Sync>,
    ) -> Result<Mirror, NotOpened> {
        // The socket is reached by its name inside its folder; the current folder is set back, because the program
        // starts in it.
        let here = std::env::current_dir().ok();
        let connected = connect_in(&layout.run(), ADMIN_SOCKET);
        if let Some(here) = &here {
            let _ = std::env::set_current_dir(here);
        }
        let mut stream = connected.map_err(|_| NotOpened::NotRunning)?;
        let request = AdminRequest::TerminalMirror {
            title: title.to_owned(),
            columns,
            rows,
        };
        let body = serde_json::to_vec(&request).map_err(|_| NotOpened::NotRunning)?;
        write_frame(&mut stream, &body, MAX_FRAME_BYTES).map_err(|_| NotOpened::NotRunning)?;
        let answer = read_frame(&mut stream, MAX_FRAME_BYTES)
            .ok()
            .flatten()
            .ok_or(NotOpened::NotRunning)?;
        let session = match serde_json::from_slice::<AdminResponse>(&answer) {
            Ok(AdminResponse::Ok { result }) => result["session"]
                .as_str()
                .map(str::to_owned)
                .ok_or(NotOpened::NotRunning)?,
            Ok(AdminResponse::Error { code, message }) => {
                return Err(NotOpened::Refused { code, message });
            }
            _ => return Err(NotOpened::NotRunning),
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: MirrorQueue::new(MIRROR_QUEUE_BYTES),
                link: Link::Open,
                written: 0,
            }),
            changed: Condvar::new(),
            tell,
        });
        let reader = stream.try_clone().map_err(|_| NotOpened::NotRunning)?;
        let (s1, s2) = (shared.clone(), shared.clone());
        let started = std::thread::Builder::new()
            .name("devtab-mirror-write".into())
            .spawn(move || write_loop(&s1, stream))
            .and_then(|_| {
                std::thread::Builder::new()
                    .name("devtab-mirror-read".into())
                    .spawn(move || read_loop(&s2, reader))
            });
        if started.is_err() {
            shared.lose(Lost::Stopped);
        }
        Ok(Mirror { shared, session })
    }

    /// A copy of the program's output.
    pub fn output(&self, bytes: &[u8]) {
        let mut st = self.shared.lock();
        if st.link == Link::Open {
            st.queue.output(bytes);
            self.shared.changed.notify_all();
        }
    }

    /// The person's terminal has a new size.
    pub fn resize(&self, columns: u16, rows: u16) {
        let mut st = self.shared.lock();
        if st.link == Link::Open {
            st.queue.push(Piece::Resize { columns, rows });
            self.shared.changed.notify_all();
        }
    }

    /// The program ended: `exit` is queued after the rest, and the copy gets until it stops moving for `patience_ms`
    /// of `clock` to go out. A companion that reads nothing does not keep `devtab run` from ending.
    pub fn finish(&self, code: Option<i64>, patience_ms: u64, clock: &WaitClock) {
        let shared = &self.shared;
        let mut st = shared.lock();
        if st.link != Link::Open {
            return;
        }
        st.queue.push(Piece::Exit(code));
        st.link = Link::Finishing;
        shared.changed.notify_all();
        let mut seen = st.written;
        let mut moved = clock.now_ms();
        while st.link == Link::Finishing {
            if clock.now_ms().saturating_sub(moved) >= patience_ms {
                break;
            }
            st = shared
                .changed
                .wait_timeout(st, Duration::from_millis(WAIT_SLICE_MS))
                .map_or_else(|e| e.into_inner().0, |(g, _)| g);
            if st.written != seen {
                seen = st.written;
                moved = clock.now_ms();
            }
        }
    }
}

/// Takes the queue's pieces and writes them, until `exit` went or the mirror is off.
fn write_loop(shared: &Shared, mut stream: devtab_companion_api::platform::net::UnixStream) {
    loop {
        let piece = {
            let mut st = shared.lock();
            loop {
                if matches!(st.link, Link::Off | Link::Sent) {
                    return;
                }
                if let Some(piece) = st.queue.take() {
                    break piece;
                }
                st = shared
                    .changed
                    .wait(st)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let last = matches!(piece, Piece::Exit(_));
        let written = serde_json::to_vec(&piece.frame())
            .is_ok_and(|body| write_frame(&mut stream, &body, MAX_FRAME_BYTES).is_ok());
        if !written {
            shared.lose(Lost::Stopped);
            return;
        }
        let mut st = shared.lock();
        st.written += 1;
        if last && st.link == Link::Finishing {
            st.link = Link::Sent;
        }
        shared.changed.notify_all();
        if last {
            return;
        }
    }
}

/// Waits for the companion's one frame, `closed`, or the end of the connection.
fn read_loop(shared: &Shared, mut stream: devtab_companion_api::platform::net::UnixStream) {
    let why = match read_frame(&mut stream, MAX_FRAME_BYTES) {
        Ok(Some(bytes)) => match serde_json::from_slice::<MirrorClosed>(&bytes) {
            Ok(MirrorClosed::Closed { reason }) if reason == "position" => Lost::Position,
            _ => Lost::Stopped,
        },
        _ => Lost::Stopped,
    };
    shared.lose(why);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_counts_the_gap() {
        let mut queue = MirrorQueue::new(1_048_576);
        let piece = vec![b'x'; 60_000];
        for _ in 0..20 {
            queue.output(&piece);
        }
        let mut taken = Vec::new();
        while let Some(p) = queue.take() {
            taken.push(p);
        }
        assert_eq!(taken.len(), 18);
        assert!(
            taken[..17]
                .iter()
                .all(|p| matches!(p, Piece::Output(b) if b.len() == 60_000))
        );
        assert_eq!(taken[17], Piece::Gap(180_000));
        queue.output(&piece);
        assert!(matches!(queue.take(), Some(Piece::Output(b)) if b.len() == 60_000));
        assert_eq!(queue.take(), None);
    }

    #[test]
    fn output_goes_in_frames_of_at_most_64_kib_and_a_gap_keeps_its_place() {
        let mut queue = MirrorQueue::new(200_000);
        queue.output(&vec![b'a'; 150_000]);
        queue.push(Piece::Resize {
            columns: 100,
            rows: 30,
        });
        queue.output(&vec![b'b'; 60_000]);
        queue.output(&[b'c'; 10_000]);
        queue.push(Piece::Exit(Some(0)));
        let sizes: Vec<String> = std::iter::from_fn(|| queue.take())
            .map(|p| match p {
                Piece::Output(b) => format!("output {}", b.len()),
                Piece::Gap(n) => format!("gap {n}"),
                Piece::Resize { columns, rows } => format!("resize {columns}x{rows}"),
                Piece::Exit(code) => format!("exit {code:?}"),
            })
            .collect();
        assert_eq!(
            sizes,
            [
                "output 65536",
                "output 65536",
                "output 18928",
                "resize 100x30",
                "gap 60000",
                "output 10000",
                "exit Some(0)"
            ]
        );
    }
}
