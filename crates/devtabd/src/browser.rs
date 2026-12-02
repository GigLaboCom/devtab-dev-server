//! Starting the browser for an opening that no connected page took: which browser and profile hold the extension,
//! the command line, one repeat when the page does not claim the opening, and telling the person.
//!
//! The profile, in this order (each step only when the one before did not decide): the folder the person set
//! (`devtab browser set --profile`); the profile folders holding `Extensions/<id>` or `Local Extension Settings/<id>`
//! — only `lstat`; with more than one, the one remembered for an install number, else the one whose extension's own
//! settings folder holds an install number a page named in `hello` (its files compared as plain bytes, nothing
//! kept); else the person chooses. `Local State` is read only by `devtab browser detect`, only the profiles' `name`,
//! to label the choices; it is never kept, journaled or sent to the page.
//!
//! The command line is the known executable — the one set or the one in the applications folders, never anything
//! from a request, a path or an address — `--profile-directory=<folder>` and the page's address with the opening's
//! token. The folder is checked to exist and to hold the extension just before each start: a missing
//! `--profile-directory` would make the browser create an empty profile.

use crate::config::BrowserSection;
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{
    BrowserDetected, BrowserKind, BrowserShown, BrowserStart, Check, ChosenProfile,
    DetectedBrowser, DetectedProfile, ExtensionChannel, IntegrateShown, WhenClosed,
};
use devtab_companion_api::layout::{HostConfig, extension_origin, valid_extension_id};
use devtab_companion_api::{EXTENSION_PAGE, OPEN_ROUTE, SCRATCH_ROUTE, STORE_EXTENSION_IDS};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How long a started browser has to claim the opening before the one repeat, and again before giving up.
pub const CLAIM_WAIT_MS: u64 = 5_000;
/// How often the claim is looked for meanwhile.
const POLL_MS: u64 = 100;
/// At most this many files of an extension's settings folder are compared, each up to this size, all up to that.
const MAX_SETTINGS_FILES: usize = 64;
const MAX_SETTINGS_FILE: u64 = 8 << 20;
const MAX_SETTINGS_TOTAL: u64 = 32 << 20;
/// `Local State` above this size is not read.
const MAX_LOCAL_STATE: u64 = 8 << 20;
/// A label is cut to this many characters.
const MAX_LABEL: usize = 60;
/// At most this many install numbers are kept.
const MAX_INSTALLS: usize = 16;
const STORE_VERSION: u32 = 1;

/// Whether this companion is a development build (`[browser] extension = "dev"` and `--extension dev` exist).
pub fn dev_build() -> bool {
    cfg!(feature = "dev")
}

