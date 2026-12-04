//! The snapshots the supervisor keeps: at most [`MAX_GRAPH_SNAPSHOTS`] for the whole companion, each dropped after
//! [`SNAPSHOT_IDLE_MS`] without a look, all of a project when it is removed. A snapshot is opened again for the same
//! project and query while its refs are the same; a build runs outside the store's lock, and a second opening of
//! the same key waits for it instead of building again. Time is the supervisor's clock, given by the caller.

use super::build::{BuildError, build_limited};
use super::source::GraphSource;
use super::{GraphQuery, MAX_GRAPH_ROWS, MAX_GRAPH_SNAPSHOTS, SNAPSHOT_IDLE_MS, Snapshot};
use crate::state::lock;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

pub struct GraphStore {
    state: Mutex<State>,
    /// `limits.maxGraphRows`.
    max_rows: usize,
    /// `limits.maxGraphSnapshots`.
    max_snapshots: usize,
    /// Told when an opening starts to wait for a build of another (the tests' signal, instead of time).
    #[cfg(test)]
    waiting: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl Default for GraphStore {
    fn default() -> Self {
        Self::with_limits(MAX_GRAPH_ROWS as u64, MAX_GRAPH_SNAPSHOTS as u64)
    }
}

#[derive(Default)]
struct State {
    /// At most [`MAX_GRAPH_SNAPSHOTS`].
    snapshots: Vec<Entry>,
    /// The builds running now.
    building: HashMap<(String, GraphQuery), Arc<Building>>,
}

struct Entry {
    snap: Arc<Snapshot>,
    last_used_ms: u64,
    dirty: bool,
}

/// One build, for the openings that wait for it.
#[derive(Default)]
struct Building {
    outcome: Mutex<Option<Result<Arc<Snapshot>, BuildError>>>,
    done: Condvar,
}

/// A snapshot taken from the store, and whether the repository changed (`git.changed`) since it was last checked.
pub struct Held {
    pub snap: Arc<Snapshot>,
    pub dirty: bool,
}

impl State {
    fn drop_idle(&mut self, now_ms: u64) {
        self.snapshots
            .retain(|e| now_ms.saturating_sub(e.last_used_ms) < SNAPSHOT_IDLE_MS);
    }

    /// Keeps `snap`; past `max` snapshots, the one used longest ago goes.
    fn keep(&mut self, snap: Arc<Snapshot>, now_ms: u64, max: usize) {
        self.snapshots.push(Entry {
            snap,
            last_used_ms: now_ms,
            dirty: false,
        });
        while self.snapshots.len() > max {
            let oldest = self
                .snapshots
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_used_ms)
                .map_or(0, |(i, _)| i);
            self.snapshots.remove(oldest);
        }
    }
}

/// The build of one key: its outcome reaches the openings waiting for it, and the key is free again, also when the
/// build panics.
struct Turn<'a> {
    store: &'a GraphStore,
    key: (String, GraphQuery),
    building: Arc<Building>,
    now_ms: u64,
}

impl Turn<'_> {
    fn finish(self, outcome: &Result<Arc<Snapshot>, BuildError>) {
        {
            let mut state = lock(&self.store.state);
            state.building.remove(&self.key);
            if let Ok(snap) = outcome {
                state.keep(snap.clone(), self.now_ms, self.store.max_snapshots);
            }
        }
        *lock(&self.building.outcome) = Some(outcome.clone());
        self.building.done.notify_all();
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut outcome = lock(&self.building.outcome);
        if outcome.is_none() {
            lock(&self.store.state).building.remove(&self.key);
            *outcome = Some(Err(BuildError::Internal(
                "the build of the snapshot failed",
            )));
            self.building.done.notify_all();
        }
    }
}

