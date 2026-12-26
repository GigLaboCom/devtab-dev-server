//! `config.toml` (0600): the projects with their canonical roots and classes, the ids of removed projects (a
//! project added again gets its id back), the trusted folders, the environment captured from the login shell and
//! what the person added to it (`devtab env path-add`, `devtab env keep`, also per project), the server binary (no
//! longer used), how the server runs git (`[server] git`) and the line ends of new files (`[server] line_separator`),
//! the deletion policy, the permissions to push
//! (`[push_allowed]`), the setting of open files (`[files]`), the person's own secret names and exceptions
//! (`[secrets]`), the scratches' folder (`[scratches]`), how the companion updates itself (`[update]`), the local
//! history's term and size and who records the changes made outside the page (`[history]`). Versioned. The open
//! files themselves are kept apart, in `open-files.json` (`crate::open_files`). What a later version wrote is kept
//! (`later`), and what this one writes by itself every supported version reads (`compatibility/config`).

mod later;

use devtab_companion_api::admin::{
    BrowserKind, ExtensionChannel, HistoryWatch, LineSeparator, LinkOutside, ServerGit, WhenClosed,
};
use devtab_companion_api::layout::Layout;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{CreatedVia, FileMode, LocationMode, ProjectClass, Via};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONFIG_VERSION: u32 = 1;

/// `[limits]`: only the limits somebody set to something else than the default. A version refuses the whole file for a
/// limit it does not know (up to 0.3.0) or keeps it for later, so a new one stays out of the file until it is set; and a
/// default raised in a later version reaches everybody who never set it.
fn limits_that_were_set<S: serde::Serializer>(limits: &Limits, to: S) -> Result<S::Ok, S::Error> {
    use serde::ser::Error as _;
    // Through the text of the file itself: it keeps the order the limits are declared in.
    let written = toml::to_string(limits).map_err(S::Error::custom)?;
    let defaults = toml::to_string(&Limits::default()).map_err(S::Error::custom)?;
    let mut set = Vec::new();
    for line in written.lines() {
        if defaults.lines().any(|d| d == line) {
            continue;
        }
        let (name, value) = line
            .split_once(" = ")
            .ok_or_else(|| S::Error::custom("a limit without a value"))?;
        set.push((name, value.parse::<u64>().map_err(S::Error::custom)?));
    }
    to.collect_map(set)
}

fn are_default(limits: &Limits) -> bool {
    *limits == Limits::default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    /// How deletions from the browser happen. The only value in this version is `trash`.
    #[serde(default = "default_delete")]
    pub delete: String,
    #[serde(default)]
    pub server: ServerSection,
    /// Overrides of the API limits (the defaults are documented in docs/api.md).
    #[serde(
        default,
        serialize_with = "limits_that_were_set",
        skip_serializing_if = "are_default"
    )]
    pub limits: Limits,
    /// The environment captured from the person's login shell (`devtab init`, `devtab env capture`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<CapturedEnv>,
    /// What the person added to the environment of git and its hooks for every project (`devtab env path-add`,
    /// `devtab env keep NAME`).
    #[serde(default, skip_serializing_if = "GlobalEnv::is_empty")]
    pub env_add: GlobalEnv,
    #[serde(default)]
    pub projects: Vec<ProjectEntry>,
    #[serde(default)]
    pub removed: Vec<RemovedEntry>,
    /// Trusted folders (§3.7): changed only from the command line or the companion's window.
    #[serde(default)]
    pub locations: Vec<LocationEntry>,
    /// What the companion's automatic copies of a project leave out besides the defaults (`devtab history
    /// exclude`), by project id; kept while the id is remembered.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub history_exclude: BTreeMap<String, Vec<String>>,
    /// The person's permissions for the page to push (§6.9, S14), by project id: each for a remote's name and its
    /// push address (`crate::git::allow`). Forgotten when the project stops being writable or is removed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub push_allowed: BTreeMap<String, Vec<PushAllowed>>,
    /// Open files (`devtab open`): whether the ones that run by themselves are writable (`edit`, the default) or
    /// read-only (`read`); `devtab files policy` changes it.
    #[serde(default, skip_serializing_if = "FilesSection::is_default")]
    pub files: FilesSection,
    /// The person's own secret names and exceptions (`devtab secrets add|except`), besides the built-in list.
    #[serde(default, skip_serializing_if = "SecretsSection::is_default")]
    pub secrets: SecretsSection,
    /// The browser an opening starts when no page is connected (`devtab browser set`); unset parts are found.
    #[serde(default, skip_serializing_if = "BrowserSection::is_default")]
    pub browser: BrowserSection,
    /// How the companion meets the system: what an opening does when no page is connected (`devtab integrate`).
    #[serde(default, skip_serializing_if = "IntegrationSection::is_default")]
    pub integration: IntegrationSection,
    /// Where the page's scratches are kept on disk (`devtab scratch dir`); unset: `scratches/` in the state folder.
    #[serde(default, skip_serializing_if = "ScratchesSection::is_default")]
    pub scratches: ScratchesSection,
    /// How the companion updates itself (`devtab update mode|channel|source`, the menu bar's submenu Updates):
    /// each value as written, read by `devtab_update::settings`, which says what it does not understand rather
    /// than refusing the file. Not written while nothing is set.
    #[serde(
        default,
        skip_serializing_if = "devtab_update::settings::Section::is_empty"
    )]
    pub update: devtab_update::settings::Section,
    /// How long and how much local history is kept, for every project and per project (`devtab history keep`).
    #[serde(default, skip_serializing_if = "HistorySection::is_default")]
    pub history: HistorySection,
    /// What a later version wrote and this one does not know, written back with every change.
    #[serde(skip)]
    pub rest: later::Rest,
}