/// Whether `name` can be a profile folder's name: one path segment, 1 to 255 bytes, no `/`, `\`, NUL or control
/// character, not `.` or `..`. What `--profile-directory=` gets is exactly this, as one argument.
pub fn valid_profile_folder(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// Whether `install` has the shape of an install number: 16 to 64 characters `A–Z a–z 0–9 - _`.
pub fn valid_install(install: &str) -> bool {
    (16..=64).contains(&install.len())
        && install
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The page's address for an opening: `chrome-extension://<id>/src/app/index.html#/projects/open/<token>`.
pub fn page_address(id: &str, token: &str) -> Option<String> {
    (valid_extension_id(id) && crate::open_files::valid_token(token))
        .then(|| format!("chrome-extension://{id}/{EXTENSION_PAGE}{OPEN_ROUTE}{token}"))
}

/// The page's own address, without an opening: `chrome-extension://<id>/src/app/index.html` (`devtab browser open`,
/// the menu bar's "Open DevTab.Dev").
pub fn home_address(id: &str) -> Option<String> {
    valid_extension_id(id).then(|| format!("chrome-extension://{id}/{EXTENSION_PAGE}"))
}

/// The page's address on a scratch: `chrome-extension://<id>/src/app/index.html#/projects/scratches/<scratch>`
/// (`devtab scratch new`, the menu bar's "New Scratch").
pub fn scratch_address(id: &str, scratch: &str) -> Option<String> {
    (valid_extension_id(id) && devtab_companion_api::scratch::valid_id(scratch))
        .then(|| format!("chrome-extension://{id}/{EXTENSION_PAGE}{SCRATCH_ROUTE}{scratch}"))
}

/// The command line that opens the page itself (`scratch`: on that scratch): `--profile-directory=<folder>` and
/// [`home_address`] (or [`scratch_address`]), each one argument; `None` when a part has not its shape.
pub fn home_command_line(folder: &str, id: &str, scratch: Option<&str>) -> Option<Vec<String>> {
    if !valid_profile_folder(folder) {
        return None;
    }
    let address = match scratch {
        Some(scratch) => scratch_address(id, scratch)?,
        None => home_address(id)?,
    };
    Some(vec![format!("--profile-directory={folder}"), address])
}

/// The arguments of the browser's command line: `--profile-directory=<folder>` and the page's address, each one
/// argument; `None` when a part has not its shape.
pub fn command_line(folder: &str, id: &str, token: &str) -> Option<Vec<String>> {
    if !valid_profile_folder(folder) {
        return None;
    }
    Some(vec![
        format!("--profile-directory={folder}"),
        page_address(id, token)?,
    ])
}

fn is_dir_nofollow(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Whether `path` is a regular file someone may execute (a symlink to one counts: browsers install so).
pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where the browser part looks: the home folder (the browsers' data folders) and the applications folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    pub home: PathBuf,
    pub applications: Vec<PathBuf>,
}

impl Roots {
    /// A browser's data folder.
    pub fn data(&self, kind: BrowserKind) -> PathBuf {
        self.home.join(crate::sys::browsers::data_in_home(kind))
    }

    /// A browser's executable in the first applications folder that has it.
    pub fn found_executable(&self, kind: BrowserKind) -> Option<PathBuf> {
        self.applications
            .iter()
            .map(|a| a.join(crate::sys::browsers::executable_in_apps(kind)))
            .find(|p| is_executable(p))
    }
}

/// What the browser part needs from the system: where to look, how to start a browser, how to tell the person.
/// The real one, or a scripted one in tests (fake roots, a launcher that records).
pub trait BrowserSystem: Send + Sync {
    fn roots(&self) -> Roots;
    fn launch(&self, exe: &Path, args: &[String]) -> io::Result<()>;
    /// Whether the message was shown.
    fn notify(&self, title: &str, body: &str) -> bool;
}

/// The system's own: the home folder's data folders, the applications folders, `sys::launch`, `sys::notify`.
pub struct RealSystem {
    pub home: PathBuf,
}

impl BrowserSystem for RealSystem {
    fn roots(&self) -> Roots {
        Roots {
            home: self.home.clone(),
            applications: crate::sys::browsers::applications(&self.home),
        }
    }

    fn launch(&self, exe: &Path, args: &[String]) -> io::Result<()> {
        crate::sys::launch(exe, args).map(|_| ())
    }

    fn notify(&self, title: &str, body: &str) -> bool {
        crate::sys::notify(title, body)
    }
}

/// How a profile holds the extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
    /// `Extensions/<id>`: installed from a store (or with a store's key).
    Store,
    /// Only `Local Extension Settings/<id>`: unpacked (a development build).
    Unpacked,
}

impl Holding {
    pub fn as_str(self) -> &'static str {
        match self {
            Holding::Store => "store",
            Holding::Unpacked => "unpacked",
        }
    }
}

/// Which of `ids` a profile folder holds, and how: only `lstat` of two folders per id.
pub fn holds(profile: &Path, ids: &[String]) -> Option<(String, Holding)> {
    ids.iter().find_map(|id| {
        if is_dir_nofollow(&profile.join("Extensions").join(id)) {
            Some((id.clone(), Holding::Store))
        } else if is_dir_nofollow(&profile.join("Local Extension Settings").join(id)) {
            Some((id.clone(), Holding::Unpacked))
        } else {
            None
        }
    })
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The first of `installs` found, as plain bytes, in the regular files of the extension's own settings folder of a
/// profile (`Local Extension Settings/<id>/`, read without following symlinks, within the limits above). Nothing
/// else of the profile is read, and nothing read is kept.
pub fn install_found(profile: &Path, id: &str, installs: &[String]) -> Option<String> {
    if installs.is_empty() || !valid_extension_id(id) {
        return None;
    }
    let dir = profile.join("Local Extension Settings").join(id);
    if !is_dir_nofollow(&dir) {
        return None;
    }
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name())
        .collect();
    names.sort();
    let mut budget = MAX_SETTINGS_TOTAL;
    for name in names.into_iter().take(MAX_SETTINGS_FILES) {
        let Ok(file) = crate::sys::open_read_nofollow(&dir.join(name)) else {
            continue;
        };
        let mut bytes = Vec::new();
        let limit = MAX_SETTINGS_FILE.min(budget);
        if file.take(limit).read_to_end(&mut bytes).is_err() {
            continue;
        }
        budget = budget.saturating_sub(bytes.len() as u64);
        if let Some(found) = installs.iter().find(|i| contains(&bytes, i.as_bytes())) {
            return Some(found.clone());
        }
        if budget == 0 {
            break;
        }
    }
    None
}

#[derive(Deserialize)]
struct LocalState {
    #[serde(default)]
    profile: Option<ProfilesPart>,
}

#[derive(Deserialize)]
struct ProfilesPart {
    #[serde(default)]
    info_cache: BTreeMap<String, NameOnly>,
}

/// Only `name`: every other field of a profile's entry (its sign-in address among them) is skipped unread into
/// anything.
#[derive(Deserialize)]
struct NameOnly {
    #[serde(default)]
    name: Option<serde_json::Value>,
}

/// A visible name made safe to print: control, format and bidirectional characters dropped, white space collapsed,
/// cut to 60 characters; `None` when nothing is left.
pub fn clean_label(raw: &str) -> Option<String> {
    let kept: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    *c,
                    '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
                )
        })
        .collect();
    let words: Vec<&str> = kept.split(' ').filter(|w| !w.is_empty()).collect();
    let joined = words.join(" ");
    if joined.is_empty() {
        return None;
    }
    if joined.chars().count() > MAX_LABEL {
        let cut: String = joined.chars().take(MAX_LABEL - 1).collect();
        return Some(format!("{cut}…"));
    }
    Some(joined)
}

/// The profiles' visible names from a data folder's `Local State`: only `profile.info_cache.<folder>.name`, cleaned.
pub fn labels(data: &Path) -> BTreeMap<String, String> {
    let path = data.join("Local State");
    let Ok(file) = crate::sys::open_read_nofollow(&path) else {
        return BTreeMap::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_LOCAL_STATE + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_LOCAL_STATE
    {
        return BTreeMap::new();
    }
    let Ok(state) = serde_json::from_slice::<LocalState>(&bytes) else {
        return BTreeMap::new();
    };
    state
        .profile
        .map(|p| p.info_cache)
        .unwrap_or_default()
        .into_iter()
        .filter(|(folder, _)| valid_profile_folder(folder))
        .filter_map(|(folder, n)| {
            let name = n.name.as_ref()?.as_str()?;
            Some((folder, clean_label(name)?))
        })
        .collect()
}

/// Why no browser is started; each says what fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// `[browser] extension = "dev"` in a build that is not a development build.
    DevInRelease,
    /// No extension id to look for.
    NoExtensionId,
    /// No data folder of a supported browser.
    NoBrowser,
    /// The browser's executable is not found (or the one set is not an executable file).
    BrowserNotFound(BrowserKind),
    /// No profile holds the extension.
    ExtensionNotFound,
    /// Several profiles hold it and nothing tells which.
    ProfileUnknown(usize),
    /// The profile folder set or chosen does not exist.
    ProfileMissing(BrowserKind, String),
    /// The profile folder set or chosen does not hold the extension.
    ExtensionNotInProfile(BrowserKind, String),
    /// The executable could not be started.
    NotStarted(BrowserKind),
}

