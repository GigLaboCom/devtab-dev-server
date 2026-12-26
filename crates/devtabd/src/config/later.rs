//! What a later version wrote into `config.toml` and this one does not know. Versions of one major number read each
//! other's files: a person may come back to this version, and update again, and find everything in its place.
//!
//! - **A key** that is not known is left out before the file is read, named in the log and by `devtab doctor`, and
//!   written back where it was with every change of the file.
//! - **A word** a known key does not have here (`watch = "hybrid"`) is replaced for this version's own use by the word
//!   that allows the least ([`WORDS`]) and written back as it was, until the person chooses another.
//! - **A restriction that is not understood must not leave anything freer**, and a slip of the pen in one must not pass
//!   in silence either; this version cannot tell the two apart, so it treats both in the stricter way, for what they
//!   concern and nothing else:
//!   - anything not known in a project's entry: that project is not opened;
//!   - in a trusted folder's entry: the folder is not trusted, and the projects in it are not opened;
//!   - in a permission to push: there is no permission;
//!   - in `[files]`, or in a section spelt almost like it: open files that run by themselves are read-only;
//!   - in `[secrets]`, or in a section spelt almost like it: a name or a list of names counts as more secret names and
//!     nothing is excepted; anything else there, and no project is opened.
//!
//! So a later version writes a restriction into one of those places, and what is harmless into a section of its own,
//! by project id (as `history_exclude` and `push_allowed` are). A known key keeps its type and its bounds: a value out
//! of them still refuses the whole file, as does a file that is not TOML or has another `version`.

use super::{
    BrowserSection, CapturedEnv, Config, FilesSection, GlobalEnv, HistoryKeep, HistorySection,
    IntegrationSection, LocationEntry, OpenWithSection, ProjectEntry, PushAllowed, RemovedEntry,
    ScratchesSection, SecretsSection, ServerSection, UrlSection,
};
use devtab_companion_api::admin::{
    BrowserKind, ExtensionChannel, HistoryWatch, LineSeparator, LinkOutside, ServerGit, WhenClosed,
};
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{CreatedVia, FileMode, LocationMode, ProjectClass, Via};
use serde::de::{Deserialize, Deserializer, Error as _, Visitor};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use toml::{Table, Value};

/// The names of a type's fields in the file, as `serde` declares them: never a list to keep by hand.
pub(crate) fn names<T: Deserialize<'static>>() -> &'static [&'static str] {
    struct Asked<'a>(&'a Cell<&'static [&'static str]>);
    impl<'de> Deserializer<'de> for Asked<'_> {
        type Error = serde::de::value::Error;
        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            _visitor: V,
        ) -> Result<V::Value, Self::Error> {
            self.0.set(fields);
            Err(Self::Error::custom("asked for its names only"))
        }
        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Self::Error> {
            Err(Self::Error::custom("not a struct"))
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
            unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any
        }
    }
    let fields = Cell::new(&[][..]);
    let _ = T::deserialize(Asked(&fields));
    fields.get()
}

type Names = fn() -> &'static [&'static str];

/// Every table of the file but the entries of lists, with the names this version knows in it. `[update]` keeps what it
/// does not know by itself (`devtab_update::settings`).
const SECTIONS: [(&[&str], Names); 13] = [
    (&[], names::<Config>),
    (&["server"], names::<ServerSection>),
    (&["limits"], names::<Limits>),
    (&["env"], names::<CapturedEnv>),
    (&["env_add"], names::<GlobalEnv>),
    (&["files"], names::<FilesSection>),
    (&["secrets"], names::<SecretsSection>),
    (&["browser"], names::<BrowserSection>),
    (&["integration"], names::<IntegrationSection>),
    (&["integration", "open_with"], names::<OpenWithSection>),
    (&["integration", "url"], names::<UrlSection>),
    (&["scratches"], names::<ScratchesSection>),
    (&["history"], names::<HistorySection>),
];

/// A key whose value is one of a set of words, the word that stands for one not known (none: the key is left out),
/// and the keys that mean nothing without it, left out with it.
struct Word {
    at: &'static [&'static str],
    key: &'static str,
    known: fn(&Value) -> bool,
    instead: Option<&'static str>,
    with: &'static [&'static str],
}

fn is<T: Deserialize<'static>>(value: &Value) -> bool {
    T::deserialize(value.clone()).is_ok()
}

const fn word(
    at: &'static [&'static str],
    key: &'static str,
    known: fn(&Value) -> bool,
    instead: Option<&'static str>,
) -> Word {
    Word {
        at,
        key,
        known,
        instead,
        with: &[],
    }
}

/// The words of the file outside the entries of lists. Where they differ, the one that allows or does the least.
const WORDS: [Word; 9] = [
    word(&[], "delete", |v| v.as_str() == Some("trash"), None),
    // Through the companion's own git program, which refuses what the server must not run.
    word(&["server"], "git", is::<ServerGit>, None),
    word(&["server"], "line_separator", is::<LineSeparator>, None),
    word(&["history"], "watch", is::<HistoryWatch>, None),
    word(&["files"], "executes", is::<FileMode>, Some("read")),
    word(
        &["integration"],
        "when_closed",
        is::<WhenClosed>,
        Some("notify"),
    ),
    word(
        &["integration", "url"],
        "outside",
        is::<LinkOutside>,
        Some("refuse"),
    ),
    Word {
        at: &["browser"],
        key: "kind",
        known: is::<BrowserKind>,
        instead: None,
        with: &["path", "profile"],
    },
    word(&["browser"], "extension", is::<ExtensionChannel>, None),
];

