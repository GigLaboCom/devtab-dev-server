//! The method table and the generated contract: JSON schemas of every method, event, frame and error, and the
//! API reference (`docs/api.md`). `cargo run -p devtab-companion-api --bin schema` writes them;
//! `-- --check` fails when the committed files differ.

use crate::envelope::{ClientFrame, ServerFrame};
use crate::errors::ErrorCode;
use crate::events::EVENTS;
use crate::limits::Limits;
use crate::methods::{
    CompanionState, DiffParams, DiffSides, Empty, FileText, FindParams, FoundFile, GitHunks,
    GitIdentity, GitStatus, HistoryContent, HistoryFile, HistoryProject, HistoryProjectParams,
    NoParams, PathParams, PointParams, ProjectParams, ProjectStateResult, ProjectSummary,
    SearchDone, SearchFile, SearchParams, TreeList,
};
use schemars::{Schema, schema_for};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Who may call a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Not about one project.
    Companion,
    /// Any added project (view or mine).
    AnyProject,
}

/// One method of the API.
pub struct MethodInfo {
    pub name: &'static str,
    pub scope: Scope,
    pub summary: &'static str,
    pub params: fn() -> Schema,
    pub result: fn() -> Schema,
    /// The schema of `stream` frames, for streaming methods.
    pub stream: Option<fn() -> Schema>,
}

/// Every method this companion offers, in the order of the reference.
pub const METHODS: &[MethodInfo] = &[
    MethodInfo {
        name: "companion.state",
        scope: Scope::Companion,
        summary: "The companion's state: versions, server state, problems.",
        params: || schema_for!(NoParams),
        result: || schema_for!(CompanionState),
        stream: None,
    },
    MethodInfo {
        name: "projects.list",
        scope: Scope::Companion,
        summary: "The added projects with their class, branch and state.",
        params: || schema_for!(NoParams),
        result: || schema_for!(Vec<ProjectSummary>),
        stream: None,
    },
    MethodInfo {
        name: "project.state",
        scope: Scope::AnyProject,
        summary: "One project: class, branch, upstream, hooks.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(ProjectStateResult),
        stream: None,
    },
    MethodInfo {
        name: "events.subscribe",
        scope: Scope::AnyProject,
        summary: "Start sending this connection the project's events.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "events.unsubscribe",
        scope: Scope::AnyProject,
        summary: "Stop sending this connection the project's events.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "tree.list",
        scope: Scope::AnyProject,
        summary: "The entries of one folder (.git left out, symlinks out of the project shown as leaves).",
        params: || schema_for!(PathParams),
        result: || schema_for!(TreeList),
        stream: None,
    },
    MethodInfo {
        name: "file.read",
        scope: Scope::AnyProject,
        summary: "The text of a file (secrets too, flagged); binary and too large files are refused.",
        params: || schema_for!(PathParams),
        result: || schema_for!(FileText),
        stream: None,
    },
    MethodInfo {
        name: "files.find",
        scope: Scope::AnyProject,
        summary: "Files whose path matches a fuzzy query.",
        params: || schema_for!(FindParams),
        result: || schema_for!(Vec<FoundFile>),
        stream: None,
    },
    MethodInfo {
        name: "search.start",
        scope: Scope::AnyProject,
        summary: "Text search in the project, streamed per file; cancellable.",
        params: || schema_for!(SearchParams),
        result: || schema_for!(SearchDone),
        stream: Some(|| schema_for!(SearchFile)),
    },
    MethodInfo {
        name: "git.status",
        scope: Scope::AnyProject,
        summary: "Changed and unversioned files, grouped as in a commit window.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(GitStatus),
        stream: None,
    },
    MethodInfo {
        name: "git.identity",
        scope: Scope::AnyProject,
        summary: "git's user name and email and whether commits are signed.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(GitIdentity),
        stream: None,
    },
    MethodInfo {
        name: "diff.sides",
        scope: Scope::AnyProject,
        summary: "Both sides of a file's diff: HEAD, the index, a commit or a history point against the disk.",
        params: || schema_for!(DiffParams),
        result: || schema_for!(DiffSides),
        stream: None,
    },
    MethodInfo {
        name: "git.hunks",
        scope: Scope::AnyProject,
        summary: "The hunks of a file, HEAD against the disk.",
        params: || schema_for!(PathParams),
        result: || schema_for!(GitHunks),
        stream: None,
    },
    MethodInfo {
        name: "history.file",
        scope: Scope::AnyProject,
        summary: "The history points of one regular file inside the project.",
        params: || schema_for!(PathParams),
        result: || schema_for!(HistoryFile),
        stream: None,
    },
    MethodInfo {
        name: "history.project",
        scope: Scope::AnyProject,
        summary: "The history points of the whole project, page by page.",
        params: || schema_for!(HistoryProjectParams),
        result: || schema_for!(HistoryProject),
        stream: None,
    },
    MethodInfo {
        name: "history.content",
        scope: Scope::AnyProject,
        summary: "The text of one history point.",
        params: || schema_for!(PointParams),
        result: || schema_for!(HistoryContent),
        stream: None,
    },
];