/// `[history]`: the local history's term and size per project, for every project and per project
/// (`devtab history keep`); absent values follow the next level, then the defaults (5 working days, 512 MiB). And who
/// records the changes made outside the page (`devtab history watch`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySection {
    /// Working days kept for every project without its own (1–365).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// MiB kept per project in each store for every project without its own (64–2048).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_mib: Option<u32>,
    /// Who records the changes made outside the page (`devtab history watch`): the companion's own watching (`own`,
    /// the default) or the server's own history (`server`, kept for one release). Not written while it is the default.
    #[serde(default, skip_serializing_if = "is_default_watch")]
    pub watch: HistoryWatch,
    /// A project's own values, by id; kept while the id is remembered.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub projects: BTreeMap<String, HistoryKeep>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_default_watch(watch: &HistoryWatch) -> bool {
    *watch == HistoryWatch::default()
}

/// `[history.projects.<id>]`: a project's own term and size; absent values follow `[history]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryKeep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_mib: Option<u32>,
}

impl HistoryKeep {
    pub fn is_empty(&self) -> bool {
        self.days.is_none() && self.max_mib.is_none()
    }
}

impl HistorySection {
    pub fn is_default(&self) -> bool {
        self.days.is_none()
            && self.max_mib.is_none()
            && is_default_watch(&self.watch)
            && self.projects.is_empty()
    }

    /// Why the section is not used: a value out of its bounds, or a key that is not a project id.
    fn check(&self) -> Result<(), ConfigError> {
        use crate::snapshots::retention::{MAX_DAYS, MAX_MAX_MIB, MIN_DAYS, MIN_MAX_MIB};
        let check = |table: &str, days: Option<u32>, max_mib: Option<u32>| {
            if let Some(n) = days.filter(|n| !(MIN_DAYS..=MAX_DAYS).contains(n)) {
                return Err(ConfigError(format!(
                    "config.toml: {table} days = {n}: a whole number of working days from {MIN_DAYS} to {MAX_DAYS}"
                )));
            }
            if let Some(n) = max_mib.filter(|n| !(MIN_MAX_MIB..=MAX_MAX_MIB).contains(n)) {
                return Err(ConfigError(format!(
                    "config.toml: {table} max_mib = {n}: a whole number of MiB from {MIN_MAX_MIB} to {MAX_MAX_MIB}"
                )));
            }
            Ok(())
        };
        check("[history]", self.days, self.max_mib)?;
        for (id, keep) in &self.projects {
            if devtab_server_client::Window::for_project(id).is_none() {
                return Err(ConfigError(format!(
                    "config.toml: [history.projects] {id} is not a project id"
                )));
            }
            check(&format!("[history.projects.{id}]"), keep.days, keep.max_mib)?;
        }
        Ok(())
    }

    /// Forgets the values of projects that are neither added nor remembered as removed.
    pub fn forget_unknown(&mut self, known: &dyn Fn(&str) -> bool) {
        self.projects
            .retain(|id, keep| known(id) && !keep.is_empty());
    }
}

/// `[scratches]`: `dir`, the scratches' folder the person chose (absolute; `crate::scratches::check_dir` decided
/// it may be used), set only by `devtab scratch dir` and the menu bar's settings window; unset: the default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScratchesSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
}

impl ScratchesSection {
    pub fn is_default(&self) -> bool {
        self.dir.is_none()
    }
}

fn default_delete() -> String {
    "trash".to_owned()
}

/// `[browser]`: what the person set; each part left out is found by the companion (`crate::browser`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserSection {
    /// The browser, a Chromium one; unset: any supported browser whose profile holds the extension, or the one the
    /// person set in `firefox.json` (`crate::firefox`): an earlier companion would refuse this whole file for a
    /// browser it does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BrowserKind>,
    /// Its executable (absolute); unset: the one in the applications folders. Needs `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// The profile folder (`Default`, `Profile 1`); unset: the one holding the extension. Needs `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Which extension's page opens; unset: the store's, and in a development build also the development ids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<ExtensionChannel>,
}

impl BrowserSection {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `[integration]`: `when_closed`, what an opening does when no page is connected (`start`, the default, or
/// `notify`); `[integration.open_with]`, the entry "Open With" (`devtab integrate on|off open-with`);
/// `[integration.url]`, the entry of links (`devtab integrate on|off url`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntegrationSection {
    #[serde(default)]
    pub when_closed: WhenClosed,
    #[serde(default, skip_serializing_if = "OpenWithSection::is_default")]
    pub open_with: OpenWithSection,
    #[serde(default, skip_serializing_if = "UrlSection::is_default")]
    pub url: UrlSection,
}

/// `[integration.url]`: whether links of the companion's scheme are on — off by default: the helper of links is in
/// the system only after `devtab integrate on url` — and what a link to a file outside the added projects does
/// (`refuse`, the default while the companion has no window of its own, or `confirm`: the companion's window asks,
/// and a confirmed file opens read-only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UrlSection {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub outside: LinkOutside,
}

