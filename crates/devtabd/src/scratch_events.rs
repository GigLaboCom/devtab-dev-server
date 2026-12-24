//! `scratch.changed` (D63): every connected page whose browser profile holds it hears at once that a scratch on disk
//! was made, written, renamed or deleted, instead of asking `scratch.list` on a timer. The supervisor says so itself
//! after each change it makes
//! (`scratch.*`, `devtab scratch new`, the menu bar's New Scratch…, a change of folder), and a thread of its own
//! watches the folder for a change made outside the page (the system's file events through `notify`: `FSEvents`,
//! inotify, `ReadDirectoryChangesW` — never a poll). An event of the folder only wakes the thread; what changed is
//! found by listing the folder again ([`crate::scratches::Scratches::list`], which reads nothing a path from the
//! event named) and comparing it with what was last told. The same state is never told twice.
//!
//! A scratch gets its profile (`crate::profiles`) under the same lock its events are told under: one made for a
//! profile has it before the watching thread can see the file, and one that came from outside is given a profile before
//! anybody hears of it.

use crate::profiles::{Holder, Thing};
use crate::scratches::{Entry, Refused};
use crate::state::{Supervisor, lock};
use devtab_companion_api::events::ScratchChanged;
use devtab_companion_api::scratch::ScratchSummary;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the pages were last told of a scratch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Told {
    version: String,
    name: String,
    language: String,
}

impl Told {
    fn of(s: &ScratchSummary) -> Self {
        Self {
            version: s.version.clone(),
            name: s.name.clone(),
            language: s.language.clone(),
        }
    }
}

/// The state behind `scratch.changed`.
#[derive(Default)]
pub struct ScratchEvents {
    /// Each scratch as last told; `None` until the folder was first looked at (that look tells nothing: a page reads
    /// the list when it connects).
    told: Mutex<Option<HashMap<String, Told>>>,
    /// Wakes the watching thread (a change of the folder, or a write that may have made the folder).
    wake: Mutex<Option<Sender<()>>>,
}

impl ScratchEvents {
    /// Wakes the watching thread, if one runs: it looks at the folder again (and watches it, when it could not
    /// before or the folder changed).
    pub fn poke(&self) {
        if let Some(tx) = lock(&self.wake).as_ref() {
            let _ = tx.send(());
        }
    }
}

fn changed(id: &str, now: Option<&Told>) -> ScratchChanged {
    ScratchChanged {
        id: id.to_owned(),
        deleted: now.is_none(),
        version: now.map(|t| t.version.clone()),
        name: now.map(|t| t.name.clone()),
        language: now.map(|t| t.language.clone()),
    }
}

impl Supervisor {
    /// To the pages whose profile holds it, and to those that see everything.
    fn tell_scratch(&self, event: &ScratchChanged) {
        if let Ok(data) = serde_json::to_value(event) {
            self.hub.broadcast_to("scratch.changed", data, |conn| {
                self.sees_scratch(conn, &event.id)
            });
        }
    }

    /// Makes a scratch that belongs to `profiles` (ids).
    pub fn scratch_made(
        &self,
        profiles: &[String],
        make: impl FnOnce() -> Result<Entry, Refused>,
    ) -> Result<Entry, Refused> {
        let _told = lock(&self.scratch_events.told);
        let entry = make()?;
        self.profiles
            .hold(profiles, Thing::Scratch, &entry.summary.id);
        Ok(entry)
    }

    /// The scratches on disk that eyes see, by name. One no profile holds yet is given one first, so that a list is
    /// never short of it.
    pub fn scratches_seen(&self, holder: &Holder) -> std::io::Result<Vec<Entry>> {
        let told = lock(&self.scratch_events.told);
        let all = self.scratches.list()?;
        self.adopt_scratches(&all);
        drop(told);
        Ok(all
            .into_iter()
            .filter(|e| self.sees(holder, Thing::Scratch, &e.summary.id))
            .collect())
    }

    fn adopt_scratches(&self, all: &[Entry]) {
        let ids: Vec<String> = all.iter().map(|e| e.summary.id.clone()).collect();
        self.profiles.adopt(Thing::Scratch, &ids);
    }

    /// A scratch left a browser profile and stays in another: gone for the pages of that profile only.
    pub fn scratch_left(&self, id: &str, profile: &str) {
        let _told = lock(&self.scratch_events.told);
        if let Ok(data) = serde_json::to_value(changed(id, None)) {
            self.hub.broadcast_to("scratch.changed", data, |conn| {
                self.holder(conn) == Holder::Of(profile.to_owned())
            });
        }
    }

