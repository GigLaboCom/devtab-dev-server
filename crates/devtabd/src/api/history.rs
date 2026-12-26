//! The history (§4.6, §7.5, §7.6): `history.file`, `history.project`, `history.group`, `history.content`,
//! `history.restore`, `history.requestPurge`. The feed merges three sources: the server's local history (`source: server`), the
//! companion's own copies (`companion`, see `snapshots`) and the commits that changed the file (`commit`).
//!
//! S6: the server snapshots the *target* of a symlink into its history (a symlink inside the project to a file
//! outside it becomes a point holding that file). So a point is listed, read, compared and restored only while its
//! path is, by `lstat`, a regular file inside the root. A path that is gone: the companion's copies and commits are
//! served (they never hold a symlink's target); the server's points only when the companion itself saw a regular
//! file there and never a symlink, and only up to shortly after it last saw one (or with the same content as such a
//! point). `history.content` checks that a server point's id is really in that path's history (ids are content
//! hashes, so an id alone could name a symlink's snapshot).
//!
//! One writer: with the companion's own watching (`[history] watch = "own"`) the changes outside the page and the
//! states after the page's saves are the companion's points; the server's are served only from before the project's
//! own watching began (`server_cut`), so no change shows twice.
//!
//! Points are opaque to the page: `s:<server id>@<ms>:<path in hex>` for the server's history,
//! `c:<sha256>@<ms>:<path in hex>` for the companion's copies (`c:none@…` for a point without content),
//! `g:<commit>@<ms>:<path in hex>` for commits that changed the file. Whether a point keeps a version of the file
//! (`content` of a listed point, and whether `history.content`, `diff.sides` and `history.restore` give its text) is
//! decided by one rule, `keeps_text`.

use super::conn::Cancel;
use super::{Call, internal, invalid_field, params, to_value};
use crate::changes::{Caller, ChangeError, Ctx};
use crate::policy::paths::{self, RelPath, Resolved, not_found};
use crate::snapshots::known::Known;
use crate::snapshots::marks::{self as store_marks, mark_of};
use crate::snapshots::renames::{self, Segment};
use crate::snapshots::store;
use crate::state::Supervisor;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::events::HistoryChanged;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{
    Empty, FileMark, FolderRename, Gap, GroupSummary, HistoryContent, HistoryFile,
    HistoryFileParams, HistoryGroup, HistoryGroupParams, HistoryPoint, HistoryProject,
    HistoryProjectParams, Mark, MarkKind, MarkState, PointParams, PointSource, ProjectParams,
    ProjectPoint, RenameJunction, RenamedAway, RestoreParams, Restored,
};
use devtab_server_client::commands::{AbsPath, Rev};
use devtab_server_client::types::{Commit, DirectoryHistory, HistoryEntry};
use devtab_server_client::{Command, pin::hex};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError};

/// A decoded history point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub source: PointSource,
    /// Server content id, commit id or the SHA-256 of a copy: lowercase hex; `none` for a copy without content.
    pub id: String,
    pub time_ms: u64,
    /// The canonical project-relative path.
    pub rel: String,
}

