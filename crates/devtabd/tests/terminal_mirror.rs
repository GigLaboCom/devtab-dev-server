//! The mirror of `devtab run` on `admin.sock` (`terminal-mirror`): who may open one, the frames that feed a
//! person's session and what a page attached to it sees, a gap, the companion closing it when the terminal is turned
//! off, `devtab terminal end --page` leaving it alone, and a frame that is not the mirror's ending it. The connection
//! is one end of a socket pair; the test is `devtab` on the other end.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

mod common;

use common::{Harness, Page, wait_until};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, TerminalPosition};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::frames::{read_frame, write_frame};
use devtabd::admin::{
    AdminCaller, TERMINAL_MIRROR_OFF, TERMINAL_MIRROR_UNSAFE_PEER, terminal_mirror,
};
use devtabd::sys::UnixStream;
use devtabd::terminal::switch::SetBy;
use serde_json::{Value, json};
use std::thread::JoinHandle;

const MAX: usize = 1 << 20;

/// `devtab`'s end of a mirror, and the supervisor's thread serving the other end.
struct Devtab {
    stream: UnixStream,
    served: JoinHandle<()>,
}

impl Devtab {
    fn send(&mut self, frame: Value) {
        write_frame(&mut self.stream, frame.to_string().as_bytes(), MAX).unwrap();
    }

    /// The next frame from the supervisor; `None` when it closed the connection.
    fn recv(&mut self) -> Option<Value> {
        match read_frame(&mut self.stream, MAX) {
            Ok(Some(bytes)) => Some(serde_json::from_slice(&bytes).unwrap()),
            Ok(None) | Err(_) => None,
        }
    }

    /// The supervisor is done with the connection.
    fn served(self) -> UnixStream {
        self.served.join().unwrap();
        self.stream
    }
}

/// Opens a mirror as a caller the system judged `sandboxed`; the answer.
fn open(h: &Harness, sandboxed: Option<bool>, title: &str) -> (Devtab, AdminResponse) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let sup = h.sup.clone();
    let title = title.to_owned();
    let served = std::thread::spawn(move || {
        let caller = AdminCaller {
            cwd: None,
            sandboxed,
        };
        terminal_mirror(&sup, (&title, 120, 40), &caller, theirs);
    });
    let mut devtab = Devtab {
        stream: ours,
        served,
    };
    let answer = read_frame(&mut devtab.stream, MAX).unwrap().unwrap();
    (devtab, serde_json::from_slice(&answer).unwrap())
}

/// An open mirror and its session.
fn opened(h: &Harness) -> (Devtab, String) {
    let (devtab, answer) = open(h, Some(false), "vim");
    match answer {
        AdminResponse::Ok { result } => {
            let session = result["session"].as_str().unwrap().to_owned();
            (devtab, session)
        }
        other => panic!("not opened: {other:?}"),
    }
}

fn set(h: &Harness, position: TerminalPosition) {
    h.sup
        .set_terminal_position(position, SetBy::Terminal, true)
        .unwrap();
}

fn line(h: &Harness, session: &str) -> Option<devtabd::terminal::SessionLine> {
    h.sup
        .terminals
        .list()
        .into_iter()
        .find(|l| l.session == session)
}

/// The journal's lines of `method`.
fn journaled(h: &Harness, method: &str) -> Vec<Value> {
    h.journal()
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["method"] == method)
        .collect()
}

/// Attaches `page` (call `id`) to `session`; the data of its `start` frame.
fn attach(page: &Page, id: u64, session: &str) -> Value {
    page.send(
        json!({"type": "call", "id": id, "method": "terminal.attach",
                     "params": {"session": session}}),
    );
    match next(page, id) {
        ServerFrame::Stream { data, .. } => data,
        other => panic!("not a stream: {other:?}"),
    }
}

/// The next frame of call `id` (events skipped).
fn next(page: &Page, id: u64) -> ServerFrame {
    loop {
        let frame = page.recv();
        match &frame {
            ServerFrame::Stream { id: of, .. } | ServerFrame::Result { id: of, .. }
                if *of == id =>
            {
                return frame;
            }
            ServerFrame::Error { id: Some(of), .. } if *of == id => return frame,
            _ => {}
        }
    }
}

