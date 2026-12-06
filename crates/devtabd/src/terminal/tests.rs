//! The registry on the stand-in PTY and a manual clock: nothing sleeps, nothing is timed; a wait for the reader
//! thread watches the session's state (against a hang only).

use super::pty::{FakePty, FakePtyHost};
use super::*;
use crate::clock::ManualClock;
use std::sync::atomic::AtomicBool;

const MIB: usize = 1024 * 1024;

struct Bench {
    terminals: Terminals,
    host: Arc<FakePtyHost>,
    clock: Arc<ManualClock>,
}

fn bench_with(limits: TerminalLimits) -> Bench {
    let host = FakePtyHost::new();
    let clock = Arc::new(ManualClock::at(1_000_000));
    let terminals = Terminals::new(host.clone(), clock.clone(), limits);
    // The home folder of the start environment: `HOME`, on Windows `USERPROFILE`.
    let home = std::env::temp_dir().into_os_string();
    terminals.set_launch(Launch {
        vars: vec![("HOME".into(), home.clone()), ("USERPROFILE".into(), home)],
    });
    Bench {
        terminals,
        host,
        clock,
    }
}

fn bench() -> Bench {
    bench_with(TerminalLimits::default())
}

impl Bench {
    fn open(&self) -> (String, Arc<FakePty>) {
        let opened = self.terminals.open(Start::Home, 80, 24).expect("open");
        (opened.session, self.host.last().expect("a pty"))
    }

    fn wait_end(&self, session: &str, end: u64) {
        self.terminals
            .wait_state(session, &format!("end {end}"), |st| st.ring.end() >= end);
    }

    fn wait_gate(&self, session: &str) {
        self.terminals
            .wait_state(session, "the reader at the gate", |st| {
                st.reader == session::Reader::AtGate
            });
    }

    fn wait_exited(&self, session: &str) {
        self.terminals.wait_state(session, "exited", |st| {
            matches!(st.life, Life::Exited { .. })
        });
    }

    fn line(&self, session: &str) -> SessionLine {
        self.terminals
            .list()
            .into_iter()
            .find(|l| l.session == session)
            .expect("listed")
    }
}

fn part(step: Option<AttachStep>) -> AttachPart {
    match step {
        Some(AttachStep::Part(p)) => p,
        other => panic!("a part, not {other:?}"),
    }
}

fn output(step: Option<AttachStep>) -> (u64, usize) {
    match part(step) {
        AttachPart::Output { offset, data } => (offset, data.len()),
        other => panic!("output, not {other:?}"),
    }
}

fn started(att: &Attachment) -> AttachPart {
    let first = part(att.try_next());
    assert!(matches!(first, AttachPart::Start { .. }), "{first:?}");
    first
}

/// Takes every frame there is now, acknowledging each; their sizes.
fn drain_acking(t: &Terminals, att: &Attachment) -> Vec<usize> {
    let mut sizes = Vec::new();
    while let Some(step) = att.try_next() {
        if let AttachStep::Part(AttachPart::Output { data, .. }) = step {
            t.ack(&att.id, data.len() as u64).expect("ack");
            sizes.push(data.len());
        }
    }
    sizes
}

#[test]
fn small_pieces_go_as_one_frame() {
    let b = bench();
    let (id, pty) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    started(&att);
    for _ in 0..100 {
        pty.push_output(&[b'x'; 170]);
    }
    b.wait_end(&id, 17_000);
    assert_eq!(
        att.try_next(),
        None,
        "waits for the pieces to come together"
    );
    b.clock.advance(4);
    assert_eq!(output(att.try_next()), (0, 17_000));
    assert_eq!(att.try_next(), None);
}