impl Point {
    pub fn encode(&self) -> String {
        let kind = match self.source {
            PointSource::Server => 's',
            PointSource::Companion => 'c',
            PointSource::Commit => 'g',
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
            "c" => PointSource::Companion,
            "g" => PointSource::Commit,
            _ => return None,
        };
        let (id, rest) = rest.split_once('@')?;
        let (ms, path_hex) = rest.split_once(':')?;
        let hex_id = |min: usize| {
            (min..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        let id_ok = match source {
            PointSource::Companion => id == "none" || (id.len() == 64 && hex_id(64)),
            _ => hex_id(7),
        };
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

    /// The API's point of one of the companion's own copies.
    pub fn of_copy(p: &store::Point) -> Self {
        Self {
            source: PointSource::Companion,
            id: p.sha256.clone().unwrap_or_else(|| "none".to_owned()),
            time_ms: p.time_ms,
            rel: p.path.clone(),
        }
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

fn snapshot(e: &HistoryEntry) -> bool {
    e.kind.as_deref() != Some("label") && !e.id.is_empty()
}

/// One writer of the changes after a write or outside the page: with the companion's own watching, the server's points
/// of a project are served only from before the moment its own watching began recording (its points from then on are
/// neither listed, read, compared nor restored — `not-found`, as any point not served); `None` serves them all.
fn server_cut(sup: &Supervisor, project: &str) -> Option<u64> {
    sup.history.own_since(sup, project)
}

/// Whether an entry of the server's history is served under the cut of [`server_cut`].
fn before_cut(cut: Option<u64>, e: &HistoryEntry) -> bool {
    cut.is_none_or(|c| ms(e.timestamp_ms) < c)
}

/// The snapshots of the server's history of the file at `abs` that are served under the cut of [`server_cut`].
fn server_entries<'a>(
    entries: &'a [HistoryEntry],
    abs: &'a std::path::Path,
    cut: Option<u64>,
) -> impl Iterator<Item = &'a HistoryEntry> + Clone {
    entries
        .iter()
        .filter(move |e| snapshot(e) && before_cut(cut, e) && paths::same_server_path(&e.path, abs))
}

/// What a point stands on, for the rule of whether it keeps a version of its file.
pub enum Held<'a> {
    /// An entry of the server's history.
    Server(&'a HistoryEntry),
    /// One of the companion's copies, or a moment it noted without one.
    Copy(&'a store::Point),
    /// A commit, by the entries of the file's folder in it (`None`: the commit has no such folder) and the file's
    /// name.
    Commit {
        entries: Option<&'a [String]>,
        name: &'a str,
    },
}

/// Whether a point keeps a version of its file. The one rule behind a listed point's `content` and behind what
/// `history.content`, `diff.sides` and `history.restore` give for it: a point it says false of is `not-found` there
/// before anything is read. A commit keeps a version when the file is in it, that is when its folder in the commit
/// has an entry of that name that is not a folder (`<folder>/<name>`; a folder's entry ends with `/`) — not the
/// commit that deleted it.
pub fn keeps_text(held: &Held) -> bool {
    match held {
        Held::Server(e) => snapshot(e),
        Held::Copy(p) => p.kind != "folder" && p.sha256.is_some(),
        Held::Commit { entries, name } => entries
            .is_some_and(|entries| entries.iter().any(|e| e.rsplit('/').next() == Some(*name))),
    }
}

/// Whether a commit point of the file at `abs` keeps a version of it: the entries of its folder in the commit, as
/// the server lists them (an error — no such folder in the commit — is no entries).
fn commit_keeps_text(call: &Call, repo: &AbsPath, abs: &AbsPath, rev: Rev) -> bool {
    let (Some(folder), Some(name)) = (
        abs.as_path().parent().and_then(AbsPath::new),
        abs.as_path().file_name().and_then(|n| n.to_str()),
    ) else {
        return false;
    };
    let entries: Option<Vec<String>> = call
        .invoke_as(&Command::VcsRevisionChildren {
            repo: repo.clone(),
            revision: rev,
            directory: folder,
        })
        .ok();
    keeps_text(&Held::Commit {
        entries: entries.as_deref(),
        name,
    })
}

/// A path's history as S6 allows it now.
pub enum PathNow {
    /// A regular file inside the root.
    File(Resolved),
    /// Nothing there now (the folders on the way resolve inside the root).
    Gone(Resolved),
}

impl PathNow {
    pub fn resolved(&self) -> &Resolved {
        match self {
            PathNow::File(r) | PathNow::Gone(r) => r,
        }
    }
}

/// Where `rel` stands now: a regular file, gone, or (a symlink, a folder, outside) `not-found`.
pub fn path_now(root: &std::path::Path, rel: &RelPath) -> Result<PathNow, ErrorBody> {
    if let Ok(r) = paths::regular_file_for_history(root, rel) {
        return Ok(PathNow::File(r));
    }
    match paths::resolve_maybe_missing(root, rel) {
        Ok((r, false)) => Ok(PathNow::Gone(r)),
        _ => Err(not_found()),
    }
}

/// Where `rel` stands now, also when a folder on its way is gone (renamed or deleted with it): for the earlier paths
/// of a file's history and for reading a point, never for the path a page asks about. A symlink or a folder at the
/// path, or a way out of the root, is still `not-found`.
pub fn path_now_or_moved(root: &std::path::Path, rel: &RelPath) -> Result<PathNow, ErrorBody> {
    path_now(root, rel).or_else(|refused| {
        paths::resolve_gone(root, rel)
            .map(PathNow::Gone)
            .map_err(|_| refused)
    })
}

/// The server points of a gone path that S6 allows: those up to shortly after the companion last saw a regular
/// file there — `renamed`: when a rename from the page took a file away from it, which it checked first — and those
/// with the same content as one of them; none after it saw a symlink there.
fn gone_server_points<'a>(
    known: &Known,
    rel: &str,
    renamed: Option<u64>,
    entries: impl Iterator<Item = &'a HistoryEntry> + Clone,
) -> Vec<&'a HistoryEntry> {
    let by_rename = renamed
        .filter(|_| !known.tainted.contains(rel))
        .map(|t| t.saturating_add(crate::snapshots::known::SEEN_SLACK_MS));
    let Some(until) = known.deleted_served_until(rel).max(by_rename) else {
        return Vec::new();
    };
    let ids: BTreeSet<&str> = entries
        .clone()
        .filter(|e| ms(e.timestamp_ms) <= until)
        .map(|e| e.id.as_str())
        .collect();
    entries.filter(|e| ids.contains(e.id.as_str())).collect()
}

/// The content of a point: a text (server, commit) or the bytes of a copy.
pub enum Content {
    Text(String),
    Bytes(Vec<u8>),
}

/// The text of a copy's bytes, with `\n` line ends and without a byte order mark: UTF-8, or else `windows-1252`
/// (every byte has a character there). The second value says whether it was UTF-8.
pub fn copy_text(bytes: &[u8]) -> (String, bool) {
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let (text, utf8) = match std::str::from_utf8(body) {
        Ok(t) => (t.to_owned(), true),
        Err(_) => (body.iter().map(|&b| windows_1252(b)).collect(), false),
    };
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    };
    (text, utf8)
}

fn windows_1252(b: u8) -> char {
    const HIGH: [u32; 32] = [
        0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022,
        0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
    ];
    match b {
        0x80..=0x9F => char::from_u32(HIGH[usize::from(b - 0x80)]).unwrap_or('\u{fffd}'),
        _ => char::from(b),
    }
}

/// The content of a point after the S6 checks on its path — also an earlier path of a file renamed with its folder;
/// `not-found` when S6 or the store does not have it.
pub fn point_content(call: &Call, point: &Point) -> Result<(Content, PathNow), ErrorBody> {
    let project = call.project()?;
    let rel = paths::parse(&point.rel, &call.sup.limits).map_err(|_| not_found())?;
    let now = path_now_or_moved(&project.root, &rel)?;
    let file = now.resolved();
    if file.canonical_rel != point.rel {
        return Err(not_found());
    }
    let content = match point.source {
        PointSource::Commit => {
            let rev = Rev::commit(&point.id).ok_or_else(not_found)?;
            if !commit_keeps_text(call, &project.abs_root, &file.abs, rev.clone()) {
                return Err(not_found());
            }
            match call.invoke(&Command::VcsFileAt {
                path: file.abs.clone(),
                rev,
            })? {
                Value::String(t) => Content::Text(t),
                _ => return Err(not_found()),
            }
        }
        PointSource::Server => {
            let entries: Vec<HistoryEntry> = call.invoke_as(&Command::HistoryList {
                path: file.abs.clone(),
            })?;
            let cut = server_cut(&call.sup, &project.id);
            let of_path: Vec<&HistoryEntry> =
                server_entries(&entries, file.abs.as_path(), cut).collect();
            let allowed: Vec<&HistoryEntry> = match &now {
                PathNow::File(_) => of_path,
                PathNow::Gone(_) => {
                    let known = call.sup.history.known(&project.id);
                    let links = call.sup.history.renames(&call.sup, &project.id);
                    let renamed = renames::seen_regular(&links, &point.rel);
                    gone_server_points(&known, &point.rel, renamed, of_path.into_iter())
                }
            };
            if !allowed.iter().any(|e| {
                e.id == point.id
                    && ms(e.timestamp_ms) == point.time_ms
                    && keeps_text(&Held::Server(e))
            }) {
                return Err(not_found());
            }
            Content::Text(call.invoke_as::<String>(&Command::HistoryContent {
                id: point.id.clone(),
            })?)
        }
        PointSource::Companion => {
            let sha = (point.id != "none").then_some(point.id.as_str());
            let found = call
                .sup
                .snapshots
                .find(&project.id, sha, point.time_ms, &point.rel)
                .filter(|found| keeps_text(&Held::Copy(found)))
                .ok_or_else(not_found)?;
            let sha = found.sha256.ok_or_else(not_found)?;
            Content::Bytes(
                call.sup
                    .history
                    .content(&call.sup, &project.id, &sha)
                    .map_err(|_| not_found())?,
            )
        }
    };
    let size = match &content {
        Content::Text(t) => t.len() as u64,
        Content::Bytes(b) => b.len() as u64,
    };
    if size > call.sup.limits.max_text_bytes {
        return Err(super::files::too_large(
            size,
            call.sup.limits.max_text_bytes,
        ));
    }
    Ok((content, now))
}

/// The text of a point, after the S6 checks on its path.
pub fn point_text(call: &Call, point: &Point) -> Result<String, ErrorBody> {
    Ok(match point_content(call, point)?.0 {
        Content::Text(t) => t,
        Content::Bytes(b) => copy_text(&b).0,
    })
}

fn gaps(call: &Call, project: &str) -> Vec<Gap> {
    call.sup
        .history
        .known(project)
        .gaps
        .iter()
        .map(|g| Gap {
            from: g.from,
            to: g.to,
            cause: g.known_cause(),
        })
        .collect()
}

fn copy_point(p: &store::Point) -> HistoryPoint {
    HistoryPoint {
        point: Point::of_copy(p).encode(),
        label: p.label.clone(),
        source: PointSource::Companion,
        size: p.size.unwrap_or(0),
        time_ms: p.time_ms,
        content: keeps_text(&Held::Copy(p)),
        group: p.group.clone(),
        old_path: None,
    }
}

/// One path of a file's feed: where it stands now, the window of time of its points that are the file's (all of them
/// when `None`), whether it is an earlier path of the file (`oldPath`), and when a rename from the page last took a
/// file away from it (the companion saw a regular file there then, for S6).
struct Stretch<'a> {
    rel: &'a str,
    at: &'a PathNow,
    window: Option<&'a Segment>,
    earlier: bool,
    renamed: Option<u64>,
}

/// The points of a file's feed so far, with what each but a commit says about the file (for its state at a mark).
#[derive(Default)]
struct Feed {
    points: Vec<HistoryPoint>,
    meaning: HashMap<String, (bool, Holds)>,
}

