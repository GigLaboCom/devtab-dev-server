//! The system's entries (`devtab integrate on|off|status`): "Open With" and links of the companion's scheme, one
//! application bundle each, both off by default. Turning one on copies its assembled bundle —
//! `helpers.noindex/DevTab.Dev Open.app` or `helpers.noindex/DevTab.Dev Link.app` next to `devtabd` — to its place
//! under the home folder (`sys::integration::PLACE_IN_HOME`) and registers it with the system; turning it off
//! unregisters it and removes exactly what `on` put there, as `integration.json` recorded it. The system's defaults
//! are never changed: the bundle of "Open With" declares its document types with the rank `Alternate`, the bundle
//! of links declares only the scheme `devtab`.
//!
//! What the system is asked to do goes through [`IntegrationSystem`]: the roots (the home folder, the folder of the
//! assembled helpers) and the registrar. The real one registers only in a release build; a debug build (the tests,
//! the development passes) registers nothing unless `DEVTAB_REGISTRAR` names a stand-in program, so that it never
//! tells the machine's Launch Services anything.
//!
//! `devtab init` copies a placed helper again when it is not the build next to `devtabd` (`integrate-refresh`), where
//! the system's helpers are compared (`sys::integration::COPIED_AGAIN_BY_INIT`: Windows, macOS, Linux); it never
//! places one that is off.
//!
//! Which files "Open With" opens is the supervisor's: a file whose type is not in `[integration.open_with] types`
//! is refused in a sentence (the bundle's document types are fixed when it is signed). What a link opens is the
//! supervisor's too (`crate::links`).

use crate::state::{Supervisor, lock};
use crate::sys::{self, Registrar, integration as item};
use devtab_companion_api::admin::{
    Check, IntegrationEntry, IntegrationShown, LinkOutside, OpenWithShown, UrlShown,
};
use devtab_companion_api::open::LINK_SCHEME;
use devtab_companion_api::platform::OPEN_WITH_MENU;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The file types "Open With" accepts by default: text and source files, by file name extension.
pub const DEFAULT_TYPES: &[&str] = &[
    "txt",
    "text",
    "md",
    "markdown",
    "rst",
    "adoc",
    "log",
    "csv",
    "tsv",
    "json",
    "jsonc",
    "json5",
    "yaml",
    "yml",
    "toml",
    "xml",
    "ini",
    "cfg",
    "conf",
    "properties",
    "env",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "py",
    "pyi",
    "rb",
    "pl",
    "php",
    "lua",
    "r",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "mts",
    "cts",
    "tsx",
    "vue",
    "svelte",
    "css",
    "scss",
    "sass",
    "less",
    "html",
    "htm",
    "svg",
    "sql",
    "graphql",
    "proto",
    "rs",
    "go",
    "java",
    "kt",
    "kts",
    "scala",
    "groovy",
    "gradle",
    "swift",
    "m",
    "mm",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hh",
    "hpp",
    "hxx",
    "cs",
    "fs",
    "dart",
    "zig",
    "nim",
    "ex",
    "exs",
    "erl",
    "hs",
    "ml",
    "clj",
    "elm",
    "tf",
    "hcl",
    "nix",
    "diff",
    "patch",
    "cmake",
];

/// At most this many types.
const MAX_TYPES: usize = 200;
const RECORD_VERSION: u32 = 1;

/// Whether `t` can be a type: `*` (any file), or 1 to 16 characters `a–z 0–9 + _ -`.
pub fn valid_type(t: &str) -> bool {
    t == "*"
        || ((1..=16).contains(&t.len())
            && t.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'_' | b'-')
            }))
}

/// The types as given (`.md`, `MD`, ` md `), normalised and checked; `["default"]` is the default list (`None`).
pub fn normalise_types(given: &[String]) -> Result<Option<Vec<String>>, String> {
    let mut out: Vec<String> = Vec::new();
    for t in given.iter().flat_map(|t| t.split(',')) {
        let t = t.trim().trim_start_matches('.').to_ascii_lowercase();
        if t.is_empty() {
            continue;
        }
        if t == "default" {
            return if given
                .iter()
                .flat_map(|t| t.split(','))
                .filter(|t| !t.trim().is_empty())
                .count()
                == 1
            {
                Ok(None)
            } else {
                Err("`default` stands alone: it is the default list".into())
            };
        }
        if !valid_type(&t) {
            return Err(format!(
                "\"{}\" is not a file type: a file name extension (md, txt, py) or *",
                t.escape_debug()
            ));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    if out.is_empty() {
        return Err("name at least one file type, or `default`".into());
    }
    if out.len() > MAX_TYPES {
        return Err(format!("at most {MAX_TYPES} file types"));
    }
    Ok(Some(out))
}

/// The type of a file: its name's extension, lower case; `None` for a name without one — `Makefile`, `LICENSE`,
/// `id_rsa`, and dot-files such as `.zshrc` or `.gitconfig` (the leading dot does not start an extension).
pub fn type_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_prefix('.').unwrap_or(name);
    match name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => Some(ext.to_ascii_lowercase()),
        _ => None,
    }
}

/// Why "Open With" does not take a file, by its name alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAccepted {
    /// Its extension is not in `types`.
    Type,
    /// It has no extension, and `no_extension = false`.
    NoExtension,
}

/// Whether "Open With" takes the file at `path`: `types = ["*"]` takes any file; a name with an extension when the
/// extension is in `types`; a name without one when `no_extension` (the default — D42: such files, `.zshrc` among
/// them, are then judged by the policy of places like any other).
pub fn accepts(types: &[String], no_extension: bool, path: &Path) -> Result<(), NotAccepted> {
    if types.iter().any(|t| t == "*") {
        return Ok(());
    }
    match type_of(path) {
        Some(t) if types.contains(&t) => Ok(()),
        Some(_) => Err(NotAccepted::Type),
        None if no_extension => Ok(()),
        None => Err(NotAccepted::NoExtension),
    }
}

