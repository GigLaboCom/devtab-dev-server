//! Browser profiles (`profiles.json`, 0600): which projects and scratches each profile holds, so that two browser
//! profiles on one companion are two sets of folders. A profile is known by the install numbers of the pages that
//! are it (`hello.install`); the number is the page's own word, and the separation a convenience, not a boundary.
//! Rights and the local history stay with the folder.
//!
//! What a profile holds is written only here: `config.toml` and the scratches' records say nothing of it, so the
//! version before this file reads its own files as it did, shows everything to everyone, and leaves this file alone;
//! after it, the profiles hold what they held ([`Supervisor::profiles_started`] gives what came meanwhile without a
//! profile to the one chosen with `devtab profile use`, else to all).
//!
//! A list is never shorter than it should be without a word: a page takes a scratch missing from `scratch.list` for
//! deleted and drops its own copy. A file that cannot be read, or that a newer version wrote, is never written over,
//! and every method about a project, a scratch or a session answers an error until the person puts it right
//! ([`Holder::Unread`]).
//!
//! Who sees what is asked in one place, before a call's handler (`crate::api::profiles::refused`), and here by the
//! events ([`Supervisor::sees_project`], [`Supervisor::sees_scratch`]).

use crate::api::conn::Conn;
use crate::changes::ChangeError;
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::MenuBarProfile;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::later::Word;
use devtab_companion_api::profile::{
    DEFAULT_NAME, HelloProfile, OwnProfile, PageBrowser, ProfileChoice, ProfileCleared,
    ProfileLine, ProfileProject, ProfileSummary, ProfilesList, WelcomeProfile, check_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

/// The version of `profiles.json` this companion writes. A field added later keeps it: what a version does not know
/// it keeps as it found it (`other`).
const VERSION: u32 = 1;

/// A connection's time is written to disk only when the one there is older than this: a page connects often.
const SEEN_KEPT_MS: u64 = 60 * 60 * 1000;

/// One browser profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    id: String,
    name: String,
    /// The person gave the name.
    #[serde(default)]
    named: bool,
    /// When they gave it (0: they did not).
    #[serde(default)]
    named_ms: u64,
    /// The install numbers of the pages that are this profile.
    installs: Vec<String>,
    /// The ids of its projects and scratches.
    projects: Vec<String>,
    scratches: Vec<String>,
    /// When a page of it was last connected.
    #[serde(default)]
    seen_ms: u64,
    /// The browser of each install number whose page said it, or whose origin told it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    browsers: BTreeMap<String, Word<PageBrowser>>,
    /// What a later version added.
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Profile {
    fn own(&self) -> OwnProfile {
        OwnProfile {
            id: self.id.clone(),
            name: self.name.clone(),
            named: self.named,
            named_ms: self.named_ms,
        }
    }

    /// Takes the name a page or the person gave at `at`, when it is later than the one there. Whether it changed.
    fn take_name(&mut self, name: &str, at: u64) -> bool {
        if self.named && at <= self.named_ms {
            return false;
        }
        name.clone_into(&mut self.name);
        self.named = true;
        self.named_ms = at;
        true
    }

    fn holds(&self, thing: Thing, what: &str) -> bool {
        thing.of(self).iter().any(|id| id == what)
    }

    /// The browsers of its pages, each once, in the order the numbers joined.
    fn browsers(&self) -> Vec<PageBrowser> {
        let mut found = Vec::new();
        for install in &self.installs {
            if let Some(Word::Known(browser)) = self.browsers.get(install)
                && !found.contains(browser)
            {
                found.push(*browser);
            }
        }
        found
    }

    /// Notes the browser of one of its numbers. Whether it is new.
    fn runs_in(&mut self, install: &str, browser: PageBrowser) -> bool {
        self.browsers
            .insert(install.to_owned(), Word::Known(browser))
            != Some(Word::Known(browser))
    }
}

/// `profiles.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    version: u32,
    /// The profile of `devtab profile use`.
    #[serde(rename = "use", default, skip_serializing_if = "Option::is_none")]
    used: Option<String>,
    profiles: Vec<Profile>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            version: VERSION,
            used: None,
            profiles: Vec::new(),
            other: Map::new(),
        }
    }
}

