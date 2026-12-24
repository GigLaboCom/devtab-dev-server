//! The methods of this companion: each one's parameters and result. Parameters are strict — an unknown field is
//! `invalid-params`. The methods read, change what the companion knows about a project (its class, whether it is
//! added), write files in a writable ("mine") project through the write policy, or commit, roll back and undo a
//! commit there with the companion's own git and push the current branch from there; and read and write the files
//! a person opened outside the projects (`openFile.*`).

// The structs mirror the wire format, where flags are plain booleans.
#![allow(clippy::struct_excessive_bools)]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A project's id: `p_` and 10 base32 characters, given by the supervisor when the project is added.
pub type ProjectId = String;

/// A path relative to the project root: POSIX separators, `""` for the root, no `.`/`..`/empty segments.
pub type RelPath = String;

/// No parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

/// An empty result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// Parameters naming a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectParams {
    pub project: ProjectId,
}

/// Parameters naming a path in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PathParams {
    pub project: ProjectId,
    pub path: RelPath,
}

// ---------------------------------------------------------------------------------------------------------------
// Companion and projects

/// `companion.state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompanionState {
    pub companion: String,
    pub server: ServerState,
    pub env: EnvState,
    /// Whether writing is paused (`devtab pause`, `companion.pause`): every write then answers `paused`, reads work;
    /// only `devtab resume` in a terminal turns writing on again. Kept across restarts of the companion.
    pub paused: bool,
    /// Problems the person should know about, as short English sentences; `devtab doctor` explains each.
    pub problems: Vec<String>,
    /// How deletions from the browser happen: `trash` when they go to the Trash, `unavailable` while the companion
    /// has no Trash (`file.delete` is then not in `welcome.methods`, and every deletion is refused with
    /// `trash-unavailable`, nothing deleted).
    pub delete_policy: DeletePolicyState,
    /// The setting for open files (`openFile.*`). Companions older than open files do not send it (nor list the
    /// `openFile.*` methods in `welcome.methods`).
    pub open_files: OpenFilesState,
    /// Whether the companion takes the page's diagnostics (`log.write`), and at what level. Companions older than
    /// `log.write` do not send it.
    pub log: LogState,
    /// How long and how much local history is kept for every project without its own, and how many projects have
    /// their own. Companions older than the setting do not send it.
    pub history: HistoryKeepState,
    /// Whether the companion can show the window to choose a folder now (`project.chooseFolder`); a change is told with
    /// `companion.folderWindow`. Companions older than the window do not send it.
    pub folder_window: crate::folder_window::FolderWindowState,
}

/// `companion.state.history`: the local history's term and size for every project without its own, and how many
/// projects have their own. Only the person changes them (`devtab history keep`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryKeepState {
    /// Working days kept: days (UTC) on which something was kept; 1–365.
    #[schemars(range(min = 1, max = 365))]
    pub days: u32,
    /// Bytes kept per project in each of the two stores (the server's history and the companion's copies).
    pub max_bytes: u64,
    /// Added projects with a term or size of their own.
    pub own_projects: u32,
}

/// `companion.state.log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogState {
    /// `off` while the companion takes no records from the page (`log.write` is then not in `welcome.methods`);
    /// otherwise the most detail it takes. Only the person changes it, in a terminal (`devtab log browser on|off`).
    pub browser: BrowserLogAccepts,
}

/// `companion.state.deletePolicy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeletePolicyState {
    /// Deletions go to the person's Trash, or do not happen.
    Trash,
    /// The companion has no Trash: nothing is deleted from the browser (`trash-unavailable`).
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerState {
    pub state: ServerRunState,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ServerRunState {
    Running,
    Restarting,
    /// The server broke an invariant of the handshake (its version, its commands, a trust list that is not empty);
    /// it is not used.
    Refused,
}

/// The environment captured from the person's login shell for git hooks (`devtab init`, `devtab env capture`):
/// when, and the folders of its `PATH`. `capturedAt` is null until it is captured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvState {
    pub captured_at: Option<u64>,
    pub path: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectClass {
    /// Read-only: the page reads, nothing more.
    View,
    /// Writable: the page may also write files (and use git, in later versions).
    Mine,
}

/// How the project got its class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Via {
    /// A command in the person's terminal (`devtab add`, `devtab add --write`).
    Terminal,
    /// The companion's confirmation window, after the page asked.
    Dialog,
    /// A trusted folder (`devtab trust`) the project lies in or was added through; `location` names the folder
    /// (null when it is no longer trusted).
    Location,
    /// The person made it read-only (`devtab read-only`, `project.setView`); a trusted folder does not make it
    /// writable again.
    Person,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectRunState {
    Open,
    /// The folder is gone or moved.
    Missing,
    Error,
}

/// One entry of `projects.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectSummary {
    pub id: ProjectId,
    /// The folder's name.
    pub name: String,
    /// The root with `~/` for the home directory.
    pub display_path: String,
    pub class: ProjectClass,
    pub via: Via,
    /// The trusted folder the project lies in, with `~/` for the home directory; null outside trusted folders.
    pub location: Option<String>,
    /// That folder's name (`devtab trust --name`).
    pub location_name: Option<String>,
    pub branch: Option<String>,
    pub state: ProjectRunState,
}

/// `project.state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectStateResult {
    pub class: ProjectClass,
    pub via: Via,
    /// The trusted folder the project lies in (`~/…`); null outside trusted folders.
    pub location: Option<String>,
    /// That folder's name.
    pub location_name: Option<String>,
    pub branch: Option<String>,
    /// The current branch's upstream as git names it (`origin/main`), read from the repository's own config at
    /// every call (a push that set it shows at once); null without one or on a detached HEAD.
    pub upstream: Option<String>,
    /// Commits on HEAD that the upstream's remote-tracking branch does not have; 0 without an upstream. Counted up to
    /// 10 000 (10 000 means that many or more) in a walk of at most 20 000 commits: when the walk ends first, as on a
    /// branch far from its upstream, a count under 10 000 is at least what it says.
    pub ahead: u32,
    /// Commits on the upstream's remote-tracking branch that HEAD does not have, as of the last fetch (`git.fetch`
    /// or the person's; the companion never fetches on its own); 0 without an upstream. Counted as `ahead` is:
    /// 10 000 means that many or more, and when the walk ends first a count under it is at least what it says.
    pub behind: u32,
    /// When the repository was last fetched — by `git.fetch` or by the person — as the time `FETCH_HEAD` of this
    /// working tree was written (ms since the epoch); null when it never was. Read from the repository's files, in
    /// any class; nothing runs. `behind` counts from that fetch.
    pub last_fetch_ms: Option<u64>,
    pub detached: bool,
    /// Hooks present in the repository's hook folder (`pre-commit`, `commit-msg`, …).
    pub hooks: Vec<String>,
    /// Whether the repository sets `core.hooksPath`.
    pub hooks_path: bool,
    pub history_gaps: Vec<Gap>,
}

/// A stretch of time without history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Gap {
    pub from: u64,
    pub to: u64,
    /// Why the history may miss changes in the stretch. Absent: the companion did not watch the project (it was
    /// stopped, or the project was removed). `lost-events`: the companion was running, and the system did not report
    /// some changes of files; the companion checked the whole project then and kept what it found changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<GapCause>,
}

/// Why a stretch of a project's history may miss changes while the companion was running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum GapCause {
    /// The system did not report some changes of files (it said it lost events, or the companion's queue of them
    /// was full); the companion checked the whole project and kept what it found changed.
    LostEvents,
}

// ---------------------------------------------------------------------------------------------------------------
// Reading

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
}

/// Where a symlink leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LinkKind {
    /// To an entry inside the project.
    Inside,
    /// Out of the project (or nowhere): shown as a leaf, never followed.
    Outside,
}

/// One entry of `tree.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeEntry {
    pub name: String,
    pub path: RelPath,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ms: f64,
    /// Ignored by git (shown dimmed). Also a folder that holds nothing but ignored files, two levels down (as `git
    /// status --ignored` shows it): a package's folder left with only `node_modules` after a switch to a branch
    /// without the package.
    pub ignored: bool,
    pub hidden: bool,
    pub link: Option<LinkKind>,
    /// A file that runs code or changes what git runs (hooks, tool settings, the folder of `core.hooksPath`):
    /// marked, not refused; the same rules that mark a write.
    pub protected: bool,
    /// A secret by its name (`.env`, keys; not a template such as `.env.example`; the person's own names too):
    /// readable, never written from the browser.
    pub secret: bool,
}

/// `tree.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeList {
    pub entries: Vec<TreeEntry>,
    pub truncated: bool,
    /// Entries left out because their names are not valid UTF-8 or contain control characters.
    pub skipped_names: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
}

/// `file.read`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileText {
    /// The text with `\n` line ends.
    pub text: String,
    /// SHA-256 (hex) of `text`: the version of the file that a later write is compared with
    /// (`git.status.diskHash` and `git.hunks.diskHash` are the same hash).
    pub hash: String,
    pub size: u64,
    pub mtime_ms: f64,
    pub encoding: String,
    pub bom: bool,
    pub line_ending: LineEnding,
    pub large: bool,
    pub secret: bool,
    /// A file that runs code or changes what git runs: the same rules that mark a write (`protected.toml` and the
    /// folder of the repository's `core.hooksPath`).
    pub protected: bool,
}

/// `files.find` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindParams {
    pub project: ProjectId,
    pub query: String,
    /// At most 100; 100 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// One result of `files.find`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FoundFile {
    pub path: RelPath,
    pub score: f64,
    /// Matched character indices in `path`.
    pub indices: Vec<u32>,
    pub ignored: bool,
}

/// `completion.names` parameters: the word being typed, for names the server's index of the project parsed out of
/// its files (nothing of the project runs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionNamesParams {
    pub project: ProjectId,
    /// The start of the word: up to `maxCompletionPrefixChars` characters, letters, digits, `_`, `$` or `-`, after at
    /// most one leading `.` or `#` (the index keeps a CSS class as `.card`, an id as `#top`). Matched without case; a
    /// name is offered only when it is longer.
    pub prefix: String,
    /// The file being edited, relative to the root: its own declarations are left out (the editor offers the words
    /// of its open text itself). It need not exist on disk.
    #[serde(default)]
    pub path: Option<RelPath>,
    /// At most `maxCompletionItems`; 50 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The kind of a declaration, as the server's index names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SymbolKind {
    File,
    Module,
    Namespace,
    Package,
    Class,
    Interface,
    Struct,
    Enum,
    EnumMember,
    Trait,
    Function,
    Method,
    Constructor,
    Field,
    Property,
    Variable,
    Constant,
    TypeParameter,
    TypeAlias,
    Macro,
    Event,
    Operator,
    Key,
    /// Any kind this companion does not know.
    Unknown,
}

impl SymbolKind {
    /// The kind from the server's word for it (`enumMember`); `Unknown` for any other word.
    pub fn from_server(word: &str) -> Self {
        match word {
            "file" => Self::File,
            "module" => Self::Module,
            "namespace" => Self::Namespace,
            "package" => Self::Package,
            "class" => Self::Class,
            "interface" => Self::Interface,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "enumMember" => Self::EnumMember,
            "trait" => Self::Trait,
            "function" => Self::Function,
            "method" => Self::Method,
            "constructor" => Self::Constructor,
            "field" => Self::Field,
            "property" => Self::Property,
            "variable" => Self::Variable,
            "constant" => Self::Constant,
            "typeParameter" => Self::TypeParameter,
            "typeAlias" => Self::TypeAlias,
            "macro" => Self::Macro,
            "event" => Self::Event,
            "operator" => Self::Operator,
            "key" => Self::Key,
            _ => Self::Unknown,
        }
    }
}

/// One name of `completion.names`: the first declaration of that name in the server's order (a name declared in
/// many files is offered once).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NameItem {
    pub name: String,
    pub kind: SymbolKind,
    /// The class, module or type it is declared in, when the index knows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// The file it is declared in, relative to the root.
    pub path: RelPath,
}

/// `completion.names` result. By name only: the index knows no types, so after `repo.` it offers names from the
/// whole project, not the members of `repo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompletionNames {
    pub items: Vec<NameItem>,
    /// Every name of the project that continues the prefix is here: the index is built and nothing was cut at
    /// `limit`. False while the server still indexes the project (asking again later may find more).
    pub complete: bool,
}

/// `completion.paths` parameters: a path being typed in a string of a file of the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompletionPathsParams {
    pub project: ProjectId,
    /// The file the path is typed in, relative to the root (its folder must exist; the file need not).
    pub from: RelPath,
    /// The path typed so far, up to `maxPathBytes`: relative to the folder of `from` (and, unless it starts with
    /// `.`, to the root as well); one starting with `/` is relative to the root. The entries offered are those of
    /// the folder before its last `/` whose names start with what follows it, matched without case.
    pub prefix: String,
    /// At most `maxCompletionItems`; 50 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The kind of an entry of `completion.paths` (a symlink inside the project is offered as what it leads to).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PathItemKind {
    File,
    Dir,
}

