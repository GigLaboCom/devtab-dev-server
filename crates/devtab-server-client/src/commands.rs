//! The commands the supervisor may send to the server — the whole list (F3 of the design): a command that is not
//! a variant here cannot be sent. Each variant carries typed arguments; paths are [`AbsPath`]s the supervisor's
//! policy built after canonicalising and checking them; windows are [`Window`]s derived from project ids.
//!
//! Never in the enum: `project_trust_set` and every other `project_trust_*` but the list, `term_*`, `run_*`,
//! `settings_set`, `web_url`, `tools_install`, `lsp_*`, `agent_*`, `fs_delete` (it deletes for good when the Trash
//! fails: the supervisor deletes through its own Trash or not at all), `fs_copy*`, `fs_create_file_bytes`,
//! `fs_set_writable`, `doc_save_all`, every write of git (`vcs_stage*`, `vcs_commit`, …) and of history
//! (`history_restore`, `history_put_label`). The writes of files it may send are five: `fs_create_file`,
//! `fs_create_dir`, `fs_rename`, `doc_edit` (one replacement of the whole text) and `doc_save` — each only after the
//! supervisor's write policy checked the paths — and, with them, `doc_set_line_ending`
//! ([`Command::DocSetLineEnding`], D60): the line ends the next `doc_save` writes, sent only for a document the
//! supervisor just created or found empty, so that a new file gets the line ends the project's settings decide; it
//! writes nothing itself. `doc_set_encoding` is in it only as [`Command::DocReloadAs`]:
//! the open document read again from disk in a given encoding (`reload: true`), which writes nothing; its other
//! form, which changes the encoding a later save writes, is not.
//!
//! ```compile_fail
//! use devtab_server_client::Command;
//! let _ = Command::ProjectTrustSet { path: todo!(), trusted: true, folder: true };
//! ```
//!
//! ```compile_fail
//! use devtab_server_client::Command;
//! let _ = Command::from_name("project_trust_set");
//! ```
//!
//! ```compile_fail
//! use devtab_server_client::Command;
//! let _ = Command::FsDelete { path: todo!() };
//! ```

use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

/// An absolute, normalised UTF-8 path (no `.` or `..` components). Built only by the supervisor's policy after it
/// canonicalised the path and checked it lies inside a project root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AbsPath(PathBuf);

impl AbsPath {
    /// `None` for a relative, non-UTF-8 or non-normalised path.
    #[cfg(unix)]
    pub fn new(path: impl Into<PathBuf>) -> Option<Self> {
        let path = path.into();
        let normal = path.is_absolute()
            && path.to_str().is_some_and(|s| {
                s == "/" || s[1..].split('/').all(|seg| !matches!(seg, "" | "." | ".."))
            })
            && path
                .components()
                .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
        normal.then_some(Self(path))
    }

    /// Windows: a drive's path, `X:\…` (either separator), with no empty, `.` or `..` segment after the drive's root;
    /// a network share's or the device namespace's is refused.
    #[cfg(windows)]
    pub fn new(path: impl Into<PathBuf>) -> Option<Self> {
        let path = path.into();
        let normal = path.is_absolute()
            && path.to_str().is_some_and(|s| {
                let b = s.as_bytes();
                b.len() >= 3
                    && b[0].is_ascii_alphabetic()
                    && b[1] == b':'
                    && matches!(b[2], b'\\' | b'/')
                    && (s.len() == 3
                        || s[3..]
                            .split(['\\', '/'])
                            .all(|seg| !matches!(seg, "" | "." | "..")))
            })
            && path.components().all(|c| {
                matches!(
                    c,
                    Component::Prefix(_) | Component::RootDir | Component::Normal(_)
                )
            });
        normal.then_some(Self(path))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }

    fn json(&self) -> Value {
        Value::String(self.0.to_string_lossy().into_owned())
    }
}

/// A server window: one per open project, named after the project id; plus one for the supervisor's own
/// questions (trust list).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Window(String);