impl Stored {
    fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    fn of_install(&self, install: &str) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|p| p.installs.iter().any(|i| i == install))
    }

    /// The name of a profile whose person gave none: its browser's, with 4 characters of the number's hash when
    /// another profile has that name, 6 when that one is taken too; `DevTabDev-` and the characters while the browser is
    /// not known. The page offers a name by the same rule (the extension's `profileName.ts`).
    fn default_name(&self, install: &str, browser: Option<PageBrowser>) -> String {
        let taken = |name: &str| {
            self.profiles
                .iter()
                .any(|p| p.name.to_lowercase() == name.to_lowercase())
        };
        let hash = crate::api::text_hash(install);
        let start = match browser.map(PageBrowser::display_name) {
            Some(name) if !taken(name) => return name.to_owned(),
            Some(name) => format!("{name}-"),
            None => DEFAULT_NAME.to_owned(),
        };
        let short = format!("{start}{}", &hash[..4]);
        if taken(&short) {
            format!("{start}{}", &hash[..6])
        } else {
            short
        }
    }

    /// A new profile of `install`, holding what `holds` names. Its id.
    fn add(
        &mut self,
        install: &str,
        browser: Option<PageBrowser>,
        holds: Holds,
        now: u64,
    ) -> std::io::Result<String> {
        let id = crate::config::new_profile_id(&|id| self.get(id).is_some())?;
        self.profiles.push(Profile {
            id: id.clone(),
            name: self.default_name(install, browser),
            installs: vec![install.to_owned()],
            projects: holds.projects,
            scratches: holds.scratches,
            seen_ms: now,
            browsers: browser
                .map(|b| (install.to_owned(), Word::Known(b)))
                .into_iter()
                .collect(),
            ..Profile::default()
        });
        Ok(id)
    }

    /// The profiles a folder or a scratch without one goes to: the one of `devtab profile use`, else all.
    fn homes(&self) -> Vec<String> {
        match self.used.as_ref().filter(|id| self.get(id).is_some()) {
            Some(id) => vec![id.clone()],
            None => self.profiles.iter().map(|p| p.id.clone()).collect(),
        }
    }
}

/// Ids a profile holds.
#[derive(Debug, Clone, Default)]
struct Holds {
    projects: Vec<String>,
    scratches: Vec<String>,
}

/// Whether an id is a project's or a scratch's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    Project,
    Scratch,
}

impl Thing {
    fn of(self, p: &Profile) -> &Vec<String> {
        match self {
            Thing::Project => &p.projects,
            Thing::Scratch => &p.scratches,
        }
    }

    fn of_mut(self, p: &mut Profile) -> &mut Vec<String> {
        match self {
            Thing::Project => &mut p.projects,
            Thing::Scratch => &mut p.scratches,
        }
    }
}

/// What `profile.setBrowser` changed.
#[derive(Debug, Clone, Copy, Default)]
pub struct BrowserLearned {
    /// The browser of the number was not known, or another.
    pub changed: bool,
    /// The profile took the browser's name.
    pub renamed: bool,
}

struct State {
    stored: Stored,
    /// Why the file is not used: nothing is written then.
    unread: Option<String>,
    /// There was no file: the profiles of the known browsers are still to be made.
    fresh: bool,
}

/// `profiles.json` and what the supervisor knows from it.
pub struct Profiles {
    path: PathBuf,
    state: Mutex<State>,
}

/// Which profile's eyes a connection sees with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// The page named no install number (or the relay no origin): everything, as before there were profiles.
    Everyone,
    /// The profile of its number.
    Of(String),
    /// The number is new and the person has not said which profile it is.
    NotChosen,
    /// `profiles.json` could not be read.
    Unread,
}

fn unread(why: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Internal,
        format!("which browser profile holds what could not be read, so nothing is listed: {why}"),
    )
}

fn no_profile(key: &str) -> ChangeError {
    ChangeError::Api(ErrorBody::new(
        ErrorCode::NotFound,
        format!(
            "no browser profile `{}`: `devtab profile list` shows their names and ids",
            key.escape_debug()
        ),
    ))
}