/// One entry of `completion.paths`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PathItem {
    pub name: String,
    pub kind: PathItemKind,
}

/// `completion.paths` result: folders first, then files, by name without case. Only inside the project; never
/// `.git`, a secret, a symlink that leads out of the project; a name starting with `.` only when the typed part
/// after the last `/` starts with `.`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompletionPaths {
    pub items: Vec<PathItem>,
    /// Nothing was cut at `limit`.
    pub complete: bool,
}

/// `symbols.find` parameters: where a name is declared, from the server's index of the project (parsed out of its
/// files; nothing of the project runs). Navigation by name (D64): the index knows no types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SymbolsFindParams {
    pub project: ProjectId,
    /// The name: up to `maxSymbolNameChars` characters, letters, digits, `_`, `$` or `-`, after at most one leading
    /// `.` or `#` (a CSS class `.card`, an id `#top`).
    pub name: String,
    /// Only declarations whose name equals `name`, case and all (the default); `false` gives what the server's fuzzy
    /// search found, best first.
    #[serde(default)]
    pub exact: Option<bool>,
    /// Only these kinds; every kind when absent.
    #[serde(default)]
    #[schemars(length(min = 1))]
    pub kinds: Option<Vec<SymbolKind>>,
    /// At most `maxSymbolItems`; 50 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// A place in a text: 0-based line, column in UTF-16 code units (as `search.start` counts them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextPos {
    pub line: u32,
    pub col: u32,
}

/// A half-open range `[start, end)` of a text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextRange {
    pub start: TextPos,
    pub end: TextPos,
}

/// One declaration of `symbols.find`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SymbolItem {
    pub name: String,
    pub kind: SymbolKind,
    /// The class, module or type it is declared in, when the index knows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// The file it is declared in, relative to the root.
    pub path: RelPath,
    /// Its name in that file: where a jump lands.
    pub range: TextRange,
}

/// `symbols.find` result: every declaration found, in the server's order. Never one outside the root, under `.git`
/// or in a file with a secret's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SymbolsFound {
    pub items: Vec<SymbolItem>,
    /// The server still builds the index: the name may be found later (`symbols.changed` tells when it is built).
    pub indexing: bool,
    /// Every match is here: the index is built, the server gave fewer than the companion asked for and nothing was
    /// cut at `limit`.
    pub complete: bool,
}

/// The visibility a declaration spells out (or its language's convention), when the outline knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Visibility {
    Public,
    Protected,
    /// Package, module or assembly scope (Java's default, `internal`, `pub(crate)`, Go's unexported).
    Package,
    Private,
}

impl Visibility {
    /// From the server's word; `None` for any other.
    pub fn from_server(word: &str) -> Option<Self> {
        match word {
            "public" => Some(Self::Public),
            "protected" => Some(Self::Protected),
            "package" => Some(Self::Package),
            "private" => Some(Self::Private),
            _ => None,
        }
    }
}

/// One node of `symbols.outline`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutlineItem {
    pub name: String,
    pub kind: SymbolKind,
    /// What the server adds to the name (a signature), when it gives something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The whole declaration.
    pub range: TextRange,
    /// Its name: where a jump lands.
    pub selection_range: TextRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Visibility>,
    pub children: Vec<OutlineItem>,
}

/// `symbols.outline` result: the declarations of one file, as a tree, from its syntax (no language server runs).
/// Empty for a file with a secret's name, a file the server finds too large to parse and a language it does not
/// parse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SymbolsOutline {
    pub items: Vec<OutlineItem>,
    /// Nothing was cut at `maxOutlineItems` nodes.
    pub complete: bool,
}

/// `symbols.status` result, and the data of the event `symbols.changed`: the state of the server's index of the
/// project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SymbolsStatus {
    /// The index is still being built (first scan, or files changed on disk being parsed again).
    pub indexing: bool,
    /// Files in the index.
    pub files: u32,
    /// Declarations in the index.
    pub symbols: u32,
}

/// `search.start` parameters. The scope is always the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchParams {
    pub project: ProjectId,
    pub pattern: String,
    #[serde(default)]
    pub is_regex: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_word: bool,
    /// Also return ignored files outside ignored folders (ignored folders are never searched).
    #[serde(default)]
    pub include_ignored: bool,
    /// File masks such as `*.rs`, `src/**/*.ts`.
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// At most 5000; 5000 when absent.
    #[serde(default)]
    pub max_matches: Option<u32>,
}

/// One `stream` frame of `search.start`: the matches in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchFile {
    pub path: RelPath,
    pub matches: Vec<SearchMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchMatch {
    /// 0-based line.
    pub line: u32,
    pub text: String,
    /// UTF-16 column ranges within `text`.
    pub ranges: Vec<[u32; 2]>,
}

/// The `result` that ends `search.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SearchDone {
    pub files: u32,
    pub matches: u32,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StatusGroup {
    Changes,
    Unversioned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Change {
    Modified,
    Added,
    Deleted,
    Renamed,
    Conflicted,
    Untracked,
}

/// One changed file of `git.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatusFile {
    pub path: RelPath,
    pub group: StatusGroup,
    pub change: Change,
    pub renamed_from: Option<RelPath>,
    /// The index holds a version of this file other than HEAD's (staged from a terminal).
    pub staged_outside: bool,
    /// The version of the file on disk: SHA-256 (hex) of its text as `file.read` returns it (decoded, without a
    /// byte order mark, `\n` line ends) — the same hash as `file.read.hash` and `git.hunks.diskHash`. Null when
    /// the file is deleted, not a regular file, binary or above the text limit.
    pub disk_hash: Option<String>,
    /// For a regular file that has no `diskHash` (binary, or above the text limit): SHA-256 (hex) of its bytes, so
    /// that a commit or rollback can tell it changed since it was shown. Null otherwise.
    pub disk_bytes_hash: Option<String>,
    /// A secret by its name — the policy of `tree.list.secret` (`.env`, keys; not a template such as
    /// `.env.example`; the person's own names too), for every kind of change, a deleted file's too. The page does
    /// not check it for a commit by default and leaves it out of a rollback. Absent from older companions.
    #[serde(default)]
    pub secret: bool,
}

/// `git.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitStatus {
    pub head_sha: Option<String>,
    pub branch: Option<String>,
    pub files: Vec<StatusFile>,
    /// Whether `git.undoCommit` would undo HEAD now: the same check it makes (a writable project, a branch, a
    /// commit with one parent that no remote branch contains). The page may still get `undo-unavailable` when HEAD
    /// moves before it asks, and `rate-limited` while another git operation runs.
    pub head_undoable: bool,
    /// Why not, when `headUndoable` is false; null when it is true.
    pub head_undo_reason: Option<HeadUndoReason>,
    /// The last commit (HEAD), for the window that undoes it: read with the companion's own git, guarded, in a
    /// writable project only. Null in a read-only project (no git of the companion's runs there), on a branch
    /// without commits, or when git could not tell. Absent from older companions.
    pub head: Option<HeadCommit>,
}

/// The last commit of `git.status.head`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HeadCommit {
    pub sha: String,
    /// The abbreviated id, as git abbreviates it in this repository.
    pub short: String,
    /// The first line of the message.
    pub summary: String,
    /// The author's name.
    pub author: String,
    /// The author's time.
    pub time_ms: u64,
    /// The author's address is the repository's `user.email` (ASCII letters compared without case, spaces around
    /// dropped); false without `user.email`.
    pub mine: bool,
}

/// Why HEAD cannot be undone (`git.status.headUndoReason`). `detached`, `root`, `merge` and `pushed` are the
/// `reason` that `git.undoCommit` answers with `undo-unavailable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum HeadUndoReason {
    /// The project is read-only (view): `git.undoCommit` answers `not-mine`.
    NotMine,
    /// HEAD is detached: there is no branch whose last commit could be undone.
    Detached,
    /// The last commit is the repository's first, or there is no commit.
    Root,
    /// The last commit is a merge.
    Merge,
    /// A remote branch contains the last commit: undoing it would need a force push.
    Pushed,
    /// The companion's git could not tell (`git.undoCommit` answers `internal`).
    Unknown,
}

impl HeadUndoReason {
    /// The reason as the contract names it.
    pub fn as_str(self) -> &'static str {
        match self {
            HeadUndoReason::NotMine => "not-mine",
            HeadUndoReason::Detached => "detached",
            HeadUndoReason::Root => "root",
            HeadUndoReason::Merge => "merge",
            HeadUndoReason::Pushed => "pushed",
            HeadUndoReason::Unknown => "unknown",
        }
    }
}

/// `git.identity`: only `user.name`, `user.email`, `commit.gpgsign` and `gpg.format` are read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitIdentity {
    pub name: Option<String>,
    pub email: Option<String>,
    pub signing: Signing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Signing {
    pub enabled: bool,
    pub format: Option<String>,
}

/// What `diff.sides` compares the file on disk with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DiffBase {
    /// `"HEAD"` or `"index"`.
    Named(NamedBase),
    /// A commit: 7 to 64 hexadecimal characters.
    Rev { rev: String },
    /// A history point from `history.file` / `history.project` of this file, also from before a rename the page
    /// made (`oldPath`).
    Point { point: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum NamedBase {
    #[serde(rename = "HEAD")]
    Head,
    #[serde(rename = "index")]
    Index,
}

/// `diff.sides` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffParams {
    pub project: ProjectId,
    pub path: RelPath,
    pub base: DiffBase,
}

/// One side of a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Side {
    /// Null when the side does not exist or is binary.
    pub text: Option<String>,
    pub exists: bool,
}

/// A changed range: `old*` in the old side, `start`/`lines` in the new one; 0-based lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub start: u32,
    pub lines: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiffFlags {
    pub crlf: bool,
    pub binary: bool,
    pub renamed_from: Option<RelPath>,
    pub conflicted: bool,
    pub utf8: bool,
}

/// `diff.sides`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiffSides {
    pub old: Side,
    pub new: Side,
    pub hunks: Vec<Hunk>,
    pub flags: DiffFlags,
}

/// One hunk of `git.hunks`, HEAD → disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexedHunk {
    pub index: u32,
    pub old_start: u32,
    pub old_lines: u32,
    pub start: u32,
    pub lines: u32,
}

/// `git.hunks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitHunks {
    pub hunks: Vec<IndexedHunk>,
    /// SHA-256 (hex) of HEAD's text; null when the file is not in HEAD.
    pub head_hash: Option<String>,
    /// SHA-256 (hex) of the text on disk as `file.read` returns it (the same hash as `file.read.hash`); null when
    /// the file is gone or binary.
    pub disk_hash: Option<String>,
    /// Whether hunks can be selected one by one.
    pub chunkable: bool,
    /// Why not, when `chunkable` is false: `binary`, `not-utf8`, `conflicted`, `renamed`, `deleted`,
    /// `submodule`, `line-ends` (a line ends with a lone carriage return), `new-file` (not in HEAD: untracked or
    /// newly added). Such a file is committed whole.
    pub reason: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Git history (D71): the log, a commit, two revisions compared, who wrote each line. Reads only, in any project.
//
// A revision the page sends is `"HEAD"` or 7 to 64 hexadecimal characters (a commit, as an answer named it); a
// branch or a tag is named by the commit `git.refs` gives for it. `git.changes` and `git.diff` take `"now"` as `to`:
// the files on disk.

/// What a name on a commit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RefKind {
    /// `HEAD`: the commit checked out.
    Head,
    /// A local branch (`main`) or a remote one (`origin/main`).
    Branch,
    /// A tag, named without `tag: `.
    Tag,
}

/// A name on a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitRef {
    pub name: String,
    pub kind: RefKind,
}

/// A commit as the log lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitInfo {
    /// The whole id (40 hexadecimal characters, 64 in a SHA-256 repository).
    pub sha: String,
    /// The abbreviated id, as git abbreviates it in this repository.
    pub short: String,
    /// The first line of the message.
    pub summary: String,
    /// The author's name.
    pub author: String,
    /// The author's address is the repository's `user.email`, as `git.status.head.mine`.
    pub mine: bool,
    /// The author's time.
    pub time_ms: u64,
    /// The parents' ids, the first parent first; none for the first commit.
    pub parents: Vec<String>,
    /// The branches, tags and `HEAD` on this commit.
    pub refs: Vec<CommitRef>,
}

/// `git.refs.head`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitHead {
    /// The current branch; null when HEAD is detached.
    pub branch: Option<String>,
    /// The commit checked out; null before the first commit.
    pub sha: Option<String>,
}

/// One branch of `git.refs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitBranch {
    /// `main`, or a remote's `origin/main`.
    pub name: String,
    pub remote: bool,
    /// The branch checked out.
    pub current: bool,
    /// Its commit: what the page sends as `ref`, `from` or `to`.
    pub sha: String,
    /// The upstream of a local branch (`origin/main`), read from the repository's configuration by the companion;
    /// null without one, and for a remote branch.
    pub upstream: Option<String>,
    /// Commits of the local branch its upstream's remote-tracking branch does not have (at most 10 000, as
    /// `project.state.ahead`); null for a remote branch, without an upstream, when the upstream was never fetched,
    /// or past the first `limits.maxBranchCounts` local branches with an upstream (most recently changed first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u32>,
    /// Commits of the upstream's remote-tracking branch (as of the last fetch) the local branch does not have; null
    /// as for `ahead`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    /// The time of its commit (the committer's), in milliseconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
}

