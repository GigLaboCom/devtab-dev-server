//! What a page reads of a snapshot (`git.graph.*`): the answer of an opening, windows of rows with their
//! neighbourhood, a commit's row, the branches that hold a row, two rows against each other. Only a window asks the
//! server — the refs of a snapshot marked changed, and the rows' texts from the same view of the log; the rest is
//! read from memory. Every walk is bounded by the snapshot's rows and edges and keeps a bit for each row.

use super::build::{BuildError, label_rank};
use super::source::{GraphSource, ServerRow};
use super::store::{GraphStore, Held};
use super::{
    FLAG_BOUNDARY, FLAG_ON_HEAD, GRAPH_MARGIN_ROWS, GraphOrder, MAX_AUTHOR_CHARS,
    MAX_GRAPH_ANSWER_BYTES, MAX_ROW_EDGES, MAX_SUMMARY_CHARS, RefKind, Snapshot,
};
use crate::api::{git_history, internal};
use crate::policy::paths;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{
    GitGraphCompare, GitGraphContaining, GitGraphOpen, GitGraphRows, GraphBranch, GraphEdge,
    GraphOrder as ApiOrder, GraphRef, GraphRefAt, GraphRefKind, GraphRow,
};
use serde_json::json;
use std::collections::BTreeMap;

/// Attempts at serializing one answer of `git.graph.rows` while it is too large: ⌈log2 200⌉ + 1.
const MAX_SERIALIZATIONS: u32 = 9;

/// `stale-snapshot` with its `reason`: `unknown`, `changed` or `changing`.
pub fn stale(reason: &str) -> ErrorBody {
    let message = match reason {
        "unknown" => "the graph snapshot is unknown: open it again",
        "changed" => "the history changed since the graph snapshot was opened: open it again",
        _ => "the refs kept changing while the graph snapshot was built: open it again",
    };
    ErrorBody::new(ErrorCode::StaleSnapshot, message).with_data(json!({ "reason": reason }))
}