/// One entry's application bundle: its folder name and the bundle identifier its `Info.plist` declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bundle {
    pub item: &'static str,
    pub id: &'static str,
}

/// The bundle of "Open With".
pub const OPEN_WITH: Bundle = Bundle {
    item: item::OPEN_WITH_ITEM,
    id: item::OPEN_WITH_ID,
};

/// The bundle of links.
pub const LINK: Bundle = Bundle {
    item: item::LINK_ITEM,
    id: item::LINK_ID,
};

/// Where the integration part looks: the home folder (where the helpers go) and the folder holding the assembled
/// helpers (next to `devtabd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationRoots {
    pub home: PathBuf,
    pub source: Option<PathBuf>,
}

impl IntegrationRoots {
    /// Where the helpers go.
    pub fn place(&self) -> PathBuf {
        self.home.join(item::PLACE_IN_HOME)
    }

    /// A helper's bundle at its place.
    pub fn placed(&self, bundle: Bundle) -> PathBuf {
        self.place().join(bundle.item)
    }

    /// An assembled helper, when it is there and is the companion's.
    pub fn assembled(&self, bundle: Bundle) -> Option<PathBuf> {
        let source = self
            .source
            .as_ref()?
            .join(item::ASSEMBLED_IN)
            .join(bundle.item);
        (item::item_id(&source).as_deref() == Some(bundle.id)
            && std::fs::symlink_metadata(item::helper_in(&source))
                .is_ok_and(|m| m.file_type().is_file()))
        .then_some(source)
    }
}

/// What the integration part needs from the system: where to look and the registrar. The real one, or a scripted
/// one in tests (fake roots, a registrar that records).
pub trait IntegrationSystem: Send + Sync {
    fn roots(&self) -> IntegrationRoots;
    fn registrar(&self) -> Arc<dyn Registrar>;
}

/// The folder of the running `devtabd` `exe`, links resolved: where the assembled helpers are. On Linux the system
/// names an executable that was replaced while it ran (an install over a running companion) `<path> (deleted)`; that
/// file is gone, its folder is not, and the new build's helpers are there.
fn folder_of(exe: &Path) -> Option<PathBuf> {
    devtab_companion_api::platform::canonicalize(exe)
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .or_else(|| {
            exe.parent()
                .and_then(|folder| devtab_companion_api::platform::canonicalize(folder).ok())
        })
}

/// The system's own: the person's home folder, the folder of the running `devtabd`, Launch Services in a release
/// build.
pub struct RealIntegration {
    pub home: PathBuf,
}

impl IntegrationSystem for RealIntegration {
    fn roots(&self) -> IntegrationRoots {
        IntegrationRoots {
            home: self.home.clone(),
            source: std::env::current_exe().ok().and_then(|e| folder_of(&e)),
        }
    }

    fn registrar(&self) -> Arc<dyn Registrar> {
        if cfg!(debug_assertions) {
            return match crate::env::inherited::var_os("DEVTAB_REGISTRAR") {
                Some(program) if Path::new(&program).is_absolute() => {
                    Arc::new(CommandRegistrar(program))
                }
                _ => Arc::new(NoRegistrar),
            };
        }
        sys::integration::registrar()
    }
}

/// A debug build's registrar without a stand-in: registers nothing, says so.
pub struct NoRegistrar;

impl Registrar for NoRegistrar {
    fn register(&self, _item: &Path) -> io::Result<()> {
        Err(io::Error::other(
            "a development build registers nothing with the system unless DEVTAB_REGISTRAR names a stand-in",
        ))
    }

    fn unregister(&self, item: &Path) -> io::Result<()> {
        self.register(item)
    }

    fn known(&self, _item: &Path) -> Option<bool> {
        None
    }
}

/// A debug build's stand-in registrar: the program `DEVTAB_REGISTRAR` names, run as `<program> register|unregister|
/// known <item>` (for `known`: exit 0 yes, 1 no, anything else "cannot tell") and `<program> handlers <scheme>`
/// (the bundle identifiers claiming the scheme, one a line; exit 0, anything else "cannot tell").
pub struct CommandRegistrar(pub OsString);

impl CommandRegistrar {
    fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.0);
        crate::sys::pass_only_standard_descriptors(&mut command);
        crate::env::inherited::restore(&mut command);
        command
    }

    fn run(&self, what: &str, item: &Path) -> io::Result<std::process::ExitStatus> {
        self.command()
            .arg(what)
            .arg(item)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
    }
}

impl Registrar for CommandRegistrar {
    fn register(&self, item: &Path) -> io::Result<()> {
        let status = self.run("register", item)?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "the stand-in registrar ended with {status}"
            )))
        }
    }

    fn unregister(&self, item: &Path) -> io::Result<()> {
        let status = self.run("unregister", item)?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "the stand-in registrar ended with {status}"
            )))
        }
    }

    fn known(&self, item: &Path) -> Option<bool> {
        match self.run("known", item).ok()?.code() {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }

    fn scheme_handlers(&self, scheme: &str) -> Option<Vec<String>> {
        let out = self
            .command()
            .arg("handlers")
            .arg(scheme)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|l| devtab_companion_api::open::valid_bundle_id(l))
                .take(20)
                .map(str::to_owned)
                .collect(),
        )
    }
}

/// What `on` put into the system, as recorded in `integration.json`, and whether links were stopped by cancels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_with: Option<Placed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<Placed>,
    /// Three cancels in a row within ten minutes turned links off, until `devtab integrate on url`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub url_stopped: bool,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// The helper `on` copied: where, the folders it made for it (outermost first), and whether it registered it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    pub item: PathBuf,
    #[serde(default)]
    pub created: Vec<PathBuf>,
    pub registered: bool,
    /// Keys of a later version, kept.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Record {
    pub fn load(path: &Path) -> Record {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Record>(&t).ok())
            .filter(|r| r.version == RECORD_VERSION)
            .unwrap_or(Record {
                version: RECORD_VERSION,
                ..Record::default()
            })
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        crate::dirs::write_private(path, text.as_bytes())
    }
}

