//! What the companion itself knows about a project's files between runs (§5.3 S6, §7.2): when it last watched the
//! project, the stretches of time it did not (gaps), the paths it saw as regular files inside the project, and the
//! paths it once saw as something else. `snapshots/<project id>/known.json`, 0600, rewritten whole through a
//! temporary file.
//!
//! The paths matter for files that are gone: the server's history of a deleted path is served only when the
//! companion saw that path as a regular file, never after it saw a symlink or a folder there, and only up to shortly
//! after the last time it saw a regular file (a symlink swapped in later and snapshotted by the server stays out).

use crate::dirs::{ensure_private_dir, write_private};
use devtab_companion_api::later::Word;
use devtab_companion_api::methods::GapCause;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, Read as _};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Most regular paths remembered per project; the ones seen longest ago go first.
pub const MAX_PATHS: usize = 50_000;
/// Most gaps remembered per project; the oldest go first.
pub const MAX_GAPS: usize = 100;
/// A server point of a deleted path is served up to this long after the companion last saw a regular file there.
pub const SEEN_SLACK_MS: u64 = 2_000;

/// A stretch of time in which the companion did not watch the project, or — with `cause` — watched it while the
/// system did not report every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapEntry {
    pub from: u64,
    pub to: u64,
    /// Files the reconciliation found changed or gone in it.
    pub paths: u64,
    /// Why, when the companion was running (`lost-events`); absent for a stretch it did not watch. A later version's
    /// word reads as a stretch nobody watched, and stays in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Word<GapCause>>,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl GapEntry {
    pub fn new(from: u64, to: u64, paths: u64, cause: Option<GapCause>) -> Self {
        Self {
            from,
            to,
            paths,
            cause: cause.map(Word::Known),
            other: serde_json::Map::new(),
        }
    }

    /// The cause, when this version knows it.
    pub fn known_cause(&self) -> Option<GapCause> {
        self.cause.as_ref().and_then(Word::known).copied()
    }
}

/// The known state of one project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    /// When the companion last watched the project: written every minute, when it stops watching, and after a
    /// reconciliation.
    pub seen_ms: Option<u64>,
    pub gaps: Vec<GapEntry>,
    /// Paths seen as regular files inside the project, with when they were last seen so.
    pub regular: BTreeMap<String, u64>,
    /// Paths once seen as a symlink or a special file.
    pub tainted: BTreeSet<String>,
    /// Paths a reconciliation found gone (a "Deleted while away" point is kept once).
    pub gone: BTreeSet<String>,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Known {
    /// Notes that `rel` was seen as a regular file at `now_ms`.
    pub fn saw_regular(&mut self, rel: &str, now_ms: u64) {
        self.regular.insert(rel.to_owned(), now_ms);
        self.gone.remove(rel);
    }

    /// Notes that `rel` was seen as something else than a regular file.
    pub fn saw_other(&mut self, rel: &str) {
        self.tainted.insert(rel.to_owned());
    }

    /// Notes a stretch the companion did not watch.
    pub fn add_gap(&mut self, gap: GapEntry) {
        self.gaps.push(gap);
        if self.gaps.len() > MAX_GAPS {
            let extra = self.gaps.len() - MAX_GAPS;
            self.gaps.drain(..extra);
        }
    }

    /// When a server point of the deleted path `rel` may be served up to (S6), or `None` if never.
    pub fn deleted_served_until(&self, rel: &str) -> Option<u64> {
        if self.tainted.contains(rel) {
            return None;
        }
        self.regular
            .get(rel)
            .map(|t| t.saturating_add(SEEN_SLACK_MS))
    }

    fn trim(&mut self) {
        if self.regular.len() > MAX_PATHS {
            let mut by_age: Vec<(u64, String)> =
                self.regular.iter().map(|(p, t)| (*t, p.clone())).collect();
            by_age.sort();
            for (_, p) in by_age.into_iter().take(self.regular.len() - MAX_PATHS) {
                self.regular.remove(&p);
            }
        }
        // `tainted` is never trimmed: forgetting it would serve what a symlink led to.
        while self.gone.len() > MAX_PATHS {
            let Some(first) = self.gone.iter().next().cloned() else {
                break;
            };
            self.gone.remove(&first);
        }
    }
}

/// The known state of every project, cached in memory.
pub struct KnownStore {
    root: PathBuf,
    cache: Mutex<HashMap<String, Known>>,
}

fn file_of(root: &std::path::Path, project: &str) -> Option<PathBuf> {
    devtab_server_client::Window::for_project(project)
        .is_some()
        .then(|| root.join(project).join("known.json"))
}