fn stream_data(frame: ServerFrame) -> Value {
    match frame {
        ServerFrame::Stream { data, .. } => data,
        other => panic!("not a stream frame: {other:?}"),
    }
}

fn error_code(answer: &AdminResponse) -> (&str, &str) {
    match answer {
        AdminResponse::Error { code, message } => (code, message),
        other => panic!("not an error: {other:?}"),
    }
}

#[test]
fn mirror_needs_watch() {
    let h = Harness::new("mirror-off");
    let (devtab, answer) = open(&h, Some(false), "vim");
    assert_eq!(
        error_code(&answer),
        ("terminal-not-allowed", TERMINAL_MIRROR_OFF)
    );
    let mut stream = devtab.served();
    assert!(read_frame(&mut stream, MAX).ok().flatten().is_none());
    assert!(h.sup.terminals.list().is_empty());
    let lines = journaled(&h, "terminal-mirror");
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (&lines[0]["channel"], &lines[0]["outcome"]),
        (&json!("devtab"), &json!("terminal-not-allowed"))
    );
}

#[test]
fn mirror_needs_a_known_peer() {
    let h = Harness::new("mirror-peer");
    set(&h, TerminalPosition::Watch);
    for sandboxed in [None, Some(true)] {
        let (devtab, answer) = open(&h, sandboxed, "vim");
        assert_eq!(
            error_code(&answer),
            ("terminal-unsafe-peer", TERMINAL_MIRROR_UNSAFE_PEER),
            "{sandboxed:?}"
        );
        devtab.served();
    }
    assert!(h.sup.terminals.list().is_empty());
    let outcomes: Vec<Value> = journaled(&h, "terminal-mirror")
        .iter()
        .map(|l| l["outcome"].clone())
        .collect();
    assert_eq!(
        outcomes,
        [json!("terminal-unsafe-peer"), json!("terminal-unsafe-peer")]
    );
}

#[test]
fn a_bad_title_is_refused_and_a_size_beyond_the_limits_is_cut() {
    let h = Harness::new("mirror-title");
    set(&h, TerminalPosition::Watch);
    for title in [String::new(), "x".repeat(65), "a\u{7}b".to_owned()] {
        let (devtab, answer) = open(&h, Some(false), &title);
        assert_eq!(error_code(&answer).0, "invalid-params", "{title:?}");
        devtab.served();
    }
    assert!(h.sup.terminals.list().is_empty());
    let (ours, theirs) = UnixStream::pair().unwrap();
    let sup = h.sup.clone();
    let served = std::thread::spawn(move || {
        let caller = AdminCaller {
            cwd: None,
            sandboxed: Some(false),
        };
        terminal_mirror(&sup, ("wide", 9000, 0), &caller, theirs);
    });
    let mut devtab = Devtab {
        stream: ours,
        served,
    };
    let answer: AdminResponse =
        serde_json::from_slice(&read_frame(&mut devtab.stream, MAX).unwrap().unwrap()).unwrap();
    let AdminResponse::Ok { result } = answer else {
        panic!("{answer:?}")
    };
    let session = result["session"].as_str().unwrap();
    let l = line(&h, session).unwrap();
    assert_eq!((l.columns, l.rows), (500, 1));
    devtab.send(json!({"kind": "resize", "columns": 1, "rows": 400}));
    wait_until("the size cut to the limits", || {
        line(&h, session).is_some_and(|l| (l.columns, l.rows) == (2, 300))
    });
    devtab.send(json!({"kind": "exit", "code": 0}));
    devtab.served();
}

