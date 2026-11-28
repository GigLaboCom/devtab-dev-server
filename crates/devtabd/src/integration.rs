//! The system's entries (`devtab integrate on|off|status`): today "Open With". Turning it on copies the assembled
//! helper — the application bundle `helpers.noindex/DevTab.Dev Open.app` next to `devtabd` — to its place under the home folder
//! (`sys::integration::PLACE_IN_HOME`) and registers it with the system; turning it off unregisters it and removes
//! exactly what `on` put there, as `integration.json` recorded it. The system's defaults are never changed: the
//! bundle declares its document types with the rank `Alternate`.
//!
//! What the system is asked to do goes through [`IntegrationSystem`]: the roots (the home folder, the folder of the
//! assembled helper) and the registrar. The real one registers only in a release build; a debug build (the tests,
//! the development passes) registers nothing unless `DEVTAB_REGISTRAR` names a stand-in program, so that it never
//! tells the machine's Launch Services anything.
//!
//! Which files "Open With" opens is the supervisor's: a file whose type is not in `[integration.open_with] types`
//! is refused in a sentence (the bundle's document types are fixed when it is signed).

use crate::state::{Supervisor, lock};
use crate::sys::{self, Registrar, integration as item};
use devtab_companion_api::admin::{Check, IntegrationEntry, IntegrationShown, OpenWithShown};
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

/// Where the integration part looks: the home folder (where the helper goes) and the folder holding the assembled
/// helper (next to `devtabd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationRoots {
    pub home: PathBuf,
    pub source: Option<PathBuf>,
}

impl IntegrationRoots {
    /// Where the helper goes.
    pub fn place(&self) -> PathBuf {
        self.home.join(item::PLACE_IN_HOME)
    }

    /// The helper's bundle at its place.
    pub fn placed(&self) -> PathBuf {
        self.place().join(item::OPEN_WITH_ITEM)
    }

