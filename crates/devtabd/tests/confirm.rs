//! Confirmations (§3.3, row 4.1, gate З4) on `ScriptedConfirmer` through the page's API: the window is the
//! supervisor's and the page cannot answer it; yes, no, no answer in time; one at a time; 30 seconds after a
//! decline; three declines turn the page's requests off until `devtab resume-requests`; `cancel` closes it; without
//! a window (this version) the page gets `confirmation-unavailable` and the command to run instead; what the
//! person reads.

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

use common::{Harness, PROJECT, repo};
use devtab_companion_api::admin::AdminRequest;
use devtab_companion_api::envelope::ServerFrame;
use devtabd::confirm::scripted::Step;
use devtabd::confirm::{Outcome, ScriptedConfirmer};
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;

fn frame_for(h: &Harness, id: u64) -> ServerFrame {
    loop {
        let frame = h.recv();
        match &frame {
            ServerFrame::Result { id: i, .. } | ServerFrame::Error { id: Some(i), .. }
                if *i == id =>
            {
                return frame;
            }
            _ => {}
        }
    }
}

fn code(frame: &ServerFrame) -> String {
    match frame {
        ServerFrame::Error { error, .. } => error.code.as_str().to_owned(),
        ServerFrame::Result { .. } => "ok".into(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn without_a_window_the_page_gets_the_command_to_run_instead() {
    let h = Harness::new("unavailable");
    let e = h.error("project.requestMine", json!({"project": PROJECT}));
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    let data = e.data.unwrap();
    assert_eq!(data["reason"], "no-window");
    let command = data["command"].as_str().unwrap();
    assert!(
        command.starts_with("cd ") && command.ends_with(" && devtab add --write"),
        "{command}"
    );
    assert!(
        command.contains(&h.sup.layout.display(&h.root)),
        "{command}"
    );
    let e = h.error("env.requestCapture", json!({}));
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    assert_eq!(e.data.unwrap()["command"], "devtab env capture");
    let elsewhere = repo(&h.dir.path().join("elsewhere"), "x");
    let e = h.error("project.requestAdd", json!({"path": elsewhere}));
    assert_eq!(
        e.data.unwrap()["command"].as_str().unwrap(),
        format!(
            "cd {} && devtab add",
            devtabd::changes::shell_word(&h.sup.layout.display(&elsewhere))
        )
    );
    assert_eq!(h.class_of(PROJECT), ("view".into(), "terminal".into()));
}

#[test]
fn yes_no_and_no_answer_in_time() {
    let h = Harness::new("answers");
    let scripted = Arc::new(ScriptedConfirmer::answers([
        Outcome::No,
        Outcome::TimedOut,
        Outcome::YES,
    ]));
    h.script(scripted.clone());
    let e = h.error("project.requestMine", json!({"project": PROJECT}));
    assert_eq!(e.code.as_str(), "confirmation-declined");
    h.clock.advance(31_000);
    let e = h.error("project.requestMine", json!({"project": PROJECT}));
    assert_eq!(
        e.code.as_str(),
        "confirmation-declined",
        "no answer in time is a decline"
    );
    assert_eq!(h.class_of(PROJECT).0, "view");
    h.clock.advance(31_000);
    let r = h.result("project.requestMine", json!({"project": PROJECT}));
    assert_eq!(r, json!({"class": "mine"}));
    assert_eq!(h.class_of(PROJECT), ("mine".into(), "dialog".into()));
    let shown = scripted.shown();
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[0].origin, devtabd::confirm::Origin::Browser);
    let journal = h.journal().join("\n");
    assert!(
        journal.contains(r#""by":"dialog""#) && journal.contains("confirmation-declined"),
        "{journal}"
    );
}

#[test]
fn one_confirmation_at_a_time_and_cancel_closes_it() {
    let h = Harness::new("busy");
    let scripted = Arc::new(ScriptedConfirmer::new([Step::Wait, Step::Wait]));
    h.script(scripted.clone());
    h.send(json!({"type": "call", "id": 100, "method": "project.requestMine", "params": {"project": PROJECT}}));
    assert!(scripted.wait_until_waiting(common::PATIENCE));
    let other = repo(&h.dir.path().join("elsewhere"), "x");
    h.send(json!({"type": "call", "id": 101, "method": "project.requestAdd", "params": {"path": other}}));
    assert_eq!(code(&frame_for(&h, 101)), "confirmation-busy");
    h.send(json!({"type": "call", "id": 102, "method": "env.requestCapture", "params": {}}));
    assert_eq!(code(&frame_for(&h, 102)), "confirmation-busy");
    // The page has no way to answer: no method does, and a frame shaped like an answer is not one.
    h.send(json!({"type": "call", "id": 103, "method": "confirmation.answer", "params": {"yes": true}}));
    assert_eq!(code(&frame_for(&h, 103)), "unknown-method");
    h.send(json!({"type": "result", "id": 100, "result": {"yes": true}}));
    assert!(scripted.waiting(), "still waiting for the person");
    scripted.release(Outcome::YES);
    assert_eq!(code(&frame_for(&h, 100)), "ok");
    // Cancel while the window is open.
    let mine_now = h.class_of(PROJECT).0;
    assert_eq!(mine_now, "mine");
    h.send(json!({"type": "call", "id": 104, "method": "project.requestAdd", "params": {"path": other}}));
    assert!(scripted.wait_until_waiting(common::PATIENCE));
    h.send(json!({"type": "cancel", "id": 104}));
    assert_eq!(code(&frame_for(&h, 104)), "cancelled");
    assert!(h.id_of(&other).is_none());
    // The slot is free again.
    scripted.push(Step::Answer(Outcome::No));
    h.send(json!({"type": "call", "id": 105, "method": "project.requestAdd", "params": {"path": other}}));
    assert_eq!(code(&frame_for(&h, 105)), "confirmation-declined");
}

#[test]
fn after_a_decline_the_same_folder_waits_thirty_seconds() {
    let h = Harness::new("cooldown");
    let scripted = Arc::new(ScriptedConfirmer::answers([
        Outcome::No,
        Outcome::No,
        Outcome::YES,
    ]));
    h.script(scripted.clone());
    let a = repo(&h.dir.path().join("elsewhere"), "a");
    let b = repo(&h.dir.path().join("elsewhere"), "b");
    assert_eq!(
        h.error("project.requestAdd", json!({"path": a}))
            .code
            .as_str(),
        "confirmation-declined"
    );
    let e = h.error("project.requestAdd", json!({"path": a}));
    assert_eq!(e.code.as_str(), "rate-limited");
    assert_eq!(e.data.unwrap()["retryAfterMs"], 30_000);
    assert_eq!(scripted.shown().len(), 1, "no window for the repeat");
    assert_eq!(
        h.error("project.requestAdd", json!({"path": b}))
            .code
            .as_str(),
        "confirmation-declined"
    );
    h.clock.advance(30_000);
    let added = h.result("project.requestAdd", json!({"path": a}));
    assert_eq!(
        (added["class"].clone(), added["via"].clone()),
        (json!("view"), json!("dialog"))
    );
}

#[test]
fn three_declines_in_ten_minutes_turn_the_page_s_requests_off_until_resumed() {
    let h = Harness::new("three");
    let scripted = Arc::new(ScriptedConfirmer::answers([
        Outcome::No,
        Outcome::TimedOut,
        Outcome::No,
        Outcome::YES,
    ]));
    h.script(scripted.clone());
    for name in ["a", "b", "c"] {
        let r = repo(&h.dir.path().join("elsewhere"), name);
        assert_eq!(
            h.error("project.requestAdd", json!({"path": r}))
                .code
                .as_str(),
            "confirmation-declined"
        );
    }
    let d = repo(&h.dir.path().join("elsewhere"), "d");
    let e = h.error("project.requestAdd", json!({"path": d}));
    assert_eq!(e.code.as_str(), "confirmation-unavailable");
    assert_eq!(e.data.as_ref().unwrap()["reason"], "requests-off");
    assert_eq!(e.data.unwrap()["command"], "devtab resume-requests");
    assert_eq!(scripted.shown().len(), 3);
    // The terminal is not the page: its own requests go on (here, the project's own folder).
    let own = h.admin_no_tty(
        AdminRequest::Add {
            path: d.to_string_lossy().into_owned(),
            write: true,
            tty: false,
        },
        Some(&d),
    );
    assert_eq!(h.admin_code(&own), "ok");
    let doctor = h.admin_no_tty(AdminRequest::Doctor, None);
    assert!(
        format!("{doctor:?}").contains("page requests"),
        "{doctor:?}"
    );
    let resumed = h.admin_no_tty(AdminRequest::ResumeRequests, None);
    assert_eq!(h.admin_code(&resumed), "ok");
    let e2 = repo(&h.dir.path().join("elsewhere"), "e");
    let added = h.result("project.requestAdd", json!({"path": e2}));
    assert_eq!(added["via"], "dialog");
}

#[test]
fn the_person_reads_where_from_what_and_what_the_repository_runs() {
    let h = Harness::new("render");
    std::fs::write(
        h.root.join(".git/config"),
        "[core]\n\tfsmonitor = /tmp/not-run\n[credential]\n\thelper = store\n",
    )
    .unwrap();
    let scripted = Arc::new(ScriptedConfirmer::answers([Outcome::No]));
    h.script(scripted.clone());
    h.error("project.requestMine", json!({"project": PROJECT}));
    let shown = scripted.shown();
    let p = &shown[0].prompt;
    let text = p.lines.join("\n");
    assert_eq!(p.title, "Make a project writable?");
    assert!(
        text.starts_with("The extension's Projects page asks to make a project writable."),
        "{text}"
    );
    assert!(text.contains("Name:           repo"), "{text}");
    assert!(text.contains("Hooks:          pre-commit"), "{text}");
    assert!(
        text.contains("This repository's config names programs: core.fsmonitor, credential.helper"),
        "{text}"
    );
    assert!(text.contains("Branch:         main"), "{text}");
    assert_eq!(p.answer, "repo");
    // A folder whose name would mislead the person is not shown: refused like every other refusal.
    let elsewhere = h.dir.path().join("elsewhere");
    let tricky = repo(&elsewhere, "a\u{202E}gnp.exe");
    let zero_width = repo(&elsewhere, "sh\u{200B}op");
    common::symlink(&tricky, elsewhere.join("plain-link")).unwrap();
    common::symlink(&zero_width, elsewhere.join("plain-link-2")).unwrap();
    scripted.push(Step::Answer(Outcome::YES));
    for path in [
        tricky.clone(),
        elsewhere.join("plain-link"),
        elsewhere.join("plain-link-2"),
    ] {
        let e = h.error("project.requestAdd", json!({"path": path}));
        assert_eq!(e.code.as_str(), "not-found", "{}", path.display());
    }
    assert_eq!(scripted.shown().len(), 1, "never shown");
    assert!(h.id_of(&tricky).is_none() && h.id_of(&zero_width).is_none());
}

#[test]
#[cfg(unix)] // the stand-in login shell is a shell script
fn the_capture_box_and_a_page_s_capture_after_the_window() {
    let h = Harness::new("capture-box");
    let shell = common::fake_shell(
        &h.dir.path().join("shell"),
        "export LANG=en_US.UTF-8\nexport TOKEN=secret-value",
    );
    h.sup.set_login_shell(Some(shell));
    let scripted = Arc::new(ScriptedConfirmer::answers([
        Outcome::Yes {
            trust_parent: false,
            capture_env: true,
        },
        Outcome::YES,
    ]));
    h.script(scripted.clone());
    assert_eq!(
        h.result("project.requestMine", json!({"project": PROJECT}))["class"],
        "mine"
    );
    let state = h.result("companion.state", json!({}));
    assert!(state["env"]["capturedAt"].as_u64().is_some(), "{state}");
    let captured: Value = h.result("env.requestCapture", json!({}));
    assert!(
        captured["path"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "/usr/bin"),
        "{captured}"
    );
    let shown = scripted.shown();
    assert_eq!(shown[1].prompt.title, "Capture the environment?");
    let config = std::fs::read_to_string(h.sup.layout.config()).unwrap();
    assert!(
        !config.contains("secret-value") && !config.contains("TOKEN"),
        "{config}"
    );
}

/// The terminal's confirmation as it travels on `admin.sock`: the supervisor sends a `confirm` frame and waits
/// for the line typed; the right name confirms, anything else declines.
#[test]
fn the_terminal_s_question_travels_as_confirm_frames() {
    use devtab_companion_api::admin::{AdminResponse, ConfirmAnswer};
    use devtab_companion_api::frames::{read_frame, write_frame};
    use devtabd::confirm::TtyConfirmer;
    use devtabd::confirm::tty::AdminPrompter;
    use devtabd::sys::UnixStream;
    let h = Harness::new("tty-frames");
    for (typed, expected) in [("nope", "confirmation-declined"), ("repo", "ok")] {
        let (supervisor_end, mut devtab_end) = UnixStream::pair().unwrap();
        let worker = {
            let sup = h.sup.clone();
            let root = h.root.clone();
            let elsewhere = h.dir.path().to_path_buf();
            std::thread::spawn(move || {
                let tty = TtyConfirmer::new(
                    true,
                    Box::new(AdminPrompter {
                        stream: supervisor_end,
                    }),
                );
                let answer = devtabd::admin::handle(
                    &sup,
                    &AdminRequest::Add {
                        path: root.to_string_lossy().into_owned(),
                        write: true,
                        tty: true,
                    },
                    &devtabd::admin::AdminCaller {
                        cwd: Some(elsewhere),
                        sandboxed: Some(false),
                    },
                    &tty,
                );
                match answer {
                    AdminResponse::Ok { .. } => "ok".to_owned(),
                    AdminResponse::Error { code, .. } => code,
                    AdminResponse::Confirm { .. } => "confirm".to_owned(),
                }
            })
        };
        let question = read_frame(&mut devtab_end, 1 << 20).unwrap().unwrap();
        let AdminResponse::Confirm { lines, answer } = serde_json::from_slice(&question).unwrap()
        else {
            panic!("not a question")
        };
        assert_eq!(answer, "repo");
        assert!(
            lines.last().unwrap().starts_with("Type repo to confirm"),
            "{lines:?}"
        );
        let reply = serde_json::to_vec(&ConfirmAnswer {
            typed: typed.into(),
        })
        .unwrap();
        write_frame(&mut devtab_end, &reply, 1 << 20).unwrap();
        assert_eq!(worker.join().unwrap(), expected, "typed {typed}");
    }
    assert_eq!(h.class_of(PROJECT), ("mine".into(), "terminal".into()));
}