/// Adds the points of one path to the feed: the server's (as S6 allows), the companion's copies and the commits that
/// changed it, those in the window only; newest first, after the points already in the feed.
fn add_stretch(
    call: &Call,
    project: &crate::state::ProjectCtx,
    copies: &[store::Point],
    s: &Stretch,
    feed: &mut Feed,
) -> Result<(), ErrorBody> {
    let resolved = s.at.resolved();
    let in_window = |t: u64| s.window.is_none_or(|w| w.holds(t));
    let old_path = s.earlier.then(|| s.rel.to_owned());
    let entries: Vec<HistoryEntry> = call.invoke_as(&Command::HistoryList {
        path: resolved.abs.clone(),
    })?;
    let cut = server_cut(&call.sup, &project.id);
    let of_path = server_entries(&entries, resolved.abs.as_path(), cut);
    let served: Vec<&HistoryEntry> = match s.at {
        PathNow::File(_) => of_path.collect(),
        PathNow::Gone(_) => {
            let known = call.sup.history.known(&project.id);
            gone_server_points(&known, s.rel, s.renamed, of_path)
        }
    };
    let mut points: Vec<HistoryPoint> = served
        .into_iter()
        .filter(|e| in_window(ms(e.timestamp_ms)))
        .map(|e| {
            let point = Point {
                source: PointSource::Server,
                id: e.id.clone(),
                time_ms: ms(e.timestamp_ms),
                rel: s.rel.to_owned(),
            };
            feed.meaning
                .insert(point.encode(), (true, Holds::of_server(e)));
            HistoryPoint {
                point: point.encode(),
                label: e.label.clone(),
                source: PointSource::Server,
                size: e.size,
                time_ms: point.time_ms,
                content: keeps_text(&Held::Server(e)),
                group: None,
                old_path: old_path.clone(),
            }
        })
        .collect();
    points.extend(
        copies
            .iter()
            .filter(|c| c.path == s.rel && c.kind != "folder" && in_window(c.time_ms))
            .map(|c| {
                let h = HistoryPoint {
                    old_path: old_path.clone(),
                    ..copy_point(c)
                };
                feed.meaning
                    .insert(h.point.clone(), (after_a_change(c), Holds::of_copy(c)));
                h
            }),
    );
    let commits: Vec<Commit> = call.invoke_as(&Command::VcsLog {
        repo: project.abs_root.clone(),
        query: devtab_server_client::commands::LogQuery::file(resolved.abs.clone(), 100),
    })?;
    let ranks = child_first(&commits);
    let mut commit_rank: HashMap<String, usize> = HashMap::new();
    points.extend(commits.into_iter().filter_map(|c| {
        let rev = Rev::commit(&c.id)?;
        let point = Point {
            source: PointSource::Commit,
            id: c.id.to_ascii_lowercase(),
            time_ms: ms(c.time_ms),
            rel: s.rel.to_owned(),
        };
        if !in_window(point.time_ms) {
            return None;
        }
        let encoded = point.encode();
        if let Some(rank) = ranks.get(&point.id) {
            commit_rank.insert(encoded.clone(), *rank);
        }
        Some(HistoryPoint {
            point: encoded,
            label: c.summary,
            source: PointSource::Commit,
            size: 0,
            time_ms: point.time_ms,
            content: commit_keeps_text(call, &project.abs_root, &resolved.abs, rev),
            group: None,
            old_path: old_path.clone(),
        })
    }));
    // Newest first; within one millisecond the companion's copies, then the commits child before parent, then the
    // server's points (each kind's points start with a letter of its own).
    let rank = |p: &HistoryPoint| commit_rank.get(&p.point).copied();
    points.sort_by(|a, b| {
        b.time_ms
            .cmp(&a.time_ms)
            .then_with(|| match (rank(a), rank(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                _ => a.point.cmp(&b.point),
            })
    });
    points.dedup_by(|a, b| a.point == b.point);
    feed.points.extend(points);
    Ok(())
}

fn junction(j: &renames::Junction) -> RenameJunction {
    RenameJunction {
        time_ms: j.time_ms,
        from: j.from.clone(),
        to: j.to.clone(),
        folder: j.folder.as_ref().map(|(from, to)| FolderRename {
            from: from.clone(),
            to: to.clone(),
        }),
    }
}

/// `history.file`: the points of the path. With `renames: true` the file's history goes on across the renames the
/// page made — each earlier path's points in its stretch of time, with `oldPath` — and says where it crosses them;
/// whatever was asked, the newest rename that brought the file to the path (`renamedFrom`).
pub fn file(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryFileParams = params(raw)?;
    let project = call.project()?;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    let now = path_now(&project.root, &rel)?;
    let asked = now.resolved().canonical_rel.clone();
    let links = call.sup.history.renames(&call.sup, &project.id);
    let chain = renames::chain(&links, &asked);
    let follow = p.renames == Some(true);
    let copies = call.sup.history.points(&call.sup, &project.id);
    let mut feed = Feed::default();
    if follow {
        for (i, segment) in chain.segments.iter().enumerate() {
            if i == 0 {
                let s = Stretch {
                    rel: &asked,
                    at: &now,
                    window: Some(segment),
                    earlier: false,
                    renamed: None,
                };
                add_stretch(call, project, &copies, &s, &mut feed)?;
                continue;
            }
            // An earlier path: gone with its folder, or a file there now (one that came later has its own history,
            // cut off by the window); a symlink or a folder there serves nothing (S6).
            let Some(at) = paths::parse(&segment.path, &call.sup.limits)
                .ok()
                .and_then(|r| path_now_or_moved(&project.root, &r).ok())
                .filter(|at| at.resolved().canonical_rel == segment.path)
            else {
                continue;
            };
            let s = Stretch {
                rel: &segment.path,
                at: &at,
                window: Some(segment),
                earlier: segment.path != asked,
                renamed: renames::seen_regular(&links, &segment.path),
            };
            add_stretch(call, project, &copies, &s, &mut feed)?;
        }
    } else {
        let s = Stretch {
            rel: &asked,
            at: &now,
            window: None,
            earlier: false,
            renamed: None,
        };
        add_stretch(call, project, &copies, &s, &mut feed)?;
    }
    let marks = (p.marks == Some(true)).then(|| {
        let marks = call.sup.snapshots.marks(&project.id);
        feed_marks(
            &marks,
            &feed.points,
            &feed.meaning,
            matches!(now, PathNow::File(_)),
        )
    });
    to_value(&HistoryFile {
        points: feed.points,
        gaps: gaps(call, &project.id),
        marks,
        renames: follow.then(|| chain.junctions.iter().map(junction).collect()),
        renamed_away: chain.away.as_ref().filter(|_| follow).map(|a| RenamedAway {
            time_ms: a.time_ms,
            from: a.from.clone(),
            to: a.to.clone(),
        }),
        renamed_from: chain.junctions.first().map(junction),
    })
}

/// What a point of a file's feed holds of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// A version of it, as text (`content`).
    Text,
    /// No file: deleted, or not created yet.
    Absent,
    /// A version without its text (binary, above the text limit), or nothing known.
    NoText,
}

impl Holds {
    fn of_server(e: &HistoryEntry) -> Self {
        if e.label == "Deleted" {
            Holds::Absent
        } else if keeps_text(&Held::Server(e)) {
            Holds::Text
        } else {
            Holds::NoText
        }
    }

    fn of_copy(c: &store::Point) -> Self {
        if [
            crate::snapshots::watch::DELETED,
            crate::snapshots::reconcile::DELETED,
            "Before create",
        ]
        .contains(&c.label.as_str())
        {
            Holds::Absent
        } else if keeps_text(&Held::Copy(c)) {
            Holds::Text
        } else {
            Holds::NoText
        }
    }
}

/// Whether one of the companion's points holds the file after a change (the baseline, the reconciliation, the top-up,
/// the watching and its checks, "Saved" after a write from the page) rather than before a write from the page: by its
/// label, a copy before a write is one whose label begins with `Before ` (as retention tells them apart).
fn after_a_change(c: &store::Point) -> bool {
    !c.label.starts_with("Before ")
}

/// A point of a file's feed, for the file's state at a mark: when, whether it holds the file after a change (the
/// server's points, the companion's points but its copies before a write) or before a write (`Before …`), and what it
/// holds.
#[derive(Debug, Clone, Copy)]
pub struct FilePoint<'a> {
    pub time_ms: u64,
    pub after: bool,
    pub holds: Holds,
    pub point: &'a str,
}