    /// A scratch the supervisor itself made, wrote or renamed: told unless the pages know it so already.
    pub fn scratch_saw(&self, summary: &ScratchSummary) {
        let now = Told::of(summary);
        let mut told = lock(&self.scratch_events.told);
        // A new scratch may have made the folder: the watching thread looks whether it can watch it now.
        let new = match told.as_mut() {
            Some(map) => {
                if map.get(&summary.id) == Some(&now) {
                    return;
                }
                map.insert(summary.id.clone(), now.clone()).is_none()
            }
            None => true,
        };
        self.tell_scratch(&changed(&summary.id, Some(&now)));
        drop(told);
        if new {
            self.scratch_events.poke();
        }
    }

    /// A scratch the supervisor itself deleted: told.
    pub fn scratch_gone(&self, id: &str) {
        let mut told = lock(&self.scratch_events.told);
        if let Some(map) = told.as_mut() {
            map.remove(id);
        }
        self.tell_scratch(&changed(id, None));
        self.profiles.forget(Thing::Scratch, id);
    }

    /// Lists the folder and tells each scratch that differs from what was last told: new, changed, renamed or
    /// gone. The first look only remembers. A folder that cannot be listed tells nothing (and is looked at again on
    /// the next event).
    pub fn rescan_scratches(&self) {
        let mut told = lock(&self.scratch_events.told);
        let Ok(list) = self.scratches.list() else {
            return;
        };
        self.adopt_scratches(&list);
        let now: HashMap<String, Told> = list
            .iter()
            .map(|e| (e.summary.id.clone(), Told::of(&e.summary)))
            .collect();
        if let Some(before) = told.as_ref() {
            // In the folder's order, then the gone ones by id: the same order every time.
            for e in &list {
                let id = &e.summary.id;
                if before.get(id) != now.get(id) {
                    self.tell_scratch(&changed(id, now.get(id)));
                }
            }
            let mut gone: Vec<&String> =
                before.keys().filter(|id| !now.contains_key(*id)).collect();
            gone.sort();
            for id in gone {
                self.tell_scratch(&changed(id, None));
            }
        }
        *told = Some(now);
    }

    /// Starts the thread that watches the scratches' folder: it looks at the folder once (remembering it), then again
    /// at each event of the folder or of its `.meta/`, and follows a change of folder.
    pub fn start_scratch_watch(self: &Arc<Self>) {
        let (tx, rx) = mpsc::channel();
        {
            let mut wake = lock(&self.scratch_events.wake);
            if wake.is_some() {
                return;
            }
            *wake = Some(tx.clone());
        }
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("scratch-watch".into())
            .spawn(move || watch_loop(&weak, &tx, &rx));
    }
}

/// The folder watched now, and whether its `.meta/` is watched too.
struct Watching {
    dir: PathBuf,
    meta: bool,
    watcher: notify::RecommendedWatcher,
}

/// A watcher of `dir` (not of its subfolders) that wakes the thread on each event but a mere access; `None` when
/// the folder cannot be watched now (not there yet: the first write makes it and wakes the thread).
fn watch(dir: &std::path::Path, tx: &Sender<()>) -> Option<Watching> {
    use notify::Watcher as _;
    let tx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !matches!(e.kind, notify::EventKind::Access(_))) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| tracing::warn!("the scratches' folder cannot be watched: {e}"))
    .ok()?;
    watcher
        .watch(dir, notify::RecursiveMode::NonRecursive)
        .map_err(|e| tracing::debug!("the scratches' folder is not watched yet: {e}"))
        .ok()?;
    Some(Watching {
        dir: dir.to_path_buf(),
        meta: false,
        watcher,
    })
}

fn watch_loop(weak: &std::sync::Weak<Supervisor>, tx: &Sender<()>, rx: &Receiver<()>) {
    use notify::Watcher as _;
    let mut watching: Option<Watching> = None;
    loop {
        {
            let Some(sup) = weak.upgrade() else { return };
            if sup.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let dir = sup.scratches.dir();
            if watching.as_ref().is_none_or(|w| w.dir != dir) {
                // A look first: listing makes the default folder when it is not there yet, so that it can be
                // watched; the look after the watch starts sees what changed in between.
                sup.rescan_scratches();
                watching = watch(&dir, tx);
            }
            if let Some(w) = watching.as_mut().filter(|w| !w.meta) {
                let meta = dir.join(".meta");
                // Only a real folder: a symlink named `.meta` is not followed.
                if std::fs::symlink_metadata(&meta).is_ok_and(|m| m.is_dir()) {
                    w.meta = w
                        .watcher
                        .watch(&meta, notify::RecursiveMode::NonRecursive)
                        .is_ok();
                }
            }
            sup.rescan_scratches();
        }
        if !next_wake(weak, rx) {
            return;
        }
    }
}

/// Waits for the next wake and takes every one queued with it; false when the supervisor is gone. The timeout only
/// lets the thread end with the supervisor: nothing is looked at without an event.
fn next_wake(weak: &std::sync::Weak<Supervisor>, rx: &Receiver<()>) -> bool {
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(()) => {
                while rx.try_recv().is_ok() {}
                return true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if weak.strong_count() == 0 {
                    return false;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}