#[test]
fn a_big_burst_is_cut_at_the_frame() {
    let b = bench();
    let (id, pty) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    started(&att);
    pty.push_output(&vec![b'y'; 200_000]);
    b.wait_end(&id, 200_000);
    assert_eq!(output(att.try_next()), (0, 65_536));
    assert_eq!(output(att.try_next()), (65_536, 65_536));
    assert_eq!(output(att.try_next()), (131_072, 65_536));
    assert_eq!(att.try_next(), None);
    b.clock.advance(4);
    assert_eq!(output(att.try_next()), (196_608, 3_392));
}

#[test]
fn the_gate_holds_the_reader() {
    let b = bench();
    let (id, pty) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    pty.push_output(&vec![0; 2 * MIB]);
    b.wait_end(&id, 262_144);
    b.wait_gate(&id);
    let reads = pty.reads();
    started(&att);
    let sizes: Vec<usize> =
        std::iter::from_fn(|| att.try_next().map(|s| output(Some(s)).1)).collect();
    assert_eq!(sizes, vec![65_536; 4], "the credit: 256 KiB");
    assert_eq!(b.line(&id).end, 262_144);
    assert_eq!(
        pty.reads(),
        reads,
        "the PTY is not read while the gate is closed"
    );
    b.terminals.ack(&att.id, 65_536).unwrap();
    b.wait_end(&id, 327_680);
    b.wait_gate(&id);
    assert_eq!(b.line(&id).end, 327_680);
    assert_eq!(pty.read_bytes(), 327_680);
}

#[test]
fn no_viewer_reads_freely() {
    let b = bench();
    let (id, pty) = b.open();
    for _ in 0..10 {
        pty.push_output(&vec![1; MIB]);
    }
    b.wait_end(&id, 10_485_760);
    let line = b.line(&id);
    assert_eq!(line.end, 10_485_760);
    b.terminals.wait_state(&id, "the ring", |st| {
        st.ring.start() == 10_485_760 - 4_194_304
    });
}

/// The bytes of the next output frame.
fn output_bytes(step: Option<AttachStep>) -> Vec<u8> {
    match part(step) {
        AttachPart::Output { data, .. } => data,
        other => panic!("output, not {other:?}"),
    }
}

#[test]
fn the_companion_answers_the_cursor_request_while_no_viewer_can_type() {
    let b = bench();
    let (id, pty) = b.open();
    // An attachment that only watches cannot answer: it does not count.
    let watching = b.terminals.attach(&id, None, false).unwrap();
    started(&watching);
    // The request comes cut between two reads.
    pty.push_output(b"abc\x1b[");
    b.wait_end(&id, 3);
    pty.push_output(b"6ndef");
    b.wait_end(&id, 6);
    // The next read comes after the answer is written.
    pty.push_output(b"!");
    b.wait_end(&id, 7);
    assert_eq!(
        pty.input(),
        devtab_companion_api::cursor::CURSOR_ANSWER,
        "answered once"
    );
    // The output goes on without the request, to a later attachment too: its terminal must not answer again.
    b.clock.advance(COALESCE_MS);
    assert_eq!(output_bytes(watching.try_next()), b"abcdef!");
    let late = b.terminals.attach(&id, None, true).unwrap();
    started(&late);
    assert_eq!(output_bytes(late.try_next()), b"abcdef!");
}

#[test]
fn a_viewer_that_can_type_answers_the_cursor_request_itself() {
    let b = bench();
    let (id, pty) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    started(&att);
    pty.push_output(b"\x1b[6n");
    b.wait_end(&id, 4);
    pty.push_output(b"!");
    b.wait_end(&id, 5);
    assert!(pty.input().is_empty(), "the companion stays silent");
    b.clock.advance(COALESCE_MS);
    assert_eq!(output_bytes(att.try_next()), b"\x1b[6n!");
}