impl Profiles {
    /// Reads the file. A file that cannot be read or used, or that a newer version wrote, is left as it is; the
    /// second value says so, for `companion.state` and `devtab doctor`.
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let (stored, unread, fresh) = match std::fs::read(&path) {
            Ok(bytes) => match Self::parse(&bytes) {
                Ok(stored) => (stored, None, false),
                Err(why) => (Stored::default(), Some(why), false),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Stored::default(), None, true),
            Err(e) => (
                Stored::default(),
                Some(format!("profiles.json cannot be read ({e})")),
                false,
            ),
        };
        let problem = unread.as_ref().map(|why| {
            format!(
                "{why}: no browser profile is shown its projects, scratches and terminal sessions, so that none goes \
                 missing without a word. Put the file right, or move it away, and start the companion again; without \
                 the file every browser profile holds everything again"
            )
        });
        (
            Self {
                path,
                state: Mutex::new(State {
                    stored,
                    unread,
                    fresh,
                }),
            },
            problem,
        )
    }

    fn parse(bytes: &[u8]) -> Result<Stored, String> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|_| "profiles.json is not the JSON the companion wrote".to_owned())?;
        match value.get("version").and_then(Value::as_u64) {
            Some(v) if v == u64::from(VERSION) => {}
            Some(v) if v > u64::from(VERSION) => {
                return Err("profiles.json was written by a newer version of the companion".into());
            }
            _ => return Err("profiles.json names no version the companion knows".into()),
        }
        serde_json::from_value(value)
            .map_err(|_| "profiles.json is not in the shape the companion wrote".to_owned())
    }

    fn save(&self, stored: &Stored) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(stored).map_err(std::io::Error::other)?;
        crate::dirs::write_private(&self.path, text.as_bytes())
    }

    /// A look at the profiles; `Err`: why they are not known.
    fn read<T>(&self, f: impl FnOnce(&Stored) -> T) -> Result<T, String> {
        let state = lock(&self.state);
        match &state.unread {
            Some(why) => Err(why.clone()),
            None => Ok(f(&state.stored)),
        }
    }

    /// The same for the terminal.
    fn shown<T>(&self, f: impl FnOnce(&Stored) -> T) -> Result<T, ChangeError> {
        self.read(f).map_err(|why| ChangeError::Api(unread(&why)))
    }

    /// A change the person or a page asked for: written first, and not made when it cannot be.
    fn change<T>(
        &self,
        f: impl FnOnce(&mut Stored) -> Result<T, ChangeError>,
    ) -> Result<T, ChangeError> {
        let mut state = lock(&self.state);
        if let Some(why) = &state.unread {
            return Err(ChangeError::Api(unread(why)));
        }
        let mut next = state.stored.clone();
        let out = f(&mut next)?;
        if next != state.stored {
            self.save(&next).map_err(|e| {
                ChangeError::Failed(format!("profiles.json cannot be written: {e}"))
            })?;
            state.stored = next;
        }
        Ok(out)
    }

    /// A change that follows something already done (a folder added, a page connected): kept until the companion
    /// stops even when it cannot be written now, and written with the next one.
    fn note<T>(&self, f: impl FnOnce(&mut Stored) -> T) -> Option<T> {
        let mut state = lock(&self.state);
        if state.unread.is_some() {
            return None;
        }
        let before = state.stored.clone();
        let out = f(&mut state.stored);
        if state.stored != before
            && let Err(e) = self.save(&state.stored)
        {
            tracing::warn!("profiles.json cannot be written: {e}");
        }
        Some(out)
    }

    /// The first start with this file: a profile that holds everything for each known browser (`installs`: its
    /// number and when it was last seen). Written as a whole or not at all, so one cut short is done again.
    fn fill(&self, installs: &[(String, u64)], all: &Holds) {
        let mut state = lock(&self.state);
        if !state.fresh || !state.stored.profiles.is_empty() {
            return;
        }
        let mut next = Stored::default();
        for (install, seen) in installs {
            if next.of_install(install).is_none()
                && let Err(e) = next.add(install, None, all.clone(), *seen)
            {
                tracing::warn!("no id for a browser profile: {e}");
            }
        }
        if let Err(e) = self.save(&next) {
            tracing::warn!("profiles.json cannot be written: {e}");
        }
        state.stored = next;
        state.fresh = false;
    }

    /// Drops the projects the companion no longer has (`all`: the ones it has).
    fn drop_projects_but(&self, all: &[String]) {
        self.note(|s| {
            for p in &mut s.profiles {
                p.projects.retain(|id| all.contains(id));
            }
        });
    }

    /// Gives the ids no profile holds to the profile of `devtab profile use`, else to all.
    pub fn adopt(&self, thing: Thing, all: &[String]) {
        self.note(|s| {
            let held: HashSet<&String> = s.profiles.iter().flat_map(|p| thing.of(p)).collect();
            let lost: Vec<String> = all
                .iter()
                .filter(|id| !held.contains(id))
                .cloned()
                .collect();
            if lost.is_empty() {
                return;
            }
            let homes = s.homes();
            for p in s.profiles.iter_mut().filter(|p| homes.contains(&p.id)) {
                thing.of_mut(p).extend(lost.iter().cloned());
            }
        });
    }

    fn holder_of(&self, install: &str) -> Holder {
        match self.read(|s| s.of_install(install).map(|p| p.id.clone())) {
            Err(_) => Holder::Unread,
            Ok(Some(id)) => Holder::Of(id),
            Ok(None) => Holder::NotChosen,
        }
    }

    /// Whether the profile `id` holds a project or a scratch.
    fn holds(&self, id: &str, thing: Thing, what: &str) -> bool {
        self.read(|s| s.get(id).is_some_and(|p| p.holds(thing, what)))
            .unwrap_or(false)
    }

    /// The ids of the profiles that hold it.
    pub fn holders(&self, thing: Thing, what: &str) -> Vec<String> {
        self.read(|s| {
            s.profiles
                .iter()
                .filter(|p| p.holds(thing, what))
                .map(|p| p.id.clone())
                .collect()
        })
        .unwrap_or_default()
    }

    /// The names of profiles, in the order given.
    pub fn names(&self, ids: &[String]) -> Vec<String> {
        self.read(|s| {
            ids.iter()
                .filter_map(|id| s.get(id))
                .map(|p| p.name.clone())
                .collect()
        })
        .unwrap_or_default()
    }

    /// Puts a project or a scratch into profiles; the ones that did not hold it. What was done before stays done when
    /// the file cannot be written: the next start gives it to a profile again.
    pub fn hold(&self, ids: &[String], thing: Thing, what: &str) -> Vec<String> {
        self.note(|s| {
            let mut joined = Vec::new();
            for p in s.profiles.iter_mut().filter(|p| ids.contains(&p.id)) {
                if !p.holds(thing, what) {
                    thing.of_mut(p).push(what.to_owned());
                    joined.push(p.id.clone());
                }
            }
            joined
        })
        .unwrap_or_default()
    }

    /// Takes a project or a scratch out of one profile, when another holds it too: the ids of the others. Empty: no
    /// other profile holds it, and nothing changed.
    pub fn let_go(&self, id: &str, thing: Thing, what: &str) -> Result<Vec<String>, ChangeError> {
        self.change(|s| {
            let others: Vec<String> = s
                .profiles
                .iter()
                .filter(|p| p.id != id && p.holds(thing, what))
                .map(|p| p.id.clone())
                .collect();
            if !others.is_empty()
                && let Some(p) = s.get_mut(id)
            {
                thing.of_mut(p).retain(|i| i != what);
            }
            Ok(others)
        })
    }

    /// Forgets a project or a scratch that is no more.
    pub fn forget(&self, thing: Thing, what: &str) {
        self.note(|s| {
            for p in &mut s.profiles {
                thing.of_mut(p).retain(|i| i != what);
            }
        });
    }

    /// The install numbers of the profiles that hold it, when some profile does not: which browser to start for it.
    /// `None`: any will do.
    pub fn installs_holding(&self, thing: Thing, what: &str) -> Option<Vec<String>> {
        self.read(|s| {
            let holding: Vec<&Profile> =
                s.profiles.iter().filter(|p| p.holds(thing, what)).collect();
            (!holding.is_empty() && holding.len() < s.profiles.len())
                .then(|| holding.iter().flat_map(|p| p.installs.clone()).collect())
        })
        .ok()
        .flatten()
    }

    /// A profile by its id or its name (without case): the terminal's `--profile`.
    pub fn find(&self, key: &str) -> Result<String, ChangeError> {
        self.shown(|s| {
            if s.get(key).is_some() {
                return Ok(key.to_owned());
            }
            let wanted = key.to_lowercase();
            let named: Vec<&str> = s
                .profiles
                .iter()
                .filter(|p| p.name.to_lowercase() == wanted)
                .map(|p| p.id.as_str())
                .collect();
            match named.as_slice() {
                [] => Err(no_profile(key)),
                [one] => Ok((*one).to_owned()),
                many => Err(ChangeError::Refused(format!(
                    "{} browser profiles are named `{}`: name one by its id ({})",
                    many.len(),
                    key.escape_debug(),
                    many.join(", ")
                ))),
            }
        })?
    }
}