/// One tag of `git.refs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitTag {
    pub name: String,
    /// The commit it names (an annotated tag peeled to its commit).
    pub sha: String,
}

/// `git.refs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitRefs {
    /// Whether the project is in a git repository; false: every list is empty.
    pub repository: bool,
    pub head: GitHead,
    /// The current branch first, then the most recently changed.
    pub branches: Vec<GitBranch>,
    /// By name.
    pub tags: Vec<GitTag>,
    /// The branch to compare a branch with ("what was done in this branch", `git.changes` with `mergeBase`): the
    /// first of `main`, `master`, `origin/main`, `origin/master` that exists and is not checked out; null otherwise.
    pub main: Option<String>,
    /// More branches and tags than `limits.maxGitRefs` together: the rest are not listed.
    pub truncated: bool,
    /// The local branches HEAD was switched to, newest first, from the end of HEAD's reflog (`checkout: moving
    /// from A to B`, written by `checkout` and `switch`): each once, only the ones that exist, at most 20; the current
    /// branch too when HEAD was switched to it. The branch the person came from is the first that is not current.
    #[serde(default)]
    pub recent: Vec<String>,
}

/// `git.log` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitLogParams {
    pub project: ProjectId,
    /// A file or folder of the project (it may be gone from disk); absent: the whole project. A file's log follows
    /// its renames.
    #[serde(default)]
    pub path: Option<RelPath>,
    /// The commit the log starts from, `"HEAD"` or an id; absent: HEAD and every branch.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// Only commits whose message holds this text (without case; 1 to 200 characters).
    #[serde(default)]
    pub text: Option<String>,
    /// Only commits whose author's name or address holds this text (without case; 1 to 200 characters).
    #[serde(default)]
    pub author: Option<String>,
    /// `next` of the page before, with the same other parameters.
    #[serde(default)]
    pub cursor: Option<String>,
    /// 1 to `limits.maxLogPage`; 50 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `git.log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitLog {
    /// Newest first, a child always before its parents.
    pub commits: Vec<CommitInfo>,
    /// The cursor of the next page; null on the last one. Pages are counted by position: commits made between two
    /// pages can repeat one already listed (the page drops repeats by `sha`).
    pub next: Option<String>,
}

/// `git.show` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitShowParams {
    pub project: ProjectId,
    /// `"HEAD"` or a commit's id.
    pub sha: String,
}

/// How a file changed between two revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum GitChange {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One file of `git.show` and `git.changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitFileChange {
    pub path: RelPath,
    pub change: GitChange,
    /// The old path of a renamed file; null otherwise, and when the old path is outside the project.
    pub renamed_from: Option<RelPath>,
    /// Lines added (`git diff --numstat`; a binary file counts 0); null when not counted (the first commit, the files
    /// on disk).
    pub added: Option<u32>,
    /// Lines removed, as `added`.
    pub removed: Option<u32>,
    /// A secret by its name, as `git.status.secret`.
    pub secret: bool,
}

/// `git.show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitShow {
    pub sha: String,
    pub short: String,
    pub summary: String,
    pub author: String,
    pub mine: bool,
    pub time_ms: u64,
    pub parents: Vec<String>,
    pub refs: Vec<CommitRef>,
    /// The whole message.
    pub message: String,
    /// What the commit changed against its first parent (a merge: against its first parent; the first commit: every
    /// file added), by path.
    pub files: Vec<GitFileChange>,
    /// Files changed outside the project (a project inside a larger repository): counted, not listed.
    pub outside: u32,
    /// More files than `limits.maxGitFiles`: the rest are not listed.
    pub truncated: bool,
}

/// `git.changes` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitChangesParams {
    pub project: ProjectId,
    /// The old side, `"HEAD"` or an id; absent: the first parent of `to`, and HEAD when `to` is `"now"`.
    #[serde(default)]
    pub from: Option<String>,
    /// The new side: `"now"` (the files on disk), `"HEAD"` or an id.
    pub to: String,
    /// The old side is the best common ancestor of `from` and `to` (`git merge-base`; of `from` and HEAD when `to`
    /// is `"now"`): what was done on `to`'s side since the branches parted. Needs `from`.
    #[serde(default)]
    pub merge_base: bool,
}

/// `git.changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitChanges {
    /// The old side's whole id; null when it is empty (before the first commit).
    pub from: Option<String>,
    /// The new side's whole id, or `"now"`.
    pub to: String,
    /// By path. With `to: "now"`: the tracked files whose content on disk differs from `from` (new untracked files
    /// are in `git.status`), renames not found, lines not counted.
    pub files: Vec<GitFileChange>,
    pub outside: u32,
    pub truncated: bool,
}

/// `git.diff` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitDiffParams {
    pub project: ProjectId,
    /// As `git.changes.from`.
    #[serde(default)]
    pub from: Option<String>,
    /// As `git.changes.to`.
    pub to: String,
    /// The file on the new side.
    pub path: RelPath,
    /// The file on the old side when it was renamed (`renamedFrom`); absent: `path`.
    #[serde(default)]
    pub old_path: Option<RelPath>,
    /// As `git.changes.mergeBase`.
    #[serde(default)]
    pub merge_base: bool,
}

/// `git.diff.flags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitDiffFlags {
    /// One side is binary: both texts are null and there are no hunks.
    pub binary: bool,
    /// The file on disk has CRLF line ends (`to: "now"` only).
    pub crlf: bool,
    /// The file on disk is UTF-8 (`to: "now"`; true otherwise).
    pub utf8: bool,
}

/// `git.diff`: the two texts of one file and their hunks, as `diff.sides`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitDiff {
    pub from: Option<String>,
    pub to: String,
    pub old: Side,
    pub new: Side,
    pub hunks: Vec<Hunk>,
    pub flags: GitDiffFlags,
    /// A secret by its name, as `file.read.secret`.
    pub secret: bool,
}

/// `git.fileAt` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitFileAtParams {
    pub project: ProjectId,
    /// `"HEAD"` or a commit's id.
    pub rev: String,
    pub path: RelPath,
}

/// `git.fileAt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitFileAt {
    /// The commit's whole id.
    pub sha: String,
    /// False: no such file in that commit (a folder there is no file).
    pub exists: bool,
    /// Null when the file does not exist there or is binary.
    pub text: Option<String>,
    pub binary: bool,
    /// SHA-256 (hex) of the text, as `file.read.hash`; null without a text.
    pub hash: Option<String>,
    pub secret: bool,
}

/// `git.blame` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitBlameParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// The file in this commit (`"HEAD"` or an id); absent: the file now.
    #[serde(default)]
    pub rev: Option<String>,
    /// The editor's text of the file, saved or not (up to `limits.maxTextBytes`), instead of the file on disk; only
    /// without `rev`.
    #[serde(default)]
    pub text: Option<String>,
}

/// One commit of `git.blame`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlameCommit {
    pub sha: String,
    /// The first 7 characters of the id.
    pub short: String,
    pub summary: String,
    pub author: String,
    /// The author's name is the repository's `user.name` (the server's blame has no addresses).
    pub mine: bool,
    pub time_ms: u64,
}

/// `git.blame`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitBlame {
    /// Each commit once, in the order of its first line.
    pub commits: Vec<BlameCommit>,
    /// One per line of the text: the index of its commit in `commits`; null for a line not committed yet.
    pub lines: Vec<Option<u32>>,
}

/// `git.blockHistory` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitBlockHistoryParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// The first line of the block, from 0.
    pub start: u32,
    /// The last line of the block, from 0, included.
    pub end: u32,
    /// As `git.blame.text`.
    #[serde(default)]
    pub text: Option<String>,
}

/// One commit of `git.blockHistory`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockRevision {
    pub sha: String,
    pub short: String,
    pub summary: String,
    pub author: String,
    pub mine: bool,
    pub time_ms: u64,
    /// The file's path in this commit (before a later rename); null when it was outside the project.
    pub path: Option<RelPath>,
    /// The block before the commit; empty when the commit added it.
    pub before: String,
    /// The block after the commit.
    pub after: String,
    /// The first line of the block before the commit, from 0.
    pub before_line: u32,
    /// The first line of the block after the commit, from 0.
    pub after_line: u32,
}

/// `git.blockHistory`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitBlockHistory {
    /// The block's lines in HEAD (first, last); null when none of them is committed.
    pub head_lines: Option<[u32; 2]>,
    /// Newest first.
    pub revisions: Vec<BlockRevision>,
    /// More commits than `limits.maxBlockRevisions`: the oldest are not listed.
    pub truncated: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// Git graph: a snapshot of the history's structure the companion keeps in memory, read in windows of rows with
// their neighbourhood. Reads only, in any project; a row is a commit's number in the snapshot, 0 at the top.

/// The order of a graph's rows; each puts a child above its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum GraphOrder {
    /// By commit time.
    Date,
    /// What a merge brought in, right under the merge.
    Grouped,
}

/// `git.graph.open` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphOpenParams {
    pub project: ProjectId,
    /// `"date"` or `"grouped"`.
    #[schemars(with = "GraphOrder")]
    pub order: String,
    /// Only commits whose message holds this text (without case; 1 to 200 characters); the edges between them are
    /// dashed where commits are left out.
    #[serde(default)]
    pub text: Option<String>,
    /// Only commits whose author's name or address holds this text (without case; 1 to 200 characters).
    #[serde(default)]
    pub author: Option<String>,
    /// Only commits that changed this file or folder of the project (it may be gone from disk); absent or `""`: the
    /// whole project.
    #[serde(default)]
    pub path: Option<RelPath>,
}

/// What a ref of the graph is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum GraphRefKind {
    /// `HEAD`: the commit checked out.
    Head,
    /// A local branch.
    Local,
    /// A remote branch (`origin/main`).
    Remote,
    /// A tag, named without `tag: `.
    Tag,
}

/// A ref of `git.graph.open`, on its row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphRefAt {
    pub name: String,
    pub kind: GraphRefKind,
    pub row: u32,
    /// The branch checked out.
    pub current: bool,
}

/// `git.graph.open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
// Each flag is what the page is told of the snapshot, on its own.
#[allow(clippy::struct_excessive_bools)]
pub struct GitGraphOpen {
    /// Whether the project is in a git repository; false: no snapshot.
    pub repository: bool,
    /// The snapshot's id (`g_` and 10 characters), for the other methods of the graph; null without a repository.
    pub snapshot: Option<String>,
    /// The snapshot's rows: HEAD, every local and remote branch and every tag, at most `limits.maxGraphRows`.
    pub rows: u32,
    /// The history has more commits than `limits.maxGraphRows`: the oldest are not in the snapshot.
    pub truncated: bool,
    pub order: GraphOrder,
    /// A text, an author or a path was asked, or the project is a folder inside its repository: the snapshot holds
    /// only some commits.
    pub filtered: bool,
    /// The snapshot opened before for the same query, its refs unchanged.
    pub reused: bool,
    /// HEAD's row; null when HEAD is not in the snapshot (no commit yet, or a filter left it out).
    pub head_row: Option<u32>,
    /// The current branch; null when HEAD is detached.
    pub current: Option<String>,
    pub detached: bool,
    /// Some row is at the edge of a shallow clone (`boundary`).
    pub shallow: bool,
    /// The refs on the snapshot's rows, by row, within a row HEAD, the current branch, `main`, … tags last.
    pub refs: Vec<GraphRefAt>,
    /// More refs than the snapshot keeps: the rest are counted in each row's `refsMore`.
    pub refs_truncated: bool,
}

/// `git.graph.rows` parameters: a window (`start` and `count`) or a `list` of rows, not both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphRowsParams {
    pub project: ProjectId,
    /// The id `git.graph.open` gave.
    pub snapshot: String,
    /// The window's first row, at most the snapshot's `rows`.
    #[serde(default)]
    pub start: Option<u32>,
    /// The window's rows, 1 to `limits.maxGraphWindow`.
    #[serde(default)]
    pub count: Option<u32>,
    /// Rows, 1 to `limits.maxGraphWindow` different numbers, in at most `limits.maxGraphListRuns` runs of
    /// consecutive rows.
    #[serde(default)]
    pub list: Option<Vec<u32>>,
}

/// An edge of a row, to another row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphEdge {
    /// The row at the other end.
    pub row: u32,
    /// The lane of the row at the other end (1 is the leftmost).
    pub lane: u32,
    /// The colour key of the row at the other end.
    pub color: u32,
    /// A filter left out the commits between the two.
    pub dashed: bool,
}

/// A ref of a row of `git.graph.rows`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphRef {
    pub name: String,
    pub kind: GraphRefKind,
    /// The branch checked out.
    pub current: bool,
}

