//! Retention of the companion's own copies (§7.4): as long as the server keeps its history — by default five
//! working days (days on which a copy was taken; days without one do not count) and 512 MiB per project, the oldest
//! going first; `devtab history keep` changes both, for every project and per project (`[history]` in config.toml,
//! [`effective`]), and the server is given the same values (`setup::ServerKeep`).
//! Copies taken before a write from the page ("Before …") live at least 24 hours even above the project's budget;
//! never above the hard budget of the whole store, which refuses new copies instead (`disk-low`). Retention judges a
//! record of the index only by its time, label, content and group (`timeMs`, `label`, `sha256`, `group`): a record
//! without a time is never removed, the copies of one action (a group) go or stay together, and every record it keeps
//! is written back as it was (`Store::retain`).
//! The links of the renames the page made live as long as their anchor, the copy "Before rename" (`Store::retain_renames`,
//! right after the points, on every pass). The project's marks live as long as the points: a day with a mark is a
//! working day, and a mark goes with the points of its day (`Store::retain_marks`, after the links, by the same first
//! day); the budget does not touch them.

use super::marks::MarkLine;
use super::store::{RecordView, Retained, Store};
use crate::config::HistorySection;
use crate::state::Supervisor;
use std::cell::Cell;
use std::collections::HashMap;
use std::io;

/// How long a copy taken before a write from the page lives at least.
pub const BEFORE_KEPT_MS: u64 = 24 * 3600 * 1000;
const DAY_MS: u64 = 24 * 3600 * 1000;

/// Working days kept by default.
pub const DEFAULT_DAYS: u32 = 5;
/// MiB kept per project in each store by default.
pub const DEFAULT_MAX_MIB: u32 = 512;
pub const MIN_DAYS: u32 = 1;
pub const MAX_DAYS: u32 = 365;
pub const MIN_MAX_MIB: u32 = 64;
pub const MAX_MAX_MIB: u32 = 2048;
const MIB: u64 = 1024 * 1024;

/// What retention keeps for one store: the term in working days and the bytes of contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    pub days: u32,
    pub max_bytes: u64,
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepFrom {
    Default,
    AllProjects,
    Project,
}

/// The values in effect, each with where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective {
    pub days: u32,
    pub days_from: KeepFrom,
    pub max_mib: u32,
    pub max_mib_from: KeepFrom,
}

impl Effective {
    /// What retention keeps.
    pub fn keep(self) -> Keep {
        Keep {
            days: self.days,
            max_bytes: u64::from(self.max_mib) * MIB,
        }
    }

    /// The same values in the server's settings: its MiB are the same number.
    pub fn server(self) -> devtab_server_client::setup::ServerKeep {
        devtab_server_client::setup::ServerKeep {
            days: self.days,
            max_mb: self.max_mib,
        }
    }
}

/// The values in effect for a project (`Some(id)`) or for what has none of its own (`None`: open files, the
/// default of `--all`), each with where it comes from: the project's own, then `[history]`, then the defaults.
pub fn effective(history: &HistorySection, project: Option<&str>) -> Effective {
    let own = project.and_then(|id| history.projects.get(id));
    let pick = |own: Option<u32>, all: Option<u32>, default: u32| match (own, all) {
        (Some(v), _) => (v, KeepFrom::Project),
        (None, Some(v)) => (v, KeepFrom::AllProjects),
        (None, None) => (default, KeepFrom::Default),
    };
    let (days, days_from) = pick(own.and_then(|k| k.days), history.days, DEFAULT_DAYS);
    let (max_mib, max_mib_from) = pick(
        own.and_then(|k| k.max_mib),
        history.max_mib,
        DEFAULT_MAX_MIB,
    );
    Effective {
        days,
        days_from,
        max_mib,
        max_mib_from,
    }
}

fn before_a_write(r: &RecordView) -> bool {
    r.label.as_deref().is_some_and(|l| l.starts_with("Before "))
}