/// The file at a mark's time (§4.5), from the feed's points but commits (`points`, in any order). A point of the
/// mark's millisecond is before the mark when it holds the file after a change, after it when it is a copy before a
/// write. The last point before the mark gives the state when it holds the file after a change; otherwise the first
/// point after it when it is a copy before a write (what was there until then); otherwise `now` when no point comes
/// after the mark and the file is there; otherwise `unknown`.
pub fn state_at(points: &[FilePoint], mark_ms: u64, file_now: bool) -> MarkState {
    let before_mark = |p: &FilePoint| p.time_ms < mark_ms || (p.time_ms == mark_ms && p.after);
    let last_before = points
        .iter()
        .filter(|p| before_mark(p))
        .max_by_key(|p| p.time_ms);
    let first_after = points
        .iter()
        .filter(|p| !before_mark(p))
        .min_by_key(|p| p.time_ms);
    let state = |p: &FilePoint| match p.holds {
        Holds::Text => MarkState::Version {
            point: p.point.to_owned(),
        },
        Holds::Absent => MarkState::Absent,
        Holds::NoText => MarkState::Unknown,
    };
    match (last_before, first_after) {
        (Some(p), _) if p.after => state(p),
        (_, Some(n)) if !n.after => state(n),
        (_, None) if file_now => MarkState::Now,
        _ => MarkState::Unknown,
    }
}

/// The marks of `history.file`: the feed's points but commits, with what each says about the file (`meaning`).
fn feed_marks(
    marks: &[store_marks::StoredMark],
    points: &[HistoryPoint],
    meaning: &HashMap<String, (bool, Holds)>,
    file_now: bool,
) -> Vec<FileMark> {
    let kept: Vec<FilePoint> = points
        .iter()
        .filter_map(|h| {
            let (after, holds) = *meaning.get(&h.point)?;
            Some(FilePoint {
                time_ms: h.time_ms,
                after,
                holds,
                point: &h.point,
            })
        })
        .collect();
    file_marks(marks, points, &kept, file_now)
}

/// The user marks a file's history reaches — a point of its feed (commits too) at or before each — newest first,
/// each with the file at its time.
fn file_marks(
    marks: &[store_marks::StoredMark],
    feed: &[HistoryPoint],
    kept: &[FilePoint],
    file_now: bool,
) -> Vec<FileMark> {
    let mut out: Vec<FileMark> = marks
        .iter()
        .filter_map(mark_of)
        .filter(|m| m.kind == MarkKind::User)
        .filter(|m| feed.iter().any(|p| p.time_ms <= m.time_ms))
        .map(|mark| FileMark {
            at: state_at(kept, mark.time_ms, file_now),
            mark,
        })
        .collect();
    out.sort_by(|a, b| {
        b.mark
            .time_ms
            .cmp(&a.mark.time_ms)
            .then_with(|| a.mark.id.cmp(&b.mark.id))
    });
    out
}

/// The place of each commit (by its lowercase id) in an order where a child always comes before its parents, and the
/// server's order decides where the parents do not. Commit times have whole seconds: without it, commits made in the
/// same second came in the order of their ids.
pub fn child_first(commits: &[Commit]) -> HashMap<String, usize> {
    let ids: Vec<String> = commits.iter().map(|c| c.id.to_ascii_lowercase()).collect();
    let index: HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let parents: Vec<Vec<usize>> = commits
        .iter()
        .map(|c| {
            c.parents
                .iter()
                .filter_map(|p| index.get(p.to_ascii_lowercase().as_str()).copied())
                .collect()
        })
        .collect();
    // How many listed children of each commit are not placed yet.
    let mut children = vec![0usize; ids.len()];
    for list in &parents {
        for &p in list {
            children[p] += 1;
        }
    }
    let mut placed = vec![false; ids.len()];
    let mut ranks = HashMap::new();
    for rank in 0..ids.len() {
        // A cycle cannot happen in git; if the server reported one, the first commit not placed goes next.
        let Some(next) = (0..ids.len())
            .find(|&i| !placed[i] && children[i] == 0)
            .or_else(|| (0..ids.len()).find(|&i| !placed[i]))
        else {
            break;
        };
        placed[next] = true;
        ranks.insert(ids[next].clone(), rank);
        for &p in &parents[next] {
            children[p] = children[p].saturating_sub(1);
        }
    }
    ranks
}

/// A page's position in `history.project`: after the point `point` at `time_ms` (newest first, then by point).
fn cursor_of(p: &ProjectPoint) -> String {
    format!("{}:{}", p.time_ms, p.point)
}

fn after_cursor(cursor: &str) -> Option<(u64, String)> {
    let (t, point) = cursor.split_once(':')?;
    if t.is_empty()
        || t.len() > 16
        || !t.bytes().all(|b| b.is_ascii_digit())
        || point.len() > 16_384
    {
        return None;
    }
    Some((t.parse().ok()?, point.to_owned()))
}

#[allow(clippy::too_many_lines)]
pub fn project(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryProjectParams = params(raw)?;
    let project = call.project()?;
    let max = u32::try_from(call.sup.limits.max_history_page).unwrap_or(500);
    let limit = p.limit.unwrap_or(max);
    if limit == 0 || limit > max {
        return Err(invalid_field("limit", "limit must be between 1 and 500"));
    }
    let after = match &p.cursor {
        None => None,
        Some(c) => Some(
            after_cursor(c)
                .ok_or_else(|| invalid_field("cursor", "not a cursor of this method"))?,
        ),
    };
    let dir: DirectoryHistory = call.invoke_as(&Command::HistoryListDir {
        path: project.abs_root.clone(),
    })?;
    let known = call.sup.history.known(&project.id);
    let follow = p.renames == Some(true);
    let links = if follow {
        call.sup.history.renames(&call.sup, &project.id)
    } else {
        Vec::new()
    };
    // S6 for every path, once: a regular file, gone, or neither.
    // The companion's copies also of a file whose folder is gone too (`moved`).
    let mut standing: HashMap<(String, bool), Option<bool>> = HashMap::new();
    let mut stands = |rel: &str, moved: bool| -> Option<bool> {
        *standing
            .entry((rel.to_owned(), moved))
            .or_insert_with(|| stands_now(&project.root, &call.sup.limits, rel, moved))
    };
    let mut by_path: HashMap<String, Vec<&HistoryEntry>> = HashMap::new();
    let cut = server_cut(&call.sup, &project.id);
    for e in dir
        .entries
        .iter()
        .filter(|e| snapshot(e) && before_cut(cut, e))
    {
        if let Some(rel) = paths::server_path_to_rel(&project.root, &e.path) {
            by_path.entry(rel).or_default().push(e);
        }
    }
    let mut all: Vec<ProjectPoint> = Vec::new();
    // The method that took each of the companion's points, for the groups.
    let mut methods: HashMap<String, String> = HashMap::new();
    let mut deleted: BTreeSet<String> = BTreeSet::new();
    for (rel, entries) in &by_path {
        let served: Vec<&HistoryEntry> = match stands(rel, false) {
            Some(true) => entries.clone(),
            Some(false) => {
                let served = gone_server_points(&known, rel, None, entries.iter().copied());
                if !served.is_empty() {
                    deleted.insert(rel.clone());
                }
                served
            }
            None => Vec::new(),
        };
        for e in served {
            let point = Point {
                source: PointSource::Server,
                id: e.id.clone(),
                time_ms: ms(e.timestamp_ms),
                rel: rel.clone(),
            };
            all.push(ProjectPoint {
                point: point.encode(),
                path: rel.clone(),
                label: e.label.clone(),
                source: PointSource::Server,
                size: e.size,
                time_ms: point.time_ms,
                content: keeps_text(&Held::Server(e)),
                group: None,
                renamed_to: None,
            });
        }
    }
    for c in call.sup.history.points(&call.sup, &project.id) {
        if c.kind == "folder" {
            continue;
        }
        match stands(&c.path, true) {
            Some(true) => {}
            // A gone file is listed with any point of the companion's, also one without content ("Deleted while
            // away"): its commits may still hold a version to restore.
            Some(false) => {
                deleted.insert(c.path.clone());
            }
            None => continue,
        }
        let renamed_to = if follow && c.label == store::BEFORE_RENAME {
            renames::renamed_to(&links, &c.path, c.time_ms).map(str::to_owned)
        } else {
            None
        };
        let point = ProjectPoint {
            renamed_to,
            ..copy_project_point(&c)
        };
        methods.insert(point.point.clone(), c.method.clone());
        all.push(point);
    }
    // A file the page renamed or moved away is not gone: its points are in the history of its new path.
    if follow {
        deleted.retain(|rel| !renames::renamed_away(&links, rel));
    }
    all.retain(|pt| p.since.is_none_or(|s| pt.time_ms >= s));
    all.sort_by(|a, b| b.time_ms.cmp(&a.time_ms).then(a.point.cmp(&b.point)));
    all.dedup_by(|a, b| a.point == b.point);
    let fold = p.groups == Some(true);
    let mut groups = Vec::new();
    if fold {
        (all, groups) = fold_groups(all, &methods);
    }
    if let Some((t, point)) = &after {
        all.retain(|pt| pt.time_ms < *t || (pt.time_ms == *t && pt.point > *point));
    }
    let more = all.len() > limit as usize;
    all.truncate(limit as usize);
    let next = if more {
        all.last().map(cursor_of)
    } else {
        None
    };
    let (lo, hi) = window(p.cursor.as_deref(), next.as_deref());
    let groups = fold.then(|| {
        groups
            .into_iter()
            .filter(|g| g.time_ms >= lo && hi.is_none_or(|hi| g.time_ms < hi))
            .collect()
    });
    let marks = (p.marks == Some(true)).then(|| {
        let mut marks: Vec<Mark> = call
            .sup
            .snapshots
            .marks(&project.id)
            .iter()
            .filter(|m| {
                m.time_ms >= lo
                    && hi.is_none_or(|hi| m.time_ms < hi)
                    && p.since.is_none_or(|s| m.time_ms >= s)
            })
            .filter_map(mark_of)
            .collect();
        marks.sort_by(|a, b| b.time_ms.cmp(&a.time_ms).then_with(|| a.id.cmp(&b.id)));
        marks
    });
    to_value(&HistoryProject {
        points: all,
        next,
        deleted: deleted.into_iter().collect(),
        marks,
        groups,
    })
}