#[test]
fn mirror_feeds_the_ring() {
    let h = Harness::new("mirror-feeds");
    set(&h, TerminalPosition::Watch);
    let (mut devtab, session) = opened(&h);
    let l = line(&h, &session).unwrap();
    assert_eq!(
        (l.origin, l.state, l.title.as_str(), l.columns, l.rows),
        ("person", "running", "vim", 120, 40)
    );
    let page = h.page(2, None);
    let start = attach(&page, 1, &session);
    assert_eq!(
        (&start["kind"], &start["input"], &start["end"]),
        (&json!("start"), &json!(false), &json!(0))
    );
    devtab.send(json!({"kind": "output", "data": "aGk="}));
    wait_until("the output in the ring", || {
        line(&h, &session).is_some_and(|l| l.end == 2)
    });
    h.clock.advance(4);
    assert_eq!(
        stream_data(next(&page, 1)),
        json!({"kind": "output", "offset": 0, "data": "aGk="})
    );
    devtab.send(json!({"kind": "resize", "columns": 100, "rows": 30}));
    assert_eq!(
        stream_data(next(&page, 1)),
        json!({"kind": "resize", "columns": 100, "rows": 30})
    );
    devtab.send(json!({"kind": "exit", "code": 0}));
    match next(&page, 1) {
        ServerFrame::Result { result, .. } => {
            assert_eq!(result, json!({"reason": "exited", "code": 0}));
        }
        other => panic!("not the end: {other:?}"),
    }
    // The supervisor closes the connection after `exit`.
    assert_eq!(devtab.recv(), None);
    devtab.served();
    let l = line(&h, &session).unwrap();
    assert_eq!(
        (l.origin, l.state, l.code, l.end, l.columns, l.rows),
        ("person", "exited", Some(0), 2, 100, 30)
    );
    let opened = journaled(&h, "terminal-mirror");
    assert_eq!(opened.len(), 1);
    assert_eq!(
        (&opened[0]["channel"], &opened[0]["outcome"]),
        (&json!("devtab"), &json!("ok"))
    );
    assert_eq!(opened[0]["detail"], json!({"session": session}));
    let exits = journaled(&h, "terminal-exit");
    assert_eq!(exits.len(), 1);
    assert_eq!(exits[0]["channel"], "companion");
    assert_eq!(exits[0]["detail"], json!({"session": session, "code": 0}));
    // Neither line names the title.
    assert!(!h.journal().iter().any(|l| l.contains("vim")));
}

/// A code above `i32::MAX` (Windows's `0xC000013A`) comes whole to the session, its journal line and the page; one no
/// system gives is no code.
#[test]
fn exit_codes_come_whole() {
    let h = Harness::new("mirror-codes");
    set(&h, TerminalPosition::Watch);
    for (sent, kept) in [
        (json!(3_221_225_786_u64), Some(3_221_225_786)),
        (json!(-2_147_483_648_i64), Some(-2_147_483_648)),
        (json!(4_294_967_296_u64), None),
        (json!(-2_147_483_649_i64), None),
    ] {
        let (mut devtab, session) = opened(&h);
        devtab.send(json!({"kind": "exit", "code": sent}));
        assert_eq!(devtab.recv(), None, "{sent}");
        devtab.served();
        let l = line(&h, &session).unwrap();
        assert_eq!((l.state, l.code), ("exited", kept), "{sent}");
        let exits = journaled(&h, "terminal-exit");
        assert_eq!(
            exits.last().unwrap()["detail"],
            json!({"session": session, "code": kept}),
            "{sent}"
        );
    }
}

#[test]
fn gap_skips() {
    let h = Harness::new("mirror-gap");
    set(&h, TerminalPosition::Watch);
    let (mut devtab, session) = opened(&h);
    let page = h.page(2, None);
    let start = attach(&page, 1, &session);
    assert_eq!((&start["from"], &start["end"]), (&json!(0), &json!(0)));
    devtab.send(json!({"kind": "gap", "bytes": 5_000_000}));
    wait_until("the gap in the offsets", || {
        line(&h, &session).is_some_and(|l| l.end == 5_000_000)
    });
    assert_eq!(
        stream_data(next(&page, 1)),
        json!({"kind": "skip", "to": 5_000_000})
    );
    devtab.send(json!({"kind": "output", "data": "aGk="}));
    wait_until("the output after the gap", || {
        line(&h, &session).is_some_and(|l| l.end == 5_000_002)
    });
    h.clock.advance(4);
    assert_eq!(
        stream_data(next(&page, 1)),
        json!({"kind": "output", "offset": 5_000_000, "data": "aGk="})
    );
    devtab.send(json!({"kind": "exit", "code": null}));
    devtab.served();
}

