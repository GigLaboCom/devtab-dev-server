//! Open files: one file outside the added projects that a person opened (`devtab open`, or "Open With" through
//! the helper on `open.sock`), that a link named and the person confirmed (read-only, `crate::links`), or that the
//! person clicked in the output of a terminal of the page (read-only, `terminal.openPath`). The
//! supervisor keeps the list (`open-files.json`, 0600), the openings waiting for a page (tokens, in
//! memory) and writes the files itself — never the server, which is not opened on the file's folder. For an open
//! file nothing else is touched: no git, no hook, no listing of its folder, no other file read (not even an
//! `.editorconfig`), nothing created, renamed or deleted but the temporary file of a write, renamed over the file.
//!
//! Rules: at most `limits.maxOpenFiles` files (opening one more drops the one opened longest ago); a file not opened
//! again for `limits.openFileIdleMs` is dropped; a file replaced by another inode, moved, or become a symlink falls
//! to read-only (`replaced`) until a person opens it again; the places are judged by `policy::places`. Tokens are
//! 128 random bits, claimed once, within `limits.openTokenMs`, by a page of the extension they were first given to
//! (or whose page the browser was started on, `crate::browser`). An opening no connected page takes starts the
//! browser, or only tells the person (`[integration] when_closed`).
//!
//! A scratch the person made or opened from the terminal or the menu bar is an opening too (`Target::Scratch`), but
//! only for a page that claims scratches (`page.activity.opens`): it waits five seconds for that page's claim and is
//! taken back then; without such a page the browser is started on the scratch's address (`Supervisor::show_scratch`).

use crate::policy::places::{self, Decision, Entry, Facts, Place, PlaceRules};
use crate::profiles::{Holder, Thing};
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::Opened;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::later::Listed;
use devtab_companion_api::methods::{FileMode, OpenedVia, ReadReason};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

const STORE_VERSION: u32 = 1;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Whether `id` has the shape of an open file's id: `f_` and 10 base32 characters.
pub fn valid_id(id: &str) -> bool {
    id.len() == 12
        && id.starts_with("f_")
        && id[2..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// Whether `token` has the shape of a token: 32 lowercase hexadecimal characters.
pub fn valid_token(token: &str) -> bool {
    token.len() == 32
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `n` random bytes from the system's random source, in hexadecimal.
pub fn random_hex(n: usize) -> io::Result<String> {
    let mut bytes = vec![0u8; n];
    crate::sys::random_bytes(&mut bytes)
        .ok_or_else(|| io::Error::other("the system gave no random bytes"))?;
    Ok(devtab_server_client::pin::hex(&bytes))
}

/// One open file, as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub id: String,
    /// The canonical path.
    pub path: PathBuf,
    /// The identity of the file the person opened (or the companion last wrote).
    pub dev: u64,
    pub ino: u64,
    /// What the person's opening gave: `edit`, or `read` with `reason`.
    pub mode: FileMode,
    #[serde(default)]
    pub reason: Option<ReadReason>,
    /// A secret place.
    #[serde(default)]
    pub secret: bool,
    /// A file that runs by itself.
    #[serde(default)]
    pub executes: bool,
    pub via: OpenedVia,
    /// When a person last opened it.
    pub opened_ms: u64,
}

impl FileEntry {
    /// The mode now: what the opening gave, lowered by a secret's name (the person may have added a pattern since
    /// the opening) and by the setting for files that run by themselves. An exception added since does not raise a
    /// file opened read-only: that takes a new opening.
    pub fn effective(
        &self,
        executes: FileMode,
        secrets: &crate::policy::secrets::SecretNames,
    ) -> (FileMode, Option<ReadReason>) {
        if self.mode == FileMode::Read {
            (FileMode::Read, self.reason)
        } else if secrets.is_secret(&self.name()) {
            (FileMode::Read, Some(ReadReason::Secret))
        } else if self.executes && executes == FileMode::Read {
            (FileMode::Read, Some(ReadReason::Executes))
        } else {
            (FileMode::Edit, None)
        }
    }

    /// A secret place when opened, or a secret's name now.
    pub fn is_secret(&self, secrets: &crate::policy::secrets::SecretNames) -> bool {
        self.secret || secrets.is_secret(&self.name())
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned())
    }

    /// Whether the file at the path is still the one opened: a regular file with the same volume and inode, at a
    /// path that is still canonical (no folder on the way became a symlink, nothing moved).
    pub fn still_there(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|m| {
            m.file_type().is_file() && crate::sys::file_id(&self.path, &m) == (self.dev, self.ino)
        }) && devtab_companion_api::platform::canonicalize(&self.path).is_ok_and(|c| c == self.path)
    }
}

/// `open-files.json`. An entry with anything this version does not know is not offered to the page — it may be a
/// restriction — and stays in the file.
#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    files: Listed<FileEntry>,
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// What an opening shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An open file of its own.
    File(String),
    /// A file inside an added project, by the project's id and the canonical project-relative path.
    Project { id: String, rel: String },
    /// A scratch on disk, by its id: given only to a page that claims scratches (`page.activity.opens`).
    Scratch(String),
}

impl Target {
    /// What a browser profile must hold to be shown it; `None`: any page may (an open file belongs to no profile).
    pub fn held(&self) -> Option<(Thing, &str)> {
        match self {
            Target::File(_) => None,
            Target::Project { id, .. } => Some((Thing::Project, id)),
            Target::Scratch(id) => Some((Thing::Scratch, id)),
        }
    }
}

/// An opening waiting for a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub token: String,
    pub target: Target,
    pub created_ms: u64,
    /// The origin of the extension it was first given to; `None`: given to no page yet. A connection whose origin the
    /// relay did not name is given nothing.
    pub origin: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// A page asked for it itself (`terminal.openPath`): its browser is in front already.
    pub by_page: bool,
}

