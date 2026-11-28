//! Retention of the companion's own copies (§7.4): as long as the server keeps its history — five working days
//! (days on which a copy was taken; days without one do not count) and 512 MiB per project, the oldest going first.
//! Copies taken before a write from the page ("Before …") live at least 24 hours even above the project's budget;
//! never above the hard budget of the whole store, which refuses new copies instead (`disk-low`).

use super::store::Point;
use crate::state::Supervisor;

/// Working days kept.
pub const WORKING_DAYS: usize = 5;
/// Bytes of copies kept per project.
pub const PROJECT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
/// How long a copy taken before a write from the page lives at least.
pub const BEFORE_KEPT_MS: u64 = 24 * 3600 * 1000;
const DAY_MS: u64 = 24 * 3600 * 1000;

fn before_a_write(p: &Point) -> bool {
    p.label.starts_with("Before ")
}

/// Which points to keep, oldest first: the last five working days, then the newest within the budget, given the
/// stored size of each content.
pub fn keep(points: &[Point], now_ms: u64, size_of: &dyn Fn(&str) -> u64) -> Vec<bool> {
    let mut days: Vec<u64> = points.iter().map(|p| p.time_ms / DAY_MS).collect();
    days.sort_unstable();
    days.dedup();
    let first_day = days.len().checked_sub(WORKING_DAYS).map_or(0, |i| days[i]);
    let young = |p: &Point| before_a_write(p) && now_ms.saturating_sub(p.time_ms) < BEFORE_KEPT_MS;
    let mut mask: Vec<bool> = points
        .iter()
        .map(|p| p.time_ms / DAY_MS >= first_day || young(p))
        .collect();
    // The budget, newest first: a content counts once.
    let mut counted = std::collections::HashSet::new();
    let mut total = 0u64;
    for (i, p) in points.iter().enumerate().rev() {
        if !mask[i] {
            continue;
        }
        if let Some(sha) = &p.sha256
            && counted.insert(sha.clone())
        {
            total = total.saturating_add(size_of(sha));
        }
        if total > PROJECT_BUDGET_BYTES && !young(p) {
            mask[i] = false;
        }
    }
    mask
}

/// Applies retention to one project's copies.
pub fn run(sup: &Supervisor, project: &str) {
    let blobs = sup.snapshots.root().join(project).join("blobs");
    let size_of = |sha: &str| {
        std::fs::symlink_metadata(super::blob::path_of(&blobs, sha)).map_or(0, |m| m.len())
    };
    let now = sup.clock.now_ms();
    match sup
        .snapshots
        .retain(project, &|points| keep(points, now, &size_of))
    {
        Ok(0) => {}
        Ok(n) => sup
            .log
            .info(&format!("retention {project}: {n} old point(s) removed")),
        Err(_) => sup.log.warn(&format!(
            "retention {project}: the copies could not be pruned"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(time_ms: u64, label: &str, sha: &str) -> Point {
        Point {
            point: format!("c:{sha}@{time_ms}"),
            time_ms,
            path: "a.txt".into(),
            label: label.into(),
            method: "test".into(),
            kind: "file".into(),
            sha256: Some(sha.into()),
            size: Some(1),
        }
    }

    #[test]
    fn five_working_days_then_the_budget_and_copies_before_a_write_live_a_day() {
        // Points on days 1, 2, 10, 11, 12, 20 (days without points do not count).
        let points: Vec<Point> = [1u64, 2, 10, 11, 12, 20]
            .iter()
            .enumerate()
            .map(|(i, d)| point(d * DAY_MS, "Changed while away", &format!("{i:064}")))
            .collect();
        let now = 20 * DAY_MS + 1;
        assert_eq!(
            keep(&points, now, &|_| 1),
            [false, true, true, true, true, true]
        );
        // Over the budget: the oldest go, but a "Before …" copy younger than a day stays.
        let mut points = points;
        points[1] = point(now - 1000, "Before save", &"b".repeat(64));
        points.sort_by_key(|p| p.time_ms);
        // Each content takes a little over half the budget: the newest alone fits, the "Before save" before it
        // stays above the budget, everything older goes.
        let mask = keep(&points, now, &|_| PROJECT_BUDGET_BYTES / 2 + 1);
        let kept: Vec<&str> = points
            .iter()
            .zip(&mask)
            .filter(|(_, k)| **k)
            .map(|(p, _)| p.label.as_str())
            .collect();
        assert_eq!(kept, ["Before save", "Changed while away"]);
        // Without it, only the newest.
        let mask = keep(&points, now + 2 * BEFORE_KEPT_MS, &|_| {
            PROJECT_BUDGET_BYTES / 2 + 1
        });
        assert_eq!(mask.iter().filter(|k| **k).count(), 1);
    }
}