/// Why `devtab integrate` refused: the code for the terminal and the sentence.
pub struct Refused(pub &'static str, pub String);

/// Copies the bundle `from` to `to` (which must not exist): folders and regular files only, each file with its
/// permission bits; a symlink or anything else inside refuses the copy.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    sys::create_dir_with_mode(to, 0o755)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            let mode = sys::mode_of(&entry.metadata()?) & 0o755;
            let mut src = sys::open_read_nofollow(&entry.path())?;
            let mut dst = sys::create_new_nofollow(&target, 0o600)?;
            io::copy(&mut src, &mut dst)?;
            drop(dst);
            sys::set_mode(&target, mode)?;
        } else {
            return Err(io::Error::other(
                "the assembled helper holds a symlink or a special file",
            ));
        }
    }
    Ok(())
}

/// What the registration wrote into the placed helper `old`, carried into the copy `fresh` that replaces it: each of
/// the files `names` (`sys::integration::REGISTRAR_NOTES`; Windows: the note of the keys it created, which `off`
/// reads) that `old` holds and `fresh` does not.
fn carry_over(old: &Path, fresh: &Path, names: &[&str]) -> io::Result<()> {
    for name in names {
        let (from, to) = (old.join(name), fresh.join(name));
        if std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file())
            && std::fs::symlink_metadata(&to).is_err()
        {
            let mut src = sys::open_read_nofollow(&from)?;
            let mut dst = sys::create_new_nofollow(&to, 0o600)?;
            io::copy(&mut src, &mut dst)?;
        }
    }
    Ok(())
}

/// Whether the placed helper `copy` is the build of the assembled one `from`: every file of `from` is in `copy` with
/// the bytes placing gives it ([`placed_as_built`]), folder for folder, and none of them a symlink there. What the
/// registration wrote into the copy besides is not the build's, and not compared.
fn same_build(from: &Path, copy: &Path) -> bool {
    same_files(from, copy, copy)
}

/// [`same_build`] for the folder `from` of the assembled helper and its counterpart `copy` in the placed one `item`.
fn same_files(from: &Path, copy: &Path, item: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(from) else {
        return false;
    };
    entries.flatten().all(|entry| {
        let target = copy.join(entry.file_name());
        let Ok(there) = std::fs::symlink_metadata(&target) else {
            return false;
        };
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => there.is_dir() && same_files(&entry.path(), &target, item),
            Ok(kind) if kind.is_file() => {
                there.is_file()
                    && match (std::fs::read(entry.path()), std::fs::read(&target)) {
                        (Ok(built), Ok(placed)) => placed_as_built(&target, &built, &placed, item),
                        _ => false,
                    }
            }
            _ => false,
        }
    })
}

/// Whether `placed`, the bytes of the file `target` of the placed item `item`, are the bytes `built` of the assembled
/// helper's file as placing writes them: the same bytes, but on Linux the desktop entry names the helper's place
/// (`sys::integration::placed_entry`; an entry placing could not write is another).
fn placed_as_built(target: &Path, built: &[u8], placed: &[u8], item: &Path) -> bool {
    #[cfg(target_os = "linux")]
    if target == item.join(item::ENTRY_IN_ITEM) {
        return std::str::from_utf8(built)
            .ok()
            .and_then(|text| item::placed_entry(text, item).ok())
            .is_some_and(|text| text.as_bytes() == placed);
    }
    let _ = (target, item);
    built == placed
}

/// Why a helper is copied to its place: turned on (`devtab integrate on`), or again by `devtab init` because the
/// placed one is another build's — which changes no setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placing {
    On,
    Again,
}

/// Removes a bundle only when it is the companion's helper (its `Info.plist` says so, and it is no symlink).
fn remove_ours(item_path: &Path, bundle: Bundle) -> io::Result<bool> {
    if item::item_id(item_path).as_deref() != Some(bundle.id) {
        return Ok(false);
    }
    std::fs::remove_dir_all(item_path)?;
    Ok(true)
}

impl Record {
    fn slot(&mut self, bundle: Bundle) -> &mut Option<Placed> {
        if bundle == LINK {
            &mut self.url
        } else {
            &mut self.open_with
        }
    }

    fn get(&self, bundle: Bundle) -> Option<&Placed> {
        if bundle == LINK {
            self.url.as_ref()
        } else {
            self.open_with.as_ref()
        }
    }
}

/// What the person reads about one entry.
fn name_of(bundle: Bundle) -> &'static str {
    if bundle == LINK { "Links" } else { "Open With" }
}

impl Supervisor {
    /// Replaces where the integration part looks and its registrar (tests: fake roots, a scripted registrar).
    pub fn set_integration_system(&self, system: Arc<dyn IntegrationSystem>) {
        *lock(&self.integration_system) = system;
    }

    pub fn integration_system(&self) -> Arc<dyn IntegrationSystem> {
        lock(&self.integration_system).clone()
    }

    /// The file types "Open With" accepts now.
    pub fn open_with_types(&self) -> Vec<String> {
        lock(&self.config)
            .integration
            .open_with
            .types
            .clone()
            .unwrap_or_else(|| DEFAULT_TYPES.iter().map(|t| (*t).to_owned()).collect())
    }

    /// Whether "Open With" takes files whose name has no extension (`[integration.open_with] no_extension`).
    pub fn open_with_no_extension(&self) -> bool {
        lock(&self.config).integration.open_with.no_extension
    }