#[derive(Default)]
struct State {
    loaded: bool,
    files: Listed<FileEntry>,
    /// Keys of a later version in the file, kept.
    other: serde_json::Map<String, serde_json::Value>,
    pending: Vec<Pending>,
    /// When the recent openings were made (for `limits.opensPerTenSeconds`).
    opens: VecDeque<u64>,
    /// The same for links, counted apart: a page that sends links in a loop does not hold up a person's openings.
    link_opens: VecDeque<u64>,
    /// The same for what the person clicked in a terminal's output (`terminal.openPath`, `terminal.openAddress`),
    /// counted apart from both.
    page_opens: VecDeque<u64>,
}

/// Whose openings an opening counts with against `limits.opensPerTenSeconds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// A person's: `devtab open`, "Open With".
    Person,
    /// A link's (`devtab://`).
    Link,
    /// A click in a terminal's output, asked by the page (`terminal.openPath`, `terminal.openAddress`).
    TerminalPage,
}

/// The open files and the openings waiting for a page.
pub struct OpenFiles {
    path: PathBuf,
    state: Mutex<State>,
    /// Told when an opening is claimed (a scratch's opening waits for its claim).
    claimed: Condvar,
}

/// How often a wait for a claim looks at the clock meanwhile (a claim itself wakes it at once).
const CLAIM_LOOK_MS: u64 = 50;

/// Why a write did not replace the file.
#[derive(Debug)]
pub enum NotReplaced {
    /// The file's bytes changed since they were compared.
    Changed,
    /// The file at the path is no longer the one opened.
    Replaced,
    Io(io::Error),
}

impl OpenFiles {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(State::default()),
            claimed: Condvar::new(),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut state = lock(&self.state);
        if !state.loaded {
            state.loaded = true;
            (state.files, state.other) = std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|t| serde_json::from_str::<Stored>(&t).ok())
                .filter(|s| s.version == STORE_VERSION)
                .map_or_default(|s| (s.files, s.other));
            state
                .files
                .retain(|f| valid_id(&f.id) && f.path.is_absolute());
        }
        f(&mut state)
    }

    fn persist(&self, state: &mut State) {
        // A file opened again by the person is this version's entry now.
        let State { files, .. } = state;
        let opened: Vec<String> = files
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect();
        files.later.retain(|raw| {
            let path = raw.get("path").and_then(serde_json::Value::as_str);
            !opened.iter().any(|o| Some(o.as_str()) == path)
        });
        let stored = Stored {
            version: STORE_VERSION,
            files: state.files.clone(),
            other: state.other.clone(),
        };
        if let Ok(text) = serde_json::to_string_pretty(&stored) {
            let _ = crate::dirs::write_private(&self.path, text.as_bytes());
        }
    }

    /// One open file.
    pub fn get(&self, id: &str) -> Option<FileEntry> {
        self.with(|s| s.files.iter().find(|f| f.id == id).cloned())
    }

    /// The open file at a canonical path.
    pub fn at(&self, path: &Path) -> Option<FileEntry> {
        self.with(|s| s.files.iter().find(|f| f.path == path).cloned())
    }

    /// Every open file, the most recently opened first (of two opened at the same moment, the later one: the list
    /// keeps the order of the openings).
    pub fn list(&self) -> Vec<FileEntry> {
        let mut files = self.with(|s| s.files.to_vec());
        files.sort_by_key(|f| f.opened_ms);
        files.reverse();
        files
    }

    /// Changes one open file, if it is still in the list.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut FileEntry)) -> Option<FileEntry> {
        self.with(|s| {
            let entry = s.files.iter_mut().find(|f| f.id == id)?;
            change(entry);
            let out = entry.clone();
            self.persist(s);
            Some(out)
        })
    }

    /// Removes open files and the openings that show them; returns the ones removed.
    fn remove(&self, which: impl Fn(&FileEntry) -> bool) -> Vec<FileEntry> {
        self.with(|s| {
            let (gone, kept): (Vec<FileEntry>, Vec<FileEntry>) =
                s.files.drain(..).partition(|f| which(f));
            *s.files = kept;
            s.pending.retain(
                |p| !matches!(&p.target, Target::File(id) if gone.iter().any(|g| &g.id == id)),
            );
            if !gone.is_empty() {
                self.persist(s);
            }
            gone
        })
    }

    /// Whether an opening is still waiting for a page.
    pub fn is_pending(&self, token: &str) -> bool {
        self.with(|s| s.pending.iter().any(|p| p.token == token))
    }

    /// Binds a waiting opening given to no page yet to the extension whose page the browser is started on.
    pub fn bind_origin(&self, token: &str, origin: &str) {
        self.with(|s| {
            if let Some(p) = s
                .pending
                .iter_mut()
                .find(|p| p.token == token && p.origin.is_none())
            {
                p.origin = Some(origin.to_owned());
            }
        });
    }

    /// Waits until the opening `token` is no longer waiting (claimed) or the clock reaches `until`; true when it was
    /// claimed. The time is the supervisor's clock: a still test clock ends the wait only by a claim.
    pub fn wait_claimed(&self, token: &str, clock: &dyn crate::clock::Clock, until: u64) -> bool {
        let mut state = lock(&self.state);
        loop {
            if !state.pending.iter().any(|p| p.token == token) {
                return true;
            }
            if clock.now_ms() >= until {
                return false;
            }
            state = self
                .claimed
                .wait_timeout(state, std::time::Duration::from_millis(CLAIM_LOOK_MS))
                .map_or_else(|e| e.into_inner().0, |(g, _)| g);
        }
    }

    /// Takes back an opening no page claimed; false when it was claimed meanwhile (or is gone).
    pub fn take_back(&self, token: &str) -> bool {
        self.with(|s| {
            let before = s.pending.len();
            s.pending.retain(|p| p.token != token);
            s.pending.len() != before
        })
    }

    /// The openings still waiting (those older than `token_ms` are dropped).
    fn prune_pending(state: &mut State, now: u64, token_ms: u64) {
        state
            .pending
            .retain(|p| now.saturating_sub(p.created_ms) < token_ms);
    }
}

