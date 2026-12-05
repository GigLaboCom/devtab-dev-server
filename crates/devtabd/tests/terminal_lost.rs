//! Sessions without a view, on the stand-in PTY and the manual clock (wall and awake): the clock of a session of the
//! page from its last view, the setting (`terminal-lost.json`) from `devtab`, the menu bar's word and the page, the
//! minute's look that ends what ran out of time, the lease of a connection's attachments, the limit that counts the
//! sessions without a view, the fields of `terminal.state` and `devtab terminal status`, `terminal.changed` when the
//! views go to none or from none, and the journal. No program starts and nothing waits for real time but the
//! threads of the stand-in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)] // test code

mod common;

use common::{FakeServer, Harness, NoPrompt, Page, wait_until};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, TerminalPosition};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::ErrorCode;
use devtabd::clock::Clock;
use devtabd::state::Supervisor;
use devtabd::terminal::lost::{LostAfter, UNREADABLE};
use devtabd::terminal::pty::{FakePty, FakePtyHost};
use devtabd::terminal::switch::SetBy;
use serde_json::{Value, json};
use std::sync::Arc;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 86_400_000;

/// A supervisor on the stand-in PTY with the terminal allowed.
fn harness(label: &str) -> (Harness, Arc<FakePtyHost>) {
    let h = Harness::new(label);
    let host = h.fake_terminals();
    position(&h, TerminalPosition::Allow);
    (h, host)
}

fn position(h: &Harness, position: TerminalPosition) {
    h.sup
        .set_terminal_position(position, SetBy::Terminal, true)
        .unwrap();
}

fn lost_after(h: &Harness, after: LostAfter) {
    h.sup.set_terminal_lost_after(after, SetBy::Terminal);
}

/// A shell opened as the page opens one; its stand-in PTY.
fn open(h: &Harness, host: &FakePtyHost) -> (String, Arc<FakePty>) {
    let session = h.result(
        "terminal.open",
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
    )["session"]
        .as_str()
        .unwrap()
        .to_owned();
    (session, host.last().unwrap())
}

/// The minute's look of the supervisor.
fn look(h: &Harness) {
    h.sup.terminal_clocks();
}

fn ended(pty: &FakePty) -> bool {
    pty.hang_ups() > 0
}

fn state_of(h: &Harness, session: &str) -> Value {
    h.result("terminal.state", json!({}))["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["session"] == session)
        .cloned()
        .expect("listed")
}

fn viewers(h: &Harness, session: &str) -> u32 {
    h.sup
        .terminals
        .list()
        .into_iter()
        .find(|l| l.session == session)
        .expect("listed")
        .viewers
}

/// The journal's lines of `method`, parsed.
fn journaled(h: &Harness, method: &str) -> Vec<Value> {
    h.journal()
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["method"] == method)
        .collect()
}

fn ask(sup: &Arc<Supervisor>, request: AdminRequest) -> Value {
    let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(NoPrompt));
    let answer = devtabd::admin::handle(
        sup,
        &request,
        &devtabd::admin::AdminCaller {
            cwd: None,
            sandboxed: Some(false),
        },
        &none,
    );
    match answer {
        AdminResponse::Ok { result } => result,
        other => panic!("expected a result, got {other:?}"),
    }
}

/// How many `terminal.changed` wait on `page` now (the rest is dropped).
fn changed(page: &Page) -> Vec<Value> {
    let mut told = Vec::new();
    while let Some(frame) = page.waiting() {
        if let ServerFrame::Event { name, data, .. } = frame
            && name == "terminal.changed"
        {
            told.push(data);
        }
    }
    told
}

/// A page's calls, whose frames interleave (streams go on while other calls are answered): frames are kept by call
/// until asked for; events are dropped.
struct Calls {
    page: Page,
    next: u64,
    held: Vec<(u64, ServerFrame)>,
}

impl Calls {
    fn new(page: Page) -> Self {
        Self {
            page,
            next: 1000,
            held: Vec::new(),
        }
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        self.page
            .send(json!({"type": "call", "id": id, "method": method, "params": params}));
        id
    }

