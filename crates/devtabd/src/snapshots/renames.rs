//! A file's history across the renames and moves the page made (`file.rename`): one link a rename, "the history of
//! `to` goes on with the points of `from` up to the rename", kept in `snapshots/<project id>/renames.jsonl` in the
//! order it was made. A rename made elsewhere (a terminal, another program) has no link and is never guessed.
//!
//! [`chain`] walks a path's links back, newest first: each link that brought the file to the path (incoming) adds the
//! old path, with the stretch of time its points belong to the file; a link that took an earlier file away from the
//! path (outgoing) ends the walk — the points before it went with that file. Links are compared by their time, then
//! by their order in the file. No input or output here; the store reads and writes the file.

use serde::{Deserialize, Serialize};

/// Most renames a file's history is followed back across.
pub const MAX_HOPS: usize = 32;
/// Most links a project keeps; a new one above it drops the oldest.
pub const MAX_RENAMES: usize = 10_000;

/// A rename or move the page made through the companion (`file.rename`): the history of `to` goes on with the points
/// of `from` up to `time_ms`. One line of `renames.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rename {
    /// The same time as the copy "Before rename" of `from` (its anchor).
    pub time_ms: u64,
    /// Canonical paths relative to the root, `/` between segments.
    pub from: String,
    pub to: String,
    /// `file` or `folder`.
    pub kind: String,
    /// What renamed it: `file.rename`.
    pub method: String,
    /// A folder's regular files at the rename, relative to the folder; empty for a file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// Where a stretch of a path's points starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// No lower bound.
    Open,
    /// At or after this time: the file came to the path then (an incoming link).
    From(u64),
    /// After this time: an earlier file went away from the path then (an outgoing link).
    After(u64),
}

/// The points of `path` that belong to the file: those in the window of time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub path: String,
    pub since: Since,
    /// At or before this time; no upper bound when `None`.
    pub until: Option<u64>,
}

impl Segment {
    /// Whether a point of the segment's path taken at `time_ms` is in its window.
    pub fn holds(&self, time_ms: u64) -> bool {
        let after = match self.since {
            Since::Open => true,
            Since::From(t) => time_ms >= t,
            Since::After(t) => time_ms > t,
        };
        after && self.until.is_none_or(|u| time_ms <= u)
    }
}

/// Where the history crosses a rename: the points at or after `time_ms` are of `to`, those at or before it of `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Junction {
    pub time_ms: u64,
    pub from: String,
    pub to: String,
    /// The folder's paths before and after, when the file moved with its folder.
    pub folder: Option<(String, String)>,
}

/// The path's earlier points went with a file renamed or moved away from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away {
    pub time_ms: u64,
    pub from: String,
    pub to: String,
}

/// A path's history across the renames: its stretches and junctions, newest first, and where its earlier points
/// went, if they did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub segments: Vec<Segment>,
    pub junctions: Vec<Junction>,
    pub away: Option<Away>,
}

/// How a link touches a path.
enum Touch {
    /// The link brought the file to the path from this one.
    Incoming(String),
    /// The link took the file at the path away to this one.
    Outgoing(String),
}

/// How `link` touches `rel`, if it does. A folder's link touches only the files it moved: a file made in the folder
/// later has no past there, a file deleted from it earlier did not move.
fn touch(link: &Rename, rel: &str) -> Option<Touch> {
    if link.from == link.to {
        return None;
    }
    match link.kind.as_str() {
        "file" if link.to == rel => Some(Touch::Incoming(link.from.clone())),
        "file" if link.from == rel => Some(Touch::Outgoing(link.to.clone())),
        "folder" => {
            let moved = |base: &str| {
                rel.strip_prefix(base)
                    .and_then(|r| r.strip_prefix('/'))
                    .filter(|rest| link.files.iter().any(|f| f == rest))
            };
            if let Some(rest) = moved(&link.to) {
                Some(Touch::Incoming(format!("{}/{rest}", link.from)))
            } else {
                moved(&link.from).map(|rest| Touch::Outgoing(format!("{}/{rest}", link.to)))
            }
        }
        _ => None,
    }
}