/// The text of an open file's bytes: UTF-8, else `windows-1252`; `\n` line ends, no byte order mark. The second
/// value says whether it was UTF-8.
pub fn text_of(bytes: &[u8]) -> (String, bool) {
    crate::api::history::copy_text(bytes)
}

/// `text` (with `\n` line ends) as the bytes of a file that held `original`: its byte order mark kept, CRLF when
/// most of its line ends were CRLF.
pub fn encode_like(text: &str, original: &[u8]) -> Vec<u8> {
    let (mut crlf, mut lf) = (0usize, 0usize);
    for (i, &b) in original.iter().enumerate() {
        if b == b'\n' {
            if i > 0 && original[i - 1] == b'\r' {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    let mut out = Vec::with_capacity(text.len() + 3);
    if original.starts_with(BOM) {
        out.extend_from_slice(BOM);
    }
    if crlf > lf {
        out.extend_from_slice(text.replace('\n', "\r\n").as_bytes());
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    out
}

/// The bytes of a regular file, read without following a symlink: `too-large` above `max`, `binary` with a NUL in
/// the first `sniff` bytes.
pub fn read_text_bytes(path: &Path, max: u64, sniff: u64) -> Result<Vec<u8>, ErrorBody> {
    let bytes = crate::api::files::read_bytes(path, max)?;
    if bytes.len() as u64 > max {
        let size = std::fs::metadata(path).map_or(bytes.len() as u64, |m| m.len());
        return Err(crate::api::files::too_large(size, max));
    }
    let sniffed = usize::try_from(sniff).unwrap_or(usize::MAX);
    if bytes.iter().take(sniffed).any(|&b| b == 0) {
        return Err(crate::api::files::binary(bytes.len() as u64));
    }
    Ok(bytes)
}

/// Whether the person may write the file at `path`: their own, with the owner's write permission
/// (`sys::writable_by_me`).
pub fn writable(path: &Path, meta: &std::fs::Metadata) -> bool {
    crate::sys::writable_by_me(path, meta)
}

/// Writes `bytes` over the open file at `path` the way a text editor saves: into a new temporary file beside it
/// (never over anything, never through a symlink), with the file's permissions; then one more look that the file
/// is still the one opened (`id`, a regular file) and still holds `expected`; then the temporary file is renamed
/// over it. Returns the new file's volume and inode.
pub fn replace(
    path: &Path,
    id: (u64, u64),
    expected: &[u8],
    bytes: &[u8],
    max: u64,
) -> Result<(u64, u64), NotReplaced> {
    let same = || {
        std::fs::symlink_metadata(path)
            .ok()
            .filter(|m| m.file_type().is_file() && crate::sys::file_id(path, m) == id)
    };
    let meta = same().ok_or(NotReplaced::Replaced)?;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(NotReplaced::Replaced);
    };
    let suffix = random_hex(8).map_err(NotReplaced::Io)?;
    let tmp = dir.join(format!(".{}.devtab-{suffix}.tmp", name.to_string_lossy()));
    let written = (|| -> io::Result<()> {
        let mut f = crate::sys::create_new_nofollow(&tmp, 0o600)?;
        f.write_all(bytes)?;
        crate::sys::keep_permissions(&f, &meta)?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(NotReplaced::Io(e));
    }
    // The last look before the rename; what changes between it and the rename is the remaining race.
    let unchanged = crate::api::files::read_bytes(path, max).is_ok_and(|b| b == expected);
    if same().is_none() || !unchanged {
        let _ = std::fs::remove_file(&tmp);
        return Err(if same().is_none() {
            NotReplaced::Replaced
        } else {
            NotReplaced::Changed
        });
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(NotReplaced::Io(e));
    }
    let after = std::fs::symlink_metadata(path).map_err(NotReplaced::Io)?;
    Ok(crate::sys::file_id(path, &after))
}

/// An opening a person made, and what it needs: the path as given, a line and column to show, whether they asked
/// for read-only, how it came, and what to call once the opening is made (before a page is told).
#[derive(Clone, Copy)]
pub struct PersonOpening<'a> {
    pub given: &'a Path,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub read_only: bool,
    pub via: OpenedVia,
    pub ready: &'a dyn Fn(&Target),
}

/// What an opening did.
pub struct OpenOutcome {
    pub answer: Opened,
    /// The journal's line: the file's id (or the project's) and the detail.
    pub file: Option<String>,
    pub project: Option<String>,
    pub detail: Value,
}

fn refused(code: ErrorCode, message: &str) -> ErrorBody {
    ErrorBody::new(code, message)
}

pub(crate) fn mode_name(mode: FileMode) -> &'static str {
    match mode {
        FileMode::Edit => "edit",
        FileMode::Read => "read",
    }
}

/// A reason as the API names it.
pub fn reason_name(reason: ReadReason) -> &'static str {
    match reason {
        ReadReason::Secret => "secret",
        ReadReason::Executes => "executes",
        ReadReason::Remote => "remote",
        ReadReason::NotUtf8 => "not-utf8",
        ReadReason::ReadOnlyFile => "read-only-file",
        ReadReason::Requested => "requested",
        ReadReason::Replaced => "replaced",
    }
}

pub fn via_name(via: OpenedVia) -> &'static str {
    match via {
        OpenedVia::OpenWith => "open-with",
        OpenedVia::Terminal => "terminal",
        OpenedVia::Link => "link",
        OpenedVia::TerminalPage => "terminal-page",
    }
}

