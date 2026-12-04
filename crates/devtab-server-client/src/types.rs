//! The parts of the server's answers the supervisor reads (protocol 2, server 0.1.44). Unknown fields are
//! ignored here; the golden tests fail when the shape of an answer drifts.

use serde::Deserialize;

/// `initialize`.
#[derive(Debug, Clone, Deserialize)]
pub struct ServerInfo {
    pub version: String,
    pub protocol: u32,
}

/// `project_trust_list`.
#[derive(Debug, Clone, Deserialize)]
pub struct TrustList {
    #[serde(default)]
    pub locations: Vec<serde_json::Value>,
    #[serde(default)]
    pub projects: Vec<serde_json::Value>,
}

/// One entry of `fs_read_dir`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime_ms: f64,
    #[serde(default)]
    pub ignored: bool,
    #[serde(default)]
    pub hidden: bool,
}

/// `fs_probe`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub binary: bool,
    pub size: u64,
}

/// `doc_open`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub id: u64,
    pub text: String,
    /// The document's version, for `doc_edit`.
    #[serde(default)]
    pub version: u32,
    /// Opened read-only (the file is not writable on disk).
    #[serde(default)]
    pub read_only: bool,
    pub encoding: String,
    pub has_bom: bool,
    pub line_ending: String,
    #[serde(default)]
    pub large: bool,
}

/// One result of `find_files`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMatch {
    pub path: String,
    pub score: f64,
    #[serde(default)]
    pub indices: Vec<u32>,
}

/// One result of `find_symbols`: a declaration the server's index parsed out of a file.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolMatch {
    pub name: String,
    /// The server's word for the kind (`function`, `enumMember`, …).
    pub kind: String,
    #[serde(default)]
    pub container: Option<String>,
    /// Absolute, as the server writes it.
    pub path: String,
    /// The declaration's name in the file (where a jump lands).
    #[serde(default)]
    pub range: Range,
}

/// A place in a text as the server writes it: 0-based line, column in UTF-16 code units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

/// A half-open range `[start, end)` of a text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Range {
    pub start: Pos,
    pub end: Pos,
}

/// One node of `doc_outline` (its fields are written in snake case, unlike the rest of the protocol).
#[derive(Debug, Clone, Deserialize)]
pub struct OutlineItem {
    pub name: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// The server's word for the kind (`function`, `enumMember`, …).
    pub kind: String,
    /// The whole declaration.
    pub range: Range,
    /// Its name (where a jump lands).
    pub selection_range: Range,
    #[serde(default)]
    pub children: Vec<OutlineItem>,
    /// `public`, `protected`, `package`, `private`, or none.
    #[serde(default)]
    pub visibility: Option<String>,
}

/// `index_status`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    pub indexing: bool,
    #[serde(default)]
    pub files: u32,
    #[serde(default)]
    pub symbols: u32,
}

/// One entry of `vcs_status`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusEntry {
    pub path: String,
    pub renamed_from: Option<String>,
    pub staged: Option<String>,
    pub unstaged: Option<String>,
}

/// `vcs_branch_info`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    pub head: Option<String>,
    pub head_commit: Option<String>,
    pub upstream: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
}

/// One hunk of `vcs_line_hunks` / `vcs_diff_hunks` (0-based lines).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub start: u32,
    pub lines: u32,
}

/// One entry of `history_list` / `history_list_dir`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub path: String,
    pub timestamp_ms: Option<f64>,
    pub label: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub kind: Option<String>,
}

/// `history_list_dir`.
#[derive(Debug, Clone, Deserialize)]
pub struct DirectoryHistory {
    pub entries: Vec<HistoryEntry>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

/// One commit of `vcs_log` (only what a file's history shows, and its parents to order commits of one second).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub id: String,
    pub summary: String,
    pub time_ms: Option<f64>,
    #[serde(default)]
    pub parents: Vec<String>,
}

/// One commit of `vcs_log` as the git history shows it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogCommit {
    pub id: String,
    pub short_id: String,
    #[serde(default)]
    pub parents: Vec<String>,
    pub author: String,
    #[serde(default)]
    pub email: String,
    pub time_ms: f64,
    pub summary: String,
    /// The whole message (only the first line when the query asked `summaryOnly`).
    #[serde(default)]
    pub message: String,
    /// `HEAD`, a branch's name (`main`, `origin/main`) or `tag: <name>`.
    #[serde(default)]
    pub refs: Vec<String>,
    /// The parents in the server's view (`summaryOnly`): the real parents it has the objects of, or, with filters, the
    /// nearest visible ancestors. Never revisions to read or compare.
    #[serde(default)]
    pub graph_parents: Option<Vec<String>>,
    /// By `graph_parents`: the edge does not lead to a real parent (a filter hid what is between).
    #[serde(default)]
    pub graph_dashed: Vec<bool>,
    /// A commit at the edge of a shallow clone: its real parents (`graph_parents` is empty then).
    #[serde(default)]
    pub graph_boundary_parents: Vec<String>,
    /// Reachable from HEAD.
    #[serde(default)]
    pub on_current_branch: Option<bool>,
    /// The committer's time, in ms since the epoch (`time_ms` is the author's).
    #[serde(default)]
    pub commit_time_ms: f64,
    /// The row's place in the server's whole view, from 0 (`summaryOnly`).
    #[serde(default)]
    pub log_position: Option<u32>,
    /// The length of the server's whole view (`summaryOnly`).
    #[serde(default)]
    pub log_total: Option<u32>,
}

/// One repository of `vcs_roots`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRoot {
    pub root: String,
    pub head: Option<String>,
    pub head_commit: Option<String>,
}

/// One file of `vcs_commit_files`, `vcs_diff_revisions`, `vcs_diff_with_worktree`: relative to the repository.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    /// `added`, `modified`, `deleted`, `renamed`, … as the server names them.
    pub kind: String,
    pub old_path: Option<String>,
}

/// One file of `vcs_diff_numstat`: relative to the repository; a binary file counts 0 and 0.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLineStats {
    pub path: String,
    pub old_path: Option<String>,
    pub added: u32,
    pub removed: u32,
}

/// One branch of `vcs_branches`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Branch {
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    #[serde(default)]
    pub commit: String,
    /// The time of the tip's commit, in milliseconds since the epoch.
    #[serde(default)]
    pub last_commit_ms: f64,
}

/// One line of `vcs_blame`: an all-zero `commit` for a line not committed yet.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlameLine {
    pub commit: String,
    pub author: String,
    pub time_ms: f64,
    pub summary: String,
}

/// `vcs_block_history`: the commits that changed a block of lines, newest first.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockHistory {
    pub head_lines: Option<(u32, u32)>,
    pub revisions: Vec<BlockRevision>,
}

/// One commit of `vcs_block_history`, with the block before and after it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRevision {
    pub id: String,
    pub short_id: String,
    pub author: String,
    #[serde(default)]
    pub email: String,
    pub time_ms: f64,
    pub summary: String,
    /// Relative to the repository, as the file was named in this commit.
    pub path: String,
    pub before: String,
    pub after: String,
    pub before_line: u32,
    pub after_line: u32,
}

/// One value of `search_start`'s stream.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SearchEvent {
    File { file: FileMatches },
    Done { summary: SearchSummary },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMatches {
    pub path: String,
    pub matches: Vec<LineMatch>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineMatch {
    pub line: u32,
    pub text: String,
    #[serde(default)]
    pub ranges: Vec<[u32; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSummary {
    pub files: u32,
    pub matches: u32,
    #[serde(default)]
    pub limit_hit: bool,
    #[serde(default)]
    pub cancelled: bool,
}