impl Supervisor {
    /// Which profile's eyes a connection sees with.
    pub fn holder(&self, conn: &Conn) -> Holder {
        conn.install()
            .map_or(Holder::Everyone, |install| self.profiles.holder_of(install))
    }

    /// Whether eyes see a project or a scratch.
    pub fn sees(&self, holder: &Holder, thing: Thing, what: &str) -> bool {
        match holder {
            Holder::Everyone => true,
            Holder::Of(id) => self.profiles.holds(id, thing, what),
            Holder::NotChosen | Holder::Unread => false,
        }
    }

    pub fn sees_project(&self, conn: &Conn, id: &str) -> bool {
        self.sees(&self.holder(conn), Thing::Project, id)
    }

    pub fn sees_scratch(&self, conn: &Conn, id: &str) -> bool {
        self.sees(&self.holder(conn), Thing::Scratch, id)
    }

    /// Whether eyes see a terminal session: the profile it was started in, and every profile one that belongs to none
    /// (`devtab run`, a page without an install number).
    pub fn sees_session(holder: &Holder, owner: Option<&str>) -> bool {
        match holder {
            Holder::Everyone => true,
            Holder::Of(id) => owner.is_none_or(|o| o == id),
            Holder::NotChosen | Holder::Unread => false,
        }
    }

    /// Whether a connection is a page of one of these profiles, or one that sees everything.
    fn is_of(&self, conn: &Conn, profiles: &[String]) -> bool {
        match self.holder(conn) {
            Holder::Everyone => true,
            Holder::Of(id) => profiles.contains(&id),
            Holder::NotChosen | Holder::Unread => false,
        }
    }

    fn project_ids(&self) -> Vec<String> {
        lock(&self.config)
            .projects
            .iter()
            .map(|p| p.id.clone())
            .collect()
    }

    /// The scratches on disk; `None` when their folder cannot be listed now.
    fn scratch_ids(&self) -> Option<Vec<String>> {
        self.scratches
            .list()
            .ok()
            .map(|all| all.into_iter().map(|e| e.summary.id).collect())
    }

    /// Everything the companion has now, for a profile that holds all of it. A folder of scratches that cannot be
    /// listed adds none: they are given to a profile once it can ([`Profiles::adopt`]).
    fn everything(&self) -> Holds {
        Holds {
            projects: self.project_ids(),
            scratches: self.scratch_ids().unwrap_or_default(),
        }
    }