impl Supervisor {
    /// The setting for open files that run by themselves.
    pub fn executes_policy(&self) -> FileMode {
        lock(&self.config).files.in_effect()
    }

    /// The mode of an open file now ([`FileEntry::effective`] under the settings of `config.toml`).
    pub fn file_mode(&self, entry: &FileEntry) -> (FileMode, Option<ReadReason>) {
        let config = lock(&self.config);
        entry.effective(config.files.in_effect(), &config.secrets.effective())
    }

    /// An open file, after checking that it is still the one opened: one replaced, moved or become a symlink falls
    /// to read-only (`replaced`) here.
    pub fn open_file(&self, id: &str) -> Option<FileEntry> {
        let entry = self.open_files.get(id)?;
        if entry.mode == FileMode::Edit && !entry.still_there() {
            return self.demote_replaced(&entry);
        }
        Some(entry)
    }

    /// Lowers an open file to read-only because the file at its path is no longer the one opened.
    pub fn demote_replaced(&self, entry: &FileEntry) -> Option<FileEntry> {
        tracing::info!("an open file was replaced, moved or became a symlink: it is read-only now");
        self.journal.record_file(
            "companion",
            "openFile.demote",
            Some(&entry.id),
            "ok",
            0,
            Some(json!({"reason": "replaced"})),
        );
        self.open_files.update(&entry.id, |e| {
            e.mode = FileMode::Read;
            e.reason = Some(ReadReason::Replaced);
        })
    }

    /// Every open file, the most recently opened first, each checked as [`Self::open_file`] checks it.
    pub fn open_file_list(&self) -> Vec<FileEntry> {
        self.prune_open_files();
        self.open_files
            .list()
            .into_iter()
            .filter_map(|f| self.open_file(&f.id))
            .collect()
    }

    /// Forgets open files: the page loses its right to them, their openings and the companion's copies of them go.
    pub fn forget_open_files(
        &self,
        channel: &'static str,
        why: &str,
        which: impl Fn(&FileEntry) -> bool,
    ) -> Vec<FileEntry> {
        let gone = self.open_files.remove(which);
        for f in &gone {
            self.sessions.forget(&f.id, "");
            if self.snapshots.remove_project(&f.id).is_err() {
                tracing::warn!("the copies of a forgotten open file could not be removed");
            }
            self.journal.record_file(
                channel,
                "openFile.forget",
                Some(&f.id),
                "ok",
                0,
                Some(json!({"why": why})),
            );
        }
        gone
    }

    /// Drops the open files not opened again for `limits.openFileIdleMs`.
    pub fn prune_open_files(&self) {
        let now = self.clock.now_ms();
        let idle = self.limits.open_file_idle_ms;
        self.forget_open_files("companion", "idle", |f| {
            now.saturating_sub(f.opened_ms) > idle
        });
    }

    /// `devtab open`: a person opened a file from the terminal.
    pub fn open_from_terminal(
        &self,
        given: &Path,
        line: Option<u32>,
        column: Option<u32>,
        read_only: bool,
    ) -> Result<OpenOutcome, ErrorBody> {
        self.open_by_person(&PersonOpening {
            given,
            line,
            column,
            read_only,
            via: OpenedVia::Terminal,
            ready: &|_| {},
        })
    }

    /// "Open With": the helper on `open.sock` handed over a path from the system. The path is checked again, the
    /// file's type must be one `[integration.open_with] types` accepts, then it opens as `devtab open` would (a
    /// person's own act: editable unless the place forbids). `ready` gets the bundle identifier of the browser the
    /// page is expected in, once the opening is made and before a page is told or a browser started. Refused: the
    /// code and the sentence.
    pub fn open_from_system(
        &self,
        raw: &str,
        ready: &dyn Fn(Option<String>),
    ) -> Result<OpenOutcome, (String, String)> {
        let refused = |code: &str, message: &str| (code.to_owned(), message.to_owned());
        devtab_companion_api::open::check_path(raw).map_err(|m| refused("invalid-params", m))?;
        let given = Path::new(raw);
        if let Ok(canonical) = devtab_companion_api::platform::canonicalize(given)
            && std::fs::metadata(&canonical).is_ok_and(|m| m.is_file())
            && let Err(why) = crate::integration::accepts(
                &self.open_with_types(),
                self.open_with_no_extension(),
                &canonical,
            )
        {
            let message = match why {
                crate::integration::NotAccepted::Type => format!(
                    "{} is not a type of file Open With opens here (`devtab integrate on open-with --types …` \
                     changes the types)",
                    self.display(&canonical)
                ),
                crate::integration::NotAccepted::NoExtension => format!(
                    "{} has no file name extension, and Open With opens such files only after `devtab integrate on \
                     open-with --no-extension accept`",
                    self.display(&canonical)
                ),
            };
            return Err(refused("not-accepted", &message));
        }
        self.open_by_person(&PersonOpening {
            given,
            line: None,
            column: None,
            read_only: false,
            via: OpenedVia::OpenWith,
            ready: &|target| ready(self.activation_target(target)),
        })
        .map_err(|e| (e.code.as_str().to_owned(), e.message))
    }

