//! The marks of a project's history: a named moment — a label a person put, or the companion's own git operation —
//! one line each in `snapshots/<project id>/marks.jsonl`, beside the points (`super::store`), oldest first. A mark
//! holds no file; it goes with the points of its day (`super::retention`) and with a purge (the project's folder).
//!
//! The file is the companion's alone (a previous version never opens it). A line this version does not know — another
//! kind or operation, a field it does not have — is a newer version's: it counts against the limit, retention judges
//! it by its time, and every rewrite keeps it byte for byte. A line that is not a JSON object (cut short by a crash)
//! is dropped when the file is written again.

use devtab_companion_api::methods::{Mark, MarkKind, MarkOperation};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io;

/// The file of a project's marks, in its folder of the store.
pub const FILE: &str = "marks.jsonl";

/// One mark as the store keeps it. `kind` and `operation` are words, not enums: what a newer version writes is read
/// and not lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMark {
    /// `m_` and 10 base32 characters.
    pub id: String,
    pub time_ms: u64,
    /// `user` or `system`.
    pub kind: String,
    /// The person's name of a user mark; the companion's English description of a system one.
    pub name: String,
    /// The git operation of a system mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits: Option<u32>,
}

/// One line of `marks.jsonl` that is a JSON object, as it is in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkLine {
    /// The line, without its line end.
    pub text: String,
    /// `timeMs`, when it is a number; a line without one is never removed by retention.
    pub time_ms: Option<u64>,
    /// The mark, when the line is one of this version's; `None` for a line of another version.
    pub mark: Option<StoredMark>,
}

impl MarkLine {
    /// The line of a mark of this version.
    pub fn of(mark: &StoredMark) -> io::Result<Self> {
        Ok(Self {
            text: serde_json::to_string(mark).map_err(io::Error::other)?,
            time_ms: Some(mark.time_ms),
            mark: Some(mark.clone()),
        })
    }
}

/// Why a mark was not written.
#[derive(Debug)]
pub enum MarkError {
    /// The project keeps `limit` marks already; nothing was written.
    Full {
        limit: u64,
    },
    /// Only a mark a person put is renamed; the companion's own (a system mark) is not.
    System,
    Io(io::Error),
}

impl From<io::Error> for MarkError {
    fn from(e: io::Error) -> Self {
        MarkError::Io(e)
    }
}

const FIELDS: &[&str] = &[
    "id",
    "timeMs",
    "kind",
    "name",
    "operation",
    "sha",
    "branch",
    "from",
    "remote",
    "commits",
];
const KINDS: &[&str] = &["user", "system"];
const OPERATIONS: &[&str] = &["commit", "undo-commit", "push", "pull", "checkout"];

/// The mark a line holds, when it is one of this version's: only its fields, a known kind, a known operation.
fn known(object: &Map<String, Value>) -> Option<StoredMark> {
    if !object.keys().all(|k| FIELDS.contains(&k.as_str())) {
        return None;
    }
    let mark: StoredMark = serde_json::from_value(Value::Object(object.clone())).ok()?;
    let operation_known = mark
        .operation
        .as_deref()
        .is_none_or(|o| OPERATIONS.contains(&o));
    (KINDS.contains(&mark.kind.as_str()) && operation_known).then_some(mark)
}

/// The lines of the file that are JSON objects, oldest first, and how many lines are not (cut short by a crash).
pub fn lines(text: &[u8]) -> (Vec<MarkLine>, usize) {
    let mut out = Vec::new();
    let mut broken = 0;
    for line in text.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        match (
            serde_json::from_slice::<Value>(line),
            std::str::from_utf8(line),
        ) {
            (Ok(Value::Object(object)), Ok(text)) => out.push(MarkLine {
                text: text.to_owned(),
                time_ms: object.get("timeMs").and_then(Value::as_u64),
                mark: known(&object),
            }),
            _ => broken += 1,
        }
    }
    (out, broken)
}

/// The ids of every line that has one, whatever its version: each counts against the limit and no new mark takes it.
pub fn ids(text: &[u8]) -> Vec<String> {
    text.split(|b| *b == b'\n')
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .filter_map(|v| match v {
            Value::Object(mut o) => o.remove("id"),
            _ => None,
        })
        .map(|id| match id {
            Value::String(s) => s,
            other => other.to_string(),
        })
        .collect()
}

/// Whether `id` is a mark's id: `m_` and 10 base32 characters.
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("m_").is_some_and(|rest| {
        rest.len() == 10
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    })
}