impl UrlSection {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `[integration.open_with]`: whether "Open With" is on — off by default: the helper is in the system only after
/// `devtab integrate on open-with` — the file types it accepts (file name extensions, `*` for any; unset: the
/// default list, `crate::integration::DEFAULT_TYPES`), and whether it accepts files whose name has no extension
/// (`.zshrc`, `LICENSE`, `id_rsa`; `true` by default — D42: the policy of places then decides how they open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenWithSection {
    #[serde(default)]
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<String>>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub no_extension: bool,
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_yes(b: &bool) -> bool {
    *b
}

impl Default for OpenWithSection {
    fn default() -> Self {
        Self {
            on: false,
            types: None,
            no_extension: true,
        }
    }
}

impl OpenWithSection {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl IntegrationSection {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `[files]`: the setting of open files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesSection {
    #[serde(default)]
    pub executes: FileMode,
    /// The section has something this version does not know (`later`): read-only, whatever `executes` says.
    #[serde(skip)]
    read_only: bool,
}

impl FilesSection {
    pub fn is_default(&self) -> bool {
        self.executes == FileMode::default()
    }

    /// How open files that run by themselves open.
    pub fn in_effect(self) -> FileMode {
        if self.read_only {
            FileMode::Read
        } else {
            self.executes
        }
    }
}

/// `[secrets]`: name patterns of files that are secrets besides the built-in ones (`names`), and names that are not
/// secrets even where a pattern matches (`except`) — the syntax of the built-in list (`policy::secrets`), as typed,
/// compared folded. Changed only from the command line (`devtab secrets`); read at every use, so a change applies at
/// once. Names only: the secret places of open files (`~/.ssh`, …) stay secret whatever `except` says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretsSection {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    /// The names under keys this version does not know (`later`): secrets too, and then nothing is excepted.
    #[serde(skip)]
    more: Vec<String>,
    #[serde(skip)]
    nothing_excepted: bool,
}

impl SecretsSection {
    pub fn is_default(&self) -> bool {
        self.names.is_empty() && self.except.is_empty()
    }

    /// The effective list: built-in, plus these, less the exceptions.
    pub fn effective(&self) -> crate::policy::secrets::SecretNames {
        let names = [self.names.as_slice(), &self.more].concat();
        let except: &[String] = if self.nothing_excepted {
            &[]
        } else {
            &self.except
        };
        crate::policy::secrets::SecretNames::new(&names, except)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSection {
    /// No longer used: the server runs inside `devtabd` (D51). Still read, so that a `config.toml` written by an
    /// earlier version loads; `devtabd` notes it in its debug log.
    #[serde(default)]
    pub binary: Option<PathBuf>,
    /// How the server runs git (`devtab server git`): through `devtab-git` (the default, `ServerGit`'s own) or
    /// `direct`. Read when `devtabd` starts, before it sets the server's environment (`crate::server_git`); a change
    /// takes effect at the next start. Not written while it is the default.
    #[serde(default, skip_serializing_if = "is_default_git")]
    pub git: ServerGit,
    /// The line ends of the files the server creates (`devtab server line-separator`, D60): `lf` (the default),
    /// `crlf` or `system`. Written into the server's settings when `devtabd` starts it (`crate::server::in_process`);
    /// a change takes effect at the next start. Not written while it is the default.
    #[serde(default, skip_serializing_if = "is_default_line_separator")]
    pub line_separator: LineSeparator,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_default_git(git: &ServerGit) -> bool {
    *git == ServerGit::default()
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_default_line_separator(line_separator: &LineSeparator) -> bool {
    *line_separator == LineSeparator::default()
}

/// A project as stored. `class` and `via` are what was granted to the project itself: `mine` with `terminal` or
/// `dialog` (writable by the person's command or window), or `view` with how it was added (`terminal`, `dialog`,
/// `location`) or `person` (made read-only by the person). Being writable through a trusted folder is not stored:
/// it follows from the folders (`policy::classes::effective`), so removing a folder lowers exactly the projects
/// that were writable only through it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectEntry {
    pub id: String,
    /// Canonical root.
    pub root: PathBuf,
    pub class: ProjectClass,
    pub via: Via,
    pub added_ms: u64,
    /// What the person added to the environment of git and its hooks for this project only.
    #[serde(default, skip_serializing_if = "ProjectEnv::is_empty")]
    pub env: ProjectEnv,
}

/// Additions to the environment for every project: folders in front of the captured `PATH`, and names taken from
/// the login shell at the next capture besides `PATH`, `LANG`, `LC_CTYPE` and `GNUPGHOME`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlobalEnv {
    #[serde(default)]
    pub path_add: Vec<String>,
    #[serde(default)]
    pub keep: Vec<String>,
}

impl GlobalEnv {
    pub fn is_empty(&self) -> bool {
        self.path_add.is_empty() && self.keep.is_empty()
    }
}

/// Additions to the environment of one project: folders in front of `PATH` (what a version manager gives only
/// inside the project) and variables with their values (what direnv would set there).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectEnv {
    #[serde(default)]
    pub path_add: Vec<String>,
    #[serde(default)]
    pub keep: BTreeMap<String, String>,
}

impl ProjectEnv {
    pub fn is_empty(&self) -> bool {
        self.path_add.is_empty() && self.keep.is_empty()
    }
}

/// A permission to push: a remote's name and a hash of its push address(es) as git resolves them, so that the
/// configuration never holds an address (one may carry a token). How it was given (`window` or `terminal`) and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushAllowed {
    pub remote: String,
    /// SHA-256 (hex) of the push addresses, one per line, after `insteadOf` and `pushInsteadOf`.
    pub address: String,
    pub via: String,
    pub allowed_ms: u64,
}

/// A trusted folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocationEntry {
    /// `l_` and 10 base32 characters (the journal names folders by id, never by path).
    pub id: String,
    /// Canonical path.
    pub path: PathBuf,
    pub name: String,
    pub mode: LocationMode,
    pub created_ms: u64,
    pub created_via: CreatedVia,
    /// The entry has something this version does not know (`later`): nothing is trusted because of it.
    #[serde(skip)]
    pub unread: bool,
}

/// What was taken from the login shell: only `PATH` (cleaned) and the named variables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedEnv {
    pub captured_ms: u64,
    pub path: Vec<String>,
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    /// The first `git` on `path`.
    #[serde(default)]
    pub git: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovedEntry {
    pub id: String,
    pub root: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            delete: default_delete(),
            server: ServerSection::default(),
            limits: Limits::default(),
            env: None,
            env_add: GlobalEnv::default(),
            projects: Vec::new(),
            removed: Vec::new(),
            locations: Vec::new(),
            history_exclude: BTreeMap::new(),
            push_allowed: BTreeMap::new(),
            files: FilesSection::default(),
            secrets: SecretsSection::default(),
            browser: BrowserSection::default(),
            integration: IntegrationSection::default(),
            scratches: ScratchesSection::default(),
            update: devtab_update::settings::Section::default(),
            history: HistorySection::default(),
            rest: later::Rest::default(),
        }
    }
}