impl KnownStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn read(&self, project: &str) -> Option<Known> {
        let file = file_of(&self.root, project)?;
        let mut text = String::new();
        crate::sys::open_read_nofollow(&file)
            .ok()?
            .take(64 << 20)
            .read_to_string(&mut text)
            .ok()?;
        serde_json::from_str(&text)
            .inspect_err(|_| {
                // Kept: it says which paths were once a symlink, whose history is never served.
                let _ = std::fs::rename(&file, file.with_extension("json.bad"));
                tracing::warn!("{project}: known.json did not parse; kept as known.json.bad");
            })
            .ok()
    }

    /// The known state of a project, if the companion has one.
    pub fn get(&self, project: &str) -> Option<Known> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(k) = cache.get(project) {
            return Some(k.clone());
        }
        let k = self.read(project)?;
        cache.insert(project.to_owned(), k.clone());
        Some(k)
    }

    /// Changes the known state of a project (an empty one when there is none) and writes it.
    pub fn update<T>(&self, project: &str, f: impl FnOnce(&mut Known) -> T) -> io::Result<T> {
        let file = file_of(&self.root, project)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a project id"))?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let mut known = match cache.get(project) {
            Some(k) => k.clone(),
            None => self.read(project).unwrap_or_default(),
        };
        let out = f(&mut known);
        known.trim();
        if cache.get(project) != Some(&known) {
            if let Some(dir) = file.parent() {
                ensure_private_dir(&self.root)?;
                ensure_private_dir(dir)?;
            }
            let text = serde_json::to_vec(&known).map_err(io::Error::other)?;
            write_private(&file, &text)?;
            cache.insert(project.to_owned(), known);
        }
        Ok(out)
    }

    /// Forgets a project's known state in memory (its folder was removed).
    pub fn forget(&self, project: &str) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(project);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_paths_are_served_only_as_long_as_they_were_seen_regular() {
        let mut k = Known::default();
        assert_eq!(k.deleted_served_until("a.txt"), None);
        k.saw_regular("a.txt", 1_000);
        assert_eq!(k.deleted_served_until("a.txt"), Some(1_000 + SEEN_SLACK_MS));
        k.saw_other("a.txt");
        k.saw_regular("a.txt", 5_000);
        assert_eq!(k.deleted_served_until("a.txt"), None);
    }

    #[test]
    fn the_state_is_kept_private_and_bounded() {
        let dir = std::env::temp_dir().join(format!("devtabd-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = KnownStore::new(dir.clone());
        let p = "p_abcdefgh23";
        assert!(store.get(p).is_none());
        store
            .update(p, |k| {
                k.seen_ms = Some(7);
                for i in 0..(MAX_GAPS + 5) {
                    k.add_gap(GapEntry::new(i as u64, i as u64 + 1, 0, None));
                }
            })
            .unwrap();
        let again = KnownStore::new(dir.clone());
        let k = again.get(p).unwrap();
        assert_eq!(k.seen_ms, Some(7));
        assert_eq!(k.gaps.len(), MAX_GAPS);
        assert_eq!(k.gaps[0].from, 5);
        let mode =
            |p: &std::path::Path| crate::sys::privacy_mode(p, &std::fs::metadata(p).unwrap());
        assert_eq!(mode(&dir.join(p).join("known.json")), 0o600);
        assert_eq!(mode(&dir.join(p)), 0o700);
        assert!(store.update("../x", |_| ()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_gap_says_its_cause_only_when_it_has_one() {
        use devtab_companion_api::methods::GapCause;
        let away = GapEntry::new(1, 2, 3, None);
        let lost = GapEntry::new(1, 2, 3, Some(GapCause::LostEvents));
        assert_eq!(
            serde_json::to_string(&away).unwrap(),
            "{\"from\":1,\"to\":2,\"paths\":3}"
        );
        assert_eq!(
            serde_json::to_string(&lost).unwrap(),
            "{\"from\":1,\"to\":2,\"paths\":3,\"cause\":\"lost-events\"}"
        );
        // A file of an earlier version reads as it was; the cause round-trips.
        let read: GapEntry = serde_json::from_str("{\"from\":1,\"to\":2,\"paths\":3}").unwrap();
        assert_eq!(read, away);
        let read: GapEntry = serde_json::from_str(&serde_json::to_string(&lost).unwrap()).unwrap();
        assert_eq!(read, lost);
        // The API's gap and event say it the same way, and only when there is one.
        let gap = devtab_companion_api::methods::Gap {
            from: 1,
            to: 2,
            cause: None,
        };
        assert_eq!(
            serde_json::to_value(&gap).unwrap(),
            serde_json::json!({"from": 1, "to": 2})
        );
        let event = devtab_companion_api::events::HistoryGap {
            from: 1,
            to: 2,
            paths: 3,
            cause: Some(GapCause::LostEvents),
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({"from": 1, "to": 2, "paths": 3, "cause": "lost-events"})
        );
    }

    #[test]
    fn what_a_later_version_wrote_does_not_lose_which_paths_were_symlinks() {
        let dir = std::env::temp_dir().join(format!("devtabd-known-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = "p_abcdefgh23";
        let store = KnownStore::new(dir.clone());
        store
            .update(p, |k| {
                k.saw_other("link.txt");
                k.add_gap(GapEntry::new(1, 2, 3, Some(GapCause::LostEvents)));
            })
            .unwrap();
        let path = dir.join(p).join("known.json");
        let read = || -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
        };
        let mut file = read();
        file["later"] = serde_json::json!([1]);
        file["gaps"][0]["cause"] = serde_json::json!("a-later-cause");
        file["gaps"][0]["later"] = serde_json::json!(1);
        std::fs::write(&path, file.to_string()).unwrap();
        let store = KnownStore::new(dir.clone());
        store.update(p, |k| k.saw_regular("link.txt", 9)).unwrap();
        let known = store.get(p).unwrap();
        assert_eq!(known.deleted_served_until("link.txt"), None);
        assert_eq!(known.gaps[0].known_cause(), None);
        let written = read();
        for part in ["later", "gaps", "tainted"] {
            assert_eq!(written[part], file[part], "{part}");
        }
        // One that is no JSON any more is put aside, not written over.
        std::fs::write(&path, "{").unwrap();
        KnownStore::new(dir.clone())
            .update(p, |k| k.seen_ms = Some(1))
            .unwrap();
        let aside = dir.join(p).join("known.json.bad");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