    /// Where a helper is now: the one `on` recorded, else its usual place.
    fn placed_item(&self, roots: &IntegrationRoots, bundle: Bundle) -> PathBuf {
        Record::load(&self.layout.integration())
            .get(bundle)
            .map_or_else(|| roots.placed(bundle), |p| p.item.clone())
    }

    /// The executables `open.sock` accepts besides the ones next to `devtabd`: the helpers `on` placed.
    pub fn placed_helpers(&self) -> Vec<PathBuf> {
        let roots = self.integration_system().roots();
        [OPEN_WITH, LINK]
            .into_iter()
            .map(|b| item::helper_in(&self.placed_item(&roots, b)))
            .collect()
    }

    /// Whether three cancels in a row turned links off (until `devtab integrate on url`).
    pub fn links_stopped(&self) -> bool {
        Record::load(&self.layout.integration()).url_stopped
    }

    /// Turns links off after three cancels in a row: recorded, so that a restart keeps them off.
    pub fn stop_links(&self) {
        let mut record = Record::load(&self.layout.integration());
        record.version = RECORD_VERSION;
        record.url_stopped = true;
        if record.save(&self.layout.integration()).is_err() {
            tracing::warn!(
                "integration.json cannot be written: links are stopped until the companion restarts"
            );
        }
    }

    /// `devtab integrate status`, and the state after `on` and `off`.
    pub fn integration_shown(&self, done: Vec<String>, changed: bool) -> IntegrationShown {
        let system = self.integration_system();
        let roots = system.roots();
        let registrar = system.registrar();
        let shown_item = |bundle: Bundle| {
            let placed = self.placed_item(&roots, bundle);
            let present = item::item_id(&placed).as_deref() == Some(bundle.id);
            let known = if present {
                registrar.known(&placed)
            } else {
                None
            };
            (self.display(&placed), present, known)
        };
        let (on, default_types, when_closed, url) = {
            let config = lock(&self.config);
            (
                config.integration.open_with.on,
                config.integration.open_with.types.is_none(),
                config.integration.when_closed,
                config.integration.url,
            )
        };
        let (place, present, known) = shown_item(OPEN_WITH);
        let (url_place, url_present, url_known) = shown_item(LINK);
        let link_item = self.placed_item(&roots, LINK);
        IntegrationShown {
            when_closed,
            open_with: OpenWithShown {
                on,
                place,
                present,
                known,
                types: self.open_with_types(),
                default_types,
                no_extension: self.open_with_no_extension(),
                source: roots.assembled(OPEN_WITH).map(|s| self.display(&s)),
            },
            url: UrlShown {
                on: url.on,
                stopped: self.links_stopped(),
                scheme: LINK_SCHEME.into(),
                place: url_place,
                present: url_present,
                known: url_known,
                other_handlers: registrar.scheme_handlers(LINK_SCHEME).map(|handlers| {
                    handlers
                        .into_iter()
                        .filter(|h| !registrar.is_own_handler(h, &link_item, LINK.id))
                        .collect()
                }),
                outside: url.outside,
                can_confirm: self.link_confirmer().available(),
                source: roots.assembled(LINK).map(|s| self.display(&s)),
            },
            done,
            changed,
        }
    }

    /// `devtab integrate on <entry> [--types …] [--no-extension …] [--outside …]`.
    pub fn integrate_on(
        &self,
        entry: IntegrationEntry,
        types: Option<&[String]>,
        no_extension: Option<bool>,
        outside: Option<LinkOutside>,
    ) -> Result<IntegrationShown, Refused> {
        if entry == IntegrationEntry::Url && (types.is_some() || no_extension.is_some()) {
            return Err(Refused(
                "invalid-params",
                "--types and --no-extension are settings of open-with, not of url".into(),
            ));
        }
        if entry == IntegrationEntry::OpenWith && outside.is_some() {
            return Err(Refused(
                "invalid-params",
                "--outside is a setting of url, not of open-with".into(),
            ));
        }
        let types = types
            .map(normalise_types)
            .transpose()
            .map_err(|m| Refused("invalid-params", m))?;
        let bundles: &[Bundle] = match entry {
            IntegrationEntry::OpenWith => &[OPEN_WITH],
            IntegrationEntry::Url => &[LINK],
            IntegrationEntry::All => &[OPEN_WITH, LINK],
        };
        // Both helpers must be there before either is placed: `all` does both or neither.
        let roots = self.integration_system().roots();
        for bundle in bundles {
            if roots.assembled(*bundle).is_none() {
                return Err(Refused(
                    "not-found",
                    format!(
                        "the assembled helper {}/{} is not next to devtabd{}; a development install puts it there \
                         (packaging/install-dev.sh)",
                        item::ASSEMBLED_IN,
                        bundle.item,
                        roots
                            .source
                            .as_ref()
                            .map_or_default(|s| format!(" ({})", self.display(s)))
                    ),
                ));
            }
        }
        let mut done = Vec::new();
        for bundle in bundles {
            done.extend(self.place_one(*bundle, Placing::On)?);
            if *bundle == OPEN_WITH {
                self.save_open_with(true, types.as_ref(), no_extension)?;
                if let Some(t) = &types {
                    done.push(match t {
                        Some(list) => format!("It accepts these file types: {}.", list.join(", ")),
                        None => "It accepts the default file types again.".into(),
                    });
                }
                match no_extension {
                    Some(true) => done.push(
                        "It accepts files without an extension (.zshrc, LICENSE); the rules of places decide how \
                         they open."
                            .into(),
                    ),
                    Some(false) => {
                        done.push("It refuses files without an extension (.zshrc, LICENSE).".into());
                    }
                    None => {}
                }
            } else {
                self.save_url(true, outside)?;
                done.push(match lock(&self.config).integration.url.outside {
                    LinkOutside::Refuse => {
                        "A link opens only files of the added projects; a link to any other file is refused \
                         (`--outside confirm` asks you first)."
                            .into()
                    }
                    LinkOutside::Confirm if self.link_confirmer().available() => {
                        "A link to a file outside the added projects asks you first in the companion's window, and \
                         opens it read-only."
                            .into()
                    }
                    LinkOutside::Confirm => {
                        "A link to a file outside the added projects would ask you first in the companion's window; \
                         this version has none, so such a link is refused."
                            .into()
                    }
                });
            }
        }
        Ok(self.integration_shown(done, true))
    }

