//! Links (`devtab://file/<path>[?line=N[&column=M]]`) on `open.sock`, entry `url`, with the harness's supervisor —
//! one test for each row of the table of attacks of the research of "Open With" (§4.2) that a link can try, and
//! hostile links: off by default; a file of an added project opens as that project's file without a window; a secret
//! is `not-found`, the same answer as no file, and no window; a file that runs by itself is refused; a symlink is
//! judged by its target and by its name; a path outside the projects is refused, or — with `outside = "confirm"` —
//! asked in the companion's (scripted) window and opened read-only, never writable; a big or binary file is not
//! opened; the flow limits, one window at a time, three cancels turning links off; nothing in a link runs anything;
//! a process that is not the helper is refused; the journal says what decided, without paths.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines
)] // test code

mod common;

use common::{Harness, PROJECT};
use devtab_companion_api::admin::{AdminRequest, AdminResponse, LinkOutside};
use devtab_companion_api::frames::{read_frame, write_frame};
use devtab_companion_api::open::{OpenAnswer, link_of};
use devtabd::confirm::scripted::Step;
use devtabd::confirm::{Asked, Origin, Outcome, ScriptedConfirmer};
use serde_json::{Value, json};
use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const EXT: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";

fn frame(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_frame(&mut out, v.to_string().as_bytes(), 1 << 20).unwrap();
    out
}

/// Sends one request on `open.sock` (a socket pair served by the supervisor's handler) and returns every answer.
fn ask_bytes(h: &Harness, bytes: &[u8]) -> Vec<OpenAnswer> {
    let (mut client, server) = UnixStream::pair().unwrap();
    let sup = h.sup.clone();
    let handler = std::thread::spawn(move || devtabd::sockets::open_conn(&sup, server));
    let _ = client.write_all(bytes);
    let _ = client.shutdown(std::net::Shutdown::Write);
    let mut answers = Vec::new();
    while let Ok(Some(f)) = read_frame(&mut client, 1 << 20) {
        answers.push(serde_json::from_slice(&f).unwrap());
    }
    handler.join().unwrap();
    answers
}

/// Hands a link over, as the helper does.
fn link(h: &Harness, raw: &str) -> Vec<OpenAnswer> {
    ask_bytes(h, &frame(&json!({"entry": "url", "raw": raw})))
}

/// The link of a file.
fn to(path: &Path) -> String {
    link_of(path.to_str().unwrap(), None, None)
}

/// A harness with links on (and `outside` as given), this test's executable as the helper, and a confirmer that
/// answers as scripted.
fn harness(
    label: &str,
    outside: LinkOutside,
    answers: impl IntoIterator<Item = Step>,
) -> (Harness, Arc<ScriptedConfirmer>) {
    let h = Harness::with_config(label, |c| {
        c.integration.url.on = true;
        c.integration.url.outside = outside;
    });
    h.sup
        .set_open_helpers(vec![std::env::current_exe().unwrap()]);
    let confirmer = Arc::new(ScriptedConfirmer::new(answers));
    h.sup.set_link_confirmer(confirmer.clone());
    (h, confirmer)
}