/// The names of every method, as `welcome.methods` lists them.
pub fn method_names() -> Vec<String> {
    METHODS.iter().map(|m| m.name.to_owned()).collect()
}

fn pretty(value: &Value) -> String {
    let mut s = serde_json::to_string_pretty(value).unwrap_or_default();
    s.push('\n');
    s
}

/// The contract's files, by path relative to `contract/companion-api-v1/` (vectors excepted: they come from a run
/// against the pinned server).
pub fn contract_files() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for m in METHODS {
        let mut doc = json!({
            "method": m.name,
            "summary": m.summary,
            "scope": match m.scope { Scope::Companion => "companion", Scope::AnyProject => "project" },
            "params": (m.params)(),
            "result": (m.result)(),
        });
        if let Some(stream) = m.stream {
            doc["stream"] = serde_json::to_value(stream()).unwrap_or_default();
        }
        files.insert(format!("methods/{}.schema.json", m.name), pretty(&doc));
    }
    let events: serde_json::Map<String, Value> = EVENTS
        .iter()
        .map(|e| {
            (
                e.name.to_owned(),
                json!({"summary": e.summary, "data": (e.schema)()}),
            )
        })
        .collect();
    files.insert("events.schema.json".into(), pretty(&Value::Object(events)));
    let errors: Vec<Value> = ErrorCode::ALL
        .iter()
        .map(|c| json!({"code": c.as_str(), "data": c.data_fields(), "since": c.since(), "description": c.description()}))
        .collect();
    files.insert("errors.json".into(), pretty(&json!({ "errors": errors })));
    files.insert("vectors/chunking.json".into(), pretty(&chunking_vector()));
    files.insert(
        "envelope.schema.json".into(),
        pretty(&json!({
            "client": schema_for!(ClientFrame),
            "server": schema_for!(ServerFrame),
        })),
    );
    files
}

/// A chunking example for the extension's reassembler: a message cut for a frame limit of 160 bytes (the real
/// limit is 900 KiB), with characters of 1–4 bytes and escapes across the cuts.
fn chunking_vector() -> Value {
    let message = serde_json::to_string(&crate::envelope::ServerFrame::Result {
        id: 7,
        result: json!({"text": "line \"one\"\n\u{e9}t\u{e9} \u{4e2d}\u{6587} \u{1f600} tab\there\n".repeat(6)}),
    })
    .unwrap_or_default();
    let frames: Vec<Value> = crate::chunk::split(&message, Some(7), 160)
        .iter()
        .map(|f| serde_json::from_str(f).unwrap_or_default())
        .collect();
    json!({"maxFrameBytes": 160, "message": message, "frames": frames})
}

