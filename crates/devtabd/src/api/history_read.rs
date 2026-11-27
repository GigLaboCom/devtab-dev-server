//! `history.file`, `history.project`, `history.content` (§4.6, §7.5) — reading only.
//!
//! S6: the server snapshots the *target* of a symlink into its history (a symlink inside the project to a file
//! outside it becomes a point holding that file). So a server point is served only while its path is, by `lstat`,
//! a regular file inside the root; and `history.content` checks that the point's id is really in that path's
//! history (ids are content hashes, so an id alone could name a symlink's snapshot).
//!
//! Points are opaque to the page: `s:<server id>@<ms>:<path in hex>` for the server's history,
//! `g:<commit>@<ms>:<path in hex>` for commits that changed the file.

use super::{Call, internal, invalid_field, params, to_value};
use crate::policy::paths::{self, RelPath, not_found};
use crate::policy::secrets::is_secret;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    HistoryContent, HistoryFile, HistoryPoint, HistoryProject, HistoryProjectParams, PathParams,
    PointParams, PointSource, ProjectPoint,
};
use devtab_server_client::commands::Rev;
use devtab_server_client::types::{Commit, DirectoryHistory, HistoryEntry};
use devtab_server_client::{Command, pin::hex};
use serde_json::Value;
use std::collections::HashMap;

/// A decoded history point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub source: PointSource,
    /// Server content id or commit id: lowercase hex.
    pub id: String,
    pub time_ms: u64,
    /// The canonical project-relative path.
    pub rel: String,
}

impl Point {
    pub fn encode(&self) -> String {
        let kind = if self.source == PointSource::Commit {
            'g'
        } else {
            's'
        };
        format!(
            "{kind}:{}@{}:{}",
            self.id,
            self.time_ms,
            hex(self.rel.as_bytes())
        )
    }

    pub fn decode(s: &str) -> Option<Self> {
        if s.len() > 16_384 {
            return None;
        }
        let (kind, rest) = s.split_once(':')?;
        let source = match kind {
            "s" => PointSource::Server,
            "g" => PointSource::Commit,
            _ => return None,
        };
        let (id, rest) = rest.split_once('@')?;
        let (ms, path_hex) = rest.split_once(':')?;
        let id_ok = (7..=64).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let ms_ok = !ms.is_empty() && ms.len() <= 16 && ms.bytes().all(|b| b.is_ascii_digit());
        if !id_ok || !ms_ok || path_hex.is_empty() || path_hex.len() % 2 != 0 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..path_hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(path_hex.get(i..i + 2)?, 16).ok())
            .collect();
        let rel = String::from_utf8(bytes?).ok()?;
        Some(Self {
            source,
            id: id.to_owned(),
            time_ms: ms.parse().ok()?,
            rel,
        })
    }
}

fn ms(t: Option<f64>) -> u64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    t.map_or(0, |t| {
        if t.is_finite() && t > 0.0 {
            t as u64
        } else {
            0
        }
    })
}

/// The text of a point, after the S6 checks on its path.
pub fn point_text(call: &Call, point: &Point) -> Result<String, ErrorBody> {
    let project = call.project()?;
    let rel = paths::parse(&point.rel, &call.sup.limits).map_err(|_| not_found())?;
    let file = paths::regular_file_for_history(&project.root, &rel)?;
    let text = match point.source {
        PointSource::Commit => {
            let rev = Rev::commit(&point.id).ok_or_else(not_found)?;
            match call.invoke(&Command::VcsFileAt {
                path: file.abs.clone(),
                rev,
            })? {
                Value::String(t) => t,
                _ => return Err(not_found()),
            }
        }
        PointSource::Server | PointSource::Companion => {
            let entries: Vec<HistoryEntry> = call.invoke_as(&Command::HistoryList {
                path: file.abs.clone(),
            })?;
            let listed = entries.iter().any(|e| {
                e.id == point.id
                    && ms(e.timestamp_ms) == point.time_ms
                    && e.path == file.abs.as_path().to_string_lossy()
            });
            if !listed {
                return Err(not_found());
            }
            call.invoke_as::<String>(&Command::HistoryContent {
                id: point.id.clone(),
            })?
        }
    };
    if text.len() as u64 > call.sup.limits.max_text_bytes {
        return Err(super::files::too_large(
            text.len() as u64,
            call.sup.limits.max_text_bytes,
        ));
    }
    Ok(text)
}

fn snapshot(e: &HistoryEntry) -> bool {
    e.kind.as_deref() != Some("label") && !e.id.is_empty()
}