/// Whether S6 serves the points of `rel` now: `Some(true)` for a regular file inside the root, `Some(false)` for a
/// path that is gone, `None` for neither (a symlink, a folder, a way out of the root, a path not in its canonical form).
/// With `moved` (for the companion's copies, which never hold a symlink's target), a path whose folder is gone too —
/// a folder deleted or renamed with its files — is gone; otherwise the folders on its way must be there.
fn stands_now(root: &std::path::Path, limits: &Limits, rel: &str, moved: bool) -> Option<bool> {
    let parsed: RelPath = paths::parse(rel, limits).ok()?;
    let now = if moved {
        path_now_or_moved(root, &parsed)
    } else {
        path_now(root, &parsed)
    };
    match now.ok()? {
        PathNow::File(r) => (r.canonical_rel == rel).then_some(true),
        PathNow::Gone(r) => (r.canonical_rel == rel).then_some(false),
    }
}

/// A point of the project's feed of one of the companion's copies.
fn copy_project_point(c: &store::Point) -> ProjectPoint {
    let h = copy_point(c);
    ProjectPoint {
        point: h.point,
        path: c.path.clone(),
        label: h.label,
        source: PointSource::Companion,
        size: h.size,
        time_ms: h.time_ms,
        content: h.content,
        group: h.group,
        renamed_to: None,
    }
}

/// The groups a page of `history.project` folds (`groups: true`): the companion's points of one action (the same
/// `group` and time) with two served points or more become one entry, and none of them stays among the points; a
/// group with one stays a point. `methods` names the method that took each of the companion's points. The points left,
/// in their order, and the groups, newest first (by name within a millisecond).
fn fold_groups(
    points: Vec<ProjectPoint>,
    methods: &HashMap<String, String>,
) -> (Vec<ProjectPoint>, Vec<GroupSummary>) {
    let mut members: HashMap<(String, u64), Vec<&ProjectPoint>> = HashMap::new();
    for p in &points {
        if let (PointSource::Companion, Some(group)) = (p.source, &p.group) {
            members
                .entry((group.clone(), p.time_ms))
                .or_default()
                .push(p);
        }
    }
    members.retain(|_, m| m.len() >= 2);
    let mut groups: Vec<GroupSummary> = members
        .iter()
        .map(|((group, time_ms), m)| {
            let mut m = m.clone();
            m.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.point.cmp(&b.point)));
            let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            GroupSummary {
                group: group.clone(),
                time_ms: *time_ms,
                label: m[0].label.clone(),
                action: methods.get(&m[0].point).cloned().unwrap_or_default(),
                files: count(m.len()),
                with_text: count(m.iter().filter(|p| p.content).count()),
                paths: m.iter().take(3).map(|p| p.path.clone()).collect(),
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        b.time_ms
            .cmp(&a.time_ms)
            .then_with(|| a.group.cmp(&b.group))
    });
    let folded: std::collections::HashSet<(String, u64)> = members.into_keys().collect();
    let left = points
        .into_iter()
        .filter(|p| {
            p.source != PointSource::Companion
                || p.group
                    .as_ref()
                    .is_none_or(|g| !folded.contains(&(g.clone(), p.time_ms)))
        })
        .collect();
    (left, groups)
}

/// The longest name of a group `history.group` takes, in bytes.
const MAX_GROUP_BYTES: usize = 8192;

/// `history.group`: the points of one group of the companion's copies, as `history.project` serves them (S6), by path
/// and then by point, page by page. Only the companion's store is read; the server is not asked.
pub fn group(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryGroupParams = params(raw)?;
    if p.group.len() > MAX_GROUP_BYTES {
        return Err(invalid_field(
            "group",
            "a group's name is at most 8192 bytes",
        ));
    }
    let project = call.project()?;
    let max = u32::try_from(call.sup.limits.max_history_page).unwrap_or(500);
    let limit = p.limit.unwrap_or(max);
    if limit == 0 || limit > max {
        return Err(invalid_field("limit", "limit must be between 1 and 500"));
    }
    let mut points: Vec<ProjectPoint> = call
        .sup
        .history
        .points(&call.sup, &project.id)
        .iter()
        .filter(|c| {
            c.kind != "folder"
                && c.time_ms == p.group_time_ms
                && c.group.as_deref() == Some(p.group.as_str())
                && stands_now(&project.root, &call.sup.limits, &c.path, true).is_some()
        })
        .map(copy_project_point)
        .collect();
    points.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.point.cmp(&b.point)));
    points.dedup_by(|a, b| a.point == b.point);
    if points.is_empty() {
        return Err(ErrorBody::new(
            ErrorCode::NotFound,
            "no such group of copies in the project's history",
        ));
    }
    let start = match &p.cursor {
        None => 0,
        Some(c) => {
            points
                .iter()
                .position(|x| &x.point == c)
                .ok_or_else(|| invalid_field("cursor", "not a cursor of this group"))?
                + 1
        }
    };
    let files = u32::try_from(points.len()).unwrap_or(u32::MAX);
    let page: Vec<ProjectPoint> = points
        .into_iter()
        .skip(start)
        .take(limit as usize)
        .collect();
    let next = if start + page.len() < files as usize {
        page.last().map(|x| x.point.clone())
    } else {
        None
    };
    to_value(&HistoryGroup {
        points: page,
        next,
        files,
    })
}

/// The window of times a page of `history.project` takes its marks from: at or above the time of `next` (every
/// older one on the last page, `next` null) and below the time of `cursor` (no bound on the first page). So each
/// mark comes on exactly one page, and the last page takes every older one.
fn window(cursor: Option<&str>, next: Option<&str>) -> (u64, Option<u64>) {
    let time = |c: Option<&str>| c.and_then(after_cursor).map(|(t, _)| t);
    (time(next).unwrap_or(0), time(cursor))
}