/// The days (UTC, since the epoch) of records with a time.
pub fn days_of(times: impl Iterator<Item = Option<u64>>) -> Vec<u64> {
    times.flatten().map(|t| t / DAY_MS).collect()
}

/// The first day kept: working days are the days with a point or a mark (a day with only a mark counts too, as the
/// server counts its labels); the last `working_days` of them are kept. 0 when there are no more than that.
pub fn first_day(point_days: &[u64], mark_days: &[u64], working_days: usize) -> u64 {
    let mut days: Vec<u64> = point_days.iter().chain(mark_days).copied().collect();
    days.sort_unstable();
    days.dedup();
    days.len()
        .checked_sub(working_days.max(1))
        .filter(|i| *i > 0)
        .map_or(0, |i| days[i])
}

/// The working days `keep` keeps.
fn working(keep: Keep) -> usize {
    usize::try_from(keep.days.max(1)).unwrap_or(usize::MAX)
}

/// Which marks to keep, in the file's order: those of a day kept ([`first_day`]); a line without a time stays.
pub fn keep_marks(marks: &[MarkLine], first_day: u64) -> Vec<bool> {
    marks
        .iter()
        .map(|m| m.time_ms.is_none_or(|t| t / DAY_MS >= first_day))
        .collect()
}

/// Which records to keep, in the index's order (oldest first): the last `keep.days` working days (the days of the
/// project's marks, `mark_days`, count too), then the newest within `keep.max_bytes`, given the stored size of each
/// content. A record without a time is always kept and counts no day; a copy taken before a write from the page lives
/// at least [`BEFORE_KEPT_MS`] whatever the term and size. The records of one group (the same `group` and time: the
/// copies of one action) are kept or removed together.
pub fn keep(
    records: &[RecordView],
    mark_days: &[u64],
    now_ms: u64,
    keep: Keep,
    size_of: &dyn Fn(&str) -> u64,
) -> Vec<bool> {
    let first_day = first_day(
        &days_of(records.iter().map(|r| r.time_ms)),
        mark_days,
        working(keep),
    );
    let young = |r: &RecordView| {
        before_a_write(r)
            && r.time_ms
                .is_some_and(|t| now_ms.saturating_sub(t) < BEFORE_KEPT_MS)
    };
    let mut mask: Vec<bool> = records
        .iter()
        .map(|r| r.time_ms.is_none_or(|t| t / DAY_MS >= first_day) || young(r))
        .collect();
    // The records of each group (D77), by its key: the copies of one action, kept or removed together.
    let mut groups: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        if let (Some(group), Some(t)) = (r.group.as_deref(), r.time_ms) {
            groups.entry((group, t)).or_default().push(i);
        }
    }
    // The budget, newest first: a content counts once. A group is decided once, at its newest record, with every
    // content of it not counted yet; it stays whole while one of its records is young.
    let mut counted = std::collections::HashSet::new();
    let mut total = 0u64;
    let mut decided: HashMap<(&str, u64), bool> = HashMap::new();
    for (i, r) in records.iter().enumerate().rev() {
        if !mask[i] {
            continue;
        }
        let key = r.group.as_deref().zip(r.time_ms);
        if let Some(key) = key {
            if let Some(kept) = decided.get(&key) {
                mask[i] = *kept;
                continue;
            }
            let members: Vec<usize> = groups[&key].iter().copied().filter(|j| mask[*j]).collect();
            for j in &members {
                if let Some(sha) = &records[*j].sha256
                    && counted.insert(sha.clone())
                {
                    total = total.saturating_add(size_of(sha));
                }
            }
            let kept = total <= keep.max_bytes || members.iter().any(|j| young(&records[*j]));
            decided.insert(key, kept);
            mask[i] = kept;
            continue;
        }
        if let Some(sha) = &r.sha256
            && counted.insert(sha.clone())
        {
            total = total.saturating_add(size_of(sha));
        }
        if total > keep.max_bytes && !young(r) && r.time_ms.is_some() {
            mask[i] = false;
        }
    }
    mask
}