#[test]
fn a_stalled_viewer_lags() {
    let b = bench();
    let (id, pty) = b.open();
    let a = b.terminals.attach(&id, None, true).unwrap();
    let bv = b.terminals.attach(&id, None, true).unwrap();
    started(&a);
    started(&bv);
    pty.push_output(&vec![2; MIB]);
    b.wait_end(&id, 262_144);
    b.wait_gate(&id);
    assert_eq!(
        drain_acking(&b.terminals, &bv).iter().sum::<usize>(),
        262_144
    );
    // A takes its credit's worth and acknowledges nothing.
    let a_got: usize = std::iter::from_fn(|| a.try_next().map(|s| output(Some(s)).1)).sum();
    assert_eq!(a_got, 262_144);
    b.clock.advance(10_000);
    b.wait_end(&id, 262_145);
    assert_eq!(part(a.try_next()), AttachPart::Lagging);
    // Reading goes on behind B until A's bytes left the ring.
    pty.push_output(&vec![3; 5 * MIB]);
    let total = 6 * MIB as u64;
    let mut got = 262_144;
    while got < total {
        b.terminals.wait_state(&id, "more for B", |st| {
            st.ring.end() > got || st.ring.end() == total
        });
        got += drain_acking(&b.terminals, &bv).iter().sum::<usize>() as u64;
        b.clock.advance(4);
    }
    let start = total - 4_194_304;
    assert_eq!(
        a.try_next(),
        None,
        "no credit: nothing until A acknowledges"
    );
    b.terminals.ack(&a.id, 65_536).unwrap();
    assert_eq!(part(a.try_next()), AttachPart::Skip { to: start });
    assert_eq!(output(a.try_next()), (start, 65_536));
}

#[test]
fn the_lead_follows_input() {
    let b = bench();
    let (id, pty) = b.open();
    let first = b.terminals.attach(&id, None, true).unwrap();
    let second = b.terminals.attach(&id, None, true).unwrap();
    assert!(matches!(
        started(&first),
        AttachPart::Start { lead: true, .. }
    ));
    assert!(matches!(
        started(&second),
        AttachPart::Start { lead: false, .. }
    ));
    b.terminals.input(&second.id, b"ls\r").unwrap();
    assert_eq!(part(second.try_next()), AttachPart::Lead { lead: true });
    assert_eq!(part(first.try_next()), AttachPart::Lead { lead: false });
    assert_eq!(pty.input(), b"ls\r");
    assert_eq!(b.terminals.resize(&first.id, 100, 30), Ok(false));
    assert!(pty.sizes().is_empty());
    assert_eq!(b.terminals.resize(&second.id, 100, 30), Ok(true));
    assert_eq!(pty.sizes(), vec![(100, 30)]);
    for att in [&first, &second] {
        assert_eq!(
            part(att.try_next()),
            AttachPart::Resize {
                columns: 100,
                rows: 30
            }
        );
    }
    assert_eq!(
        b.terminals.resize(&second.id, 1, 30),
        Err(TermError::Invalid { field: "columns" })
    );
    assert_eq!(
        b.terminals.resize(&second.id, 80, 301),
        Err(TermError::Invalid { field: "rows" })
    );
    assert_eq!(
        b.terminals.input(&second.id, &vec![0; MAX_INPUT_BYTES + 1]),
        Err(TermError::Invalid { field: "data" })
    );
}