    /// The bundle identifier of the browser an opening's page is expected in: the one the browser part would
    /// start for it, else the one set.
    pub fn activation_target(&self, target: &Target) -> Option<String> {
        let kind = self
            .choose_browser_for(target.held())
            .ok()
            .and_then(|r| r.choice.ok())
            .map(|c| c.kind)
            .or(self
                .firefox
                .setting()
                .map(|_| devtab_companion_api::admin::BrowserKind::Firefox))
            .or(lock(&self.config).browser.kind)?;
        Some(crate::sys::browsers::bundle_id(kind).to_owned())
    }

    /// An opening a person made: from the terminal or through "Open With".
    #[allow(clippy::too_many_lines)] // the opening's checks in their order
    pub fn open_by_person(&self, o: &PersonOpening) -> Result<OpenOutcome, ErrorBody> {
        let PersonOpening {
            given,
            line,
            column,
            read_only,
            via,
            ready,
        } = *o;
        let no_file = || refused(ErrorCode::NotFound, "no such file");
        if !given.is_absolute() {
            return Err(no_file());
        }
        std::fs::symlink_metadata(given).map_err(|_| no_file())?;
        let canonical =
            devtab_companion_api::platform::canonicalize(given).map_err(|_| no_file())?;
        let meta = std::fs::symlink_metadata(&canonical).map_err(|_| no_file())?;
        if !meta.file_type().is_file() {
            return Err(refused(
                ErrorCode::NotFound,
                "only a regular file can be opened (not a folder or a device)",
            ));
        }
        let now = self.clock.now_ms();
        self.prune_open_files();
        self.room_for_an_opening(now, Counted::Person, true)?;
        let display = self.display(&canonical);
        if let Some((project, rel)) = self.project_holding(&canonical)? {
            return self.open_project_file(project, rel, display, (line, column), via, ready, now);
        }
        let bytes = read_text_bytes(
            &canonical,
            self.limits.max_text_bytes,
            self.limits.binary_sniff_bytes,
        )
        .map_err(|e| match e.code {
            ErrorCode::TooLarge => refused(
                ErrorCode::TooLarge,
                "the file is larger than the page opens (5 MiB of text)",
            )
            .with_data(e.data.unwrap_or(Value::Null)),
            ErrorCode::Binary => refused(
                ErrorCode::Binary,
                "the file is binary; the page opens text files only",
            )
            .with_data(e.data.unwrap_or(Value::Null)),
            _ => no_file(),
        })?;
        let home = devtab_companion_api::platform::canonicalize(&self.layout.home)
            .unwrap_or(self.layout.home.clone());
        let state = devtab_companion_api::platform::canonicalize(&self.layout.root)
            .unwrap_or(self.layout.root.clone());
        let place = places::place_of(
            &canonical,
            given,
            &PlaceRules {
                home: &home,
                state: &state,
                secrets: &self.secret_names(),
            },
        );
        let facts = Facts {
            local: crate::sys::is_local_volume(&canonical).unwrap_or(false),
            utf8: text_of(&bytes).1,
            writable: writable(&canonical, &meta),
            requested_read: read_only,
        };
        // What the opening grants; the setting for files that run by themselves applies whenever the mode is looked
        // at (`FileEntry::effective`), so that changing it changes every open file.
        let Decision::Open {
            mode,
            reason,
            executes,
        } = places::decide(Entry::Person, place, FileMode::Edit, &facts)
        else {
            return Err(refused(ErrorCode::NotFound, "no such file"));
        };
        let (dev, ino) = crate::sys::file_id(&canonical, &meta);
        let entry = self.keep_open_file(FileEntry {
            id: String::new(),
            path: canonical,
            dev,
            ino,
            mode,
            reason,
            secret: place == places::Place::Secret,
            executes,
            via,
            opened_ms: now,
        })?;
        let (delivered, token) =
            self.offer(&Target::File(entry.id.clone()), line, column, ready, now)?;
        let browser = (!delivered).then(|| self.start_browser_for(&token, None));
        let (mode, reason) = self.file_mode(&entry);
        let mut detail = json!({"entry": via_name(via), "target": "file", "mode": mode_name(mode),
                                "confirmed": via_name(via), "executes": executes, "delivered": delivered});
        if let Some(r) = reason {
            detail["reason"] = json!(reason_name(r));
        }
        if let Some(b) = &browser {
            detail["browser"] = json!(b.outcome);
        }
        Ok(OpenOutcome {
            answer: Opened {
                target: "file".into(),
                id: entry.id.clone(),
                display_path: display,
                mode: mode_name(mode).into(),
                reason: reason.map(|r| reason_name(r).to_owned()),
                executes,
                delivered,
                wait_ms: self.limits.open_token_ms,
                browser,
            },
            file: Some(entry.id),
            project: None,
            detail,
        })
    }

    /// An opening of a file inside an added project: the page opens it as that project's file.
    #[allow(clippy::too_many_arguments)] // the opening's facts, passed on as they are
    pub(crate) fn open_project_file(
        &self,
        project: String,
        rel: String,
        display: String,
        (line, column): (Option<u32>, Option<u32>),
        via: OpenedVia,
        ready: &dyn Fn(&Target),
        now: u64,
    ) -> Result<OpenOutcome, ErrorBody> {
        let class = {
            let config = lock(&self.config);
            config
                .project(&project)
                .map(|e| crate::policy::classes::effective(e, &config.locations).class)
        }
        .ok_or_else(|| refused(ErrorCode::NotFound, "no such file"))?;
        let (delivered, token) = self.offer(
            &Target::Project {
                id: project.clone(),
                rel,
            },
            line,
            column,
            ready,
            now,
        )?;
        let browser =
            (!delivered).then(|| self.start_browser_for(&token, Some((Thing::Project, &project))));
        let mut detail = json!({"entry": via_name(via), "target": "project", "confirmed": via_name(via),
                                "delivered": delivered});
        if let Some(b) = &browser {
            detail["browser"] = json!(b.outcome);
        }
        Ok(OpenOutcome {
            answer: Opened {
                target: "project".into(),
                id: project.clone(),
                display_path: display,
                mode: crate::state::class_name(class).into(),
                reason: None,
                executes: false,
                delivered,
                wait_ms: self.limits.open_token_ms,
                browser,
            },
            file: None,
            project: Some(project),
            detail,
        })
    }