    /// The assembled helper, when it is there and is the companion's.
    pub fn assembled(&self) -> Option<PathBuf> {
        let source = self
            .source
            .as_ref()?
            .join(item::ASSEMBLED_IN)
            .join(item::OPEN_WITH_ITEM);
        (item::item_id(&source).as_deref() == Some(item::OPEN_WITH_ID)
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

/// The system's own: the person's home folder, the folder of the running `devtabd`, Launch Services in a release
/// build.
pub struct RealIntegration {
    pub home: PathBuf,
}

impl IntegrationSystem for RealIntegration {
    fn roots(&self) -> IntegrationRoots {
        IntegrationRoots {
            home: self.home.clone(),
            source: std::env::current_exe()
                .ok()
                .and_then(|e| std::fs::canonicalize(e).ok())
                .and_then(|e| e.parent().map(Path::to_path_buf)),
        }
    }

    fn registrar(&self) -> Arc<dyn Registrar> {
        if cfg!(debug_assertions) {
            return match std::env::var_os("DEVTAB_REGISTRAR") {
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
/// known <item>` (for `known`: exit 0 yes, 1 no, anything else "cannot tell").
pub struct CommandRegistrar(pub OsString);

impl CommandRegistrar {
    fn run(&self, what: &str, item: &Path) -> io::Result<std::process::ExitStatus> {
        std::process::Command::new(&self.0)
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
}

/// What `on` put into the system, as recorded in `integration.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_with: Option<Placed>,
}

/// The helper `on` copied: where, the folders it made for it (outermost first), and whether it registered it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    pub item: PathBuf,
    #[serde(default)]
    pub created: Vec<PathBuf>,
    pub registered: bool,
}

impl Record {
    pub fn load(path: &Path) -> Record {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Record>(&t).ok())
            .filter(|r| r.version == RECORD_VERSION)
            .unwrap_or(Record {
                version: RECORD_VERSION,
                open_with: None,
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
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    std::fs::DirBuilder::new().mode(0o755).create(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            let mode = entry.metadata()?.permissions().mode() & 0o755;
            let mut src = sys::open_read_nofollow(&entry.path())?;
            let mut dst = sys::create_new_nofollow(&target, 0o600)?;
            io::copy(&mut src, &mut dst)?;
            dst.set_permissions(std::fs::Permissions::from_mode(mode))?;
        } else {
            return Err(io::Error::other(
                "the assembled helper holds a symlink or a special file",
            ));
        }
    }
    Ok(())
}

/// Removes a bundle only when it is the companion's helper (its `Info.plist` says so, and it is no symlink).
fn remove_ours(item_path: &Path) -> io::Result<bool> {
    if item::item_id(item_path).as_deref() != Some(item::OPEN_WITH_ID) {
        return Ok(false);
    }
    std::fs::remove_dir_all(item_path)?;
    Ok(true)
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

    /// Where the helper is now: the one `on` recorded, else its usual place.
    fn placed_item(&self, roots: &IntegrationRoots) -> PathBuf {
        Record::load(&self.layout.integration())
            .open_with
            .map_or_else(|| roots.placed(), |p| p.item)
    }

    /// The executables `open.sock` accepts besides the ones next to `devtabd`: the helper `on` placed.
    pub fn placed_helper(&self) -> PathBuf {
        let roots = self.integration_system().roots();
        item::helper_in(&self.placed_item(&roots))
    }

    /// `devtab integrate status`, and the state after `on` and `off`.
    pub fn integration_shown(&self, done: Vec<String>, changed: bool) -> IntegrationShown {
        let system = self.integration_system();
        let roots = system.roots();
        let placed = self.placed_item(&roots);
        let present = item::item_id(&placed).as_deref() == Some(item::OPEN_WITH_ID);
        let (on, default_types, when_closed) = {
            let config = lock(&self.config);
            (
                config.integration.open_with.on,
                config.integration.open_with.types.is_none(),
                config.integration.when_closed,
            )
        };
        IntegrationShown {
            when_closed,
            open_with: OpenWithShown {
                on,
                place: self.display(&placed),
                present,
                known: if present {
                    system.registrar().known(&placed)
                } else {
                    None
                },
                types: self.open_with_types(),
                default_types,
                no_extension: self.open_with_no_extension(),
                source: roots.assembled().map(|s| self.display(&s)),
            },
            done,
            changed,
        }
    }

    /// `devtab integrate on <entry> [--types …]`.
    #[allow(clippy::too_many_lines)] // the steps of turning it on, in their order, each undone when a later one fails
    pub fn integrate_on(
        &self,
        entry: IntegrationEntry,
        types: Option<&[String]>,
        no_extension: Option<bool>,
    ) -> Result<IntegrationShown, Refused> {
        if entry == IntegrationEntry::Url {
            return Err(Refused("refused", url_later()));
        }
        let types = types
            .map(normalise_types)
            .transpose()
            .map_err(|m| Refused("invalid-params", m))?;
        let system = self.integration_system();
        let roots = system.roots();
        let source = roots.assembled().ok_or_else(|| {
            Refused(
                "not-found",
                format!(
                    "the assembled helper {}/{} is not next to devtabd{}; a development install puts it there \
                     (packaging/install-dev.sh)",
                    item::ASSEMBLED_IN,
                    item::OPEN_WITH_ITEM,
                    roots.source.as_ref().map(|s| format!(" ({})", self.display(s))).unwrap_or_default()
                ),
            )
        })?;
        let place = roots.place();
        let placed = roots.placed();
        if std::fs::symlink_metadata(&placed).is_ok()
            && item::item_id(&placed).as_deref() != Some(item::OPEN_WITH_ID)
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
        let mut created = record
            .open_with
            .as_ref()
            .map(|p| p.created.clone())
            .unwrap_or_default();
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
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .mode(0o755)
                .create(dir)
                .map_err(failed)?;
            if !created.contains(dir) {
                created.push(dir.clone());
            }
        }
        let fresh = place.join(format!(".{}.devtab-new", item::OPEN_WITH_ITEM));
        let old = place.join(format!(".{}.devtab-old", item::OPEN_WITH_ITEM));
        for stale in [&fresh, &old] {
            if std::fs::symlink_metadata(stale).is_ok() {
                std::fs::remove_dir_all(stale).map_err(failed)?;
            }
        }
        let copied = copy_tree(&source, &fresh).and_then(|()| {
            let replaced = std::fs::symlink_metadata(&placed).is_ok();
            if replaced {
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
        done.push(
            "Registered it with the system: Finder's Open With lists DevTab.Dev for text and source files; the \
             system's default applications do not change."
                .into(),
        );
        record.version = RECORD_VERSION;
        record.open_with = Some(Placed {
            item: placed.clone(),
            created,
            registered: true,
        });
        record
            .save(&self.layout.integration())
            .map_err(|e| Refused("failed", format!("integration.json cannot be written: {e}")))?;
        self.save_open_with(true, types.as_ref(), no_extension)?;
        if let Some(t) = &types {
            done.push(match t {
                Some(list) => format!("It accepts these file types: {}.", list.join(", ")),
                None => "It accepts the default file types again.".into(),
            });
        }
        match no_extension {
            Some(true) => done.push(
                "It accepts files without an extension (.zshrc, LICENSE); the rules of places decide how they open."
                    .into(),
            ),
            Some(false) => done.push("It refuses files without an extension (.zshrc, LICENSE).".into()),
            None => {}
        }
        Ok(self.integration_shown(done, true))
    }

    /// `devtab integrate off <entry>`: undoes what `on` recorded (or, without a record, removes the companion's
    /// helper from its usual place).
    pub fn integrate_off(&self, entry: IntegrationEntry) -> Result<IntegrationShown, Refused> {
        if entry == IntegrationEntry::Url {
            return Err(Refused("refused", url_later()));
        }
        let system = self.integration_system();
        let roots = system.roots();
        let mut record = Record::load(&self.layout.integration());
        let placed = record.open_with.clone().unwrap_or_else(|| Placed {
            item: roots.placed(),
            created: Vec::new(),
            registered: true,
        });
        let mut done = Vec::new();
        let ours = item::item_id(&placed.item).as_deref() == Some(item::OPEN_WITH_ID);
        if ours || record.open_with.is_some() {
            if placed.registered {
                match system.registrar().unregister(&placed.item) {
                    Ok(()) => done.push(format!(
                        "Unregistered the helper {}: Finder's Open With no longer lists DevTab.Dev.",
                        self.display(&placed.item)
                    )),
                    Err(e) => done.push(format!(
                        "The system did not unregister the helper ({e}); removing it is enough, the system forgets a \
                         removed application."
                    )),
                }
            }
            match remove_ours(&placed.item) {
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
                }
            }
        }
        let changed = !done.is_empty() || lock(&self.config).integration.open_with.on;
        if done.is_empty() {
            done.push("Open With was off: nothing of the companion was in the system.".into());
        }
        if record.open_with.take().is_some() {
            record.save(&self.layout.integration()).map_err(|e| {
                Refused("failed", format!("integration.json cannot be written: {e}"))
            })?;
        }
        self.save_open_with(false, None, None)?;
        Ok(self.integration_shown(done, changed))
    }

    fn save_open_with(
        &self,
        on: bool,
        types: Option<&Option<Vec<String>>>,
        no_extension: Option<bool>,
    ) -> Result<(), Refused> {
        let mut config = lock(&self.config);
        let mut next = config.clone();
        next.integration.open_with.on = on;
        if let Some(n) = no_extension {
            next.integration.open_with.no_extension = n;
        }
        if let Some(t) = types {
            next.integration.open_with.types.clone_from(t);
        }
        if next != *config {
            next.save(&self.layout)
                .map_err(|e| Refused("failed", format!("config.toml cannot be written: {e}")))?;
            *config = next;
        }
        Ok(())
    }

    /// The lines of `devtab doctor` about the system's entries.
    pub fn integration_checks(&self, checks: &mut Vec<Check>) {
        let shown = self.integration_shown(Vec::new(), false).open_with;
        let check = |level: &str, detail: String| Check {
            level: level.into(),
            name: "open with".into(),
            detail,
        };
        checks.push(match (shown.on, shown.present, shown.known) {
            (false, false, _) => check(
                "ok",
                "off: Finder's Open With does not list DevTab.Dev (`devtab integrate on open-with`)".into(),
            ),
            (false, true, _) => check(
                "warn",
                format!(
                    "off, but the helper is still at {}: `devtab integrate off open-with` removes it",
                    shown.place
                ),
            ),
            (true, false, _) => check(
                "warn",
                format!(
                    "on, but the helper is gone from {}: `devtab integrate on open-with` puts it back",
                    shown.place
                ),
            ),
            (true, true, Some(false)) => check(
                "warn",
                format!(
                    "on, the helper is at {} but the system does not know it: `devtab integrate on open-with` \
                     registers it again",
                    shown.place
                ),
            ),
            (true, true, known) => check(
                "ok",
                format!(
                    "on: {}{}",
                    shown.place,
                    if known == Some(true) { ", known to the system" } else { "; whether the system knows it cannot be told" }
                ),
            ),
        });
    }
}

/// The one sentence about links.
fn url_later() -> String {
    "Links (the companion's own URL scheme) come in a later version; only `open-with` can be turned on or off now."
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