#[test]
fn attach_from_offsets() {
    let b = bench_with(TerminalLimits {
        ring_bytes: 4096,
        ..TerminalLimits::default()
    });
    let (id, pty) = b.open();
    pty.push_output(&[5; 5000]);
    b.wait_end(&id, 5000);
    let from = |f: Option<u64>| {
        let att = b.terminals.attach(&id, f, true)?;
        match part(att.try_next()) {
            AttachPart::Start {
                from,
                truncated,
                end,
                ..
            } => Ok((from, truncated, end)),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(from(None), Ok((904, false, 5000)));
    assert_eq!(from(Some(4000)), Ok((4000, false, 5000)));
    assert_eq!(from(Some(100)), Ok((904, true, 5000)));
    assert_eq!(
        from(Some(6000)).map(|_| ()),
        Err(TermError::Invalid { field: "from" })
    );
}

#[test]
fn exit_drains_and_ends() {
    let b = bench();
    let (id, pty) = b.open();
    let notes = Arc::new(Mutex::new(Vec::new()));
    let seen = notes.clone();
    // The first view's note (`Views`, told to the pages, never journaled) is not this test's.
    b.terminals.on_note(Box::new(move |n| {
        if !matches!(n, Note::Views { .. }) {
            lock(&seen).push(n.clone());
        }
    }));
    let att = b.terminals.attach(&id, None, true).unwrap();
    pty.push_output(b"0123456789");
    pty.exit(Some(3));
    let never = AtomicBool::new(false);
    assert!(matches!(
        att.next(&never),
        AttachStep::Part(AttachPart::Start { .. })
    ));
    assert_eq!(
        att.next(&never),
        AttachStep::Part(AttachPart::Output {
            offset: 0,
            data: b"0123456789".to_vec()
        })
    );
    assert_eq!(
        att.next(&never),
        AttachStep::End(AttachEnd {
            reason: EndReason::Exited,
            code: Some(3)
        })
    );
    let line = b.line(&id);
    assert_eq!((line.state, line.code, line.end), ("exited", Some(3), 10));
    // The journal hears of it (after the attachments: the note leaves the registry's lock first).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while lock(&notes).is_empty() {
        assert!(std::time::Instant::now() < deadline, "a note");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        *lock(&notes),
        vec![Note::Exited {
            session: id,
            code: Some(3)
        }]
    );
}

#[test]
fn exited_are_trimmed_and_capped() {
    let b = bench();
    let mut ids = Vec::new();
    let mut oldest = None;
    for n in 0..12 {
        let (id, pty) = b.open();
        pty.push_output(&vec![9; MIB]);
        b.wait_end(&id, MIB as u64);
        pty.exit(Some(0));
        b.wait_exited(&id);
        assert!(
            b.terminals.ring_heap(&id) <= 262_144,
            "{}",
            b.terminals.ring_heap(&id)
        );
        if n == 0 {
            oldest = Some(b.terminals.attach(&id, None, false).unwrap());
        }
        ids.push(id);
        b.clock.advance(1);
    }
    let listed: Vec<String> = b.terminals.list().into_iter().map(|l| l.session).collect();
    assert_eq!(listed, ids[2..].to_vec());
    let oldest = oldest.unwrap();
    started(&oldest);
    assert_eq!(
        oldest.try_next(),
        Some(AttachStep::End(AttachEnd {
            reason: EndReason::Dropped,
            code: None
        }))
    );
}

#[test]
fn exited_expire() {
    let b = bench();
    let (id, pty) = b.open();
    pty.exit(Some(0));
    b.wait_exited(&id);
    b.clock.advance(1_799_999);
    assert_eq!(b.terminals.list().len(), 1);
    b.clock.advance(1);
    assert!(b.terminals.list().is_empty());
}

#[test]
fn end_hangs_up_then_kills() {
    let b = bench();
    let (id, pty) = b.open();
    pty.ignore_hang_up();
    let att = b.terminals.attach(&id, None, true).unwrap();
    assert_eq!(b.terminals.end(&id), Ok(true));
    assert_eq!(pty.hang_ups(), 1);
    started(&att);
    assert_eq!(
        att.try_next(),
        Some(AttachStep::End(AttachEnd {
            reason: EndReason::Ended,
            code: None
        }))
    );
    assert_eq!(pty.kills(), 0);
    b.clock.advance(1_499);
    assert_eq!(b.terminals.end(&id), Ok(true), "asked once; still running");
    b.clock.advance(1);
    b.wait_exited(&id);
    assert_eq!((pty.hang_ups(), pty.kills()), (1, 1));
    assert_eq!(b.terminals.end(&id), Ok(false));
    assert!(
        b.terminals.list().is_empty(),
        "the record of an exited session goes"
    );
}

#[test]
fn limits() {
    let b = bench();
    let ids: Vec<String> = (0..20).map(|_| b.open().0).collect();
    assert_eq!(
        b.terminals.open(Start::Home, 80, 24).map(|_| ()),
        // None of them was attached to: all 20 are without a view, and none is ended to make room.
        Err(TermError::TooMany {
            limit: 20,
            without_view: Some(20)
        })
    );
    let views: Vec<Attachment> = (0..8)
        .map(|_| b.terminals.attach(&ids[0], None, true).unwrap())
        .collect();
    assert_eq!(
        b.terminals.attach(&ids[0], None, true).map(|_| ()),
        Err(TermError::TooMany {
            limit: 8,
            without_view: None
        })
    );
    drop(views);
    assert!(
        b.terminals.attach(&ids[0], None, true).is_ok(),
        "detached views make room"
    );
    assert_eq!(
        b.terminals.open(Start::Home, 1, 24).map(|_| ()),
        Err(TermError::Invalid { field: "columns" })
    );
    b.host.fail_next(pty::PtyStage::Spawn);
    b.terminals.end(&ids[1]).unwrap();
    b.wait_exited(&ids[1]);
    assert_eq!(
        b.terminals.open(Start::Home, 80, 24).map(|_| ()),
        Err(TermError::PtyFailed(pty::PtyStage::Spawn))
    );
}

#[test]
fn person_is_read_only() {
    let b = bench();
    let mirror = b.terminals.add_mirror("vim".to_owned(), 120, 40).unwrap();
    let att = b.terminals.attach(mirror.id(), None, true).unwrap();
    assert!(matches!(
        started(&att),
        AttachPart::Start { input: false, .. }
    ));
    let read_only = Err(TermError::ReadOnly(mirror.id().to_owned()));
    assert_eq!(b.terminals.input(&att.id, b"x"), read_only);
    assert_eq!(b.terminals.resize(&att.id, 100, 30).map(|_| ()), read_only);
    assert_eq!(b.terminals.end(mirror.id()).map(|_| ()), read_only);
    mirror.push(&[7; 100]);
    b.clock.advance(4);
    assert_eq!(output(att.try_next()), (0, 100));
    mirror.resize(100, 30);
    assert_eq!(
        part(att.try_next()),
        AttachPart::Resize {
            columns: 100,
            rows: 30
        }
    );
    mirror.gap(50);
    assert_eq!(part(att.try_next()), AttachPart::Skip { to: 150 });
    let line = b.line(mirror.id());
    assert_eq!(
        (line.origin, line.title.as_str(), line.end, line.busy),
        ("person", "vim", 150, false)
    );
    mirror.exit(None);
    assert_eq!(
        att.try_next(),
        Some(AttachStep::End(AttachEnd {
            reason: EndReason::Exited,
            code: None
        }))
    );
}

#[test]
fn position_off_ends_page_sessions() {
    let b = bench();
    let (one, _) = b.open();
    let (two, _) = b.open();
    let mirror = b.terminals.add_mirror("top".to_owned(), 80, 24).unwrap();
    let atts: Vec<Attachment> = [one.as_str(), two.as_str(), mirror.id()]
        .iter()
        .map(|id| b.terminals.attach(id, None, true).unwrap())
        .collect();
    let notes = Arc::new(Mutex::new(Vec::new()));
    let seen = notes.clone();
    b.terminals
        .on_note(Box::new(move |n| lock(&seen).push(n.clone())));
    assert_eq!(
        b.terminals
            .on_position(TerminalPosition::Allow, TerminalPosition::Off),
        2
    );
    for att in &atts {
        started(att);
        assert_eq!(
            att.try_next(),
            Some(AttachStep::End(AttachEnd {
                reason: EndReason::Position,
                code: None
            }))
        );
    }
    assert_eq!(mirror.closed(), Some(MirrorClosed::Position));
    assert_eq!(b.terminals.live_count(), 0);
    assert!(b.terminals.list().is_empty());
    assert_eq!(b.terminals.heap_bytes(), 0);
    for pty in b.host.spawned() {
        assert_eq!(pty.hang_ups(), 1);
    }
    let ended: Vec<Note> = lock(&notes)
        .iter()
        .filter(|n| matches!(n, Note::Ended { .. }))
        .cloned()
        .collect();
    assert_eq!(
        ended,
        vec![
            Note::Ended {
                session: one,
                by: EndedBy::Position
            },
            Note::Ended {
                session: two,
                by: EndedBy::Position
            }
        ]
    );
}

#[test]
fn position_watch_turns_input_off() {
    let b = bench();
    let (id, _) = b.open();
    let mirror = b.terminals.add_mirror("top".to_owned(), 80, 24).unwrap();
    let att = b.terminals.attach(&id, None, true).unwrap();
    let watcher = b.terminals.attach(mirror.id(), None, false).unwrap();
    assert_eq!(
        b.terminals
            .on_position(TerminalPosition::Allow, TerminalPosition::Watch),
        0
    );
    assert!(matches!(
        started(&att),
        AttachPart::Start { input: true, .. }
    ));
    assert_eq!(part(att.try_next()), AttachPart::Input { input: false });
    started(&watcher);
    assert_eq!(
        watcher.try_next(),
        None,
        "a person's session is not touched"
    );
    assert_eq!(b.terminals.live_count(), 2);
    b.terminals
        .on_position(TerminalPosition::Watch, TerminalPosition::Allow);
    assert_eq!(part(att.try_next()), AttachPart::Input { input: true });
}

#[test]
fn ids() {
    let b = bench();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..1000 {
        let (id, _) = b.open();
        let att = b.terminals.attach(&id, None, false).unwrap();
        for (one, prefix) in [(&id, "t_"), (&att.id, "a_")] {
            assert_eq!(one.len(), 12, "{one}");
            assert!(one.starts_with(prefix), "{one}");
            assert!(
                one[2..]
                    .bytes()
                    .all(|c| matches!(c, b'a'..=b'z' | b'2'..=b'7')),
                "{one}"
            );
        }
        assert!(seen.insert(id.clone()), "{id} again");
        assert!(seen.insert(att.id.clone()), "{} again", att.id);
        assert_eq!(b.terminals.end(&id), Ok(true));
        b.wait_exited(&id);
        assert_eq!(b.terminals.end(&id), Ok(false));
    }
}

#[test]
fn like_starts_where_the_other_session_is_or_at_home() {
    let b = bench();
    let (id, _) = b.open();
    b.terminals.open(Start::Like(id), 80, 24).unwrap();
    // A fake pid has no folder: the home folder of the start environment.
    assert_eq!(b.host.last().unwrap().request.cwd, std::env::temp_dir());
    assert_eq!(
        b.terminals
            .open(Start::Like("t_aaaaaaaaaa".to_owned()), 80, 24)
            .map(|_| ()),
        Err(TermError::SessionGone("t_aaaaaaaaaa".to_owned()))
    );
    b.terminals
        .open(
            Start::Folder(PathBuf::from("/checked/by/the/method")),
            80,
            24,
        )
        .unwrap();
    assert_eq!(
        b.host.last().unwrap().request.cwd,
        PathBuf::from("/checked/by/the/method")
    );
}

#[test]
fn a_cancelled_call_detaches() {
    let b = bench();
    let (id, _) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    let cancelled = AtomicBool::new(false);
    assert!(matches!(
        att.next(&cancelled),
        AttachStep::Part(AttachPart::Start { .. })
    ));
    cancelled.store(true, Ordering::SeqCst);
    assert_eq!(
        att.next(&cancelled),
        AttachStep::End(AttachEnd {
            reason: EndReason::Ended,
            code: None
        })
    );
    assert_eq!(b.line(&id).viewers, 0);
    assert_eq!(
        b.line(&id).state,
        "running",
        "a session without a view lives on"
    );
    assert_eq!(
        b.terminals.ack(&att.id, 1),
        Err(TermError::SessionGone(att.id.clone()))
    );
}

#[test]
fn stop_all_hangs_up_then_kills_every_program() {
    let b = bench();
    let (_, one) = b.open();
    let (_, two) = b.open();
    one.ignore_hang_up();
    let mirror = b.terminals.add_mirror("top".to_owned(), 80, 24).unwrap();
    b.terminals.stop_all();
    assert_eq!((one.hang_ups(), one.kills()), (1, 1));
    assert_eq!((two.hang_ups(), two.kills()), (1, 1));
    assert_eq!(mirror.closed(), Some(MirrorClosed::Ended));
    assert_eq!(b.terminals.live_count(), 0);
}

// ---- cost, by counting ----------------------------------------------------------------------------------------

#[test]
fn frames_are_bounded() {
    let b = bench();
    let (id, pty) = b.open();
    let att = b.terminals.attach(&id, None, true).unwrap();
    started(&att);
    let total = 30_000_000u64;
    let piece = [b'z'; 170];
    let (mut produced, mut frames, mut received) = (0u64, 0usize, 0u64);
    let mut boundary = 65_536u64;
    while produced < total {
        let n = piece.len().min(usize::try_from(total - produced).unwrap());
        pty.push_output(&piece[..n]);
        produced += n as u64;
        if produced >= boundary || produced == total {
            b.wait_end(&id, produced);
            let sizes = drain_acking(&b.terminals, &att);
            frames += sizes.len();
            received += sizes.iter().sum::<usize>() as u64;
            b.clock.advance(4);
            boundary += 65_536;
        }
    }
    let sizes = drain_acking(&b.terminals, &att);
    frames += sizes.len();
    received += sizes.iter().sum::<usize>() as u64;
    assert_eq!(received, total);
    println!("frames_are_bounded: {frames} frames for {total} bytes");
    assert!(frames <= 459, "{frames} frames for 30 MB");
}

#[test]
fn memory_is_bounded() {
    let b = bench();
    let chunk = vec![4u8; MIB];
    let feed = |id: &str, pty: &FakePty| {
        for _ in 0..8 {
            pty.push_output(&chunk);
        }
        b.wait_end(id, 8 * MIB as u64);
    };
    for _ in 0..10 {
        let (id, pty) = b.open();
        feed(&id, &pty);
        pty.exit(Some(0));
        b.wait_exited(&id);
    }
    for _ in 0..20 {
        let (id, pty) = b.open();
        feed(&id, &pty);
    }
    assert_eq!(b.terminals.live_count(), 20);
    let heap = b.terminals.heap_bytes();
    let bound = 20 * 4_194_304 + 10 * 262_144 + 30 * 65_536;
    println!("memory_is_bounded: {heap} bytes, bound {bound}");
    assert!(heap <= bound, "{heap} > {bound}");
}

#[test]
fn ack_is_constant_work() {
    let b = bench();
    let (id, pty) = b.open();
    let one = b.terminals.attach(&id, None, true).unwrap();
    let two = b.terminals.attach(&id, None, true).unwrap();
    pty.push_output(&[1; 10_000]);
    b.wait_end(&id, 10_000);
    b.clock.advance(4);
    for att in [&one, &two] {
        started(att);
        assert_eq!(output(att.try_next()), (0, 10_000));
    }
    let before = b.terminals.ack_steps();
    for _ in 0..5_000 {
        b.terminals.ack(&one.id, 1).unwrap();
        b.terminals.ack(&two.id, 1).unwrap();
    }
    let steps = b.terminals.ack_steps() - before;
    println!("ack_is_constant_work: {steps} steps");
    assert!(
        steps <= 10_000 * 2,
        "{steps} steps for 10 000 acknowledgements"
    );
    assert_eq!(
        b.terminals.ack(&one.id, 5_001),
        Err(TermError::Invalid { field: "bytes" }),
        "no more than was sent"
    );
}
