//! `read-write`: reading and writing a writable project's files as the page does, and every refusal on the way.

use crate::fixture::set_read_only;
use crate::scenario::{Cx, Flow, Kind, Meta, OrFail, Scenario};
use serde_json::{Value, json};
use std::time::Duration;

pub struct ReadWrite;

/// Between two saves of one file (`limits.minSaveIntervalMs`), and below `limits.writesPerSecond`.
fn pause() {
    std::thread::sleep(Duration::from_millis(600));
}

impl Scenario for ReadWrite {
    fn meta(&self) -> Meta {
        Meta::new(
            "read-write",
            None,
            Kind::Auto,
            "a writable throwaway project: read, save, a version conflict, a file above the limit, not UTF-8, a read-only file, secrets, create, rename",
        )
        .methods(&["file.read", "file.save", "file.create", "folder.create", "file.rename", "tree.list"])
        .needs(&["server"])
        .tags(&["files"])
        .changes()
    }

    #[allow(clippy::too_many_lines)] // a scenario's steps, in their order
    fn run(&self, cx: &mut Cx) -> Flow<()> {
        let max_text = cx.limit("maxTextBytes")?;
        let repo = cx.repo("app")?;
        repo.write("a.txt", "one\ntwo\n").or_fail()?;
        repo.write("crlf.txt", "first\r\nsecond\r\n").or_fail()?;
        repo.write("latin1.txt", b"caf\xe9\n").or_fail()?;
        repo.write("image.bin", b"BIN\x00\x01\x02binary\x00")
            .or_fail()?;
        repo.write("ro.txt", "read-only on disk\n").or_fail()?;
        repo.write(".env", "TOKEN=dummy-value-for-a-probe\n")
            .or_fail()?;
        repo.write(".gitignore", ".env\nbig.txt\n").or_fail()?;
        repo.commit_all("Files of the probe").or_fail()?;
        let size = usize::try_from(max_text).unwrap_or(5 << 20) + 1;
        repo.write("big.txt", "x".repeat(size)).or_fail()?;
        set_read_only(&repo.root.join("ro.txt")).or_fail()?;
        let p = cx.add(&repo, true)?;
        let state = cx.ok("project.state", json!({"project": p}))?;
        cx.check(
            "the project is writable (mine)",
            state["class"] == "mine",
            format!("class {}", state["class"]),
        );

        // Read, save, read back.
        let read = cx.ok("file.read", json!({"project": p, "path": "a.txt"}))?;
        let hash = read["hash"].clone();
        let saved = cx.ok(
            "file.save",
            json!({"project": p, "path": "a.txt", "baseHash": hash, "text": "one\ntwo\nthree\n", "reason": "explicit"}),
        )?;
        let disk = repo.read("a.txt").or_fail()?;
        cx.check(
            "the file on disk is the saved text",
            disk == b"one\ntwo\nthree\n",
            String::from_utf8_lossy(&disk).escape_debug(),
        );
        pause();
        // The old version: conflict, and nothing written.
        if let Some(e) = cx.err(
            "file.save",
            json!({"project": p, "path": "a.txt", "baseHash": hash, "text": "lost\n"}),
            "conflict",
        )? {
            let current = e
                .data
                .as_ref()
                .map_or(Value::Null, |d| d["currentHash"].clone());
            cx.check(
                "conflict names the version on disk now",
                current == saved["hash"],
                format!("{current} / {}", saved["hash"]),
            );
        }
        let disk = repo.read("a.txt").or_fail()?;
        cx.check(
            "nothing was written on conflict",
            disk == b"one\ntwo\nthree\n",
            "",
        );
        pause();
        // The file changed on disk behind the page's back.
        repo.write("a.txt", "changed in a terminal\n").or_fail()?;
        cx.err(
            "file.save",
            json!({"project": p, "path": "a.txt", "baseHash": saved["hash"], "text": "from the page\n"}),
            "conflict",
        )?;

        // CRLF kept.
        let read = cx.ok("file.read", json!({"project": p, "path": "crlf.txt"}))?;
        cx.check(
            "crlf.txt reads with lineEnding crlf",
            read["lineEnding"] == "crlf",
            format!("{}", read["lineEnding"]),
        );
        cx.ok(
            "file.save",
            json!({"project": p, "path": "crlf.txt", "baseHash": read["hash"], "text": "x\ny\n"}),
        )?;
        let disk = repo.read("crlf.txt").or_fail()?;
        cx.check(
            "a save keeps CRLF",
            disk == b"x\r\ny\r\n",
            String::from_utf8_lossy(&disk).escape_debug(),
        );

        // Not UTF-8: windows-1252, written back in it; what it cannot hold is refused.
        let read = cx.ok("file.read", json!({"project": p, "path": "latin1.txt"}))?;
        cx.check(
            "latin1.txt reads as windows-1252",
            read["encoding"] == "windows-1252",
            format!("{}", read["encoding"]),
        );
        cx.check("…and its text is café", read["text"] == "caf\u{e9}\n", "");
        let saved = cx.ok("file.save", json!({"project": p, "path": "latin1.txt", "baseHash": read["hash"], "text": "na\u{ef}ve\n"}))?;
        let disk = repo.read("latin1.txt").or_fail()?;
        cx.check(
            "the save is in windows-1252",
            disk == b"na\xefve\n",
            format!("{disk:?}"),
        );
        let again = cx.ok("file.read", json!({"project": p, "path": "latin1.txt"}))?;
        cx.check(
            "the hash file.save returned is the version file.read gives afterwards",
            again["hash"] == saved["hash"],
            format!(
                "save {} / read {}; the file reads as {} now ({})",
                saved["hash"],
                again["hash"],
                again["encoding"],
                crate::redact::digest(again["text"].as_str().unwrap_or_default())
            ),
        );
        pause();
        cx.err(
            "file.save",
            json!({"project": p, "path": "latin1.txt", "baseHash": again["hash"], "text": "\u{4e2d}\n"}),
            "not-encodable",
        )?;

        // Refused reads.
        if let Some(e) = cx.err(
            "file.read",
            json!({"project": p, "path": "big.txt"}),
            "too-large",
        )? {
            cx.check(
                "too-large names the limit",
                e.data
                    .as_ref()
                    .is_some_and(|d| d["limit"] == json!(max_text)),
                format!("{:?}", e.data),
            );
        }
        cx.err(
            "file.read",
            json!({"project": p, "path": "image.bin"}),
            "binary",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": ".git/config"}),
            "protected-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "../outside.txt"}),
            "invalid-path",
        )?;
        cx.err(
            "file.read",
            json!({"project": p, "path": "missing.txt"}),
            "not-found",
        )?;

        // A file read-only on disk.
        let read = cx.ok("file.read", json!({"project": p, "path": "ro.txt"}))?;
        if let Some(e) = cx.err(
            "file.save",
            json!({"project": p, "path": "ro.txt", "baseHash": read["hash"], "text": "no\n"}),
            "protected-path",
        )? {
            cx.check(
                "…with rule read-only-file",
                e.data
                    .as_ref()
                    .is_some_and(|d| d["rule"] == "read-only-file"),
                format!("{:?}", e.data),
            );
        }

        // Secrets: readable, flagged, never written.
        let read = cx.ok("file.read", json!({"project": p, "path": ".env"}))?;
        cx.check(
            ".env reads flagged as a secret",
            read["secret"] == true,
            format!("secret {}", read["secret"]),
        );
        cx.err(
            "file.save",
            json!({"project": p, "path": ".env", "baseHash": read["hash"], "text": "X=1\n"}),
            "secret-file",
        )?;
        cx.err(
            "file.create",
            json!({"project": p, "path": "keys/id_rsa", "text": "k\n"}),
            "secret-file",
        )?;

        // Create, folders, rename; never over an existing entry.
        pause();
        cx.ok(
            "file.create",
            json!({"project": p, "path": "notes/new.md", "text": "new\n"}),
        )?;
        cx.check(
            "the new file is on disk",
            repo.read("notes/new.md").ok().as_deref() == Some(b"new\n".as_slice()),
            "",
        );
        cx.err(
            "file.create",
            json!({"project": p, "path": "notes/new.md", "text": "again\n"}),
            "exists",
        )?;
        pause();
        cx.ok(
            "folder.create",
            json!({"project": p, "path": "empty/inner"}),
        )?;
        cx.check(
            "the folder is on disk",
            repo.root.join("empty/inner").is_dir(),
            "",
        );
        pause();
        cx.ok(
            "file.rename",
            json!({"project": p, "from": "notes/new.md", "to": "notes/renamed.md"}),
        )?;
        cx.check(
            "the file is renamed on disk",
            repo.root.join("notes/renamed.md").is_file()
                && !repo.root.join("notes/new.md").exists(),
            "",
        );
        cx.err(
            "file.rename",
            json!({"project": p, "from": "notes/renamed.md", "to": "a.txt"}),
            "exists",
        )?;
        cx.err(
            "file.rename",
            json!({"project": p, "from": "notes/renamed.md", "to": ".git/x"}),
            "protected-path",
        )?;
        cx.err(
            "file.create",
            json!({"project": p, "path": "bad name.", "text": ""}),
            "invalid-path",
        )?;

        // The tree: .git never listed.
        let tree = cx.ok("tree.list", json!({"project": p, "path": ""}))?;
        let names: Vec<&str> = tree["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["name"].as_str())
            .collect();
        cx.check(
            "tree.list leaves .git out",
            !names.contains(&".git") && names.contains(&"a.txt"),
            names.join(", "),
        );

        // Deleting: no Trash in this version.
        if !cx.offers("file.delete")? {
            cx.err(
                "file.delete",
                json!({"project": p, "path": "a.txt"}),
                "trash-unavailable",
            )?;
            cx.check(
                "the file is still there",
                repo.root.join("a.txt").is_file(),
                "",
            );
        }
        Ok(())
    }
}
