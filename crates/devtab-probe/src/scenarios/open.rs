//! `open-file` (O1–O5): `devtab open <file>` → `open.requested` → `openFile.claim` → read, save, history,
//! restore, forget; a token claimed twice; a secret, a file that runs by itself, not UTF-8, binary; a project's file.
//! `link` (O5): `devtab-open --url -- devtab://file/…` to a project's file and outside the projects; three cancels.

use crate::scenario::{Cx, Expect, Flow, Kind, Meta, OrFail, Pacer, Scenario};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// Tells the companion this page has the focus (so `open.requested` comes here).
pub(crate) fn focus(cx: &mut Cx) -> Flow<()> {
    cx.ok(
        "page.activity",
        json!({"visible": true, "focusedAt": now_ms()}),
    )?;
    Ok(())
}

/// The token of the next `open.requested` on the scenario's port.
pub(crate) fn next_token(cx: &mut Cx) -> Flow<Option<String>> {
    let event = cx
        .port()?
        .wait_event("open.requested", Duration::from_secs(10));
    let token = event.and_then(|r| match r.frame {
        devtab_companion_api::envelope::ServerFrame::Event { data, .. } => {
            data["token"].as_str().map(str::to_owned)
        }
        _ => None,
    });
    cx.check(
        "open.requested came to the focused page",
        token.is_some(),
        token
            .as_deref()
            .map(crate::redact::short_token)
            .unwrap_or_default(),
    );
    Ok(token)
}

/// The rate of openings (`limits.opensPerTenSeconds`).
fn pacer(cx: &mut Cx) -> Flow<Pacer> {
    let per = usize::try_from(cx.limit("opensPerTenSeconds")?).unwrap_or(5);
    Ok(Pacer::new(per, Duration::from_secs(10)))
}

/// `devtab open <args>` as the person would, then the claimed opening.
fn open_and_claim(cx: &mut Cx, pace: &mut Pacer, args: &[&str], cwd: &Path) -> Flow<Option<Value>> {
    pace.wait();
    let mut full = vec!["open"];
    full.extend_from_slice(args);
    let out = cx.person(&full, cwd, None)?;
    if cx.target.is_isolated() && out.code != 0 {
        cx.check(
            format!("devtab {} opens", full.join(" ")),
            false,
            out.text().trim(),
        );
        return Ok(None);
    }
    let Some(token) = next_token(cx)? else {
        return Ok(None);
    };
    Ok(Some(cx.ok("openFile.claim", json!({"token": token}))?))
}

pub struct OpenFile;

