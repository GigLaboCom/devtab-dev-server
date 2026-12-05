//! The terminal's position on `admin.sock` (`devtab terminal`, the menu bar): a raise only from a caller the system
//! said is not sandboxed, a lowering always; the subscribers of a change; the journal's lines; the position in
//! `status`, `menu-bar` and `doctor`, and a `terminal.json` that cannot be read.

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

use common::{FakeServer, Harness, NoPrompt};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, TerminalPosition};
use devtabd::admin::{AdminCaller, TERMINAL_UNSAFE_PEER, handle};
use devtabd::clock::Clock;
use devtabd::state::Supervisor;
use devtabd::terminal::switch::{SetBy, UNREADABLE};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// A request from a caller whose sandboxing is `sandboxed`, as the system reported it.
fn ask(sup: &Arc<Supervisor>, request: AdminRequest, sandboxed: Option<bool>) -> AdminResponse {
    let none = devtabd::confirm::TtyConfirmer::new(false, Box::new(NoPrompt));
    handle(
        sup,
        &request,
        &AdminCaller {
            cwd: None,
            sandboxed,
        },
        &none,
    )
}

fn set(position: TerminalPosition) -> AdminRequest {
    AdminRequest::TerminalSet {
        position,
        via: None,
    }
}

fn result(answer: AdminResponse) -> Value {
    match answer {
        AdminResponse::Ok { result } => result,
        other => panic!("expected a result, got {other:?}"),
    }
}

/// The journal's lines of `method`, parsed.
fn lines(h: &Harness, method: &str) -> Vec<Value> {
    h.journal()
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["method"] == method)
        .collect()
}

#[test]
fn raising_needs_a_known_peer() {
    let h = Harness::new("term-raise");
    for wanted in [TerminalPosition::Allow, TerminalPosition::Watch] {
        let answer = ask(&h.sup, set(wanted), None);
        assert_eq!(
            answer,
            AdminResponse::Error {
                code: "terminal-unsafe-peer".into(),
                message: TERMINAL_UNSAFE_PEER.into()
            }
        );
        assert_eq!(
            h.sup.terminal_switch.current().position,
            TerminalPosition::Off
        );
    }
    assert!(!h.sup.layout.terminal().exists());
    let refused = lines(&h, "terminal-set");
    assert_eq!(refused.len(), 2, "{refused:?}");
    for line in &refused {
        assert_eq!(line["channel"], "devtab");
        assert_eq!(line["outcome"], "terminal-unsafe-peer");
        assert_eq!(line["detail"]["before"], "off");
        assert_eq!(line["detail"]["after"], "off");
        assert_eq!(line["detail"]["changed"], false);
    }
    // From the menu bar too: the program's word does not stand for a known peer.
    let from_menu = AdminRequest::TerminalSet {
        position: TerminalPosition::Allow,
        via: Some("menu-bar".into()),
    };
    assert_eq!(
        h.admin_code(&ask(&h.sup, from_menu, None)),
        "terminal-unsafe-peer"
    );
}

#[test]
fn lowering_needs_nothing() {
    let h = Harness::new("term-lower");
    let raised = result(ask(&h.sup, set(TerminalPosition::Allow), Some(false)));
    assert_eq!(raised["position"], "allow");
    assert_eq!(raised["changed"], true);
    let watch = result(ask(&h.sup, set(TerminalPosition::Watch), None));
    assert_eq!(
        (&watch["position"], &watch["changed"]),
        (&json!("watch"), &json!(true))
    );
    let off = result(ask(&h.sup, set(TerminalPosition::Off), None));
    assert_eq!(off["position"], "off");
    assert_eq!(off["changed"], true);
    assert_eq!(off["ended"], 0);
    assert_eq!(off["sessions"], json!([]));
    assert_eq!(off["by"], "terminal");
}