impl Problem {
    /// The journal's word for it.
    pub fn code(&self) -> &'static str {
        match self {
            Problem::DevInRelease => "dev-in-release",
            Problem::NoExtensionId => "no-extension-id",
            Problem::NoBrowser => "no-browser",
            Problem::BrowserNotFound(_) => "browser-not-found",
            Problem::ExtensionNotFound => "extension-not-found",
            Problem::ProfileUnknown(_) => "profile-unknown",
            Problem::ProfileMissing(..) => "profile-missing",
            Problem::ExtensionNotInProfile(..) => "extension-not-in-profile",
            Problem::NotStarted(_) => "not-started",
        }
    }

    /// One plain sentence: what happened and the command that fixes it.
    pub fn sentence(&self) -> String {
        match self {
            Problem::DevInRelease => "[browser] extension = \"dev\" works only in a development build of the \
                                      companion, so no browser was started: run `devtab browser set --extension \
                                      store`."
                .into(),
            Problem::NoExtensionId if dev_build() => "No extension id is known, so no browser was started: \
                                                      register the development extension with `devtab \
                                                      install-host --dev --extension-id <id>`, then run `devtab \
                                                      browser detect`."
                .into(),
            Problem::NoExtensionId => "This companion does not know the extension's store id yet, so no browser \
                                       was started: run `devtab browser detect`."
                .into(),
            Problem::NoBrowser => "No supported browser (Chrome, Edge, Brave, Vivaldi, Chromium) was found, so \
                                   none was started: run `devtab browser detect`."
                .into(),
            Problem::BrowserNotFound(kind) => format!(
                "{} was not found, so it was not started: run `devtab browser detect`, or name it with `devtab \
                 browser set --browser {} --path <executable>`.",
                kind.display_name(),
                kind.as_str()
            ),
            Problem::ExtensionNotFound => "The DevTab.Dev extension was not found in any browser profile, so no \
                                           browser was started: run `devtab browser detect`."
                .into(),
            Problem::ProfileUnknown(n) => format!(
                "The DevTab.Dev extension is in {n} browser profiles and the companion cannot tell which one to \
                 start: run `devtab browser detect`, then `devtab browser set --browser <browser> --profile \
                 <folder>`."
            ),
            Problem::ProfileMissing(kind, folder) => format!(
                "The profile folder \"{folder}\" of {} does not exist, so the browser was not started (it would \
                 create an empty profile): run `devtab browser detect`.",
                kind.display_name()
            ),
            Problem::ExtensionNotInProfile(kind, folder) => format!(
                "The DevTab.Dev extension is not in the profile \"{folder}\" of {}, so the browser was not \
                 started: run `devtab browser detect`.",
                kind.display_name()
            ),
            Problem::NotStarted(kind) => format!(
                "{} could not be started: run `devtab browser detect`.",
                kind.display_name()
            ),
        }
    }
}

/// How the profile was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Setting,
    Only,
    Install,
    Remembered,
}

impl How {
    pub fn as_str(self) -> &'static str {
        match self {
            How::Setting => "setting",
            How::Only => "only",
            How::Install => "install",
            How::Remembered => "remembered",
        }
    }
}

/// A profile holding the extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: BrowserKind,
    pub folder: String,
    pub id: String,
    pub holding: Holding,
}

/// The browser and profile an opening starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub kind: BrowserKind,
    pub exe: PathBuf,
    pub data: PathBuf,
    pub folder: String,
    pub id: String,
    pub holding: Holding,
    pub how: How,
}

impl Choice {
    pub fn profile_dir(&self) -> PathBuf {
        self.data.join(&self.folder)
    }

    /// Looks again, just before a start, that the profile folder exists and still holds the extension.
    pub fn check(&self) -> Result<(), Problem> {
        let dir = self.profile_dir();
        if !is_dir_nofollow(&dir) {
            return Err(Problem::ProfileMissing(self.kind, self.folder.clone()));
        }
        if holds(&dir, std::slice::from_ref(&self.id)).is_none() {
            return Err(Problem::ExtensionNotInProfile(
                self.kind,
                self.folder.clone(),
            ));
        }
        Ok(())
    }

    pub fn command_line(&self, token: &str) -> Option<Vec<String>> {
        command_line(&self.folder, &self.id, token)
    }
}

/// "This install number of this extension is in this profile."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remembered {
    pub origin: String,
    pub install: String,
    pub kind: BrowserKind,
    pub profile: String,
}

/// What a lookup goes by.
pub struct Lookup<'a> {
    pub roots: &'a Roots,
    pub setting: &'a BrowserSection,
    pub ids: &'a [String],
    /// The install numbers pages of these extensions named.
    pub installs: &'a [String],
    pub remembered: &'a [Remembered],
}