/// The API reference, `docs/api.md`.
pub fn api_markdown() -> String {
    let limits = Limits::default();
    let mut s = String::new();
    s.push_str("<!-- Generated by `cargo run -p xtask -- gen-docs` from crates/devtab-companion-api; do not edit. -->\n\n");
    s.push_str("# Companion API, version 1\n\n");
    s.push_str(
        "The extension talks to the companion over Native Messaging: Chrome starts the relay `devtab-host`, which \
         forwards frames to the supervisor `devtabd`. Every frame is a JSON object, prefixed by its length as a \
         32-bit integer in native byte order. The JSON schemas are in `contract/companion-api-v1/`.\n\n",
    );
    s.push_str("## Frames\n\n");
    s.push_str("| Frame | Direction | Shape |\n|---|---|---|\n");
    for (frame, dir, shape) in [
        (
            "hello",
            "extension →",
            r#"`{"type":"hello","extension":"1.4.0","api":[1]}` — the first frame"#,
        ),
        (
            "welcome",
            "← companion",
            r#"`{"type":"welcome","companion","api","server","platform","methods":[…],"limits":{…}}`"#,
        ),
        (
            "call",
            "extension →",
            r#"`{"type":"call","id":12,"method":"file.read","params":{…}}`"#,
        ),
        (
            "result",
            "← companion",
            r#"`{"type":"result","id":12,"result":…}`"#,
        ),
        (
            "error",
            "← companion",
            r#"`{"type":"error","id":12,"error":{"code","message","data"?}}` (`id` null outside a call)"#,
        ),
        (
            "stream",
            "← companion",
            r#"`{"type":"stream","id":12,"seq":3,"data":{…}}` — parts of a streaming answer, ended by `result`"#,
        ),
        (
            "cancel",
            "extension →",
            r#"`{"type":"cancel","id":12}` — the call ends with `cancelled`"#,
        ),
        (
            "event",
            "← companion",
            r#"`{"type":"event","name":"files.changed","project":"p_…","data":{…}}`"#,
        ),
        (
            "chunk",
            "← companion",
            r#"`{"type":"chunk","id":12,"seq":0,"last":false,"data":"…"}` — see Chunking"#,
        ),
    ] {
        let _ = writeln!(s, "| `{frame}` | {dir} | {shape} |");
    }
    s.push_str(
        "\nThe first frame must be `hello`; anything else is answered with `invalid-params` and the connection \
         closes. `api` lists the versions the extension speaks; the companion picks the highest it shares or \
         answers `unsupported-version` with `data.supported`.\n\n",
    );
    s.push_str("## Chunking\n\n");
    let _ = writeln!(
        s,
        "Chrome accepts at most 1 MiB in one frame from a native host. A message longer than {} bytes is sent as \
         `chunk` frames: the message is turned into one JSON string, cut at character boundaries so that every \
         frame, envelope included and measured after escaping, is at most {} bytes. Join `data` in `seq` order \
         until `last` and parse the joined string as a frame.\n",
        limits.max_frame_bytes, limits.max_frame_bytes
    );
    s.push_str("## Limits\n\n| Limit | Value |\n|---|---|\n");
    let limits_json = serde_json::to_value(&limits).unwrap_or_default();
    if let Value::Object(map) = limits_json {
        for (k, v) in map {
            let _ = writeln!(s, "| `{k}` | {v} |");
        }
    }
    s.push_str("\n## Paths\n\n");
    s.push_str(
        "Paths are relative to the project root, with `/` separators; `\"\"` is the root. Refused with \
         `invalid-path`: absolute paths, `.`, `..` or empty segments, `\\`, NUL and control characters, more than \
         4096 bytes or a segment of more than 255 bytes. Every rule is applied to the canonical path (symlinks \
         resolved, names compared after Unicode NFC and case folding): a path that leads out of the project is \
         `outside-project`; any segment that folds to `.git` — `.GIT`, `.Git`, a symlink into `.git` — is \
         `protected-path` and never read or listed. History points are served only for regular files inside the \
         project.\n\n",
    );
    reference_tables(&mut s);
    s
}

/// The tables of methods, events and errors of `docs/api.md`.
fn reference_tables(s: &mut String) {
    s.push_str("## Methods\n\n| Method | Scope | What it does |\n|---|---|---|\n");
    for m in METHODS {
        let scope = match m.scope {
            Scope::Companion => "companion",
            Scope::AnyProject => "any project",
        };
        let stream = if m.stream.is_some() { " Streams." } else { "" };
        let _ = writeln!(s, "| `{}` | {scope} | {}{stream} |", m.name, m.summary);
    }
    s.push_str(
        "\nA method not in this table — including every method that writes, which later versions of the \
         companion add — is answered with `unknown-method`. Parameters and results: \
         `contract/companion-api-v1/methods/<method>.schema.json`.\n\n",
    );
    s.push_str("## Events\n\n| Event | When |\n|---|---|\n");
    for e in EVENTS {
        let _ = writeln!(s, "| `{}` | {} |", e.name, e.summary);
    }
    s.push_str("\n## Errors\n\n| Code | `data` | Sent by | Meaning |\n|---|---|---|---|\n");
    for c in ErrorCode::ALL {
        let since = if c.since() == "read" {
            "this version"
        } else {
            "later (writes)"
        };
        let _ = writeln!(
            s,
            "| `{}` | `{}` | {since} | {} |",
            c.as_str(),
            c.data_fields(),
            c.description()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_names_are_unique_and_dotted() {
        let mut names = method_names();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
        assert!(
            names
                .iter()
                .all(|m| m.contains('.') && m.chars().all(|c| c.is_ascii_alphabetic() || c == '.'))
        );
    }

    #[test]
    fn no_method_writes() {
        for m in METHODS {
            for word in [
                "save", "create", "delete", "rename", "commit", "push", "rollback", "restore",
                "trust",
            ] {
                assert!(!m.name.contains(word), "{} looks like a write", m.name);
            }
        }
    }

    #[test]
    fn the_contract_has_a_schema_per_method() {
        let files = contract_files();
        for m in METHODS {
            assert!(files.contains_key(&format!("methods/{}.schema.json", m.name)));
        }
        assert!(files.contains_key("errors.json"));
    }
}