/// Applies retention to one project's copies (or an open file's) with the values in effect for it, given once by
/// the caller ([`effective`]).
pub fn run(sup: &Supervisor, project: &str, values: Keep) -> Retained {
    let Ok(Pass {
        retained: r,
        renames,
        marks,
    }) = pass(sup, project, values, true)
    else {
        tracing::warn!("retention {project}: the copies could not be pruned");
        return Retained::default();
    };
    match renames {
        Ok(0) => {}
        Ok(n) => tracing::info!("retention {project}: {n} link(s) of renames removed"),
        Err(_) => tracing::warn!("retention {project}: the links of renames could not be pruned"),
    }
    match marks {
        Ok(0) => {}
        Ok(n) => tracing::info!("retention {project}: {n} old mark(s) removed"),
        Err(_) => tracing::warn!("retention {project}: the marks could not be pruned"),
    }
    if r.removed > 0 {
        tracing::info!("retention {project}: {} old point(s) removed", r.removed);
    }
    if r.broken > 0 {
        tracing::info!("retention {project}: {} broken line(s) dropped", r.broken);
    }
    if r.untimed > 0 {
        tracing::info!(
            "retention {project}: {} record(s) without a time kept",
            r.untimed
        );
    }
    r
}

/// What [`run`] with `values` would remove from one project's copies now; nothing changes.
pub fn preview(sup: &Supervisor, project: &str, values: Keep) -> Retained {
    pass(sup, project, values, false).map_or_else(|_| Retained::default(), |p| p.retained)
}

/// What one pass over a project's store did: the points, then — when applied — the links of renames and the marks
/// removed, or why they could not be.
struct Pass {
    retained: Retained,
    renames: io::Result<usize>,
    marks: io::Result<usize>,
}

fn pass(sup: &Supervisor, project: &str, values: Keep, apply: bool) -> io::Result<Pass> {
    let blobs = sup.snapshots.root().join(project).join("blobs");
    let size_of = |sha: &str| {
        std::fs::symlink_metadata(super::blob::path_of(&blobs, sha)).map_or(0, |m| m.len())
    };
    prune(
        &sup.snapshots,
        project,
        sup.clock.now_ms(),
        values,
        &size_of,
        apply,
    )
}