    /// The companion started: the first time, a profile for each browser it knows, holding everything; every time,
    /// a project that is no more goes, and what came without a profile (from the version before, or by hand) gets one.
    /// A scratch that is not in the folder keeps its profiles: a chosen folder that was moved away is made anew, empty,
    /// and once it is back each profile holds its own again; an id that never comes back is shown and counted nowhere.
    /// `config_read`: false when `config.toml` was not used, so that no project is known now.
    pub fn profiles_started(&self, config_read: bool) {
        let all = self.everything();
        self.profiles.fill(&self.browser_memory.numbers(), &all);
        if config_read {
            self.profiles.drop_projects_but(&all.projects);
            self.profiles.adopt(Thing::Project, &all.projects);
        }
        self.profiles.adopt(Thing::Scratch, &all.scratches);
    }

    /// A page said `hello` with an install number: its profile as `welcome.profile` gives it. A new number gets a
    /// profile that holds everything when its page cannot ask the person (`said` is `None`: an older extension) or
    /// when there is no other profile; else the person is asked.
    pub fn profile_arrived(
        &self,
        conn: &Conn,
        install: &str,
        said: Option<HelloProfile>,
    ) -> WelcomeProfile {
        let can_ask = said.is_some();
        conn.set_install(install.to_owned(), self.hello_name(said));
        // A page says its browser after the `welcome`; one that does not is known by its origin, where that tells it.
        let browser = conn
            .origin()
            .and_then(|origin| PageBrowser::of_origin(&origin));
        if let Some(browser) = browser {
            conn.set_browser(browser);
        }
        let now = self.clock.now_ms();
        let Ok((known, alone)) = self
            .profiles
            .read(|s| (s.of_install(install).is_some(), s.profiles.is_empty()))
        else {
            return WelcomeProfile::Unavailable;
        };
        let mut new = false;
        if !known && (alone || !can_ask) {
            let all = self.everything();
            new = self
                .profiles
                .note(|s| {
                    // Another connection may have come first: of this number, or of another that is now a profile.
                    s.of_install(install).is_none()
                        && (!can_ask || s.profiles.is_empty())
                        && s.add(install, browser, all, now).is_ok()
                })
                .unwrap_or(false);
            conn.made_profile.store(new, Ordering::SeqCst);
        }
        let Holder::Of(id) = self.holder(conn) else {
            return WelcomeProfile::Choose {
                profiles: self.profile_choices(),
            };
        };
        self.profile_seen(&id, now, true);
        if let Some(browser) = browser {
            self.profiles
                .note(|s| s.get_mut(&id).map(|p| p.runs_in(install, browser)));
        }
        let renamed = self.take_hello_name(conn, &id);
        if new || renamed {
            self.tell_profiles();
        }
        self.own_profile(&id)
            .map_or(WelcomeProfile::Unavailable, WelcomeProfile::Chosen)
    }

    /// The name of `hello.profile` when it may be kept, with its time (never later than now).
    fn hello_name(&self, said: Option<HelloProfile>) -> Option<(String, u64)> {
        let said = said?;
        let name = said.name?;
        if let Err(why) = check_name(&name, self.limits.max_profile_name_chars) {
            tracing::warn!("hello.profile.name was not kept: {why}");
            return None;
        }
        Some((name, said.named_ms.unwrap_or(0).min(self.clock.now_ms())))
    }

    /// The name the page said in `hello`, given to its profile when it is the later one. Whether it changed.
    fn take_hello_name(&self, conn: &Conn, id: &str) -> bool {
        let Some((name, at)) = conn.hello_name() else {
            return false;
        };
        self.profiles
            .note(|s| s.get_mut(id).is_some_and(|p| p.take_name(name, *at)))
            .unwrap_or(false)
    }

    /// A page of the profile is there now. With `write` on disk too, when what is there is old; else with the next
    /// change.
    pub fn profile_seen(&self, id: &str, now: u64, write: bool) {
        let mut state = lock(&self.profiles.state);
        if state.unread.is_some() {
            return;
        }
        let Some(p) = state.stored.get_mut(id) else {
            return;
        };
        let old = now.saturating_sub(p.seen_ms) >= SEEN_KEPT_MS;
        p.seen_ms = p.seen_ms.max(now);
        if write
            && old
            && let Err(e) = self.profiles.save(&state.stored)
        {
            tracing::warn!("profiles.json cannot be written: {e}");
        }
    }

    fn own_profile(&self, id: &str) -> Option<OwnProfile> {
        self.profiles
            .read(|s| s.get(id).map(Profile::own))
            .ok()
            .flatten()
    }

    /// `profiles.changed` to every connection, each with its own profile.
    pub fn tell_profiles(&self) {
        self.hub
            .broadcast_changed_with(true, "profiles.changed", |conn| {
                let profile = match self.holder(conn) {
                    Holder::Of(id) => self.own_profile(&id),
                    _ => None,
                };
                serde_json::to_value(devtab_companion_api::events::ProfilesChanged { profile })
                    .unwrap_or_default()
            });
    }