/// The contract's mark of a stored one; `None` for a kind or an operation the contract does not have, or a system
/// mark without its operation (such a line is kept, never answered).
pub fn mark_of(m: &StoredMark) -> Option<Mark> {
    let kind = match m.kind.as_str() {
        "user" => MarkKind::User,
        "system" => MarkKind::System,
        _ => return None,
    };
    let operation = match m.operation.as_deref() {
        None => None,
        Some("commit") => Some(MarkOperation::Commit),
        Some("undo-commit") => Some(MarkOperation::UndoCommit),
        Some("push") => Some(MarkOperation::Push),
        Some("pull") => Some(MarkOperation::Pull),
        Some("checkout") => Some(MarkOperation::Checkout),
        Some(_) => return None,
    };
    if kind == MarkKind::System && operation.is_none() {
        return None;
    }
    Some(Mark {
        id: m.id.clone(),
        time_ms: m.time_ms,
        kind,
        name: m.name.clone(),
        operation,
        sha: m.sha.clone(),
        branch: m.branch.clone(),
        from: m.from.clone(),
        remote: m.remote.clone(),
        commits: m.commits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::store::Store;
    use std::path::{Path, PathBuf};

    const P: &str = "p_abcdefgh23";

    fn store(label: &str) -> (PathBuf, Store) {
        let dir =
            std::env::temp_dir().join(format!("devtabd-marks-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        (dir, store)
    }

    fn user(name: &str, time_ms: u64) -> impl Fn(String) -> StoredMark {
        let name = name.to_owned();
        move |id| StoredMark {
            id,
            time_ms,
            kind: "user".into(),
            name: name.clone(),
            operation: None,
            sha: None,
            branch: None,
            from: None,
            remote: None,
            commits: None,
        }
    }

    fn file(dir: &Path) -> PathBuf {
        dir.join("snapshots").join(P).join(FILE)
    }

    #[test]
    fn marks_are_kept_one_line_each_and_read_oldest_first() {
        let (dir, store) = store("kept");
        assert!(store.marks(P).is_empty());
        let first = store
            .put_mark(P, &user("before refactoring", 5), 10)
            .unwrap();
        let second = store.put_mark(P, &user("tests pass", 9), 10).unwrap();
        assert!(valid_id(&first.id) && valid_id(&second.id), "{first:?}");
        assert_ne!(first.id, second.id);
        assert_eq!(store.marks(P), [first.clone(), second]);
        let text = std::fs::read_to_string(file(&dir)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert_eq!(
            text.lines().next().unwrap(),
            format!(
                r#"{{"id":"{}","timeMs":5,"kind":"user","name":"before refactoring"}}"#,
                first.id
            )
        );
        let mode = |p: &Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&dir.join("snapshots").join(P)), 0o700);
        assert_eq!(mode(&file(&dir)), 0o600);
        // The contract's mark of each.
        let mark = mark_of(&first).unwrap();
        assert_eq!(
            (mark.kind, mark.name.as_str()),
            (MarkKind::User, "before refactoring")
        );
        // Only a project's or an open file's folder.
        assert!(store.put_mark("../x", &user("x", 1), 10).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rewrite_keeps_the_lines_of_a_newer_version_and_drops_a_torn_one() {
        let (dir, store) = store("rewrite");
        let old = store.put_mark(P, &user("old", 5), 10).unwrap();
        let newer = r#"{"id":"m_aaaaaaaaaa","timeMs":7,"kind":"pin","name":"x","colour":"red"}"#;
        let torn = r#"{"id":"m_"#;
        let mut text = std::fs::read_to_string(file(&dir)).unwrap();
        text.push_str(newer);
        text.push('\n');
        text.push_str(torn);
        // Appending after a line cut short (no line end) starts a line of its own.
        std::fs::write(file(&dir), &text).unwrap();
        let kept = store.put_mark(P, &user("kept", 9), 10).unwrap();
        assert_eq!(store.marks(P), [old.clone(), kept.clone()]);
        // A line of a newer version is read, counted and judged by its time, not answered.
        let (lines, broken) = lines(&std::fs::read(file(&dir)).unwrap());
        assert_eq!((lines.len(), broken), (3, 1));
        assert_eq!(lines[1].text, newer);
        assert_eq!((lines[1].time_ms, lines[1].mark.is_none()), (Some(7), true));
        // A system mark without an operation, or with one the contract does not know, is kept, never answered.
        let mut system = kept.clone();
        system.kind = "system".into();
        assert!(mark_of(&system).is_none());
        system.operation = Some("rebase".into());
        assert!(mark_of(&system).is_none());
        system.operation = Some("commit".into());
        assert!(mark_of(&system).is_some());
        // The oldest goes: the newer version's line stays byte for byte, the torn one is dropped.
        let removed = store
            .retain_marks(P, &|lines| {
                lines.iter().map(|l| l.time_ms != Some(5)).collect()
            })
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(
            std::fs::read_to_string(file(&dir)).unwrap(),
            format!("{newer}\n{}\n", MarkLine::of(&kept).unwrap().text)
        );
        // Nothing goes: nothing is written.
        let before = std::fs::metadata(file(&dir)).unwrap().modified().unwrap();
        assert_eq!(store.retain_marks(P, &|l| vec![true; l.len()]).unwrap(), 0);
        assert_eq!(
            std::fs::metadata(file(&dir)).unwrap().modified().unwrap(),
            before
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_limit_refuses_one_more_mark_and_writes_nothing() {
        let (dir, store) = store("limit");
        for i in 0..3 {
            store.put_mark(P, &user("m", i), 3).unwrap();
        }
        let before = std::fs::read(file(&dir)).unwrap();
        assert!(matches!(
            store.put_mark(P, &user("one more", 9), 3),
            Err(MarkError::Full { limit: 3 })
        ));
        assert_eq!(std::fs::read(file(&dir)).unwrap(), before);
        // A newer version's line counts too.
        let mut text = before;
        text.extend_from_slice(
            b"{\"id\":\"m_aaaaaaaaaa\",\"timeMs\":7,\"kind\":\"pin\",\"name\":\"x\"}\n",
        );
        std::fs::write(file(&dir), &text).unwrap();
        assert!(matches!(
            store.put_mark(P, &user("one more", 9), 4),
            Err(MarkError::Full { limit: 4 })
        ));
        assert_eq!(
            store.put_mark(P, &user("one more", 9), 5).unwrap().time_ms,
            9
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_user_mark_is_renamed_and_deleted_and_a_system_one_only_deleted() {
        let (dir, store) = store("rename");
        let label = store.put_mark(P, &user("before", 5), 10).unwrap();
        let system = store
            .put_mark(
                P,
                &|id| StoredMark {
                    kind: "system".into(),
                    operation: Some("commit".into()),
                    ..user("Commit 3f9a1c2 to main", 6)(id)
                },
                10,
            )
            .unwrap();
        // Renaming changes only the name.
        let (before, after) = store.rename_mark(P, &label.id, "after").unwrap().unwrap();
        assert_eq!(before, label);
        assert_eq!(
            after,
            StoredMark {
                name: "after".into(),
                ..label.clone()
            }
        );
        assert_eq!(store.marks(P), [after.clone(), system.clone()]);
        // A system mark is not renamed; nothing changes.
        assert!(matches!(
            store.rename_mark(P, &system.id, "x"),
            Err(MarkError::System)
        ));
        assert_eq!(store.marks(P)[1], system);
        // No such mark.
        assert!(store.rename_mark(P, "m_zzzzzzzzzz", "x").unwrap().is_none());
        assert!(store.delete_mark(P, "m_zzzzzzzzzz").unwrap().is_none());
        // Both kinds are deleted.
        assert_eq!(store.delete_mark(P, &system.id).unwrap(), Some(system));
        assert_eq!(
            store.delete_mark(P, &after.id).unwrap(),
            Some(after.clone())
        );
        assert!(store.marks(P).is_empty());
        assert!(store.delete_mark(P, &after.id).unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn renaming_keeps_the_lines_of_a_newer_version_byte_for_byte() {
        let (dir, store) = store("rename-newer");
        let label = store.put_mark(P, &user("before", 5), 10).unwrap();
        let newer = r#"{"id":"m_aaaaaaaaaa","timeMs":5,"kind":"pin","name":"x","colour":"red"}"#;
        let mut text = std::fs::read_to_string(file(&dir)).unwrap();
        text.push_str(newer);
        text.push('\n');
        std::fs::write(file(&dir), &text).unwrap();
        store.rename_mark(P, &label.id, "after").unwrap().unwrap();
        let lines: Vec<String> = std::fs::read_to_string(file(&dir))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1], newer);
        assert!(lines[0].contains("\"name\":\"after\""), "{}", lines[0]);
        // A newer version's line is not one of this version's marks: not renamed, not deleted.
        assert!(store.rename_mark(P, "m_aaaaaaaaaa", "y").unwrap().is_none());
        assert!(store.delete_mark(P, "m_aaaaaaaaaa").unwrap().is_none());
        assert_eq!(
            std::fs::read_to_string(file(&dir)).unwrap().lines().nth(1),
            Some(newer)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