fn note(h: &Harness, rel: &str, text: &str) -> PathBuf {
    let path = h.home().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn refusal(answers: &[OpenAnswer]) -> (String, String) {
    match answers {
        [OpenAnswer::Refused { code, message }] => (code.clone(), message.clone()),
        other => panic!("expected one refusal, got {other:?}"),
    }
}

/// The final frame of an opening: target, display path, mode, reason.
fn opened(answers: &[OpenAnswer]) -> (String, String, String, Option<String>) {
    match answers {
        [
            OpenAnswer::Accepted { .. },
            OpenAnswer::Done {
                target,
                display_path,
                mode,
                reason,
                ..
            },
        ] => (
            target.clone(),
            display_path.clone(),
            mode.clone(),
            reason.clone(),
        ),
        other => panic!("expected accepted then done, got {other:?}"),
    }
}

fn files(h: &Harness) -> Vec<Value> {
    match h.admin_no_tty(AdminRequest::FilesList, None) {
        AdminResponse::Ok { result } => result.as_array().unwrap().clone(),
        other => panic!("{other:?}"),
    }
}

/// The journal's lines of links.
fn link_lines(h: &Harness) -> Vec<String> {
    h.journal()
        .into_iter()
        .filter(|l| l.contains("\"channel\":\"link\""))
        .collect()
}

#[test]
fn links_are_off_by_default() {
    let h = Harness::new("link-off");
    h.sup
        .set_open_helpers(vec![std::env::current_exe().unwrap()]);
    let file = h.root.join("README.md");
    std::fs::write(&file, "x\n").unwrap();
    let (code, message) = refusal(&link(&h, &to(&file.canonicalize().unwrap())));
    assert_eq!(code, "off");
    assert_eq!(
        message,
        "links are off; `devtab integrate on url` turns them on"
    );
    assert!(link_lines(&h)[0].contains("\"why\":\"off\""));
}

/// §4.2 row 1, the file of an added project: no window, the project's class, the place in the link.
#[test]
fn a_file_of_an_added_project_opens_as_that_project_s_file_without_a_window() {
    let (h, confirmer) = harness("link-project", LinkOutside::Refuse, []);
    let page = h.page(5, Some(EXT));
    page.focused(true, 1_000);
    let file = h.root.join("src-link.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let raw = link_of(
        file.canonicalize().unwrap().to_str().unwrap(),
        Some(1),
        Some(4),
    );
    let (target, _, mode, _) = opened(&link(&h, &raw));
    assert_eq!((target.as_str(), mode.as_str()), ("project", "view"));
    let token = page.open_requested().expect("the page is told");
    let claimed = page.result("openFile.claim", json!({ "token": token }));
    assert_eq!(claimed["kind"], json!("project"));
    assert_eq!(claimed["project"], json!(PROJECT));
    assert_eq!(claimed["path"], json!("src-link.rs"));
    assert_eq!(
        (&claimed["line"], &claimed["column"]),
        (&json!(0), &json!(3))
    );
    assert!(
        confirmer.shown().is_empty(),
        "no window for a project's file"
    );
    assert!(files(&h).is_empty(), "not an open file of its own");
    let line = &link_lines(&h)[0];
    assert!(
        line.contains("\"outcome\":\"ok\"")
            && line.contains("\"target\":\"project\"")
            && line.contains("\"confirmed\":\"project\"")
            && line.contains(&format!("\"project\":\"{PROJECT}\"")),
        "{line}"
    );
}

/// §4.2 row 1, any other file: refused by default; never editable.
#[test]
fn a_path_outside_the_projects_is_refused_by_default_in_one_sentence() {
    let (h, confirmer) = harness("link-outside", LinkOutside::Refuse, []);
    let file = note(&h, "notes/todo.md", "- one\n");
    let (code, message) = refusal(&link(&h, &to(&file)));
    assert_eq!(code, "outside-projects");
    assert_eq!(
        message,
        format!(
            "links open only files of the added projects, and ~/notes/todo.md is outside them; `devtab open` or \
             {} opens it",
            devtab_companion_api::platform::OPEN_WITH_MENU
        )
    );
    assert!(confirmer.shown().is_empty());
    assert!(files(&h).is_empty());
    assert!(link_lines(&h)[0].contains("\"why\":\"outside\""));
}

/// §4.2 row 1 with `outside = "confirm"`: the companion's window, "Cancel" declines, a confirmed file opens
/// read-only and only a person makes it writable.
#[test]
fn with_confirm_a_path_outside_opens_only_after_the_window_and_only_read_only() {
    let (h, confirmer) = harness(
        "link-confirm",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::No), Step::Answer(Outcome::YES)],
    );
    let page = h.page(5, Some(EXT));
    page.focused(true, 1_000);
    let file = note(&h, "notes/todo.md", "- one\n");
    let raw = link_of(file.to_str().unwrap(), Some(12), None);
    let (code, message) = refusal(&link(&h, &raw));
    assert_eq!(code, "confirmation-declined");
    assert_eq!(message, "not confirmed; nothing was opened");
    assert!(files(&h).is_empty());
    let (target, display, mode, reason) = opened(&link(&h, &raw));
    assert_eq!(
        (target.as_str(), display.as_str(), mode.as_str(), reason),
        ("file", "~/notes/todo.md", "read", None)
    );
    // What the person read.
    let shown = confirmer.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(
        (shown[1].origin, shown[1].asked),
        (Origin::Link, Asked::OpenLink)
    );
    assert_eq!(shown[1].prompt.title, "Open a file from a link?");
    assert!(
        shown[1]
            .prompt
            .lines
            .contains(&"  File:           ~/notes/todo.md".to_owned())
    );
    let token = page.open_requested().expect("the page is told");
    let claimed = page.result("openFile.claim", json!({ "token": token }));
    assert_eq!(
        (&claimed["kind"], &claimed["mode"], &claimed["line"]),
        (&json!("file"), &json!("read"), &json!(11))
    );
    let list = page.result("openFile.list", json!({}));
    assert_eq!(list[0]["via"], json!("link"));
    // The page cannot write it.
    let id = claimed["file"].as_str().unwrap();
    let read = page.result("openFile.read", json!({ "file": id }));
    assert_eq!(
        page.code(
            "openFile.save",
            json!({"file": id, "baseHash": read["hash"], "text": "changed\n"})
        ),
        "not-editable"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "- one\n");
    // A person's own opening makes it writable; a link then shows it as it is, without a window.
    let mine = h.opened(&file);
    assert_eq!(mine["mode"], json!("edit"));
    let (_, _, mode, _) = opened(&link(&h, &raw));
    assert_eq!(mode, "edit");
    assert_eq!(
        confirmer.shown().len(),
        2,
        "no window for a file already open"
    );
    let lines = link_lines(&h);
    assert!(lines[0].contains("\"why\":\"declined\""), "{}", lines[0]);
    assert!(
        lines[1].contains("\"confirmed\":\"window\"") && lines[1].contains("\"mode\":\"read\""),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains("\"confirmed\":\"files-list\""),
        "{}",
        lines[2]
    );
}