/// What a lookup found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub choice: Result<Choice, Problem>,
    pub candidates: Vec<Candidate>,
    /// The candidates whose settings folder holds an install number (looked at only with more than one candidate).
    pub matched: Vec<(BrowserKind, String)>,
    /// A profile found by an install number, to remember.
    pub learned: Option<Remembered>,
}

fn executable(l: &Lookup, kind: BrowserKind) -> Result<PathBuf, Problem> {
    match (&l.setting.kind, &l.setting.path) {
        (Some(k), Some(path)) if *k == kind => is_executable(path)
            .then(|| path.clone())
            .ok_or(Problem::BrowserNotFound(kind)),
        _ => l
            .roots
            .found_executable(kind)
            .ok_or(Problem::BrowserNotFound(kind)),
    }
}

/// Finds the browser and profile an opening starts (the order is in the module's description).
#[allow(clippy::too_many_lines)] // the steps in their order read best together
pub fn resolve(l: &Lookup) -> Resolved {
    let mut out = Resolved {
        choice: Err(Problem::ExtensionNotFound),
        candidates: Vec::new(),
        matched: Vec::new(),
        learned: None,
    };
    if let (Some(kind), Some(folder)) = (l.setting.kind, &l.setting.profile) {
        let data = l.roots.data(kind);
        let dir = data.join(folder);
        out.choice = if !valid_profile_folder(folder) || !is_dir_nofollow(&dir) {
            Err(Problem::ProfileMissing(kind, folder.clone()))
        } else if let Some((id, holding)) = holds(&dir, l.ids) {
            executable(l, kind).map(|exe| Choice {
                kind,
                exe,
                data,
                folder: folder.clone(),
                id,
                holding,
                how: How::Setting,
            })
        } else {
            Err(Problem::ExtensionNotInProfile(kind, folder.clone()))
        };
        return out;
    }
    let kinds: Vec<BrowserKind> = l
        .setting
        .kind
        .map_or(BrowserKind::ALL.to_vec(), |k| vec![k]);
    let mut any_data = false;
    for &kind in &kinds {
        let data = l.roots.data(kind);
        if !is_dir_nofollow(&data) {
            continue;
        }
        any_data = true;
        for folder in crate::sys::profile_folders(&data) {
            if let Some((id, holding)) = holds(&data.join(&folder), l.ids) {
                out.candidates.push(Candidate {
                    kind,
                    folder,
                    id,
                    holding,
                });
            }
        }
    }
    let picked: Result<(Candidate, How), Problem> = match out.candidates.len() {
        _ if !any_data => Err(l
            .setting
            .kind
            .map_or(Problem::NoBrowser, Problem::BrowserNotFound)),
        0 => Err(Problem::ExtensionNotFound),
        1 => Ok((out.candidates[0].clone(), How::Only)),
        n => {
            let remembered = l.remembered.iter().find_map(|r| {
                out.candidates
                    .iter()
                    .find(|c| {
                        c.kind == r.kind
                            && c.folder == r.profile
                            && extension_origin(&c.id) == r.origin
                    })
                    .filter(|_| l.installs.contains(&r.install))
            });
            if let Some(c) = remembered {
                Ok((c.clone(), How::Remembered))
            } else {
                let mut found: Vec<(Candidate, String)> = Vec::new();
                for c in &out.candidates {
                    let dir = l.roots.data(c.kind).join(&c.folder);
                    if let Some(install) = install_found(&dir, &c.id, l.installs) {
                        out.matched.push((c.kind, c.folder.clone()));
                        found.push((c.clone(), install));
                    }
                }
                if let [(c, install)] = found.as_slice() {
                    out.learned = Some(Remembered {
                        origin: extension_origin(&c.id),
                        install: install.clone(),
                        kind: c.kind,
                        profile: c.folder.clone(),
                    });
                    Ok((c.clone(), How::Install))
                } else {
                    Err(Problem::ProfileUnknown(n))
                }
            }
        }
    };
    out.choice = picked.and_then(|(c, how)| {
        executable(l, c.kind).map(|exe| Choice {
            kind: c.kind,
            exe,
            data: l.roots.data(c.kind),
            folder: c.folder,
            id: c.id,
            holding: c.holding,
            how,
        })
    });
    out
}

/// Which extension ids an opening may start, by the setting: the store's; `dev`, the development ids; unset, the
/// store's and in a development build also the development ids.
pub fn extension_ids(
    setting: Option<ExtensionChannel>,
    dev_build: bool,
    dev_ids: &[String],
) -> Result<Vec<String>, Problem> {
    let store = || STORE_EXTENSION_IDS.iter().map(|s| (*s).to_owned());
    let ids: Vec<String> = match setting {
        Some(ExtensionChannel::Dev) if !dev_build => return Err(Problem::DevInRelease),
        Some(ExtensionChannel::Dev) => dev_ids.to_vec(),
        None if dev_build => store().chain(dev_ids.iter().cloned()).collect(),
        Some(ExtensionChannel::Store) | None => store().collect(),
    };
    if ids.is_empty() {
        Err(Problem::NoExtensionId)
    } else {
        Ok(ids)
    }
}