/// `history.changed`, without data, to the pages subscribed to the project: its marks changed.
pub fn tell_history_changed(sup: &Arc<Supervisor>, project: &str) {
    if let Ok(data) = serde_json::to_value(HistoryChanged::default()) {
        sup.hub.publish(project, "history.changed", data);
    }
}

/// The companion's own git operation the page asked for, as a mark of kind `system` (§4.5): its operation, the
/// English words `devtab history labels` and a page that does not know the operation show, and what it was done on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemMark {
    pub operation: &'static str,
    pub name: String,
    pub sha: Option<String>,
    pub branch: Option<String>,
    pub from: Option<String>,
    pub remote: Option<String>,
    pub commits: Option<u32>,
}

/// A commit's short id: its first 7 characters.
fn short_sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// "commit" for one, "commits" for any other number.
fn commits_word(n: u32) -> &'static str {
    if n == 1 { "commit" } else { "commits" }
}

impl SystemMark {
    fn of(operation: &'static str, name: String) -> Self {
        Self {
            operation,
            name,
            sha: None,
            branch: None,
            from: None,
            remote: None,
            commits: None,
        }
    }

    /// A commit made (`sha`), on `branch` (none on a detached HEAD).
    pub fn commit(sha: &str, branch: Option<String>) -> Self {
        let name = match &branch {
            Some(b) => format!("Commit {} to {b}", short_sha(sha)),
            None => format!("Commit {}", short_sha(sha)),
        };
        Self {
            sha: Some(sha.to_owned()),
            branch,
            ..Self::of("commit", name)
        }
    }

    /// The commit `sha` taken back, on `branch`.
    pub fn undo_commit(sha: &str, branch: Option<String>) -> Self {
        Self {
            sha: Some(sha.to_owned()),
            branch,
            ..Self::of("undo-commit", format!("Undo commit {}", short_sha(sha)))
        }
    }

    /// `commits` commits of the branch `from` pushed to `target` on `remote`; HEAD was `sha`.
    pub fn push(sha: Option<String>, remote: &str, target: &str, from: &str, commits: u32) -> Self {
        let name = if commits == 0 {
            format!("Push to {remote}/{target}")
        } else {
            format!(
                "Push of {commits} {} to {remote}/{target}",
                commits_word(commits)
            )
        };
        Self {
            sha,
            branch: Some(target.to_owned()),
            from: Some(from.to_owned()),
            remote: Some(remote.to_owned()),
            commits: Some(commits),
            ..Self::of("push", name)
        }
    }

    /// `commits` commits of `upstream` brought to `branch`, now at `sha`.
    pub fn pull(sha: &str, branch: &str, upstream: &str, commits: u32) -> Self {
        let name = format!(
            "Pull of {commits} {} from {upstream}",
            commits_word(commits)
        );
        Self {
            sha: Some(sha.to_owned()),
            branch: Some(branch.to_owned()),
            from: Some(upstream.to_owned()),
            commits: Some(commits),
            ..Self::of("pull", name)
        }
    }

    /// A switch from `from` (the branch left, or HEAD's short commit) to the branch `to`, now at `sha`.
    pub fn checkout(sha: Option<String>, from: &str, to: &str) -> Self {
        Self {
            sha,
            branch: Some(to.to_owned()),
            from: Some(from.to_owned()),
            ..Self::of("checkout", format!("Checkout {from} \u{2192} {to}"))
        }
    }
}

/// Puts the mark of the companion's own git operation, which succeeded, in the project's history, with the time of
/// now (after the operation). The operation's answer does not change: a mark the project's limit leaves out, or that
/// cannot be written, is skipped and logged without a name. A mark put is told to the subscribed pages after the
/// answer (`history.changed`). The journal is not touched: the operation's own line is there.
pub fn mark_operation(call: &Call, project: &crate::state::ProjectCtx, mark: &SystemMark) {
    let sup = &call.sup;
    let time_ms = sup.clock.now_ms();
    let make = |id| store_marks::StoredMark {
        id,
        time_ms,
        kind: "system".into(),
        name: mark.name.clone(),
        operation: Some(mark.operation.to_owned()),
        sha: mark.sha.clone().filter(|s| !s.is_empty()),
        branch: mark.branch.clone(),
        from: mark.from.clone(),
        remote: mark.remote.clone(),
        commits: mark.commits,
    };
    if sup
        .snapshots
        .put_mark(&project.id, &make, sup.limits.max_marks)
        .is_ok()
    {
        let sup = sup.clone();
        let id = project.id.clone();
        call.after_reply(move || tell_history_changed(&sup, &id));
    } else {
        tracing::warn!("{}: the mark of the operation was not kept", call.rule.name);
    }
}

pub fn content(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PointParams = params(raw)?;
    let point =
        Point::decode(&p.point).ok_or_else(|| invalid_field("point", "not a history point"))?;
    let text = point_text(call, &point)?;
    let leaf = point.rel.rsplit('/').next().ok_or_else(internal)?;
    to_value(&HistoryContent {
        text,
        secret: call.sup.secret_names().is_secret(leaf),
    })
}

fn check_hash(hash: &str) -> Result<(), ErrorBody> {
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(invalid_field(
            "currentHash",
            "a hash is 64 lowercase hexadecimal characters, as file.read gives it",
        ))
    }
}

/// `history.restore` (§7.6): the file becomes the point's version, through the write policy, after a copy "Before
/// restore" of what is there. Only in a writable project (the dispatcher answers `not-mine` first).
pub fn restore(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    use super::files_write::{RestoreText, restore_new, restore_over, rules};
    let p: RestoreParams = params(raw)?;
    if let Some(h) = &p.current_hash {
        check_hash(h)?;
    }
    let point =
        Point::decode(&p.point).ok_or_else(|| invalid_field("point", "not a history point"))?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = crate::state::lock(&sup.write_lock);
    let rel = paths::parse(&p.path, &sup.limits)?;
    let target_now = path_now(&project.root, &rel)?;
    // The file's own point, or one of an earlier path of it (written into the file as it is named now).
    let links = sup.history.renames(sup, &project.id);
    if !renames::belongs(
        &links,
        &target_now.resolved().canonical_rel,
        &point.rel,
        point.time_ms,
    ) {
        return Err(ErrorBody::new(
            ErrorCode::NotFound,
            "the point is not one of this file's",
        ));
    }
    let (content, _) = point_content(call, &point)?;
    let what = match content {
        Content::Text(t) => RestoreText::Text(t),
        Content::Bytes(b) => RestoreText::Copy(b),
    };
    let rules = rules(call, project);
    let (hash, before, protected) = match target_now {
        PathNow::File(_) => {
            let target = rules.existing(&p.path)?;
            let (hash, before) =
                restore_over(call, project, &target, p.current_hash.as_deref(), &what)?;
            (hash, Some(before), target.protected)
        }
        PathNow::Gone(_) => {
            let target = rules.new_path(&p.path, true)?;
            if target.existing.is_some() || p.current_hash.is_some() {
                return Err(ErrorBody::new(
                    ErrorCode::Conflict,
                    "the file changed on disk since it was read; nothing was written",
                )
                .with_data(json!({"currentHash": null})));
            }
            let hash = restore_new(call, project, &target, &what)?;
            (hash, None, target.protected)
        }
    };
    to_value(&Restored {
        restored: p.point,
        before,
        hash,
        protected,
    })
}