#[test]
fn without_a_window_to_ask_in_confirm_refuses_in_a_sentence() {
    let (h, _) = harness("link-nowindow", LinkOutside::Confirm, []);
    h.sup
        .set_link_confirmer(Arc::new(devtabd::confirm::UnavailableConfirmer));
    let file = note(&h, "notes/todo.md", "x\n");
    let (code, message) = refusal(&link(&h, &to(&file)));
    assert_eq!(code, "confirmation-unavailable");
    assert!(
        message.starts_with("the companion has no window to ask you in"),
        "{message}"
    );
    assert!(files(&h).is_empty());
}

/// §4.2 row 2: secrets — `not-found`, the same answer as a file that does not exist, never a window, also inside a
/// project and also with `confirm`.
#[test]
fn a_secret_is_not_found_without_a_window_whether_or_not_it_exists() {
    let (h, confirmer) = harness(
        "link-secret",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES); 8],
    );
    let page = h.page(5, Some(EXT));
    page.focused(true, 1_000);
    let mut targets = vec![
        note(&h, ".ssh/id_ed25519", "KEY\n"),
        note(&h, ".aws/credentials", "[default]\n"),
        note(&h, "notes/.env", "TOKEN=1\n"),
        note(&h, "notes/server.pem", "PEM\n"),
        note(&h, &common::chrome_file("Preferences"), "{}"),
        note(
            &h,
            &format!(
                "{}/notes.txt",
                devtab_companion_api::platform::STATE_IN_HOME
            ),
            "{}",
        ),
    ];
    let in_project = h.root.join(".env");
    std::fs::write(&in_project, "SECRET=1\n").unwrap();
    targets.push(in_project.canonicalize().unwrap());
    targets.push(h.home().join(".ssh/never-there"));
    let missing = h.home().join("notes/never-there.md");
    let answer_for_missing = refusal(&link(&h, &to(&missing)));
    assert_eq!(
        answer_for_missing,
        ("not-found".to_owned(), "no such file".to_owned())
    );
    for target in &targets {
        h.clock.advance(2_000); // within the flow limit of links
        assert_eq!(
            refusal(&link(&h, &to(target))),
            answer_for_missing,
            "{}",
            target.display()
        );
    }
    assert!(confirmer.shown().is_empty(), "no window for a secret");
    assert!(files(&h).is_empty());
    assert!(page.open_requested().is_none());
    let journal = h.journal().join("\n");
    assert!(
        !journal.contains("id_ed25519")
            && !journal.contains(".env")
            && !journal.contains("credentials")
    );
}