/// One row of `git.graph.rows`: the commit and what is needed to draw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphRow {
    pub row: u32,
    /// The whole id, lowercase.
    pub sha: String,
    /// The abbreviated id, as git abbreviates it in this repository.
    pub short: String,
    /// The first line of the message; a longer one than 500 characters is cut to 499 and `…`.
    pub summary: String,
    /// The author's name; a longer one than 200 characters is cut to 199 and `…`.
    pub author: String,
    /// The author's address is the repository's `user.email`, as `git.log`'s `mine`.
    pub mine: bool,
    /// The author's time.
    pub time_ms: u64,
    /// The row's lane, 1 or more.
    pub lane: u32,
    /// The row's colour key: the same for the same branch from one snapshot to the next.
    pub color: u32,
    /// The parents in the graph, in the order of the parents (at most 256).
    pub parents: Vec<GraphEdge>,
    /// The children at least `limits.graphLongEdgeRows` rows above, ascending (the 256 nearest).
    pub long_children: Vec<GraphEdge>,
    /// How many children the row has in the graph.
    pub children: u32,
    /// The commit's real parents (65 535 for more).
    pub parent_count: u32,
    /// Parents below the cut of a truncated snapshot.
    pub outside: u32,
    /// At the edge of a shallow clone.
    pub boundary: bool,
    /// On HEAD's line: HEAD reaches it.
    pub on_head: bool,
    /// The row's refs, as `git.graph.open` orders them, at most `limits.maxGraphRowRefs`.
    pub refs: Vec<GraphRef>,
    /// The row's refs not in `refs`.
    pub refs_more: u32,
    /// The edges left out of `parents` and `longChildren`.
    pub edges_more: u32,
}

/// `git.graph.rows`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphRows {
    pub snapshot: String,
    /// The rows of the core served: `count` or the list's length, fewer when the answer would be larger than 2 MiB
    /// (a window's first `served` rows, a list's `served` lowest).
    pub served: u32,
    /// Ascending: a window's core and up to 30 rows above and below it, or the list's rows.
    pub rows: Vec<GraphRow>,
}

/// `git.graph.find` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphFindParams {
    pub project: ProjectId,
    pub snapshot: String,
    /// A commit's id or its beginning: 7 to 64 hexadecimal characters.
    pub sha: String,
}

/// `git.graph.find`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphFind {
    /// The commit's row (the topmost of several that begin so); null when the snapshot has none.
    pub row: Option<u32>,
}

/// `git.graph.containing` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphContainingParams {
    pub project: ProjectId,
    /// A snapshot without a filter.
    pub snapshot: String,
    pub row: u32,
}

/// A branch of `git.graph.containing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphBranch {
    pub name: String,
    /// `local` or `remote`.
    pub kind: GraphRefKind,
}

/// `git.graph.containing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphContaining {
    /// The branches that hold the row's commit: the current branch, `main`, `origin/main`, other local branches,
    /// other remote ones, each by name; at most `limits.maxGraphContaining`.
    pub branches: Vec<GraphBranch>,
    /// How many branches hold it.
    pub total: u32,
}

/// `git.graph.compare` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphCompareParams {
    pub project: ProjectId,
    /// A snapshot without a filter.
    pub snapshot: String,
    /// A row: its commit and every commit it reaches.
    pub a: u32,
    pub b: u32,
}

/// `git.graph.compare`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitGraphCompare {
    /// The rows `a` reaches and `b` does not, ascending, at most `limits.maxGraphCompareRows`.
    pub only_a: Vec<u32>,
    /// The rows `b` reaches and `a` does not, ascending, at most `limits.maxGraphCompareRows`.
    pub only_b: Vec<u32>,
    pub total_a: u32,
    pub total_b: u32,
    /// The best common ancestor: the topmost row both reach; null when they share none.
    pub base: Option<u32>,
}

// ---------------------------------------------------------------------------------------------------------------
// History

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PointSource {
    /// The server's local history.
    Server,
    /// The companion's own copies: before each write from the page, the baseline, the reconciliation after a stop,
    /// the top-up beyond the server's limits.
    Companion,
    /// A commit that changed the file.
    Commit,
}

/// One point of `history.file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryPoint {
    /// Opaque to the extension; pass it to `history.content`, `diff.sides` or `history.restore`.
    pub point: String,
    /// The server's `External change`, `Saved`, `Deleted`; the companion's `Before save`, `Before edit`,
    /// `Before restore`, `Before rollback`, `Before rename`, `Before delete`, `Before create`, `Uncommitted when
    /// added`, `Uncommitted when made writable`, `Changed while away`, `Deleted while away`, `External change`,
    /// `Deleted`, `Saved` (the last three also from the companion's own watching of the project's files: a change
    /// on disk, a file gone, a write of the page as it landed on disk); a commit's summary.
    pub label: String,
    pub source: PointSource,
    pub size: u64,
    pub time_ms: u64,
    /// Whether the point keeps a version of the file. True: `history.content`, `diff.sides` (`base: {point}`) and
    /// `history.restore` give its text (`too-large` above `limits.maxTextBytes`). False: they answer `not-found` —
    /// a moment the companion noted without a text (`Before create`, `Deleted while away`, `Deleted`, a write's
    /// `Before …` or a change of a binary file or of one above the text limit) or a commit that does not hold the
    /// file (the commit that deleted it). Both while the path stays as it was (a symlink there serves no point).
    /// Companions older than this field do not send it.
    pub content: bool,
    /// The companion's points taken by one action together (D77), named as the history shows it: `Before deleting
    /// the folder src/legacy` (`file.delete` of a folder), `Before discarding changes` (`git.rollback`), `Before
    /// switching init → main` (copies of the files a switch moved out of the way, `git.checkout` with `mode`),
    /// `External change` (the files one burst of changes on disk touched, as its own watching saw them), `Changed
    /// while away` (what changed while the companion was not running). The points of one action have the same
    /// `group` and `timeMs`, and that pair is the group's key, one per action in a project; absent for a point of its
    /// own and for the server's and the commits'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// With `renames: true`: the path the point was taken under, when it is not the file's path now — a point from
    /// before a rename or move the page made (`renames`). Absent for a point of the path asked for. `history.content`
    /// reads it; `diff.sides` compares it with the file now and `history.restore` writes it into the file now — both
    /// with the path asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RelPath>,
}

/// `history.file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryFile {
    /// Newest first.
    pub points: Vec<HistoryPoint>,
    /// Stretches of time in which the companion did not watch the project (the history may miss changes there).
    pub gaps: Vec<Gap>,
    /// With `marks: true`: the user marks the file's history reaches (a served point at or before each), newest
    /// first, each with the file's state then; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<Vec<FileMark>>,
    /// With `renames: true`: where the history crosses a rename or move the page made through the companion
    /// (`file.rename`), newest first: the points at or after `timeMs` are of `to`, those at or before it of `from`
    /// (their `oldPath`); empty when there is none. Absent without `renames: true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renames: Option<Vec<RenameJunction>>,
    /// With `renames: true`: the path's earlier points went with a file the page renamed or moved away from it (`to`,
    /// at `timeMs`): they are in that file's history, not in this one. Absent when that did not happen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_away: Option<RenamedAway>,
    /// Whatever was asked: the newest rename or move the page made that brought the file to this path — its earlier
    /// points are served with `renames: true`. Absent when the path was not renamed to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<RenameJunction>,
}

/// Where a file's history crosses a rename or move the page made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameJunction {
    pub time_ms: u64,
    pub from: RelPath,
    pub to: RelPath,
    /// Set when the file moved with its folder: the folder's paths before and after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<FolderRename>,
}

/// A folder's paths before and after a rename or move the page made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderRename {
    pub from: RelPath,
    pub to: RelPath,
}

/// A path whose earlier points went with a file the page renamed or moved away from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenamedAway {
    pub time_ms: u64,
    pub from: RelPath,
    pub to: RelPath,
}

/// `history.file` parameters. A field added later is optional, as `marks` is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryFileParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// Also the user marks the file's history reaches, each with the file's state at it (`HistoryFile.marks`).
    /// Offered by a companion that announces `limits.maxMarks`.
    #[serde(default)]
    pub marks: Option<bool>,
    /// Also the file's points from before the renames and moves the page made (`oldPath`), with where the history
    /// crosses each (`renames`, `renamedAway`). Offered by a companion that announces `limits.maxRenameHops`. Absent
    /// or false: the points of the path asked for, as before.
    #[serde(default)]
    pub renames: Option<bool>,
}

/// A mark in a file's history: the mark and the file's state at its time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileMark {
    pub mark: Mark,
    pub at: MarkState,
}

/// The file at a mark's time, as its history knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MarkState {
    /// This point of the file's feed holds it.
    Version { point: String },
    /// No change of the file is known after the mark: as it is now.
    Now,
    /// The file did not exist then.
    Absent,
    /// The history keeps no version of it at that time.
    Unknown,
}

/// `history.project` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryProjectParams {
    pub project: ProjectId,
    /// Only points at or after this time (ms since the epoch).
    #[serde(default)]
    pub since: Option<u64>,
    /// `next` of the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// At most 500; 500 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
    /// Also the project's marks (`HistoryProject.marks`). Offered by a companion that announces `limits.maxMarks`.
    #[serde(default)]
    pub marks: Option<bool>,
    /// Also where the page renamed or moved a file to (`renamedTo`), and `deleted` without the files it renamed or moved
    /// away. Offered by a companion that announces `limits.maxRenameHops`. Absent or false: as before.
    #[serde(default)]
    pub renames: Option<bool>,
    /// Fold the companion's points taken by one action together: a group with two served points or more is one entry
    /// of `HistoryProject.groups` and none of `points` (`history.group` lists them); a group with one stays a point.
    /// Offered by a companion that offers `history.group`.
    #[serde(default)]
    pub groups: Option<bool>,
}

/// The companion's points taken by one action together (D77), as one entry of the project's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupSummary {
    /// The group's name, as its points' `group`.
    pub group: String,
    /// The time of every point of the group; with `group`, the group's key.
    pub time_ms: u64,
    /// The label of its points: `Before delete`, `Before rollback`, `Before checkout`, `External change` (the
    /// companion's own watching), `Changed while away` (its check after a stop).
    pub label: String,
    /// The method that took the copies: `file.delete`, `git.rollback`, `git.checkout`; `watch` and `check` (the
    /// companion's own watching, and its check of the whole project when events were lost), `reconcile` (its check
    /// after a stop). A name a page does not know is shown as the group's name.
    pub action: String,
    /// The group's points served now (at least 2).
    pub files: u32,
    /// Of them, the points that keep a version (`content: true`).
    pub with_text: u32,
    /// The first three paths of its points, in the order of `history.group`.
    pub paths: Vec<RelPath>,
}

/// One point of `history.project`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectPoint {
    pub point: String,
    pub path: RelPath,
    /// As `history.file`'s `label`: the server's `External change`, `Saved`, `Deleted`; the companion's `Before …`
    /// copies, `Uncommitted when added`, `Uncommitted when made writable`, `Changed while away`, `Deleted while
    /// away`, `External change`, `Deleted`, `Saved`; a commit's summary.
    pub label: String,
    pub source: PointSource,
    pub size: u64,
    pub time_ms: u64,
    /// As `history.file`'s `content`: whether `history.content`, `diff.sides` and `history.restore` give the
    /// point's text (true) or answer `not-found` (false).
    pub content: bool,
    /// The companion's points taken by one action together (D77), named as the history shows it: `Before deleting
    /// the folder src/legacy` (`file.delete` of a folder), `Before discarding changes` (`git.rollback`), `Before
    /// switching init → main` (copies of the files a switch moved out of the way, `git.checkout` with `mode`),
    /// `External change` (the files one burst of changes on disk touched, as its own watching saw them), `Changed
    /// while away` (what changed while the companion was not running). The points of one action have the same
    /// `group` and `timeMs`, and that pair is the group's key, one per action in a project; absent for a point of its
    /// own and for the server's and the commits'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// With `renames: true`, on the companion's `Before rename` copy: where the page renamed or moved the file to
    /// (`file.rename`). Absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<RelPath>,
}

/// `history.project`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryProject {
    /// Newest first.
    pub points: Vec<ProjectPoint>,
    /// The cursor of the next page; null on the last one.
    pub next: Option<String>,
    /// Files that no longer exist on disk and have at least one point in this feed: the server's (as S6 allows) or
    /// the companion's, with or without content (so also a file whose only point is `Deleted while away`). Listed
    /// whatever `since`, `cursor` and `limit`. `history.file` of such a file adds its commits; `history.restore` of
    /// a point with `content` creates the file again. With `renames: true`, except a file the page renamed or moved
    /// away through the companion: its points are in the history of its new path (`history.file` `renames`).
    pub deleted: Vec<RelPath>,
    /// With `marks: true`: the marks of this page's window, newest first; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<Vec<Mark>>,
    /// With `groups: true`: the folded groups of this page's window (the same window as `marks`), newest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<GroupSummary>>,
}