/// Why the configuration was not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Config {
    /// Parses and checks a configuration.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let failed = |e: &toml::de::Error| {
            ConfigError(format!("config.toml does not parse: {}", e.message()))
        };
        let mut file: toml::Table = text.parse().map_err(|e| failed(&e))?;
        if let Some(version) = file.get("version").and_then(toml::Value::as_integer)
            && version != i64::from(CONFIG_VERSION)
        {
            return Err(ConfigError(format!(
                "config.toml has version {version}, this companion reads {CONFIG_VERSION}"
            )));
        }
        // What a later version wrote is taken out first; anything else out of place is refused, as it always was.
        let (rest, aside) = later::Rest::take(&mut file);
        let mut config: Config = file.try_into().map_err(|e| failed(&e))?;
        config.files.read_only = aside.files_read_only;
        config.secrets.more = aside.secret_names;
        config.secrets.nothing_excepted = aside.nothing_excepted;
        for l in &mut config.locations {
            l.unread = rest.holds_location(&l.id);
        }
        config.check()?;
        if !rest.is_empty() {
            let mut own = toml::Table::try_from(&config)
                .map_err(|e| ConfigError(format!("config.toml cannot be read back: {e}")))?;
            config.rest = rest;
            config.rest.settle(&mut own);
        }
        Ok(config)
    }

    /// What the types do not say: which values go together, and the bounds.
    fn check(&self) -> Result<(), ConfigError> {
        for p in &self.projects {
            // Writable through a trusted folder is never stored (it follows from the folders).
            if p.class == ProjectClass::Mine && !matches!(p.via, Via::Terminal | Via::Dialog) {
                return Err(ConfigError(format!(
                    "config.toml: project {} is stored writable through {:?}; only terminal or dialog can be",
                    p.id, p.via
                )));
            }
        }
        let mut names: Vec<String> = self
            .locations
            .iter()
            .map(|l| crate::policy::fold::fold(&l.name))
            .collect();
        names.sort();
        names.dedup();
        if names.len() != self.locations.len() {
            return Err(ConfigError(
                "config.toml: two trusted folders have the same name".into(),
            ));
        }
        let b = &self.browser;
        if b.kind.is_none() && (b.path.is_some() || b.profile.is_some()) {
            return Err(ConfigError(
                "config.toml: [browser] path and profile need kind".into(),
            ));
        }
        if b.kind == Some(BrowserKind::Firefox) {
            return Err(ConfigError(
                "config.toml: [browser] kind is never \"firefox\": run `devtab browser set --browser firefox`"
                    .into(),
            ));
        }
        if b.path.as_ref().is_some_and(|p| !p.is_absolute()) {
            return Err(ConfigError(
                "config.toml: [browser] path must be absolute".into(),
            ));
        }
        if b.profile
            .as_deref()
            .is_some_and(|p| !crate::browser::valid_profile_folder(p))
        {
            return Err(ConfigError(
                "config.toml: [browser] profile is not a profile folder's name".into(),
            ));
        }
        if let Some(types) = &self.integration.open_with.types
            && (types.is_empty()
                || types.len() > 200
                || !types.iter().all(|t| crate::integration::valid_type(t)))
        {
            return Err(ConfigError(
                "config.toml: [integration.open_with] types must be 1 to 200 file name extensions (md, txt) or *"
                    .into(),
            ));
        }
        for (key, list) in [
            ("names", &self.secrets.names),
            ("except", &self.secrets.except),
        ] {
            if list.len() > crate::policy::secrets::MAX_PATTERNS {
                return Err(ConfigError(format!(
                    "config.toml: [secrets] {key} has more than {} patterns",
                    crate::policy::secrets::MAX_PATTERNS
                )));
            }
            for p in list {
                if let Err(e) = crate::policy::secrets::check_pattern(p) {
                    return Err(ConfigError(format!(
                        "config.toml: [secrets] {key}: {:?}: {}",
                        p, e.0
                    )));
                }
                if p.trim() != p {
                    return Err(ConfigError(format!(
                        "config.toml: [secrets] {key}: {p:?} has spaces around it"
                    )));
                }
            }
        }
        self.history.check()
    }

    /// The text of the file: what this version knows, and everything a later one wrote where it was.
    pub fn text(&self) -> Result<String, toml::ser::Error> {
        if self.rest.is_empty() {
            return toml::to_string_pretty(self);
        }
        let mut own = toml::Table::try_from(self)?;
        self.rest.put_back(&mut own, self);
        toml::to_string_pretty(&own)
    }

    /// Why the project is not opened: its entry, the trusted folder it lies in or `[secrets]` has something this
    /// version does not know, which may be a restriction.
    pub fn not_understood(&self, entry: &ProjectEntry) -> Option<String> {
        self.rest
            .why_not(entry, later::unread_folder(&self.locations, &entry.root))
    }

    /// Forgets what is kept of entries that are gone: a project removed and added again, or a folder trusted anew, is
    /// the person's own decision, of this version.
    pub fn forget_unread(&mut self) {
        let (projects, locations) = (&self.projects, &self.locations);
        self.rest
            .forget_entries(&|id| projects.iter().any(|p| p.id == id), &|id| {
                locations.iter().any(|l| l.id == id)
            });
    }

    /// Forgets the history's values of ids that are neither added nor remembered as removed (a hand edit).
    pub fn forget_unknown_history(&mut self) {
        let known: std::collections::HashSet<String> = self
            .projects
            .iter()
            .map(|p| p.id.clone())
            .chain(self.removed.iter().map(|r| r.id.clone()))
            .collect();
        self.history.forget_unknown(&|id| known.contains(id));
    }

    /// Reads `config.toml`; a missing file is the default configuration.
    pub fn load(layout: &Layout) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(layout.config()) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ConfigError(format!("config.toml cannot be read: {e}"))),
        }
    }

    /// Writes the file.
    pub fn save(&self, layout: &Layout) -> std::io::Result<()> {
        let text = self.text().map_err(std::io::Error::other)?;
        let header = "# The companion's configuration. `devtab` changes it; see `devtab help`.\n";
        crate::dirs::write_private(&layout.config(), format!("{header}{text}").as_bytes())
    }

    pub fn project(&self, id: &str) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn project_by_root(&self, root: &Path) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.root == root)
    }

    /// The id a root had before it was removed.
    pub fn removed_id(&self, root: &Path) -> Option<String> {
        self.removed
            .iter()
            .find(|r| r.root == root)
            .map(|r| r.id.clone())
    }
}