/// Values of one section this version replaced for itself: what the file said, and what this version writes there as
/// long as nobody changed it. `None`: no such key.
#[derive(Debug, Clone, PartialEq)]
struct Replaced {
    at: Vec<String>,
    written: BTreeMap<String, Option<Value>>,
    instead: BTreeMap<String, Option<Value>>,
}

/// An entry of a list with something in it that is not known: as the file has it, and as this version read it.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    raw: Table,
    read: Table,
}

/// Everything in `config.toml` this version does not know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rest {
    keys: Vec<(Vec<String>, Value)>,
    words: Vec<Replaced>,
    projects: BTreeMap<String, Entry>,
    locations: BTreeMap<String, Entry>,
    push: Vec<(String, Table)>,
    removed: Vec<Table>,
    /// Why no project is opened: something in `[secrets]` that cannot be taken for the name of a secret.
    no_project: Option<String>,
    /// What each unread project's entry holds, for the reason it is not opened.
    said: Vec<String>,
}

/// What the entries of the file's lists and the secret names became besides the table the strict types read.
#[derive(Default)]
pub(super) struct Aside {
    pub secret_names: Vec<String>,
    pub nothing_excepted: bool,
    pub files_read_only: bool,
}

fn quoted(names: &[String]) -> String {
    let all: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    all.join(", ")
}

/// Whether `name` is `known` with a slip of the pen: at most `slips` letters added, left out or changed.
fn almost(name: &str, known: &str, slips: usize) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (
        name.to_lowercase().chars().take(64).collect(),
        known.chars().collect(),
    );
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()] <= slips
}

fn table_at<'a>(file: &'a mut Table, at: &[impl AsRef<str>]) -> Option<&'a mut Table> {
    at.iter().try_fold(file, |t, key| {
        t.get_mut(key.as_ref()).and_then(Value::as_table_mut)
    })
}

/// The same, made when it is not there.
fn table_made<'a>(file: &'a mut Table, at: &[String]) -> Option<&'a mut Table> {
    at.iter().try_fold(file, |t, key| {
        t.entry(key.clone())
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
    })
}

/// The keys of `table` that are not among `known`, taken out of it.
fn unknown(table: &mut Table, known: &[&str]) -> Vec<(String, Value)> {
    let names: Vec<String> = table
        .keys()
        .filter(|k| !known.contains(&k.as_str()))
        .cloned()
        .collect();
    names
        .into_iter()
        .filter_map(|k| table.remove(&k).map(|v| (k, v)))
        .collect()
}