/// The newest link below `bound` (by time, then by order) that touches `rel`, with its order.
fn newest_touching(
    links: &[Rename],
    rel: &str,
    bound: Option<(u64, usize)>,
) -> Option<(usize, Touch)> {
    links
        .iter()
        .enumerate()
        .filter(|(seq, l)| bound.is_none_or(|b| (l.time_ms, *seq) < b))
        .filter_map(|(seq, l)| touch(l, rel).map(|t| (seq, t)))
        .max_by_key(|(seq, _)| (links[*seq].time_ms, *seq))
}

/// The history of `rel` across the renames the page made, `links` in the order they were kept: at most
/// [`MAX_HOPS`] junctions; the stretch beyond the last one is in the chain with its lower bound when an older link
/// gives it one, and is left out when it would cross one more rename.
pub fn chain(links: &[Rename], rel: &str) -> Chain {
    let mut out = Chain {
        segments: Vec::new(),
        junctions: Vec::new(),
        away: None,
    };
    let mut path = rel.to_owned();
    let mut bound = None;
    let mut until = None;
    loop {
        match newest_touching(links, &path, bound) {
            None => {
                out.segments.push(Segment {
                    path,
                    since: Since::Open,
                    until,
                });
                return out;
            }
            Some((seq, Touch::Incoming(earlier))) => {
                let link = &links[seq];
                out.segments.push(Segment {
                    path: path.clone(),
                    since: Since::From(link.time_ms),
                    until,
                });
                if out.junctions.len() == MAX_HOPS {
                    return out;
                }
                out.junctions.push(Junction {
                    time_ms: link.time_ms,
                    from: earlier.clone(),
                    to: path,
                    folder: (link.kind == "folder").then(|| (link.from.clone(), link.to.clone())),
                });
                path = earlier;
                until = Some(link.time_ms);
                bound = Some((link.time_ms, seq));
            }
            Some((seq, Touch::Outgoing(to))) => {
                let link = &links[seq];
                out.segments.push(Segment {
                    path: path.clone(),
                    since: Since::After(link.time_ms),
                    until,
                });
                out.away = Some(Away {
                    time_ms: link.time_ms,
                    from: path,
                    to,
                });
                return out;
            }
        }
    }
}

/// Whether a point of `point_rel` taken at `time_ms` belongs to the file at `file`: it is of that path, or of a stretch
/// of its chain.
pub fn belongs(links: &[Rename], file: &str, point_rel: &str, time_ms: u64) -> bool {
    point_rel == file
        || chain(links, file)
            .segments
            .iter()
            .any(|s| s.path == point_rel && s.holds(time_ms))
}

/// Whether the newest link that touches `rel` took the file away from it: its points are in the history of the path
/// it went to.
pub fn renamed_away(links: &[Rename], rel: &str) -> bool {
    matches!(
        newest_touching(links, rel, None),
        Some((_, Touch::Outgoing(_)))
    )
}

/// When a rename from the page last took a file away from `rel`: the companion saw a regular file there then (it
/// checks the old path, without following a symlink, before it renames).
pub fn seen_regular(links: &[Rename], rel: &str) -> Option<u64> {
    links
        .iter()
        .filter(|l| matches!(touch(l, rel), Some(Touch::Outgoing(_))))
        .map(|l| l.time_ms)
        .max()
}