/// `history.requestPurge`: asks the person (the page cannot answer), then removes the project's local history —
/// the server's and the companion's — and opens the project again.
pub fn request_purge(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let id = call.project()?.id.clone();
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
    let confirmer = call.sup.browser_confirmer();
    let ctx = Ctx {
        caller: Caller::Browser,
        confirmer: confirmer.as_ref(),
        cancel: &call.cancel,
        profiles: Vec::new(),
    };
    call.sup
        .purge_history(&id, &ctx, false)
        .map_err(ChangeError::for_page)?;
    call.journal_skip();
    to_value(&Empty {})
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
        for id in ["cd".repeat(32), "none".to_owned()] {
            let c = Point {
                source: PointSource::Companion,
                id,
                time_ms: 5,
                rel: "src/app.txt".into(),
            };
            assert_eq!(Point::decode(&c.encode()).unwrap(), c);
        }
        for bad in [
            "",
            "x:ab@1:61",
            "s:zz@1:61",
            "s:abcdefg@x:61",
            "s:abcdefg@1:6",
            "s:abcdefg@1:",
            "s:abcdefg@1:zz",
            "s:ABCDEFG@1:61",
            "c:abcdefg@1:61",
            "c:None@1:61",
            "s:none@1:61",
        ] {
            assert!(Point::decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_point_keeps_text_when_it_names_a_version_of_the_file() {
        let entry = |id: &str, kind: Option<&str>| HistoryEntry {
            id: id.into(),
            path: "/r/a.txt".into(),
            timestamp_ms: Some(1.0),
            label: "Saved".into(),
            size: 1,
            kind: kind.map(str::to_owned),
        };
        assert!(keeps_text(&Held::Server(&entry(&"a".repeat(64), None))));
        assert!(!keeps_text(&Held::Server(&entry("", None))));
        assert!(!keeps_text(&Held::Server(&entry("ab", Some("label")))));
        let copy = |sha: Option<&str>, kind: &str| store::Point {
            point: String::new(),
            time_ms: 1,
            path: "a.txt".into(),
            label: "Before rename".into(),
            method: "file.rename".into(),
            kind: kind.into(),
            sha256: sha.map(str::to_owned),
            size: None,
            group: None,
        };
        assert!(keeps_text(&Held::Copy(&copy(Some("cd"), "file"))));
        // Before a write of a binary file or one above the text limit, and a moment without a file.
        assert!(!keeps_text(&Held::Copy(&copy(None, "file"))));
        assert!(!keeps_text(&Held::Copy(&copy(None, "none"))));
        assert!(!keeps_text(&Held::Copy(&copy(None, "folder"))));
        let folder: Vec<String> = ["src/a.txt", "src/b.txt", "src/a.txt.d/", "src/sub/"]
            .map(str::to_owned)
            .to_vec();
        for (entries, name, kept) in [
            (Some(folder.as_slice()), "a.txt", true),
            (Some(folder.as_slice()), "b.txt", true),
            // Not in the commit (the commit that deleted it), a folder of that name, a longer name.
            (Some(folder.as_slice()), "c.txt", false),
            (Some(folder.as_slice()), "sub", false),
            (Some(folder.as_slice()), "a.txt.d", false),
            (Some(&[][..]), "a.txt", false),
            // The commit has no such folder.
            (None, "a.txt", false),
        ] {
            assert_eq!(
                keeps_text(&Held::Commit { entries, name }),
                kept,
                "{name} in {entries:?}"
            );
        }
    }

    #[test]
    fn copies_read_as_utf_8_or_windows_1252_with_newlines() {
        assert_eq!(
            copy_text(b"\xEF\xBB\xBFa\r\nb\rc\n"),
            ("a\nb\nc\n".into(), true)
        );
        assert_eq!(
            copy_text(b"caf\xe9 \x80\x81\n"),
            ("café €\u{81}\n".into(), false)
        );
    }

    #[test]
    fn a_copy_holds_the_file_after_a_change_unless_its_label_says_before_a_write() {
        let copy = |label: &str, method: &str, sha: Option<&str>| store::Point {
            point: String::new(),
            time_ms: 1,
            path: "a.txt".into(),
            label: label.into(),
            method: method.into(),
            kind: if sha.is_some() { "file" } else { "none" }.into(),
            sha256: sha.map(str::to_owned),
            size: None,
            group: None,
        };
        let text = Some("cd");
        // Every label the companion writes: (label, method, content, after a change, what it holds).
        for (label, method, sha, after, holds) in [
            (
                "Uncommitted when added",
                "baseline",
                text,
                true,
                Holds::Text,
            ),
            (
                "Uncommitted when made writable",
                "baseline",
                text,
                true,
                Holds::Text,
            ),
            ("Changed while away", "reconcile", text, true, Holds::Text),
            ("Deleted while away", "reconcile", None, true, Holds::Absent),
            ("External change", "top-up", text, true, Holds::Text),
            ("Before save", "file.save", text, false, Holds::Text),
            ("Before edit", "file.save", text, false, Holds::Text),
            ("Before create", "file.create", None, false, Holds::Absent),
            (
                "Before restore",
                "history.restore",
                text,
                false,
                Holds::Text,
            ),
            ("Before rename", "file.rename", text, false, Holds::Text),
            ("Before delete", "file.delete", None, false, Holds::NoText),
            ("Before rollback", "git.rollback", text, false, Holds::Text),
            ("Before checkout", "git.switch", text, false, Holds::Text),
            // The companion's own watching.
            ("External change", "watch", text, true, Holds::Text),
            ("External change", "check", None, true, Holds::NoText),
            ("Deleted", "watch", None, true, Holds::Absent),
            ("Deleted", "check", None, true, Holds::Absent),
            ("Saved", "file.save", text, true, Holds::Text),
        ] {
            let c = copy(label, method, sha);
            assert_eq!(
                (after_a_change(&c), Holds::of_copy(&c)),
                (after, holds),
                "{label} ({method})"
            );
        }
        // A file deleted outside before a mark is no file at the mark.
        let deleted = copy("Deleted", "watch", None);
        let point = FilePoint {
            time_ms: 90,
            after: after_a_change(&deleted),
            holds: Holds::of_copy(&deleted),
            point: "C",
        };
        assert_eq!(state_at(&[point], 100, false), MarkState::Absent);
    }

    #[test]
    fn the_state_at_a_mark_follows_the_points_before_and_after_it() {
        // M = 100; S: the server's point (the file after a change), C: one of the companion's copies.
        let saved = |t: u64| FilePoint {
            time_ms: t,
            after: true,
            holds: Holds::Text,
            point: "S",
        };
        let before_save = |t: u64| FilePoint {
            time_ms: t,
            after: false,
            holds: Holds::Text,
            point: "C",
        };
        let named = |p: FilePoint<'static>, point: &'static str| FilePoint { point, ..p };
        let version = |point: &str| MarkState::Version {
            point: point.to_owned(),
        };
        let rows: Vec<(&str, Vec<FilePoint>, bool, MarkState)> = vec![
            ("S Saved@90", vec![saved(90)], true, version("S")),
            (
                "C Before save@90; S Saved@91",
                vec![before_save(90), named(saved(91), "S91")],
                true,
                version("S91"),
            ),
            (
                "C Before save@90; C Before save@150 (the server did not write)",
                vec![before_save(90), named(before_save(150), "C150")],
                true,
                version("C150"),
            ),
            (
                "C Before save@90, nothing after, the file is there",
                vec![before_save(90)],
                true,
                MarkState::Now,
            ),
            (
                "C Before save@90, nothing after, the file is gone without a point",
                vec![before_save(90)],
                false,
                MarkState::Unknown,
            ),
            (
                "C Before save@100: a copy before a write in the mark's millisecond is after it",
                vec![named(before_save(100), "C100")],
                true,
                version("C100"),
            ),
            (
                "S Saved@100; C Before save@130: the file after a change in the mark's millisecond is before it",
                vec![named(saved(100), "S100"), before_save(130)],
                true,
                version("S100"),
            ),
            (
                "C Before create@120",
                vec![FilePoint {
                    holds: Holds::Absent,
                    ..before_save(120)
                }],
                true,
                MarkState::Absent,
            ),
            (
                "S Deleted@80",
                vec![FilePoint {
                    holds: Holds::Absent,
                    ..saved(80)
                }],
                false,
                MarkState::Absent,
            ),
            (
                "C Changed while away@95, binary",
                vec![FilePoint {
                    holds: Holds::NoText,
                    ..saved(95)
                }],
                true,
                MarkState::Unknown,
            ),
            (
                "C Before save@90; C Changed while away@130",
                vec![before_save(90), saved(130)],
                true,
                MarkState::Unknown,
            ),
            (
                "nothing before the mark; C Before save@130",
                vec![named(before_save(130), "C130")],
                true,
                version("C130"),
            ),
        ];
        for (row, points, file_now, expected) in rows {
            assert_eq!(state_at(&points, 100, file_now), expected, "{row}");
            // The order the points come in does not matter.
            let reversed: Vec<FilePoint> = points.iter().rev().copied().collect();
            assert_eq!(state_at(&reversed, 100, file_now), expected, "{row}");
        }
    }

    #[test]
    fn a_mark_shows_in_a_file_s_history_once_the_file_has_a_point_before_it() {
        let mark = |id: &str, time_ms: u64, kind: &str| store_marks::StoredMark {
            id: id.into(),
            time_ms,
            kind: kind.into(),
            name: id.into(),
            operation: (kind == "system").then(|| "commit".to_owned()),
            sha: None,
            branch: None,
            from: None,
            remote: None,
            commits: None,
        };
        let point = |time_ms: u64, source: PointSource| HistoryPoint {
            point: format!("{time_ms}"),
            label: String::new(),
            source,
            size: 0,
            time_ms,
            content: true,
            group: None,
            old_path: None,
        };
        // A commit at 50 counts for showing a mark, not for the file's state; a copy before a write at 200.
        let feed = vec![
            point(200, PointSource::Companion),
            point(50, PointSource::Commit),
        ];
        let kept = [FilePoint {
            time_ms: 200,
            after: false,
            holds: Holds::Text,
            point: "200",
        }];
        let marks = [
            mark("m_aaaaaaaaaa", 40, "user"),
            mark("m_bbbbbbbbbb", 50, "user"),
            mark("m_cccccccccc", 300, "user"),
            mark("m_dddddddddd", 120, "system"),
        ];
        let shown: Vec<(String, MarkState)> = file_marks(&marks, &feed, &kept, true)
            .into_iter()
            .map(|m| (m.mark.id, m.at))
            .collect();
        assert_eq!(
            shown,
            [
                ("m_cccccccccc".to_owned(), MarkState::Now),
                (
                    "m_bbbbbbbbbb".to_owned(),
                    MarkState::Version {
                        point: "200".into()
                    }
                ),
            ]
        );
        // No point at all: no mark.
        assert!(file_marks(&marks, &[], &[], true).is_empty());
    }

    #[test]
    fn a_group_with_two_served_points_folds_and_one_with_one_stays_a_point() {
        let point = |name: &str, path: &str, time_ms: u64, group: Option<&str>| ProjectPoint {
            point: format!("c:{name}"),
            path: path.into(),
            label: "Before delete".into(),
            source: PointSource::Companion,
            size: 1,
            time_ms,
            content: name != "bin",
            group: group.map(str::to_owned),
            renamed_to: None,
        };
        let folder = "Before deleting the folder src";
        let rollback = "Before discarding changes";
        let points = vec![
            point("save", "a.txt", 900, None),
            point("c", "src/c.txt", 500, Some(folder)),
            point("bin", "src/b.bin", 500, Some(folder)),
            point("a", "src/a.txt", 500, Some(folder)),
            point("d", "src/d.txt", 500, Some(folder)),
            // A group with one point served (its other paths are symlinks now, say).
            point("one", "x.txt", 400, Some(rollback)),
            // The same name at another time is another group.
            point("y1", "y.txt", 300, Some(rollback)),
            point("y2", "z.txt", 300, Some(rollback)),
            // The server's points never fold.
            ProjectPoint {
                source: PointSource::Server,
                ..point("s", "src/a.txt", 500, None)
            },
        ];
        let methods: HashMap<String, String> = points
            .iter()
            .map(|p| {
                let method = if p.group.as_deref() == Some(folder) {
                    "file.delete"
                } else {
                    "git.rollback"
                };
                (p.point.clone(), method.to_owned())
            })
            .collect();
        let (left, groups) = fold_groups(points, &methods);
        let left: Vec<&str> = left.iter().map(|p| p.point.as_str()).collect();
        assert_eq!(left, ["c:save", "c:one", "c:s"]);
        assert_eq!(
            groups,
            [
                GroupSummary {
                    group: folder.into(),
                    time_ms: 500,
                    label: "Before delete".into(),
                    action: "file.delete".into(),
                    files: 4,
                    with_text: 3,
                    paths: vec!["src/a.txt".into(), "src/b.bin".into(), "src/c.txt".into()],
                },
                GroupSummary {
                    group: rollback.into(),
                    time_ms: 300,
                    label: "Before delete".into(),
                    action: "git.rollback".into(),
                    files: 2,
                    with_text: 2,
                    paths: vec!["y.txt".into(), "z.txt".into()],
                },
            ]
        );
    }

    #[test]
    fn a_page_s_window_takes_every_mark_once() {
        assert_eq!(window(None, None), (0, None));
        assert_eq!(window(None, Some("1000:c:x")), (1000, None));
        assert_eq!(window(Some("1000:c:x"), Some("900:c:y")), (900, Some(1000)));
        assert_eq!(window(Some("900:c:y"), None), (0, Some(900)));
        // Points 1000, 900 and 800, two a page; marks 1000, 950, 900, 850 and 100.
        let points = [1000u64, 900, 800];
        let marks = [1000u64, 950, 900, 850, 100];
        let mut pages: Vec<Vec<u64>> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut start = 0;
        loop {
            let end = (start + 2).min(points.len());
            let next = (end < points.len()).then(|| format!("{}:c:p", points[end - 1]));
            let (lo, hi) = window(cursor.as_deref(), next.as_deref());
            pages.push(
                marks
                    .iter()
                    .copied()
                    .filter(|t| *t >= lo && hi.is_none_or(|hi| *t < hi))
                    .collect(),
            );
            if next.is_none() {
                break;
            }
            cursor = next;
            start = end;
        }
        assert_eq!(pages, [vec![1000, 950, 900], vec![850, 100]]);
        // One a page: three pages, each mark on exactly one.
        let one_a_page = [
            window(None, Some("1000:c:a")),
            window(Some("1000:c:a"), Some("900:c:b")),
            window(Some("900:c:b"), None),
        ];
        for t in marks {
            let on = one_a_page
                .iter()
                .filter(|(lo, hi)| t >= *lo && hi.is_none_or(|hi| t < hi))
                .count();
            assert_eq!(on, 1, "{t}");
        }
        // A cursor that is not one is no bound.
        assert_eq!(window(Some("x"), None), (0, None));
    }

    #[test]
    fn commits_of_one_second_come_child_first_whatever_their_ids() {
        let commit = |id: &str, parents: &[&str]| Commit {
            id: id.to_owned(),
            summary: String::new(),
            time_ms: Some(1000.0),
            parents: parents.iter().map(|p| (*p).to_owned()).collect(),
        };
        // The server listed the parent first: the child still comes first.
        let ranks = child_first(&[commit("AAAA", &[]), commit("ffff", &["aaaa"])]);
        assert!(ranks["ffff"] < ranks["aaaa"], "{ranks:?}");
        // A chain c → b → a listed in any order.
        let ranks = child_first(&[
            commit("bb", &["aa"]),
            commit("aa", &[]),
            commit("cc", &["bb"]),
        ]);
        assert_eq!((ranks["cc"], ranks["bb"], ranks["aa"]), (0, 1, 2));
        // Unrelated commits (a parent not in the list): the server's order.
        let ranks = child_first(&[commit("ff", &["00"]), commit("11", &["22"])]);
        assert!(ranks["ff"] < ranks["11"]);
        // A cycle the server should never report ends without looping.
        assert_eq!(
            child_first(&[commit("aa", &["bb"]), commit("bb", &["aa"])]).len(),
            2
        );
    }
}