    /// The next frame of call `id`.
    fn frame(&mut self, id: u64) -> ServerFrame {
        if let Some(at) = self.held.iter().position(|(of, _)| *of == id) {
            return self.held.remove(at).1;
        }
        loop {
            let frame = self.page.recv();
            let of = match &frame {
                ServerFrame::Stream { id, .. }
                | ServerFrame::Result { id, .. }
                | ServerFrame::Error { id: Some(id), .. } => *id,
                _ => continue,
            };
            if of == id {
                return frame;
            }
            self.held.push((of, frame));
        }
    }

    /// `terminal.attach` of `session`: the call's id and the attachment's.
    fn attach(&mut self, session: &str) -> (u64, String) {
        let id = self.send("terminal.attach", json!({"session": session}));
        match self.frame(id) {
            ServerFrame::Stream { data, .. } if data["kind"] == "start" => {
                (id, data["attachment"].as_str().unwrap().to_owned())
            }
            other => panic!("not the start of a stream: {other:?}"),
        }
    }

    /// A call to its final frame (its stream frames passed over).
    fn call(&mut self, method: &str, params: Value) -> ServerFrame {
        let id = self.send(method, params);
        loop {
            match self.frame(id) {
                ServerFrame::Stream { .. } => {}
                other => return other,
            }
        }
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        match self.call(method, params) {
            ServerFrame::Result { result, .. } => result,
            other => panic!("{method}: {other:?}"),
        }
    }

    /// The end of the stream of call `id`: its error code ("ok" for a result).
    fn end_of(&mut self, id: u64) -> String {
        loop {
            match self.frame(id) {
                ServerFrame::Stream { .. } => {}
                ServerFrame::Error { error, .. } => return error.code.as_str().to_owned(),
                ServerFrame::Result { .. } => return "ok".to_owned(),
                other => panic!("{other:?}"),
            }
        }
    }

    /// Cancels call `id` (a view leaves) and waits for its end.
    fn cancel(&mut self, id: u64) {
        self.page.send(json!({"type": "cancel", "id": id}));
        assert_eq!(self.end_of(id), "cancelled");
    }
}

#[test]
fn ran_out_needs_both_clocks() {
    let (h, host) = harness("lost-both-clocks");
    lost_after(&h, LostAfter::Hour1);
    let (_, pty) = open(&h, &host);
    // 61 minutes on the wall clock, of which the machine slept 57: four minutes awake.
    h.clock.advance_asleep(57 * MINUTE);
    h.clock.advance(4 * MINUTE);
    look(&h);
    assert!(!ended(&pty), "the page has time to come back after a sleep");
    h.clock.advance(5 * MINUTE);
    look(&h);
    assert!(ended(&pty));
}

#[test]
fn clock_starts_at_last_view() {
    let (h, host) = harness("lost-last-view");
    lost_after(&h, LostAfter::Hour1);
    let (session, pty) = open(&h, &host);
    let mut page = Calls::new(h.page(2, None));
    let (first, _) = page.attach(&session);
    let (second, _) = page.attach(&session);
    page.cancel(first);
    h.clock.advance(30 * MINUTE);
    look(&h);
    assert_eq!(viewers(&h, &session), 1);
    page.cancel(second);
    h.clock.advance(59 * MINUTE);
    look(&h);
    assert!(!ended(&pty), "an hour from the last view, not the first");
    h.clock.advance(2 * MINUTE);
    look(&h);
    assert!(ended(&pty));
}

#[test]
fn view_returns_stops_clock() {
    let (h, host) = harness("lost-view-returns");
    lost_after(&h, LostAfter::Hour1);
    let (session, pty) = open(&h, &host);
    h.clock.advance(50 * MINUTE);
    let mut page = Calls::new(h.page(2, None));
    let (view, _) = page.attach(&session);
    assert_eq!(state_of(&h, &session)["withoutViewSinceMs"], Value::Null);
    page.cancel(view);
    h.clock.advance(50 * MINUTE);
    look(&h);
    assert!(!ended(&pty), "the clock started again when the view left");
}