/// The development ids: the origins `devtab install-host --dev` allowed in `host.toml`.
fn dev_ids(layout: &devtab_companion_api::layout::Layout) -> Vec<String> {
    std::fs::read_to_string(layout.host_config())
        .ok()
        .and_then(|t| toml::from_str::<HostConfig>(&t).ok())
        .map(|h| h.allowed_origins)
        .unwrap_or_default()
        .iter()
        .filter_map(|o| {
            o.strip_prefix("chrome-extension://")
                .and_then(|r| r.strip_suffix('/'))
        })
        .filter(|id| valid_extension_id(id))
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownInstall {
    origin: String,
    install: String,
    seen_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    #[serde(default)]
    installs: Vec<KnownInstall>,
    #[serde(default)]
    profiles: Vec<Remembered>,
}

/// `browser.json`: the install numbers pages named, and the profile each was found in.
pub struct BrowserMemory {
    path: PathBuf,
    state: Mutex<Option<Stored>>,
}

impl BrowserMemory {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(None),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Stored) -> R) -> R {
        let mut state = lock(&self.state);
        let stored = state.get_or_insert_with(|| {
            std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|t| serde_json::from_str::<Stored>(&t).ok())
                .filter(|s| s.version == STORE_VERSION)
                .unwrap_or(Stored {
                    version: STORE_VERSION,
                    ..Stored::default()
                })
        });
        f(stored)
    }

    fn persist(&self, stored: &Stored) {
        if let Ok(text) = serde_json::to_string_pretty(stored) {
            let _ = crate::dirs::write_private(&self.path, text.as_bytes());
        }
    }

    /// A page of `origin` named `install` in `hello`.
    pub fn saw(&self, origin: &str, install: &str, now: u64) {
        self.with(|s| {
            let known = s
                .installs
                .iter()
                .position(|i| i.origin == origin && i.install == install);
            if let Some(at) = known {
                s.installs[at].seen_ms = now;
                return;
            }
            s.installs.push(KnownInstall {
                origin: origin.to_owned(),
                install: install.to_owned(),
                seen_ms: now,
            });
            s.installs.sort_by_key(|i| std::cmp::Reverse(i.seen_ms));
            s.installs.truncate(MAX_INSTALLS);
            let kept: Vec<(String, String)> = s
                .installs
                .iter()
                .map(|i| (i.origin.clone(), i.install.clone()))
                .collect();
            s.profiles
                .retain(|r| kept.contains(&(r.origin.clone(), r.install.clone())));
            self.persist(s);
        });
    }

    /// The install numbers named by pages of `origins`, the most recent first.
    pub fn installs(&self, origins: &[String]) -> Vec<String> {
        self.with(|s| {
            let mut list = s.installs.clone();
            list.sort_by_key(|i| std::cmp::Reverse(i.seen_ms));
            list.into_iter()
                .filter(|i| origins.contains(&i.origin))
                .map(|i| i.install)
                .collect()
        })
    }

    /// The profiles found for install numbers of `origins`.
    pub fn remembered(&self, origins: &[String]) -> Vec<Remembered> {
        self.with(|s| {
            s.profiles
                .iter()
                .filter(|r| origins.contains(&r.origin))
                .cloned()
                .collect()
        })
    }

    pub fn remember(&self, r: Remembered) {
        self.with(|s| {
            s.profiles
                .retain(|p| !(p.origin == r.origin && p.install == r.install));
            s.profiles.push(r);
            self.persist(s);
        });
    }
}

fn check(level: &str, name: &str, detail: impl Into<String>) -> Check {
    Check {
        level: level.into(),
        name: name.into(),
        detail: detail.into(),
    }
}