/// `history.group` parameters: a group by its key, as `history.project` (`groups`) or the answer of the action named
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryGroupParams {
    pub project: ProjectId,
    /// The group's name, at most 8192 bytes.
    pub group: String,
    /// The time of the group's points.
    pub group_time_ms: u64,
    /// `next` of the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// At most 500; 500 when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `history.group`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryGroup {
    /// The group's points served now, as `history.project` serves them, by `path` and then by `point`.
    pub points: Vec<ProjectPoint>,
    /// The cursor of the next page (the `point` of the last one of this page); null on the last one.
    pub next: Option<String>,
    /// How many points the group serves in all.
    pub files: u32,
}

/// `history.content` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PointParams {
    pub project: ProjectId,
    pub point: String,
}

/// `history.content`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryContent {
    /// With `\n` line ends for the companion's copies; a copy that is not UTF-8 reads as `windows-1252`.
    pub text: String,
    pub secret: bool,
}

/// `history.restore` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// A point of this file from `history.file` or `history.project`, also one from before a rename the page made;
    /// it is written into `path`.
    pub point: String,
    /// The hash of the file's text as the page showed it (`file.read.hash`); null when the file does not exist.
    pub current_hash: Option<String>,
}

/// `history.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Restored {
    /// The point now on disk (the one restored).
    pub restored: String,
    /// The companion's copy "Before restore" of what was there; restoring it undoes the restore. Null when the
    /// file did not exist.
    pub before: Option<String>,
    /// The hash of the file's text now (the next `baseHash`).
    pub hash: String,
    /// The rule that marks the file as running code, if one does.
    pub protected: Option<String>,
}

/// Who put a mark in a project's history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MarkKind {
    /// A person: a label put on the page (`history.putMark`) or with `devtab history label`.
    User,
    /// The companion, after its own git operation that the page asked for.
    System,
}

/// The companion's own git operation a system mark stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MarkOperation {
    Commit,
    UndoCommit,
    Push,
    Pull,
    Checkout,
}

/// A named moment of a project's history ("label" to the person): one a person put, or the companion's own git
/// operation. It holds no file; it goes with the points of its day (retention) and with a purge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Mark {
    /// `m_` and 10 base32 characters.
    pub id: String,
    pub time_ms: u64,
    pub kind: MarkKind,
    /// The person's name of a user mark; the companion's English description of a system one.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<MarkOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits: Option<u32>,
}

/// `history.putMark` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryPutMarkParams {
    pub project: ProjectId,
    /// The label's name: kept without the spaces around it, then 1 to `limits.maxMarkNameChars` characters, with no
    /// control (a line end, a tab) or invisible character; the same name twice is allowed.
    pub name: String,
}

/// `history.renameMark` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryRenameMarkParams {
    pub project: ProjectId,
    /// The mark's id (`m_` and 10 base32 characters): a label a person put.
    pub mark: String,
    /// The new name, by the rule of `history.putMark`.
    pub name: String,
}

/// `history.deleteMark` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryMarkParams {
    pub project: ProjectId,
    /// The mark's id (`m_` and 10 base32 characters), of either kind.
    pub mark: String,
}

// ---------------------------------------------------------------------------------------------------------------
// Classes, trusted folders, the environment

/// `project.requestAdd` parameters: the only absolute path the API accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestAddParams {
    /// The folder to add: an absolute path (`~` is not expanded).
    pub path: String,
}

/// `project.requestAdd`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestAdded {
    pub id: ProjectId,
    pub class: ProjectClass,
    pub via: Via,
}

/// `project.requestMine`, `project.setView`: the project's class afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClassResult {
    pub class: ProjectClass,
}

/// What a trusted folder gives the projects inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LocationMode {
    /// Projects inside are writable ("mine") without a window.
    Write,
    /// Projects inside are added without a window, read-only ("view").
    ReadOnly,
}

/// Who created a trusted folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CreatedVia {
    /// `devtab trust`.
    Terminal,
    /// The box "trust all projects in this folder" of the companion's window.
    Dialog,
    /// The question of `devtab init`.
    Init,
}

/// One trusted folder of `locations.list`. The list is read-only for the page: no method creates, changes or
/// removes a trusted folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocationSummary {
    pub name: String,
    /// The folder with `~/` for the home directory.
    pub display_path: String,
    pub mode: LocationMode,
    /// How many added projects lie inside it.
    pub projects: u32,
    pub created_via: CreatedVia,
}

/// `env.requestCapture`: when the environment was captured and the folders of its `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvCaptured {
    pub captured_at: u64,
    pub path: Vec<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Writing files (a writable project only; every write goes through the write policy and leaves a "before" copy)

/// Why a `file.save` is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SaveReason {
    /// The page saved by itself after an edit.
    Auto,
    /// The person asked to save.
    Explicit,
}

/// `file.save` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// The `hash` of the version the edit started from (`file.read.hash`); a file that changed since is not
    /// written (`conflict`).
    pub base_hash: String,
    /// The whole new text, with `\n` line ends (`\r\n` and `\r` are read as `\n`); the file keeps its own
    /// encoding, byte order mark and line ends.
    pub text: String,
    /// The page's name for this editing session (at most 128 characters). Only a hint: the companion decides when a
    /// session ends (10 minutes without a write to the file) and keeps one "before" copy per session.
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub reason: Option<SaveReason>,
}

/// `file.save`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Saved {
    /// The new version of the file (the same hash as `file.read.hash`).
    pub hash: String,
    pub mtime_ms: f64,
    /// The rule that marks the file as running code (hooks, tool settings), or null.
    pub protected: Option<String>,
}

/// `file.create` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateParams {
    pub project: ProjectId,
    /// The new file; missing folders on the way are created.
    pub path: RelPath,
    /// Its text, `\n` line ends; empty when absent. A new file is UTF-8 without a byte order mark, with LF.
    #[serde(default)]
    pub text: String,
}

/// `file.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Created {
    pub hash: String,
    pub protected: Option<String>,
}

/// `folder.create`, `file.rename`: the rule that marks the new path as running code, or null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Written {
    pub protected: Option<String>,
}

/// `file.rename` parameters: both paths go through the write policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameParams {
    pub project: ProjectId,
    pub from: RelPath,
    /// Never an existing entry (`exists`); missing folders on the way are created.
    pub to: RelPath,
}

/// `file.delete` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteParams {
    pub project: ProjectId,
    pub path: RelPath,
    /// For a file: the version the page showed; a file that changed since is not deleted (`conflict`).
    #[serde(default)]
    pub base_hash: Option<String>,
}

/// `file.delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Deleted {
    /// Always true: a deletion goes to the Trash or does not happen.
    pub trashed: bool,
    /// How many files went to the Trash.
    pub files: u32,
    /// A folder's: the group of the local history the copies taken before this went into (D77), `Before deleting the
    /// folder <path>`; with `groupTimeMs`, its key for `history.group`. Absent for a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The time of every point of the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_time_ms: Option<u64>,
}

// ---------------------------------------------------------------------------------------------------------------
// git writes (a writable project only; the companion's own git, §6)

/// One checked entry of `git.commit`: a whole file, or chosen hunks of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selected {
    pub path: RelPath,
    /// Indices of `git.hunks` (HEAD → disk) to commit; absent for the whole file. Not empty when present.
    #[serde(default)]
    pub chunks: Option<Vec<u32>>,
}

/// The version of a file the page showed, from `git.status` (or `git.hunks`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExpectedFile {
    pub path: RelPath,
    /// `git.status.diskHash` as shown: the text's hash, or null (deleted, binary, above the text limit).
    pub disk_hash: Option<String>,
    /// `git.status.diskBytesHash` as shown, for a file without a text hash (binary, above the text limit).
    #[serde(default)]
    pub disk_bytes_hash: Option<String>,
}

/// What the page showed when the person pressed Commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitExpect {
    /// `git.status.headSha` (null on a branch without commits).
    pub head_sha: Option<String>,
    /// One entry for every checked path.
    pub files: Vec<ExpectedFile>,
}

/// `git.commit` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitParams {
    pub project: ProjectId,
    /// The commit message (git's `--cleanup=whitespace` applies; not empty after it).
    pub message: String,
    pub selection: Vec<Selected>,
    /// "Run Git hooks": false commits with `--no-verify`, which skips `pre-commit` and `commit-msg` only —
    /// `prepare-commit-msg` and `post-commit` run all the same.
    pub run_hooks: bool,
    pub expect: CommitExpect,
}

/// One `stream` frame of `git.commit`: output of git and the hooks, in the order it came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitOutput {
    pub text: String,
}

/// `git.commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitResult {
    /// The new commit.
    pub sha: String,
    /// Paths a hook changed in the commit itself (the tree after the hooks differs from what was checked).
    pub hook_changed_commit: Vec<RelPath>,
    /// Files on disk a hook changed while the commit ran.
    pub changed_after: Vec<RelPath>,
    /// Committed paths whose entry in the person's index was left as it was: a version staged from a terminal
    /// that is neither the old HEAD's nor the committed one.
    pub index_kept: Vec<RelPath>,
    /// The hooks that were skipped (`--no-verify`): empty when `runHooks` was true.
    pub hooks_skipped: Vec<String>,
}

/// What the page showed when the person chose Rollback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackExpect {
    /// One entry for every path.
    pub files: Vec<ExpectedFile>,
}

/// `git.rollback` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackParams {
    pub project: ProjectId,
    /// Files to bring back to HEAD, whole.
    pub paths: Vec<RelPath>,
    /// "Delete local copies of added files": new files go to the Trash (through the deletion policy).
    pub delete_added: bool,
    pub expect: RollbackExpect,
}

/// `git.rollback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RolledBack {
    /// Paths brought back to HEAD (a new file: taken out of the index, kept on disk).
    pub rolled_back: Vec<RelPath>,
    /// New files moved to the Trash.
    pub trashed: Vec<RelPath>,
    /// The group of the local history the copies taken before this went into (D77), `Before discarding changes`;
    /// with `groupTimeMs`, its key for `history.group`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The time of every point of the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_time_ms: Option<u64>,
}

/// `git.undoCommit` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UndoParams {
    pub project: ProjectId,
    /// The commit the page shows as the last one (`git.status.headSha`).
    pub head_sha: String,
}

/// `git.undoCommit`: the undone commit's message (for the message field) and its paths, now uncommitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UndoneCommit {
    pub message: String,
    pub paths: Vec<RelPath>,
}

/// `git.messages`: the project's recent commit messages, newest first (at most 20).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitMessages {
    pub messages: Vec<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Push: the current branch to its upstream (§6.9)

/// One commit a push would send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutgoingCommit {
    pub sha: String,
    /// The abbreviated id, as git abbreviates it in this repository.
    pub short: String,
    /// The first line of the message.
    pub summary: String,
    /// The author's name.
    pub author: String,
    /// The author's time.
    pub time_ms: u64,
    /// The author's address is the repository's `user.email`, as `git.status.head.mine`. Absent from older
    /// companions.
    #[serde(default)]
    pub mine: bool,
}

/// `git.outgoing`: what a push of the current branch would send and where — read with the companion's own git,
/// guarded (nothing a repository's configuration names runs), without touching the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Outgoing {
    /// The current branch.
    pub branch: String,
    /// HEAD (null on a branch without commits); `git.push` takes it back in `expect.headSha`.
    pub head_sha: Option<String>,
    /// The remote's name.
    pub remote: String,
    /// The host of the remote's push address (null for a local path or `file://`); never credentials.
    pub host: Option<String>,
    /// The branch on the remote the push updates (the upstream's, or the same name).
    pub target: String,
    /// The upstream as git names it (`origin/main`); null when the branch has none.
    pub upstream: Option<String>,
    /// The push sets the upstream (`--set-upstream`): the branch has none yet.
    pub set_upstream: bool,
    /// The commits that would go, newest first: `@{upstream}..HEAD`, or without an upstream (or before the first
    /// fetch of it) `HEAD --not --remotes`; at most 100.
    pub commits: Vec<OutgoingCommit>,
    /// There are more than the ones listed.
    pub more: bool,
    /// Commits of the upstream the branch does not have, as of the last fetch (`git.fetch` or the person's; nothing
    /// is fetched before a push); null without an upstream.
    pub behind_at_last_fetch: Option<u32>,
    /// The person already allowed pushes of this project to this remote's address (the companion's window or
    /// `devtab push-allow`); when false, the first `git.push` asks in the companion's window, or — without a
    /// window — answers `confirmation-unavailable` naming the command.
    pub allowed: bool,
}

/// What the page showed when the person chose Push (from `git.outgoing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushExpect {
    /// HEAD (`git.outgoing.headSha`).
    pub head_sha: String,
    /// The remote's name (`git.outgoing.remote`).
    pub remote: String,
    /// The current branch (`git.outgoing.branch`).
    pub branch: String,
}

/// `git.push` parameters: only what the page saw. The remote, the branches and every flag are the companion's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushParams {
    pub project: ProjectId,
    pub expect: PushExpect,
}