#[test]
fn off_closes_mirrors() {
    let h = Harness::new("mirror-off-closes");
    set(&h, TerminalPosition::Watch);
    let (mut devtab, session) = opened(&h);
    let page = h.page(2, None);
    attach(&page, 1, &session);
    set(&h, TerminalPosition::Off);
    assert_eq!(
        devtab.recv(),
        Some(json!({"kind": "closed", "reason": "position"}))
    );
    assert_eq!(devtab.recv(), None);
    match next(&page, 1) {
        ServerFrame::Result { result, .. } => {
            assert_eq!(result, json!({"reason": "position", "code": null}));
        }
        other => panic!("not the end: {other:?}"),
    }
    devtab.served();
    assert!(line(&h, &session).is_none());
    // A mirror the companion closed did not exit: no `terminal-exit` line.
    assert!(journaled(&h, "terminal-exit").is_empty());
}

#[test]
fn a_stop_closes_mirrors_as_ended() {
    let h = Harness::new("mirror-stop");
    set(&h, TerminalPosition::Watch);
    let (mut devtab, _session) = opened(&h);
    h.sup.terminals.stop_all();
    assert_eq!(
        devtab.recv(),
        Some(json!({"kind": "closed", "reason": "ended"}))
    );
    assert_eq!(devtab.recv(), None);
    devtab.served();
}

#[test]
fn end_page_leaves_person() {
    let h = Harness::new("mirror-end-page");
    h.fake_terminals();
    set(&h, TerminalPosition::Allow);
    let (mut devtab, session) = opened(&h);
    let page_session = h.result(
        "terminal.open",
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
    )["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let answer = h.admin_no_tty(
        AdminRequest::TerminalEnd {
            session: None,
            page: true,
            without_view: false,
        },
        None,
    );
    assert_eq!(
        answer,
        AdminResponse::Ok {
            result: json!({"ended": 1})
        }
    );
    wait_until("the page's session ended", || {
        line(&h, &page_session).is_none_or(|l| l.state == "exited")
    });
    assert_eq!(line(&h, &session).unwrap().state, "running");
    devtab.send(json!({"kind": "output", "data": "aGk="}));
    wait_until("the mirror still fed", || {
        line(&h, &session).is_some_and(|l| l.end == 2)
    });
    devtab.send(json!({"kind": "exit", "code": 0}));
    devtab.served();
}

#[test]
fn bad_frame_ends() {
    let h = Harness::new("mirror-bad");
    set(&h, TerminalPosition::Watch);
    let (mut devtab, session) = opened(&h);
    devtab.send(json!({"kind": "input", "data": "aGk="}));
    assert_eq!(devtab.recv(), None);
    devtab.served();
    let l = line(&h, &session).unwrap();
    assert_eq!((l.state, l.code), ("exited", None));
    let exits = journaled(&h, "terminal-exit");
    assert_eq!(
        exits[0]["detail"],
        json!({"session": session, "code": null})
    );

    // A frame above 1 MiB, output above 64 KiB, output that is not base64, and an end without `exit`: the same.
    let big = devtab_companion_api::base64::encode(&vec![b'x'; 65_537]);
    type Case = Box<dyn Fn(&mut Devtab)>;
    let cases: Vec<Case> = vec![
        Box::new(|d| {
            use std::io::Write as _;
            d.stream.write_all(&(2u32 << 20).to_ne_bytes()).unwrap();
        }),
        Box::new(move |d| d.send(json!({"kind": "output", "data": big}))),
        Box::new(|d| d.send(json!({"kind": "output", "data": "not base64!"}))),
        Box::new(|d| {
            d.stream.shutdown(std::net::Shutdown::Write).unwrap();
        }),
    ];
    for (i, case) in cases.iter().enumerate() {
        let (mut devtab, session) = opened(&h);
        case(&mut devtab);
        assert_eq!(devtab.recv(), None, "case {i}");
        devtab.served();
        let l = line(&h, &session).unwrap();
        assert_eq!((l.state, l.code), ("exited", None), "case {i}");
    }
}