/// One pass over a project's store: the points first, then — when applied — the links of renames whose anchor is gone
/// (always: a previous version's retention may have removed one) and the marks, by the same first day as the points.
fn prune(
    store: &Store,
    project: &str,
    now: u64,
    values: Keep,
    size_of: &dyn Fn(&str) -> u64,
    apply: bool,
) -> io::Result<Pass> {
    let mark_days = days_of(store.mark_lines(project).iter().map(|m| m.time_ms));
    let first = Cell::new(None);
    let retained = store.retain(
        project,
        &|records| {
            first.set(Some(first_day(
                &days_of(records.iter().map(|r| r.time_ms)),
                &mark_days,
                working(values),
            )));
            keep(records, &mark_days, now, values, size_of)
        },
        apply,
    )?;
    let renames = if apply {
        store.retain_renames(project)
    } else {
        Ok(0)
    };
    let marks = match (apply, first.get()) {
        (true, Some(day)) => store.retain_marks(project, &|lines| keep_marks(lines, day)),
        _ => Ok(0),
    };
    Ok(Pass {
        retained,
        renames,
        marks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::marks::StoredMark;

    const P: &str = "p_abcdefgh23";

    #[test]
    fn marks_count_as_working_days_and_go_with_their_day() {
        let dir = std::env::temp_dir().join(format!("devtabd-mark-days-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        // Points on days 1, 2, 10, 11, 12; marks on days 1 and 20: the working days are 1, 2, 10, 11, 12 and 20.
        for day in [1u64, 2, 10, 11, 12] {
            let bytes = format!("day {day}\n");
            store
                .record(
                    P,
                    "a.txt",
                    "Changed while away",
                    "reconcile",
                    &crate::snapshots::store::Before::Bytes(bytes.as_bytes()),
                    day * DAY_MS + 5,
                )
                .unwrap();
        }
        let mark = |day: u64| {
            move |id| StoredMark {
                id,
                time_ms: day * DAY_MS + 7,
                kind: "user".into(),
                name: format!("day {day}"),
                operation: None,
                sha: None,
                branch: None,
                from: None,
                remote: None,
                commits: None,
            }
        };
        store.put_mark(P, &mark(1), 10).unwrap();
        store.put_mark(P, &mark(20), 10).unwrap();
        assert_eq!(first_day(&[1, 2, 10, 11, 12], &[1, 20], 5), 2);
        assert_eq!(first_day(&[1, 2], &[2], 5), 0);
        // A dry pass leaves the marks alone.
        let dry = prune(&store, P, 21 * DAY_MS, DEFAULT, &|_| 1, false).unwrap();
        assert_eq!((dry.retained.removed, dry.marks.unwrap()), (1, 0));
        assert_eq!(store.marks(P).len(), 2);
        let applied = prune(&store, P, 21 * DAY_MS, DEFAULT, &|_| 1, true).unwrap();
        // The point of day 1 and the mark of day 1 go; the day of one mark moved the term of the copies.
        assert_eq!((applied.retained.removed, applied.marks.unwrap()), (1, 1));
        let days: Vec<u64> = store.points(P).iter().map(|p| p.time_ms / DAY_MS).collect();
        assert_eq!(days, [2, 10, 11, 12]);
        let names: Vec<String> = store.marks(P).into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["day 20"]);
        // Without that mark, day 1 would have been kept.
        assert_eq!(first_day(&[1, 2, 10, 11, 12], &[], 5), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retention_drops_a_link_with_its_anchor() {
        use crate::snapshots::store::{BEFORE_RENAME, Before, Rename};
        let dir = std::env::temp_dir().join(format!("devtabd-link-anchor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        let link = |from: &str, to: &str, time_ms: u64| Rename {
            time_ms,
            from: from.into(),
            to: to.into(),
            kind: "file".into(),
            method: "file.rename".into(),
            files: Vec::new(),
        };
        // Renames on days 1 and 10, each with its copy "Before rename"; copies on days 11 to 14.
        for (day, from, to) in [(1u64, "a.txt", "b.txt"), (10, "b.txt", "c.txt")] {
            let at = day * DAY_MS + 5;
            store
                .record(
                    P,
                    from,
                    BEFORE_RENAME,
                    "file.rename",
                    &Before::Bytes(b"x\n"),
                    at,
                )
                .unwrap();
            store.record_rename(P, &link(from, to, at)).unwrap();
        }
        for day in 11..=14u64 {
            let bytes = format!("day {day}\n");
            store
                .record(
                    P,
                    "c.txt",
                    "Before save",
                    "file.save",
                    &Before::Bytes(bytes.as_bytes()),
                    day * DAY_MS,
                )
                .unwrap();
        }
        // A link of another version without `from` stays.
        let file = dir.join("snapshots").join(P).join("renames.jsonl");
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str("{\"kind\":\"split\",\"timeMs\":3}\n");
        std::fs::write(&file, &text).unwrap();
        // A dry pass changes nothing.
        let dry = prune(&store, P, 15 * DAY_MS, DEFAULT, &|_| 1, false).unwrap();
        assert_eq!((dry.retained.removed, dry.renames.unwrap()), (1, 0));
        assert_eq!(store.renames(P).len(), 2);
        // Five working days: day 1 goes, its anchor with it, and so its link; the link of day 10 stays.
        let applied = prune(&store, P, 15 * DAY_MS, DEFAULT, &|_| 1, true).unwrap();
        assert_eq!((applied.retained.removed, applied.renames.unwrap()), (1, 1));
        let left: Vec<String> = store.renames(P).into_iter().map(|l| l.from).collect();
        assert_eq!(left, ["b.txt"]);
        let lines: Vec<String> = std::fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1], "{\"kind\":\"split\",\"timeMs\":3}");
        // Nothing more to drop: nothing written.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(store.retain_renames(P).unwrap(), 0);
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn view(time_ms: u64, label: &str, sha: &str) -> RecordView {
        RecordView {
            time_ms: Some(time_ms),
            label: Some(label.into()),
            sha256: Some(sha.into()),
            group: None,
        }
    }

    #[test]
    fn a_group_is_kept_or_dropped_whole_by_the_budget() {
        let budget = Keep {
            days: 365,
            max_bytes: 64 * MIB,
        };
        let in_group = |time_ms: u64, i: usize| RecordView {
            group: Some("Before deleting the folder src".into()),
            ..view(time_ms, &format!("Before delete {i}"), &sha(i))
        };
        let now = 30 * DAY_MS;
        // The newest record, then a group of three contents: the budget has room for two of them, not three.
        let records = vec![
            in_group(10 * DAY_MS, 1),
            in_group(10 * DAY_MS, 2),
            in_group(10 * DAY_MS, 3),
            view(20 * DAY_MS, "External change", &sha(4)),
        ];
        let labels = |mask: Vec<bool>| kept_labels(&records, &mask);
        assert_eq!(
            labels(keep(&records, &[], now, budget, &|_| 20 * MIB)),
            ["External change"]
        );
        // Room for all of them: the group stays whole.
        assert_eq!(keep(&records, &[], now, budget, &|_| 16 * MIB), [true; 4]);
        // A young group stays whole above the budget.
        let young_now = 10 * DAY_MS + 1000;
        let fresh: Vec<RecordView> = records
            .iter()
            .map(|r| RecordView {
                time_ms: r.time_ms.map(|t| t.min(young_now - 500)),
                label: r.label.as_ref().map(|l| {
                    if l.starts_with("Before") {
                        "Before delete".to_owned()
                    } else {
                        l.clone()
                    }
                }),
                ..r.clone()
            })
            .collect();
        assert_eq!(
            keep(&fresh, &[], young_now, budget, &|_| 20 * MIB),
            [true; 4]
        );
        // Without a group the same records go one by one: the newest two of the three stay.
        let alone: Vec<RecordView> = records
            .iter()
            .map(|r| RecordView {
                group: None,
                ..r.clone()
            })
            .collect();
        assert_eq!(
            kept_labels(&alone, &keep(&alone, &[], now, budget, &|_| 20 * MIB)),
            ["Before delete 2", "Before delete 3", "External change"]
        );
        // Two groups of one name at two times are two groups.
        let two = vec![
            in_group(10 * DAY_MS, 1),
            in_group(10 * DAY_MS + 1, 2),
            view(20 * DAY_MS, "External change", &sha(4)),
        ];
        assert_eq!(
            kept_labels(&two, &keep(&two, &[], now, budget, &|_| 30 * MIB)),
            ["Before delete 2", "External change"]
        );
    }

    fn sha(i: usize) -> String {
        format!("{i:064}")
    }

    const DEFAULT: Keep = Keep {
        days: DEFAULT_DAYS,
        max_bytes: DEFAULT_MAX_MIB as u64 * MIB,
    };

    fn kept_labels(records: &[RecordView], mask: &[bool]) -> Vec<String> {
        records
            .iter()
            .zip(mask)
            .filter(|(_, k)| **k)
            .map(|(r, _)| r.label.clone().unwrap())
            .collect()
    }

    #[test]
    fn keep_follows_the_days_and_the_budget_it_is_given() {
        // Points on days 1, 2, 10, 11, 12, 20, 21 (days without points do not count).
        let records: Vec<RecordView> = [1u64, 2, 10, 11, 12, 20, 21]
            .iter()
            .enumerate()
            .map(|(i, d)| view(d * DAY_MS + 7, &format!("day {d}"), &sha(i)))
            .collect();
        let now = 21 * DAY_MS + 100;
        let days = |n: u32| keep(&records, &[], now, Keep { days: n, ..DEFAULT }, &|_| 1);
        assert_eq!(days(5), [false, false, true, true, true, true, true]);
        assert_eq!(
            kept_labels(&records, &days(3)),
            ["day 12", "day 20", "day 21"]
        );
        assert_eq!(kept_labels(&records, &days(1)), ["day 21"]);
        assert_eq!(days(365), [true; 7]);
        // A budget of 64 MiB with contents of 20 MiB each: the newest three fit, the older go.
        let budget = Keep {
            days: 365,
            max_bytes: 64 * MIB,
        };
        assert_eq!(
            kept_labels(&records, &keep(&records, &[], now, budget, &|_| 20 * MIB)),
            ["day 12", "day 20", "day 21"]
        );
        // A content kept twice counts once.
        let mut same = records.clone();
        for r in &mut same {
            r.sha256 = Some(sha(0));
        }
        assert_eq!(keep(&same, &[], now, budget, &|_| 20 * MIB), [true; 7]);
    }

    #[test]
    fn a_copy_before_a_write_lives_a_day_whatever_the_term() {
        let one_day = Keep { days: 1, ..DEFAULT };
        // A "Before save" yesterday evening, 23 hours ago, and copies today: the term is one working day.
        let now = 10 * DAY_MS + 22 * 3600 * 1000;
        let records = vec![
            view(9 * DAY_MS + 3, "Changed while away", &sha(1)),
            view(now - 23 * 3600 * 1000, "Before save", &sha(2)),
            view(10 * DAY_MS + 1000, "External change", &sha(3)),
        ];
        assert_eq!(
            kept_labels(&records, &keep(&records, &[], now, one_day, &|_| 1)),
            ["Before save", "External change"]
        );
        // 25 hours after it, it goes.
        let later = now + 2 * 3600 * 1000;
        assert_eq!(
            kept_labels(&records, &keep(&records, &[], later, one_day, &|_| 1)),
            ["External change"]
        );
        // Above the budget too, while it is young: each content takes a little over half of it.
        let half = DEFAULT.max_bytes / 2 + 1;
        let records = vec![
            view(10 * DAY_MS, "Changed while away", &sha(1)),
            view(now - 1000, "Before save", &sha(2)),
            view(now - 500, "External change", &sha(3)),
        ];
        assert_eq!(
            kept_labels(&records, &keep(&records, &[], now, DEFAULT, &|_| half)),
            ["Before save", "External change"]
        );
        assert_eq!(
            kept_labels(
                &records,
                &keep(&records, &[], now + 2 * BEFORE_KEPT_MS, DEFAULT, &|_| half)
            ),
            ["External change"]
        );
    }

    #[test]
    fn the_value_in_effect_takes_the_project_then_all_then_the_default() {
        use crate::config::HistoryKeep;
        const MINE: &str = "p_abcdefgh23";
        let mut history = HistorySection::default();
        let at = |h: &HistorySection, id: Option<&str>| {
            let e = effective(h, id);
            (e.days, e.days_from, e.max_mib, e.max_mib_from)
        };
        assert_eq!(
            at(&history, Some(MINE)),
            (5, KeepFrom::Default, 512, KeepFrom::Default)
        );
        assert_eq!(at(&history, None), at(&history, Some(MINE)));
        history.days = Some(10);
        assert_eq!(
            at(&history, Some(MINE)),
            (10, KeepFrom::AllProjects, 512, KeepFrom::Default)
        );
        // Each value on its own: the project's size, the term of all projects.
        history.projects.insert(
            MINE.into(),
            HistoryKeep {
                days: None,
                max_mib: Some(1024),
            },
        );
        assert_eq!(
            at(&history, Some(MINE)),
            (10, KeepFrom::AllProjects, 1024, KeepFrom::Project)
        );
        assert_eq!(
            at(&history, Some("p_k2m4n6p7q2")),
            (10, KeepFrom::AllProjects, 512, KeepFrom::Default)
        );
        // Open files have none of their own.
        assert_eq!(
            at(&history, None),
            (10, KeepFrom::AllProjects, 512, KeepFrom::Default)
        );
        history.max_mib = Some(256);
        history.projects.get_mut(MINE).unwrap().days = Some(30);
        assert_eq!(
            at(&history, Some(MINE)),
            (30, KeepFrom::Project, 1024, KeepFrom::Project)
        );
        assert_eq!(
            effective(&history, Some(MINE)).keep(),
            Keep {
                days: 30,
                max_bytes: 1024 * 1024 * 1024
            }
        );
        assert_eq!(
            at(&history, None),
            (10, KeepFrom::AllProjects, 256, KeepFrom::AllProjects)
        );
    }

    #[test]
    fn records_it_does_not_know_are_judged_by_their_time_and_written_back_unchanged() {
        let dir = std::env::temp_dir().join(format!("devtabd-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("snapshots"));
        // Seven days with a copy each: the two oldest go.
        let mut lines = Vec::new();
        let mut shas = Vec::new();
        for day in 1..=7u64 {
            let bytes = format!("day {day}\n");
            let p = store
                .record(
                    P,
                    "a.txt",
                    "Changed while away",
                    "test",
                    &crate::snapshots::store::Before::Bytes(bytes.as_bytes()),
                    day * DAY_MS,
                )
                .unwrap();
            shas.push(p.sha256.unwrap());
        }
        let index = dir.join("snapshots").join(P).join("points.jsonl");
        let known = std::fs::read_to_string(&index).unwrap();
        lines.extend(known.lines().map(str::to_owned));
        // A field it does not know, a kind it does not know (no content), a record without a time, a line cut short.
        let noted = format!(
            r#"{{"point":"c:{}@{}","timeMs":{},"path":"a.txt","label":"Saved","method":"x","kind":"file","sha256":"{}","size":7,"note":"x"}}"#,
            shas[6],
            7 * DAY_MS + 5,
            7 * DAY_MS + 5,
            shas[6]
        );
        let label = format!(
            r#"{{"timeMs":{},"kind":"label","label":"Release 1","path":""}}"#,
            6 * DAY_MS + 9
        );
        let untimed = r#"{"kind":"mark","label":"no time","sha256":"zz"}"#.to_owned();
        let old_label = format!(
            r#"{{"timeMs":{},"kind":"label","label":"Old"}}"#,
            DAY_MS + 3
        );
        let cut = r#"{"point":"c:abc","timeMs":12"#;
        let text = format!(
            "{}\n{old_label}\n{noted}\n{label}\n{untimed}\n{cut}\n",
            lines.join("\n")
        );
        std::fs::write(&index, &text).unwrap();
        let retained = store
            .retain(
                P,
                &|records| keep(records, &[], 8 * DAY_MS, DEFAULT, &|_| 1),
                true,
            )
            .unwrap();
        assert_eq!(retained.removed, 3, "{retained:?}");
        assert_eq!(retained.broken, 1);
        assert_eq!(retained.untimed, 1);
        let expected = format!("{}\n{noted}\n{label}\n{untimed}\n", lines[2..].join("\n"));
        assert_eq!(std::fs::read_to_string(&index).unwrap(), expected);
        // The contents of the two oldest days went; the rest are there.
        let blobs = dir.join("snapshots").join(P).join("blobs");
        for (i, sha) in shas.iter().enumerate() {
            assert_eq!(
                crate::snapshots::blob::path_of(&blobs, sha).exists(),
                i >= 2,
                "day {}",
                i + 1
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