impl Window {
    /// The window of a project: `None` unless the id is `p_` and 10 base32 characters.
    pub fn for_project(id: &str) -> Option<Self> {
        let ok = id.len() == 12
            && id.starts_with("p_")
            && id[2..]
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b));
        ok.then(|| Self(id.to_owned()))
    }

    /// The supervisor's own window (no project is ever opened in it).
    pub fn control() -> Self {
        Self("devtabd".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A revision for the reads of git (`vcs_file_at`, `vcs_log`, `vcs_blame`, …): `HEAD`, the index (`:0`, only for
/// `vcs_file_at`) or a commit id — never a name the repository could resolve to something else, never an option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rev {
    Head,
    Index,
    /// 7 to 64 lowercase hexadecimal characters.
    Commit(String),
}

impl Rev {
    /// A commit id from the browser: `None` unless 7–64 hexadecimal characters.
    pub fn commit(id: &str) -> Option<Self> {
        let ok = (7..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| Self::Commit(id.to_ascii_lowercase()))
    }

    fn json(&self) -> Value {
        match self {
            Rev::Head => json!("HEAD"),
            Rev::Index => json!(":0"),
            Rev::Commit(id) => json!(id),
        }
    }
}

/// A text search, always over the whole project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub pattern: String,
    pub is_regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub max_matches: u32,
}

/// What `vcs_log` lists: from one commit or from HEAD and every branch, the commits touching a path, whose
/// message or author holds a text. Every revision is [`Rev`]; texts are the page's, checked by the supervisor
/// (no control characters, bounded), and the server matches them as plain substrings, without case.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogQuery {
    /// `None`: HEAD and every local and remote branch.
    pub start: Option<Rev>,
    /// A file or folder of the project.
    pub path: Option<AbsPath>,
    /// The history of the file `path` follows its renames.
    pub follow: bool,
    pub text: Option<String>,
    pub author: Option<String>,
    pub skip: u32,
    pub limit: u32,
    /// Only the first line of each message (the server's indexed view, cheap to page through).
    pub summary_only: bool,
    /// The id of the request, for `cancel_request`.
    pub request: Option<u64>,
    /// The order of the rows; sent only when it is not the server's default.
    pub order: LogOrder,
}

/// The order of `vcs_log`'s rows; each one puts a child before its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogOrder {
    /// The server's default (`--topo-order`): lines of history are not intermixed.
    #[default]
    Topo,
    /// By commit time.
    Date,
    /// What a merge brought in, right under it (the server's port of `IntelliJ`'s sort).
    Standard,
}

impl LogOrder {
    /// The value of `order`; `None` for the default, which is not sent.
    fn json(self) -> Option<&'static str> {
        match self {
            LogOrder::Topo => None,
            LogOrder::Date => Some("date"),
            LogOrder::Standard => Some("standard"),
        }
    }
}

impl LogQuery {
    /// The last `limit` commits of one file, as `history.file` lists them.
    pub fn file(path: AbsPath, limit: u32) -> Self {
        Self {
            path: Some(path),
            limit,
            ..Self::default()
        }
    }

    fn json(&self) -> Value {
        let mut q = json!({
            "branch": self.start.as_ref().map(Rev::json),
            "path": self.path.as_ref().map(AbsPath::json),
            "author": self.author,
            "text": self.text,
            "skip": self.skip,
            "limit": self.limit,
        });
        if self.follow {
            q["follow"] = json!(true);
        }
        if self.summary_only {
            q["summaryOnly"] = json!(true);
        }
        if let Some(request) = self.request {
            q["request"] = json!(request);
        }
        if let Some(order) = self.order.json() {
            q["order"] = json!(order);
        }
        q
    }
}

/// The git config keys `vcs_config_get` may read (F3, F10): nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigKey {
    UserName,
    UserEmail,
    CommitGpgSign,
    GpgFormat,
}

impl ConfigKey {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigKey::UserName => "user.name",
            ConfigKey::UserEmail => "user.email",
            ConfigKey::CommitGpgSign => "commit.gpgsign",
            ConfigKey::GpgFormat => "gpg.format",
        }
    }
}

/// The hooks the supervisor reports (`project.state`).
pub const HOOK_NAMES: &[&str] = &[
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-push",
    "post-checkout",
    "post-merge",
];

