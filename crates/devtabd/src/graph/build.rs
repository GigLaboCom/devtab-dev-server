//! Building a snapshot from a [`GraphSource`]: the refs, then the view's rows in chunks, then the refs again — the
//! same refs on both sides, or the build starts again (at most [`SNAPSHOT_ATTEMPTS`] times). The rows become numbers:
//! row i is the server's i-th row, each id is kept once (`shas`, found again through `by_sha`), the parents and
//! children are lists of rows. Every step after the reading is linear in rows, edges and refs (`by_sha` is sorted
//! once).

use super::layout::layout;
use super::source::{GraphSource, ServerRow};
use super::{
    Csr, FLAG_BOUNDARY, FLAG_ON_HEAD, GraphQuery, MAX_GRAPH_REFS, MAX_GRAPH_ROWS,
    MAX_REF_NAME_BYTES, RefKind, RefsSeen, RowRef, SNAPSHOT_ATTEMPTS, SNAPSHOT_CHUNK_ROWS,
    Snapshot,
};
use super::{Layout, LayoutInput};
use devtab_companion_api::errors::ErrorBody;

/// Why no snapshot was built.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildError {
    /// The call was cancelled (it is looked at between chunks).
    Cancelled,
    /// `stale-snapshot` with `data.reason`: `changing` — the refs or the view kept changing while it was built.
    Stale { reason: &'static str },
    /// The server's answer cannot be a snapshot (its order, its ids); what was wrong went to the debug log.
    Internal(&'static str),
    /// The source failed.
    Source(ErrorBody),
}

/// The rows of one reading of the view.
struct Read {
    rows: Vec<ServerRow>,
    /// The server's `logTotal`.
    total: Option<u32>,
    /// The view has rows past [`MAX_GRAPH_ROWS`].
    truncated: bool,
}

/// The snapshot of `query` in `project` (the algorithm of the graph's first step).
pub fn build(
    project: &str,
    query: &GraphQuery,
    source: &dyn GraphSource,
) -> Result<Snapshot, BuildError> {
    build_limited(project, query, source, MAX_GRAPH_ROWS)
}

/// [`build`] with at most `max_rows` rows (`limits.maxGraphRows`) instead of [`MAX_GRAPH_ROWS`].
pub fn build_limited(
    project: &str,
    query: &GraphQuery,
    source: &dyn GraphSource,
    max_rows: usize,
) -> Result<Snapshot, BuildError> {
    build_counted_with(project, query, source, max_rows).map(|(snapshot, _)| snapshot)
}

/// [`build`] and the steps it took after reading: one for each row, edge and ref in each pass over them.
#[cfg(test)]
fn build_counted(
    project: &str,
    query: &GraphQuery,
    source: &dyn GraphSource,
) -> Result<(Snapshot, u64), BuildError> {
    build_counted_with(project, query, source, MAX_GRAPH_ROWS)
}

fn build_counted_with(
    project: &str,
    query: &GraphQuery,
    source: &dyn GraphSource,
    max_rows: usize,
) -> Result<(Snapshot, u64), BuildError> {
    let mut attempt = 1;
    loop {
        let seen = source.refs().map_err(BuildError::Source)?;
        let email = source.user_email();
        if let Some(read) = read_rows(query, source, max_rows)? {
            let again = source.refs().map_err(BuildError::Source)?;
            if again == seen {
                let filtered = query.text.is_some()
                    || query.author.is_some()
                    || query.path.is_some()
                    || source.subfolder();
                return assemble(project, query, again, email, read, filtered).map(
                    |(mut snapshot, steps)| {
                        snapshot.repo = source.repo();
                        (snapshot, steps)
                    },
                );
            }
        }
        // The refs (or the view) changed while it was read.
        attempt += 1;
        if attempt > SNAPSHOT_ATTEMPTS {
            return Err(BuildError::Stale { reason: "changing" });
        }
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The view's rows, chunk by chunk, at most `max_rows`; `None` when its length changed while it was read.
fn read_rows(
    query: &GraphQuery,
    source: &dyn GraphSource,
    max_rows: usize,
) -> Result<Option<Read>, BuildError> {
    let mut rows: Vec<ServerRow> = Vec::new();
    let mut total: Option<u32> = None;
    loop {
        if source.cancelled() {
            return Err(BuildError::Cancelled);
        }
        let limit = SNAPSHOT_CHUNK_ROWS.min(max_rows - rows.len());
        let mut chunk = source
            .chunk(query, to_u32(rows.len()), to_u32(limit))
            .map_err(BuildError::Source)?;
        chunk.truncate(limit);
        for t in chunk.iter().filter_map(|r| r.log_total) {
            match total {
                Some(before) if before != t => return Ok(None),
                _ => total = Some(t),
            }
        }
        let got = chunk.len();
        rows.extend(chunk);
        if got < limit || rows.len() == max_rows || total.is_some_and(|t| t as usize == rows.len())
        {
            break;
        }
    }
    let mut truncated = total.is_some_and(|t| t as usize > rows.len());
    if total.is_none() && rows.len() == max_rows {
        let past = source
            .chunk(query, to_u32(max_rows), 1)
            .map_err(BuildError::Source)?;
        truncated = !past.is_empty();
    }
    Ok(Some(Read {
        rows,
        total,
        truncated,
    }))
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Appends the `len` bytes of the hexadecimal id `id` to `out`; `false` (and `out` maybe longer) when it is not one.
fn push_hex(id: &str, len: usize, out: &mut Vec<u8>) -> bool {
    let b = id.as_bytes();
    if b.len() != len * 2 {
        return false;
    }
    for [high, low] in b.as_chunks::<2>().0 {
        let (Some(high), Some(low)) = (nibble(*high), nibble(*low)) else {
            return false;
        };
        out.push((high << 4) | low);
    }
    true
}

/// The ids of a snapshot, to find a row by its id.
struct Ids<'a> {
    shas: &'a [u8],
    by_sha: &'a [u32],
    len: usize,
}

impl Ids<'_> {
    fn of(&self, row: u32) -> &[u8] {
        let i = row as usize * self.len;
        &self.shas[i..i + self.len]
    }

    fn find_bytes(&self, key: &[u8]) -> Option<u32> {
        self.by_sha
            .binary_search_by(|r| self.of(*r).cmp(key))
            .ok()
            .map(|i| self.by_sha[i])
    }

    /// The row of the hexadecimal id `id`; `None` when no row has it or it is not an id of this repository.
    fn find(&self, id: &str, key: &mut Vec<u8>) -> Option<u32> {
        key.clear();
        if push_hex(id, self.len, key) {
            self.find_bytes(key)
        } else {
            None
        }
    }
}

/// The rank of a ref among the labels of its row (`IntelliJ`'s order of labels): HEAD, the current branch, a local
/// `main` or `master`, `origin/main` or `origin/master`, other local branches, other remote ones, tags.
pub(crate) fn label_rank(r: &RowRef) -> u8 {
    match r.kind {
        RefKind::Head => 0,
        RefKind::Local if r.current => 1,
        RefKind::Local if matches!(r.name.as_str(), "main" | "master") => 2,
        RefKind::Remote if matches!(r.name.as_str(), "origin/main" | "origin/master") => 3,
        RefKind::Local => 4,
        RefKind::Remote => 5,
        RefKind::Tag => 6,
    }
}

/// The rows of hidden refs (one entry for each) as (row, count), by row.
fn count_by_row(mut rows: Vec<u32>) -> Vec<(u32, u16)> {
    rows.sort_unstable();
    let mut out: Vec<(u32, u16)> = Vec::new();
    for row in rows {
        match out.last_mut() {
            Some((r, n)) if *r == row => *n = n.saturating_add(1),
            _ => out.push((row, 1)),
        }
    }
    out
}

/// What is past the reading: the numbers, the edges, the refs, the layout (steps 8–17 of the algorithm).
#[allow(clippy::too_many_lines)]
fn assemble(
    project: &str,
    query: &GraphQuery,
    seen: RefsSeen,
    user_email: Option<String>,
    read: Read,
    filtered: bool,
) -> Result<(Snapshot, u64), BuildError> {
    let Read {
        rows,
        total,
        truncated,
    } = read;
    let n = rows.len();
    let mut steps: u64 = 0;

    // The numbers: row i is the i-th row; its id is kept once.
    let hash_len = match rows.first().map(|r| r.sha.len()) {
        None | Some(40) => 20,
        Some(64) => 32,
        Some(_) => return Err(not_an_id()),
    };
    let mut shas: Vec<u8> = Vec::with_capacity(n * hash_len);
    for r in &rows {
        if !push_hex(&r.sha, hash_len, &mut shas) {
            return Err(not_an_id());
        }
    }
    let mut by_sha: Vec<u32> = (0..to_u32(n)).collect();
    {
        let of = |row: u32| &shas[row as usize * hash_len..(row as usize + 1) * hash_len];
        by_sha.sort_unstable_by(|a, b| of(*a).cmp(of(*b)));
        if by_sha.windows(2).any(|w| of(w[0]) == of(w[1])) {
            tracing::warn!("graph: the server listed a commit twice");
            return Err(BuildError::Internal("the server listed a commit twice"));
        }
    }
    let ids = Ids {
        shas: &shas,
        by_sha: &by_sha,
        len: hash_len,
    };

    // The graph's parents, each once, below their child; their children counted on the way.
    let mut key: Vec<u8> = Vec::with_capacity(hash_len);
    let mut parent_start: Vec<u32> = Vec::with_capacity(n + 1);
    let mut parent_items: Vec<u32> = Vec::new();
    let mut dashed: Vec<u64> = Vec::new();
    let mut outside: Vec<(u32, u16)> = Vec::new();
    let mut child_start: Vec<u32> = vec![0; n + 1];
    for (i, r) in rows.iter().enumerate() {
        steps += 1;
        let first = parent_items.len();
        parent_start.push(to_u32(first));
        let mut below_cut: u16 = 0;
        for (k, parent) in r.graph_parents.iter().enumerate() {
            steps += 1;
            match ids.find(parent, &mut key) {
                Some(p) if parent_items[first..].contains(&p) => {}
                Some(p) => {
                    if p as usize <= i {
                        tracing::warn!(
                            "graph: the server's order put a parent above its child: row {i} has its parent on row {p}"
                        );
                        return Err(BuildError::Internal(
                            "the server's order put a parent above its child",
                        ));
                    }
                    let edge = parent_items.len();
                    if r.graph_dashed.get(k).copied().unwrap_or(false) {
                        if dashed.len() <= edge / 64 {
                            dashed.resize(edge / 64 + 1, 0);
                        }
                        dashed[edge / 64] |= 1 << (edge % 64);
                    }
                    parent_items.push(p);
                    child_start[p as usize + 1] += 1;
                }
                None if truncated => below_cut = below_cut.saturating_add(1),
                None => tracing::debug!("graph: a parent outside the view (row {i})"),
            }
        }
        if below_cut > 0 {
            outside.push((to_u32(i), below_cut));
        }
    }
    parent_start.push(to_u32(parent_items.len()));
    // `dashed` covers every edge.
    dashed.resize(parent_items.len().div_ceil(64), 0);
    let parents = Csr {
        start: parent_start,
        items: parent_items,
    };

    // The children: the parents turned round, ascending within a row (rows are visited in order).
    for i in 0..n {
        steps += 1;
        child_start[i + 1] += child_start[i];
    }
    let mut next: Vec<u32> = child_start[..n].to_vec();
    let mut child_items: Vec<u32> = vec![0; parents.items.len()];
    for i in 0..n {
        for &p in &parents.items[parents.start[i] as usize..parents.start[i + 1] as usize] {
            steps += 1;
            let slot = &mut next[p as usize];
            child_items[*slot as usize] = to_u32(i);
            *slot += 1;
        }
    }
    drop(next);
    let children = Csr {
        start: child_start,
        items: child_items,
    };

    // What each row says of itself.
    let mut parent_count: Vec<u16> = Vec::with_capacity(n);
    let mut flags: Vec<u8> = Vec::with_capacity(n);
    let mut commit_time: Vec<i64> = Vec::with_capacity(n);
    for r in &rows {
        steps += 1;
        parent_count.push(u16::try_from(r.parent_count).unwrap_or(u16::MAX));
        let mut f = 0;
        if r.on_head {
            f |= FLAG_ON_HEAD;
        }
        if r.boundary {
            f |= FLAG_BOUNDARY;
        }
        flags.push(f);
        commit_time.push(r.commit_time_s);
    }
    let shallow = rows.iter().any(|r| r.boundary);
    drop(rows);

    // The refs on the snapshot's commits, in the order of labels.
    let head_row = seen.head_sha.as_deref().and_then(|s| ids.find(s, &mut key));
    let mut refs: Vec<RowRef> = Vec::new();
    let mut hidden: Vec<u32> = Vec::new();
    if let Some(row) = head_row {
        steps += 1;
        refs.push(RowRef {
            row,
            name: "HEAD".to_owned(),
            kind: RefKind::Head,
            current: false,
        });
    }
    for (kind, name, sha) in &seen.entries {
        steps += 1;
        let Some(row) = ids.find(sha, &mut key) else {
            continue;
        };
        if name.len() > MAX_REF_NAME_BYTES {
            hidden.push(row);
            continue;
        }
        refs.push(RowRef {
            row,
            name: name.clone(),
            current: *kind == RefKind::Local && seen.head_branch.as_deref() == Some(name.as_str()),
            kind: *kind,
        });
    }
    let refs_truncated = refs.len() > MAX_GRAPH_REFS;
    if refs_truncated {
        refs.sort_by(|a, b| {
            (label_rank(a), a.name.as_bytes(), a.row).cmp(&(
                label_rank(b),
                b.name.as_bytes(),
                b.row,
            ))
        });
        hidden.extend(refs.drain(MAX_GRAPH_REFS..).map(|r| r.row));
    }
    refs.sort_by(|a, b| {
        (a.row, label_rank(a), a.name.as_bytes()).cmp(&(b.row, label_rank(b), b.name.as_bytes()))
    });
    let hidden_refs = count_by_row(hidden);

    let head = seen.head_sha.is_some();
    let current = seen.head_branch.clone();
    let detached = head && current.is_none();

    let Layout { lane, color, .. } = layout(&LayoutInput {
        rows: n,
        parents: &parents,
        children: &children,
        commit_time: &commit_time,
        shas: &shas,
        hash_len,
        refs: &refs,
    });

    let id = crate::config::new_graph_id(&|_| false)
        .map_err(|_| BuildError::Internal("the system gave no random bytes"))?;
    let mut snapshot = Snapshot {
        id,
        project: project.to_owned(),
        query: query.clone(),
        refs_seen: seen,
        user_email,
        hash_len: u8::try_from(hash_len).unwrap_or(u8::MAX),
        shas,
        by_sha,
        parents,
        dashed,
        children,
        parent_count,
        outside,
        flags,
        commit_time,
        lane,
        color,
        refs,
        hidden_refs,
        refs_truncated,
        truncated,
        filtered,
        head_row,
        current,
        detached,
        shallow,
        server_total: total.unwrap_or_else(|| to_u32(n)),
        repo: None,
    };
    shrink(&mut snapshot);
    Ok((snapshot, steps))
}

fn not_an_id() -> BuildError {
    tracing::warn!("graph: the server answered a commit id that is not one");
    BuildError::Internal("the server answered a commit id that is not one")
}

/// Every list of the snapshot as long as it holds, no longer.
fn shrink(s: &mut Snapshot) {
    s.refs_seen.entries.shrink_to_fit();
    s.shas.shrink_to_fit();
    s.by_sha.shrink_to_fit();
    s.parents.start.shrink_to_fit();
    s.parents.items.shrink_to_fit();
    s.dashed.shrink_to_fit();
    s.children.start.shrink_to_fit();
    s.children.items.shrink_to_fit();
    s.parent_count.shrink_to_fit();
    s.outside.shrink_to_fit();
    s.flags.shrink_to_fit();
    s.commit_time.shrink_to_fit();
    s.lane.shrink_to_fit();
    s.color.shrink_to_fit();
    s.refs.shrink_to_fit();
    s.hidden_refs.shrink_to_fit();
}

#[cfg(test)]
mod tests {
    use super::super::source::fake::{FakeSource, line, refs, row, sha};
    use super::super::{GraphOrder, SNAPSHOT_CHUNK_ROWS};
    use super::*;
    use std::sync::{Arc, Mutex};

    fn query() -> GraphQuery {
        GraphQuery {
            order: GraphOrder::Date,
            text: None,
            author: None,
            path: None,
        }
    }

    fn items(csr: &Csr, row: usize) -> &[u32] {
        &csr.items[csr.start[row] as usize..csr.start[row + 1] as usize]
    }

    /// G1 of the specification: M (HEAD, main) merges F2 (feature) into C; F1 and C on B; B on A (v1.0).
    fn g1() -> FakeSource {
        FakeSource::new(
            vec![
                row(0, &[2, 1]),
                row(1, &[3]),
                row(2, &[4]),
                row(3, &[4]),
                row(4, &[5]),
                row(5, &[]),
            ],
            refs(
                Some("main"),
                Some(0),
                &[
                    (RefKind::Local, "main", 0),
                    (RefKind::Local, "feature", 1),
                    (RefKind::Tag, "v1.0", 5),
                ],
            ),
        )
    }

    fn snap(source: &FakeSource) -> Snapshot {
        build("p_abcdefgh23", &query(), source).unwrap()
    }

    fn error(source: &FakeSource) -> BuildError {
        build("p_abcdefgh23", &query(), source).err().unwrap()
    }

    fn names(s: &Snapshot) -> Vec<(u32, &str)> {
        s.refs.iter().map(|r| (r.row, r.name.as_str())).collect()
    }

    /// Every event of the debug log while `f` runs, as text.
    fn logged<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
        struct Capture(Arc<Mutex<Vec<String>>>);
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write;
                let _ = write!(self.0, "{}={value:?} ", field.name());
            }
        }
        impl tracing::Subscriber for Capture {
            fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
                true
            }
            fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
            fn event(&self, event: &tracing::Event<'_>) {
                let mut text = Text(String::new());
                event.record(&mut text);
                self.0.lock().unwrap().push(text.0);
            }
            fn enter(&self, _: &tracing::span::Id) {}
            fn exit(&self, _: &tracing::span::Id) {}
        }
        let lines = Arc::new(Mutex::new(Vec::new()));
        let out = tracing::subscriber::with_default(Capture(lines.clone()), f);
        let lines = lines.lock().unwrap().clone();
        (out, lines)
    }

    #[test]
    fn numbers_rows_in_server_order() {
        let s = snap(&g1());
        assert_eq!(s.rows(), 6);
        assert_eq!(s.hash_len, 20);
        let mut expected = Vec::new();
        for i in 0..6 {
            push_hex(&sha(i), 20, &mut expected);
        }
        assert_eq!(s.shas, expected);
        let of = |r: u32| &s.shas[r as usize * 20..(r as usize + 1) * 20];
        assert!(s.by_sha.windows(2).all(|w| of(w[0]) < of(w[1])));
        assert_ne!(
            s.by_sha,
            [0, 1, 2, 3, 4, 5],
            "the ids are not in the order of the rows"
        );
        assert_eq!(items(&s.parents, 0), [2, 1]);
        assert_eq!(s.parents.start.len(), 7);
        assert_eq!(s.server_total, 6);
        assert!(!s.truncated && !s.filtered && !s.shallow && !s.detached);
        assert_eq!(s.head_row, Some(0));
        assert_eq!(s.current.as_deref(), Some("main"));
        assert_eq!(s.user_email.as_deref(), Some("me@example.invalid"));
        assert!(s.id.starts_with("g_") && s.id.len() == 12);
        assert_eq!((s.lane.len(), s.color.len()), (6, 6));
    }

    #[test]
    fn drops_repeated_parents() {
        let mut first = row(0, &[1, 1]);
        first.graph_dashed = vec![false, true];
        let s = snap(&FakeSource::new(
            vec![first, row(1, &[])],
            refs(None, None, &[]),
        ));
        assert_eq!(items(&s.parents, 0), [1]);
        assert_eq!(s.parents.items.len(), 1);
        assert_eq!(items(&s.children, 1), [0]);
    }

    #[test]
    fn children_are_the_inverse() {
        let s = snap(&g1());
        assert_eq!(items(&s.children, 4), [2, 3]);
        assert_eq!(items(&s.children, 2), [0]);
        assert_eq!(items(&s.children, 1), [0]);
        assert!(items(&s.children, 0).is_empty());
        assert_eq!(s.children.items.len(), s.parents.items.len());
    }

    #[test]
    fn dashed_bits_follow_graph_dashed() {
        let mut first = row(0, &[1, 2]);
        first.graph_dashed = vec![false, true];
        let s = snap(&FakeSource::new(
            vec![first, row(1, &[2]), row(2, &[])],
            refs(None, None, &[]),
        ));
        assert_eq!(s.dashed.len(), 1);
        assert_eq!(s.dashed[0] & 1, 0);
        assert_eq!((s.dashed[0] >> 1) & 1, 1);
        assert_eq!((s.dashed[0] >> 2) & 1, 0);
    }

    #[test]
    fn refuses_a_parent_above_its_child() {
        let source = FakeSource::new(
            vec![row(0, &[1]), row(1, &[2]), row(2, &[3]), row(3, &[1])],
            refs(None, None, &[]),
        );
        let (e, lines) = logged(|| error(&source));
        assert_eq!(
            e,
            BuildError::Internal("the server's order put a parent above its child")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("row 3") && l.contains("row 1")),
            "{lines:?}"
        );
    }

    #[test]
    fn places_refs_in_label_order() {
        let source = FakeSource::new(
            line(2),
            refs(
                Some("main"),
                Some(0),
                &[
                    (RefKind::Tag, "v1.0", 0),
                    (RefKind::Local, "feature", 0),
                    (RefKind::Local, "main", 0),
                    (RefKind::Remote, "origin/main", 0),
                ],
            ),
        );
        let s = snap(&source);
        assert_eq!(
            names(&s),
            [
                (0, "HEAD"),
                (0, "main"),
                (0, "origin/main"),
                (0, "feature"),
                (0, "v1.0")
            ]
        );
        let current: Vec<bool> = s.refs.iter().map(|r| r.current).collect();
        assert_eq!(current, [false, true, false, false, false]);
        assert!(s.refs[0].kind == RefKind::Head && s.refs[4].kind == RefKind::Tag);
    }

    #[test]
    fn forty_refs_on_one_commit() {
        let branches: Vec<String> = (0..40).map(|i| format!("b{i:02}")).collect();
        let on: Vec<(RefKind, &str, usize)> = branches
            .iter()
            .map(|b| (RefKind::Local, b.as_str(), 0))
            .collect();
        let s = snap(&FakeSource::new(line(3), refs(None, None, &on)));
        assert_eq!(s.refs.len(), 40);
        assert!(s.refs.iter().all(|r| r.row == 0));
        assert!(s.hidden_refs.is_empty() && !s.refs_truncated);
    }

    #[test]
    fn long_ref_name_is_hidden() {
        let long = "x".repeat(256);
        let fits = "y".repeat(255);
        let s = snap(&FakeSource::new(
            line(2),
            refs(
                None,
                None,
                &[(RefKind::Local, &long, 0), (RefKind::Local, &fits, 1)],
            ),
        ));
        assert_eq!(names(&s), [(1, fits.as_str())]);
        assert_eq!(s.hidden_refs, [(0, 1)]);
    }

    #[test]
    fn detached_head() {
        let s = snap(&FakeSource::new(
            line(4),
            refs(None, Some(2), &[(RefKind::Local, "main", 0)]),
        ));
        assert!(s.detached);
        assert_eq!(s.current, None);
        assert_eq!(s.head_row, Some(2));
        assert_eq!(names(&s), [(0, "main"), (2, "HEAD")]);
        assert!(!s.refs[0].current);
    }

    #[test]
    fn empty_repository() {
        let source = FakeSource::new(Vec::new(), refs(Some("main"), None, &[]));
        let s = snap(&source);
        assert_eq!(s.rows(), 0);
        assert_eq!(s.head_row, None);
        assert_eq!(s.parents.start, [0]);
        assert!(s.refs.is_empty() && !s.detached);
        assert_eq!(source.chunks(), 1);
    }

    #[test]
    fn shallow_boundary() {
        let mut edge = row(3, &[]);
        edge.boundary = true;
        edge.parent_count = 1;
        let s = snap(&FakeSource::new(
            vec![row(0, &[1]), row(1, &[2]), row(2, &[3]), edge],
            refs(None, None, &[]),
        ));
        assert_ne!(s.flags[3] & FLAG_BOUNDARY, 0);
        assert_eq!(s.flags[2] & FLAG_BOUNDARY, 0);
        assert!(s.shallow);
        assert!(items(&s.parents, 3).is_empty());
        assert_eq!(s.parent_count[3], 1);
    }

    #[test]
    fn truncates_above_the_limit() {
        let source = FakeSource::new(line(MAX_GRAPH_ROWS + 1), refs(None, None, &[]));
        assert_eq!(source.total, Some(250_001));
        let s = snap(&source);
        assert_eq!(s.rows(), 250_000);
        assert!(s.truncated);
        assert_eq!(s.outside, [(249_999, 1)]);
        assert_eq!(s.server_total, 250_001);
        assert_eq!(source.chunks(), 50);
    }

    #[test]
    fn truncates_without_a_total_after_one_more_row() {
        let mut source = FakeSource::new(line(MAX_GRAPH_ROWS + 1), refs(None, None, &[]));
        source.total = None;
        let s = snap(&source);
        assert!(s.truncated);
        assert_eq!(source.chunks(), 51);
        let mut exact = FakeSource::new(line(MAX_GRAPH_ROWS), refs(None, None, &[]));
        exact.total = None;
        assert!(!snap(&exact).truncated);
    }

    #[test]
    fn retries_when_refs_change() {
        let a = refs(None, None, &[(RefKind::Local, "a", 0)]);
        let b = refs(None, None, &[(RefKind::Local, "b", 1)]);
        let source =
            FakeSource::new(line(3), a.clone()).refs_in_turn(vec![a, b.clone(), b.clone(), b]);
        let s = snap(&source);
        assert_eq!(source.chunks(), 2, "two builds of one chunk each");
        assert_eq!(names(&s), [(1, "b")]);
    }

    #[test]
    fn gives_up_after_three_changes() {
        let turns: Vec<RefsSeen> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|n| refs(None, None, &[(RefKind::Local, n, 0)]))
            .collect();
        let source = FakeSource::new(line(3), turns[0].clone()).refs_in_turn(turns);
        assert_eq!(error(&source), BuildError::Stale { reason: "changing" });
        assert_eq!(source.chunks(), 3);
    }

    #[test]
    fn total_changing_between_chunks_restarts() {
        let source = FakeSource::new(line(12_000), refs(None, None, &[]));
        source.chunk_totals.lock().unwrap().extend([12_000, 12_001]);
        let s = snap(&source);
        assert_eq!(s.rows(), 12_000);
        // The first attempt stopped at its second chunk; the second read all three.
        assert_eq!(source.chunks(), 2 + 3);
        assert_eq!(
            source.refs_reads(),
            1 + 2,
            "the first attempt read the refs once"
        );
    }

    #[test]
    fn cancel_between_chunks() {
        let mut source = FakeSource::new(line(12_000), refs(None, None, &[]));
        source.cancel_after_chunks = Some(1);
        assert_eq!(error(&source), BuildError::Cancelled);
        assert_eq!(source.chunks(), 1);
    }

    #[test]
    fn chunk_calls_are_bounded() {
        for (rows, calls) in [
            (0, 1),
            (1, 1),
            (4999, 1),
            (5000, 1),
            (5001, 2),
            (12_000, 3),
            (200_000, 40),
        ] {
            let source = FakeSource::new(line(rows), refs(None, None, &[]));
            assert_eq!(snap(&source).rows(), rows);
            assert_eq!(source.chunks(), calls, "{rows} rows");
            assert_eq!(calls, (rows.div_ceil(SNAPSHOT_CHUNK_ROWS)).max(1));
        }
    }

    #[test]
    fn refs_calls_per_open() {
        let source = FakeSource::new(line(12_000), refs(None, None, &[]));
        snap(&source);
        assert_eq!(source.refs_reads(), 2);
        assert_eq!(source.email_reads(), 1);
    }

    /// 200 000 rows of SHA-1 in a line, every tenth with a second parent two rows down, and 2000 branches.
    fn big() -> (FakeSource, Vec<String>) {
        const ROWS: usize = 200_000;
        let mut rows = line(ROWS);
        for (i, r) in rows.iter_mut().enumerate() {
            if i % 10 == 0 && i + 2 < ROWS {
                r.graph_parents.push(sha(i + 2));
                r.graph_dashed.push(false);
                r.parent_count = 2;
            }
        }
        let branches: Vec<String> = (0..2000).map(|i| format!("b{i}")).collect();
        (FakeSource::new(rows, refs(None, None, &[])), branches)
    }

    fn with_branches(source: FakeSource, branches: &[String]) -> FakeSource {
        let on: Vec<(RefKind, &str, usize)> = branches
            .iter()
            .enumerate()
            .map(|(i, b)| (RefKind::Local, b.as_str(), i * 100))
            .collect();
        source.refs_in_turn(vec![refs(Some("b0"), Some(0), &on)])
    }

    #[test]
    fn snapshot_memory_is_bounded() {
        let (source, branches) = big();
        let s = snap(&with_branches(source, &branches));
        let rows = s.rows();
        let edges = s.parents.items.len();
        let refs = s.refs.len() + s.refs_seen.entries.len();
        assert_eq!(rows, 200_000);
        assert!(edges >= 219_990, "{edges} edges");
        assert!(refs >= 4000, "{refs} refs");
        let limit = rows * 52 + edges * 9 + refs * 300 + 4096;
        assert!(s.heap_bytes() <= limit, "{} > {limit}", s.heap_bytes());
        assert!(s.heap_bytes() <= 12_400_000);
    }

    #[test]
    fn build_steps_are_linear() {
        let (source, branches) = big();
        let (s, steps) =
            build_counted("p_abcdefgh23", &query(), &with_branches(source, &branches)).unwrap();
        let rows = s.rows() as u64;
        let edges = s.parents.items.len() as u64;
        let refs = (s.refs.len() + s.refs_seen.entries.len()) as u64;
        assert!(steps > 0);
        assert!(
            steps <= 3 * rows + 3 * edges + 2 * refs,
            "{steps} steps for {rows} rows, {edges} edges, {refs} refs"
        );
    }

    #[test]
    fn filtered_by_a_query_or_a_folder() {
        let source = FakeSource::new(line(2), refs(None, None, &[]));
        let mut q = query();
        q.text = Some("fix".into());
        assert!(build("p_abcdefgh23", &q, &source).unwrap().filtered);
        assert!(!snap(&source).filtered);
    }

    #[test]
    fn a_repository_of_sha_256() {
        let mut rows = line(2);
        for (i, r) in rows.iter_mut().enumerate() {
            r.sha = format!("{}{i:024x}", sha(i));
            r.graph_parents = r
                .graph_parents
                .iter()
                .map(|_| format!("{}{:024x}", sha(i + 1), i + 1))
                .collect();
        }
        let s = snap(&FakeSource::new(rows, refs(None, None, &[])));
        assert_eq!(s.hash_len, 32);
        assert_eq!(s.shas.len(), 64);
        assert_eq!(items(&s.parents, 0), [1]);
    }

    #[test]
    fn an_answer_that_is_no_id_is_refused() {
        let mut rows = line(2);
        rows[1].sha = "not an id".into();
        assert!(matches!(
            error(&FakeSource::new(rows, refs(None, None, &[]))),
            BuildError::Internal(_)
        ));
    }
}
