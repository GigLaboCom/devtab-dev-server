//! `history`: the history of a project and of a file — the companion's copies, the server's, commits — their
//! content, restoring and undoing a restore, a file that is gone, and a gap while the project was removed.

use crate::port::PATIENCE;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct History;

fn points(v: &Value) -> Vec<Value> {
    v["points"].as_array().cloned().unwrap_or_default()
}

fn labels(v: &Value) -> String {
    points(v)
        .iter()
        .map(|p| format!("{} ({})", p["label"].as_str().unwrap_or("?"), p["source"]))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Polls `history.file` until a point labelled `label` shows (the server sees changes on disk a moment later).
fn wait_for_point(cx: &mut Cx, project: &str, path: &str, label: &str) -> Flow<Option<Value>> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let opts = crate::port::CallOpts::default();
        let ex = cx.exchange(
            "history.file",
            json!({"project": project, "path": path}),
            opts,
        )?;
        if let Some(v) = ex.result()
            && let Some(p) = points(v).into_iter().find(|p| p["label"] == label)
        {
            cx.record_exchange(
                &ex,
                crate::scenario::StepStatus::Info,
                Some(format!("waited for “{label}”")),
            );
            return Ok(Some(p));
        }
        if Instant::now() > deadline {
            cx.record_exchange(
                &ex,
                crate::scenario::StepStatus::Info,
                Some(format!("no “{label}” within {} s", PATIENCE.as_secs())),
            );
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

impl Scenario for History {
    fn meta(&self) -> Meta {
        Meta::new(
            "history",
            None,
            Kind::Auto,
            "history of a project and a file, their content, restore and undoing it, a file that is gone, a gap while the project was removed",
        )
        .methods(&["history.file", "history.project", "history.content", "history.restore", "file.save", "project.remove"])
        .needs(&["server"])
        .tags(&["history"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let repo = cx.repo("notes")?;
        repo.write("f.txt", "version 1\n").or_fail()?;
        repo.write("gone.txt", "will be deleted\n").or_fail()?;
        repo.write("other.txt", "another file\n").or_fail()?;
        repo.write("untouched.txt", "never read, never written\n")
            .or_fail()?;
        repo.commit_all("First").or_fail()?;
        let p = cx.add(&repo, true)?;
        cx.ok("events.subscribe", json!({"project": p}))?;

        // A save from the page: the companion keeps "Before save".
        let read = cx.ok("file.read", json!({"project": p, "path": "f.txt"}))?;
        cx.ok(
            "file.save",
            json!({"project": p, "path": "f.txt", "baseHash": read["hash"], "text": "version 2\n"}),
        )?;
        let file = cx.ok("history.file", json!({"project": p, "path": "f.txt"}))?;
        let before = points(&file)
            .into_iter()
            .find(|p| p["label"] == "Before save");
        cx.check(
            "history.file has the companion's “Before save”",
            before.is_some(),
            labels(&file),
        );
        cx.check(
            "…and the commit that made the file",
            points(&file).iter().any(|p| p["source"] == "commit"),
            labels(&file),
        );
        if let Some(b) = &before {
            let content = cx.ok(
                "history.content",
                json!({"project": p, "point": b["point"]}),
            )?;
            cx.check(
                "“Before save” keeps version 1",
                content["text"] == "version 1\n",
                "",
            );
        }

        // A change on disk, not from the page.
        repo.write("f.txt", "version 3 from a terminal\n")
            .or_fail()?;
        let external = wait_for_point(cx, &p, "f.txt", "External change")?;
        cx.check(
            "a change on disk becomes “External change”",
            external.is_some(),
            "",
        );

        // Restore version 1, then undo the restore.
        if let Some(b) = &before {
            let read = cx.ok("file.read", json!({"project": p, "path": "f.txt"}))?;
            cx.err(
                "history.restore",
                json!({"project": p, "path": "f.txt", "point": b["point"], "currentHash": "0".repeat(64)}),
                "conflict",
            )?;
            let restored = cx.ok(
                "history.restore",
                json!({"project": p, "path": "f.txt", "point": b["point"], "currentHash": read["hash"]}),
            )?;
            cx.check(
                "the file is version 1 again",
                repo.read("f.txt").or_fail()? == b"version 1\n",
                "",
            );
            std::thread::sleep(Duration::from_millis(600));
            if let Some(undo) = restored["before"].as_str() {
                cx.ok(
                    "history.restore",
                    json!({"project": p, "path": "f.txt", "point": undo, "currentHash": restored["hash"]}),
                )?;
                cx.check(
                    "restoring “Before restore” undoes it",
                    repo.read("f.txt").or_fail()? == b"version 3 from a terminal\n",
                    "",
                );
            } else {
                cx.check(
                    "the restore names its “Before restore”",
                    false,
                    format!("{restored}"),
                );
            }
        }

        // A file that is gone. It is listed in `deleted` once it has a point in the feed — here the companion's
        // "Before save" of a save from the page. A committed file nothing ever touched has none: the server keeps
        // no history of files it never held, and commits are not points of the project's feed.
        let read = cx.ok("file.read", json!({"project": p, "path": "gone.txt"}))?;
        cx.ok(
            "file.save",
            json!({"project": p, "path": "gone.txt", "baseHash": read["hash"], "text": "saved, then deleted\n"}),
        )?;
        repo.remove("gone.txt").or_fail()?;
        repo.remove("untouched.txt").or_fail()?;
        let deadline = Instant::now() + PATIENCE;
        let listed = loop {
            let ex = cx.exchange(
                "history.project",
                json!({"project": p}),
                crate::port::CallOpts::default(),
            )?;
            let deleted = ex
                .result()
                .map(|v| v["deleted"].to_string())
                .unwrap_or_default();
            if deleted.contains("gone.txt") || Instant::now() >= deadline {
                cx.record_exchange(&ex, crate::scenario::StepStatus::Info, None);
                break deleted;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        cx.check(
            "history.project lists a gone file that has a point in the feed",
            listed.contains("gone.txt"),
            "",
        );
        cx.note(format!(
            "a committed file nothing touched, deleted on disk: {} in history.project.deleted",
            if listed.contains("untouched.txt") {
                "listed"
            } else {
                "not listed (it has no point in the feed)"
            }
        ));
        let gone_file = cx.ok("history.file", json!({"project": p, "path": "gone.txt"}))?;
        cx.check(
            "history.file of a gone file has its commits",
            points(&gone_file).iter().any(|p| p["source"] == "commit"),
            labels(&gone_file),
        );
        if let Some(b) = &before {
            // A point of another file is not served for this one.
            let other = cx.ok("file.read", json!({"project": p, "path": "other.txt"}))?;
            cx.err(
                "history.restore",
                json!({"project": p, "path": "other.txt", "point": b["point"], "currentHash": other["hash"]}),
                "not-found",
            )?;
        }
        let page = cx.ok("history.project", json!({"project": p, "limit": 1}))?;
        cx.check(
            "a page of one point has a cursor to the next",
            points(&page).len() == 1 && page["next"].is_string(),
            format!("next {}", page["next"]),
        );

        // A gap: the project removed, the file changed meanwhile, the project added again.
        cx.ok("project.remove", json!({"project": p}))?;
        repo.write("f.txt", "changed while the project was removed\n")
            .or_fail()?;
        let p = cx.add(&repo, true)?;
        cx.ok("events.subscribe", json!({"project": p}))?;
        let away = wait_for_point(cx, &p, "f.txt", "Changed while away")?;
        cx.check(
            "the change while away is a point “Changed while away”",
            away.is_some(),
            "",
        );
        let file = cx.ok("history.file", json!({"project": p, "path": "f.txt"}))?;
        cx.check(
            "history.file names the gap",
            file["gaps"].as_array().is_some_and(|g| !g.is_empty()),
            format!("gaps {}", file["gaps"]),
        );
        let state = cx.ok("project.state", json!({"project": p}))?;
        cx.note(format!(
            "project.state.historyGaps {}",
            state["historyGaps"]
        ));
        let gap_event = cx.port()?.wait_event("history.gap", Duration::from_secs(5));
        cx.note(format!(
            "the event history.gap {}",
            if gap_event.is_some() {
                "came"
            } else {
                "did not come to this connection (it subscribed after the reconciliation)"
            }
        ));
        // Purging asks the person; this version has no window: the command to run instead.
        if let Some(e) = cx.err(
            "history.requestPurge",
            json!({"project": p}),
            "confirmation-unavailable",
        )? {
            cx.note(format!(
                "the command the page is given: {}",
                e.data.map_or(Value::Null, |d| d["command"].clone())
            ));
        }
        Ok(())
    }
}