    /// Refuses an opening above `limits.opensPerTenSeconds` (counted apart for a person's, the links' and the
    /// terminal's clicks) or, for one that waits for a page (`waits`), above `limits.maxPendingOpens` (all openings
    /// together).
    pub(crate) fn room_for_an_opening(
        &self,
        now: u64,
        counted: Counted,
        waits: bool,
    ) -> Result<(), ErrorBody> {
        let per = usize::try_from(self.limits.opens_per_ten_seconds).unwrap_or(5);
        let max_pending = usize::try_from(self.limits.max_pending_opens).unwrap_or(8);
        let token_ms = self.limits.open_token_ms;
        self.open_files.with(|s| {
            let opens = match counted {
                Counted::Person => &mut s.opens,
                Counted::Link => &mut s.link_opens,
                Counted::TerminalPage => &mut s.page_opens,
            };
            while opens.front().is_some_and(|t| now.saturating_sub(*t) >= 10_000) {
                opens.pop_front();
            }
            if opens.len() >= per {
                let wait = opens.front().map_or(10_000, |t| (t + 10_000).saturating_sub(now));
                return Err(refused(
                    ErrorCode::RateLimited,
                    "too many files were opened in the last ten seconds; try again in a moment",
                )
                .with_data(json!({"retryAfterMs": wait.max(1)})));
            }
            OpenFiles::prune_pending(s, now, token_ms);
            if waits && s.pending.len() >= max_pending {
                return Err(refused(
                    ErrorCode::RateLimited,
                    "too many openings already wait for the DevTab.Dev page; open the page, or wait two minutes",
                )
                .with_data(json!({"retryAfterMs": 1000})));
            }
            match counted {
                Counted::Person => s.opens.push_back(now),
                Counted::Link => s.link_opens.push_back(now),
                Counted::TerminalPage => s.page_opens.push_back(now),
            }
            Ok(())
        })
    }

    /// An opening the page asked for from a terminal's output (`terminal.openPath`): it waits for a page of the
    /// extension `origin` names, bound to it from the start — no `open.requested`, no browser started (the page that
    /// asked opens its own tab on the token). Counted with the terminal's clicks against `limits.opensPerTenSeconds`
    /// and among the openings waiting (`limits.maxPendingOpens`), before `target` is made: a refused opening adds
    /// nothing to the open files. Not claimed within `limits.openTokenMs`, it goes. A connection whose origin the
    /// relay did not name gets none (`not-found`): nothing could claim it. Lines and columns from 0. The token.
    pub fn open_for_page(
        &self,
        target: impl FnOnce() -> Result<Target, ErrorBody>,
        line: Option<u32>,
        column: Option<u32>,
        origin: Option<&str>,
    ) -> Result<String, ErrorBody> {
        let Some(origin) = origin else {
            return Err(refused(
                ErrorCode::NotFound,
                "the relay did not name this page's extension, so nothing can be opened for it",
            ));
        };
        let now = self.clock.now_ms();
        self.room_for_an_opening(now, Counted::TerminalPage, true)?;
        let target = target()?;
        let token = random_hex(16).map_err(|_| crate::api::internal())?;
        self.open_files.with(|s| {
            s.pending.push(Pending {
                token: token.clone(),
                target,
                created_ms: now,
                origin: Some(origin.to_owned()),
                line,
                column,
                by_page: true,
            });
        });
        Ok(token)
    }

    /// The place of a file an opening not by the person names (a link, a click in a terminal's output), by the
    /// path it was given and its canonical path (`policy::places`): a secret place or a file that runs by itself is
    /// never opened that way.
    pub(crate) fn place_for_page(&self, canonical: &Path, given: &Path) -> Place {
        let home = devtab_companion_api::platform::canonicalize(&self.layout.home)
            .unwrap_or(self.layout.home.clone());
        let state = devtab_companion_api::platform::canonicalize(&self.layout.root)
            .unwrap_or(self.layout.root.clone());
        let secrets = self.secret_names();
        let rules = PlaceRules {
            home: &home,
            state: &state,
            secrets: &secrets,
        };
        places::place_of(canonical, given, &rules)
    }

    /// The added project whose root holds `canonical` (the deepest one) and the path inside it; a file under `.git`
    /// is refused.
    pub(crate) fn project_holding(
        &self,
        canonical: &Path,
    ) -> Result<Option<(String, String)>, ErrorBody> {
        let found = {
            let config = lock(&self.config);
            config
                .projects
                .iter()
                .filter(|p| canonical.starts_with(&p.root))
                .max_by_key(|p| p.root.components().count())
                .map(|p| (p.id.clone(), p.root.clone()))
        };
        let Some((id, root)) = found else {
            return Ok(None);
        };
        let inner = canonical.strip_prefix(&root).ok();
        let rel = inner.and_then(crate::policy::paths::rel_text);
        let Some(rel) = rel.filter(|r| !r.is_empty()) else {
            return Err(refused(ErrorCode::NotFound, "no such file"));
        };
        if crate::policy::paths::has_git_segment(Path::new(&rel)) {
            return Err(refused(
                ErrorCode::ProtectedPath,
                "files under .git are never opened",
            ));
        }
        Ok(Some((id, rel)))
    }