/// One `stream` frame of `git.push`: output of git, the `pre-push` hook and the remote, in the order it came,
/// with credentials in addresses replaced by `***`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushOutput {
    pub text: String,
}

/// `git.push`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Pushed {
    /// The commits that went (0 when the remote branch was up to date).
    pub pushed: u32,
    /// The remote's name.
    pub remote: String,
    /// The local branch.
    pub branch: String,
    /// The upstream was set by this push.
    pub set_upstream: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// Fetch and pull (D65): new commits of the upstream, then a fast-forward to them

/// `git.fetch` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FetchParams {
    pub project: ProjectId,
    /// The remote to fetch, by name; without it, the remote of the current branch's upstream, else the only remote,
    /// else `origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// `git.fetch`: what came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fetched {
    /// The remote fetched.
    pub remote: String,
    /// The current branch's upstream (`origin/main`); null without one or on a detached HEAD.
    pub upstream: Option<String>,
    /// As `project.state.ahead`, after the fetch.
    pub ahead: u32,
    /// As `project.state.behind`, after the fetch.
    pub behind: u32,
    /// How many of `behind` came with this fetch (`behind` after less `behind` before, at least 0).
    pub received: u32,
    /// As `project.state.lastFetchMs`, after the fetch.
    pub last_fetch_ms: Option<u64>,
}

/// `git.pull`: the fast-forward made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Pulled {
    /// The current branch.
    pub branch: String,
    /// Its upstream (`origin/main`).
    pub upstream: String,
    /// The commits that came into the branch (0 when it had them all).
    pub pulled: u32,
    /// The files changed on disk.
    pub files: u32,
    /// HEAD now.
    pub head_sha: String,
}

// ---------------------------------------------------------------------------------------------------------------
// Branches (D73): switching, creating, renaming and deleting local branches with the companion's guarded git

/// `git.checkout` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckoutParams {
    pub project: ProjectId,
    /// The branch as `git.refs` names it: a local `feature`, or with `remote` a remote's `origin/feature`.
    pub branch: String,
    /// `branch` is a remote's branch: switch to a local branch that tracks it, made when there is none.
    #[serde(default)]
    pub remote: bool,
    /// With `remote`: the local branch's name; without it, the remote branch's name without its remote
    /// (`origin/feature` → `feature`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What to do with uncommitted changes to files the switch writes or deletes, as the person chose after a
    /// refusal with `local-changes` (D78). Absent: refuse, as always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CheckoutMode>,
}

/// How `git.checkout` moves uncommitted changes out of a switch's way (D78, as Smart and Force Checkout of `IntelliJ`).
/// Either way the files in the way get copies first (one group of the local history; none for a secret by its
/// name, whose changes `force` then keeps in the stash), and a filter or too many files are refused as without a
/// mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CheckoutMode {
    /// A stash of exactly the files in the way (`git stash push --all` of them), the switch, then the stash put
    /// back (`git stash pop`). What does not come back stays in the stash.
    Smart,
    /// A stash of the files in the way, the switch, then the stash dropped: the changes are discarded, kept in the
    /// local history. When a file's copy could not keep its content (binary, above `limits.maxTextBytes`, outside
    /// the project) the stash is not dropped.
    Force,
}

/// What `git.checkout` with `mode` did with the files in the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckoutChanges {
    pub mode: CheckoutMode,
    /// The project's files that were in the way, at most 100.
    pub paths: Vec<RelPath>,
    /// How many more were in the way outside the project (a project inside a larger repository): never named, no
    /// copies.
    pub outside: u32,
    /// The local history's group of their copies (`group` of `history.project` and `history.file`, `Before
    /// switching init → main`), with the time of its points; absent when none of the project's files was in the way.
    pub group: Option<String>,
    pub group_time_ms: Option<u64>,
    /// `smart`: every change is back, on the new branch. False with `force`, and when not all came back.
    pub restored: bool,
    /// The stash that still holds the changes (its commit; `stash@{0}` right after): `smart` when not all came
    /// back, `force` when a copy could not keep a file's content. Absent when the stash is gone.
    pub stash: Option<String>,
    /// `smart`, when not all came back: the project's files that did not come back as they were — in conflict
    /// (git's conflict markers in the file, unmerged in the index, as a terminal's `git stash pop` leaves them), or
    /// new and ignored files the new branch has too (the branch's version on disk). At most 100.
    pub conflicts: Vec<RelPath>,
    /// How many more outside the project.
    pub conflicts_outside: u32,
    /// `smart`, when not all came back: what to run in a terminal to see the conflicts and the stash (`git -C …
    /// status`); after resolving, `git stash drop` removes the stash. Null otherwise, and when the system's shells
    /// cannot take it (on Windows, a `"` in a name): the page then shows no command.
    pub command: Option<String>,
}

/// `git.checkout`: the branch checked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckedOut {
    /// The local branch now checked out.
    pub branch: String,
    /// A local branch tracking the remote one was made.
    pub created: bool,
    /// Its upstream (`origin/feature`); null without one.
    pub upstream: Option<String>,
    /// As `project.state.ahead`, after the switch.
    pub ahead: u32,
    /// As `project.state.behind`, after the switch.
    pub behind: u32,
    /// The files changed on disk (0 when the branch was already checked out).
    pub files: u32,
    /// HEAD now.
    pub head_sha: String,
    /// With `mode`, when files were in the way: what happened to their changes. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<CheckoutChanges>,
}

/// `git.createBranch` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBranchParams {
    pub project: ProjectId,
    /// The new branch's name.
    pub name: String,
    /// Where it starts: `"HEAD"` or a commit's id (a branch by its commit from `git.refs`, so the new branch does
    /// not track it); `"HEAD"` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Check the new branch out at once.
    pub checkout: bool,
}

/// `git.createBranch`: the branch made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchCreated {
    pub branch: String,
    /// Its commit.
    pub sha: String,
    /// It was checked out.
    pub checked_out: bool,
    /// The files changed on disk (0 without `checkout`, and from HEAD).
    pub files: u32,
    /// HEAD now.
    pub head_sha: String,
}

/// `git.renameBranch` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameBranchParams {
    pub project: ProjectId,
    /// A local branch.
    pub from: String,
    /// Its new name.
    pub to: String,
}

/// `git.renameBranch`: the branch under its new name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchRenamed {
    /// The new name.
    pub branch: String,
    /// Its upstream, kept (`origin/feature`); null without one.
    pub upstream: Option<String>,
    /// It is the branch checked out.
    pub current: bool,
}

/// `git.deleteBranch` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteBranchParams {
    pub project: ProjectId,
    /// A local branch, not the current one.
    pub name: String,
    /// The person confirmed on the page that a branch with commits the current branch does not have goes too.
    #[serde(default)]
    pub unmerged: bool,
}

/// `git.deleteBranch`: the branch deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchDeleted {
    pub branch: String,
    /// The commit it was on: `git.createBranch` with `from` this commit makes it again.
    pub sha: String,
    /// The upstream it tracked; null without one.
    pub upstream: Option<String>,
    /// Its commits the current branch did not have (0: it was merged), at most 10 000.
    pub unmerged: u32,
}

// ---------------------------------------------------------------------------------------------------------------
// Open files: one file outside the added projects, opened by a person (`devtab open`)

/// An open file's id: `f_` and 10 base32 characters, given by the supervisor when a person opens the file.
pub type FileId = String;

/// What the page may do with an open file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FileMode {
    /// Read and write it (`openFile.save`, `openFile.restore`).
    #[default]
    Edit,
    /// Read it only; `reason` says why.
    Read,
}

/// Why an open file is read-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReadReason {
    /// A secret place: a secret's name (`.env`, keys, …), `~/.ssh`, `~/.aws`, keychains, browsers' data, the
    /// companion's own state, … — also when reached through a symlink.
    Secret,
    /// A file that runs by itself (`~/.zshrc`, `~/.gitconfig`, launch agents, …) while the setting
    /// `[files] executes = "read"` makes those read-only.
    Executes,
    /// Not on a local volume.
    Remote,
    /// Not UTF-8 text: shown as `windows-1252`, never written.
    NotUtf8,
    /// The person cannot write the file (no write permission, or another owner).
    ReadOnlyFile,
    /// The person asked for read-only (`devtab open --read-only`).
    Requested,
    /// The file was replaced by another one, moved, or became a symlink since it was opened: read-only until a
    /// person opens it again.
    Replaced,
}

/// How an open file came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OpenedVia {
    /// "Open With" of the system (the helper `devtab-open`).
    OpenWith,
    /// `devtab open` in the person's terminal.
    Terminal,
    /// A link of the companion's URL scheme (`devtab://file/…`) the person confirmed in the companion's window:
    /// always read-only (a link to a file of an added project opens as that project's file instead).
    Link,
    /// A path the person clicked in the output of a terminal of the page (`terminal.openPath`): always read-only (a
    /// file of an added project opens as that project's file instead).
    TerminalPage,
}

/// `page.activity` parameters: whether the page is visible and when it last got the focus. The companion sends
/// `open.requested` to the page that reported the latest focus (a visible one first); a page that never reported is
/// never sent one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageActivityParams {
    pub visible: bool,
    /// When the page last got the focus (ms since the epoch).
    pub focused_at: u64,
    /// The kinds of openings beyond `file` and `project` this connection claims: `scratch` (a scratch made or
    /// opened from the terminal or the menu bar comes to it as `open.requested`, its claim answering
    /// `kind: scratch`). A word the companion does not know is skipped. Send it only to a companion whose
    /// `welcome.events` names `scratch.changed`: an older one refuses the parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<Vec<String>>,
}

/// The kind of opening `page.activity.opens` names for a scratch.
pub const OPENS_SCRATCH: &str = "scratch";

/// `openFile.pending`: the tokens of openings waiting for this page (each lives `limits.openTokenMs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingOpens {
    pub tokens: Vec<String>,
}

/// `openFile.claim` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimParams {
    /// From `open.requested` or `openFile.pending`: 32 lowercase hexadecimal characters, claimed once.
    pub token: String,
}

/// `openFile.claim`: what the person opened — a file of its own (`kind: file`), a file inside an added project,
/// which opens as that project's file with the project's class (`kind: project`), or a scratch on disk they made or
/// opened from the terminal or the menu bar (`kind: scratch`, only for a page that named `scratch` in
/// `page.activity.opens`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Claimed {
    File(ClaimedFile),
    Project(ClaimedProjectFile),
    Scratch(ClaimedScratch),
}

/// `openFile.claim` of a scratch on disk: show it (`#/projects/scratches/<id>`); read and write it with `scratch.*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimedScratch {
    /// The scratch as `scratch.list` gives it.
    pub scratch: crate::scratch::ScratchSummary,
}

/// `openFile.claim` of a file outside the added projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimedFile {
    pub file: FileId,
    /// The file's name.
    pub name: String,
    /// The canonical path, with `~/` for the home folder.
    pub display_path: String,
    pub mode: FileMode,
    /// A file that runs by itself (`~/.zshrc`, launch agents, …): marked; each write has its own journal line and a
    /// "before" copy.
    pub executes: bool,
    /// Why `mode` is `read`; null in mode `edit`.
    pub reason: Option<ReadReason>,
    /// The line to show, 0-based (`devtab open --line 12` gives 11); null when not asked.
    pub line: Option<u32>,
    /// The column to show, 0-based, in characters of the line; null when not asked.
    pub column: Option<u32>,
}

/// `openFile.claim` of a file inside an added project: read and write it with the project's methods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimedProjectFile {
    pub project: ProjectId,
    pub path: RelPath,
    pub name: String,
    pub display_path: String,
    /// The project's class now.
    pub class: ProjectClass,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// One entry of `openFile.list`, the most recently opened first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenFileSummary {
    pub file: FileId,
    pub name: String,
    pub display_path: String,
    pub mode: FileMode,
    pub executes: bool,
    pub reason: Option<ReadReason>,
    pub via: OpenedVia,
    /// When a person last opened it (ms since the epoch).
    pub opened_at: u64,
}

/// Parameters naming an open file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileParams {
    pub file: FileId,
}

/// `openFile.save` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileSaveParams {
    pub file: FileId,
    /// `openFile.read.hash` of the version the edit started from; a file that changed since is not written
    /// (`conflict`).
    pub base_hash: String,
    /// The whole new text, with `\n` line ends (`\r\n` and `\r` are read as `\n`); the file keeps its byte order
    /// mark and line ends.
    pub text: String,
}

/// `openFile.save`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileSaved {
    /// The new version (the next `baseHash`).
    pub hash: String,
    pub mtime_ms: f64,
}

/// `openFile.history`: the companion's copies of the file, newest first (`source` is always `companion`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileHistory {
    pub points: Vec<HistoryPoint>,
}

/// Parameters naming a point of an open file's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilePointParams {
    pub file: FileId,
    /// A point of `openFile.history`.
    pub point: String,
}

/// `openFile.restore` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileRestoreParams {
    pub file: FileId,
    /// A point of `openFile.history` that keeps a version (`content: true`).
    pub point: String,
    /// The hash of the file's text as the page showed it (`openFile.read.hash`).
    pub current_hash: String,
}