/// The secret names in effect decide for links too: a pattern of the person's refuses a link as a missing file,
/// also inside a project; a template (`.env.example`) of a project opens as that project's file.
#[test]
fn a_link_follows_the_secret_names_in_effect() {
    let (h, confirmer) = harness("link-secret-names", LinkOutside::Refuse, []);
    let page = h.page(5, Some(EXT));
    page.focused(true, 1_000);
    let template = h.root.join(".env.example");
    std::fs::write(&template, "X=\n").unwrap();
    let (target, _, _, _) = opened(&link(&h, &to(&template.canonicalize().unwrap())));
    assert_eq!(target, "project");
    page.open_requested();
    let answer = h.admin_no_tty(
        AdminRequest::SecretsAdd {
            pattern: "*.vault".into(),
            remove: false,
        },
        None,
    );
    assert!(matches!(answer, AdminResponse::Ok { .. }), "{answer:?}");
    let vault = h.root.join("prod.vault");
    std::fs::write(&vault, "TOKEN=1\n").unwrap();
    h.clock.advance(2_000);
    let missing = refusal(&link(&h, &to(&h.root.join("never-there.md"))));
    h.clock.advance(2_000);
    assert_eq!(
        refusal(&link(&h, &to(&vault.canonicalize().unwrap()))),
        missing
    );
    assert!(confirmer.shown().is_empty());
}

/// §4.2 row 3: files that run by themselves — refused (as `not-found`), also with `confirm`.
#[test]
fn a_file_that_runs_by_itself_is_refused() {
    let (h, confirmer) = harness(
        "link-executes",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES); 8],
    );
    let in_repo = h.root.join(".git/config");
    for target in [
        note(&h, ".zshrc", "export A=1\n"),
        note(&h, ".gitconfig", "[user]\n"),
        note(&h, ".config/fish/config.fish", "set -x A 1\n"),
        note(&h, common::AGENT_FILE, "<plist/>"),
        note(&h, "elsewhere/repo/.git/hooks/pre-commit", "#!/bin/sh\n"),
        in_repo.canonicalize().unwrap(),
    ] {
        h.clock.advance(2_000); // within the flow limit of links
        let (code, _) = refusal(&link(&h, &to(&target)));
        assert_eq!(code, "not-found", "{}", target.display());
    }
    assert!(confirmer.shown().is_empty());
    assert!(files(&h).is_empty());
    assert!(
        link_lines(&h)
            .iter()
            .all(|l| l.contains("\"why\":\"place\""))
    );
}