pub fn file(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let project = call.project()?;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    let resolved = paths::regular_file_for_history(&project.root, &rel)?;
    let abs_text = resolved.abs.as_path().to_string_lossy().into_owned();
    let entries: Vec<HistoryEntry> = call.invoke_as(&Command::HistoryList {
        path: resolved.abs.clone(),
    })?;
    let mut points: Vec<HistoryPoint> = entries
        .iter()
        .filter(|e| snapshot(e) && e.path == abs_text)
        .map(|e| {
            let point = Point {
                source: PointSource::Server,
                id: e.id.clone(),
                time_ms: ms(e.timestamp_ms),
                rel: resolved.canonical_rel.clone(),
            };
            HistoryPoint {
                point: point.encode(),
                label: e.label.clone(),
                source: PointSource::Server,
                size: e.size,
                time_ms: point.time_ms,
            }
        })
        .collect();
    let commits: Vec<Commit> = call.invoke_as(&Command::VcsLog {
        repo: project.abs_root.clone(),
        path: resolved.abs.clone(),
        limit: 100,
    })?;
    points.extend(
        commits
            .into_iter()
            .filter(|c| Rev::commit(&c.id).is_some())
            .map(|c| {
                let point = Point {
                    source: PointSource::Commit,
                    id: c.id.to_ascii_lowercase(),
                    time_ms: ms(c.time_ms),
                    rel: resolved.canonical_rel.clone(),
                };
                HistoryPoint {
                    point: point.encode(),
                    label: c.summary,
                    source: PointSource::Commit,
                    size: 0,
                    time_ms: point.time_ms,
                }
            }),
    );
    points.sort_by(|a, b| b.time_ms.cmp(&a.time_ms));
    to_value(&HistoryFile {
        points,
        gaps: Vec::new(),
    })
}

pub fn project(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryProjectParams = params(raw)?;
    let project = call.project()?;
    let max = u32::try_from(call.sup.limits.max_history_page).unwrap_or(500);
    let limit = p.limit.unwrap_or(max);
    if limit == 0 || limit > max {
        return Err(invalid_field("limit", "limit must be between 1 and 500"));
    }
    let offset: usize = match &p.cursor {
        None => 0,
        Some(c) => c
            .parse()
            .map_err(|_| invalid_field("cursor", "not a cursor of this method"))?,
    };
    let dir: DirectoryHistory = call.invoke_as(&Command::HistoryListDir {
        path: project.abs_root.clone(),
    })?;
    // S6 for every path, once.
    let mut regular: HashMap<String, bool> = HashMap::new();
    let mut all: Vec<ProjectPoint> = Vec::new();
    for e in dir.entries.iter().filter(|e| snapshot(e)) {
        let Some(rel) = paths::server_path_to_rel(&project.root, &e.path) else {
            continue;
        };
        let ok = *regular.entry(rel.clone()).or_insert_with(|| {
            paths::parse(&rel, &call.sup.limits)
                .ok()
                .and_then(|r: RelPath| paths::regular_file_for_history(&project.root, &r).ok())
                .is_some_and(|r| r.canonical_rel == rel)
        });
        let time_ms = ms(e.timestamp_ms);
        if !ok || p.since.is_some_and(|s| time_ms < s) {
            continue;
        }
        let point = Point {
            source: PointSource::Server,
            id: e.id.clone(),
            time_ms,
            rel: rel.clone(),
        };
        all.push(ProjectPoint {
            point: point.encode(),
            path: rel,
            label: e.label.clone(),
            source: PointSource::Server,
            size: e.size,
            time_ms,
        });
    }
    all.sort_by(|a, b| b.time_ms.cmp(&a.time_ms));
    let end = offset.saturating_add(limit as usize).min(all.len());
    let page = all
        .get(offset..end)
        .map(<[ProjectPoint]>::to_vec)
        .unwrap_or_default();
    let next = (end < all.len()).then(|| end.to_string());
    to_value(&HistoryProject {
        points: page,
        next,
        deleted: Vec::new(),
    })
}

pub fn content(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PointParams = params(raw)?;
    let point =
        Point::decode(&p.point).ok_or_else(|| invalid_field("point", "not a history point"))?;
    let text = point_text(call, &point)?;
    let leaf = point.rel.rsplit('/').next().ok_or_else(internal)?;
    to_value(&HistoryContent {
        text,
        secret: is_secret(leaf),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_round_trip_and_reject_forgeries() {
        let p = Point {
            source: PointSource::Server,
            id: "ab".repeat(32),
            time_ms: 1_795_777_737_192,
            rel: "docs/readme.md".into(),
        };
        assert_eq!(Point::decode(&p.encode()).unwrap(), p);
        let g = Point {
            source: PointSource::Commit,
            id: "a5c8a8f".into(),
            time_ms: 1,
            rel: "a b/é.txt".into(),
        };
        assert_eq!(Point::decode(&g.encode()).unwrap(), g);
        for bad in [
            "",
            "x:ab@1:61",
            "s:zz@1:61",
            "s:abcdefg@x:61",
            "s:abcdefg@1:6",
            "s:abcdefg@1:",
            "s:abcdefg@1:zz",
            "s:ABCDEFG@1:61",
        ] {
            assert!(Point::decode(bad).is_none(), "{bad}");
        }
    }
}