/// `openFile.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileRestored {
    /// The point now on disk.
    pub restored: String,
    /// The copy "Before restore" of what was there; restoring it undoes the restore.
    pub before: String,
    /// The hash of the file's text now (the next `baseHash`).
    pub hash: String,
}

/// `companion.state.openFiles`: the setting for open files that run by themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenFilesState {
    /// `edit`: written with a mark (the default); `read`: read-only (`devtab files policy --executes`).
    pub executes: FileMode,
}

// ---------------------------------------------------------------------------------------------------------------
// The page's diagnostics (`log.write`)

/// The most records in one `log.write`.
pub const LOG_MAX_RECORDS: usize = 50;
/// The most bytes of one `log.write`'s parameters, as JSON.
pub const LOG_MAX_BATCH_BYTES: usize = 32 * 1024;
/// The most characters of a record's `msg` and of a field's text; longer is cut and the record marked `cut`.
pub const LOG_MAX_TEXT_CHARS: usize = 200;
/// The most fields of one record.
pub const LOG_MAX_FIELDS: usize = 12;

/// `log.write` parameters: a batch of the page's records, at most 32 KiB as JSON. A record not of this shape is
/// dropped and counted (`dropped`), the others are written; a `msg` or a field's text above 200 characters is cut
/// and the record marked `cut`, not refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogWriteParams {
    /// Random per page load (8 to 16 characters `A–Z a–z 0–9 - _`): groups one tab's records. The page does not
    /// keep it.
    #[schemars(regex(pattern = r"^[A-Za-z0-9_-]{8,16}$"))]
    pub visit: String,
    #[schemars(length(min = 1, max = 50))]
    pub records: Vec<BrowserLogRecord>,
}

/// One record of the page: an event, not a formatted text. The companion adds its own time, the connection (`conn`,
/// never the page's) and `src: "browser"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserLogRecord {
    /// The page's time (ms since the epoch), only for information: the companion writes its own.
    pub t: u64,
    pub level: BrowserLogLevel,
    /// Where it comes from: up to four dotted words (`projects.autosave`).
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_]{0,23}(\.[a-z][a-z0-9_]{0,23}){0,3}$"))]
    pub cat: String,
    /// A constant English sentence of the code, not a formatted text; at most 200 characters. Paths in it are written
    /// `<path>`.
    #[schemars(length(max = 200))]
    pub msg: String,
    pub ctx: BrowserLogContext,
    /// The id of the call the record is about (the page's own, echoed in the answer).
    #[serde(default)]
    pub call: Option<u64>,
    /// At most 12 fields named `^[a-z][a-zA-Z0-9]{0,31}$`; scalar values only, a text of at most 200 characters.
    #[serde(default)]
    #[schemars(extend("maxProperties" = 12, "propertyNames" = {"pattern": "^[a-z][a-zA-Z0-9]{0,31}$"}))]
    pub fields: Option<BTreeMap<String, Option<BrowserLogValue>>>,
    #[serde(default)]
    pub fatal: Option<bool>,
}

/// A field's value: a text, a number or a flag (or null).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BrowserLogValue {
    Text(#[schemars(length(max = 200))] String),
    Number(serde_json::Number),
    Flag(bool),
}

/// A record's level.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserLogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// The part of the extension a record comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserLogContext {
    Page,
    Worker,
    Popup,
    Viewer,
}

/// The most detail the companion takes from the page, or `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserLogAccepts {
    Debug,
    Info,
    Warn,
    Error,
    Off,
}

/// `log.write`: what the companion took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogWriteResult {
    /// Records written to `logs/browser.log`.
    pub accepted: u32,
    /// Records not written: of a wrong shape, below the level, over the companion's rate.
    pub dropped: u32,
    /// The most detail the companion takes from the page now; the page sends nothing below it.
    pub level: BrowserLogAccepts,
    /// Set when records were dropped over the rate: wait this long before the next batch.
    pub retry_after_ms: Option<u64>,
}

// ---------------------------------------------------------------------------------------------------------------
// The terminal (D79): sessions kept by the companion, watched and typed into from the page as far as the
// terminal's position allows. The page never names a program, an argument, a variable or an absolute path.

pub use crate::admin::TerminalPosition;

/// `terminal.state`: the position and the sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalState {
    pub position: TerminalPosition,
    /// When the position was set, in milliseconds since the epoch; 0 for the default.
    pub position_since_ms: u64,
    /// The system said the caller is not sandboxed. Without that, every other terminal method answers
    /// `terminal-unsafe-peer`.
    pub peer_known: bool,
    /// After how long a session of the page without a view ends by itself, in milliseconds (`terminal.setLostAfter`,
    /// `devtab terminal lost-after`); null: never.
    pub lost_after_ms: Option<u64>,
    /// Every session, by `startedMs`, then by id; empty when the position is `off` or `peerKnown` is false.
    pub sessions: Vec<TerminalSession>,
}

/// Whose a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SessionOrigin {
    /// A shell the page opened (`terminal.open`).
    Page,
    /// A program the person started in a terminal of their own with `devtab run`: watched, never typed into.
    Person,
}

/// Whether a session's program still runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SessionState {
    Running,
    Exited,
}

/// One session of `terminal.state`: no path, no argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalSession {
    /// `t_` and 10 base32 characters.
    #[schemars(regex(pattern = r"^t_[a-z2-7]{10}$"))]
    pub session: String,
    pub origin: SessionOrigin,
    pub state: SessionState,
    /// The exit code, once the program exited with one: 0–255 on macOS and Linux; on Windows the process's exit code
    /// as the system gives it, an unsigned 32-bit number (`0xC000013A`, a console's Ctrl+C, is 3221225786).
    #[schemars(range(min = -2_147_483_648_i64, max = 4_294_967_295_i64))]
    pub code: Option<i64>,
    /// The name of the program in front (its file's name, at most 64 characters); for a person's session the title
    /// `devtab run` gave, or its program's name.
    #[schemars(length(max = 64))]
    pub title: String,
    pub columns: u16,
    pub rows: u16,
    /// When it started, in milliseconds since the epoch, by the companion's clock.
    pub started_ms: u64,
    /// Attachments now.
    pub viewers: u32,
    /// A program other than the shell is in front (always false for a person's session).
    pub busy: bool,
    /// The offset of the output's end: how many bytes the program wrote.
    pub end: u64,
    /// Since when a running session of the page has had no view (no attachment), in milliseconds since the epoch by
    /// the companion's clock; null while it has one, and for the person's sessions and exited ones.
    pub without_view_since_ms: Option<u64>,
    /// When it ends by `lostAfterMs`, at the earliest (the companion looks once a minute, and only once it was awake
    /// five minutes since the last view left); null while it has a view, with `lostAfterMs` null, for the person's
    /// sessions and exited ones.
    pub ends_at_ms: Option<u64>,
}

/// `terminal.open` parameters: the size, where the shell starts, the page's theme. The shell is the person's, by
/// the companion's rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalOpenParams {
    /// 2 to `limits.maxTerminalColumns`.
    #[schemars(range(min = 2))]
    pub columns: u32,
    /// 1 to `limits.maxTerminalRows`.
    #[schemars(range(min = 1))]
    pub rows: u32,
    pub start: TerminalStart,
    /// The page's theme: the shell's `COLORFGBG` follows it; without it the shell gets none.
    #[serde(default)]
    pub background: Option<TerminalBackground>,
    /// Let the companion mark the shell's prompts and commands (OSC 133), so that the page can tell when a command
    /// finishes: zsh, bash, fish and PowerShell, without changing the person's files. False when left out.
    #[serde(default)]
    pub shell_marks: bool,
}

/// Where a shell starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TerminalStart {
    /// The person's home folder.
    Home,
    /// An added project's root (of either class), or a folder inside it by the path rules (`invalid-path`,
    /// `protected-path`, `outside-project`; not a folder: `not-found`).
    Project {
        project: ProjectId,
        #[serde(default)]
        path: Option<RelPath>,
    },
    /// The folder the program in front of another session is in now (the home folder when that cannot be told).
    Like {
        #[schemars(regex(pattern = r"^t_[a-z2-7]{10}$"))]
        session: String,
    },
}

/// The page's theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalBackground {
    Dark,
    Light,
}

/// `terminal.open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalOpened {
    #[schemars(regex(pattern = r"^t_[a-z2-7]{10}$"))]
    pub session: String,
    /// The shell's name.
    pub title: String,
    /// Whether the shell marks its prompts and commands: `on`; `off` (not asked, or the companion could not write
    /// its scripts); `unsupported` (a shell the companion cannot mark without the person's files: sh, dash, ksh,
    /// tcsh, csh, cmd).
    pub marks: ShellMarksState,
}

/// Whether a shell marks its prompts and commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ShellMarksState {
    On,
    Off,
    Unsupported,
}

impl ShellMarksState {
    pub fn as_str(self) -> &'static str {
        match self {
            ShellMarksState::On => "on",
            ShellMarksState::Off => "off",
            ShellMarksState::Unsupported => "unsupported",
        }
    }
}

/// `terminal.attach` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAttachParams {
    pub session: String,
    /// The offset to start from: none or older than what is kept — the oldest kept (`truncated` when older);
    /// beyond `end` — `invalid-params`.
    #[serde(default)]
    pub from: Option<u64>,
}

/// One `stream` frame of `terminal.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TerminalAttachPart {
    /// The first frame: the attachment's id (for `terminal.ack`, `terminal.input`, `terminal.resize`), where its
    /// output starts, the size, whether it may type and whether it leads the size.
    Start {
        #[schemars(regex(pattern = r"^a_[a-z2-7]{10}$"))]
        attachment: String,
        session: String,
        from: u64,
        end: u64,
        truncated: bool,
        columns: u16,
        rows: u16,
        input: bool,
        lead: bool,
    },
    /// Output from `offset`: base64 of at most `limits.terminalFrameBytes` bytes. Acknowledge it with `terminal.ack`:
    /// no more than `limits.terminalCreditBytes` are sent ahead of what was acknowledged.
    Output { offset: u64, data: String },
    /// The size changed (the lead attachment's, or the person's terminal).
    Resize { columns: u16, rows: u16 },
    /// The position changed: typing is allowed now, or not.
    Input { input: bool },
    /// This attachment became the lead (it typed last), or stopped being it.
    Lead { lead: bool },
    /// Its credit ran out for longer than the companion waits: the program no longer waits for this attachment.
    Lagging,
    /// The output before `to` left what is kept: reset the screen and go on from `to`.
    Skip { to: u64 },
}

/// `terminal.attach`: the stream's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAttachEnd {
    pub reason: AttachEndReason,
    /// The exit code, when the program exited with one: 0–255 on macOS and Linux; on Windows the process's exit code
    /// as the system gives it, an unsigned 32-bit number (`0xC000013A`, a console's Ctrl+C, is 3221225786).
    #[schemars(range(min = -2_147_483_648_i64, max = 4_294_967_295_i64))]
    pub code: Option<i64>,
}

/// Why a stream of `terminal.attach` ended. A `cancel` of the call ends it with the error `cancelled` instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AttachEndReason {
    /// The program exited.
    Exited,
    /// The session was ended: `terminal.end`, `devtab terminal end`, the menu bar, a stop of the companion.
    Ended,
    /// The position became `off`.
    Position,
    /// The companion dropped the exited session (too many kept, or kept long enough).
    Dropped,
}

/// `terminal.ack` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAckParams {
    pub attachment: String,
    /// 1 to what was sent and not acknowledged yet.
    #[schemars(range(min = 1))]
    pub bytes: u64,
}

/// `terminal.input` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalInputParams {
    pub attachment: String,
    /// Base64 of 1 to `limits.maxTerminalInputBytes` bytes. The attachment becomes the lead.
    pub data: String,
}

/// `terminal.resize` parameters: the bounds of `terminal.open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalResizeParams {
    pub attachment: String,
    #[schemars(range(min = 2))]
    pub columns: u32,
    #[schemars(range(min = 1))]
    pub rows: u32,
}

/// `terminal.resize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalResized {
    /// False when the attachment is not the lead: the size stays.
    pub applied: bool,
}

pub use crate::admin::LostAfter;

/// `terminal.lease` parameters: the attachments of this connection that open pages still hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalLeaseParams {
    /// At most `limits.maxTerminalSessions` × `limits.maxTerminalViewers` ids; an unknown id, or one of another
    /// connection, is passed over.
    pub attachments: Vec<String>,
}

/// `terminal.lease`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalLeased {
    /// The attachments of this connection older than a minute that the list left out: detached now, their streams
    /// end with `cancelled`.
    pub dropped: Vec<String>,
}

/// `terminal.setLostAfter` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalSetLostAfterParams {
    /// After how long a session of the page without a view ends: `15m`, `1h`, `8h`, `24h`, `1w` or `never`.
    pub after: LostAfter,
}