/// The names of secrets in `value`: a pattern, or a list of them; `None` when it holds anything else.
fn secret_names(value: &Value) -> Option<Vec<String>> {
    let names: Vec<&str> = match value {
        Value::String(one) => vec![one],
        Value::Array(all) => all.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    names
        .iter()
        .all(|n| n.trim() == *n && crate::policy::secrets::check_pattern(n).is_ok())
        .then(|| names.into_iter().map(str::to_owned).collect())
}

/// A key of an entry that takes one of a set of words: whether this version knows a word, and what it reads instead of
/// one it does not.
type EntryWord = (&'static str, fn(&Value) -> bool, &'static str);

/// Splits an entry this version cannot read whole: the known keys with known words, and what was not known (empty: the
/// entry reads whole, or is malformed, which the strict types then say).
fn entry_split(raw: &Table, known: &[&str], words: &[EntryWord]) -> (Table, Vec<String>) {
    let mut read = raw.clone();
    let mut odd: Vec<String> = unknown(&mut read, known)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    for (key, is_known, instead) in words {
        if let Some(value) = read.get_mut(*key)
            && value.is_str()
            && !is_known(value)
        {
            odd.push(format!("{key} = {value}"));
            *value = Value::String((*instead).to_owned());
        }
    }
    (read, odd)
}

impl Rest {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What the log and `devtab doctor` say of it, a line each.
    pub fn problems(&self) -> &[String] {
        &self.said
    }

    /// Whether the entry of this trusted folder holds something that is not known.
    pub(super) fn holds_location(&self, id: &str) -> bool {
        self.locations.contains_key(id)
    }

    /// Whether what a later version keeps of the history may differ from what this one would: then nothing is deleted
    /// by the term and the size (`None`: of what belongs to no project).
    pub fn history_unread(&self, project: Option<&str>) -> bool {
        self.keys.iter().any(|(at, _)| match at.as_slice() {
            [history, projects, id, ..] if history == "history" && projects == "projects" => {
                project == Some(id)
            }
            [history, ..] => history == "history",
            _ => false,
        }) || project.is_some_and(|id| self.projects.contains_key(id))
    }

    /// Why this project is not opened, when something about it is not understood.
    pub(super) fn why_not(
        &self,
        entry: &ProjectEntry,
        in_unread_folder: Option<&LocationEntry>,
    ) -> Option<String> {
        if let Some(e) = self.projects.get(&entry.id) {
            let (_, odd) = Self::split_project(&e.raw);
            return Some(format!(
                "its entry in config.toml has {}, which this version does not know: it may be a restriction of a \
                 later version. Update the companion, or `devtab remove` the project and add it again",
                quoted(&odd)
            ));
        }
        if let Some(folder) = in_unread_folder {
            return Some(format!(
                "it lies in the trusted folder {}, whose entry in config.toml has something this version does not \
                 know: it may be a restriction of a later version. Update the companion, or `devtab untrust` the \
                 folder",
                folder.name
            ));
        }
        self.no_project.clone()
    }

    fn split_project(raw: &Table) -> (Table, Vec<String>) {
        let words: [EntryWord; 2] = [
            ("class", is::<ProjectClass>, "view"),
            ("via", is::<Via>, "person"),
        ];
        let (mut read, mut odd) = entry_split(raw, names::<ProjectEntry>(), &words);
        // Replaced by itself, a class or a way would make a pair the strict check refuses.
        if odd
            .iter()
            .any(|o| o.starts_with("class = ") || o.starts_with("via = "))
        {
            read.insert("class".into(), Value::String("view".into()));
            read.insert("via".into(), Value::String("person".into()));
        }
        if let Some(env) = read.get_mut("env").and_then(Value::as_table_mut) {
            odd.extend(
                unknown(env, names::<super::ProjectEnv>())
                    .into_iter()
                    .map(|(k, _)| format!("env.{k}")),
            );
        }
        (read, odd)
    }

    fn split_location(raw: &Table) -> (Table, Vec<String>) {
        entry_split(
            raw,
            names::<LocationEntry>(),
            &[
                ("mode", is::<LocationMode>, "read-only"),
                ("created_via", is::<CreatedVia>, "terminal"),
            ],
        )
    }

    /// Takes everything this version does not know out of the file's table, so that the strict types read the rest.
    pub(super) fn take(file: &mut Table) -> (Self, Aside) {
        let mut rest = Self::default();
        let mut aside = Aside::default();
        rest.take_keys(file, &mut aside);
        rest.take_words(file);
        rest.take_projects(file);
        rest.take_locations(file);
        rest.take_push(file);
        rest.take_removed(file);
        (rest, aside)
    }

    fn take_keys(&mut self, file: &mut Table, aside: &mut Aside) {
        let mut sections: Vec<(Vec<String>, &[&str])> = SECTIONS
            .iter()
            .map(|(at, known)| (at.iter().map(|k| (*k).to_owned()).collect(), known()))
            .collect();
        if let Some(own) = table_at(file, &["history", "projects"]) {
            for id in own.keys() {
                let at = ["history", "projects", id].map(str::to_owned).to_vec();
                sections.push((at, names::<HistoryKeep>()));
            }
        }
        let mut harmless = Vec::new();
        for (at, known) in sections {
            let Some(table) = table_at(file, &at) else {
                continue;
            };
            for (key, value) in unknown(table, known) {
                let whole = [at.clone(), vec![key.clone()]].concat();
                let shown = whole.join(".");
                let of = |section: &str, slips| {
                    at.first().is_some_and(|s| s == section)
                        || (at.is_empty() && almost(&key, section, slips))
                };
                if of("secrets", 2) {
                    self.secret(&shown, &value, aside);
                } else if of("files", 1) {
                    aside.files_read_only = true;
                    self.said.push(format!(
                        "config.toml: `{shown}` is not known to this version: until it is, open files that run by \
                         themselves are read-only. Update the companion, or take it out of the file if it is a slip"
                    ));
                } else {
                    harmless.push(shown);
                }
                self.keys.push((whole, value));
            }
        }
        if !harmless.is_empty() {
            self.said.push(format!(
                "config.toml: not known to this version, left out and kept in the file: {}. A later version wrote it, \
                 or it is a slip",
                quoted(&harmless)
            ));
        }
    }

    /// A key of `[secrets]` that is not known, or a section spelt almost like it.
    fn secret(&mut self, shown: &str, value: &Value, aside: &mut Aside) {
        aside.nothing_excepted = true;
        let found: Option<Vec<String>> = match value {
            Value::Table(section) => section
                .values()
                .map(secret_names)
                .collect::<Option<Vec<_>>>()
                .map(|all| all.concat()),
            one => secret_names(one),
        };
        if let Some(names) = found {
            aside.secret_names.extend(names);
            self.said.push(format!(
                "config.toml: `{shown}` is not known to this version: the names in it count as names of secrets, and \
                 [secrets] except is not applied. Update the companion, or correct it if it is a slip"
            ));
        } else {
            let why = format!(
                "config.toml has `{shown}`, which this version does not know and which may say what is a secret. \
                 Update the companion, or correct it if it is a slip"
            );
            self.said.push(format!("no project is opened: {why}"));
            self.no_project = Some(why);
        }
    }

    fn take_words(&mut self, file: &mut Table) {
        for word in &WORDS {
            let Some(table) = table_at(file, word.at) else {
                continue;
            };
            let Some(value) = table
                .get(word.key)
                .filter(|v| v.is_str() && !(word.known)(v))
            else {
                continue;
            };
            let at = if word.at.is_empty() {
                String::new()
            } else {
                format!("[{}] ", word.at.join("."))
            };
            self.said.push(format!(
                "config.toml: {at}{} = {value} is not known to this version, which goes by {}; it is kept in the file",
                word.key,
                word.instead
                    .map_or("the default".to_owned(), |w| format!("\"{w}\""))
            ));
            let mut written = BTreeMap::new();
            for key in [word.key].iter().chain(word.with) {
                written.insert((*key).to_owned(), table.remove(*key));
            }
            if let Some(instead) = word.instead {
                table.insert(word.key.to_owned(), Value::String(instead.to_owned()));
            }
            self.words.push(Replaced {
                at: word.at.iter().map(|k| (*k).to_owned()).collect(),
                written,
                instead: BTreeMap::new(),
            });
        }
    }

    /// Reads every entry of the list `key` with `split`; the ones with something not known are kept by id.
    fn take_entries(
        file: &mut Table,
        key: &str,
        split: fn(&Table) -> (Table, Vec<String>),
    ) -> BTreeMap<String, Entry> {
        let mut found = BTreeMap::new();
        for value in file
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(raw) = value.as_table().cloned() else {
                continue;
            };
            let (read, odd) = split(&raw);
            let Some(id) = raw.get("id").and_then(Value::as_str) else {
                continue;
            };
            if !odd.is_empty() {
                *value = Value::Table(read);
                found.insert(
                    id.to_owned(),
                    Entry {
                        raw,
                        read: Table::new(),
                    },
                );
            }
        }
        found
    }

    fn take_projects(&mut self, file: &mut Table) {
        // Said per project, with the reason it is not opened (`Supervisor::all_problems`).
        self.projects = Self::take_entries(file, "projects", Self::split_project);
    }

    fn take_locations(&mut self, file: &mut Table) {
        self.locations = Self::take_entries(file, "locations", Self::split_location);
        for e in self.locations.values() {
            let (_, odd) = Self::split_location(&e.raw);
            self.said.push(format!(
                "config.toml: the trusted folder {} has {}, which this version does not know: it is not trusted, and \
                 the projects in it are not opened. Update the companion, or `devtab untrust` it",
                e.raw.get("name").and_then(Value::as_str).unwrap_or("without a name"),
                quoted(&odd)
            ));
        }
    }

    fn take_push(&mut self, file: &mut Table) {
        let Some(all) = table_at(file, &["push_allowed"]) else {
            return;
        };
        for (id, list) in all.iter_mut() {
            let Some(list) = list.as_array_mut() else {
                continue;
            };
            list.retain(|value| {
                let Some(raw) = value.as_table() else {
                    return true;
                };
                let (_, odd) = entry_split(raw, names::<PushAllowed>(), &[]);
                if odd.is_empty() {
                    return true;
                }
                self.said.push(format!(
                    "config.toml: a permission to push of {id} has {}, which this version does not know: it is not \
                     used, and kept in the file",
                    quoted(&odd)
                ));
                self.push.push((id.clone(), raw.clone()));
                false
            });
        }
        all.retain(|_, list| !list.as_array().is_some_and(Vec::is_empty));
    }

    fn take_removed(&mut self, file: &mut Table) {
        let Some(list) = file.get_mut("removed").and_then(Value::as_array_mut) else {
            return;
        };
        for value in list {
            let Some(raw) = value.as_table().cloned() else {
                continue;
            };
            let (read, odd) = entry_split(&raw, names::<RemovedEntry>(), &[]);
            if !odd.is_empty() {
                // It gives nothing: the id is used, and the rest is kept.
                self.removed.push(raw);
                *value = Value::Table(read);
            }
        }
    }

    /// Notes what this version writes in the place of what it replaced, so that a value somebody changes since is
    /// told from one nobody touched.
    pub(super) fn settle(&mut self, own: &mut Table) {
        for replaced in &mut self.words {
            let table = table_at(own, &replaced.at);
            replaced.instead = replaced
                .written
                .keys()
                .map(|k| (k.clone(), table.as_ref().and_then(|t| t.get(k).cloned())))
                .collect();
        }
        for (key, entries) in [
            ("projects", &mut self.projects),
            ("locations", &mut self.locations),
        ] {
            for value in own.get(key).and_then(Value::as_array).into_iter().flatten() {
                if let Some(t) = value.as_table()
                    && let Some(e) = t
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|id| entries.get_mut(id))
                {
                    e.read = t.clone();
                }
            }
        }
    }

    /// Puts everything back into what this version writes: `own`, the table of the configuration as it is now.
    pub(super) fn put_back(&self, own: &mut Table, config: &Config) {
        for replaced in &self.words {
            let now: BTreeMap<String, Option<Value>> = {
                let table = table_at(own, &replaced.at);
                replaced
                    .instead
                    .keys()
                    .map(|k| (k.clone(), table.as_ref().and_then(|t| t.get(k).cloned())))
                    .collect()
            };
            if now == replaced.instead
                && let Some(table) = table_made(own, &replaced.at)
            {
                for (key, value) in &replaced.written {
                    match value {
                        Some(v) => table.insert(key.clone(), v.clone()),
                        None => table.remove(key),
                    };
                }
            }
        }
        for (key, entries) in [("projects", &self.projects), ("locations", &self.locations)] {
            for value in own
                .get_mut(key)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(now) = value.as_table() else {
                    continue;
                };
                let Some(e) = now
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| entries.get(id))
                else {
                    continue;
                };
                let mut whole = e.raw.clone();
                for (k, v) in now {
                    if e.read.get(k) != Some(v) {
                        whole.insert(k.clone(), v.clone());
                    }
                }
                *value = Value::Table(whole);
            }
        }
        let known =
            |id: &str| config.project(id).is_some() || config.removed.iter().any(|r| r.id == id);
        for (at, value) in &self.keys {
            let Some((key, section)) = at.split_last() else {
                continue;
            };
            match section {
                // A project's own values go with its id.
                [history, projects, id]
                    if history == "history" && projects == "projects" && !known(id) =>
                {
                    continue;
                }
                // The environment's section is not read without the keys it always has.
                [env] if env == "env" && config.env.is_none() => continue,
                _ => {}
            }
            if let Some(table) = table_made(own, section) {
                table.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        for (id, raw) in &self.push {
            if let Some(all) = table_made(own, &["push_allowed".to_owned()]) {
                let list = all
                    .entry(id.clone())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(list) = list.as_array_mut() {
                    list.push(Value::Table(raw.clone()));
                }
            }
        }
        for value in own
            .get_mut("removed")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(raw) = self.removed.iter().find(|raw| {
                raw.get("id") == value.get("id") && raw.get("root") == value.get("root")
            }) {
                *value = Value::Table(raw.clone());
            }
        }
    }

    /// Forgets the entries of projects and trusted folders that are no longer in the file.
    pub(super) fn forget_entries(
        &mut self,
        project: &dyn Fn(&str) -> bool,
        location: &dyn Fn(&str) -> bool,
    ) {
        self.projects.retain(|id, _| project(id));
        self.locations.retain(|id, _| location(id));
    }

    /// Forgets the permissions to push that are not understood: of a project, one remote's or all.
    pub fn forget_push(&mut self, forget: &dyn Fn(&str, Option<&str>) -> bool) {
        self.push
            .retain(|(id, raw)| !forget(id, raw.get("remote").and_then(Value::as_str)));
    }
}