/// The copy of a `config.toml` that was not used: the first change after that writes a new file over it, and what it
/// held would be gone.
const UNREAD_COPY: &str = "config.toml.not-read";

/// Keeps a `config.toml` that cannot be used beside it; the copy's name.
pub fn keep_unread(layout: &Layout) -> std::io::Result<&'static str> {
    let bytes = std::fs::read(layout.config())?;
    crate::dirs::write_private(&layout.config().with_file_name(UNREAD_COPY), &bytes)?;
    Ok(UNREAD_COPY)
}

/// A new project id: `p_` and 10 base32 characters from the system's random source.
pub fn new_project_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("p_", taken)
}

/// A new trusted folder id: `l_` and 10 base32 characters.
pub fn new_location_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("l_", taken)
}

/// A new open file id: `f_` and 10 base32 characters.
pub fn new_file_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("f_", taken)
}

/// A new scratch id: `s_` and 10 base32 characters.
pub fn new_scratch_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("s_", taken)
}

/// A new browser profile's id: `b_` and 10 base32 characters.
pub fn new_profile_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("b_", taken)
}

/// A new id of a mark of a project's history: `m_` and 10 base32 characters.
pub fn new_mark_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("m_", taken)
}

/// A new graph snapshot id: `g_` and 10 base32 characters.
pub fn new_graph_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("g_", taken)
}

/// A new terminal session id: `t_` and 10 base32 characters.
pub fn new_terminal_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("t_", taken)
}

/// A new id of an image opened from a terminal: `i_` and 10 base32 characters.
pub fn new_image_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("i_", taken)
}

/// A new terminal attachment id: `a_` and 10 base32 characters.
pub fn new_attachment_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("a_", taken)
}

/// A new id of a terminal's system notification (`terminal.notify`): `n_` and 10 base32 characters.
pub fn new_notice_id(taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    new_id("n_", taken)
}

/// A new id of a page's request for the window to choose a folder (`project.chooseFolder`): `w_` and 10 base32
/// characters.
pub fn new_window_id() -> std::io::Result<String> {
    new_id("w_", &|_| false)
}