/// Every command the supervisor sends with `invoke`.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    OpenProject {
        path: AbsPath,
    },
    CloseProject,
    ProjectTrustList,
    FsReadDir {
        path: AbsPath,
    },
    FsProbe {
        path: AbsPath,
    },
    DocOpen {
        path: AbsPath,
    },
    DocClose {
        doc: u64,
    },
    /// Reads an open document again from disk, decoded as `encoding` (`doc_set_encoding` with `reload: true`):
    /// nothing is written; a later `doc_save` writes in that encoding.
    DocReloadAs {
        doc: u64,
        encoding: String,
    },
    FindFiles {
        query: String,
        limit: u32,
    },
    /// Declarations in the server's index of the project whose name matches `query` (fuzzy; filter `all`): parsed
    /// from the files, nothing of the project runs. The supervisor keeps only what continues the typed word.
    FindSymbols {
        query: String,
        limit: u32,
    },
    /// Whether the server's index of the project is still being built, and its counts.
    IndexStatus,
    /// The outline of an open document (navigation, D64): from its syntax tree in restricted mode (no language
    /// server runs), read only.
    DocOutline {
        doc: u64,
    },
    /// The streaming argument `onEvent` is added by the client.
    SearchStart {
        request: u64,
        query: SearchQuery,
    },
    CancelRequest {
        request: u64,
    },
    VcsStatus,
    VcsBranchInfo {
        repo: AbsPath,
    },
    VcsConfigGet {
        repo: AbsPath,
        key: ConfigKey,
    },
    VcsFileAt {
        path: AbsPath,
        rev: Rev,
    },
    /// The entries of a folder in a commit (`<folder>/<name>`, a folder's with `/` at the end), relative to the
    /// repository; an error when the folder is not in the commit.
    VcsRevisionChildren {
        repo: AbsPath,
        revision: Rev,
        directory: AbsPath,
    },
    VcsLineHunks {
        path: AbsPath,
    },
    VcsDiffHunks {
        old_text: String,
        new_text: String,
    },
    VcsLog {
        repo: AbsPath,
        query: LogQuery,
    },
    /// The repositories of the project (the one holding its root and those below it), each with its root.
    VcsRoots,
    /// The files a commit changed against its first parent (renames found), relative to the repository.
    VcsCommitFiles {
        repo: AbsPath,
        commit: Rev,
    },
    /// The files that differ between two commits, relative to the repository.
    VcsDiffRevisions {
        repo: AbsPath,
        from: Rev,
        to: Rev,
    },
    /// The tracked files whose content on disk differs from a commit (in restricted mode the server compares the
    /// commit's blobs with the files' bytes and runs no filter).
    VcsDiffWithWorktree {
        repo: AbsPath,
        rev: Rev,
    },
    /// Added and removed lines of every file that differs between two commits.
    VcsDiffNumstat {
        repo: AbsPath,
        from: Rev,
        to: Rev,
    },
    /// The best common ancestor of two commits, if any.
    VcsMergeBase {
        repo: AbsPath,
        a: Rev,
        b: Rev,
    },
    /// The local and remote branches, each with its commit.
    VcsBranches {
        repo: AbsPath,
    },
    /// Every name a commit is decorated with (`HEAD`, branches, `tag: <name>`) and its commit.
    VcsLogRefs {
        repo: AbsPath,
    },
    /// Who wrote each line of `text`: the file's text now against HEAD (`revision` `None`), or its text in a commit
    /// against that commit. The supervisor always sends the text it read itself.
    VcsBlame {
        path: AbsPath,
        text: String,
        revision: Option<Rev>,
    },
    /// The commits that changed `lines` (0-based, inclusive) of `text`, the file's text now; `cancel_request` with
    /// `request` stops it.
    VcsBlockHistory {
        request: u64,
        path: AbsPath,
        text: String,
        lines: (u32, u32),
    },
    HistoryList {
        path: AbsPath,
    },
    HistoryListDir {
        path: AbsPath,
    },
    /// `id` is a content hash the supervisor took from `history_list` for a path it checked.
    HistoryContent {
        id: String,
    },
    /// Creates an empty file and its missing parent folders; fails when the file exists.
    FsCreateFile {
        path: AbsPath,
    },
    /// Creates a folder and its missing parents; fails when it exists.
    FsCreateDir {
        path: AbsPath,
    },
    /// Renames or moves; never over an existing entry.
    FsRename {
        from: AbsPath,
        to: AbsPath,
    },
    /// Replaces the whole text of an open document: `old_len` is the length of its text in UTF-16 code units.
    DocEdit {
        doc: u64,
        base_version: u32,
        old_len: u32,
        text: String,
    },
    /// Writes an open document in its own encoding, byte order mark and line ends.
    DocSave {
        doc: u64,
    },
    /// The line ends the next `doc_save` writes (the document becomes modified; nothing is written): only for a
    /// document the supervisor just created or found empty (D60), never to change a file's own line ends.
    DocSetLineEnding {
        doc: u64,
        line_ending: LineEnding,
    },
}