/// The error of a build that gave no snapshot.
pub fn build_error(e: BuildError) -> ErrorBody {
    match e {
        BuildError::Cancelled => git_history::cancelled(),
        BuildError::Stale { reason } => stale(reason),
        BuildError::Internal(_) => internal(),
        BuildError::Source(e) => e,
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn limit(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn api_order(order: GraphOrder) -> ApiOrder {
    match order {
        GraphOrder::Date => ApiOrder::Date,
        GraphOrder::Grouped => ApiOrder::Grouped,
    }
}

fn api_kind(kind: RefKind) -> GraphRefKind {
    match kind {
        RefKind::Head => GraphRefKind::Head,
        RefKind::Local => GraphRefKind::Local,
        RefKind::Remote => GraphRefKind::Remote,
        RefKind::Tag => GraphRefKind::Tag,
    }
}

/// `git.graph.open` of a project outside any repository.
pub fn no_repository(order: GraphOrder) -> GitGraphOpen {
    GitGraphOpen {
        repository: false,
        snapshot: None,
        rows: 0,
        truncated: false,
        order: api_order(order),
        filtered: false,
        reused: false,
        head_row: None,
        current: None,
        detached: false,
        shallow: false,
        refs: Vec::new(),
        refs_truncated: false,
    }
}

/// `git.graph.open` of a snapshot: its rows and every ref it keeps, in its order.
pub fn opened(snap: &Snapshot, reused: bool) -> GitGraphOpen {
    GitGraphOpen {
        repository: true,
        snapshot: Some(snap.id.clone()),
        rows: to_u32(snap.rows()),
        truncated: snap.truncated,
        order: api_order(snap.query.order),
        filtered: snap.filtered,
        reused,
        head_row: snap.head_row,
        // A name with a control character never reaches the page (as in `git.refs`' branches).
        current: snap
            .current
            .clone()
            .filter(|c| !c.chars().any(paths::is_control)),
        detached: snap.detached,
        shallow: snap.shallow,
        refs: snap
            .refs
            .iter()
            .map(|r| GraphRefAt {
                name: r.name.clone(),
                kind: api_kind(r.kind),
                row: r.row,
                current: r.current,
            })
            .collect(),
        refs_truncated: snap.refs_truncated,
    }
}

/// What `git.graph.rows` asks, its numbers checked against the limits (not yet against the snapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// `count` rows from `start`, and the margins.
    Window { start: u32, count: u32 },
    /// Rows, ascending, each once.
    List(Vec<u32>),
}

/// An answer of `git.graph.rows`, and how many times it was serialized to be measured.
pub struct Served {
    pub answer: GitGraphRows,
    pub serializations: u32,
}

/// Why rows were not served.
enum Failure {
    /// The server's view is not the snapshot's any more.
    Changed,
    Error(ErrorBody),
}

/// The runs of consecutive numbers of an ascending list, as half-open ranges.
fn runs(list: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &n in list {
        match out.last_mut() {
            Some((_, hi)) if *hi == n => *hi = n + 1,
            _ => out.push((n, n + 1)),
        }
    }
    out
}

/// The rows of `ask` when `served` rows of its core are served, as half-open ranges: a window with its margins,
/// or the runs of the list's first `served` numbers.
fn bands(ask: &Ask, served: u32, rows: u32) -> Vec<(u32, u32)> {
    match ask {
        Ask::Window { start, .. } => {
            let lo = start.saturating_sub(GRAPH_MARGIN_ROWS);
            let hi = rows.min(
                start
                    .saturating_add(served)
                    .saturating_add(GRAPH_MARGIN_ROWS),
            );
            if lo < hi { vec![(lo, hi)] } else { Vec::new() }
        }
        Ask::List(list) => runs(&list[..(served as usize).min(list.len())]),
    }
}

/// `git.graph.rows` on the snapshot `held` of `project` (taken from `store`, which drops it when its history
/// changed): the bounds of `ask` against the snapshot, the refs again when it is marked changed, one `vcs_log` for
/// each band of rows, and the rows built.
pub fn rows(
    store: &GraphStore,
    project: &str,
    held: &Held,
    ask: &Ask,
    source: &dyn GraphSource,
    limits: &Limits,
) -> Result<Served, ErrorBody> {
    let snap = &held.snap;
    let rows = to_u32(snap.rows());
    match ask {
        Ask::Window { start, .. } if *start > rows => {
            return Err(crate::api::invalid_field(
                "start",
                "start is at most the snapshot's rows",
            ));
        }
        Ask::List(list) => {
            if list.iter().any(|&n| n >= rows) {
                return Err(crate::api::invalid_field(
                    "list",
                    "every row of the list is one of the snapshot's",
                ));
            }
            if runs(list).len() > limit(limits.max_graph_list_runs) {
                return Err(crate::api::invalid_field(
                    "list",
                    "the list has more runs of consecutive rows than limits.maxGraphListRuns",
                ));
            }
        }
        Ask::Window { .. } => {}
    }
    if held.dirty {
        let refs = source.refs()?;
        if refs != snap.refs_seen {
            store.discard(project, &snap.id);
            return Err(stale("changed"));
        }
        store.checked(project, &snap.id);
    }
    match serve(snap, ask, source, limits) {
        Ok(served) => Ok(served),
        Err(Failure::Changed) => {
            store.discard(project, &snap.id);
            Err(stale("changed"))
        }
        Err(Failure::Error(e)) => Err(e),
    }
}

/// The rows of `ask` from the server's view, checked against the snapshot, in an answer of at most
/// [`MAX_GRAPH_ANSWER_BYTES`] (fewer rows of the core served while it is larger).
fn serve(
    snap: &Snapshot,
    ask: &Ask,
    source: &dyn GraphSource,
    limits: &Limits,
) -> Result<Served, Failure> {
    let rows = to_u32(snap.rows());
    let mut served = match ask {
        Ask::Window { count, .. } => *count,
        Ask::List(list) => to_u32(list.len()),
    };
    // Each band is read once: a smaller answer's bands lie inside the first ones.
    let mut texts: BTreeMap<u32, ServerRow> = BTreeMap::new();
    for (lo, hi) in bands(ask, served, rows) {
        let chunk = source
            .chunk(&snap.query, lo, hi - lo)
            .map_err(Failure::Error)?;
        if chunk.len() != (hi - lo) as usize {
            return Err(Failure::Changed);
        }
        for (row, text) in (lo..hi).zip(chunk) {
            if text.sha != snap.sha_hex(row as usize) {
                return Err(Failure::Changed);
            }
            texts.insert(row, text);
        }
    }
    let mut serializations = 0;
    loop {
        let answer = GitGraphRows {
            snapshot: snap.id.clone(),
            served,
            rows: bands(ask, served, rows)
                .into_iter()
                .flat_map(|(lo, hi)| lo..hi)
                .filter_map(|row| {
                    texts
                        .get(&row)
                        .map(|text| graph_row(snap, row, text, limits))
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&answer).map_or(0, |v| v.len());
        serializations += 1;
        if bytes <= MAX_GRAPH_ANSWER_BYTES || served <= 1 || serializations >= MAX_SERIALIZATIONS {
            return Ok(Served {
                answer,
                serializations,
            });
        }
        served = served.div_ceil(2);
    }
}

/// `text` of at most `max` characters: a longer one is cut to `max − 1` and `…`.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        let mut s: String = text.chars().take(max - 1).collect();
        s.push('…');
        s
    } else {
        text.to_owned()
    }
}

/// The items of row `row` of a list by row: `items[lo..hi]`.
fn span(start: &[u32], row: usize) -> (usize, usize) {
    (start[row] as usize, start[row + 1] as usize)
}

fn dashed(snap: &Snapshot, edge: usize) -> bool {
    snap.dashed
        .get(edge / 64)
        .is_some_and(|w| w & (1 << (edge % 64)) != 0)
}

fn edge(snap: &Snapshot, row: u32, dashed: bool) -> GraphEdge {
    GraphEdge {
        row,
        lane: snap.lane[row as usize],
        color: snap.color[row as usize],
        dashed,
    }
}

/// The count of row `row` in a list of (row, count) by row.
fn count_of(list: &[(u32, u16)], row: u32) -> u32 {
    list.binary_search_by_key(&row, |(r, _)| *r)
        .map_or(0, |k| u32::from(list[k].1))
}

/// One row of `git.graph.rows`: its texts from the server's row, the rest from the snapshot.
fn graph_row(snap: &Snapshot, row: u32, text: &ServerRow, limits: &Limits) -> GraphRow {
    let i = row as usize;
    let (p_lo, p_hi) = span(&snap.parents.start, i);
    let parents: Vec<GraphEdge> = (p_lo..p_hi)
        .take(MAX_ROW_EDGES)
        .map(|e| edge(snap, snap.parents.items[e], dashed(snap, e)))
        .collect();
    let mut edges_more = (p_hi - p_lo).saturating_sub(MAX_ROW_EDGES);

    // The children are ascending: the long ones (at least `graphLongEdgeRows` above) come first.
    let (c_lo, c_hi) = span(&snap.children.start, i);
    let all_children = &snap.children.items[c_lo..c_hi];
    let long_rows = limits.graph_long_edge_rows;
    let long = all_children.partition_point(|&c| u64::from(row - c) >= long_rows);
    let first = long.saturating_sub(MAX_ROW_EDGES);
    edges_more += first;
    let long_children: Vec<GraphEdge> = all_children[first..long]
        .iter()
        .map(|&c| {
            // The edge c → row: its place among c's parents.
            let (lo, hi) = span(&snap.parents.start, c as usize);
            let at = (lo..hi).find(|&e| snap.parents.items[e] == row);
            edge(snap, c, at.is_some_and(|e| dashed(snap, e)))
        })
        .collect();

    let refs_lo = snap.refs.partition_point(|r| r.row < row);
    let refs_hi = snap.refs.partition_point(|r| r.row <= row);
    let own = &snap.refs[refs_lo..refs_hi];
    let refs: Vec<GraphRef> = own
        .iter()
        .take(limit(limits.max_graph_row_refs))
        .map(|r| GraphRef {
            name: r.name.clone(),
            kind: api_kind(r.kind),
            current: r.current,
        })
        .collect();
    let refs_more = to_u32(own.len() - refs.len()) + count_of(&snap.hidden_refs, row);

    let flags = snap.flags[i];
    GraphRow {
        row,
        sha: snap.sha_hex(i),
        short: text.short.clone(),
        summary: cut(&text.summary, MAX_SUMMARY_CHARS),
        author: cut(&text.author, MAX_AUTHOR_CHARS),
        mine: crate::git::outgoing::is_mine(&text.email, snap.user_email.as_deref()),
        time_ms: git_history::ms(text.time_ms),
        lane: snap.lane[i],
        color: snap.color[i],
        parents,
        long_children,
        children: to_u32(all_children.len()),
        parent_count: u32::from(snap.parent_count[i]),
        outside: count_of(&snap.outside, row),
        boundary: flags & FLAG_BOUNDARY != 0,
        on_head: flags & FLAG_ON_HEAD != 0,
        refs,
        refs_more,
        edges_more: to_u32(edges_more),
    }
}

/// Visits the rows reachable from `from` through `next` (children or parents), `from` included: a bit for each
/// row, a stack instead of recursion. Returns the bits and the steps taken (one for each row visited and each edge
/// looked at).
fn reach(snap: &Snapshot, from: u32, up: bool) -> (Vec<u64>, u64) {
    let n = snap.rows();
    let csr = if up { &snap.children } else { &snap.parents };
    let mut seen = vec![0u64; n.div_ceil(64)];
    let mut steps = 0u64;
    let mut stack = vec![from];
    seen[from as usize / 64] |= 1 << (from % 64);
    while let Some(r) = stack.pop() {
        steps += 1;
        let (lo, hi) = (
            csr.start[r as usize] as usize,
            csr.start[r as usize + 1] as usize,
        );
        for &next in &csr.items[lo..hi] {
            steps += 1;
            let (word, bit) = (next as usize / 64, 1u64 << (next % 64));
            if seen[word] & bit == 0 {
                seen[word] |= bit;
                stack.push(next);
            }
        }
    }
    (seen, steps)
}

fn has(bits: &[u64], row: u32) -> bool {
    bits[row as usize / 64] & (1 << (row % 64)) != 0
}

/// `git.graph.containing` of row `row` (checked to be one of the snapshot's), and the steps of its walk.
pub fn containing(snap: &Snapshot, row: u32, limits: &Limits) -> (GitGraphContaining, u64) {
    let (seen, steps) = reach(snap, row, true);
    let mut branches: Vec<_> = snap
        .refs
        .iter()
        .filter(|r| matches!(r.kind, RefKind::Local | RefKind::Remote) && has(&seen, r.row))
        .collect();
    branches.sort_by(|a, b| {
        (label_rank(a), a.name.as_bytes()).cmp(&(label_rank(b), b.name.as_bytes()))
    });
    let total = to_u32(branches.len());
    let branches = branches
        .into_iter()
        .take(limit(limits.max_graph_containing))
        .map(|r| GraphBranch {
            name: r.name.clone(),
            kind: api_kind(r.kind),
        })
        .collect();
    (GitGraphContaining { branches, total }, steps)
}

/// `git.graph.compare` of rows `a` and `b` (checked to be the snapshot's), and the steps of both walks.
pub fn compare(snap: &Snapshot, a: u32, b: u32, limits: &Limits) -> (GitGraphCompare, u64) {
    let (in_a, steps_a) = reach(snap, a, false);
    let (in_b, steps_b) = reach(snap, b, false);
    let max = limit(limits.max_graph_compare_rows);
    let mut out = GitGraphCompare {
        only_a: Vec::new(),
        only_b: Vec::new(),
        total_a: 0,
        total_b: 0,
        base: None,
    };
    for (w, (x, y)) in in_a.iter().zip(&in_b).enumerate() {
        let base = u32::try_from(w * 64).unwrap_or(u32::MAX);
        if out.base.is_none() && x & y != 0 {
            out.base = Some(base + (x & y).trailing_zeros());
        }
        for (bits, list, total) in [
            (x & !y, &mut out.only_a, &mut out.total_a),
            (y & !x, &mut out.only_b, &mut out.total_b),
        ] {
            let mut bits = bits;
            while bits != 0 {
                let row = base + bits.trailing_zeros();
                bits &= bits - 1;
                *total += 1;
                if list.len() < max {
                    list.push(row);
                }
            }
        }
    }
    (out, steps_a + steps_b)
}

fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// `git.graph.find` of `sha` (7 to 64 hexadecimal characters, checked): the topmost row whose id begins so, and
/// how many ids were compared (two binary searches over the ids in order).
pub fn find(snap: &Snapshot, sha: &str) -> (Option<u32>, u32) {
    let key: Vec<u8> = sha.bytes().map(nibble).collect();
    if key.len() > usize::from(snap.hash_len) * 2 {
        return (None, 0);
    }
    let compared = std::cell::Cell::new(0u32);
    let order = |row: u32| {
        compared.set(compared.get() + 1);
        let id = snap.sha_bytes(row as usize);
        key.iter()
            .enumerate()
            .map(|(k, n)| {
                let byte = id[k / 2];
                if k % 2 == 0 { byte >> 4 } else { byte & 0xf }.cmp(n)
            })
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    let lo = snap.by_sha.partition_point(|&r| order(r).is_lt());
    let hi = snap.by_sha.partition_point(|&r| order(r).is_le());
    let row = snap.by_sha[lo..hi].iter().copied().min();
    (row, compared.get())
}

#[cfg(test)]
mod tests {
    use super::super::source::fake::{FakeSource, g_real, g_real_row, line, refs, row, sha};
    use super::super::{GraphQuery, RowRef};
    use super::*;
    use std::sync::Arc;

    const P: &str = "p_aaaaaaaaaa";

    fn query() -> GraphQuery {
        GraphQuery {
            order: GraphOrder::Date,
            text: None,
            author: None,
            path: None,
        }
    }

    fn open(store: &GraphStore, source: &FakeSource) -> Arc<Snapshot> {
        store.open(P, &query(), source, 1).unwrap().unwrap().0
    }

    /// `git.graph.rows` of `ask` on the snapshot `snap` kept in `store`.
    fn ask(store: &GraphStore, snap: &Snapshot, source: &FakeSource, ask: &Ask) -> Served {
        let held = store.get(P, &snap.id, 2).unwrap();
        rows(store, P, &held, ask, source, &Limits::default()).unwrap()
    }

    fn window(start: u32, count: u32) -> Ask {
        Ask::Window { start, count }
    }

    fn numbers(served: &Served) -> Vec<u32> {
        served.answer.rows.iter().map(|r| r.row).collect()
    }

    #[test]
    fn window_has_margins() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &window(40, 5));
        assert_eq!(numbers(&served), (10..=48).collect::<Vec<_>>());
        assert_eq!(served.answer.served, 5);
    }

    #[test]
    fn window_at_top() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &window(0, 10));
        assert_eq!(numbers(&served), (0..=39).collect::<Vec<_>>());
    }

    #[test]
    fn window_at_end() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &window(49, 1));
        assert_eq!(numbers(&served), (19..=48).collect::<Vec<_>>());
        assert_eq!(served.answer.served, 1);
    }

    #[test]
    fn list_is_exact() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let before = source.chunks();
        let served = ask(&store, &snap, &source, &Ask::List(vec![0, 37, 38]));
        assert_eq!(numbers(&served), [0, 37, 38]);
        assert_eq!(served.answer.served, 3);
        assert_eq!(source.chunks() - before, 2, "the runs [0] and [37, 38]");
    }

    fn the_row(served: &Served, row: u32) -> &GraphRow {
        served.answer.rows.iter().find(|r| r.row == row).unwrap()
    }

    fn e(row: u32, lane: u32, color: u32) -> GraphEdge {
        GraphEdge {
            row,
            lane,
            color,
            dashed: false,
        }
    }

    #[test]
    fn row_edges() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &window(0, 1));
        let m2 = the_row(&served, 0);
        assert_eq!(m2.sha, sha(0));
        assert_eq!(m2.parents, [e(1, 1, 585_482_318), e(37, 6, 3_786_608_869)]);
        assert!(m2.long_children.is_empty());
        assert_eq!((m2.lane, m2.color), (6, 3_786_608_869));
        assert_eq!(
            m2.refs
                .iter()
                .map(|r| (r.name.as_str(), r.kind))
                .collect::<Vec<_>>(),
            [
                ("HEAD", GraphRefKind::Head),
                ("main", GraphRefKind::Local),
                ("v1.0", GraphRefKind::Tag)
            ]
        );
        assert!(m2.refs[1].current);
        assert_eq!(
            (m2.summary.as_str(), m2.mine, m2.on_head),
            ("Commit M2", false, true)
        );
    }

    #[test]
    fn long_children() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &Ask::List(vec![1, 37]));
        let l1 = the_row(&served, 37);
        assert_eq!(l1.long_children, [e(0, 6, 3_786_608_869)]);
        assert_eq!(l1.children, 1);
        assert_eq!(l1.lane, 6);
        // O is one row under M2: a short edge, drawn from the rows around it.
        assert!(the_row(&served, 1).long_children.is_empty());
    }

    #[test]
    fn octopus_row() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &Ask::List(vec![1]));
        let o = the_row(&served, 1);
        assert_eq!(
            o.parents.iter().map(|p| p.row).collect::<Vec<_>>(),
            [5, 4, 3, 2]
        );
        assert_eq!(o.parent_count, 4);
        assert_eq!(
            o.parents.iter().map(|p| p.lane).collect::<Vec<_>>(),
            [1, 3, 4, 5]
        );
    }

    /// Row 0 with `n` local branches named `b000`, `b001`, … (HEAD on none of the rows).
    fn with_refs(n: usize) -> FakeSource {
        let names: Vec<String> = (0..n).map(|k| format!("b{k:03}")).collect();
        let on: Vec<(RefKind, &str, usize)> = names
            .iter()
            .map(|name| (RefKind::Local, name.as_str(), 0))
            .collect();
        FakeSource::new(line(3), refs(None, None, &on))
    }

    #[test]
    fn refs_cap() {
        for (n, listed, more) in [(40, 40, 0), (60, 50, 10)] {
            let (store, source) = (GraphStore::default(), with_refs(n));
            let snap = open(&store, &source);
            let served = ask(&store, &snap, &source, &Ask::List(vec![0]));
            let r = the_row(&served, 0);
            assert_eq!((r.refs.len(), r.refs_more), (listed, more), "{n} refs");
            assert_eq!(r.refs[0].name, "b000");
        }
    }

    #[test]
    fn edges_cap() {
        let parents: Vec<usize> = (1..=300).collect();
        let mut rows = vec![row(0, &parents)];
        rows.extend((1..=300).map(|n| row(n, &[])));
        let (store, source) = (
            GraphStore::default(),
            FakeSource::new(rows, refs(None, Some(0), &[])),
        );
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &Ask::List(vec![0]));
        let r = the_row(&served, 0);
        assert_eq!(r.parents.len(), 256);
        assert_eq!(r.parents[255].row, 256);
        assert_eq!(r.edges_more, 44);
        assert_eq!(r.parent_count, 300);
    }

    #[test]
    fn long_children_keep_the_nearest() {
        // Row 300 is the parent of rows 0 … 299: 271 of them (0 … 270) at least 30 rows above.
        let mut rows: Vec<ServerRow> = (0..300).map(|n| row(n, &[300])).collect();
        rows.push(row(300, &[]));
        let (store, source) = (
            GraphStore::default(),
            FakeSource::new(rows, refs(None, Some(0), &[])),
        );
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &Ask::List(vec![300]));
        let r = the_row(&served, 300);
        assert_eq!(r.children, 300);
        assert_eq!(r.long_children.len(), 256);
        assert_eq!(r.long_children.first().unwrap().row, 15);
        assert_eq!(r.long_children.last().unwrap().row, 270);
        assert_eq!(r.edges_more, 15);
    }

    #[test]
    fn texts_are_cut() {
        let mut rows = line(2);
        rows[0].summary = "s".repeat(10_000);
        rows[0].author = "a".repeat(1000);
        rows[1].summary = "x".repeat(500);
        let (store, source) = (
            GraphStore::default(),
            FakeSource::new(rows, refs(None, Some(0), &[])),
        );
        let snap = open(&store, &source);
        let served = ask(&store, &snap, &source, &Ask::List(vec![0, 1]));
        let r = the_row(&served, 0);
        assert_eq!(r.summary.chars().count(), 500);
        assert!(r.summary.ends_with('…'));
        assert_eq!(r.author.chars().count(), 200);
        assert!(r.author.ends_with('…'));
        assert_eq!(the_row(&served, 1).summary, "x".repeat(500));
    }

    #[test]
    fn answer_is_halved() {
        // Summaries JSON writes 6 bytes a character, 50 refs of 255 bytes on every row.
        let mut rows = line(300);
        for r in &mut rows {
            r.summary = "\u{1}".repeat(500);
        }
        let source = FakeSource::new(rows, refs(None, None, &[]));
        let mut snap = super::super::build::build(P, &query(), &source).unwrap();
        snap.refs = (0..300u32)
            .flat_map(|row| {
                (0..50).map(move |k| RowRef {
                    row,
                    name: format!("{k:02}{}", "n".repeat(253)),
                    kind: RefKind::Local,
                    current: false,
                })
            })
            .collect();
        let served = serve(&snap, &window(0, 200), &source, &Limits::default())
            .ok()
            .unwrap();
        let bytes = serde_json::to_vec(&served.answer).unwrap().len();
        assert!(served.answer.served < 200, "{}", served.answer.served);
        assert!(bytes <= MAX_GRAPH_ANSWER_BYTES, "{bytes}");
        assert!(served.serializations <= 9, "{}", served.serializations);
        assert!(served.serializations > 1);
        // The core served and the margin below it.
        assert_eq!(
            to_u32(served.answer.rows.len()),
            served.answer.served + GRAPH_MARGIN_ROWS
        );
    }

    #[test]
    fn window_is_one_server_call() {
        let (store, source) = (
            GraphStore::default(),
            FakeSource::new(line(200_000), refs(Some("main"), Some(0), &[])),
        );
        let snap = open(&store, &source);
        let (chunks, reads) = (source.chunks(), source.refs_reads());
        let served = ask(&store, &snap, &source, &window(100_000, 200));
        assert_eq!(served.answer.rows.len(), 260);
        assert_eq!(source.chunks() - chunks, 1, "vcs_log");
        assert_eq!(
            source.refs_reads() - reads,
            0,
            "refs: the snapshot is not marked"
        );
    }

    #[test]
    fn a_marked_snapshot_reads_the_refs_again() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        store.mark_dirty(P);
        let reads = source.refs_reads();
        ask(&store, &snap, &source, &window(0, 1));
        assert_eq!(source.refs_reads() - reads, 1);
        assert!(!store.get(P, &snap.id, 3).unwrap().dirty, "the mark went");
        // Other refs: the snapshot goes.
        store.mark_dirty(P);
        source.set_refs(refs(Some("main"), Some(1), &[]));
        let held = store.get(P, &snap.id, 4).unwrap();
        let e = rows(&store, P, &held, &window(0, 1), &source, &Limits::default())
            .err()
            .unwrap();
        assert_eq!(e, stale("changed"));
        assert!(store.get(P, &snap.id, 5).is_none());
    }

    #[test]
    fn bounds_against_the_snapshot() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let limits = Limits::default();
        let field = |ask: Ask| {
            let held = store.get(P, &snap.id, 2).unwrap();
            rows(&store, P, &held, &ask, &source, &limits)
                .err()
                .unwrap()
                .data
                .unwrap()["field"]
                .clone()
        };
        let chunks = source.chunks();
        assert_eq!(field(window(50, 1)), "start");
        assert_eq!(field(Ask::List(vec![0, 49])), "list");
        let runs: Vec<u32> = (0..17).map(|k| k * 2).collect();
        assert_eq!(field(Ask::List(runs)), "list");
        assert_eq!(source.chunks(), chunks, "nothing asked");
    }

    #[test]
    fn find_by_the_beginning_of_an_id() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let c00 = g_real_row("c00");
        assert_eq!(find(&snap, &sha(c00)[..7]).0, Some(48));
        assert_eq!(find(&snap, &sha(c00).to_ascii_uppercase()).0, Some(48));
        assert_eq!(find(&snap, &sha(1000)[..12]).0, None);
        // Longer than an id of this repository.
        assert_eq!(find(&snap, &"0".repeat(64)).0, None);
        assert_eq!(find(&snap, &sha(0)[..8]).0, Some(0));
    }

    #[test]
    fn find_takes_the_topmost_of_several() {
        let rows: Vec<ServerRow> = (0..4)
            .map(|n| ServerRow {
                sha: format!("abcdef{n}{}", "0".repeat(33)),
                ..row(n, &[])
            })
            .collect();
        let snap =
            super::super::build::build(P, &query(), &FakeSource::new(rows, refs(None, None, &[])))
                .unwrap();
        assert_eq!(find(&snap, "abcdef1").0, Some(1));
        assert_eq!(find(&snap, "abcdef").0, Some(0));
    }

    #[test]
    fn containing_names_the_branches_in_the_order_of_labels() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let (answer, _) = containing(&snap, to_u32(g_real_row("f1")), &Limits::default());
        assert_eq!(answer.total, 7);
        assert_eq!(
            answer
                .branches
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>(),
            ["main", "origin/main", "a", "b", "c", "long", "topic"]
        );
        assert_eq!(answer.branches[1].kind, GraphRefKind::Remote);
        let (answer, _) = containing(&snap, to_u32(g_real_row("p1")), &Limits::default());
        assert_eq!(
            answer
                .branches
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>(),
            ["gh-pages"]
        );
        let limits = Limits {
            max_graph_containing: 2,
            ..Limits::default()
        };
        let (answer, _) = containing(&snap, to_u32(g_real_row("f1")), &limits);
        assert_eq!((answer.branches.len(), answer.total), (2, 7));
    }

    #[test]
    fn compare_two_rows() {
        let (store, source) = (GraphStore::default(), g_real());
        let snap = open(&store, &source);
        let limits = Limits::default();
        let (answer, _) = compare(&snap, 4, 3, &limits);
        assert_eq!(
            (
                answer.only_a,
                answer.only_b,
                answer.total_a,
                answer.total_b,
                answer.base
            ),
            (vec![4], vec![3], 1, 1, Some(5))
        );
        let (answer, _) = compare(&snap, 0, 40, &limits);
        assert_eq!((answer.total_a, answer.base), (41, Some(40)));
        assert!(answer.only_b.is_empty());
        // Two pieces that share nothing.
        let (answer, _) = compare(&snap, 0, to_u32(g_real_row("p2")), &limits);
        assert_eq!((answer.total_b, answer.base), (2, None));
        let limits = Limits {
            max_graph_compare_rows: 3,
            ..Limits::default()
        };
        let (answer, _) = compare(&snap, 0, 40, &limits);
        assert_eq!((answer.only_a, answer.total_a), (vec![0, 1, 2], 41));
    }

    /// A line of 200 000 rows.
    fn big() -> Snapshot {
        super::super::build::build(
            P,
            &query(),
            &FakeSource::new(line(200_000), refs(Some("main"), Some(0), &[])),
        )
        .unwrap()
    }

    #[test]
    fn containing_is_bounded() {
        let snap = big();
        let (rows, edges) = (snap.rows() as u64, snap.parents.items.len() as u64);
        let (answer, steps) = containing(&snap, 199_999, &Limits::default());
        assert!(steps <= rows + edges, "{steps}");
        assert_eq!(answer.total, 0);
    }

    #[test]
    fn compare_is_bounded() {
        let snap = big();
        let (rows, edges) = (snap.rows() as u64, snap.parents.items.len() as u64);
        let (answer, steps) = compare(&snap, 0, 100_000, &Limits::default());
        assert!(steps <= 2 * (rows + edges), "{steps}");
        assert_eq!(
            (answer.total_a, answer.total_b, answer.base),
            (100_000, 0, Some(100_000))
        );
        assert_eq!(answer.only_a.len(), 1000);
    }

    #[test]
    fn find_is_logarithmic() {
        let snap = big();
        for row in [0usize, 1, 99_999, 199_999] {
            let (found, compared) = find(&snap, &sha(row)[..12]);
            assert_eq!(found, Some(to_u32(row)));
            // 2 × ⌈log2 200 000⌉ + 64
            assert!(compared <= 2 * 18 + 64, "{compared}");
        }
    }
}