fn new_id(prefix: &str, taken: &dyn Fn(&str) -> bool) -> std::io::Result<String> {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    loop {
        let mut bytes = [0u8; 10];
        crate::sys::random_bytes(&mut bytes)
            .ok_or_else(|| std::io::Error::other("the system gave no random bytes"))?;
        let id: String = std::iter::once(prefix.to_owned())
            .chain(
                bytes
                    .iter()
                    .map(|b| char::from(ALPHABET[usize::from(b % 32)]).to_string()),
            )
            .collect();
        if !taken(&id) {
            return Ok(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_round_trips() {
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn a_full_configuration_round_trips_and_a_stage_two_one_still_parses() {
        let mut c = Config::default();
        c.projects.push(ProjectEntry {
            id: "p_abcdefgh23".into(),
            root: "/r/a".into(),
            class: ProjectClass::Mine,
            via: Via::Dialog,
            added_ms: 1,
            env: ProjectEnv {
                path_add: vec!["/opt/tools/bin".into()],
                keep: [("NODE_ENV".to_owned(), "test".to_owned())].into(),
            },
        });
        c.env_add = GlobalEnv {
            path_add: vec!["/opt/shared/bin".into()],
            keep: vec!["JAVA_HOME".into()],
        };
        c.locations.push(LocationEntry {
            id: "l_abcdefgh23".into(),
            path: "/r".into(),
            name: "Work".into(),
            mode: LocationMode::ReadOnly,
            created_ms: 2,
            created_via: CreatedVia::Init,
            unread: false,
        });
        c.env = Some(CapturedEnv {
            captured_ms: 3,
            path: vec!["/usr/bin".into()],
            vars: [("LANG".to_owned(), "en_US.UTF-8".to_owned())].into(),
            git: Some("/usr/bin/git".into()),
        });
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
        let old = "version = 1\n\n[[projects]]\nid = \"p_abcdefgh23\"\nroot = \"/r/a\"\nclass = \"view\"\n\
                   via = \"terminal\"\nadded_ms = 5\n";
        assert_eq!(Config::parse(old).unwrap().projects.len(), 1);
    }

    #[test]
    fn writable_through_a_folder_is_never_stored_and_names_are_unique() {
        let bad = "version = 1\n\n[[projects]]\nid = \"p_abcdefgh23\"\nroot = \"/r/a\"\nclass = \"mine\"\n\
                   via = \"location\"\nadded_ms = 5\n";
        assert!(Config::parse(bad).is_err());
        let twice = "version = 1\n\n[[locations]]\nid = \"l_a\"\npath = \"/a\"\nname = \"Work\"\nmode = \"write\"\n\
                     created_ms = 1\ncreated_via = \"terminal\"\n\n[[locations]]\nid = \"l_b\"\npath = \"/b\"\n\
                     name = \"work\"\nmode = \"write\"\ncreated_ms = 1\ncreated_via = \"terminal\"\n";
        assert!(Config::parse(twice).is_err());
    }

    #[test]
    fn a_limit_is_written_only_when_it_was_set() {
        let mut c = Config::default();
        assert!(!c.text().unwrap().contains("limits"));
        c.limits.max_mark_name_chars = 7;
        c.limits.max_profile_name_chars = 40;
        let text = c.text().unwrap();
        assert!(
            text.contains("[limits]\nmaxMarkNameChars = 7\nmaxProfileNameChars = 40\n"),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        // Up to 0.3.0 every limit was written: one at its default leaves the file with the next change of it.
        let old = format!(
            "version = 1\n[limits]\n{}",
            toml::to_string(&Limits::default()).unwrap()
        );
        assert_eq!(Config::parse(&old).unwrap(), Config::default());
    }

    #[test]
    fn the_browser_and_integration_settings_round_trip_and_are_checked() {
        let c = Config {
            browser: BrowserSection {
                kind: Some(BrowserKind::Brave),
                path: Some(if cfg!(windows) {
                    r"C:\opt\brave\brave.exe".into()
                } else {
                    "/opt/brave/Brave Browser".into()
                }),
                profile: Some("Profile 3".into()),
                extension: Some(ExtensionChannel::Dev),
            },
            integration: IntegrationSection {
                when_closed: WhenClosed::Notify,
                ..IntegrationSection::default()
            },
            ..Config::default()
        };
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            text.contains("[browser]") && text.contains("when_closed = \"notify\""),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        // The defaults are not written, and a configuration without them reads as the defaults.
        let plain = toml::to_string_pretty(&Config::default()).unwrap();
        assert!(
            !plain.contains("[browser]") && !plain.contains("[integration]"),
            "{plain}"
        );
        assert_eq!(
            Config::parse("version = 1\n")
                .unwrap()
                .integration
                .when_closed,
            WhenClosed::Start
        );
        for bad in [
            "version = 1\n[browser]\nprofile = \"Default\"\n",
            "version = 1\n[browser]\nkind = \"chrome\"\npath = \"relative/chrome\"\n",
            "version = 1\n[browser]\nkind = \"chrome\"\nprofile = \"../Default\"\n",
            "version = 1\n[browser]\nkind = \"firefox\"\n",
            "version = 1\n[browser]\nkind = 7\n",
            "version = 1\n[integration]\nwhen_closed = true\n",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_open_with_setting_round_trips_is_off_by_default_and_is_checked() {
        assert!(
            !Config::parse("version = 1\n")
                .unwrap()
                .integration
                .open_with
                .on
        );
        assert!(
            Config::parse("version = 1\n")
                .unwrap()
                .integration
                .open_with
                .no_extension
        );
        let c = Config {
            integration: IntegrationSection {
                when_closed: WhenClosed::Start,
                open_with: OpenWithSection {
                    on: true,
                    types: Some(vec!["md".into(), "txt".into(), "*".into()]),
                    no_extension: false,
                },
                url: UrlSection::default(),
            },
            ..Config::default()
        };
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            text.contains("[integration.open_with]")
                && text.contains("on = true")
                && text.contains("no_extension = false"),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        // Turned off with the default types, nothing of it is written.
        let off = Config {
            integration: IntegrationSection::default(),
            scratches: ScratchesSection::default(),
            ..Config::default()
        };
        assert!(!toml::to_string_pretty(&off).unwrap().contains("open_with"));
        for bad in [
            "version = 1\n[integration.open_with]\ntypes = []\n",
            "version = 1\n[integration.open_with]\ntypes = [\"a/b\"]\n",
            "version = 1\n[integration.open_with]\non = \"yes\"\n",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_link_setting_is_off_and_refuses_outside_by_default_and_is_checked() {
        let plain = Config::parse("version = 1\n").unwrap().integration.url;
        assert_eq!((plain.on, plain.outside), (false, LinkOutside::Refuse));
        let c = Config {
            integration: IntegrationSection {
                url: UrlSection {
                    on: true,
                    outside: LinkOutside::Confirm,
                },
                ..IntegrationSection::default()
            },
            ..Config::default()
        };
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            text.contains("[integration.url]")
                && text.contains("on = true")
                && text.contains("outside = \"confirm\""),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        assert!(
            !toml::to_string_pretty(&Config::default())
                .unwrap()
                .contains("url")
        );
        assert!(Config::parse("version = 1\n[integration.url]\non = 1\n").is_err());
        // Nothing this version does not know makes a link open more.
        for odd in [
            "outside = \"open\"",
            "scheme = \"devtab\"",
            "mode = \"edit\"",
        ] {
            let c = Config::parse(&format!("version = 1\n[integration.url]\n{odd}\n")).unwrap();
            assert_eq!(c.integration.url, UrlSection::default(), "{odd}");
            assert!(!c.rest.problems().is_empty(), "{odd}");
        }
    }

    #[test]
    fn the_server_s_git_goes_through_devtab_git_by_default_and_is_checked() {
        assert_eq!(
            Config::parse("version = 1\n").unwrap().server.git,
            ServerGit::DevtabGit
        );
        assert!(
            !toml::to_string_pretty(&Config::default())
                .unwrap()
                .contains("git")
        );
        let mut c = Config::default();
        c.server.git = ServerGit::Direct;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[server]\ngit = \"direct\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
        assert_eq!(
            Config::parse("version = 1\n[server]\ngit = \"devtab-git\"\n")
                .unwrap()
                .server
                .git,
            ServerGit::DevtabGit
        );
        assert!(Config::parse("version = 1\n[server]\ngit = true\n").is_err());
        // Never a program of the file's choice.
        let c = Config::parse("version = 1\n[server]\ngit = \"/usr/bin/git\"\n").unwrap();
        assert_eq!(c.server.git, ServerGit::DevtabGit);
    }

    #[test]
    fn the_line_ends_of_new_files_are_lf_by_default_and_checked() {
        assert_eq!(
            Config::parse("version = 1\n")
                .unwrap()
                .server
                .line_separator,
            LineSeparator::Lf
        );
        assert!(
            !toml::to_string_pretty(&Config::default())
                .unwrap()
                .contains("line_separator")
        );
        for value in LineSeparator::ALL {
            let mut c = Config::default();
            c.server.line_separator = value;
            let text = toml::to_string_pretty(&c).unwrap();
            if value != LineSeparator::Lf {
                assert!(
                    text.contains(&format!(
                        "[server]\nline_separator = \"{}\"",
                        value.as_str()
                    )),
                    "{text}"
                );
            }
            assert_eq!(Config::parse(&text).unwrap(), c);
            let named = format!(
                "version = 1\n[server]\nline_separator = \"{}\"\n",
                value.as_str()
            );
            assert_eq!(Config::parse(&named).unwrap().server.line_separator, value);
        }
        // `git` beside it, in the same section.
        let both =
            Config::parse("version = 1\n[server]\ngit = \"direct\"\nline_separator = \"crlf\"\n")
                .unwrap();
        assert_eq!(
            (both.server.git, both.server.line_separator),
            (ServerGit::Direct, LineSeparator::Crlf)
        );
        assert!(Config::parse("version = 1\n[server]\nline_separator = true\n").is_err());
        for odd in [
            "line_separator = \"cr\"",
            "line_separator = \"CRLF\"",
            "line_separator = \"\\r\\n\"",
            "lineSeparator = \"crlf\"",
        ] {
            let c = Config::parse(&format!("version = 1\n[server]\n{odd}\n")).unwrap();
            assert_eq!(c.server.line_separator, LineSeparator::Lf, "{odd}");
            assert_eq!(c.rest.problems().len(), 1, "{odd}");
        }
    }

    #[test]
    fn system_is_crlf_on_windows_only() {
        for (value, mac_linux, windows) in [
            (LineSeparator::Lf, false, false),
            (LineSeparator::Crlf, true, true),
            (LineSeparator::System, false, true),
        ] {
            assert_eq!(
                (value.crlf_on(false), value.crlf_on(true)),
                (mac_linux, windows),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_person_s_secret_names_round_trip_and_are_checked_as_the_built_in_ones() {
        assert!(
            !toml::to_string_pretty(&Config::default())
                .unwrap()
                .contains("secrets")
        );
        let mut c = Config::default();
        c.secrets.names.push("*.vault".into());
        c.secrets.except.push("public.vault".into());
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[secrets]"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
        assert!(c.secrets.effective().is_secret("prod.vault"));
        assert!(!c.secrets.effective().is_secret("public.vault"));
        for bad in [
            "version = 1\n[secrets]\nnames = [\"\"]\n",
            "version = 1\n[secrets]\nnames = [\"a/b\"]\n",
            "version = 1\n[secrets]\nexcept = [\"*.a*\"]\n",
            "version = 1\n[secrets]\nexcept = [\"*\"]\n",
            "version = 1\n[secrets]\nnames = [\" x \"]\n",
            "version = 1\n[secrets]\nnames = [\"a\\u0001\"]\n",
            "version = 1\n[secrets]\nnames = \"*.vault\"\n",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_history_section_round_trips_is_left_out_at_its_defaults_and_is_checked() {
        // Not written while nothing is set: an older companion reads the file.
        assert!(
            !toml::to_string_pretty(&Config::default())
                .unwrap()
                .contains("history")
        );
        assert!(Config::parse("version = 1\n").unwrap().history.is_default());
        let mut c = Config::default();
        c.history.days = Some(10);
        c.history.projects.insert(
            "p_abcdefgh23".into(),
            HistoryKeep {
                days: Some(30),
                max_mib: None,
            },
        );
        c.history.projects.insert(
            "p_k2m4n6p7q2".into(),
            HistoryKeep {
                days: None,
                max_mib: Some(256),
            },
        );
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            text.contains("[history]\ndays = 10\n")
                && text.contains("[history.projects.p_abcdefgh23]\ndays = 30\n")
                && text.contains("[history.projects.p_k2m4n6p7q2]\nmax_mib = 256\n")
                && !text.contains("max_mib = 512"),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        // Every bound, in [history] and in a project's own table.
        for (key, value, ok) in [
            ("days", 0, false),
            ("days", 1, true),
            ("days", 365, true),
            ("days", 366, false),
            ("max_mib", 63, false),
            ("max_mib", 64, true),
            ("max_mib", 2048, true),
            ("max_mib", 2049, false),
        ] {
            for table in ["history", "history.projects.p_abcdefgh23"] {
                let parsed = Config::parse(&format!("version = 1\n[{table}]\n{key} = {value}\n"));
                assert_eq!(parsed.is_ok(), ok, "[{table}] {key} = {value}");
                if let Err(e) = parsed {
                    assert!(
                        e.0.contains(&format!("[{table}] {key} = {value}: a whole number of")),
                        "{e}"
                    );
                }
            }
        }
        for (bad, says) in [
            (
                "version = 1\n[history.projects.app]\ndays = 3\n",
                "[history.projects] app is not a project id",
            ),
            ("version = 1\n[history]\ndays = -1\n", "does not parse"),
        ] {
            let e = Config::parse(bad).unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
        // A project's values are forgotten with its id, and an empty table is not kept.
        let mut c = Config::parse(
            "version = 1\n[[removed]]\nid = \"p_abcdefgh23\"\nroot = \"/r/a\"\n\
             [history.projects.p_abcdefgh23]\ndays = 3\n[history.projects.p_k2m4n6p7q2]\ndays = 4\n",
        )
        .unwrap();
        c.history
            .projects
            .insert("p_z7y6x5w4v3".into(), HistoryKeep::default());
        c.forget_unknown_history();
        assert_eq!(
            c.history.projects.keys().collect::<Vec<_>>(),
            ["p_abcdefgh23"]
        );
    }

    #[test]
    fn who_records_outside_changes_is_written_only_when_it_is_not_the_default() {
        assert_eq!(HistoryWatch::default(), HistoryWatch::Own);
        let parsed = Config::parse("version = 1\n").unwrap();
        assert_eq!(parsed.history.watch, HistoryWatch::Own);
        // The default is not written, whether it was named or not.
        let named = Config::parse("version = 1\n[history]\nwatch = \"own\"\n").unwrap();
        assert!(named.history.is_default());
        assert!(!toml::to_string_pretty(&named).unwrap().contains("history"));
        // The other value is, beside the term, before a project's own table.
        let mut c = Config::default();
        c.history.watch = HistoryWatch::Server;
        assert!(!c.history.is_default());
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[history]\nwatch = \"server\"\n"), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
        c.history.days = Some(7);
        c.history.projects.insert(
            "p_abcdefgh23".into(),
            HistoryKeep {
                days: Some(30),
                max_mib: None,
            },
        );
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(
            text.contains("[history]\ndays = 7\nwatch = \"server\"\n")
                && text.contains("[history.projects.p_abcdefgh23]\ndays = 30\n"),
            "{text}"
        );
        assert_eq!(Config::parse(&text).unwrap(), c);
        let e = Config::parse("version = 1\n[history]\nwatch = true\n").unwrap_err();
        assert!(e.0.contains("does not parse"), "{e}");
        // Any other word, or a project's own value, is left out.
        for odd in [
            "version = 1\n[history]\nwatch = \"off\"\n",
            "version = 1\n[history.projects.p_abcdefgh23]\nwatch = \"own\"\n",
        ] {
            let c = Config::parse(odd).unwrap();
            assert_eq!(c.history.watch, HistoryWatch::Own, "{odd}");
            assert_eq!(c.rest.problems().len(), 1, "{odd}");
        }
    }

    #[test]
    fn another_major_version_and_what_is_not_toml_are_refused() {
        // Said by its version, whatever else is in it.
        let e = Config::parse("version = 2\nsurprise = true\nprojects = 7\n").unwrap_err();
        assert!(e.0.contains("has version 2"), "{e}");
        assert!(Config::parse("not toml at all [").is_err());
        assert!(Config::parse("surprise = true\n").is_err(), "no version");
    }

    #[test]
    fn a_file_that_was_not_used_is_kept_beside_the_new_one() {
        let dir = std::env::temp_dir().join(format!("dt-config-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let layout = Layout::for_home(&dir);
        std::fs::create_dir_all(&layout.root).unwrap();
        std::fs::write(layout.config(), "version = 2\n").unwrap();
        assert!(Config::load(&layout).is_err());
        let name = keep_unread(&layout).unwrap();
        Config::default().save(&layout).unwrap();
        assert!(Config::load(&layout).is_ok());
        let copy = layout.root.join(name);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "version = 2\n");
        #[cfg(unix)]
        assert_eq!(crate::dirs::mode(&copy), Some(0o600));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_ids_have_the_documented_shape() {
        let id = new_project_id(&|_| false).unwrap();
        assert!(
            devtab_server_client::Window::for_project(&id).is_some(),
            "{id}"
        );
    }
}