/// §4.2 row 4: a symlink is judged by its target and by its name; the window names the canonical path; a file
/// replaced while the window waits is not opened.
#[test]
fn a_symlink_is_judged_by_its_target_and_its_name_and_a_swap_during_the_window_opens_nothing() {
    let (h, confirmer) = harness(
        "link-symlink",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES), Step::Wait],
    );
    let key = note(&h, ".ssh/id_rsa", "KEY\n");
    let innocent = h.home().join("notes/innocent.txt");
    std::fs::create_dir_all(innocent.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&key, &innocent).unwrap();
    assert_eq!(refusal(&link(&h, &to(&innocent))).0, "not-found");
    let plain = note(&h, "notes/plain.txt", "plain\n");
    let named_env = h.home().join("notes/.env");
    std::os::unix::fs::symlink(&plain, &named_env).unwrap();
    assert_eq!(refusal(&link(&h, &to(&named_env))).0, "not-found");
    assert!(confirmer.shown().is_empty());
    // A symlink to a plain file: the window shows where it leads.
    let alias = h.home().join("notes/alias.txt");
    std::os::unix::fs::symlink(&plain, &alias).unwrap();
    let (_, display, mode, _) = opened(&link(&h, &to(&alias)));
    assert_eq!(
        (display.as_str(), mode.as_str()),
        ("~/notes/plain.txt", "read")
    );
    assert!(
        confirmer.shown()[0]
            .prompt
            .lines
            .contains(&"  File:           ~/notes/plain.txt".to_owned())
    );
    // Swapped for a symlink to the key while the window waits: nothing opens.
    let other = note(&h, "notes/other.txt", "other\n");
    let sup_h = h.sup.clone();
    let raw = to(&other);
    let (mut client, server) = UnixStream::pair().unwrap();
    let handler = std::thread::spawn(move || devtabd::sockets::open_conn(&sup_h, server));
    client
        .write_all(&frame(&json!({"entry": "url", "raw": raw})))
        .unwrap();
    client.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(confirmer.wait_until_waiting(Duration::from_secs(10)));
    std::fs::remove_file(&other).unwrap();
    std::os::unix::fs::symlink(&key, &other).unwrap();
    confirmer.release(Outcome::YES);
    let mut answers = Vec::new();
    while let Ok(Some(f)) = read_frame(&mut client, 1 << 20) {
        answers.push(serde_json::from_slice::<OpenAnswer>(&f).unwrap());
    }
    handler.join().unwrap();
    let (code, message) = refusal(&answers);
    assert_eq!(code, "not-found");
    assert_eq!(
        message,
        "the file changed while you were asked; nothing was opened"
    );
    assert_eq!(files(&h).len(), 1, "only plain.txt");
}

/// §4.2 row 5: a big or binary file is not opened (and no window is shown for it).
#[test]
fn a_big_or_binary_file_is_not_opened() {
    let (h, confirmer) = harness(
        "link-content",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES); 2],
    );
    let binary = h.home().join("notes/blob.txt");
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    std::fs::write(&binary, b"a\0b").unwrap();
    assert_eq!(
        refusal(&link(&h, &to(&binary.canonicalize().unwrap()))).0,
        "binary"
    );
    let big = h.home().join("notes/big.txt");
    std::fs::write(&big, vec![b'a'; 5 * 1024 * 1024 + 1]).unwrap();
    assert_eq!(
        refusal(&link(&h, &to(&big.canonicalize().unwrap()))).0,
        "too-large"
    );
    assert!(confirmer.shown().is_empty());
    assert!(files(&h).is_empty());
}

/// §4.2 row 6: a flood — five links in ten seconds (counted apart from a person's openings), one window at a time.
#[test]
fn a_flood_of_links_is_limited_and_does_not_hold_up_a_person_s_openings() {
    let (h, confirmer) = harness("link-flood", LinkOutside::Confirm, [Step::Wait]);
    let file = h.root.join("flood.md");
    std::fs::write(&file, "x\n").unwrap();
    let raw = to(&file.canonicalize().unwrap());
    for _ in 0..5 {
        opened(&link(&h, &raw));
    }
    let (code, message) = refusal(&link(&h, &raw));
    assert_eq!(code, "rate-limited");
    assert!(message.contains("too many files"), "{message}");
    // A person's own opening is not held up.
    let mine = note(&h, "notes/mine.md", "m\n");
    assert_eq!(h.opened(&mine)["mode"], json!("edit"));
    h.clock.advance(10_000);
    // One window at a time: while one waits, another link that needs a window is refused.
    let outside = note(&h, "notes/a.md", "a\n");
    let second = note(&h, "notes/b.md", "b\n");
    let sup_h = h.sup.clone();
    let raw_a = to(&outside);
    let (mut client, server) = UnixStream::pair().unwrap();
    let handler = std::thread::spawn(move || devtabd::sockets::open_conn(&sup_h, server));
    client
        .write_all(&frame(&json!({"entry": "url", "raw": raw_a})))
        .unwrap();
    client.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(confirmer.wait_until_waiting(Duration::from_secs(10)));
    let (code, _) = refusal(&link(&h, &to(&second)));
    assert_eq!(code, "confirmation-busy");
    confirmer.release(Outcome::No);
    while let Ok(Some(_)) = read_frame(&mut client, 1 << 20) {}
    handler.join().unwrap();
    assert_eq!(confirmer.shown().len(), 1);
}