/// Why `devtab browser set` was refused: the code for the terminal and the sentence.
pub struct SetRefused(pub &'static str, pub String);

impl Supervisor {
    /// Replaces where the browser part looks and how it starts and tells (tests: fake roots, a scripted launcher).
    pub fn set_browser_system(&self, system: Arc<dyn BrowserSystem>) {
        *lock(&self.browser_system) = system;
    }

    pub fn browser_system(&self) -> Arc<dyn BrowserSystem> {
        lock(&self.browser_system).clone()
    }

    /// The extension ids an opening may start, by `[browser] extension`.
    pub fn expected_ids(&self) -> Result<Vec<String>, Problem> {
        let setting = lock(&self.config).browser.extension;
        extension_ids(setting, dev_build(), &dev_ids(&self.layout))
    }

    /// Their origins (none when none is known: then any page the relay named may take an opening, as before).
    pub fn expected_origins(&self) -> Vec<String> {
        self.expected_ids()
            .map(|ids| ids.iter().map(|id| extension_origin(id)).collect())
            .unwrap_or_default()
    }

    /// A page connected through a relay that named `origin` and said `install` in `hello`.
    pub fn saw_install(&self, origin: &str, install: &str) {
        if valid_install(install) {
            self.browser_memory
                .saw(origin, install, self.clock.now_ms());
        }
    }

    /// Finds the browser and profile an opening would start now, and remembers a profile found by an install
    /// number.
    pub fn choose_browser(&self) -> Result<Resolved, Problem> {
        let ids = self.expected_ids()?;
        let origins: Vec<String> = ids.iter().map(|id| extension_origin(id)).collect();
        let setting = lock(&self.config).browser.clone();
        let roots = self.browser_system().roots();
        let installs = self.browser_memory.installs(&origins);
        let remembered = self.browser_memory.remembered(&origins);
        let found = resolve(&Lookup {
            roots: &roots,
            setting: &setting,
            ids: &ids,
            installs: &installs,
            remembered: &remembered,
        });
        if let Some(r) = &found.learned {
            self.browser_memory.remember(r.clone());
        }
        Ok(found)
    }

    /// Tells the person: a line in the journal (`why`, never a path) and the system's notification.
    fn tell(&self, message: &str, why: &str) {
        self.journal.record_detail(
            "companion",
            "browser.notify",
            None,
            "ok",
            0,
            Some(json!({ "why": why })),
        );
        if !self.browser_system().notify("DevTab.Dev", message) {
            tracing::info!(
                "a message for the person waits, not shown yet: the menu bar program, which posts notifications, \
                 is not running (`devtab menubar status`)"
            );
        }
    }

    fn not_started(
        &self,
        problem: &Problem,
        attempts: u32,
        choice: Option<&Choice>,
    ) -> BrowserStart {
        let message = problem.sentence();
        self.tell(&message, problem.code());
        BrowserStart {
            outcome: "not-started".into(),
            attempts,
            browser: choice.map(|c| c.kind),
            profile: choice.map(|c| c.folder.clone()),
            message: Some(message),
        }
    }

    /// Waits up to [`CLAIM_WAIT_MS`] for the opening to be claimed (or dropped).
    fn wait_for_claim(&self, token: &str) -> bool {
        let deadline = self.clock.now_ms() + CLAIM_WAIT_MS;
        loop {
            if !self.open_files.is_pending(token) {
                return true;
            }
            if self.clock.now_ms() >= deadline {
                return false;
            }
            self.clock.sleep_ms(POLL_MS);
        }
    }

    /// An opening no connected page took: start the browser on the page (`when_closed = start`) and wait for the
    /// claim; not claimed in five seconds, a page that connected meanwhile is told, else the same command line runs
    /// once more; still not, the person is told. With `when_closed = notify` the person is only told. The opening
    /// keeps waiting for a page in every case.
    pub fn start_browser_for(&self, token: &str) -> BrowserStart {
        if lock(&self.config).integration.when_closed == WhenClosed::Notify {
            let message =
                "No DevTab.Dev page is open: the file waits two minutes for it (`devtab integrate \
                           --when-closed start` makes the companion start the browser instead)."
                    .to_owned();
            self.tell(&message, "when-closed");
            return BrowserStart {
                outcome: "notify".into(),
                attempts: 0,
                browser: None,
                profile: None,
                message: Some(message),
            };
        }
        let choice = match self.choose_browser().and_then(|r| r.choice) {
            Ok(c) => c,
            Err(p) => return self.not_started(&p, 0, None),
        };
        let origin = extension_origin(&choice.id);
        self.open_files.bind_origin(token, &origin);
        let started = |outcome: &str, attempts: u32, message: Option<String>| BrowserStart {
            outcome: outcome.into(),
            attempts,
            browser: Some(choice.kind),
            profile: Some(choice.folder.clone()),
            message,
        };
        let mut attempts = 0;
        for round in 1..=2u32 {
            if round == 2
                && let Some(conn) = self.hub.pick_for_open_among(std::slice::from_ref(&origin))
                && self.send_open_requested(&conn, token)
            {
                if self.wait_for_claim(token) {
                    return started("claimed", attempts, None);
                }
                break;
            }
            if let Err(p) = choice.check() {
                return self.not_started(&p, attempts, Some(&choice));
            }
            let Some(args) = choice.command_line(token) else {
                return self.not_started(
                    &Problem::ExtensionNotInProfile(choice.kind, choice.folder.clone()),
                    attempts,
                    Some(&choice),
                );
            };
            attempts += 1;
            let launched = self.browser_system().launch(&choice.exe, &args);
            self.journal.record_detail(
                "companion",
                "browser.start",
                None,
                if launched.is_ok() { "ok" } else { "failed" },
                0,
                Some(json!({"browser": choice.kind.as_str(), "attempt": attempts, "how": choice.how.as_str(),
                            "extension": choice.holding.as_str()})),
            );
            if launched.is_err() {
                return self.not_started(
                    &Problem::NotStarted(choice.kind),
                    attempts,
                    Some(&choice),
                );
            }
            if self.wait_for_claim(token) {
                return started("claimed", attempts, None);
            }
        }
        let message = format!(
            "The DevTab.Dev page did not open in {}: the file waits two minutes for it; open the page yourself, \
             or run `devtab doctor`.",
            choice.kind.display_name()
        );
        self.tell(&message, "not-claimed");
        started("not-claimed", attempts, Some(message))
    }

    /// `devtab browser open` and the menu bar's "Open DevTab.Dev": the page itself in the browser and profile an
    /// opening would start, by the same command line but for the address (no opening, no token, no claim to wait
    /// for). Started once; what went wrong is answered, not notified — the person who asked sees the answer.
    ///
    /// With `scratch`, the page at that scratch (`devtab scratch new`, `devtab scratch open`, the menu bar's "New
    /// Scratch"), the same way.
    pub fn open_page(&self, scratch: Option<&str>) -> Result<BrowserStart, Problem> {
        let choice = self.choose_browser().and_then(|r| r.choice)?;
        choice.check()?;
        let args = home_command_line(&choice.folder, &choice.id, scratch)
            .ok_or_else(|| Problem::ExtensionNotInProfile(choice.kind, choice.folder.clone()))?;
        let launched = self.browser_system().launch(&choice.exe, &args);
        self.journal.record_detail(
            "companion",
            "browser.start",
            None,
            if launched.is_ok() { "ok" } else { "failed" },
            0,
            Some(
                json!({"browser": choice.kind.as_str(), "attempt": 1, "how": choice.how.as_str(),
                        "extension": choice.holding.as_str(),
                        "why": if scratch.is_some() { "scratch" } else { "page" }}),
            ),
        );
        launched.map_err(|_| Problem::NotStarted(choice.kind))?;
        Ok(BrowserStart {
            outcome: "started".into(),
            attempts: 1,
            browser: Some(choice.kind),
            profile: Some(choice.folder),
            message: None,
        })
    }

    /// `devtab browser detect`.
    pub fn browser_detect(&self) -> BrowserDetected {
        let setting = lock(&self.config).browser.clone();
        let roots = self.browser_system().roots();
        let ids = self.expected_ids();
        let found = self.choose_browser();
        let matched = found
            .as_ref()
            .map(|r| r.matched.clone())
            .unwrap_or_default();
        let id_list = ids.clone().unwrap_or_default();
        let kinds: Vec<BrowserKind> = setting.kind.map_or(BrowserKind::ALL.to_vec(), |k| vec![k]);
        let mut browsers = Vec::new();
        for kind in kinds {
            let data = roots.data(kind);
            if !is_dir_nofollow(&data) && setting.kind != Some(kind) {
                continue;
            }
            let exe = match (&setting.kind, &setting.path) {
                (Some(k), Some(p)) if *k == kind => is_executable(p).then(|| p.clone()),
                _ => roots.found_executable(kind),
            };
            let labels = labels(&data);
            let profiles = crate::sys::profile_folders(&data)
                .into_iter()
                .map(|folder| DetectedProfile {
                    label: labels.get(&folder).cloned(),
                    extension: holds(&data.join(&folder), &id_list)
                        .map(|(_, h)| h.as_str().to_owned()),
                    install: matched.iter().any(|(k, f)| *k == kind && *f == folder),
                    folder,
                })
                .collect();
            browsers.push(DetectedBrowser {
                kind,
                data_folder: self.display(&data),
                executable: exe.map(|e| self.display(&e)),
                profiles,
            });
        }
        let choice = found.and_then(|r| r.choice);
        BrowserDetected {
            extension_ids: id_list,
            browsers,
            chosen: choice.as_ref().ok().map(|c| ChosenProfile {
                kind: c.kind,
                folder: c.folder.clone(),
                how: c.how.as_str().into(),
            }),
            problem: choice.err().map(|p| p.sentence()),
        }
    }

    /// The `[browser]` and `[integration]` settings.
    pub fn browser_shown(&self, changed: bool, notes: Vec<String>) -> BrowserShown {
        let config = lock(&self.config);
        BrowserShown {
            kind: config.browser.kind,
            path: config.browser.path.as_ref().map(|p| self.display(p)),
            profile: config.browser.profile.clone(),
            extension: config.browser.extension,
            when_closed: config.integration.when_closed,
            dev_build: dev_build(),
            changed,
            notes,
        }
    }

    /// `devtab browser set`.
    pub fn browser_set(
        &self,
        kind: Option<BrowserKind>,
        path: Option<&str>,
        profile: Option<&str>,
        extension: Option<ExtensionChannel>,
        reset: bool,
    ) -> Result<BrowserShown, SetRefused> {
        let before = lock(&self.config).browser.clone();
        let mut next = if reset {
            BrowserSection::default()
        } else {
            before.clone()
        };
        let mut notes = Vec::new();
        if let Some(k) = kind {
            if next.kind != Some(k) {
                next.path = None;
                next.profile = None;
            }
            next.kind = Some(k);
        }
        if let Some(e) = extension {
            if e == ExtensionChannel::Dev && !dev_build() {
                return Err(SetRefused(
                    "refused",
                    "--extension dev exists only in a development build of the companion".into(),
                ));
            }
            next.extension = Some(e);
        }
        if let Some(p) = path {
            let Some(k) = next.kind else {
                return Err(SetRefused(
                    "invalid-params",
                    "--path needs --browser".into(),
                ));
            };
            let p = PathBuf::from(p);
            if !p.is_absolute() || !is_executable(&p) {
                return Err(SetRefused(
                    "not-found",
                    format!(
                        "{} is not an executable file; for {} it is the file {} inside the applications folder",
                        self.display(&p),
                        k.display_name(),
                        crate::sys::browsers::executable_in_apps(k)
                    ),
                ));
            }
            next.path = Some(p);
        }
        if let Some(f) = profile {
            let Some(k) = next.kind else {
                return Err(SetRefused(
                    "invalid-params",
                    "--profile needs --browser".into(),
                ));
            };
            if !valid_profile_folder(f) {
                return Err(SetRefused(
                    "invalid-params",
                    format!(
                        "\"{}\" is not a profile folder's name (Default, Profile 1, …): `devtab browser detect` \
                         lists them",
                        f.escape_debug()
                    ),
                ));
            }
            let dir = self.browser_system().roots().data(k).join(f);
            if !is_dir_nofollow(&dir) {
                return Err(SetRefused(
                    "not-found",
                    format!(
                        "{} has no profile folder \"{f}\": `devtab browser detect` lists them",
                        k.display_name()
                    ),
                ));
            }
            let ids = self.expected_ids().unwrap_or_default();
            if holds(&dir, &ids).is_none() {
                notes.push(format!(
                    "The DevTab.Dev extension is not in \"{f}\" now; no browser is started there until it is."
                ));
            }
            next.profile = Some(f.to_owned());
        }
        let changed = next != before;
        if changed {
            let mut config = lock(&self.config);
            let mut saved = config.clone();
            saved.browser = next;
            saved
                .save(&self.layout)
                .map_err(|e| SetRefused("failed", format!("config.toml cannot be written: {e}")))?;
            *config = saved;
        }
        Ok(self.browser_shown(changed, notes))
    }

    /// `devtab integrate [--when-closed start|notify]`.
    pub fn integrate(&self, when_closed: Option<WhenClosed>) -> Result<IntegrateShown, SetRefused> {
        let mut config = lock(&self.config);
        let before = config.integration.when_closed;
        let after = when_closed.unwrap_or(before);
        if after != before {
            let mut saved = config.clone();
            saved.integration.when_closed = after;
            saved
                .save(&self.layout)
                .map_err(|e| SetRefused("failed", format!("config.toml cannot be written: {e}")))?;
            *config = saved;
        }
        Ok(IntegrateShown {
            when_closed: after,
            changed: after != before,
        })
    }

    /// The lines of `devtab doctor` about starting the browser: found, which profile, the extension in it.
    pub fn browser_checks(&self, checks: &mut Vec<Check>) {
        if lock(&self.config).integration.when_closed == WhenClosed::Notify {
            checks.push(check(
                "ok",
                "when no page is open",
                "only tell (`devtab integrate --when-closed start` starts the browser)",
            ));
        }
        match self.choose_browser().and_then(|r| r.choice) {
            Ok(c) => {
                checks.push(check(
                    "ok",
                    "browser",
                    format!("{} ({})", c.kind.display_name(), self.display(&c.exe)),
                ));
                checks.push(check(
                    "ok",
                    "browser profile",
                    format!("\"{}\" ({})", c.folder, c.how.as_str()),
                ));
                checks.push(check(
                    "ok",
                    "extension in the profile",
                    format!("{} ({})", c.id, c.holding.as_str()),
                ));
            }
            Err(p) => {
                let name = match &p {
                    Problem::ProfileUnknown(_) | Problem::ProfileMissing(..) => "browser profile",
                    Problem::ExtensionNotFound
                    | Problem::ExtensionNotInProfile(..)
                    | Problem::NoExtensionId
                    | Problem::DevInRelease => "extension in the profile",
                    Problem::NoBrowser | Problem::BrowserNotFound(_) | Problem::NotStarted(_) => {
                        "browser"
                    }
                };
                checks.push(check("warn", name, p.sentence()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn the_command_line_is_exactly_two_arguments() {
        assert_eq!(
            command_line("Profile 1", ID, TOKEN).unwrap(),
            vec![
                "--profile-directory=Profile 1".to_owned(),
                format!("chrome-extension://{ID}/src/app/index.html#/projects/open/{TOKEN}"),
            ]
        );
        // A name with spaces, quotes or a leading dash stays one argument, after the `=`.
        for name in [
            "My \"work\" profile",
            "--no-sandbox",
            "-x",
            "a'b",
            "Profile 2 --incognito",
        ] {
            let args = command_line(name, ID, TOKEN).unwrap();
            assert_eq!(args.len(), 2);
            assert_eq!(args[0], format!("--profile-directory={name}"));
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a\nb",
            "a\u{0}b",
            &"x".repeat(256),
        ] {
            assert!(command_line(bad, ID, TOKEN).is_none(), "{bad:?}");
        }
        // Only an extension id and a token of their shapes make an address.
        assert!(command_line("Default", "not-an-id", TOKEN).is_none());
        for token in [
            "0123456789ABCDEF0123456789ABCDEF",
            "0123",
            "0123456789abcdef0123456789abcde/",
        ] {
            assert!(command_line("Default", ID, token).is_none(), "{token}");
        }
    }

    #[test]
    fn install_numbers_have_their_shape() {
        assert!(valid_install("123e4567-e89b-12d3-a456-426614174000"));
        assert!(valid_install("abcdefghijklmnop"));
        for bad in [
            "short",
            "has space in it  ",
            "ünïcödé-ünïcödé-ü",
            &"a".repeat(65),
            "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(!valid_install(bad), "{bad}");
        }
    }

    #[test]
    fn labels_are_cleaned() {
        assert_eq!(clean_label("Work"), Some("Work".into()));
        assert_eq!(clean_label("  a \n\t b "), Some("a b".into()));
        assert_eq!(
            clean_label("\u{1b}[31mred\u{1b}[0m"),
            Some("[31mred[0m".into())
        );
        assert_eq!(clean_label("abc\u{202E}fed"), Some("abcfed".into()));
        assert_eq!(clean_label("\u{200B}\u{0007}"), None);
        let long = clean_label(&"x".repeat(500)).unwrap();
        assert_eq!(long.chars().count(), MAX_LABEL);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn which_extension_ids_by_the_setting_and_the_build() {
        let dev = vec![ID.to_owned()];
        assert_eq!(extension_ids(None, true, &dev), Ok(dev.clone()));
        assert_eq!(
            extension_ids(Some(ExtensionChannel::Dev), true, &dev),
            Ok(dev.clone())
        );
        // A released companion never takes the development extension, whatever config.toml says.
        assert_eq!(
            extension_ids(Some(ExtensionChannel::Dev), false, &dev),
            Err(Problem::DevInRelease)
        );
        // No store id exists yet.
        assert_eq!(
            extension_ids(None, false, &dev),
            Err(Problem::NoExtensionId)
        );
        assert_eq!(
            extension_ids(Some(ExtensionChannel::Store), true, &dev),
            Err(Problem::NoExtensionId)
        );
        assert_eq!(extension_ids(None, true, &[]), Err(Problem::NoExtensionId));
    }

    #[test]
    fn every_problem_names_the_command_that_fixes_it() {
        for p in [
            Problem::DevInRelease,
            Problem::NoExtensionId,
            Problem::NoBrowser,
            Problem::BrowserNotFound(BrowserKind::Edge),
            Problem::ExtensionNotFound,
            Problem::ProfileUnknown(2),
            Problem::ProfileMissing(BrowserKind::Chrome, "Profile 1".into()),
            Problem::ExtensionNotInProfile(BrowserKind::Chrome, "Profile 1".into()),
            Problem::NotStarted(BrowserKind::Brave),
        ] {
            let s = p.sentence();
            assert!(s.contains("`devtab "), "{s}");
            assert!(s.ends_with('.'), "{s}");
            assert!(!s.contains('\n'), "{s}");
        }
    }
}