/// Where the page renamed or moved `from` to by the link whose anchor (the copy "Before rename") was taken at
/// `time_ms`.
pub fn renamed_to<'a>(links: &'a [Rename], from: &str, time_ms: u64) -> Option<&'a str> {
    links
        .iter()
        .rev()
        .find(|l| l.from == from && l.time_ms == time_ms && l.from != l.to)
        .map(|l| l.to.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(from: &str, to: &str, time_ms: u64) -> Rename {
        Rename {
            time_ms,
            from: from.into(),
            to: to.into(),
            kind: "file".into(),
            method: "file.rename".into(),
            files: Vec::new(),
        }
    }

    fn folder(from: &str, to: &str, time_ms: u64, files: &[&str]) -> Rename {
        Rename {
            kind: "folder".into(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            ..file(from, to, time_ms)
        }
    }

    fn seg(path: &str, since: Since, until: Option<u64>) -> Segment {
        Segment {
            path: path.into(),
            since,
            until,
        }
    }

    fn junction(from: &str, to: &str, time_ms: u64) -> Junction {
        Junction {
            time_ms,
            from: from.into(),
            to: to.into(),
            folder: None,
        }
    }

    #[test]
    fn a_file_renamed_once_goes_on_with_the_old_path_up_to_the_rename() {
        let links = [file("a", "b", 100)];
        let c = chain(&links, "b");
        assert_eq!(
            c.segments,
            [
                seg("b", Since::From(100), None),
                seg("a", Since::Open, Some(100))
            ]
        );
        assert_eq!(c.junctions, [junction("a", "b", 100)]);
        assert_eq!(c.away, None);
        // The copy "Before rename" of the old path, at the rename, is the old path's; the new path's start there.
        assert!(c.segments[1].holds(100) && c.segments[1].holds(0));
        assert!(!c.segments[1].holds(101));
        assert!(c.segments[0].holds(100) && !c.segments[0].holds(99));
        // A path no link touches is one open stretch.
        assert_eq!(chain(&links, "c").segments, [seg("c", Since::Open, None)]);
    }

    #[test]
    fn a_chain_a_b_c_is_followed_back_to_a() {
        let links = [file("a", "b", 100), file("b", "c", 200)];
        let c = chain(&links, "c");
        assert_eq!(
            c.segments,
            [
                seg("c", Since::From(200), None),
                seg("b", Since::From(100), Some(200)),
                seg("a", Since::Open, Some(100)),
            ]
        );
        assert_eq!(
            c.junctions,
            [junction("b", "c", 200), junction("a", "b", 100)]
        );
    }

    #[test]
    fn there_and_back_makes_three_stretches() {
        let links = [file("a", "b", 100), file("b", "a", 200)];
        let c = chain(&links, "a");
        assert_eq!(
            c.segments,
            [
                seg("a", Since::From(200), None),
                seg("b", Since::From(100), Some(200)),
                seg("a", Since::Open, Some(100)),
            ]
        );
        assert_eq!(c.junctions.len(), 2);
        // A point of `a` between the two renames is in no stretch: the file was `b` then.
        assert!(!c.segments.iter().any(|s| s.path == "a" && s.holds(150)));
    }

    #[test]
    fn a_new_file_at_a_freed_path_does_not_take_the_old_points_and_says_where_they_went() {
        let links = [file("a", "b", 100)];
        let c = chain(&links, "a");
        assert_eq!(c.segments, [seg("a", Since::After(100), None)]);
        assert!(c.junctions.is_empty());
        assert_eq!(
            c.away,
            Some(Away {
                time_ms: 100,
                from: "a".into(),
                to: "b".into()
            })
        );
        // The copy "Before rename" at 100 went with `b`; a point after it is the new file's.
        assert!(!c.segments[0].holds(100) && c.segments[0].holds(101));
    }

    #[test]
    fn a_folder_rename_carries_only_the_files_it_moved() {
        let links = [folder("src/w", "src/p", 100, &["x.ts", "deep/y.ts"])];
        let c = chain(&links, "src/p/x.ts");
        assert_eq!(
            c.segments,
            [
                seg("src/p/x.ts", Since::From(100), None),
                seg("src/w/x.ts", Since::Open, Some(100)),
            ]
        );
        assert_eq!(
            c.junctions,
            [Junction {
                folder: Some(("src/w".into(), "src/p".into())),
                ..junction("src/w/x.ts", "src/p/x.ts", 100)
            }]
        );
        assert_eq!(
            chain(&links, "src/p/deep/y.ts").segments[1].path,
            "src/w/deep/y.ts"
        );
        // A file that was not in the folder: no link touches it; a name that only starts the same is not inside.
        assert_eq!(chain(&links, "src/p/z.ts").segments.len(), 1);
        assert_eq!(chain(&links, "src/px/x.ts").segments.len(), 1);
        assert_eq!(chain(&links, "src/p").segments.len(), 1);
        // The old path of a moved file went away with it.
        assert!(renamed_away(&links, "src/w/x.ts"));
        assert!(!renamed_away(&links, "src/w/z.ts"));
    }

    #[test]
    fn a_file_made_later_in_a_renamed_folder_starts_its_own_history() {
        let links = [folder("src/w", "src/p", 100, &["x.ts"])];
        let c = chain(&links, "src/p/y.ts");
        assert_eq!(c.segments, [seg("src/p/y.ts", Since::Open, None)]);
        assert!(c.junctions.is_empty() && c.away.is_none());
        assert!(!belongs(&links, "src/p/y.ts", "src/w/y.ts", 50));
    }

    #[test]
    fn a_move_between_folders_then_a_folder_rename_is_followed() {
        let links = [
            file("a.txt", "d/a.txt", 100),
            folder("d", "e", 200, &["a.txt"]),
        ];
        let c = chain(&links, "e/a.txt");
        assert_eq!(
            c.segments,
            [
                seg("e/a.txt", Since::From(200), None),
                seg("d/a.txt", Since::From(100), Some(200)),
                seg("a.txt", Since::Open, Some(100)),
            ]
        );
        assert_eq!(
            c.junctions
                .iter()
                .map(|j| j.folder.is_some())
                .collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn a_case_only_rename_is_followed() {
        let links = [file("a.txt", "A.txt", 100)];
        let c = chain(&links, "A.txt");
        assert_eq!(
            c.segments,
            [
                seg("A.txt", Since::From(100), None),
                seg("a.txt", Since::Open, Some(100)),
            ]
        );
        // A rename into itself is no link.
        let into_itself = [file("a.txt", "a.txt", 100)];
        assert_eq!(chain(&into_itself, "a.txt").segments.len(), 1);
        assert!(renamed_to(&into_itself, "a.txt", 100).is_none());
    }

    #[test]
    fn links_of_one_millisecond_follow_the_order_they_were_kept() {
        // a → b, then b → c in the same millisecond: c goes back to a.
        let links = [file("a", "b", 100), file("b", "c", 100)];
        let c = chain(&links, "c");
        assert_eq!(
            c.segments
                .iter()
                .map(|s| s.path.as_str())
                .collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
        // The same links kept the other way round: b → c first, then a → b; c's history is b's before it.
        let other = [file("b", "c", 100), file("a", "b", 100)];
        let c = chain(&other, "c");
        assert_eq!(
            c.segments
                .iter()
                .map(|s| s.path.as_str())
                .collect::<Vec<_>>(),
            ["c", "b"]
        );
        // ... and b is a new file whose own history started there.
        assert_eq!(chain(&other, "b").junctions, [junction("a", "b", 100)]);
        // A clock that went back: the time decides before the order.
        let back = [file("a", "b", 200), file("b", "c", 100)];
        assert_eq!(chain(&back, "c").segments.len(), 2);
        assert_eq!(chain(&back, "b").segments.len(), 2);
    }

    #[test]
    fn thirty_two_renames_back_and_no_more() {
        let name = |i: usize| format!("f{i}");
        let renames = |n: usize| -> Vec<Rename> {
            (0..n)
                .map(|i| file(&name(i), &name(i + 1), 100 * (i as u64 + 1)))
                .collect()
        };
        // 32 renames: every one followed, the first name's stretch open.
        let links = renames(MAX_HOPS);
        let c = chain(&links, &name(MAX_HOPS));
        assert_eq!(c.junctions.len(), MAX_HOPS);
        assert_eq!(c.segments.len(), MAX_HOPS + 1);
        assert_eq!(
            c.segments.last().unwrap(),
            &seg("f0", Since::Open, Some(100))
        );
        // 33: 32 followed; the stretch between the first and the second rename is served, nothing before it.
        let links = renames(MAX_HOPS + 1);
        let c = chain(&links, &name(MAX_HOPS + 1));
        assert_eq!(c.junctions.len(), MAX_HOPS);
        assert_eq!(c.segments.len(), MAX_HOPS + 1);
        assert_eq!(
            c.segments.last().unwrap(),
            &seg("f1", Since::From(100), Some(200))
        );
        assert!(!c.segments.iter().any(|s| s.path == "f0"));
        // A loop of renames ends too.
        let looped: Vec<Rename> = (0..100)
            .map(|i| {
                if i % 2 == 0 {
                    file("a", "b", i)
                } else {
                    file("b", "a", i)
                }
            })
            .collect();
        assert_eq!(chain(&looped, "a").junctions.len(), MAX_HOPS);
    }

    #[test]
    fn a_point_belongs_through_the_chain_only_inside_its_stretch() {
        let links = [file("a", "b", 100), file("b", "c", 200)];
        // Its own path, at any time (as before: a point of the project's feed with the same path).
        assert!(belongs(&links, "c", "c", 5));
        // The stretches of the chain.
        assert!(belongs(&links, "c", "b", 100));
        assert!(belongs(&links, "c", "b", 200));
        assert!(belongs(&links, "c", "a", 100));
        assert!(belongs(&links, "c", "a", 1));
        // Outside them: a point of b after it became c, of a after it became b; another file.
        assert!(!belongs(&links, "c", "b", 201));
        assert!(!belongs(&links, "c", "b", 99));
        assert!(!belongs(&links, "c", "a", 101));
        assert!(!belongs(&links, "c", "d", 50));
        // A previous b, deleted before a became b: its points (before 100) are in no stretch of the chain (the
        // project's feed still lists them under b, and a point of b passes as one of b's, as it did before).
        assert!(
            !chain(&[file("a", "b", 100)], "b")
                .segments
                .iter()
                .any(|s| s.path == "b" && s.holds(50))
        );
    }

    #[test]
    fn a_path_renamed_away_is_not_deleted() {
        assert!(renamed_away(&[file("a", "b", 100)], "a"));
        assert!(!renamed_away(&[file("a", "b", 100)], "b"));
        // Renamed away and back: the newest link brought a file to it.
        assert!(!renamed_away(
            &[file("a", "b", 100), file("b", "a", 200)],
            "a"
        ));
        assert!(renamed_away(
            &[file("a", "b", 100), file("b", "a", 200)],
            "b"
        ));
        assert!(!renamed_away(&[], "a"));
        // When the companion last saw a regular file at a path it renamed away (a folder's file too).
        let links = [
            file("a", "b", 100),
            file("b", "a", 200),
            file("a", "c", 300),
            folder("d", "e", 400, &["x"]),
        ];
        assert_eq!(seen_regular(&links, "a"), Some(300));
        assert_eq!(seen_regular(&links, "b"), Some(200));
        assert_eq!(seen_regular(&links, "c"), None);
        assert_eq!(seen_regular(&links, "d/x"), Some(400));
        assert_eq!(seen_regular(&links, "d/y"), None);
    }

    #[test]
    fn the_limit_welcome_announces_is_the_one_the_chain_keeps() {
        assert_eq!(
            devtab_companion_api::limits::Limits::default().max_rename_hops,
            MAX_HOPS as u64
        );
    }

    #[test]
    fn the_copy_before_a_rename_names_where_it_went() {
        let links = [
            file("a", "b", 100),
            folder("src/w", "src/p", 200, &["x.ts"]),
        ];
        assert_eq!(renamed_to(&links, "a", 100), Some("b"));
        assert_eq!(renamed_to(&links, "src/w", 200), Some("src/p"));
        assert_eq!(renamed_to(&links, "a", 101), None);
        assert_eq!(renamed_to(&links, "b", 100), None);
    }
}