/// Line ends as the server names them (`ide_text::LineEnding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    /// The value of `lineEnding` in the server's commands and answers (`doc_open` says it so too).
    pub fn as_server(self) -> &'static str {
        match self {
            LineEnding::Lf => "lf",
            LineEnding::Crlf => "crLf",
            LineEnding::Cr => "cr",
        }
    }

    /// The line ends a server's answer names, compared without case (`crLf`, `crlf`).
    pub fn from_server(name: &str) -> Option<Self> {
        [LineEnding::Lf, LineEnding::Crlf, LineEnding::Cr]
            .into_iter()
            .find(|l| l.as_server().eq_ignore_ascii_case(name))
    }
}

impl Command {
    /// The name of every variant, as the server knows it.
    pub const ALL: &'static [&'static str] = &[
        "open_project",
        "close_project",
        "project_trust_list",
        "fs_read_dir",
        "fs_probe",
        "doc_open",
        "doc_close",
        "doc_set_encoding",
        "find_files",
        "find_symbols",
        "index_status",
        "doc_outline",
        "search_start",
        "cancel_request",
        "vcs_status",
        "vcs_branch_info",
        "vcs_config_get",
        "vcs_file_at",
        "vcs_revision_children",
        "vcs_line_hunks",
        "vcs_diff_hunks",
        "vcs_log",
        "vcs_roots",
        "vcs_commit_files",
        "vcs_diff_revisions",
        "vcs_diff_with_worktree",
        "vcs_diff_numstat",
        "vcs_merge_base",
        "vcs_branches",
        "vcs_log_refs",
        "vcs_blame",
        "vcs_block_history",
        "history_list",
        "history_list_dir",
        "history_content",
        "fs_create_file",
        "fs_create_dir",
        "fs_rename",
        "doc_edit",
        "doc_save",
        "doc_set_line_ending",
    ];

    /// The commands that write files (each sent only after the write policy).
    pub const WRITES: &'static [&'static str] = &[
        "fs_create_file",
        "fs_create_dir",
        "fs_rename",
        "doc_edit",
        "doc_save",
        "doc_set_line_ending",
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Command::OpenProject { .. } => "open_project",
            Command::CloseProject => "close_project",
            Command::ProjectTrustList => "project_trust_list",
            Command::FsReadDir { .. } => "fs_read_dir",
            Command::FsProbe { .. } => "fs_probe",
            Command::DocOpen { .. } => "doc_open",
            Command::DocClose { .. } => "doc_close",
            Command::DocReloadAs { .. } => "doc_set_encoding",
            Command::FindFiles { .. } => "find_files",
            Command::FindSymbols { .. } => "find_symbols",
            Command::IndexStatus => "index_status",
            Command::DocOutline { .. } => "doc_outline",
            Command::SearchStart { .. } => "search_start",
            Command::CancelRequest { .. } => "cancel_request",
            Command::VcsStatus => "vcs_status",
            Command::VcsBranchInfo { .. } => "vcs_branch_info",
            Command::VcsConfigGet { .. } => "vcs_config_get",
            Command::VcsFileAt { .. } => "vcs_file_at",
            Command::VcsRevisionChildren { .. } => "vcs_revision_children",
            Command::VcsLineHunks { .. } => "vcs_line_hunks",
            Command::VcsDiffHunks { .. } => "vcs_diff_hunks",
            Command::VcsLog { .. } => "vcs_log",
            Command::VcsRoots => "vcs_roots",
            Command::VcsCommitFiles { .. } => "vcs_commit_files",
            Command::VcsDiffRevisions { .. } => "vcs_diff_revisions",
            Command::VcsDiffWithWorktree { .. } => "vcs_diff_with_worktree",
            Command::VcsDiffNumstat { .. } => "vcs_diff_numstat",
            Command::VcsMergeBase { .. } => "vcs_merge_base",
            Command::VcsBranches { .. } => "vcs_branches",
            Command::VcsLogRefs { .. } => "vcs_log_refs",
            Command::VcsBlame { .. } => "vcs_blame",
            Command::VcsBlockHistory { .. } => "vcs_block_history",
            Command::HistoryList { .. } => "history_list",
            Command::HistoryListDir { .. } => "history_list_dir",
            Command::HistoryContent { .. } => "history_content",
            Command::FsCreateFile { .. } => "fs_create_file",
            Command::FsCreateDir { .. } => "fs_create_dir",
            Command::FsRename { .. } => "fs_rename",
            Command::DocEdit { .. } => "doc_edit",
            Command::DocSave { .. } => "doc_save",
            Command::DocSetLineEnding { .. } => "doc_set_line_ending",
        }
    }

    /// The `args` of the `invoke` request; `channel` is the id of the stream for `search_start`.
    // One arm per command: the list is as long as the enum.
    #[allow(clippy::too_many_lines)]
    pub fn args(&self, channel: Option<u64>) -> Value {
        match self {
            Command::OpenProject { path }
            | Command::FsReadDir { path }
            | Command::FsProbe { path }
            | Command::DocOpen { path }
            | Command::VcsLineHunks { path }
            | Command::HistoryList { path }
            | Command::HistoryListDir { path }
            | Command::FsCreateFile { path }
            | Command::FsCreateDir { path } => json!({ "path": path.json() }),
            Command::FsRename { from, to } => json!({ "from": from.json(), "to": to.json() }),
            Command::DocEdit {
                doc,
                base_version,
                old_len,
                text,
            } => json!({
                "doc": doc,
                "baseVersion": base_version,
                "changes": { "changes": [{ "from": 0, "to": old_len, "insert": text }] },
            }),
            Command::CloseProject
            | Command::ProjectTrustList
            | Command::VcsStatus
            | Command::VcsRoots
            | Command::IndexStatus => json!({}),
            Command::DocClose { doc } | Command::DocSave { doc } | Command::DocOutline { doc } => {
                json!({ "doc": doc })
            }
            Command::DocReloadAs { doc, encoding } => {
                json!({ "doc": doc, "encoding": encoding, "reload": true })
            }
            Command::FindFiles { query, limit } => json!({ "query": query, "limit": limit }),
            Command::FindSymbols { query, limit } => {
                json!({ "query": query, "filter": "all", "limit": limit })
            }
            Command::SearchStart { request, query } => json!({
                "request": request,
                "query": {
                    "pattern": query.pattern,
                    "isRegex": query.is_regex,
                    "caseSensitive": query.case_sensitive,
                    "wholeWord": query.whole_word,
                    "include": query.include,
                    "exclude": query.exclude,
                    "scope": { "kind": "project" },
                    "maxMatches": query.max_matches,
                },
                "onEvent": { "$channel": channel.unwrap_or_default() },
            }),
            Command::CancelRequest { request } => json!({ "id": request }),
            Command::VcsBranchInfo { repo }
            | Command::VcsBranches { repo }
            | Command::VcsLogRefs { repo } => json!({ "repo": repo.json() }),
            Command::VcsConfigGet { repo, key } => {
                json!({ "repo": repo.json(), "key": key.as_str() })
            }
            Command::VcsFileAt { path, rev } => json!({ "path": path.json(), "rev": rev.json() }),
            Command::VcsRevisionChildren {
                repo,
                revision,
                directory,
            } => json!({
                "repo": repo.json(), "revision": revision.json(), "directory": directory.json(),
            }),
            Command::VcsDiffHunks { old_text, new_text } => {
                json!({ "oldText": old_text, "newText": new_text })
            }
            Command::VcsLog { repo, query } => {
                json!({ "repo": repo.json(), "query": query.json() })
            }
            Command::VcsCommitFiles { repo, commit } => {
                json!({ "repo": repo.json(), "commit": commit.json() })
            }
            Command::VcsDiffRevisions { repo, from, to }
            | Command::VcsDiffNumstat { repo, from, to } => {
                let mut args = json!({ "repo": repo.json(), "from": from.json(), "to": to.json() });
                if matches!(self, Command::VcsDiffNumstat { .. }) {
                    args["paths"] = json!([]);
                }
                args
            }
            Command::VcsDiffWithWorktree { repo, rev } => {
                json!({ "repo": repo.json(), "rev": rev.json() })
            }
            Command::VcsMergeBase { repo, a, b } => {
                json!({ "repo": repo.json(), "a": a.json(), "b": b.json() })
            }
            Command::VcsBlame {
                path,
                text,
                revision,
            } => json!({
                "path": path.json(), "text": text, "revision": revision.as_ref().map(Rev::json),
            }),
            Command::VcsBlockHistory {
                request,
                path,
                text,
                lines,
            } => json!({
                "request": request, "path": path.json(), "text": text, "lines": [lines.0, lines.1],
            }),
            Command::HistoryContent { id } => json!({ "id": id }),
            Command::DocSetLineEnding { doc, line_ending } => {
                json!({ "doc": doc, "lineEnding": line_ending.as_server() })
            }
        }
    }

    /// Whether the command streams values (`search_start`).
    pub fn streams(&self) -> bool {
        matches!(self, Command::SearchStart { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute path of this system for a test's own path `/…`.
    fn abs(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', "\\"))
        } else {
            path.to_owned()
        }
    }

    #[test]
    // One sample per command.
    #[allow(clippy::too_many_lines)]
    fn the_names_list_matches_the_variants() {
        let p = AbsPath::new(abs("/r")).unwrap();
        let samples = [
            Command::OpenProject { path: p.clone() },
            Command::CloseProject,
            Command::ProjectTrustList,
            Command::FsReadDir { path: p.clone() },
            Command::FsProbe { path: p.clone() },
            Command::DocOpen { path: p.clone() },
            Command::DocClose { doc: 1 },
            Command::DocReloadAs {
                doc: 1,
                encoding: "windows-1252".into(),
            },
            Command::FindFiles {
                query: "a".into(),
                limit: 1,
            },
            Command::FindSymbols {
                query: "a".into(),
                limit: 1,
            },
            Command::IndexStatus,
            Command::DocOutline { doc: 1 },
            Command::SearchStart {
                request: 1,
                query: SearchQuery {
                    pattern: "a".into(),
                    is_regex: false,
                    case_sensitive: false,
                    whole_word: false,
                    include: vec![],
                    exclude: vec![],
                    max_matches: 1,
                },
            },
            Command::CancelRequest { request: 1 },
            Command::VcsStatus,
            Command::VcsBranchInfo { repo: p.clone() },
            Command::VcsConfigGet {
                repo: p.clone(),
                key: ConfigKey::UserName,
            },
            Command::VcsFileAt {
                path: p.clone(),
                rev: Rev::Head,
            },
            Command::VcsRevisionChildren {
                repo: p.clone(),
                revision: Rev::Head,
                directory: p.clone(),
            },
            Command::VcsLineHunks { path: p.clone() },
            Command::VcsDiffHunks {
                old_text: String::new(),
                new_text: String::new(),
            },
            Command::VcsLog {
                repo: p.clone(),
                query: LogQuery::file(p.clone(), 1),
            },
            Command::VcsRoots,
            Command::VcsCommitFiles {
                repo: p.clone(),
                commit: Rev::Head,
            },
            Command::VcsDiffRevisions {
                repo: p.clone(),
                from: Rev::Head,
                to: Rev::Head,
            },
            Command::VcsDiffWithWorktree {
                repo: p.clone(),
                rev: Rev::Head,
            },
            Command::VcsDiffNumstat {
                repo: p.clone(),
                from: Rev::Head,
                to: Rev::Head,
            },
            Command::VcsMergeBase {
                repo: p.clone(),
                a: Rev::Head,
                b: Rev::Head,
            },
            Command::VcsBranches { repo: p.clone() },
            Command::VcsLogRefs { repo: p.clone() },
            Command::VcsBlame {
                path: p.clone(),
                text: String::new(),
                revision: None,
            },
            Command::VcsBlockHistory {
                request: 1,
                path: p.clone(),
                text: String::new(),
                lines: (0, 0),
            },
            Command::HistoryList { path: p.clone() },
            Command::HistoryListDir { path: p.clone() },
            Command::HistoryContent { id: "x".into() },
            Command::FsCreateFile { path: p.clone() },
            Command::FsCreateDir { path: p.clone() },
            Command::FsRename {
                from: p.clone(),
                to: p,
            },
            Command::DocEdit {
                doc: 1,
                base_version: 0,
                old_len: 0,
                text: String::new(),
            },
            Command::DocSave { doc: 1 },
            Command::DocSetLineEnding {
                doc: 1,
                line_ending: LineEnding::Crlf,
            },
        ];
        let names: Vec<_> = samples.iter().map(Command::name).collect();
        assert_eq!(names, Command::ALL);
    }

    #[test]
    fn doc_set_encoding_only_reads_again() {
        let reload = Command::DocReloadAs {
            doc: 7,
            encoding: "windows-1252".into(),
        };
        assert_eq!(
            reload.args(None),
            json!({"doc": 7, "encoding": "windows-1252", "reload": true})
        );
    }

    #[test]
    fn the_line_ends_of_a_document_are_named_as_the_server_names_them() {
        for (line_ending, name) in [
            (LineEnding::Lf, "lf"),
            (LineEnding::Crlf, "crLf"),
            (LineEnding::Cr, "cr"),
        ] {
            assert_eq!(
                Command::DocSetLineEnding {
                    doc: 3,
                    line_ending
                }
                .args(None),
                json!({"doc": 3, "lineEnding": name})
            );
            assert_eq!(LineEnding::from_server(name), Some(line_ending));
            assert_eq!(
                LineEnding::from_server(&name.to_ascii_uppercase()),
                Some(line_ending)
            );
        }
        assert_eq!(LineEnding::from_server("system"), None);
    }

    #[test]
    fn nothing_that_trusts_executes_or_writes_is_in_the_enum() {
        // Stage 5 added the writes of files, exactly these five, and D60 the line ends a save of a new file writes;
        // everything else that writes stays out.
        assert_eq!(
            Command::ALL
                .iter()
                .filter(|n| n.starts_with("fs_create")
                    || n.starts_with("fs_rename")
                    || n.starts_with("doc_edit")
                    || n.starts_with("doc_save")
                    || n.starts_with("doc_set_line_ending"))
                .copied()
                .collect::<Vec<_>>(),
            Command::WRITES
        );
        for name in Command::ALL.iter().filter(|n| !Command::WRITES.contains(n)) {
            for bad in [
                "trust_set",
                "trust_remove",
                "term_",
                "run_",
                "settings_set",
                "web_url",
                "tools_",
                "lsp_",
                "agent_",
                "fs_create",
                "fs_delete",
                "fs_rename",
                "fs_copy",
                "doc_edit",
                "doc_save",
                "doc_save_all",
                "fs_create_file_bytes",
                "fs_set_writable",
                "vcs_stage",
                "vcs_commit",
                "vcs_discard",
                "vcs_apply",
                "vcs_write",
                "history_restore",
                "history_put_label",
                "ssh_",
                "git_credential",
            ] {
                // The files a commit changed: a read, whose name begins as the commit's.
                if *name == "vcs_commit_files" && bad == "vcs_commit" {
                    continue;
                }
                assert!(!name.contains(bad), "{name} contains {bad}");
            }
        }
        for gone in [
            "vcs_commit",
            "vcs_commit_amend",
            "fs_delete",
            "fs_copy",
            "fs_copy_merge",
            "fs_create_file_bytes",
            "doc_save_all",
        ] {
            assert!(!Command::ALL.contains(&gone), "{gone}");
        }
    }

    #[test]
    fn an_edit_replaces_the_whole_text() {
        let edit = Command::DocEdit {
            doc: 4,
            base_version: 2,
            old_len: 7,
            text: "new".into(),
        };
        assert_eq!(
            edit.args(None),
            json!({"doc": 4, "baseVersion": 2, "changes": {"changes": [{"from": 0, "to": 7, "insert": "new"}]}})
        );
    }

    #[test]
    fn paths_must_be_absolute_and_normal() {
        assert!(AbsPath::new(abs("/a/b")).is_some());
        assert!(AbsPath::new("a/b").is_none());
        assert!(AbsPath::new(abs("/a/../b")).is_none());
        assert!(AbsPath::new(abs("/a/./b")).is_none());
        if cfg!(windows) {
            assert!(AbsPath::new(r"C:\a/b").is_some());
            assert!(AbsPath::new(r"\\server\share\a").is_none());
            assert!(AbsPath::new(r"\\?\C:\a").is_none());
            assert!(AbsPath::new("/a/b").is_none());
        }
    }

    #[test]
    fn windows_come_only_from_project_ids() {
        assert!(Window::for_project("p_abcdefgh23").is_some());
        assert!(Window::for_project("main").is_none());
        assert!(Window::for_project("p_ABCDEFGH23").is_none());
        assert!(Window::for_project("p_abcdefgh89").is_none());
    }

    #[test]
    fn a_file_s_log_is_asked_as_before_and_a_query_adds_only_what_it_sets() {
        let repo = AbsPath::new(abs("/r")).unwrap();
        let file = AbsPath::new(abs("/r/a.txt")).unwrap();
        assert_eq!(
            Command::VcsLog {
                repo: repo.clone(),
                query: LogQuery::file(file.clone(), 5),
            }
            .args(None),
            json!({"repo": repo.json(), "query": {
                "branch": null, "path": file.json(), "author": null, "text": null, "skip": 0, "limit": 5,
            }})
        );
        let query = LogQuery {
            start: Rev::commit("abcdef1"),
            path: Some(file.clone()),
            follow: true,
            text: Some("fix".into()),
            author: Some("ann".into()),
            skip: 50,
            limit: 51,
            summary_only: true,
            request: Some(9),
            order: LogOrder::Topo,
        };
        assert_eq!(
            Command::VcsLog {
                repo: repo.clone(),
                query
            }
            .args(None),
            json!({"repo": repo.json(), "query": {
                "branch": "abcdef1", "path": file.json(), "follow": true, "author": "ann", "text": "fix",
                "skip": 50, "limit": 51, "summaryOnly": true, "request": 9,
            }})
        );
    }

    #[test]
    fn order_is_sent_only_when_not_topo() {
        let repo = AbsPath::new(abs("/r")).unwrap();
        let query = |order| {
            Command::VcsLog {
                repo: repo.clone(),
                query: LogQuery {
                    limit: 10,
                    order,
                    ..LogQuery::default()
                },
            }
            .args(None)["query"]
                .clone()
        };
        let topo = json!({
            "branch": null, "path": null, "author": null, "text": null, "skip": 0, "limit": 10,
        });
        let mut date = topo.clone();
        date["order"] = json!("date");
        let mut standard = topo.clone();
        standard["order"] = json!("standard");
        assert_eq!(query(LogOrder::Topo), topo);
        assert_eq!(query(LogOrder::Date), date);
        assert_eq!(query(LogOrder::Standard), standard);
    }

    #[test]
    fn the_reads_of_history_send_revisions_and_texts_as_the_server_takes_them() {
        let repo = AbsPath::new(abs("/r")).unwrap();
        let file = AbsPath::new(abs("/r/a.txt")).unwrap();
        let head = Rev::Head;
        let sha = Rev::commit("ABCDEF1").unwrap();
        assert_eq!(
            Command::VcsDiffNumstat {
                repo: repo.clone(),
                from: head.clone(),
                to: sha.clone(),
            }
            .args(None),
            json!({"repo": repo.json(), "from": "HEAD", "to": "abcdef1", "paths": []})
        );
        assert_eq!(
            Command::VcsDiffRevisions {
                repo: repo.clone(),
                from: head,
                to: sha.clone(),
            }
            .args(None),
            json!({"repo": repo.json(), "from": "HEAD", "to": "abcdef1"})
        );
        assert_eq!(
            Command::VcsBlame {
                path: file.clone(),
                text: "a\n".into(),
                revision: Some(sha),
            }
            .args(None),
            json!({"path": file.json(), "text": "a\n", "revision": "abcdef1"})
        );
        assert_eq!(
            Command::VcsBlockHistory {
                request: 4,
                path: file.clone(),
                text: "a\n".into(),
                lines: (2, 5),
            }
            .args(None),
            json!({"request": 4, "path": file.json(), "text": "a\n", "lines": [2, 5]})
        );
        assert_eq!(Command::VcsRoots.args(None), json!({}));
    }

    #[test]
    fn commit_revisions_are_hexadecimal_only() {
        assert!(Rev::commit("a5c8a8f").is_some());
        assert!(Rev::commit("HEAD").is_none());
        assert!(Rev::commit("a5c8a8f~1").is_none());
        assert!(Rev::commit("--output=x").is_none());
        assert!(Rev::commit("abc").is_none());
    }
}