#[test]
fn output_does_not_matter() {
    let (h, host) = harness("lost-output");
    lost_after(&h, LostAfter::Minutes15);
    let (session, pty) = open(&h, &host);
    for minute in 1..=15 {
        assert!(!ended(&pty), "minute {minute}");
        for _ in 0..60 {
            pty.push_output(b"tick\r\n");
            h.clock.advance(1_000);
        }
        let end = 6 * 60 * minute;
        wait_until("the output in the ring", || {
            h.sup
                .terminals
                .list()
                .iter()
                .any(|l| l.session == session && l.end >= end)
        });
        look(&h);
    }
    assert!(
        ended(&pty),
        "15 minutes from the last view, whatever it printed"
    );
}

#[test]
fn busy_is_not_spared() {
    let (h, host) = harness("lost-busy");
    lost_after(&h, LostAfter::Minutes15);
    let (session, pty) = open(&h, &host);
    // Another program in front (a pid no system has).
    pty.set_foreground(Some(pty.pid() + 500_000));
    assert_eq!(state_of(&h, &session)["busy"], cfg!(unix));
    h.clock.advance(16 * MINUTE);
    look(&h);
    assert!(ended(&pty));
    assert!(
        h.journal_has_detail(&json!({"session": session, "afterMs": 900_000, "busy": cfg!(unix)}))
    );
}

#[test]
fn person_has_no_clock() {
    let (h, _host) = harness("lost-person");
    lost_after(&h, LostAfter::Minutes15);
    let mirror = h.sup.terminals.add_mirror("vim".into(), 80, 24).unwrap();
    h.clock.advance(DAY);
    look(&h);
    let s = state_of(&h, mirror.id());
    assert_eq!(s["state"], "running");
    assert_eq!(
        (&s["withoutViewSinceMs"], &s["endsAtMs"]),
        (&Value::Null, &Value::Null)
    );
    assert!(journaled(&h, "terminal-lost-ended").is_empty());
}

#[test]
fn never_means_never() {
    let (h, host) = harness("lost-never");
    lost_after(&h, LostAfter::Never);
    let opened_at = h.clock.now_ms();
    let (session, pty) = open(&h, &host);
    h.clock.advance(8 * DAY);
    look(&h);
    assert!(!ended(&pty));
    let state = h.result("terminal.state", json!({}));
    assert_eq!(state["lostAfterMs"], Value::Null);
    let s = state_of(&h, &session);
    assert_eq!(s["withoutViewSinceMs"], opened_at);
    assert_eq!(s["endsAtMs"], Value::Null);
}