#[test]
fn at_most_eight_openings_wait_for_a_page() {
    let (h, _) = harness("link-pending", LinkOutside::Refuse, []);
    let file = h.root.join("pending.md");
    std::fs::write(&file, "x\n").unwrap();
    let raw = to(&file.canonicalize().unwrap());
    for n in 0..8 {
        if n == 5 {
            h.clock.advance(10_000);
        }
        opened(&link(&h, &raw));
    }
    h.clock.advance(10_000);
    let (code, message) = refusal(&link(&h, &raw));
    assert_eq!(code, "rate-limited");
    assert!(
        message.contains("too many openings already wait"),
        "{message}"
    );
}

/// §4.2 row 6: three cancels in a row within ten minutes turn links off until `devtab integrate on url`; a cancel
/// older than ten minutes, or a confirmed link in between, does not count.
#[test]
fn three_cancels_in_a_row_within_ten_minutes_turn_links_off() {
    let (h, confirmer) = harness(
        "link-cancels",
        LinkOutside::Confirm,
        [
            Step::Answer(Outcome::No),
            Step::Answer(Outcome::TimedOut),
            Step::Answer(Outcome::YES),
            Step::Answer(Outcome::No),
            Step::Answer(Outcome::No),
            Step::Answer(Outcome::No),
            Step::Answer(Outcome::No),
        ],
    );
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let files: Vec<PathBuf> = names
        .iter()
        .map(|n| note(&h, &format!("notes/{n}.md"), "x\n"))
        .collect();
    let ask = |i: usize| {
        h.clock.advance(3_000);
        link(&h, &to(&files[i]))
    };
    assert_eq!(refusal(&ask(0)).0, "confirmation-declined");
    assert_eq!(refusal(&ask(1)).0, "confirmation-declined"); // not answered in time counts
    opened(&ask(2)); // confirmed: the count starts again
    assert_eq!(refusal(&ask(3)).0, "confirmation-declined");
    h.clock.advance(10 * 60_000); // that cancel falls out of the ten minutes
    assert_eq!(refusal(&ask(4)).0, "confirmation-declined");
    assert_eq!(refusal(&ask(5)).0, "confirmation-declined");
    assert!(!h.sup.links_stopped());
    let (code, message) = refusal(&ask(6));
    assert_eq!(code, "confirmation-declined");
    assert!(
        message.ends_with("links are off until `devtab integrate on url`"),
        "{message}"
    );
    assert!(h.sup.links_stopped());
    // Off now, for every link, a project's file too, and after a restart (it is recorded).
    let (code, message) = refusal(&ask(7));
    assert_eq!(code, "off");
    assert!(message.contains("after three cancels"), "{message}");
    let record = std::fs::read_to_string(h.sup.layout.integration()).unwrap();
    assert!(record.contains("\"url_stopped\": true"), "{record}");
    assert_eq!(confirmer.shown().len(), 7);
    let status = match h.admin_no_tty(AdminRequest::IntegrateStatus, None) {
        AdminResponse::Ok { result } => result,
        other => panic!("{other:?}"),
    };
    assert_eq!(status["url"]["stopped"], json!(true));
    let journal = h.journal().join("\n");
    assert!(
        journal.contains("\"method\":\"stop\"") && journal.contains("three cancels"),
        "{journal}"
    );
}