    /// The profiles with a page connected now.
    fn connected_profiles(&self) -> HashSet<String> {
        self.hub
            .connections()
            .iter()
            .filter_map(|c| match self.holder(c) {
                Holder::Of(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// Every profile with the ids of its things that are there now, projects in the companion's order.
    fn profiles_now(&self) -> Result<Vec<Profile>, String> {
        let projects = self.project_ids();
        let scratches = self.scratch_ids();
        let connected = self.connected_profiles();
        let now = self.clock.now_ms();
        self.profiles.read(|s| {
            s.profiles
                .iter()
                .cloned()
                .map(|mut p| {
                    let held = std::mem::take(&mut p.projects);
                    p.projects = projects
                        .iter()
                        .filter(|id| held.contains(id))
                        .cloned()
                        .collect();
                    if let Some(there) = &scratches {
                        p.scratches.retain(|id| there.contains(id));
                    }
                    if connected.contains(&p.id) {
                        p.seen_ms = now;
                    }
                    p
                })
                .collect()
        })
    }

    fn profile_choices(&self) -> Vec<ProfileChoice> {
        self.profiles_now()
            .unwrap_or_default()
            .into_iter()
            .map(|p| ProfileChoice {
                projects: count(&p.projects),
                scratches: count(&p.scratches),
                id: p.id,
                name: p.name,
                seen_ms: p.seen_ms,
            })
            .collect()
    }

    /// `profiles.list`.
    pub fn profiles_list(&self, conn: &Conn) -> Result<ProfilesList, ErrorBody> {
        let profile = match self.holder(conn) {
            Holder::Of(id) => Some(id),
            _ => None,
        };
        let all = self.profiles_now().map_err(|why| unread(&why))?;
        let config = lock(&self.config);
        let project = |id: &String| {
            let entry = config.project(id)?;
            Some(ProfileProject {
                id: entry.id.clone(),
                name: entry
                    .root
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned()),
                display_path: self.display(&entry.root),
            })
        };
        let profiles = all
            .into_iter()
            .map(|p| (p.browsers(), p))
            .map(|(browsers, p)| ProfileSummary {
                projects: p.projects.iter().filter_map(project).collect(),
                scratches: count(&p.scratches),
                id: p.id,
                name: p.name,
                named: p.named,
                named_ms: p.named_ms,
                seen_ms: p.seen_ms,
                browsers,
            })
            .collect();
        Ok(ProfilesList { profile, profiles })
    }

    /// `profile.choose`: the connection's number joins `chosen`, or gets a new, empty profile.
    pub fn profile_choose(
        &self,
        conn: &Conn,
        chosen: Option<&str>,
    ) -> Result<OwnProfile, ErrorBody> {
        let install = conn.install().ok_or_else(no_install)?;
        let browser = conn.browser();
        let now = self.clock.now_ms();
        let id = self
            .profiles
            .change(|s| {
                if let Some(p) = s.of_install(install) {
                    return if chosen == Some(p.id.as_str()) {
                        Ok(p.id.clone())
                    } else {
                        Err(ErrorBody::new(
                            ErrorCode::ProfileChosen,
                            "this page has a browser profile already; nothing changed",
                        )
                        .with_data(json!({ "profile": p.id }))
                        .into())
                    };
                }
                let Some(id) = chosen else {
                    return s.add(install, browser, Holds::default(), now).map_err(|e| {
                        ChangeError::Failed(format!("no id for a browser profile: {e}"))
                    });
                };
                let p = s.get_mut(id).ok_or_else(|| {
                    ErrorBody::new(ErrorCode::NotFound, "no such browser profile")
                })?;
                p.installs.push(install.to_owned());
                if let Some(browser) = browser {
                    p.runs_in(install, browser);
                }
                p.seen_ms = p.seen_ms.max(now);
                Ok(p.id.clone())
            })
            .map_err(ChangeError::for_page)?;
        self.take_hello_name(conn, &id);
        self.own_profile(&id).ok_or_else(crate::api::internal)
    }

    /// Gives a profile a name now (`profile.setName`, `devtab profile rename`).
    fn name_profile(&self, id: &str, name: &str) -> Result<OwnProfile, ChangeError> {
        let now = self.clock.now_ms();
        self.profiles.change(|s| {
            let p = s.get_mut(id).ok_or_else(|| no_profile(id))?;
            // The last word, also over a name given this very millisecond.
            let at = now.max(p.named_ms.saturating_add(1));
            p.take_name(name, at);
            Ok(p.own())
        })
    }

    /// `profile.setName`: the page's own profile; the name was checked.
    pub fn profile_set_name(&self, conn: &Conn, name: &str) -> Result<OwnProfile, ErrorBody> {
        let id = self.own_id(conn)?;
        self.name_profile(&id, name).map_err(ChangeError::for_page)
    }

    /// `profile.setBrowser`: kept with the page's install number, and with the connection until its profile is chosen. A
    /// profile the page's own `hello` made, whose name is still the one made without the browser, is named by it: nobody
    /// has seen that name. No other name changes.
    pub fn profile_set_browser(
        &self,
        conn: &Conn,
        browser: PageBrowser,
    ) -> Result<BrowserLearned, ErrorBody> {
        let install = conn.install().ok_or_else(no_install)?;
        conn.set_browser(browser);
        let made = conn.made_profile.swap(false, Ordering::SeqCst);
        self.profiles
            .change(|s| {
                let known = s.default_name(install, Some(browser));
                let mut learned = BrowserLearned::default();
                let Some(id) = s.of_install(install).map(|p| p.id.clone()) else {
                    return Ok(learned);
                };
                if let Some(p) = s.get_mut(&id) {
                    learned.changed = p.runs_in(install, browser);
                    if made && !p.named && p.name.starts_with(DEFAULT_NAME) {
                        p.name = known;
                        learned.renamed = true;
                    }
                }
                Ok(learned)
            })
            .map_err(ChangeError::for_page)
    }

    /// The id of the page's profile, or why it has none.
    pub fn own_id(&self, conn: &Conn) -> Result<String, ErrorBody> {
        match self.holder(conn) {
            Holder::Of(id) => Ok(id),
            Holder::Everyone => Err(no_install()),
            Holder::NotChosen => Err(not_chosen()),
            Holder::Unread => Err(self.unread_error()),
        }
    }

    /// The error of every method about a profile's things while `profiles.json` cannot be read.
    pub fn unread_error(&self) -> ErrorBody {
        self.profiles
            .read(|_| ())
            .err()
            .map_or_else(crate::api::internal, |why| unread(&why))
    }

    // -----------------------------------------------------------------------------------------------------------
    // Where a new folder or scratch goes

    /// The profile a folder or a scratch from the terminal, the menu bar or "Open With" goes to when none is named:
    /// the one of `devtab profile use`, else the one whose page was active last, else the one seen last. `None` while
    /// the companion knows no profile, or could not read them (the next start gives it to one).
    fn default_profile(&self) -> Option<String> {
        let used = self
            .profiles
            .read(|s| s.used.clone().filter(|id| s.get(id).is_some()))
            .ok()?;
        used.or_else(|| {
            let of = |c: &Conn| match self.holder(c) {
                Holder::Of(id) => Some(id),
                _ => None,
            };
            self.hub
                .pick(&[], |c, _| of(c).is_some())
                .and_then(|c| of(&c))
        })
        .or_else(|| {
            self.profiles
                .read(|s| {
                    s.profiles
                        .iter()
                        .max_by_key(|p| p.seen_ms)
                        .map(|p| p.id.clone())
                })
                .ok()
                .flatten()
        })
    }

    /// The profiles the terminal's `--profile` names, each once; without one, the one in effect.
    pub fn target_profiles(&self, named: &[String]) -> Result<Vec<String>, ChangeError> {
        if named.is_empty() {
            return Ok(self.default_profile().into_iter().collect());
        }
        let mut ids: Vec<String> = Vec::new();
        for key in named {
            let id = self.profiles.find(key)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    /// The profile a page's own addition goes to: its own, and for a page without one the terminal's.
    pub fn targets_of(&self, conn: &Conn) -> Vec<String> {
        match self.holder(conn) {
            Holder::Of(id) => vec![id],
            _ => self.default_profile().into_iter().collect(),
        }
    }

    /// The page's profile, when a terminal's `devtab add` without `--profile` would add to another.
    pub fn missed_by_terminal(&self, profiles: &[String]) -> Option<String> {
        let page = profiles.first()?;
        (self.default_profile().as_ref() != Some(page)).then(|| page.clone())
    }

    /// The name of the profile a page's folder goes to, when the companion knows several.
    pub fn name_among_several(&self, profiles: &[String]) -> Option<String> {
        let several = self
            .profiles
            .read(|s| s.profiles.len() > 1)
            .unwrap_or(false);
        several.then(|| self.profiles.names(profiles))?.pop()
    }

    /// The profiles the menu bar offers for "Add Project": none while there is one or none, so that the menu asks
    /// nothing it need not.
    pub fn menu_bar_profiles(&self) -> Vec<MenuBarProfile> {
        let target = self.default_profile();
        let all = self
            .profiles
            .read(|s| {
                s.profiles
                    .iter()
                    .map(|p| MenuBarProfile {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        target: target.as_ref() == Some(&p.id),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if all.len() > 1 { all } else { Vec::new() }
    }

    // -----------------------------------------------------------------------------------------------------------
    // `devtab profile`

    /// `devtab profile list`.
    pub fn profile_lines(&self) -> Result<Vec<ProfileLine>, ChangeError> {
        let connected = self.connected_profiles();
        let target = self.default_profile();
        let used = self.profiles.shown(|s| s.used.clone())?;
        let all = self
            .profiles_now()
            .map_err(|why| ChangeError::Api(unread(&why)))?;
        Ok(all
            .into_iter()
            .map(|p| ProfileLine {
                projects: count(&p.projects),
                scratches: count(&p.scratches),
                connected: connected.contains(&p.id),
                target: target.as_ref() == Some(&p.id),
                used: used.as_ref() == Some(&p.id),
                browsers: p.browsers(),
                id: p.id,
                name: p.name,
                seen_ms: p.seen_ms,
            })
            .collect())
    }

    fn profile_line(&self, id: &str) -> Result<ProfileLine, ChangeError> {
        self.profile_lines()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| no_profile(id))
    }

    /// `devtab profile rename`: open pages are told, closed ones hear it in their next `welcome`.
    pub fn profile_rename(&self, key: &str, name: &str) -> Result<ProfileLine, ChangeError> {
        check_name(name, self.limits.max_profile_name_chars)
            .map_err(|why| ChangeError::Refused(why.into()))?;
        let id = self.profiles.find(key)?;
        self.name_profile(&id, name)?;
        self.tell_profiles();
        self.profile_line(&id)
    }

    /// `devtab profile use <profile>` and `--none`: the profile in effect now, if any.
    pub fn profile_use(&self, key: Option<&str>) -> Result<Option<ProfileLine>, ChangeError> {
        let id = key.map(|k| self.profiles.find(k)).transpose()?;
        self.profiles.change(|s| {
            s.used.clone_from(&id);
            Ok(())
        })?;
        Ok(self.profile_lines()?.into_iter().find(|p| p.target))
    }

    /// `devtab profile clear`: what another profile holds too leaves this one; the rest stays and is named.
    pub fn profile_clear(&self, key: &str) -> Result<ProfileCleared, ChangeError> {
        let id = self.profiles.find(key)?;
        // What is there now: an id of something gone meanwhile is neither named nor counted.
        let there = self
            .profiles_now()
            .map_err(|why| ChangeError::Api(unread(&why)))?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| no_profile(key))?;
        let ((projects, projects_left), (scratches, scratches_left)) =
            self.profiles.change(|s| {
                let split = |thing: Thing| -> (Vec<String>, Vec<String>) {
                    thing.of(&there).iter().cloned().partition(|what| {
                        s.profiles
                            .iter()
                            .any(|p| p.id != id && p.holds(thing, what))
                    })
                };
                let (projects, scratches) = (split(Thing::Project), split(Thing::Scratch));
                if let Some(p) = s.get_mut(&id) {
                    p.projects.retain(|i| !projects.0.contains(i));
                    p.scratches.retain(|i| !scratches.0.contains(i));
                }
                Ok((projects, scratches))
            })?;
        if !projects.is_empty() {
            for project in &projects {
                self.unsubscribe_profile(&id, project);
            }
            self.tell_projects(std::slice::from_ref(&id));
        }
        for scratch in &scratches {
            self.scratch_left(scratch, &id);
        }
        self.tell_profiles();
        let roots = |ids: &[String]| -> Vec<String> {
            let config = lock(&self.config);
            ids.iter()
                .filter_map(|i| config.project(i))
                .map(|e| self.display(&e.root))
                .collect()
        };
        let names = |ids: &[String]| -> Vec<String> {
            ids.iter()
                .map(|i| {
                    self.scratches
                        .find(i)
                        .map_or_else(|_| i.clone(), |e| e.summary.name)
                })
                .collect()
        };
        Ok(ProfileCleared {
            projects: roots(&projects),
            scratches: names(&scratches),
            projects_left: roots(&projects_left),
            scratches_left: names(&scratches_left),
            profile: self.profile_line(&id)?,
        })
    }

    // -----------------------------------------------------------------------------------------------------------
    // What the pages of a profile hear

    /// A project left a profile and stays in another: the profile's pages hear nothing more of it.
    pub fn unsubscribe_profile(&self, profile: &str, project: &str) {
        for conn in self.hub.connections() {
            if self.holder(&conn) == Holder::Of(profile.to_owned()) {
                lock(&conn.subscriptions).remove(project);
            }
        }
    }

    /// `projects.changed` to the pages of these profiles, and to those that see everything.
    pub fn tell_projects(&self, profiles: &[String]) {
        self.hub
            .broadcast_to("projects.changed", json!({}), |conn| {
                self.is_of(conn, profiles)
            });
    }
}

fn count(ids: &[String]) -> u32 {
    u32::try_from(ids.len()).unwrap_or(u32::MAX)
}

/// `profile-not-chosen` of a page that named no install number.
fn no_install() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ProfileNotChosen,
        "this page named no install number in `hello`, so it has no browser profile",
    )
    .with_data(json!({"reason": "no-install"}))
}

/// `profile-not-chosen` until the person says which profile the page is.
pub fn not_chosen() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ProfileNotChosen,
        "which browser profile this page is has not been chosen yet: call profile.choose first",
    )
    .with_data(json!({"reason": "choose"}))
}