    /// Copies one assembled helper to its place and registers it; records what it did. A copy that replaces one keeps
    /// what the registration wrote into the one before ([`carry_over`]).
    #[allow(clippy::too_many_lines)] // the steps of turning it on, in their order, each undone when a later one fails
    fn place_one(&self, bundle: Bundle, why: Placing) -> Result<Vec<String>, Refused> {
        let system = self.integration_system();
        let roots = system.roots();
        let source = roots.assembled(bundle).ok_or_else(|| {
            Refused(
                "not-found",
                format!(
                    "the assembled helper {}/{} is gone",
                    item::ASSEMBLED_IN,
                    bundle.item
                ),
            )
        })?;
        let place = roots.place();
        let placed = roots.placed(bundle);
        if std::fs::symlink_metadata(&placed).is_ok()
            && item::item_id(&placed).as_deref() != Some(bundle.id)
        {
            return Err(Refused(
                "refused",
                format!(
                    "{} is not the companion's helper; move it away first",
                    self.display(&placed)
                ),
            ));
        }
        let mut record = Record::load(&self.layout.integration());
        let mut created = record.get(bundle).map_or_default(|p| p.created.clone());
        let mut done = Vec::new();
        let failed =
            |e: io::Error| Refused("failed", format!("the helper could not be copied: {e}"));
        // The folders on the way that do not exist yet, outermost first: `off` removes them again when empty.
        let mut missing: Vec<PathBuf> = place
            .ancestors()
            .take_while(|a| *a != roots.home && a.starts_with(&roots.home))
            .filter(|a| std::fs::symlink_metadata(a).is_err())
            .map(Path::to_path_buf)
            .collect();
        missing.reverse();
        for dir in &missing {
            sys::create_dir_with_mode(dir, 0o755).map_err(failed)?;
            if !created.contains(dir) {
                created.push(dir.clone());
            }
        }
        let fresh = place.join(format!(".{}.devtab-new", bundle.item));
        let old = place.join(format!(".{}.devtab-old", bundle.item));
        for stale in [&fresh, &old] {
            if std::fs::symlink_metadata(stale).is_ok() {
                std::fs::remove_dir_all(stale).map_err(failed)?;
            }
        }
        let copied = copy_tree(&source, &fresh).and_then(|()| {
            // A desktop entry names its helper by an absolute path: the copy's names the helper's place.
            #[cfg(target_os = "linux")]
            item::finish_placed(&fresh, &placed)?;
            let replaced = std::fs::symlink_metadata(&placed).is_ok();
            if replaced {
                carry_over(&placed, &fresh, item::REGISTRAR_NOTES)?;
                std::fs::rename(&placed, &old)?;
            }
            std::fs::rename(&fresh, &placed)?;
            if replaced {
                std::fs::remove_dir_all(&old)?;
            }
            Ok(replaced)
        });
        let replaced = match copied {
            Ok(r) => r,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&fresh);
                return Err(failed(e));
            }
        };
        done.push(format!(
            "{} the helper {}.",
            if replaced { "Replaced" } else { "Copied" },
            self.display(&placed)
        ));
        if let Err(e) = system.registrar().register(&placed) {
            if !replaced {
                let _ = std::fs::remove_dir_all(&placed);
                for dir in created.iter().rev().filter(|d| missing.contains(d)) {
                    let _ = std::fs::remove_dir(dir);
                }
            }
            return Err(Refused(
                "failed",
                format!("the system did not register the helper: {e}"),
            ));
        }
        done.push(if bundle == LINK {
            "Registered it with the system: links devtab://file/… come to the companion, which opens only what the \
             rules of links allow; the system's default applications do not change."
                .into()
        } else {
            format!(
                "Registered it with the system: {OPEN_WITH_MENU} lists DevTab.Dev for text and source files; the \
                 system's default applications do not change."
            )
        });
        record.version = RECORD_VERSION;
        *record.slot(bundle) = Some(Placed {
            item: placed.clone(),
            created,
            registered: true,
            other: serde_json::Map::new(),
        });
        if bundle == LINK && why == Placing::On {
            record.url_stopped = false;
        }
        record
            .save(&self.layout.integration())
            .map_err(|e| Refused("failed", format!("integration.json cannot be written: {e}")))?;
        Ok(done)
    }

    /// `devtab init`: copies again each helper `on` placed that is not the build next to `devtabd` (an older install's)
    /// and registers it again, where the system's helpers are compared (`sys::integration::COPIED_AGAIN_BY_INIT`).
    /// Only a helper that is on, recorded and still at its place is copied; one that is off is never placed, and no
    /// setting changes (links stopped by cancels stay stopped). What failed is said, not refused: `init` goes on.
    pub fn integrate_refresh(&self) -> IntegrationShown {
        let mut done = Vec::new();
        if item::COPIED_AGAIN_BY_INIT {
            let roots = self.integration_system().roots();
            let record = Record::load(&self.layout.integration());
            let (open_with, url) = {
                let config = lock(&self.config);
                (config.integration.open_with.on, config.integration.url.on)
            };
            for (bundle, on) in [(OPEN_WITH, open_with), (LINK, url)] {
                let (Some(placed), Some(source)) = (record.get(bundle), roots.assembled(bundle))
                else {
                    continue;
                };
                if !on
                    || placed.item != roots.placed(bundle)
                    || item::item_id(&placed.item).as_deref() != Some(bundle.id)
                    || same_build(&source, &placed.item)
                {
                    continue;
                }
                let shown = self.display(&placed.item);
                done.push(match self.place_one(bundle, Placing::Again) {
                    Ok(_) => format!(
                        "Copied the helper {shown} again and registered it: it was another build's."
                    ),
                    Err(Refused(_, why)) => format!(
                        "The helper {shown} is another build's, and copying it again failed: {why}"
                    ),
                });
            }
        }
        let changed = !done.is_empty();
        self.integration_shown(done, changed)
    }

    /// `devtab integrate off <entry>`: undoes what `on` recorded (or, without a record, removes the companion's
    /// helper from its usual place).
    pub fn integrate_off(&self, entry: IntegrationEntry) -> Result<IntegrationShown, Refused> {
        let bundles: &[Bundle] = match entry {
            IntegrationEntry::OpenWith => &[OPEN_WITH],
            IntegrationEntry::Url => &[LINK],
            IntegrationEntry::All => &[OPEN_WITH, LINK],
        };
        let mut done = Vec::new();
        let mut changed = false;
        for bundle in bundles {
            let (lines, did) = self.remove_one(*bundle)?;
            done.extend(lines);
            changed |= did;
        }
        Ok(self.integration_shown(done, changed))
    }

    /// Unregisters one helper and removes what `on` put there; turns its setting off.
    fn remove_one(&self, bundle: Bundle) -> Result<(Vec<String>, bool), Refused> {
        let system = self.integration_system();
        let roots = system.roots();
        let mut record = Record::load(&self.layout.integration());
        let recorded = record.get(bundle).cloned();
        let placed = recorded.clone().unwrap_or_else(|| Placed {
            item: roots.placed(bundle),
            created: Vec::new(),
            registered: true,
            other: serde_json::Map::new(),
        });
        let mut done = Vec::new();
        let mut kept_folders = Vec::new();
        let no_longer = format!("{OPEN_WITH_MENU} no longer lists DevTab.Dev");
        let ours = item::item_id(&placed.item).as_deref() == Some(bundle.id);
        if ours || recorded.is_some() {
            if placed.registered {
                match system.registrar().unregister(&placed.item) {
                    Ok(()) => done.push(format!(
                        "Unregistered the helper {}: {}.",
                        self.display(&placed.item),
                        if bundle == LINK {
                            "links devtab://file/… no longer come to the companion"
                        } else {
                            no_longer.as_str()
                        }
                    )),
                    Err(e) => done.push(format!(
                        "The system did not unregister the helper ({e}); removing it is enough, the system forgets a \
                         removed application."
                    )),
                }
            }
            match remove_ours(&placed.item, bundle) {
                Ok(true) => done.push(format!("Removed {}.", self.display(&placed.item))),
                Ok(false) if std::fs::symlink_metadata(&placed.item).is_ok() => done.push(format!(
                    "Left {} in place: it is not the companion's helper.",
                    self.display(&placed.item)
                )),
                Ok(false) => {}
                Err(e) => {
                    return Err(Refused(
                        "failed",
                        format!("{} could not be removed: {e}", self.display(&placed.item)),
                    ));
                }
            }
            for dir in placed.created.iter().rev() {
                if std::fs::remove_dir(dir).is_ok() {
                    done.push(format!(
                        "Removed the folder {} (made when it was turned on).",
                        self.display(dir)
                    ));
                } else if dir.exists() {
                    kept_folders.insert(0, dir.clone());
                }
            }
        }
        let on = {
            let config = lock(&self.config);
            if bundle == LINK {
                config.integration.url.on
            } else {
                config.integration.open_with.on
            }
        };
        let changed = !done.is_empty() || on;
        if done.is_empty() {
            done.push(format!(
                "{} {} off: nothing of the companion was in the system.",
                name_of(bundle),
                if bundle == LINK { "were" } else { "was" }
            ));
        }
        if record.slot(bundle).take().is_some() || (bundle == LINK && record.url_stopped) {
            // A folder made for this helper that still holds the other one is the other's to remove.
            let other = if bundle == LINK { OPEN_WITH } else { LINK };
            if let Some(o) = record.slot(other).as_mut() {
                for dir in kept_folders {
                    if !o.created.contains(&dir) {
                        o.created.push(dir);
                    }
                }
                o.created.sort_by_key(|d| d.components().count());
            }
            if bundle == LINK {
                record.url_stopped = false;
            }
            record.save(&self.layout.integration()).map_err(|e| {
                Refused("failed", format!("integration.json cannot be written: {e}"))
            })?;
        }
        if bundle == LINK {
            self.save_url(false, None)?;
        } else {
            self.save_open_with(false, None, None)?;
        }
        Ok((done, changed))
    }

    fn save_open_with(
        &self,
        on: bool,
        types: Option<&Option<Vec<String>>>,
        no_extension: Option<bool>,
    ) -> Result<(), Refused> {
        self.save_integration(|next| {
            next.open_with.on = on;
            if let Some(n) = no_extension {
                next.open_with.no_extension = n;
            }
            if let Some(t) = types {
                next.open_with.types.clone_from(t);
            }
        })
    }

    fn save_url(&self, on: bool, outside: Option<LinkOutside>) -> Result<(), Refused> {
        self.save_integration(|next| {
            next.url.on = on;
            if let Some(o) = outside {
                next.url.outside = o;
            }
        })
    }

    fn save_integration(
        &self,
        change: impl FnOnce(&mut crate::config::IntegrationSection),
    ) -> Result<(), Refused> {
        let mut config = lock(&self.config);
        let mut next = config.clone();
        change(&mut next.integration);
        if next != *config {
            next.save(&self.layout)
                .map_err(|e| Refused("failed", format!("config.toml cannot be written: {e}")))?;
            *config = next;
        }
        Ok(())
    }

    /// The lines of `devtab doctor` about the system's entries.
    #[allow(clippy::too_many_lines)] // one line per state of each entry
    pub fn integration_checks(&self, checks: &mut Vec<Check>) {
        let shown = self.integration_shown(Vec::new(), false);
        let check = |level: &str, name: &str, detail: String| Check {
            level: level.into(),
            name: name.into(),
            detail,
        };
        let o = &shown.open_with;
        checks.push(match (o.on, o.present, o.known) {
            (false, false, _) => check(
                "ok",
                "open with",
                format!("off: {OPEN_WITH_MENU} does not list DevTab.Dev (`devtab integrate on open-with`)"),
            ),
            (false, true, _) => check(
                "warn",
                "open with",
                format!(
                    "off, but the helper is still at {}: `devtab integrate off open-with` removes it",
                    o.place
                ),
            ),
            (true, false, _) => check(
                "warn",
                "open with",
                format!(
                    "on, but the helper is gone from {}: `devtab integrate on open-with` puts it back",
                    o.place
                ),
            ),
            (true, true, Some(false)) => check(
                "warn",
                "open with",
                format!(
                    "on, the helper is at {} but the system does not know it: `devtab integrate on open-with` \
                     registers it again",
                    o.place
                ),
            ),
            (true, true, known) => check(
                "ok",
                "open with",
                format!(
                    "on: {}{}",
                    o.place,
                    if known == Some(true) {
                        ", known to the system"
                    } else {
                        "; whether the system knows it cannot be told"
                    }
                ),
            ),
        });
        let u = &shown.url;
        checks.push(match (u.on, u.present, u.known) {
            (false, false, _) => check(
                "ok",
                "links",
                "off: links devtab://file/… do not come to the companion (`devtab integrate on url`)".into(),
            ),
            (false, true, _) => check(
                "warn",
                "links",
                format!(
                    "off, but the helper of links is still at {}: `devtab integrate off url` removes it",
                    u.place
                ),
            ),
            _ if u.stopped => check(
                "warn",
                "links",
                "stopped after three cancels within ten minutes: `devtab integrate on url` turns links on again"
                    .into(),
            ),
            (true, false, _) => check(
                "warn",
                "links",
                format!(
                    "on, but the helper of links is gone from {}: `devtab integrate on url` puts it back",
                    u.place
                ),
            ),
            (true, true, Some(false)) => check(
                "warn",
                "links",
                format!(
                    "on, the helper of links is at {} but the system does not know it: `devtab integrate on url` \
                     registers it again",
                    u.place
                ),
            ),
            (true, true, known) => check(
                if u.outside == LinkOutside::Confirm && !u.can_confirm {
                    "warn"
                } else {
                    "ok"
                },
                "links",
                format!(
                    "on: {}{}; {}",
                    u.place,
                    if known == Some(true) {
                        ", known to the system"
                    } else {
                        "; whether the system knows it cannot be told"
                    },
                    match (u.outside, u.can_confirm) {
                        (LinkOutside::Refuse, _) => "a link outside the added projects is refused",
                        (LinkOutside::Confirm, true) => {
                            "a link outside the added projects asks you first, and opens read-only"
                        }
                        (LinkOutside::Confirm, false) => {
                            "outside = confirm, but this version has no window to ask in: a link outside the added \
                             projects is refused"
                        }
                    }
                ),
            ),
        });
        checks.push(match &u.other_handlers {
            Some(others) if !others.is_empty() => check(
                "warn",
                "link scheme",
                format!(
                    "other applications claim devtab:// links too ({}); which one opens a link is the system's \
                     choice",
                    others.join(", ")
                ),
            ),
            Some(_) => check(
                "ok",
                "link scheme",
                "no other application claims devtab:// links".into(),
            ),
            None => check(
                "ok",
                "link scheme",
                "whether another application claims devtab:// links cannot be told here".into(),
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_devtabd_is_found_also_when_its_program_was_replaced_while_it_runs() {
        let dir = std::env::temp_dir().join(format!("devtabd-folder-of-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let folder = devtab_companion_api::platform::canonicalize(&dir).unwrap();
        let exe = dir.join("devtabd");
        std::fs::write(&exe, "build 1").unwrap();
        assert_eq!(folder_of(&exe), Some(folder.clone()));
        // Linux's name of a program replaced under the running process: the file is gone, the folder is the same.
        std::fs::remove_file(&exe).unwrap();
        assert_eq!(folder_of(&dir.join("devtabd (deleted)")), Some(folder));
        assert_eq!(folder_of(&dir.join("gone").join("devtabd")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_placed_helper_is_the_build_when_it_has_every_file_of_the_assembled_one_byte_for_byte() {
        let dir = std::env::temp_dir().join(format!("devtabd-same-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, copy) = (dir.join("from"), dir.join("copy"));
        for root in [&from, &copy] {
            std::fs::create_dir_all(root.join("inner")).unwrap();
            std::fs::write(root.join("helper"), "build 1").unwrap();
            std::fs::write(root.join("inner/description"), "id=x").unwrap();
        }
        assert!(same_build(&from, &copy));
        // What the registration wrote into the copy is not the build's.
        std::fs::write(copy.join("note"), "keys").unwrap();
        assert!(same_build(&from, &copy));
        // Another build: other bytes, a file less, a file more in the assembled one.
        std::fs::write(from.join("helper"), "build 2").unwrap();
        assert!(!same_build(&from, &copy));
        std::fs::write(copy.join("helper"), "build 2").unwrap();
        std::fs::remove_file(copy.join("inner/description")).unwrap();
        assert!(!same_build(&from, &copy));
        std::fs::write(copy.join("inner/description"), "id=x").unwrap();
        std::fs::write(from.join("icon"), "new").unwrap();
        assert!(!same_build(&from, &copy));
        // Nothing assembled to compare with.
        assert!(!same_build(&dir.join("none"), &copy));
        // The note goes into a new copy, and nothing else of the old one; what the new copy has stays its own.
        let fresh = dir.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("helper"), "build 3").unwrap();
        std::fs::write(copy.join("dropped"), "of the old build").unwrap();
        carry_over(&copy, &fresh, &["note", "helper", "none"]).unwrap();
        assert_eq!(std::fs::read_to_string(fresh.join("note")).unwrap(), "keys");
        assert_eq!(
            std::fs::read_to_string(fresh.join("helper")).unwrap(),
            "build 3"
        );
        assert!(!fresh.join("dropped").exists() && !fresh.join("none").exists());
        assert!(!fresh.join("inner").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Linux: the placed desktop entry names the helper's place; the build's entry is compared as placing writes it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_placed_desktop_entry_is_the_build_s_when_it_differs_only_by_what_placing_writes() {
        let dir = std::env::temp_dir().join(format!("devtabd-same-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, placed) = (dir.join("from"), dir.join("applications/dev.devtab.open"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(placed.parent().unwrap()).unwrap();
        let entry = "[Desktop Entry]\nExec=devtab-open --file -- %f\nIcon=icon.png\nX-DevTab-Id=dev.devtab.open\n";
        std::fs::write(from.join(item::ENTRY_IN_ITEM), entry).unwrap();
        std::fs::write(item::helper_in(&from), "build 1").unwrap();
        let place = |from: &Path| {
            let _ = std::fs::remove_dir_all(&placed);
            copy_tree(from, &placed).unwrap();
            item::finish_placed(&placed, &placed).unwrap();
        };
        place(&from);
        let text = std::fs::read_to_string(placed.join(item::ENTRY_IN_ITEM)).unwrap();
        assert!(
            text.contains(&format!(
                "Exec={} --file",
                item::helper_in(&placed).display()
            )),
            "{text}"
        );
        assert!(same_build(&from, &placed));
        // The entry as built, not as placed: another.
        std::fs::write(placed.join(item::ENTRY_IN_ITEM), entry).unwrap();
        assert!(!same_build(&from, &placed));
        // Another build's entry (a type more), compared past the rewrite: another; placed again, the build's.
        place(&from);
        std::fs::write(
            from.join(item::ENTRY_IN_ITEM),
            format!("{entry}MimeType=text/plain;\n"),
        )
        .unwrap();
        assert!(!same_build(&from, &placed));
        place(&from);
        assert!(same_build(&from, &placed));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn types_are_extensions_or_a_name_without_one() {
        assert_eq!(type_of(Path::new("/a/notes.MD")).as_deref(), Some("md"));
        assert_eq!(
            type_of(Path::new("/a/archive.tar.gz")).as_deref(),
            Some("gz")
        );
        for none in [
            "/a/Makefile",
            "/a/.gitignore",
            "/a/.zshrc",
            "/a/LICENSE",
            "/a/id_rsa",
            "/a/x.",
        ] {
            assert_eq!(type_of(Path::new(none)), None, "{none}");
        }
        assert_eq!(
            type_of(Path::new("/a/.env.local")).as_deref(),
            Some("local")
        );
        let types: Vec<String> = DEFAULT_TYPES.iter().map(|t| (*t).to_owned()).collect();
        assert_eq!(accepts(&types, true, Path::new("/a/main.rs")), Ok(()));
        assert_eq!(
            accepts(&types, true, Path::new("/a/photo.png")),
            Err(NotAccepted::Type)
        );
        assert_eq!(
            accepts(&types, true, Path::new("/a/tool.exe")),
            Err(NotAccepted::Type)
        );
        assert_eq!(accepts(&types, true, Path::new("/h/.zshrc")), Ok(()));
        assert_eq!(
            accepts(&types, false, Path::new("/h/.zshrc")),
            Err(NotAccepted::NoExtension)
        );
        assert_eq!(
            accepts(&["*".to_owned()], false, Path::new("/a/photo.png")),
            Ok(())
        );
        assert_eq!(
            accepts(&["*".to_owned()], false, Path::new("/a/LICENSE")),
            Ok(())
        );
        assert!(DEFAULT_TYPES.iter().all(|t| valid_type(t)));
    }

    #[test]
    fn types_given_on_the_command_line_are_normalised_and_checked() {
        assert_eq!(
            normalise_types(&["md,.TXT".into(), " py ".into(), "md".into()]).unwrap(),
            Some(vec!["md".to_owned(), "txt".to_owned(), "py".to_owned()])
        );
        assert_eq!(normalise_types(&["default".into()]).unwrap(), None);
        assert!(normalise_types(&["default,md".into()]).is_err());
        assert!(normalise_types(&[String::new()]).is_err());
        for bad in ["a/b", "x y", "a\nb", "waytoolongextension1", "é"] {
            assert!(normalise_types(&[bad.to_owned()]).is_err(), "{bad}");
        }
        assert_eq!(
            normalise_types(&["*".into()]).unwrap(),
            Some(vec!["*".to_owned()])
        );
    }

    #[test]
    fn the_record_of_a_later_version_keeps_what_it_says() {
        let dir = std::env::temp_dir().join(format!("devtabd-record-later-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("integration.json");
        let mut record = Record {
            version: RECORD_VERSION,
            ..Record::default()
        };
        *record.slot(LINK) = Some(Placed {
            item: dir.join("Helper"),
            created: vec![dir.clone()],
            registered: true,
            other: serde_json::Map::new(),
        });
        let mut file = serde_json::to_value(&record).unwrap();
        file["later"] = serde_json::json!({"item": "x"});
        for (_, slot) in file.as_object_mut().unwrap() {
            if slot.get("item").is_some_and(|i| i != "x") {
                slot["later"] = serde_json::json!(1);
            }
        }
        std::fs::write(&path, file.to_string()).unwrap();
        let read = Record::load(&path);
        assert_eq!(read.get(LINK).unwrap().item, dir.join("Helper"));
        read.save(&path).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, file);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