/// The outcome of another opening's build.
fn wait(building: &Building) -> Result<Arc<Snapshot>, BuildError> {
    let mut outcome = lock(&building.outcome);
    loop {
        if let Some(outcome) = outcome.as_ref() {
            return outcome.clone();
        }
        outcome = building
            .done
            .wait(outcome)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

impl GraphStore {
    /// A store of snapshots of at most `max_rows` rows, at most `max_snapshots` of them (`welcome.limits`).
    pub fn with_limits(max_rows: u64, max_snapshots: u64) -> Self {
        Self {
            state: Mutex::default(),
            max_rows: usize::try_from(max_rows).unwrap_or(usize::MAX),
            max_snapshots: usize::try_from(max_snapshots).unwrap_or(usize::MAX),
            #[cfg(test)]
            waiting: Mutex::default(),
        }
    }

    /// The snapshot of `query` in `project` and whether it is the one kept before (`reused`): kept while the refs
    /// are what it read; built otherwise (or the build of another opening waited for). `None` when the project is
    /// not in a repository.
    pub fn open(
        &self,
        project: &str,
        query: &GraphQuery,
        source: &dyn GraphSource,
        now_ms: u64,
    ) -> Result<Option<(Arc<Snapshot>, bool)>, BuildError> {
        let kept = {
            let mut state = lock(&self.state);
            state.drop_idle(now_ms);
            state
                .snapshots
                .iter()
                .find(|e| e.snap.project == project && e.snap.query == *query)
                .map(|e| e.snap.clone())
        };
        if !source.repository() {
            return Ok(None);
        }
        if let Some(snap) = kept {
            let refs = source.refs().map_err(BuildError::Source)?;
            let mut state = lock(&self.state);
            if refs == snap.refs_seen {
                match state
                    .snapshots
                    .iter_mut()
                    .find(|e| Arc::ptr_eq(&e.snap, &snap))
                {
                    Some(e) => {
                        e.last_used_ms = now_ms;
                        e.dirty = false;
                    }
                    // Dropped by another opening meanwhile: kept again.
                    None => state.keep(snap.clone(), now_ms, self.max_snapshots),
                }
                return Ok(Some((snap, true)));
            }
            state.snapshots.retain(|e| !Arc::ptr_eq(&e.snap, &snap));
        }
        let key = (project.to_owned(), query.clone());
        let (building, mine) = {
            let mut state = lock(&self.state);
            if let Some(b) = state.building.get(&key) {
                (b.clone(), false)
            } else {
                let b = Arc::new(Building::default());
                state.building.insert(key.clone(), b.clone());
                (b, true)
            }
        };
        if !mine {
            #[cfg(test)]
            if let Some(waiting) = lock(&self.waiting).as_ref() {
                let _ = waiting.send(());
            }
            return wait(&building).map(|snap| Some((snap, false)));
        }
        let turn = Turn {
            store: self,
            key,
            building,
            now_ms,
        };
        let outcome = build_limited(project, query, source, self.max_rows).map(Arc::new);
        turn.finish(&outcome);
        outcome.map(|snap| Some((snap, false)))
    }

    /// The snapshot `id` of `project` (a snapshot of another project is as unknown as one that does not exist).
    pub fn get(&self, project: &str, id: &str, now_ms: u64) -> Option<Held> {
        let mut state = lock(&self.state);
        state.drop_idle(now_ms);
        let e = state
            .snapshots
            .iter_mut()
            .find(|e| e.snap.id == id && e.snap.project == project)?;
        e.last_used_ms = now_ms;
        Some(Held {
            snap: e.snap.clone(),
            dirty: e.dirty,
        })
    }

    /// The repository of `project` changed (`git.changed`): its snapshots are checked before they are read again.
    pub fn mark_dirty(&self, project: &str) {
        for e in &mut lock(&self.state).snapshots {
            if e.snap.project == project {
                e.dirty = true;
            }
        }
    }

    /// The refs of the snapshot `id` of `project` were read again and are what it read: the mark of a change goes.
    pub fn checked(&self, project: &str, id: &str) {
        for e in &mut lock(&self.state).snapshots {
            if e.snap.id == id && e.snap.project == project {
                e.dirty = false;
            }
        }
    }

    /// The history changed under the snapshot `id` of `project`: it goes.
    pub fn discard(&self, project: &str, id: &str) {
        lock(&self.state)
            .snapshots
            .retain(|e| !(e.snap.id == id && e.snap.project == project));
    }

    /// `project` was removed: its snapshots go.
    pub fn forget(&self, project: &str) {
        lock(&self.state)
            .snapshots
            .retain(|e| e.snap.project != project);
    }
}

#[cfg(test)]
mod tests {
    use super::super::source::fake::{FakeSource, Gate, line, refs};
    use super::super::{GraphOrder, RefKind};
    use super::*;
    use crate::clock::{Clock, ManualClock};

    const A: &str = "p_aaaaaaaaaa";
    const B: &str = "p_bbbbbbbbbb";

    fn query(text: Option<&str>) -> GraphQuery {
        GraphQuery {
            order: GraphOrder::Grouped,
            text: text.map(str::to_owned),
            author: None,
            path: None,
        }
    }

    fn source() -> FakeSource {
        FakeSource::new(
            line(12),
            refs(Some("main"), Some(0), &[(RefKind::Local, "main", 0)]),
        )
    }

    fn open(
        store: &GraphStore,
        project: &str,
        q: &GraphQuery,
        s: &FakeSource,
        now: u64,
    ) -> (Arc<Snapshot>, bool) {
        store.open(project, q, s, now).unwrap().unwrap()
    }

    #[test]
    fn store_reuses_same_refs() {
        let store = GraphStore::default();
        let s = source();
        let (first, reused) = open(&store, A, &query(None), &s, 1);
        assert!(!reused);
        let chunks = s.chunks();
        let (second, reused) = open(&store, A, &query(None), &s, 2);
        assert!(reused);
        assert_eq!(first.id, second.id);
        assert_eq!(s.chunks(), chunks);
        assert_eq!(chunks, 1);
    }

    #[test]
    fn reused_open_is_cheap() {
        let store = GraphStore::default();
        let s = source();
        open(&store, A, &query(None), &s, 1);
        let (refs, chunks, emails) = (s.refs_reads(), s.chunks(), s.email_reads());
        open(&store, A, &query(None), &s, 2);
        assert_eq!(s.refs_reads() - refs, 1);
        assert_eq!(s.chunks() - chunks, 0);
        assert_eq!(s.email_reads() - emails, 0);
    }

    #[test]
    fn store_rebuilds_on_new_refs() {
        let store = GraphStore::default();
        let s = source();
        let (first, _) = open(&store, A, &query(None), &s, 1);
        s.set_refs(refs(Some("main"), Some(1), &[(RefKind::Local, "main", 1)]));
        let (second, reused) = open(&store, A, &query(None), &s, 2);
        assert!(!reused);
        assert_ne!(first.id, second.id);
        assert_eq!(second.head_row, Some(1));
        assert!(store.get(A, &first.id, 3).is_none());
        assert!(store.get(A, &second.id, 3).is_some());
    }

    #[test]
    fn store_waits_for_a_running_build() {
        let store = Arc::new(GraphStore::default());
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (waiting_tx, waiting) = std::sync::mpsc::channel();
        *lock(&store.waiting) = Some(waiting_tx);
        let mut s = source();
        s.gate = Some(Gate::new(entered_tx));
        let s = Arc::new(s);
        let first = {
            let (store, s) = (store.clone(), s.clone());
            std::thread::spawn(move || open(&store, A, &query(None), &s, 1))
        };
        // The first build holds its first chunk.
        entered.recv().unwrap();
        let second = {
            let (store, s) = (store.clone(), s.clone());
            std::thread::spawn(move || open(&store, A, &query(None), &s, 1))
        };
        // The second opening waits for the first build; then the build goes on.
        waiting.recv().unwrap();
        s.gate.as_ref().unwrap().open();
        let (a, _) = first.join().unwrap();
        let (b, reused) = second.join().unwrap();
        assert_eq!(a.id, b.id);
        assert!(!reused);
        assert_eq!(s.chunks(), 1, "the chunks of one build");
        assert_eq!(s.refs_reads(), 2);
    }

    #[test]
    fn store_evicts_least_recent() {
        let store = GraphStore::default();
        let s = source();
        let clock = ManualClock::at(1000);
        let mut ids = Vec::new();
        for text in ["a", "b", "c", "d"] {
            let (snap, _) = open(&store, A, &query(Some(text)), &s, clock.now_ms());
            ids.push(snap.id.clone());
            clock.advance(10);
        }
        let now = clock.now_ms();
        assert!(store.get(A, &ids[0], now).is_none(), "the oldest went");
        for id in &ids[1..] {
            assert!(store.get(A, id, now).is_some());
        }
        assert_eq!(lock(&store.state).snapshots.len(), MAX_GRAPH_SNAPSHOTS);
    }

    #[test]
    fn store_evicts_the_one_used_longest_ago() {
        let store = GraphStore::default();
        let s = source();
        let (a, _) = open(&store, A, &query(Some("a")), &s, 1);
        let (b, _) = open(&store, A, &query(Some("b")), &s, 2);
        let (c, _) = open(&store, A, &query(Some("c")), &s, 3);
        assert!(store.get(A, &a.id, 4).is_some());
        open(&store, A, &query(Some("d")), &s, 5);
        assert!(store.get(A, &b.id, 6).is_none());
        assert!(store.get(A, &a.id, 6).is_some() && store.get(A, &c.id, 6).is_some());
    }

    #[test]
    fn store_drops_idle() {
        let store = GraphStore::default();
        let s = source();
        let clock = ManualClock::at(5000);
        let (snap, _) = open(&store, A, &query(None), &s, clock.now_ms());
        clock.advance(SNAPSHOT_IDLE_MS - 1);
        assert!(store.get(A, &snap.id, clock.now_ms()).is_some());
        clock.advance(SNAPSHOT_IDLE_MS);
        assert!(store.get(A, &snap.id, clock.now_ms()).is_none());
    }

    #[test]
    fn store_other_project_is_unknown() {
        let store = GraphStore::default();
        let s = source();
        let (snap, _) = open(&store, A, &query(None), &s, 1);
        assert!(store.get(B, &snap.id, 2).is_none());
        assert!(store.get(A, "g_aaaaaaaaaa", 2).is_none());
        assert!(store.get(A, &snap.id, 2).is_some());
    }

    #[test]
    fn forget_removes_project_snapshots() {
        let store = GraphStore::default();
        let s = source();
        let (a, _) = open(&store, A, &query(None), &s, 1);
        let (b, _) = open(&store, B, &query(None), &s, 1);
        store.forget(A);
        assert!(store.get(A, &a.id, 2).is_none());
        assert!(store.get(B, &b.id, 2).is_some());
    }

    #[test]
    fn mark_dirty_marks_all_of_project() {
        let store = GraphStore::default();
        let s = source();
        let (a1, _) = open(&store, A, &query(None), &s, 1);
        let (a2, _) = open(&store, A, &query(Some("x")), &s, 1);
        let (b, _) = open(&store, B, &query(None), &s, 1);
        store.mark_dirty(A);
        assert!(store.get(A, &a1.id, 2).unwrap().dirty);
        assert!(store.get(A, &a2.id, 2).unwrap().dirty);
        assert!(!store.get(B, &b.id, 2).unwrap().dirty);
        // An opening that finds the same refs takes the mark off.
        open(&store, A, &query(None), &s, 3);
        assert!(!store.get(A, &a1.id, 4).unwrap().dirty);
    }

    #[test]
    fn no_repository_no_snapshot() {
        let store = GraphStore::default();
        let mut s = source();
        s.repository = false;
        assert!(store.open(A, &query(None), &s, 1).unwrap().is_none());
        assert_eq!((s.refs_reads(), s.chunks()), (0, 0));
    }

    #[test]
    fn a_failed_build_keeps_nothing() {
        let store = GraphStore::default();
        let mut s = source();
        s.cancel_after_chunks = Some(0);
        assert_eq!(
            store.open(A, &query(None), &s, 1).err(),
            Some(BuildError::Cancelled)
        );
        assert!(lock(&store.state).snapshots.is_empty());
        assert!(lock(&store.state).building.is_empty());
    }
}