/// `terminal.setLostAfter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalLostAfterSet {
    /// The setting now, in milliseconds; null: never.
    pub lost_after_ms: Option<u64>,
    /// Whether this call changed it.
    pub changed: bool,
}

/// `terminal.end` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalEndParams {
    pub session: String,
}

/// `terminal.end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalSessionEnded {
    /// False when the session had exited already: its record is gone now.
    pub ended: bool,
}

/// `terminal.notify` parameters: what happened in a session, for a system notification through the companion's menu
/// bar program. Without `text` the companion words it itself from `kind`, the numbers and the session's title;
/// `text` is the program's own words, taken only when the position is `allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalNotifyParams {
    #[schemars(regex(pattern = r"^t_[a-z2-7]{10}$"))]
    pub session: String,
    pub kind: NoticeKind,
    /// What a waiting program needs (only with `waiting`).
    #[serde(default)]
    pub need: Option<NoticeNeed>,
    /// How long the command ran, in whole seconds: 0 to 604800.
    #[serde(default)]
    #[schemars(range(max = 604_800))]
    pub seconds: Option<u32>,
    /// The command's exit code, as a session's: 0–255 on macOS and Linux; on Windows the process's exit code as the
    /// system gives it, an unsigned 32-bit number (`0xC000013A`, a console's Ctrl+C, is 3221225786), or as a signed
    /// one reads it.
    #[serde(default)]
    #[schemars(range(min = -2_147_483_648_i64, max = 4_294_967_295_i64))]
    pub code: Option<i64>,
    /// The program's own title and text (position `allow` only), cleaned by the companion: control characters and
    /// marks of direction taken out, every run of white space one space; then 1 to
    /// `limits.maxTerminalNoticeTitleChars` and 1 to `limits.maxTerminalNoticeBodyChars` characters. Plain text,
    /// never markup.
    #[serde(default)]
    pub text: Option<TerminalNoticeText>,
}

/// What happened in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeKind {
    /// A program waits for the person.
    Waiting,
    /// A command finished.
    Finished,
    /// A command failed.
    Failed,
    /// A program sent a message.
    Message,
}

impl NoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NoticeKind::Waiting => "waiting",
            NoticeKind::Finished => "finished",
            NoticeKind::Failed => "failed",
            NoticeKind::Message => "message",
        }
    }
}

/// What a waiting program needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeNeed {
    Permission,
    Question,
    Auth,
}

/// A program's own words for a notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalNoticeText {
    pub title: String,
    pub body: String,
}

/// `terminal.notify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalNotified {
    /// The notification's id, `n_` and 10 base32 characters: a click on it comes back as `terminal.reveal`.
    #[schemars(regex(pattern = r"^n_[a-z2-7]{10}$"))]
    pub notice: String,
    /// `running`: the menu bar program asked the companion within the last ten seconds and shows the notification
    /// within a few seconds. `absent`: it is not running, and the notification is not kept for it.
    pub menu_bar: MenuBarPresence,
}

/// Whether the companion's menu bar program is there to show a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MenuBarPresence {
    Running,
    Absent,
}

impl MenuBarPresence {
    pub fn as_str(self) -> &'static str {
        match self {
            MenuBarPresence::Running => "running",
            MenuBarPresence::Absent => "absent",
        }
    }
}

/// `terminal.setPosition` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalSetPositionParams {
    pub position: TerminalPosition,
}

/// `terminal.setPosition`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPositionSet {
    pub position: TerminalPosition,
    /// When it was set, in milliseconds since the epoch.
    pub position_since_ms: u64,
    /// Whether this call moved it.
    pub changed: bool,
    /// Sessions the move ended (`off` ends the page's sessions).
    pub ended: u32,
}

// The links in a terminal's output (step 21): the page reads a path or an address on the screen; the companion
// checks the path in its own folders and opens what the person clicked. No answer carries an absolute path.

/// `terminal.resolvePath` parameters: a session and the text the page read under the pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalResolvePathParams {
    pub session: String,
    /// 1 to `limits.maxTerminalPathChars` characters, no control character: an absolute path, `~/…` (the home folder
    /// of the companion's sessions) or a path relative to the folder of the program in front of the session; after
    /// it a line and column may follow — `:12`, `:12:5`, `(12)`, `(12,5)`, counted from 1.
    #[schemars(length(min = 1))]
    pub text: String,
}

/// What a path names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPathKind {
    File,
    Folder,
}

/// Where a path is: an added project and the path inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPathPlace {
    pub project: ProjectId,
    /// The path inside the project (`""` for its root).
    pub path: RelPath,
}

/// `terminal.resolvePath`: whether the path is there. Never an absolute path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TerminalPathResolved {
    Found(TerminalPathFound),
    Missing(TerminalPathMissing),
}

/// A path that is there: a file or a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPathFound {
    /// Always true.
    #[schemars(extend("const" = true))]
    pub found: bool,
    pub kind: TerminalPathKind,
    /// True for a file whose first bytes are an image the page shows (PNG, JPEG, GIF, WebP, AVIF, BMP, ICO: never
    /// told by its name; an SVG is text); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("const" = true))]
    pub image: Option<bool>,
    /// The line the text named, counted from 1.
    pub line: Option<u32>,
    /// The column the text named, counted from 1.
    pub column: Option<u32>,
    /// The added project the path is in, and the path inside it; null outside the projects and inside `.git`.
    pub place: Option<TerminalPathPlace>,
}

/// A path that is not there, or cannot be told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPathMissing {
    /// Always false.
    #[schemars(extend("const" = false))]
    pub found: bool,
    pub reason: TerminalPathMissingReason,
}

/// Why a path was not found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPathMissingReason {
    /// No file or folder there (a device or a socket counts as none).
    Missing,
    /// A relative path, and the companion cannot tell the folder it starts in: the session is the person's (`devtab
    /// run`), or the folder of its program in front cannot be read.
    NoDirectory,
}

/// `terminal.findPath` parameters: the text under the pointer, where a path may start in it, the folders a bare
/// name may be in and the ways of reading it. Offsets count characters (Unicode scalar values) of `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalFindPathParams {
    pub session: String,
    /// 1 to `limits.maxTerminalPathChars` characters, no control character: the rows under the pointer as the page
    /// joined them (a row the program wrapped joined with one space).
    #[schemars(length(min = 1))]
    pub text: String,
    /// The character under the pointer: less than the text's length, not white space.
    pub hover: u32,
    /// 1 to `limits.maxTerminalPathStarts`, each at or before `hover`, no two of one kind at one place; tried in
    /// this order.
    #[schemars(length(min = 1))]
    pub starts: Vec<TerminalPathStart>,
    /// 0 to `limits.maxTerminalPathBases` folders a bare name may be in, each as `terminal.resolvePath`'s text (an
    /// absolute path, `~/…`, or from the session's folder); one that is not a folder is left out without a word.
    /// Tried after the session's folder, in this order.
    #[serde(default)]
    pub bases: Vec<String>,
    /// The ways of reading the text, tried in this order: not empty, no repeats.
    #[schemars(length(min = 1))]
    pub views: Vec<TerminalPathView>,
}

/// Where a path may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPathStart {
    /// A character of `text`, at or before `hover`.
    pub at: u32,
    pub kind: TerminalPathStartKind,
}

/// How the page found a start. A relative path from a `root` start is taken from the session's folder only; from
/// any other, from the session's folder and then each base. A start whose text is absolute or `~/…` is taken from
/// there, whatever its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPathStartKind {
    /// `/`, `~/`, `./`, `../`, `file:///`, a path after `a/` or `b/` of a diff, a drive on Windows.
    Root,
    /// Just inside an opening quote.
    Quoted,
    /// The line's content after its list marker.
    Line,
    /// The start of a word left of the pointer.
    Word,
    /// The start of a run of one style.
    Style,
}

/// A way of reading the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPathView {
    /// As printed.
    Plain,
    /// Without a shell's backslash escapes (`\ ` is a space).
    Unescaped,
    /// `%XX` decoded as UTF-8 (a `file://` address).
    Percent,
}

/// `terminal.findPath`: the longest path that is there and covers the pointer, as offsets into the text. Never a
/// name read in a folder, never an absolute path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TerminalPathFoundIn {
    Found(TerminalPathSpan),
    Missing(TerminalFindPathMissing),
}

/// A path found in the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalPathSpan {
    /// Always true.
    #[schemars(extend("const" = true))]
    pub found: bool,
    /// The first character of the path in `text` (its start, `file://` included).
    pub start: u32,
    /// The character after the path, its line suffix and trailing punctuation left out (escapes in it included).
    pub end: u32,
    pub kind: TerminalPathKind,
    /// As `terminal.resolvePath`'s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("const" = true))]
    pub image: Option<bool>,
    /// The line the suffix after `end` named, counted from 1.
    pub line: Option<u32>,
    /// The column the suffix after `end` named, counted from 1.
    pub column: Option<u32>,
    /// As `terminal.resolvePath`'s.
    pub place: Option<TerminalPathPlace>,
    /// The base the path was found in, its place in `bases` from 0; null for a path from its root or the session's
    /// folder.
    pub base: Option<u32>,
    /// The way of reading the text it was found in.
    pub view: TerminalPathView,
}

/// No path found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalFindPathMissing {
    /// Always false.
    #[schemars(extend("const" = false))]
    pub found: bool,
    pub reason: TerminalFindPathMissingReason,
}

/// Why `terminal.findPath` found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalFindPathMissingReason {
    /// Nothing there covers the pointer.
    Missing,
    /// Only relative starts, and neither the session's folder nor a base to take them from.
    NoDirectory,
    /// `limits.terminalPathMs` ran out, or the session's previous question is still being answered: asked again
    /// later, it may be found.
    TooSlow,
}

/// What `terminal.openPath` does with a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalOpenAction {
    /// A file opens in the page's editor: a file of an added project as that project's file, another one read-only.
    /// A folder is shown as with `reveal`.
    Editor,
    /// The path is shown in the system's file manager.
    Reveal,
    /// A file is handed to the system's default program for its type: what runs is the system's choice. A folder is
    /// shown as with `reveal`.
    System,
}

/// `terminal.openPath` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalOpenPathParams {
    pub session: String,
    /// As `terminal.resolvePath`'s: the path is resolved again.
    #[schemars(length(min = 1))]
    pub text: String,
    pub action: TerminalOpenAction,
    /// The folder a relative `text` is taken from instead of the session's: as a base of `terminal.findPath`
    /// (`bases[base]` of the question that found it), and under the same rules; it does not change an absolute or
    /// `~/…` text. A text with a space that is not there as written is looked for as `terminal.findPath` looks
    /// (any kind of space, the volume's case), the whole text one path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

/// `terminal.openPath`: what was done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "opened", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TerminalPathOpened {
    /// An opening waits for a page of this connection's extension: `openFile.claim` takes it once, within
    /// `limits.openTokenMs` (`#/projects/open/<token>`). No `open.requested` is sent and no browser is started.
    Editor {
        /// 32 lowercase hexadecimal characters.
        #[schemars(regex(pattern = r"^[0-9a-f]{32}$"))]
        token: String,
    },
    /// The system's file manager was started on it.
    Reveal,
    /// The file was handed to the system's default program for its type.
    System,
    /// An `editor` click on an image the page shows: the companion keeps it open for this connection's extension
    /// (`terminal.readImage`, `#/projects/images/<id>`) until it restarts. The same file from the same extension has
    /// the same id. No browser is started.
    Image {
        /// `i_` and 10 base32 characters.
        #[schemars(regex(pattern = r"^i_[a-z2-7]{10}$"))]
        image: String,
    },
}

/// `terminal.openAddress` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalOpenAddressParams {
    /// An `http` or `https` address with a host: 1 to `limits.maxTerminalAddressChars` characters, no control
    /// character and no space.
    #[schemars(length(min = 1))]
    pub url: String,
}

/// `terminal.openAddress`: the system's default browser was given the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAddressOpened {
    /// Always true.
    #[schemars(extend("const" = true))]
    pub opened: bool,
}

/// `terminal.readImage` parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalReadImageParams {
    /// An image `terminal.openPath` opened for this connection's extension: `i_` and 10 base32 characters.
    #[schemars(regex(pattern = r"^i_[a-z2-7]{10}$"))]
    pub image: String,
}

/// `terminal.readImage`: the image as it is on disk now, read again by every call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalImage {
    /// The last name of its path, without the folders.
    pub name: String,
    /// Its media type, from its first bytes: `image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/avif`,
    /// `image/bmp` or `image/x-icon`.
    #[serde(rename = "type")]
    pub media_type: TerminalImageType,
    /// Bytes, at most `limits.maxTerminalImageBytes`.
    pub size: u64,
    pub mtime_ms: f64,
    /// The added project it is in, and the path inside it; null outside the projects.
    pub place: Option<TerminalPathPlace>,
    /// The file's bytes in standard base64, with padding.
    pub data: String,
}

/// The media type of an image from a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum TerminalImageType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/avif")]
    Avif,
    #[serde(rename = "image/bmp")]
    Bmp,
    #[serde(rename = "image/x-icon")]
    Ico,
}