#[test]
fn subscribers_hear_the_change() {
    let h = Harness::new("term-subscribers");
    let heard: Arc<Mutex<Vec<(TerminalPosition, TerminalPosition)>>> = Arc::default();
    {
        let heard = heard.clone();
        h.sup.on_terminal_position(Box::new(move |before, after| {
            heard.lock().unwrap().push((before, after));
        }));
    }
    result(ask(&h.sup, set(TerminalPosition::Allow), Some(false)));
    let again = result(ask(&h.sup, set(TerminalPosition::Allow), Some(false)));
    assert_eq!(again["changed"], false);
    // A refused raise is not a change either.
    result(ask(&h.sup, set(TerminalPosition::Watch), Some(false)));
    assert_eq!(
        h.admin_code(&ask(&h.sup, set(TerminalPosition::Allow), None)),
        "terminal-unsafe-peer"
    );
    assert_eq!(
        *heard.lock().unwrap(),
        [
            (TerminalPosition::Off, TerminalPosition::Allow),
            (TerminalPosition::Allow, TerminalPosition::Watch)
        ]
    );
    // The page's writer (`terminal.setPosition`) goes through the same path.
    let page = h
        .sup
        .set_terminal_position(TerminalPosition::Off, SetBy::Page, true)
        .unwrap();
    assert!(page.changed);
    assert_eq!(heard.lock().unwrap().len(), 3);
    assert_eq!(h.sup.terminal_switch.current().by, SetBy::Page);
}

#[test]
fn journal_line_of_set() {
    let h = Harness::new("term-journal");
    h.clock.advance(5_000);
    let shown = result(ask(&h.sup, set(TerminalPosition::Watch), Some(false)));
    assert_eq!(shown["sinceMs"], h.clock.now_ms());
    let set_lines = lines(&h, "terminal-set");
    assert_eq!(set_lines.len(), 1, "{set_lines:?}");
    let line = &set_lines[0];
    assert_eq!(line["channel"], "devtab");
    assert_eq!(line["outcome"], "ok");
    assert_eq!(
        line["detail"],
        json!({"before": "off", "after": "watch", "via": "terminal", "changed": true, "kept": true, "ended": 0})
    );
    // From the menu bar: its own word, and the position says who set it.
    let from_menu = AdminRequest::TerminalSet {
        position: TerminalPosition::Off,
        via: Some("menu-bar".into()),
    };
    let off = result(ask(&h.sup, from_menu, Some(false)));
    assert_eq!(off["by"], "menu-bar");
    assert!(h.journal_has_detail(&json!({"before": "watch", "after": "off", "via": "menu-bar"})));
    // A look leaves no line; an end leaves one with how many it ended.
    let status = result(ask(&h.sup, AdminRequest::TerminalStatus, None));
    assert_eq!(
        (&status["position"], &status["by"], &status["changed"]),
        (&json!("off"), &json!("menu-bar"), &json!(false))
    );
    assert!(lines(&h, "terminal-status").is_empty());
    let ended = result(ask(
        &h.sup,
        AdminRequest::TerminalEnd {
            session: None,
            page: true,
        },
        None,
    ));
    assert_eq!(ended, json!({"ended": 0}));
    let end_lines = lines(&h, "terminal-end");
    assert_eq!(end_lines.len(), 1);
    assert_eq!(end_lines[0]["detail"], json!({"ended": 0}));
}

#[test]
fn status_and_the_menu_bar_show_the_terminal() {
    let h = Harness::new("term-status");
    let status = result(ask(&h.sup, AdminRequest::Status, Some(false)));
    assert_eq!(
        status["terminal"],
        json!({"position": "off", "sessions": 0, "pageSessions": 0})
    );
    result(ask(&h.sup, set(TerminalPosition::Allow), Some(false)));
    let menu = result(ask(&h.sup, AdminRequest::MenuBar, Some(false)));
    assert_eq!(
        menu["terminal"],
        json!({"position": "allow", "sessions": 0, "pageSessions": 0})
    );
    assert!(lines(&h, "menu-bar").is_empty());
}

#[test]
fn an_unreadable_file_is_a_problem_until_the_terminal_sets_it() {
    let h = Harness::new("term-unreadable");
    let layout = h.sup.layout.clone();
    std::fs::write(layout.terminal(), b"not json").unwrap();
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
    assert_eq!(
        sup.terminal_switch.current().position,
        TerminalPosition::Off
    );
    let status = result(ask(&sup, AdminRequest::Status, Some(false)));
    assert!(
        status["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == UNREADABLE),
        "{status}"
    );
    let doctor = result(ask(&sup, AdminRequest::Doctor, Some(false)));
    assert!(
        doctor
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "problem" && c["detail"] == UNREADABLE),
        "{doctor}"
    );
    result(ask(&sup, set(TerminalPosition::Watch), Some(false)));
    let status = result(ask(&sup, AdminRequest::Status, Some(false)));
    assert!(
        !status["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == UNREADABLE),
        "{status}"
    );
}