/// §4.2 rows 7, 8, 10: nothing in a link names an action, a profile, a mode or anything but a file and a place;
/// hostile links are refused before anything is looked at, and nothing runs.
#[test]
fn hostile_links_are_refused_and_run_nothing() {
    let (h, confirmer) = harness(
        "link-hostile",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES); 4],
    );
    let file = h.root.join("hostile.md");
    std::fs::write(&file, "x\n").unwrap();
    let path = file.canonicalize().unwrap();
    let p = path.to_str().unwrap().trim_start_matches('/');
    let marker = h.home().join("pwned");
    for bad in [
        format!("devtab://file/{p}?command=open"),
        format!("devtab://file/{p}?line=1&run=touch"),
        format!("devtab://file/{p}?mode=edit"),
        format!("devtab://file/{p}?profile=Default"),
        format!("devtab://file/{p}#line=1"),
        format!("devtab://file/{p}?line=0"),
        format!("devtab://file/{p}%00.txt"),
        format!("devtab://file/{p}/../../../etc/passwd"),
        format!("devtab://file/{p}\";touch {}\"", marker.display()),
        format!("devtab://file/$(touch%20{})", marker.display()),
        format!("devtab://clone/{p}"),
        format!("devtab://install?url=https://example.invalid/{p}"),
        format!("devtab://ssh-remote+x/{p}"),
        format!("devtab://file/{p}\n"),
        format!("devtab://file/{p}%E2%80%AE"),
        format!("file:///{p}"),
        "--help".to_owned(),
        format!("devtab://file/{}", "a".repeat(4000)),
        String::new(),
    ] {
        let (code, _) = refusal(&link(&h, &bad));
        assert!(
            code == "invalid-params" || code == "not-found",
            "{bad:?}: {code}"
        );
    }
    assert!(!marker.exists(), "nothing ran");
    assert!(confirmer.shown().is_empty());
    assert!(files(&h).is_empty());
    assert!(h.browser.launches().is_empty(), "no browser was started");
    assert!(
        link_lines(&h)
            .iter()
            .all(|l| l.contains("\"why\":\"invalid\"") || l.contains("\"why\":\"missing\""))
    );
}

/// §4.2 row 12: a process that is not the helper is refused, for links as for files.
#[test]
fn a_peer_that_is_not_the_helper_is_refused_for_links_too() {
    let (h, _) = harness("link-peer", LinkOutside::Refuse, []);
    h.sup
        .set_open_helpers(vec![PathBuf::from("/nonexistent/devtab-open")]);
    let file = h.root.join("peer.md");
    std::fs::write(&file, "x\n").unwrap();
    let (code, _) = refusal(&link(&h, &to(&file.canonicalize().unwrap())));
    assert_eq!(code, "peer-not-allowed");
    // Both placed helpers are among the accepted ones.
    let accepted = h.sup.open_helpers();
    for item in [
        devtabd::sys::integration::OPEN_WITH_ITEM,
        devtabd::sys::integration::LINK_ITEM,
    ] {
        let placed = Path::new(devtabd::sys::integration::PLACE_IN_HOME).join(item);
        assert!(
            accepted
                .iter()
                .any(|p| p.ends_with(devtabd::sys::integration::helper_in(&placed))),
            "{item}: {accepted:?}"
        );
    }
}

#[test]
fn the_journal_says_what_decided_without_paths() {
    let (h, _) = harness(
        "link-journal",
        LinkOutside::Confirm,
        [Step::Answer(Outcome::YES)],
    );
    let in_project = h.root.join("journal.md");
    std::fs::write(&in_project, "x\n").unwrap();
    opened(&link(&h, &to(&in_project.canonicalize().unwrap())));
    let outside = note(&h, "notes/journal-outside.md", "x\n");
    opened(&link(&h, &to(&outside)));
    let secret = note(&h, ".ssh/config", "Host x\n");
    refusal(&link(&h, &to(&secret)));
    let lines = link_lines(&h);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].contains("\"confirmed\":\"project\""),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains("\"confirmed\":\"window\"") && lines[1].contains("\"file\":\"f_"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains("\"outcome\":\"not-found\"")
            && lines[2].contains("\"decided\":\"refused\""),
        "{}",
        lines[2]
    );
    let all = lines.join("\n");
    for word in [
        "journal.md",
        "journal-outside",
        ".ssh",
        &*h.home().to_string_lossy(),
    ] {
        assert!(!all.contains(word), "{word}: {all}");
    }
}
