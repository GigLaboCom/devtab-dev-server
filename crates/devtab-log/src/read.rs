//! Reading the logs for a person (`devtab log tail`): the last lines of a log and its rotated files, and each line
//! shown — a JSON record as one line of text, a line that is not JSON (an older companion's, a panic's) as it is,
//! both made safe for a terminal.

use crate::record::{Level, shown_target, text_line, text_safe};
use std::path::{Path, PathBuf};

/// The most rotated files read.
const MAX_ROTATED: usize = 64;

/// `path`, then `path.1`, `path.2`, … while they exist: newest first.
pub fn chain(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    for i in 1..=MAX_ROTATED {
        let p = crate::writer::rotated(path, i);
        if !p.is_file() {
            break;
        }
        out.push(p);
    }
    out
}

/// The last `n` lines of a log and its rotated files, oldest first, each kept by `keep`.
pub fn last_lines(
    path: &Path,
    n: usize,
    keep: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = Vec::new();
    for file in chain(path) {
        if lines.len() >= n {
            break;
        }
        let text = match std::fs::read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{} cannot be read: {e}", file.display())),
        };
        let mut older: Vec<String> = text
            .lines()
            .filter(|l| keep(l))
            .map(str::to_owned)
            .collect();
        let wanted = n - lines.len();
        older.drain(..older.len().saturating_sub(wanted));
        older.append(&mut lines);
        lines = older;
    }
    Ok(lines)
}

/// What a line of a log says, as far as a filter needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub level: Option<Level>,
    pub conn: Option<u64>,
    /// The time a JSON record names (none for any other line).
    pub ts: Option<String>,
    /// The line for a terminal.
    pub shown: String,
}

/// Reads one line: a JSON record, an older companion's `<ms> [<pid>] <level> <message>`, or anything else.
pub fn line(raw: &str) -> Line {
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) {
        let text = |key: &str| {
            map.get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        };
        let level = Level::parse(text("level"));
        let conn = map.get("conn").and_then(serde_json::Value::as_u64);
        let mut fields: Vec<(String, String)> = Vec::new();
        for (k, v) in map
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "ts" | "level" | "target" | "msg" | "pid"))
        {
            shown_pairs(k, v, &mut fields);
        }
        // By name, whatever order the map keeps (a build with serde_json's `preserve_order` keeps the file's).
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        return Line {
            level,
            conn,
            ts: Some(text("ts").to_owned()),
            shown: text_line(
                text("ts"),
                text("level"),
                shown_target(text("target")),
                text("msg"),
                &fields,
            ),
        };
    }
    let level = raw.split_whitespace().nth(2).and_then(Level::parse);
    Line {
        level,
        conn: None,
        ts: None,
        shown: text_safe(raw),
    }
}

/// A value of a JSON record as `name=value` pairs: an object's values each under `name.key` (the page's `fields`).
fn shown_pairs(name: &str, value: &serde_json::Value, out: &mut Vec<(String, String)>) {
    match value {
        serde_json::Value::String(s) => out.push((name.to_owned(), s.clone())),
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                shown_pairs(&format!("{name}.{k}"), v, out);
            }
        }
        other => out.push((name.to_owned(), other.to_string())),
    }
}

/// What `devtab log tail` keeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filter {
    /// This level and above; a line whose level is not known is kept.
    pub level: Option<Level>,
    /// Only the records of this connection.
    pub conn: Option<u64>,
}

impl Filter {
    pub fn keeps(&self, l: &Line) -> bool {
        let level = match (self.level, l.level) {
            (Some(min), Some(level)) => level >= min,
            _ => true,
        };
        let conn = self.conn.is_none_or(|c| l.conn == Some(c));
        level && conn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_record_is_shown_as_a_line_of_text() {
        let l = line(
            r#"{"ts":"2026-12-01T18:15:27.117Z","level":"debug","target":"devtabd::api","msg":"call finished","pid":5,"conn":7,"call":42,"method":"file.save"}"#,
        );
        assert_eq!(l.level, Some(Level::Debug));
        assert_eq!(l.conn, Some(7));
        assert_eq!(
            l.shown,
            "2026-12-01T18:15:27.117Z DEBUG devtabd::api call finished call=42 conn=7 method=file.save"
        );
    }

    #[test]
    fn other_lines_are_shown_as_they_are_but_safe() {
        let l = line("1796145327117 [50367] warn the server failed");
        assert_eq!(l.level, Some(Level::Warn));
        assert_eq!(l.shown, "1796145327117 [50367] warn the server failed");
        assert_eq!(
            line("panicked at \u{202E}x").shown,
            "panicked at \\u{202e}x"
        );
        // A record whose text was escaped in the file is made safe again when shown.
        let l = line(r#"{"ts":"t","level":"warn","target":"ide","msg":"a\u202eb\u001b[2J"}"#);
        assert!(l.shown.ends_with("a\\u{202e}b\\u{1b}[2J"), "{}", l.shown);
    }

    #[test]
    fn the_filter_keeps_a_level_and_above_and_one_connection() {
        let f = Filter {
            level: Some(Level::Warn),
            conn: None,
        };
        assert!(f.keeps(&line(r#"{"level":"error"}"#)));
        assert!(!f.keeps(&line(r#"{"level":"info"}"#)));
        assert!(f.keeps(&line("a panic, no level")));
        let f = Filter {
            level: None,
            conn: Some(7),
        };
        assert!(f.keeps(&line(r#"{"level":"info","conn":7}"#)));
        assert!(!f.keeps(&line(r#"{"level":"info","conn":8}"#)));
        assert!(!f.keeps(&line(r#"{"level":"info"}"#)));
    }

    #[test]
    fn the_last_lines_come_from_the_rotated_files_too_oldest_first() {
        let dir = std::env::temp_dir().join(format!("devtab-log-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join(crate::DEVTABD_LOG);
        std::fs::write(dir.join("devtabd.log.2"), "a\nb\n").unwrap();
        std::fs::write(dir.join("devtabd.log.1"), "c\nd\n").unwrap();
        std::fs::write(&log, "e\n").unwrap();
        let all = |_: &str| true;
        assert_eq!(last_lines(&log, 2, &all).unwrap(), ["d", "e"]);
        assert_eq!(last_lines(&log, 4, &all).unwrap(), ["b", "c", "d", "e"]);
        assert_eq!(
            last_lines(&log, 99, &all).unwrap(),
            ["a", "b", "c", "d", "e"]
        );
        assert_eq!(
            last_lines(&log, 2, &|l: &str| l != "d").unwrap(),
            ["c", "e"]
        );
        std::fs::remove_file(&log).unwrap();
        assert_eq!(last_lines(&log, 1, &all).unwrap(), ["d"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(last_lines(&log, 5, &all).unwrap().is_empty());
    }
}