    /// Adds an open file, or renews the one at the same path (a person's opening gives it the mode the rules give it
    /// now); drops the one opened longest ago when the list is full.
    pub(crate) fn keep_open_file(&self, mut entry: FileEntry) -> Result<FileEntry, ErrorBody> {
        let max = usize::try_from(self.limits.max_open_files).unwrap_or(20);
        let existing = self.open_files.with(|s| {
            s.files
                .iter()
                .find(|f| f.path == entry.path)
                .map(|f| f.id.clone())
        });
        if let Some(id) = existing {
            entry.id = id;
        } else {
            // By the time of the opening, and of two at the same moment the earlier one: the list keeps the
            // order of the openings (a stable sort keeps it among equal times).
            let full: Vec<String> = self.open_files.with(|s| {
                let mut by_age: Vec<&FileEntry> = s.files.iter().collect();
                by_age.sort_by_key(|f| f.opened_ms);
                let over = (s.files.len() + 1).saturating_sub(max);
                by_age
                    .into_iter()
                    .take(over)
                    .map(|f| f.id.clone())
                    .collect()
            });
            if !full.is_empty() {
                self.forget_open_files("devtab", "full", |f| full.contains(&f.id));
            }
            let taken: Vec<String> = self
                .open_files
                .with(|s| s.files.iter().map(|f| f.id.clone()).collect());
            entry.id = crate::config::new_file_id(&|id| {
                taken.iter().any(|t| t == id) || self.snapshots.root().join(id).exists()
            })
            .map_err(|_| crate::api::internal())?;
        }
        let kept = entry.clone();
        // Renewed or new, it goes last: the list keeps the order of the openings.
        self.open_files.with(|s| {
            s.files.retain(|f| f.id != entry.id);
            s.files.push(entry);
            self.open_files.persist(s);
        });
        Ok(kept)
    }

    /// Whether a page may be given an opening: a project's file or a scratch, only one whose browser profile holds it.
    pub fn sees_target(&self, holder: &Holder, target: &Target) -> bool {
        target
            .held()
            .is_none_or(|(thing, id)| self.sees(holder, thing, id))
    }

    /// Makes an opening wait for a page, calls `ready`, and tells the page with the latest focus, if one of the
    /// extension the settings name (`[browser] extension`; any, when no id is known) is connected whose browser
    /// profile holds what is opened. Whether a page was told, and the token.
    pub(crate) fn offer(
        &self,
        target: &Target,
        line: Option<u32>,
        column: Option<u32>,
        ready: &dyn Fn(&Target),
        now: u64,
    ) -> Result<(bool, String), ErrorBody> {
        let token = random_hex(16).map_err(|_| crate::api::internal())?;
        self.open_files.with(|s| {
            s.pending.push(Pending {
                token: token.clone(),
                target: target.clone(),
                created_ms: now,
                origin: None,
                line,
                column,
                by_page: false,
            });
        });
        ready(target);
        let delivered = self
            .hub
            .pick(&self.expected_origins(), |c, _| {
                self.sees_target(&self.holder(c), target)
            })
            .is_some_and(|c| self.send_open_requested(&c, &token));
        Ok((delivered, token))
    }

    /// Sends `open.requested` to a page and binds the opening to its extension. True when it was sent.
    pub fn send_open_requested(&self, conn: &crate::api::conn::Conn, token: &str) -> bool {
        let Some(origin) = conn.origin() else {
            return false;
        };
        let sent = conn.send_event(&devtab_companion_api::envelope::ServerFrame::Event {
            name: "open.requested".into(),
            project: None,
            data: json!({ "token": token }),
        });
        if sent {
            self.open_files.bind_origin(token, &origin);
        }
        sent
    }

    /// The tokens waiting for a page of `origin`; those given to no page yet are bound to it now. A connection whose
    /// origin the relay did not name gets none, and none is given a target it does not take (`takes`: a scratch, by a
    /// page that does not claim scratches; what the page's browser profile does not hold).
    pub fn pending_opens(
        &self,
        origin: Option<&str>,
        takes: &dyn Fn(&Target) -> bool,
    ) -> Vec<String> {
        let Some(origin) = origin else {
            return Vec::new();
        };
        let now = self.clock.now_ms();
        let token_ms = self.limits.open_token_ms;
        self.open_files.with(|s| {
            OpenFiles::prune_pending(s, now, token_ms);
            s.pending
                .iter_mut()
                .filter(|p| p.origin.as_deref().is_none_or(|o| o == origin))
                .filter(|p| takes(&p.target))
                .map(|p| {
                    p.origin = Some(origin.to_owned());
                    p.token.clone()
                })
                .collect()
        })
    }

    /// Claims a token, once, for a page of `origin`: `not-found` when it is unknown, claimed, expired, bound to
    /// another extension or another browser profile (`takes`), or the relay did not name the connection's origin (a
    /// refused claim does not use it up).
    pub fn claim_open(
        &self,
        token: &str,
        origin: Option<&str>,
        takes: &dyn Fn(&Target) -> bool,
    ) -> Result<Pending, ErrorBody> {
        let now = self.clock.now_ms();
        let token_ms = self.limits.open_token_ms;
        self.open_files.with(|s| {
            OpenFiles::prune_pending(s, now, token_ms);
            let at = s
                .pending
                .iter()
                .position(|p| {
                    p.token == token
                        && origin.is_some()
                        && p.origin.as_deref().is_none_or(|o| Some(o) == origin)
                        && takes(&p.target)
                })
                .ok_or_else(|| {
                    refused(
                        ErrorCode::NotFound,
                        "no such opening: it was claimed already, it expired, or it is for another extension or \
                         browser profile",
                    )
                })?;
            let pending = s.pending.remove(at);
            self.open_files.claimed.notify_all();
            Ok(pending)
        })
    }