impl Scenario for OpenFile {
    fn meta(&self) -> Meta {
        Meta::new(
            "open-file",
            Some("O1–O5"),
            Kind::Auto,
            "devtab open → open.requested → claim → read → save → history → restore → forget; a token twice; a secret, a file that runs, not UTF-8, binary",
        )
        .methods(&["page.activity", "openFile.pending", "openFile.claim", "openFile.read", "openFile.save", "openFile.history", "openFile.historyContent", "openFile.restore", "openFile.list", "openFile.forget"])
        .tags(&["open"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let notes = cx.folder("notes")?;
        std::fs::write(notes.join("todo.md"), "- one\r\n").or_fail()?;
        focus(cx)?;
        let mut pace = pacer(cx)?;
        pace.wait();
        let out = cx.person(
            &["open", "todo.md", "--line", "2"],
            &notes,
            Some("devtab files forget <the file>".to_owned()),
        )?;
        if cx.target.is_isolated() {
            cx.ensure(
                "devtab open says where the file went",
                out.code == 0,
                out.text().trim(),
            )?;
        }
        let Some(token) = next_token(cx)? else {
            return cx.fail("no open.requested");
        };
        let pending = cx.ok("openFile.pending", json!({}))?;
        cx.check(
            "openFile.pending lists the token",
            pending["tokens"].to_string().contains(&token),
            "",
        );
        let claimed = cx.ok("openFile.claim", json!({"token": token}))?;
        cx.check(
            "the claim is the file, editable, at line 2",
            claimed["kind"] == "file" && claimed["mode"] == "edit" && claimed["line"] == 1,
            format!(
                "kind {}, mode {}, line {}",
                claimed["kind"], claimed["mode"], claimed["line"]
            ),
        );
        cx.check(
            "displayPath does not show the home folder",
            claimed["displayPath"]
                .as_str()
                .is_some_and(|d| !d.contains(&*cx.target.home.to_string_lossy())),
            "",
        );
        cx.err("openFile.claim", json!({"token": token}), "not-found")?;
        let file = claimed["file"].clone();
        let read = cx.ok("openFile.read", json!({"file": file}))?;
        cx.check(
            "the text has \\n line ends",
            read["text"] == "- one\n" && read["lineEnding"] == "crlf",
            format!("lineEnding {}", read["lineEnding"]),
        );
        let saved = cx.ok(
            "openFile.save",
            json!({"file": file, "baseHash": read["hash"], "text": "- one\n- two\n"}),
        )?;
        let disk = std::fs::read(notes.join("todo.md")).or_fail()?;
        cx.check(
            "the save keeps CRLF",
            disk == b"- one\r\n- two\r\n",
            String::from_utf8_lossy(&disk).escape_debug(),
        );
        let history = cx.ok("openFile.history", json!({"file": file}))?;
        let first = history["points"]
            .as_array()
            .and_then(|p| p.last())
            .cloned()
            .unwrap_or(Value::Null);
        cx.check(
            "openFile.history has the copy before the save",
            first["point"].is_string(),
            format!("{}", history["points"]),
        );
        if first["point"].is_string() {
            let content = cx.ok(
                "openFile.historyContent",
                json!({"file": file, "point": first["point"]}),
            )?;
            cx.check(
                "the copy is the text before the save",
                content["text"] == "- one\n",
                "",
            );
            std::thread::sleep(Duration::from_millis(600));
            cx.ok(
                "openFile.restore",
                json!({"file": file, "point": first["point"], "currentHash": saved["hash"]}),
            )?;
            let disk = std::fs::read(notes.join("todo.md")).or_fail()?;
            cx.check(
                "the restore wrote the copy back",
                disk == b"- one\r\n",
                String::from_utf8_lossy(&disk).escape_debug(),
            );
        }
        let list = cx.ok("openFile.list", json!({}))?;
        cx.check(
            "openFile.list has the file",
            list.to_string().contains(file.as_str().unwrap_or("?")),
            "",
        );
        cx.ok("openFile.forget", json!({"file": file}))?;
        cx.err("openFile.read", json!({"file": file}), "not-found")?;
        cx.err(
            "openFile.claim",
            json!({"token": "0".repeat(32)}),
            "not-found",
        )?;
        let token_ms = cx.limit("openTokenMs")?;
        cx.note(format!(
            "an expired token is not waited for: limits.openTokenMs is {} s",
            token_ms / 1000
        ));

        // Marks and modes.
        std::fs::write(notes.join(".env"), "TOKEN=dummy\n").or_fail()?;
        if let Some(c) = open_and_claim(cx, &mut pace, &[".env"], &notes)? {
            cx.check(
                "a secret opens read-only, reason secret",
                c["mode"] == "read" && c["reason"] == "secret",
                format!("{} {}", c["mode"], c["reason"]),
            );
        }
        std::fs::write(notes.join("latin1.txt"), b"caf\xe9\n").or_fail()?;
        if let Some(c) = open_and_claim(cx, &mut pace, &["latin1.txt"], &notes)? {
            cx.check(
                "not UTF-8 opens read-only, reason not-utf8",
                c["mode"] == "read" && c["reason"] == "not-utf8",
                format!("{} {}", c["mode"], c["reason"]),
            );
        }
        if let Some(c) = open_and_claim(cx, &mut pace, &["todo.md", "--read-only"], &notes)? {
            cx.check(
                "--read-only opens read-only, reason requested",
                c["mode"] == "read" && c["reason"] == "requested",
                format!("{} {}", c["mode"], c["reason"]),
            );
        }
        if cx.target.is_isolated() {
            // A file that runs by itself: only the isolated home's own (the person's are never opened).
            let zshrc = cx.target.home.join(".zshrc");
            std::fs::write(&zshrc, "export PROBE=1\n").or_fail()?;
            if let Some(c) = open_and_claim(cx, &mut pace, &[&zshrc.to_string_lossy()], &notes)? {
                cx.check(
                    "~/.zshrc is marked as a file that runs",
                    c["executes"] == true,
                    format!("mode {}, executes {}", c["mode"], c["executes"]),
                );
            }
            std::fs::write(notes.join("image.bin"), b"BIN\x00\x01").or_fail()?;
            pace.wait();
            let out = cx.devtab(&["open", "image.bin"], &notes);
            cx.check(
                "a binary file is not opened (exit 1)",
                out.code == 1,
                out.text().trim(),
            );
        }

        // A file of an added project opens as the project's file.
        let repo = cx.repo("inside")?;
        repo.write("src/main.rs", "fn main() {}\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        cx.add(&repo, false)?;
        if let Some(c) = open_and_claim(cx, &mut pace, &["src/main.rs"], &repo.root)? {
            cx.check(
                "a project's file is kind project",
                c["kind"] == "project" && c["path"] == "src/main.rs",
                format!("kind {}, path {}", c["kind"], c["path"]),
            );
        }
        Ok(())
    }
}

pub struct Link;

impl Scenario for Link {
    fn meta(&self) -> Meta {
        Meta::new(
            "link",
            Some("O5"),
            Kind::Auto,
            "devtab-open --url with a path inside a project and outside it; three cancels in a row turn links off",
        )
        .methods(&["page.activity", "openFile.claim"])
        .tags(&["open"])
        .changes()
    }

    fn run(&self, cx: &mut Cx) -> Flow<()> {
        if !cx.target.is_isolated() {
            return cx.skip("links need `devtab integrate on url` and the companion's window; run it isolated, or N3 (link-in-browser) for the real system");
        }
        let repo = cx.repo("site")?;
        repo.write("index.html", "<p>hi</p>\n").or_fail()?;
        repo.commit_all("First").or_fail()?;
        cx.add(&repo, false)?;
        focus(cx)?;
        let mut pace = pacer(cx)?;
        pace.wait();
        let link = devtab_companion_api::open::link_of(
            &repo.root.join("index.html").to_string_lossy(),
            Some(1),
            None,
        );
        let out = cx.helper(&["--url", "--", &link]);
        cx.check(
            "a link to a project's file is handed over",
            out.code == 0,
            out.text().trim(),
        );
        if let Some(token) = next_token(cx)? {
            let ex = cx.call("openFile.claim", json!({"token": token}))?;
            cx.judge(&ex, &Expect::Result);
            if let Some(c) = ex.result() {
                cx.check(
                    "it opens as the project's file",
                    c["kind"] == "project" && c["path"] == "index.html",
                    format!("{c}"),
                );
            }
        }
        // Outside the projects (`--outside confirm` in the isolated home): the companion's window asks; the stand-in
        // cancels. Three times, then links are off until `devtab integrate on url`.
        let notes = cx.folder("outside")?;
        std::fs::write(notes.join("todo.md"), "- one\n").or_fail()?;
        let outside = devtab_companion_api::open::link_of(
            &notes.join("todo.md").to_string_lossy(),
            None,
            None,
        );
        for i in 1..=3 {
            pace.wait();
            let out = cx.helper(&["--url", "--", &outside]);
            cx.check(
                format!("outside the projects, cancelled in the window ({i})"),
                out.code != 0,
                out.text().trim(),
            );
        }
        pace.wait();
        let out = cx.helper(&["--url", "--", &outside]);
        cx.check(
            "after three cancels links are off",
            out.text().contains("three cancels"),
            out.text().trim(),
        );
        let key = cx.target.home.join(".ssh/id_rsa");
        std::fs::create_dir_all(key.parent().or_fail()?).or_fail()?;
        std::fs::write(&key, "KEY\n").or_fail()?;
        pace.wait();
        let out = cx.helper(&[
            "--url",
            "--",
            &devtab_companion_api::open::link_of(&key.to_string_lossy(), None, None),
        ]);
        cx.check(
            "a link to a secret place is refused",
            out.code != 0,
            out.text().trim(),
        );
        let out = cx.helper(&["--url", "--", "devtab://file/x.md?command=rm"]);
        cx.check(
            "a link asking for more is refused by the helper (exit 2)",
            out.code == 2,
            out.text().trim(),
        );
        Ok(())
    }
}