/// Whether `root` lies in a trusted folder this version does not understand (the innermost one, not lost).
pub(super) fn unread_folder<'a>(
    locations: &'a [LocationEntry],
    root: &Path,
) -> Option<&'a LocationEntry> {
    crate::policy::locations::innermost(locations, root).filter(|l| l.unread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigError;

    const NEXT: &str = include_str!("../../../../compatibility/config/next.toml");

    /// The recorded configurations by their file names in compatibility/releases.toml.
    fn record(name: &str) -> &'static str {
        match name {
            "0.1.0.toml" => include_str!("../../../../compatibility/config/0.1.0.toml"),
            "0.2.0.toml" => include_str!("../../../../compatibility/config/0.2.0.toml"),
            other => panic!("compatibility/config/{other} is not among the records of this test"),
        }
    }

    struct Release {
        version: String,
        config: Table,
        reads_newer: bool,
    }

    fn releases() -> Vec<Release> {
        let list: Table = include_str!("../../../../compatibility/releases.toml")
            .parse()
            .unwrap();
        list["release"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| Release {
                version: r["version"].as_str().unwrap().to_owned(),
                config: here(record(r["config"].as_str().unwrap())).parse().unwrap(),
                reads_newer: r["reads-newer"].as_bool().unwrap(),
            })
            .collect()
    }

    /// The records name unix paths; a browser's has to be absolute on the system the test runs on.
    fn here(text: &str) -> String {
        if cfg!(windows) {
            text.replace(
                "\"/opt/brave/Brave Browser\"",
                "'C:\\opt\\brave\\brave.exe'",
            )
        } else {
            text.to_owned()
        }
    }

    fn parse(file: &Table) -> Result<Config, ConfigError> {
        Config::parse(&toml::to_string(file).unwrap())
    }

    /// Every table of `value` by its path (a list's entry by its number) and every string in it.
    fn walk(
        value: &Value,
        at: &mut Vec<String>,
        tables: &mut Vec<Vec<String>>,
        words: &mut Vec<Vec<String>>,
    ) {
        let mut into = |key: String, v: &Value| {
            at.push(key);
            walk(v, at, tables, words);
            at.pop();
        };
        match value {
            Value::Table(t) => {
                for (k, v) in t {
                    into(k.clone(), v);
                }
                tables.push(at.clone());
            }
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    into(i.to_string(), v);
                }
            }
            Value::String(_) => words.push(at.clone()),
            _ => {}
        }
    }

    fn places(file: &Table) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
        let (mut tables, mut words) = (Vec::new(), Vec::new());
        walk(
            &Value::Table(file.clone()),
            &mut Vec::new(),
            &mut tables,
            &mut words,
        );
        (tables, words)
    }

    fn at<'a>(file: &'a mut Table, path: &[String]) -> &'a mut Value {
        let (first, rest) = path.split_first().unwrap();
        rest.iter()
            .fold(&mut file[first.as_str()], |v, key| match v {
                Value::Array(a) => &mut a[key.parse::<usize>().unwrap()],
                other => &mut other[key.as_str()],
            })
    }

    /// The names of a table in the file as this version knows them; `None`: its keys are ids or a person's words.
    fn known_at(path: &[String]) -> Option<&'static [&'static str]> {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        match path.as_slice() {
            ["projects", _] => Some(names::<ProjectEntry>()),
            ["projects", _, "env"] => Some(names::<crate::config::ProjectEnv>()),
            ["locations", _] => Some(names::<LocationEntry>()),
            ["removed", _] => Some(names::<RemovedEntry>()),
            ["push_allowed", _, _] => Some(names::<PushAllowed>()),
            ["history", "projects", _] => Some(names::<HistoryKeep>()),
            ["update"] => Some(&["mode", "channel", "source"]),
            other => SECTIONS
                .iter()
                .find(|(at, _)| *at == other)
                .map(|(_, known)| known()),
        }
    }

    #[test]
    fn the_names_of_a_section_are_its_fields_in_the_file() {
        assert_eq!(names::<UrlSection>(), ["on", "outside"]);
        assert_eq!(names::<SecretsSection>(), ["names", "except"]);
        assert!(names::<Limits>().contains(&"maxTextBytes"));
        assert!(!names::<Config>().contains(&"rest"));
        for (at, known) in SECTIONS {
            assert!(!known().is_empty(), "{at:?}");
        }
    }

    /// The full configuration really is full: a key added to the file and not to next.toml is found here, so every test
    /// below covers it, and so does every later version that reads the record.
    #[test]
    fn the_full_configuration_has_every_name() {
        let file: Table = here(NEXT).parse().unwrap();
        let (tables, _) = places(&file);
        let mut seen = 0;
        for path in &tables {
            let Some(known) = known_at(path) else {
                continue;
            };
            seen += 1;
            let mut file = file.clone();
            let here = if path.is_empty() {
                file.clone()
            } else {
                at(&mut file, path).as_table().unwrap().clone()
            };
            // A limit is one number like any other; an entry of a list is full when one of the list is.
            if path.last().is_some_and(|k| k == "limits") {
                continue;
            }
            for name in known {
                let in_another = path.len() > 1
                    && tables.iter().any(|other| {
                        other.len() == path.len()
                            && other[0] == path[0]
                            && at(&mut file, other).get(name).is_some()
                    });
                assert!(
                    here.contains_key(*name) || in_another,
                    "compatibility/config/next.toml has no {name} in {path:?}"
                );
            }
        }
        assert!(seen >= SECTIONS.len() + 6, "{seen}");
        let c = parse(&file).unwrap();
        assert!(c.rest.is_empty(), "{:?}", c.rest);
        assert_eq!(
            c.text().unwrap().parse::<Table>().unwrap(),
            file,
            "written as it was read"
        );
    }

    /// A new version reads everything a former one wrote.
    #[test]
    fn every_released_configuration_is_read_whole() {
        for r in releases() {
            let c = parse(&r.config).unwrap();
            assert!(c.rest.is_empty(), "{}: {:?}", r.version, c.rest);
            let again: Table = c.text().unwrap().parse().unwrap();
            assert_eq!(again, r.config, "{}: nothing of it is lost", r.version);
        }
    }

    /// Versions up to 0.3.0 refuse the whole file for one name or word they do not know. So what this version writes by
    /// itself, and for what a person does every day, is made of the names and words of every one of them.
    #[test]
    fn what_is_written_by_itself_every_version_that_must_read_it_knows() {
        // As the commands leave them: added projects, trusted folders, a captured environment, a removed project and
        // permissions to push — every entry with nothing in it a person sets apart.
        let mut ordinary = parse(&here(NEXT).parse().unwrap()).unwrap();
        for p in &mut ordinary.projects {
            p.env = crate::config::ProjectEnv::default();
        }
        let ordinary = Config {
            env: ordinary.env,
            projects: ordinary.projects,
            removed: ordinary.removed,
            locations: ordinary.locations,
            push_allowed: ordinary.push_allowed,
            ..Config::default()
        };
        for r in releases().iter_mut().filter(|r| r.reads_newer) {
            for c in [&Config::default(), &ordinary] {
                let mut written: Table = c.text().unwrap().parse().unwrap();
                let (tables, words) = places(&written);
                let (theirs, their_words) = places(&r.config);
                for path in &tables {
                    let keys: Vec<String> = if path.is_empty() {
                        written.keys().cloned().collect()
                    } else {
                        at(&mut written, path)
                            .as_table()
                            .unwrap()
                            .keys()
                            .cloned()
                            .collect()
                    };
                    // The same table there: entries of lists and of ids are alike.
                    let alike = |other: &Vec<String>| {
                        other.len() == path.len()
                            && other.iter().zip(path).enumerate().all(|(i, (a, b))| {
                                a == b
                                    || (i > 0 && known_at(&path[..=i]).is_some())
                                    || path[0] == "push_allowed"
                            })
                    };
                    for key in keys {
                        let theirs_has = theirs.iter().filter(|t| alike(t)).any(|t| {
                            if t.is_empty() {
                                r.config.contains_key(&key)
                            } else {
                                at(&mut r.config, t).get(&key).is_some()
                            }
                        });
                        assert!(
                            theirs_has
                                // A table of ids or of variables: any key is a person's.
                                || known_at(path).is_none(),
                            "{} refuses the whole file for {path:?} {key}, which this version writes by itself: write \
                             it only once a person set it, or keep it in a file of its own",
                            r.version
                        );
                    }
                }
                // The words of the entries: a class, a way, a mode.
                for path in words {
                    let key = path.last().unwrap();
                    if !["class", "via", "mode", "created_via"].contains(&key.as_str()) {
                        continue;
                    }
                    let word = at(&mut written, &path).clone();
                    assert!(
                        their_words.iter().any(|t| t[0] == path[0]
                            && t.last() == Some(key)
                            && *at(&mut r.config, t) == word),
                        "{}: {path:?} = {word}",
                        r.version
                    );
                }
            }
        }
    }

    /// The file with something in it a later version wrote: read, everything else as it was, and written back whole,
    /// also after a change by this version.
    fn kept(file: &Table, what: &str) -> Config {
        let plain = parse(&here(NEXT).parse().unwrap()).unwrap();
        let c = parse(file).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(c.projects.len(), plain.projects.len(), "{what}");
        assert_eq!(c.locations.len(), plain.locations.len(), "{what}");
        assert!(!c.rest.is_empty(), "{what}");
        assert_eq!(
            &c.text().unwrap().parse::<Table>().unwrap(),
            file,
            "{what}: kept"
        );
        assert_eq!(parse(file).unwrap(), c, "{what}");
        // This version changes something else: that alone changes in the file.
        let mut changed = c.clone();
        changed
            .history_exclude
            .insert("p_bbbbbbbbbb".into(), vec!["dist/**".into()]);
        let mut expected = file.clone();
        expected["history_exclude"]
            .as_table_mut()
            .unwrap()
            .insert("p_bbbbbbbbbb".into(), vec!["dist/**"].into());
        assert_eq!(
            changed.text().unwrap().parse::<Table>().unwrap(),
            expected,
            "{what}: changed"
        );
        c
    }

    /// One unknown key, of any kind, in any table of the file: never the whole file refused.
    #[test]
    fn a_key_of_a_later_version_is_kept_wherever_it_is() {
        let full: Table = here(NEXT).parse().unwrap();
        let (tables, _) = places(&full);
        let mut tried = 0;
        for path in tables {
            if known_at(&path).is_none() {
                continue;
            }
            for value in [
                Value::Boolean(true),
                Value::Integer(7),
                Value::String("a later word".into()),
                Value::Array(vec![Value::Integer(1)]),
                Value::Table(
                    [("deep".to_owned(), Value::Integer(1))]
                        .into_iter()
                        .collect(),
                ),
            ] {
                let mut file = full.clone();
                let table = if path.is_empty() {
                    &mut file
                } else {
                    at(&mut file, &path).as_table_mut().unwrap()
                };
                table.insert("from_later".into(), value.clone());
                let what = format!("{path:?} {value}");
                if path.first().is_some_and(|p| p == "update") {
                    // The updater's section keeps and says its own.
                    assert_eq!(
                        parse(&file)
                            .unwrap()
                            .text()
                            .unwrap()
                            .parse::<Table>()
                            .unwrap(),
                        file,
                        "{what}"
                    );
                    continue;
                }
                let c = kept(&file, &what);
                let said = c.rest.problems().join("\n");
                let refused: Vec<bool> = c
                    .projects
                    .iter()
                    .map(|p| c.not_understood(p).is_some())
                    .collect();
                let expected = match path
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice()
                {
                    ["projects", n, ..] => (0..3).map(|i| i.to_string() == **n).collect(),
                    // A string there may be the name of a secret; anything else says nothing this version can keep.
                    ["secrets"] => vec![!value.is_str(); 3],
                    _ => vec![false; 3],
                };
                assert_eq!(refused, expected, "{what}: {said}");
                assert!(
                    said.contains("from_later") || path[0] == "projects" || path[0] == "removed",
                    "{what}: {said}"
                );
                tried += 1;
            }
        }
        assert!(tried > 80, "{tried}");
    }

    /// One unknown word at every key that takes one of a set of words.
    #[test]
    fn a_word_of_a_later_version_is_kept_wherever_it_is() {
        let full: Table = here(NEXT).parse().unwrap();
        let (_, words) = places(&full);
        let mut fell_back = Vec::new();
        for path in words {
            // A browser's program is a path, checked as one.
            if path == ["browser", "path"] {
                continue;
            }
            let mut file = full.clone();
            *at(&mut file, &path) = Value::String("later-word".into());
            let what = format!("{path:?}");
            let c = parse(&file).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(
                c.text().unwrap().parse::<Table>().unwrap(),
                file,
                "{what}: kept"
            );
            assert_eq!(c.projects.len(), 3, "{what}");
            if !c.rest.is_empty() {
                kept(&file, &what);
                fell_back.push(
                    path.iter()
                        .filter(|k| k.parse::<u8>().is_err())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("."),
                );
            }
        }
        fell_back.dedup();
        assert_eq!(
            fell_back,
            [
                "browser.extension",
                "browser.kind",
                "delete",
                "files.executes",
                "history.watch",
                "integration.url.outside",
                "integration.when_closed",
                "locations.created_via",
                "locations.mode",
                "locations.created_via",
                "locations.mode",
                "projects.class",
                "projects.via",
                "projects.class",
                "projects.via",
                "projects.class",
                "projects.via",
                "server.git",
                "server.line_separator",
            ]
        );
    }

    fn with(add: &str) -> Config {
        Config::parse(&format!("version = 1\n{add}")).unwrap()
    }

    const PROJECT: &str = "[[projects]]\nid = \"p_aaaaaaaaaa\"\nroot = \"/work/a\"\nclass = \"mine\"\nvia = \"terminal\"\n\
                           added_ms = 1\n";

    #[test]
    fn an_unknown_word_never_allows_more() {
        let c = with(
            "delete = \"permanent\"\n[files]\nexecutes = \"ask\"\n[integration]\nwhen_closed = \"ask\"\n\
             [integration.url]\non = true\noutside = \"open\"\n[server]\ngit = \"/tmp/git\"\n\
             [browser]\nkind = \"later\"\npath = \"/opt/later\"\nprofile = \"One\"\n",
        );
        assert_eq!(c.delete, "trash");
        assert_eq!(c.files.in_effect(), FileMode::Read);
        assert_eq!(c.integration.when_closed, WhenClosed::Notify);
        assert_eq!(c.integration.url.outside, LinkOutside::Refuse);
        assert_eq!(c.server.git, ServerGit::DevtabGit);
        assert!(
            c.browser.is_default(),
            "neither the program nor the profile without the browser"
        );
        assert_eq!(c.rest.problems().len(), 6);
    }

    #[test]
    fn a_word_somebody_changes_replaces_the_later_one() {
        let mut c = with(
            "[integration]\nwhen_closed = \"ask\"\n[browser]\nkind = \"later\"\npath = \"/opt/later\"\n",
        );
        c.integration.when_closed = WhenClosed::Start;
        c.browser.kind = Some(BrowserKind::Chrome);
        let text = c.text().unwrap();
        assert!(!text.contains("ask") && !text.contains("later"), "{text}");
        let again = Config::parse(&text).unwrap();
        assert!(again.rest.is_empty());
        assert_eq!(again.browser.kind, Some(BrowserKind::Chrome));
    }

    #[test]
    fn what_is_not_known_in_secrets_or_files_makes_them_stricter() {
        // Names under another key, or in a section with a slip in its name: secrets all the same, and nothing excepted.
        for (section, key) in [
            ("secrets", "name"),
            ("secrets", "folders"),
            ("secret", "names"),
            ("Secrets", "names"),
        ] {
            let extra = if section == "secrets" {
                "except = [\"prod.vault\"]\n"
            } else {
                ""
            };
            let c = with(&format!(
                "[{section}]\n{extra}{key} = [\"*.vault\", \"notes\"]\n{PROJECT}"
            ));
            let names = c.secrets.effective();
            assert!(
                names.is_secret("prod.vault") && names.is_secret("notes"),
                "[{section}] {key}"
            );
            assert!(names.is_secret(".env"), "the built-in ones stay");
            assert!(c.not_understood(&c.projects[0]).is_none());
            assert_eq!(c.rest.problems().len(), 1);
        }
        // Anything else there: no project is opened, and everything else of the file is used.
        for odd in [
            "paths = [\"a/b\"]",
            "strict = true",
            "of = { p_aaaaaaaaaa = 7 }",
        ] {
            let c = with(&format!(
                "[scratches]\ndir = \"/s\"\n[secrets]\n{odd}\n{PROJECT}"
            ));
            let why = c.not_understood(&c.projects[0]).unwrap();
            assert!(why.contains("secrets."), "{why}");
            assert_eq!(c.scratches.dir.as_deref(), Some(Path::new("/s")));
        }
        for section in ["files", "file", "Files"] {
            let c = with(&format!("[{section}]\nmode = \"read\"\n"));
            assert_eq!(c.files.in_effect(), FileMode::Read, "[{section}]");
        }
        // Another section is another section.
        for section in ["profiles", "fonts", "secure", "limitations"] {
            let c = with(&format!("[{section}]\nnames = 7\n{PROJECT}"));
            assert_eq!(c.files.in_effect(), FileMode::Edit, "[{section}]");
            assert!(c.not_understood(&c.projects[0]).is_none(), "[{section}]");
        }
    }

    #[test]
    fn a_folder_that_is_not_understood_trusts_nothing_and_hides_the_wider_one() {
        let dir = std::env::temp_dir().join(format!("dt-later-{}", std::process::id()));
        let inner = dir.join("inner");
        std::fs::create_dir_all(inner.join("app")).unwrap();
        let dir = devtab_companion_api::platform::canonicalize(&dir).unwrap();
        let inner = dir.join("inner");
        let folder = |id: &str, path: &Path, more: &str| {
            format!(
                "[[locations]]\nid = \"{id}\"\npath = '{}'\nname = \"{id}\"\nmode = \"write\"\ncreated_ms = 1\n\
                 created_via = \"terminal\"\n{more}",
                path.display()
            )
        };
        let c = with(&format!(
            "{}{}[[projects]]\nid = \"p_aaaaaaaaaa\"\nroot = '{}'\nclass = \"mine\"\nvia = \"terminal\"\nadded_ms = 1\n",
            folder("l_wide", &dir, ""),
            folder("l_inner", &inner, "ask = true\n"),
            inner.join("app").display()
        ));
        let app = &c.projects[0];
        assert!(crate::policy::locations::containing(&c.locations, &app.root).is_none());
        assert!(c.not_understood(app).unwrap().contains("l_inner"));
        assert!(crate::policy::locations::containing(&c.locations, &dir.join("other")).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing a project and adding it again is the person's word, in this version's terms.
    #[test]
    fn an_entry_that_is_gone_takes_what_was_kept_of_it() {
        let mut c = with(&format!(
            "{PROJECT}hide = [\"private\"]\n[history.projects.p_aaaaaaaaaa]\ndays = 7\nunit = \"calendar\"\n"
        ));
        assert!(c.not_understood(&c.projects[0]).is_some());
        assert!(c.rest.history_unread(Some("p_aaaaaaaaaa")) && !c.rest.history_unread(None));
        let entry = c.projects.remove(0);
        c.removed.push(RemovedEntry {
            id: entry.id.clone(),
            root: entry.root.clone(),
        });
        c.forget_unread();
        let text = c.text().unwrap();
        assert!(
            !text.contains("hide") && text.contains("calendar"),
            "{text}"
        );
        c.removed.clear();
        c.projects.push(entry);
        assert!(c.not_understood(&c.projects[0]).is_none());
        // With the id forgotten, its values are too.
        c.projects.clear();
        c.forget_unknown_history();
        assert!(!c.text().unwrap().contains("calendar"));
    }

    /// A permission to push survives the version that does not understand it, or the project it is of.
    #[test]
    fn permissions_to_push_are_kept_and_not_used() {
        let allowed = |more: &str| {
            format!(
                "[[push_allowed.p_aaaaaaaaaa]]\nremote = \"origin\"\naddress = \"0\"\nvia = \"window\"\nallowed_ms = 1\n{more}"
            )
        };
        let mut c = with(&format!("{PROJECT}{}", allowed("branches = [\"main\"]\n")));
        assert!(c.push_allowed.is_empty());
        crate::git::allow::forget_unwritable(&mut c);
        assert!(c.text().unwrap().contains("branches"));
        c.projects[0].class = ProjectClass::View;
        c.projects[0].via = Via::Person;
        crate::git::allow::forget_unwritable(&mut c);
        assert!(!c.text().unwrap().contains("branches"));
        // A project whose class is a later word is read-only here and keeps its permission.
        let mut c = with(&format!(
            "{}{}",
            PROJECT.replace("\"mine\"", "\"team\""),
            allowed("")
        ));
        crate::git::allow::forget_unwritable(&mut c);
        assert!(c.text().unwrap().contains("origin") && c.text().unwrap().contains("team"));
    }

    #[test]
    fn a_slip_is_told_from_another_word() {
        for (name, slips, same) in [
            ("secret", 2, true),
            ("secerts", 2, true),
            ("SECRETS", 2, true),
            ("scratches", 2, false),
            ("history", 2, false),
        ] {
            assert_eq!(almost(name, "secrets", slips), same, "{name}");
        }
        for known in names::<Config>() {
            for guarded in ["secrets", "files"] {
                assert!(known == &guarded || !almost(known, guarded, 2), "{known}");
            }
        }
    }
}