    /// A scratch the person made or opened from the terminal or the menu bar (`devtab scratch new`, New Scratch…,
    /// `devtab scratch open`), shown: offered to a connected page ([`Self::offer_scratch`]), which has
    /// [`CLAIM_WAIT_MS`](crate::browser::CLAIM_WAIT_MS) to claim it; with no such page, or not claimed in time (the
    /// opening is taken back then), the browser is started on the scratch's address.
    pub fn show_scratch(&self, id: &str) -> ScratchShown {
        if let Some((token, at)) = self.offer_scratch(id) {
            let claimed = self.open_files.wait_claimed(
                &token,
                &*self.clock,
                at.saturating_add(crate::browser::CLAIM_WAIT_MS),
            );
            // Not claimed in time: taken back, unless the claim came in between.
            if claimed || !self.open_files.take_back(&token) {
                return ScratchShown::Claimed;
            }
            tracing::info!(
                "the page did not claim the scratch's opening; starting the browser on it"
            );
        }
        ScratchShown::Started(self.open_page(Some(id)))
    }

    /// Offers a scratch as `open.requested` to the connected page that claims scratches (`page.activity.opens`: a page
    /// older than that is never sent an opening it could not read) and whose browser profile holds it, with the latest
    /// focus: the opening's token and when it was made, or `None` when no such page is connected (or it could not be
    /// told: the opening is taken back).
    pub fn offer_scratch(&self, id: &str) -> Option<(String, u64)> {
        let conn = self.hub.pick(&self.expected_origins(), |c, a| {
            a.scratch && self.sees_scratch(c, id)
        })?;
        let token = random_hex(16).ok()?;
        let now = self.clock.now_ms();
        self.open_files.with(|s| {
            s.pending.push(Pending {
                token: token.clone(),
                target: Target::Scratch(id.to_owned()),
                created_ms: now,
                origin: None,
                line: None,
                column: None,
                by_page: false,
            });
        });
        if self.send_open_requested(&conn, &token) {
            Some((token, now))
        } else {
            self.open_files.take_back(&token);
            None
        }
    }
}

/// How a scratch was shown ([`Supervisor::show_scratch`]).
pub enum ScratchShown {
    /// A connected page claimed it.
    Claimed,
    /// No page took it: the browser was started on it, or could not be.
    Started(Result<devtab_companion_api::admin::BrowserStart, crate::browser::Problem>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_tokens_have_their_shapes() {
        assert!(valid_id("f_abcdefgh23"));
        for bad in [
            "f_abcdefgh2",
            "p_abcdefgh23",
            "f_ABCDEFGH23",
            "f_abcdefgh01",
            "f_../../../x",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
        let token = random_hex(16).unwrap();
        assert!(valid_token(&token), "{token}");
        assert_ne!(token, random_hex(16).unwrap());
        assert!(!valid_token(&token.to_uppercase()));
        assert!(!valid_token(&token[..31]));
    }

    #[test]
    fn a_save_keeps_the_byte_order_mark_and_the_line_ends() {
        assert_eq!(encode_like("a\nb\n", b"x\ny\n"), b"a\nb\n");
        assert_eq!(encode_like("a\nb\n", b"x\r\ny\r\n"), b"a\r\nb\r\n");
        assert_eq!(
            encode_like("a\n", b"\xEF\xBB\xBFx\r\n"),
            b"\xEF\xBB\xBFa\r\n"
        );
        // Mixed: the line end most lines had.
        assert_eq!(encode_like("a\nb\n", b"1\r\n2\r\n3\n"), b"a\r\nb\r\n");
        assert_eq!(encode_like("a\nb\n", b"1\r\n2\n3\n"), b"a\nb\n");
        assert_eq!(text_of(b"\xEF\xBB\xBFx\r\ny"), ("x\ny".to_owned(), true));
        assert!(!text_of(b"caf\xe9").1);
    }

    #[test]
    fn an_open_file_of_a_later_version_is_not_offered_and_stays_in_the_file() {
        let dir = std::env::temp_dir().join(format!("devtabd-open-later-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("open-files.json");
        let entry = |id: &str, name: &str| {
            serde_json::to_value(FileEntry {
                id: id.into(),
                path: dir.join(name),
                dev: 1,
                ino: 2,
                mode: FileMode::Edit,
                reason: None,
                secret: false,
                executes: false,
                via: OpenedVia::Terminal,
                opened_ms: 3,
            })
            .unwrap()
        };
        let mut later = entry("f_abcdefgh24", "b.txt");
        later["onlyUntil"] = serde_json::json!(5);
        let file = serde_json::json!({
            "version": STORE_VERSION,
            "files": [entry("f_abcdefgh23", "a.txt"), later],
            "later": true,
        });
        std::fs::write(&path, file.to_string()).unwrap();
        let files = OpenFiles::new(path.clone());
        assert_eq!(files.list().len(), 1);
        assert!(files.get("f_abcdefgh24").is_none());
        let read = || -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
        };
        files.update("f_abcdefgh23", |_| ()).unwrap();
        assert_eq!(read(), file);
        // The person opens that very file again with this version: its own entry takes the place.
        files.with(|s| {
            let mut own = s.files[0].clone();
            own.id = "f_abcdefgh25".into();
            own.path = dir.join("b.txt");
            s.files.push(own);
            files.persist(s);
        });
        assert_eq!(read()["files"].as_array().unwrap().len(), 2);
        assert_eq!(files.list().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