#[test]
fn lease_drops_missing() {
    let (h, host) = harness("lost-lease-drops");
    let (session, _) = open(&h, &host);
    let mut page = Calls::new(h.page(2, None));
    let (_, kept) = page.attach(&session);
    let (gone_call, gone) = page.attach(&session);
    h.clock.advance(2 * MINUTE);
    let leased = page.result(
        "terminal.lease",
        json!({"attachments": [kept, "a_aaaaaaaaaa", "not-an-id"]}),
    );
    assert_eq!(leased, json!({"dropped": [gone]}));
    assert_eq!(page.end_of(gone_call), "cancelled");
    assert_eq!(viewers(&h, &session), 1);
    // A successful lease leaves no line; the stream's end does.
    assert!(journaled(&h, "terminal.lease").is_empty());
    assert!(h.journal_has_detail(&json!({"session": session, "reason": "cancelled"})));
    // More ids than there may be attachments: refused, naming the field.
    let many: Vec<String> = (0..161).map(|i| format!("a_{i:010}")).collect();
    match page.call("terminal.lease", json!({ "attachments": many })) {
        ServerFrame::Error { error, .. } => {
            assert_eq!(error.code, ErrorCode::InvalidParams);
            assert_eq!(error.data, Some(json!({"field": "attachments"})));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn lease_grace() {
    let (h, host) = harness("lost-lease-grace");
    let (session, _) = open(&h, &host);
    let mut leasing = Calls::new(h.page(2, None));
    let (leased_call, leased) = leasing.attach(&session);
    assert_eq!(
        leasing.result("terminal.lease", json!({"attachments": [leased]})),
        json!({"dropped": []})
    );
    let mut never = Calls::new(h.page(3, None));
    let (_, _never_leased) = never.attach(&session);
    // Ten hours of sleep and two minutes awake: within the grace.
    h.clock.advance_asleep(10 * HOUR);
    h.clock.advance(2 * MINUTE);
    look(&h);
    assert_eq!(viewers(&h, &session), 2);
    // A third minute awake without a lease: the leasing connection's attachments go; the other's stay.
    h.clock.advance(MINUTE);
    look(&h);
    assert_eq!(leasing.end_of(leased_call), "cancelled");
    assert_eq!(viewers(&h, &session), 1);
}

#[test]
fn lease_young_attachment() {
    let (h, host) = harness("lost-lease-young");
    let (session, _) = open(&h, &host);
    let mut page = Calls::new(h.page(2, None));
    page.attach(&session);
    h.clock.advance(10_000);
    assert_eq!(
        page.result("terminal.lease", json!({"attachments": []})),
        json!({"dropped": []})
    );
    assert_eq!(viewers(&h, &session), 1);
}

#[test]
fn limit_refuses() {
    let (h, host) = harness("lost-limit");
    let sessions: Vec<String> = (0..20).map(|_| open(&h, &host).0).collect();
    let mut page = Calls::new(h.page(2, None));
    for session in &sessions[..15] {
        page.attach(session);
    }
    let e = h.error(
        "terminal.open",
        json!({"columns": 80, "rows": 24, "start": {"kind": "home"}}),
    );
    assert_eq!(e.code, ErrorCode::TooManySessions);
    assert_eq!(e.data, Some(json!({"limit": 20, "withoutView": 5})));
    assert!(host.spawned().iter().all(|p| p.hang_ups() == 0));
    assert_eq!(h.sup.terminals.live_count(), 20);
}

#[test]
fn state_fields() {
    let (h, host) = harness("lost-state");
    let (session, _) = open(&h, &host);
    let mut page = Calls::new(h.page(2, None));
    let (view, _) = page.attach(&session);
    h.clock.advance(HOUR);
    let left_at = h.clock.now_ms();
    page.cancel(view);
    let state = h.result("terminal.state", json!({}));
    assert_eq!(state["lostAfterMs"], 86_400_000);
    let s = state_of(&h, &session);
    assert_eq!(s["withoutViewSinceMs"], left_at);
    assert_eq!(s["endsAtMs"], left_at + DAY);
    // `devtab terminal status` says the same.
    let status = ask(&h.sup, AdminRequest::TerminalStatus);
    assert_eq!(
        status["lostAfter"],
        json!({"after": "24h", "sinceMs": 0, "by": "default"})
    );
    let line = &status["sessions"][0];
    assert_eq!(
        (&line["withoutViewSinceMs"], &line["endsAtMs"]),
        (&json!(left_at), &json!(left_at + DAY))
    );
}

#[test]
fn default_is_24h() {
    let (h, _host) = harness("lost-default");
    assert!(!h.sup.layout.terminal_lost().exists());
    assert_eq!(
        h.result("terminal.state", json!({}))["lostAfterMs"],
        86_400_000
    );
    assert_eq!(h.sup.terminal_lost.current().lost_after, LostAfter::Hours24);
}

#[test]
fn changed_on_view_count() {
    let (h, host) = harness("lost-changed");
    let watcher = h.page(3, None);
    let (session, _) = open(&h, &host);
    let mut page = Calls::new(h.page(2, None));
    let (first, _) = page.attach(&session);
    changed(&watcher);
    // The last view leaves: told, though the counts stay.
    page.cancel(first);
    assert_eq!(
        changed(&watcher),
        [json!({"position": "allow", "sessions": 1})]
    );
    // A view comes back: told; a second view: not.
    page.attach(&session);
    page.attach(&session);
    assert_eq!(
        changed(&watcher),
        [json!({"position": "allow", "sessions": 1})]
    );
}

#[test]
fn setting_from_both() {
    let (h, _host) = harness("lost-both");
    let watcher = h.page(3, None);
    changed(&watcher);
    let set = ask(
        &h.sup,
        AdminRequest::TerminalLostAfter {
            after: "8h".into(),
            via: None,
        },
    );
    assert_eq!(set, json!({"after": "8h", "changed": true}));
    assert_eq!(
        h.result("terminal.state", json!({}))["lostAfterMs"],
        28_800_000
    );
    let page = h.result("terminal.setLostAfter", json!({"after": "1h"}));
    assert_eq!(page, json!({"lostAfterMs": 3_600_000, "changed": true}));
    assert_eq!(
        h.result("terminal.state", json!({}))["lostAfterMs"],
        3_600_000
    );
    let kept: Value =
        serde_json::from_slice(&std::fs::read(h.sup.layout.terminal_lost()).unwrap()).unwrap();
    assert_eq!(
        kept,
        json!({"lostAfter": "1h", "sinceMs": h.clock.now_ms(), "by": "page"})
    );
    let from_devtab = journaled(&h, "terminal-lost-after");
    assert_eq!(from_devtab.len(), 1);
    assert_eq!(from_devtab[0]["channel"], "devtab");
    assert_eq!(
        from_devtab[0]["detail"],
        json!({"before": "24h", "after": "8h", "via": "terminal", "changed": true, "kept": true})
    );
    let from_page = journaled(&h, "terminal.setLostAfter");
    assert_eq!(from_page.len(), 1);
    assert_eq!(from_page[0]["channel"], "browser");
    assert_eq!(
        from_page[0]["detail"],
        json!({"before": "8h", "after": "1h", "via": "page", "changed": true, "kept": true})
    );
    assert_eq!(changed(&watcher).len(), 2);
    // The menu bar's word; the same again changes nothing and tells nobody.
    ask(
        &h.sup,
        AdminRequest::TerminalLostAfter {
            after: "1w".into(),
            via: Some("menu-bar".into()),
        },
    );
    assert_eq!(h.sup.terminal_lost.current().by, SetBy::MenuBar);
    changed(&watcher);
    let again = h.result("terminal.setLostAfter", json!({"after": "1w"}));
    assert_eq!(again["changed"], false);
    assert!(changed(&watcher).is_empty());
}

#[test]
fn set_lost_after_peer() {
    let (h, _host) = harness("lost-peer");
    let unknown = h.page_with_peer(3, None);
    assert_eq!(
        unknown.code("terminal.setLostAfter", json!({"after": "8h"})),
        "terminal-unsafe-peer"
    );
    let e = h.error("terminal.setLostAfter", json!({"after": "2h"}));
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(e.data, Some(json!({"field": "after"})));
    assert_eq!(h.sup.terminal_lost.current().lost_after, LostAfter::Hours24);
    // `devtab` says which it takes.
    let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(NoPrompt));
    let refused = devtabd::admin::handle(
        &h.sup,
        &AdminRequest::TerminalLostAfter {
            after: "2h".into(),
            via: None,
        },
        &devtabd::admin::AdminCaller {
            cwd: None,
            sandboxed: Some(false),
        },
        &none,
    );
    assert!(
        matches!(&refused, AdminResponse::Error { code, message }
            if code == "invalid-params" && message.contains("15m, 1h, 8h, 24h, 1w, never")),
        "{refused:?}"
    );
}

#[test]
fn set_lost_after_any_position() {
    let (h, _host) = harness("lost-any-position");
    position(&h, TerminalPosition::Off);
    assert_eq!(
        h.result("terminal.setLostAfter", json!({"after": "8h"}))["lostAfterMs"],
        28_800_000
    );
}

#[test]
fn setting_unreadable() {
    let h = Harness::new("lost-unreadable");
    let layout = h.sup.layout.clone();
    std::fs::write(layout.terminal_lost(), b"x").unwrap();
    // The supervisor as it starts again.
    let clock: Arc<dyn Clock> = h.clock.clone();
    let sup = Supervisor::new(
        layout,
        devtabd::config::Config::default(),
        FakeServer::new(),
        clock,
        None,
    );
    sup.set_browser_system(h.browser.clone());
    assert_eq!(sup.terminal_lost.current().lost_after, LostAfter::Hours24);
    let problems = |sup: &Arc<Supervisor>| {
        ask(sup, AdminRequest::Status)["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == UNREADABLE)
    };
    assert!(problems(&sup));
    let doctor = ask(&sup, AdminRequest::Doctor);
    assert!(
        doctor
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "problem" && c["detail"] == UNREADABLE),
        "{doctor}"
    );
    ask(
        &sup,
        AdminRequest::TerminalLostAfter {
            after: "8h".into(),
            via: None,
        },
    );
    assert!(!problems(&sup));
}

#[test]
fn positions() {
    let (h, host) = harness("lost-positions");
    lost_after(&h, LostAfter::Hour1);
    let (session, pty) = open(&h, &host);
    position(&h, TerminalPosition::Watch);
    h.clock.advance(30 * MINUTE);
    look(&h);
    assert!(!ended(&pty));
    let s = state_of(&h, &session);
    assert!(s["endsAtMs"].is_u64(), "the clock goes on: {s}");
    assert_eq!(
        h.code("terminal.end", json!({"session": session})),
        "terminal-not-allowed"
    );
    // The setting, and a view (without typing), stay the page's in `watch`.
    assert_eq!(
        h.code("terminal.setLostAfter", json!({"after": "8h"})),
        "ok"
    );
    let mut page = Calls::new(h.page(2, None));
    let (view, _) = page.attach(&session);
    page.cancel(view);
    position(&h, TerminalPosition::Off);
    assert!(ended(&pty));
}

#[test]
fn end_without_view() {
    let (h, host) = harness("lost-end");
    let opened: Vec<(String, Arc<FakePty>)> = (0..5).map(|_| open(&h, &host)).collect();
    let mut page = Calls::new(h.page(2, None));
    page.attach(&opened[0].0);
    page.attach(&opened[1].0);
    let mirror = h.sup.terminals.add_mirror("make".into(), 80, 24).unwrap();
    assert_eq!(
        ask(&h.sup, AdminRequest::Status)["terminal"]["withoutView"],
        3
    );
    let end = ask(
        &h.sup,
        AdminRequest::TerminalEnd {
            session: None,
            page: false,
            without_view: true,
        },
    );
    assert_eq!(end, json!({"ended": 3}));
    assert_eq!(
        devtab_companion_api::admin::ended_without_view_words(3),
        "Ended 3 sessions that had no view."
    );
    let ends: Vec<bool> = opened.iter().map(|(_, pty)| ended(pty)).collect();
    assert_eq!(ends, [false, false, true, true, true]);
    assert_eq!(mirror.closed(), None);
    let lines = journaled(&h, "terminal-end");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["detail"], json!({"ended": 3, "withoutView": true}));
}

#[test]
fn journal() {
    let (h, host) = harness("lost-journal");
    lost_after(&h, LostAfter::Minutes15);
    let one = open(&h, &host).0;
    let two = open(&h, &host).0;
    h.clock.advance(16 * MINUTE);
    look(&h);
    let lines = journaled(&h, "terminal-lost-ended");
    assert_eq!(lines.len(), 2);
    for (line, session) in lines.iter().zip([&one, &two]) {
        assert_eq!(line["channel"], "companion");
        // Only the session, the setting and whether a program ran: never a title.
        assert_eq!(
            line["detail"],
            json!({"session": session, "afterMs": 900_000, "busy": false})
        );
    }
    // Ended once: the next look ends nothing more.
    look(&h);
    assert_eq!(journaled(&h, "terminal-lost-ended").len(), 2);
    ask(
        &h.sup,
        AdminRequest::TerminalLostAfter {
            after: "never".into(),
            via: None,
        },
    );
    assert_eq!(journaled(&h, "terminal-lost-after").len(), 1);
}
