//! The method table and the generated contract: JSON schemas of every method, event, frame and error, and the
//! API reference (`docs/api.md`). `cargo run -p devtab-companion-api --bin schema` writes them;
//! `-- --check` fails when the committed files differ.

use crate::envelope::{ClientFrame, ServerFrame};
use crate::errors::ErrorCode;
use crate::events::EVENTS;
use crate::folder_window::FolderAsked;
use crate::limits::Limits;
use crate::methods::{
    BranchCreated, BranchDeleted, BranchRenamed, CheckedOut, CheckoutParams, ClaimParams, Claimed,
    ClassResult, CommitMessages, CommitOutput, CommitParams, CommitResult, CompanionState,
    CompletionNames, CompletionNamesParams, CompletionPaths, CompletionPathsParams,
    CreateBranchParams, CreateParams, Created, DeleteBranchParams, DeleteParams, Deleted,
    DiffParams, DiffSides, Empty, EnvCaptured, FetchParams, Fetched, FileHistory, FileParams,
    FilePointParams, FileRestoreParams, FileRestored, FileSaveParams, FileSaved, FileText,
    FindParams, FoundFile, GitBlame, GitBlameParams, GitBlockHistory, GitBlockHistoryParams,
    GitChanges, GitChangesParams, GitDiff, GitDiffParams, GitFileAt, GitFileAtParams,
    GitGraphCompare, GitGraphCompareParams, GitGraphContaining, GitGraphContainingParams,
    GitGraphFind, GitGraphFindParams, GitGraphOpen, GitGraphOpenParams, GitGraphRows,
    GitGraphRowsParams, GitHunks, GitIdentity, GitLog, GitLogParams, GitRefs, GitShow,
    GitShowParams, GitStatus, HistoryContent, HistoryFile, HistoryFileParams, HistoryGroup,
    HistoryGroupParams, HistoryMarkParams, HistoryProject, HistoryProjectParams,
    HistoryPutMarkParams, HistoryRenameMarkParams, LocationSummary, LogWriteParams, LogWriteResult,
    Mark, NoParams, OpenFileSummary, Outgoing, PageActivityParams, PathParams, PendingOpens,
    PointParams, ProjectParams, ProjectStateResult, ProjectSummary, Pulled, PushOutput, PushParams,
    Pushed, RenameBranchParams, RenameParams, RequestAddParams, RequestAdded, RestoreParams,
    Restored, RollbackParams, RolledBack, SaveParams, Saved, SearchDone, SearchFile, SearchParams,
    SymbolsFindParams, SymbolsFound, SymbolsOutline, SymbolsStatus, TerminalAckParams,
    TerminalAttachEnd, TerminalAttachParams, TerminalAttachPart, TerminalEndParams,
    TerminalInputParams, TerminalNotified, TerminalNotifyParams, TerminalOpenParams,
    TerminalOpened, TerminalPositionSet, TerminalResizeParams, TerminalResized,
    TerminalSessionEnded, TerminalSetPositionParams, TerminalState, TreeList, UndoParams,
    UndoneCommit, Written,
};
use crate::methods::{
    TerminalAddressOpened, TerminalFindPathParams, TerminalImage, TerminalOpenAddressParams,
    TerminalOpenPathParams, TerminalPathFoundIn, TerminalPathOpened, TerminalPathResolved,
    TerminalReadImageParams, TerminalResolvePathParams,
};
use crate::profile::{
    OwnProfile, ProfileChooseParams, ProfileSetBrowserParams, ProfileSetNameParams, ProfilesList,
};
use crate::scratch::{
    ScratchParams, ScratchRenameParams, ScratchSummary, ScratchText, ScratchWriteParams,
};
use schemars::{Schema, schema_for};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Who may call a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Not about one project.
    Companion,
    /// Any added project (view or mine).
    AnyProject,
    /// A writable ("mine") project only; a view project answers `not-mine`.
    MineProject,
    /// Any open file of `openFile.list` (`file` names it), in either mode.
    File,
    /// An open file in mode `edit` only; one in mode `read` answers `not-editable`.
    EditFile,
    /// The terminal, watching: a caller the system said is not sandboxed (else `terminal-unsafe-peer`) and the
    /// position `watch` or `allow` (else `terminal-not-allowed`).
    TerminalWatch,
    /// The terminal, typing: such a caller and the position `allow`.
    TerminalInput,
    /// The terminal's switch: such a caller, in any position.
    TerminalSwitch,
}

impl Scope {
    /// The scope as the contract names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Companion => "companion",
            Scope::AnyProject => "project",
            Scope::MineProject => "mine",
            Scope::File => "file",
            Scope::EditFile => "file-edit",
            Scope::TerminalWatch => "terminal-watch",
            Scope::TerminalInput => "terminal-input",
            Scope::TerminalSwitch => "terminal-switch",
        }
    }

    /// The scope as the reference table names it.
    pub fn words(self) -> &'static str {
        match self {
            Scope::Companion => "companion",
            Scope::AnyProject => "any project",
            Scope::MineProject => "mine project",
            Scope::File => "open file",
            Scope::EditFile => "open file, edit",
            Scope::TerminalWatch => "terminal (watch or allow)",
            Scope::TerminalInput => "terminal (allow)",
            Scope::TerminalSwitch => "terminal (any position)",
        }
    }
}

/// One method of the API.
pub struct MethodInfo {
    pub name: &'static str,
    pub scope: Scope,
    pub summary: &'static str,
    pub params: fn() -> Schema,
    pub result: fn() -> Schema,
    /// The schema of `stream` frames, for streaming methods.
    pub stream: Option<fn() -> Schema>,
}

/// Every method this companion offers, in the order of the reference.
pub const METHODS: &[MethodInfo] = &[
    MethodInfo {
        name: "companion.state",
        scope: Scope::Companion,
        summary: "The companion's state: versions, server state, problems.",
        params: || schema_for!(NoParams),
        result: || schema_for!(CompanionState),
        stream: None,
    },
    MethodInfo {
        name: "companion.pause",
        scope: Scope::Companion,
        summary: "Pauses writing everywhere at once: every write answers `paused` until `devtab resume` in a terminal \
                  (the page cannot resume).",
        params: || schema_for!(NoParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "log.write",
        scope: Scope::Companion,
        summary: "The page hands records of its own log to the companion, which writes them to `logs/browser.log`, \
                  apart from its own. Listed in `welcome.methods` only while the person turned it on \
                  (`devtab log browser on`); otherwise `unknown-method`. Not written to the journal.",
        params: || schema_for!(LogWriteParams),
        result: || schema_for!(LogWriteResult),
        stream: None,
    },
    MethodInfo {
        name: "projects.list",
        scope: Scope::Companion,
        summary: "The projects of the page's profile with their class, branch and state.",
        params: || schema_for!(NoParams),
        result: || schema_for!(Vec<ProjectSummary>),
        stream: None,
    },
    MethodInfo {
        name: "project.state",
        scope: Scope::AnyProject,
        summary: "One project: class, branch, upstream, hooks.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(ProjectStateResult),
        stream: None,
    },
    MethodInfo {
        name: "events.subscribe",
        scope: Scope::AnyProject,
        summary: "Start sending this connection the project's events.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "events.unsubscribe",
        scope: Scope::AnyProject,
        summary: "Stop sending this connection the project's events.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "tree.list",
        scope: Scope::AnyProject,
        summary: "The entries of one folder (.git left out, symlinks out of the project shown as leaves).",
        params: || schema_for!(PathParams),
        result: || schema_for!(TreeList),
        stream: None,
    },
    MethodInfo {
        name: "file.read",
        scope: Scope::AnyProject,
        summary: "The text of a file (secrets too, flagged); binary and too large files are refused.",
        params: || schema_for!(PathParams),
        result: || schema_for!(FileText),
        stream: None,
    },
    MethodInfo {
        name: "files.find",
        scope: Scope::AnyProject,
        summary: "Files whose path matches a fuzzy query.",
        params: || schema_for!(FindParams),
        result: || schema_for!(Vec<FoundFile>),
        stream: None,
    },
    MethodInfo {
        name: "completion.names",
        scope: Scope::AnyProject,
        summary: "Names of the project that continue the word being typed, from the server's index (parsed out of \
                  the files; nothing of the project runs). By name, not by type; one item per name; the edited \
                  file's own declarations and secret files left out. Its own rate (`completionsPerSecond`); a \
                  success leaves no line in the journal.",
        params: || schema_for!(CompletionNamesParams),
        result: || schema_for!(CompletionNames),
        stream: None,
    },
    MethodInfo {
        name: "completion.paths",
        scope: Scope::AnyProject,
        summary: "Files and folders that continue a path being typed in a file of the project: only inside the \
                  project, never `.git`, a secret or a symlink out; dot names only when asked for. Its own rate \
                  (`completionsPerSecond`); a success leaves no line in the journal.",
        params: || schema_for!(CompletionPathsParams),
        result: || schema_for!(CompletionPaths),
        stream: None,
    },
    MethodInfo {
        name: "symbols.find",
        scope: Scope::AnyProject,
        summary: "Where a name is declared, from the server's index of the project (parsed out of the files; nothing \
                  of the project runs): every declaration with its file and the range of its name; exact names by \
                  default. By name, not by type; never a declaration outside the project, under `.git` or in a \
                  secret file.",
        params: || schema_for!(SymbolsFindParams),
        result: || schema_for!(SymbolsFound),
        stream: None,
    },
    MethodInfo {
        name: "symbols.outline",
        scope: Scope::AnyProject,
        summary: "The declarations of one file as a tree, from its syntax (no language server runs); the path rules \
                  and refusals of `file.read`; empty for a secret file.",
        params: || schema_for!(PathParams),
        result: || schema_for!(SymbolsOutline),
        stream: None,
    },
    MethodInfo {
        name: "symbols.status",
        scope: Scope::AnyProject,
        summary: "Whether the server still builds its index of the project, and its counts; `symbols.changed` tells \
                  when it changes.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(SymbolsStatus),
        stream: None,
    },
    MethodInfo {
        name: "search.start",
        scope: Scope::AnyProject,
        summary: "Text search in the project, streamed per file; cancellable.",
        params: || schema_for!(SearchParams),
        result: || schema_for!(SearchDone),
        stream: Some(|| schema_for!(SearchFile)),
    },
    MethodInfo {
        name: "git.status",
        scope: Scope::AnyProject,
        summary: "Changed and unversioned files, grouped as in a commit window; whether HEAD can be undone.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(GitStatus),
        stream: None,
    },
    MethodInfo {
        name: "git.identity",
        scope: Scope::AnyProject,
        summary: "git's user name and email and whether commits are signed.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(GitIdentity),
        stream: None,
    },
    MethodInfo {
        name: "diff.sides",
        scope: Scope::AnyProject,
        summary: "Both sides of a file's diff: HEAD, the index, a commit or a history point against the disk.",
        params: || schema_for!(DiffParams),
        result: || schema_for!(DiffSides),
        stream: None,
    },
    MethodInfo {
        name: "git.hunks",
        scope: Scope::AnyProject,
        summary: "The hunks of a file, HEAD against the disk.",
        params: || schema_for!(PathParams),
        result: || schema_for!(GitHunks),
        stream: None,
    },
    MethodInfo {
        name: "git.refs",
        scope: Scope::AnyProject,
        summary: "The branches and tags of the project's repository with their commits, the current branch, and the \
                  branch to compare a branch with (`main`); local branches with their upstream, how far they are \
                  from it and the time of their commit, and the branches switched to recently.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(GitRefs),
        stream: None,
    },
    MethodInfo {
        name: "git.log",
        scope: Scope::AnyProject,
        summary: "The commits of the project, a folder or a file, newest first, page by page; from one commit or \
                  from HEAD and every branch; by text of the message and by author.",
        params: || schema_for!(GitLogParams),
        result: || schema_for!(GitLog),
        stream: None,
    },
    MethodInfo {
        name: "git.show",
        scope: Scope::AnyProject,
        summary: "One commit: its whole message and the files it changed against its first parent, with lines \
                  added and removed.",
        params: || schema_for!(GitShowParams),
        result: || schema_for!(GitShow),
        stream: None,
    },
    MethodInfo {
        name: "git.changes",
        scope: Scope::AnyProject,
        summary: "The files that differ between two revisions — a commit and another, a commit and the files on \
                  disk (`now`), or what a branch did since it parted from another (`mergeBase`).",
        params: || schema_for!(GitChangesParams),
        result: || schema_for!(GitChanges),
        stream: None,
    },
    MethodInfo {
        name: "git.diff",
        scope: Scope::AnyProject,
        summary: "Both texts of one file between two revisions and their hunks, as `diff.sides` gives them.",
        params: || schema_for!(GitDiffParams),
        result: || schema_for!(GitDiff),
        stream: None,
    },
    MethodInfo {
        name: "git.fileAt",
        scope: Scope::AnyProject,
        summary: "The text of one file in a commit.",
        params: || schema_for!(GitFileAtParams),
        result: || schema_for!(GitFileAt),
        stream: None,
    },
    MethodInfo {
        name: "git.blame",
        scope: Scope::AnyProject,
        summary: "Who wrote each line of a file — now, or in a commit — and in which commit; the lines not \
                  committed yet.",
        params: || schema_for!(GitBlameParams),
        result: || schema_for!(GitBlame),
        stream: None,
    },
    MethodInfo {
        name: "git.blockHistory",
        scope: Scope::AnyProject,
        summary: "The commits that changed a block of lines of a file, newest first, with the block before and \
                  after each; `cancel` stops it.",
        params: || schema_for!(GitBlockHistoryParams),
        result: || schema_for!(GitBlockHistory),
        stream: None,
    },
    MethodInfo {
        name: "git.graph.open",
        scope: Scope::AnyProject,
        summary: "Opens a snapshot of the history's graph — HEAD, every branch and tag, by date or grouped by merge, \
                  maybe filtered by text, author or path — kept in memory, or the one kept for the same query while \
                  its refs are the same; its rows and refs. `cancel` stops it.",
        params: || schema_for!(GitGraphOpenParams),
        result: || schema_for!(GitGraphOpen),
        stream: None,
    },
    MethodInfo {
        name: "git.graph.rows",
        scope: Scope::AnyProject,
        summary: "Rows of a graph snapshot with their lanes, edges and refs: a window with 30 rows around it, or a \
                  list of rows.",
        params: || schema_for!(GitGraphRowsParams),
        result: || schema_for!(GitGraphRows),
        stream: None,
    },
    MethodInfo {
        name: "git.graph.find",
        scope: Scope::AnyProject,
        summary: "The row of a commit in a graph snapshot, by its id or the id's beginning.",
        params: || schema_for!(GitGraphFindParams),
        result: || schema_for!(GitGraphFind),
        stream: None,
    },
    MethodInfo {
        name: "git.graph.containing",
        scope: Scope::AnyProject,
        summary: "The branches that hold a row's commit, from a graph snapshot without a filter.",
        params: || schema_for!(GitGraphContainingParams),
        result: || schema_for!(GitGraphContaining),
        stream: None,
    },
    MethodInfo {
        name: "git.graph.compare",
        scope: Scope::AnyProject,
        summary: "Two rows of a graph snapshot without a filter against each other: the commits each reaches and the \
                  other does not, and their best common ancestor.",
        params: || schema_for!(GitGraphCompareParams),
        result: || schema_for!(GitGraphCompare),
        stream: None,
    },
    MethodInfo {
        name: "history.file",
        scope: Scope::AnyProject,
        summary: "The history points of one file (regular, inside the project, or gone): the server's, the \
                  companion's copies, commits; and the gaps; with `marks`, the labels it reaches and the file at each.",
        params: || schema_for!(HistoryFileParams),
        result: || schema_for!(HistoryFile),
        stream: None,
    },
    MethodInfo {
        name: "history.project",
        scope: Scope::AnyProject,
        summary: "The history points of the whole project, newest first, page by page; the files that are gone; with \
                  `marks`, the marks of the page; with `groups`, the companion's copies of one action as one entry.",
        params: || schema_for!(HistoryProjectParams),
        result: || schema_for!(HistoryProject),
        stream: None,
    },
    MethodInfo {
        name: "history.group",
        scope: Scope::AnyProject,
        summary: "The points of one group of the companion's copies (one action of the page), page by page.",
        params: || schema_for!(HistoryGroupParams),
        result: || schema_for!(HistoryGroup),
        stream: None,
    },
    MethodInfo {
        name: "history.content",
        scope: Scope::AnyProject,
        summary: "The text of one history point.",
        params: || schema_for!(PointParams),
        result: || schema_for!(HistoryContent),
        stream: None,
    },
    MethodInfo {
        name: "history.restore",
        scope: Scope::MineProject,
        summary: "Writes a history point's version over the file (or creates it again), after a copy \"Before \
                  restore\" of what is there.",
        params: || schema_for!(RestoreParams),
        result: || schema_for!(Restored),
        stream: None,
    },
    MethodInfo {
        name: "history.putMark",
        scope: Scope::MineProject,
        summary: "Puts a label — a named moment — in the project's history now; only the companion keeps it, the \
                  server is not asked.",
        params: || schema_for!(HistoryPutMarkParams),
        result: || schema_for!(Mark),
        stream: None,
    },
    MethodInfo {
        name: "history.renameMark",
        scope: Scope::MineProject,
        summary: "Renames a label a person put; its time and id stay.",
        params: || schema_for!(HistoryRenameMarkParams),
        result: || schema_for!(Mark),
        stream: None,
    },
    MethodInfo {
        name: "history.deleteMark",
        scope: Scope::MineProject,
        summary: "Deletes a mark of the project's history, of either kind; no version of a file goes with it.",
        params: || schema_for!(HistoryMarkParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "history.requestPurge",
        scope: Scope::AnyProject,
        summary: "Asks the person to delete the project's local history (the server's and the companion's copies).",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "locations.list",
        scope: Scope::Companion,
        summary: "The trusted folders, read-only: no method creates, changes or removes one.",
        params: || schema_for!(NoParams),
        result: || schema_for!(Vec<LocationSummary>),
        stream: None,
    },
    MethodInfo {
        name: "project.requestAdd",
        scope: Scope::Companion,
        summary: "Asks to add a folder (an absolute path). Inside a trusted folder: added at once. Elsewhere: only \
                  after the person confirms in the companion's window; every refusal of the folder is `not-found`.",
        params: || schema_for!(RequestAddParams),
        result: || schema_for!(RequestAdded),
        stream: None,
    },
    MethodInfo {
        name: "project.chooseFolder",
        scope: Scope::Companion,
        summary: "Asks the companion to show the system's window to choose a folder. Takes nothing: the page names no \
                  path. Answers at once that the window was asked for; `project.folderChosen` says how it ended.",
        params: || schema_for!(NoParams),
        result: || schema_for!(FolderAsked),
        stream: None,
    },
    MethodInfo {
        name: "project.requestMine",
        scope: Scope::AnyProject,
        summary: "Asks to make a project writable (\"mine\"): at once inside a writable trusted folder, otherwise \
                  only after the person confirms in the companion's window.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(ClassResult),
        stream: None,
    },
    MethodInfo {
        name: "project.setView",
        scope: Scope::MineProject,
        summary: "Makes a writable project read-only (\"view\") at once; a trusted folder does not raise it again.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(ClassResult),
        stream: None,
    },
    MethodInfo {
        name: "project.remove",
        scope: Scope::AnyProject,
        summary: "Removes a project from the page's profile at once, and from the companion when no other profile holds \
                  it; nothing in its folder is touched, its history stays.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "profiles.list",
        scope: Scope::Companion,
        summary: "The browser profiles the companion knows, each with its name, its browsers, its projects and how many \
                  scratches it holds, and which one is the page's. Answers before a profile is chosen too.",
        params: || schema_for!(NoParams),
        result: || schema_for!(ProfilesList),
        stream: None,
    },
    MethodInfo {
        name: "profile.choose",
        scope: Scope::Companion,
        summary: "What the person answered when `welcome.profile` was `choose`: continue as `profile` (the page's \
                  install number joins it), or without it a new, empty profile.",
        params: || schema_for!(ProfileChooseParams),
        result: || schema_for!(OwnProfile),
        stream: None,
    },
    MethodInfo {
        name: "profile.setName",
        scope: Scope::Companion,
        summary: "Gives the page's own profile the name the person typed; `namedMs` of the answer is the time to keep \
                  with it.",
        params: || schema_for!(ProfileSetNameParams),
        result: || schema_for!(OwnProfile),
        stream: None,
    },
    MethodInfo {
        name: "profile.setBrowser",
        scope: Scope::Companion,
        summary: "Says which browser the page runs in: kept with its install number and given by `profiles.list`. \
                  Called after each `welcome` that offers it, before a profile is chosen too.",
        params: || schema_for!(ProfileSetBrowserParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "profile.addProject",
        scope: Scope::Companion,
        summary: "Adds a project another profile holds (`profiles.list`) to the page's own, with its id, class and \
                  history as they are.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(RequestAdded),
        stream: None,
    },
    MethodInfo {
        name: "env.requestCapture",
        scope: Scope::Companion,
        summary: "Asks to capture the environment from the login shell again; only after the person confirms in the \
                  companion's window (`devtab env capture` in a terminal needs none).",
        params: || schema_for!(NoParams),
        result: || schema_for!(EnvCaptured),
        stream: None,
    },
    MethodInfo {
        name: "file.save",
        scope: Scope::MineProject,
        summary: "Writes a file's new text if the file is still the version `baseHash` names (else `conflict`); keeps \
                  its encoding, byte order mark and line ends, and a \"before\" copy first.",
        params: || schema_for!(SaveParams),
        result: || schema_for!(Saved),
        stream: None,
    },
    MethodInfo {
        name: "file.create",
        scope: Scope::MineProject,
        summary: "Creates a file (and missing folders on the way) with a text; never over an existing one.",
        params: || schema_for!(CreateParams),
        result: || schema_for!(Created),
        stream: None,
    },
    MethodInfo {
        name: "folder.create",
        scope: Scope::MineProject,
        summary: "Creates a folder (and missing folders on the way); never over an existing one.",
        params: || schema_for!(PathParams),
        result: || schema_for!(Written),
        stream: None,
    },
    MethodInfo {
        name: "file.rename",
        scope: Scope::MineProject,
        summary: "Renames or moves a file or folder inside the project; both paths go through the write policy; never \
                  over an existing entry.",
        params: || schema_for!(RenameParams),
        result: || schema_for!(Written),
        stream: None,
    },
    MethodInfo {
        name: "file.delete",
        scope: Scope::MineProject,
        summary: "Moves a file or folder to the Trash (on Windows the Recycle Bin), or refuses with nothing \
                  deleted. Where the companion has no Trash — macOS and Linux in this version — it answers \
                  `trash-unavailable`, is not listed in `welcome.methods`, and `companion.state.deletePolicy` is \
                  `unavailable`.",
        params: || schema_for!(DeleteParams),
        result: || schema_for!(Deleted),
        stream: None,
    },
    MethodInfo {
        name: "git.commit",
        scope: Scope::MineProject,
        summary: "Commits the checked files and hunks (counted from HEAD) with the companion's own git, in a \
                  temporary index; the person's index keeps what they staged. Hooks run as in a terminal unless \
                  `runHooks` is false. Streams the output of git and the hooks; cancellable.",
        params: || schema_for!(CommitParams),
        result: || schema_for!(CommitResult),
        stream: Some(|| schema_for!(CommitOutput)),
    },
    MethodInfo {
        name: "git.rollback",
        scope: Scope::MineProject,
        summary: "Brings files back to HEAD, whole, through the write policy and with a \"before\" copy of each; new \
                  files leave the index, and go to the Trash only with `deleteAdded`.",
        params: || schema_for!(RollbackParams),
        result: || schema_for!(RolledBack),
        stream: None,
    },
    MethodInfo {
        name: "git.undoCommit",
        scope: Scope::MineProject,
        summary: "Undoes the last commit of the current branch when no remote branch has it: its changes become \
                  uncommitted again, its message comes back. `git.status.headUndoable` tells beforehand.",
        params: || schema_for!(UndoParams),
        result: || schema_for!(UndoneCommit),
        stream: None,
    },
    MethodInfo {
        name: "git.messages",
        scope: Scope::AnyProject,
        summary: "The project's recent commit messages, newest first (at most 20).",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(CommitMessages),
        stream: None,
    },
    MethodInfo {
        name: "git.outgoing",
        scope: Scope::MineProject,
        summary: "What a push of the current branch would send and where: the remote, the branch on it, whether the \
                  upstream is set, the outgoing commits (at most 100), whether the person already allowed pushes \
                  there. Reads only; no network.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Outgoing),
        stream: None,
    },
    MethodInfo {
        name: "git.push",
        scope: Scope::MineProject,
        summary: "Pushes the current branch to its upstream (or, without one, sets it) with the person's own git and \
                  credentials: never forced, never skipping `pre-push`, never tags. The first push of a project to a \
                  remote's address waits for the person's permission. Streams git's output with credentials \
                  replaced by `***` and the home folder written `~`; cancellable.",
        params: || schema_for!(PushParams),
        result: || schema_for!(Pushed),
        stream: Some(|| schema_for!(PushOutput)),
    },
    MethodInfo {
        name: "git.fetch",
        scope: Scope::MineProject,
        summary: "Fetches one remote (the upstream's, by default) with the person's own git and credentials, only \
                  where pushes of the project are allowed already, running no hook of the project; answers how far \
                  the branch is from its upstream now and how many commits came. Cancellable.",
        params: || schema_for!(FetchParams),
        result: || schema_for!(Fetched),
        stream: None,
    },
    MethodInfo {
        name: "git.pull",
        scope: Scope::MineProject,
        summary: "Fast-forwards the current branch to its upstream as of the last fetch, when the branch has no \
                  commits of its own and nothing on disk would be overwritten (so no \"before\" copies: every file it \
                  writes is committed); runs no hook; never merges or rebases. No network.",
        params: || schema_for!(ProjectParams),
        result: || schema_for!(Pulled),
        stream: None,
    },
    MethodInfo {
        name: "git.checkout",
        scope: Scope::MineProject,
        summary: "Switches to a local branch, or to a remote's branch through a local branch that tracks it (made \
                  when there is none), when nothing on disk the switch would overwrite is changed (so no \"before\" \
                  copies: every file it writes is committed), or with `mode` after moving those changes aside — a \
                  stash of exactly them, put back (`smart`) or dropped (`force`), copies first; runs no hook.",
        params: || schema_for!(CheckoutParams),
        result: || schema_for!(CheckedOut),
        stream: None,
    },
    MethodInfo {
        name: "git.createBranch",
        scope: Scope::MineProject,
        summary: "Makes a local branch at HEAD or at a commit, without tracking anything, and checks it out at once \
                  when asked (as `git.checkout`).",
        params: || schema_for!(CreateBranchParams),
        result: || schema_for!(BranchCreated),
        stream: None,
    },
    MethodInfo {
        name: "git.renameBranch",
        scope: Scope::MineProject,
        summary: "Renames a local branch (the current one too); its upstream stays.",
        params: || schema_for!(RenameBranchParams),
        result: || schema_for!(BranchRenamed),
        stream: None,
    },
    MethodInfo {
        name: "git.deleteBranch",
        scope: Scope::MineProject,
        summary: "Deletes a local branch that is not checked out: one the current branch has every commit of, or \
                  any with `unmerged` after the person confirmed; answers its commit, to make it again.",
        params: || schema_for!(DeleteBranchParams),
        result: || schema_for!(BranchDeleted),
        stream: None,
    },
    MethodInfo {
        name: "page.activity",
        scope: Scope::Companion,
        summary: "The page tells whether it is visible and when it last got the focus, and (`opens`) whether it claims \
                  scratches too; `open.requested` goes to the page with the latest focus, never to one that did not \
                  report, and for a scratch only to a page that named `scratch`.",
        params: || schema_for!(PageActivityParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "page.bringForward",
        scope: Scope::Companion,
        summary: "Brings the front window of the page's browser before the other programs' windows, for an opening \
                  this page just claimed: call it after `openFile.claim` and after asking the browser itself \
                  (`windows.update {focused}`). Offered only where the system refuses the browser that (Windows). Once \
                  for each opening and within a few seconds of it, else `not-found`; not for one the page asked for \
                  (`terminal.openPath`). A refusal of the system is no error.",
        params: || schema_for!(NoParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "openFile.pending",
        scope: Scope::Companion,
        summary: "The tokens of openings waiting for a page of this extension (a page that connects later asks).",
        params: || schema_for!(NoParams),
        result: || schema_for!(PendingOpens),
        stream: None,
    },
    MethodInfo {
        name: "openFile.claim",
        scope: Scope::Companion,
        summary: "Claims a token, once: the open file (its id, mode and marks), or the project's file it names.",
        params: || schema_for!(ClaimParams),
        result: || schema_for!(Claimed),
        stream: None,
    },
    MethodInfo {
        name: "openFile.list",
        scope: Scope::Companion,
        summary: "The open files, the most recently opened first (at most `limits.maxOpenFiles`).",
        params: || schema_for!(NoParams),
        result: || schema_for!(Vec<OpenFileSummary>),
        stream: None,
    },
    MethodInfo {
        name: "openFile.read",
        scope: Scope::File,
        summary: "The text of an open file, as `file.read` gives a project's file; read by the companion itself.",
        params: || schema_for!(FileParams),
        result: || schema_for!(FileText),
        stream: None,
    },
    MethodInfo {
        name: "openFile.save",
        scope: Scope::EditFile,
        summary: "Writes an open file's new text if the file is still the version `baseHash` names (else \
                  `conflict`); a \"before\" copy first; keeps its byte order mark and line ends.",
        params: || schema_for!(FileSaveParams),
        result: || schema_for!(FileSaved),
        stream: None,
    },
    MethodInfo {
        name: "openFile.history",
        scope: Scope::File,
        summary: "The companion's copies of an open file, newest first.",
        params: || schema_for!(FileParams),
        result: || schema_for!(FileHistory),
        stream: None,
    },
    MethodInfo {
        name: "openFile.historyContent",
        scope: Scope::File,
        summary: "The text of one copy of an open file.",
        params: || schema_for!(FilePointParams),
        result: || schema_for!(HistoryContent),
        stream: None,
    },
    MethodInfo {
        name: "openFile.restore",
        scope: Scope::EditFile,
        summary: "Writes a copy's version over an open file, after a copy \"Before restore\" of what is there.",
        params: || schema_for!(FileRestoreParams),
        result: || schema_for!(FileRestored),
        stream: None,
    },
    MethodInfo {
        name: "openFile.forget",
        scope: Scope::File,
        summary: "Forgets an open file at once: the page loses its right to it and the companion's copies of it go.",
        params: || schema_for!(FileParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "scratch.list",
        scope: Scope::Companion,
        summary: "The scratches of the page's profile on disk, by name; each with its id and the version of its text.",
        params: || schema_for!(NoParams),
        result: || schema_for!(Vec<ScratchSummary>),
        stream: None,
    },
    MethodInfo {
        name: "scratch.read",
        scope: Scope::Companion,
        summary: "One scratch and its text, by the id the companion gave it.",
        params: || schema_for!(ScratchParams),
        result: || schema_for!(ScratchText),
        stream: None,
    },
    MethodInfo {
        name: "scratch.write",
        scope: Scope::Companion,
        summary: "Without `id`, makes a scratch (`name`, `language`, `text`); with `id`, writes its new text if it is \
                  still the version `baseVersion` names (else `conflict`), and a `name` or `language` given. \
                  Atomic; the answer is the scratch as `scratch.list` gives it.",
        params: || schema_for!(ScratchWriteParams),
        result: || schema_for!(ScratchSummary),
        stream: None,
    },
    MethodInfo {
        name: "scratch.rename",
        scope: Scope::Companion,
        summary: "Gives a scratch a new name, and a new language when one is given; its text and version stay.",
        params: || schema_for!(ScratchRenameParams),
        result: || schema_for!(ScratchSummary),
        stream: None,
    },
    MethodInfo {
        name: "scratch.delete",
        scope: Scope::Companion,
        summary: "Deletes a scratch: it leaves the list at once, and its file is kept in the companion's folder \
                  of deleted scratches for a while (see Scratches); one another profile holds too leaves only this \
                  page's list.",
        params: || schema_for!(ScratchParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "update.status",
        scope: Scope::Companion,
        summary: "The companion's update as a page may know it: the running version, the mode, channel and source \
                  with where each comes from (read-only), a newer version and how far it got, what a ready one \
                  waits for, the last check, what never installs and why (see Updates).",
        params: || schema_for!(NoParams),
        result: || schema_for!(crate::updates::UpdatePageStatus),
        stream: None,
    },
    MethodInfo {
        name: "update.check",
        scope: Scope::Companion,
        summary: "Asks the update's sources now, as `devtab update --check` does; at most once per \
                  `limits.minUpdateCheckIntervalMs` from the pages (`rate-limited` sooner). A version found is \
                  downloaded and prepared afterwards unless the mode is `off`.",
        params: || schema_for!(NoParams),
        result: || schema_for!(crate::updates::UpdateChecked),
        stream: None,
    },
    MethodInfo {
        name: "update.restart",
        scope: Scope::Companion,
        summary: "Restarts the companion into the version already downloaded, unpacked and checked \
                  (`update.status.restartable`), once per version from the pages; terminal sessions that run \
                  programs refuse it (`update-unavailable`, `busy`) unless `endBusySessions` (see Updates).",
        params: || schema_for!(crate::updates::UpdateRestartParams),
        result: || schema_for!(crate::updates::UpdateRestarting),
        stream: None,
    },
    MethodInfo {
        name: "terminal.state",
        scope: Scope::Companion,
        summary: "The terminal's position, whether the companion knows the caller is not sandboxed, and every session \
                  of both origins (none when the position is `off` or the caller's sandboxing is unknown).",
        params: || schema_for!(NoParams),
        result: || schema_for!(TerminalState),
        stream: None,
    },
    MethodInfo {
        name: "terminal.setPosition",
        scope: Scope::TerminalSwitch,
        summary: "Sets the terminal's position (`off`, `watch`, `allow`) the way `devtab terminal` does: kept in the \
                  companion's file, told as `terminal.changed`, journaled; `off` ends the page's sessions.",
        params: || schema_for!(TerminalSetPositionParams),
        result: || schema_for!(TerminalPositionSet),
        stream: None,
    },
    MethodInfo {
        name: "terminal.open",
        scope: Scope::TerminalInput,
        summary: "Opens the person's shell in a new session, in the home folder, a project's folder or where another \
                  session's program is; the companion chooses the shell and its environment.",
        params: || schema_for!(TerminalOpenParams),
        result: || schema_for!(TerminalOpened),
        stream: None,
    },
    MethodInfo {
        name: "terminal.attach",
        scope: Scope::TerminalWatch,
        summary: "Attaches to a session: a `start` frame, then its output from `from` in `output` frames within the \
                  credit, changes of size, input and lead, until the session ends; cancellable (the attachment goes).",
        params: || schema_for!(TerminalAttachParams),
        result: || schema_for!(TerminalAttachEnd),
        stream: Some(|| schema_for!(TerminalAttachPart)),
    },
    MethodInfo {
        name: "terminal.ack",
        scope: Scope::TerminalWatch,
        summary: "Acknowledges bytes of output an attachment was sent: the credit for more.",
        params: || schema_for!(TerminalAckParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "terminal.lease",
        scope: Scope::TerminalWatch,
        summary: "The attachments of this connection that open pages still hold, once a minute: one older than a \
                  minute the list leaves out is detached (its stream ends with `cancelled`); after a first lease, \
                  three minutes without one detach every attachment of the connection.",
        params: || schema_for!(crate::methods::TerminalLeaseParams),
        result: || schema_for!(crate::methods::TerminalLeased),
        stream: None,
    },
    MethodInfo {
        name: "terminal.setLostAfter",
        scope: Scope::TerminalSwitch,
        summary: "Sets after how long a session of the page without a view ends by itself (`15m` to `1w`, or \
                  `never`), the way `devtab terminal lost-after` does: kept in the companion's file, told as \
                  `terminal.changed`, journaled.",
        params: || schema_for!(crate::methods::TerminalSetLostAfterParams),
        result: || schema_for!(crate::methods::TerminalLostAfterSet),
        stream: None,
    },
    MethodInfo {
        name: "terminal.input",
        scope: Scope::TerminalInput,
        summary: "Types into a page's session through an attachment, which becomes the lead.",
        params: || schema_for!(TerminalInputParams),
        result: || schema_for!(Empty),
        stream: None,
    },
    MethodInfo {
        name: "terminal.resize",
        scope: Scope::TerminalInput,
        summary: "A new size from an attachment: applied when it is the lead.",
        params: || schema_for!(TerminalResizeParams),
        result: || schema_for!(TerminalResized),
        stream: None,
    },
    MethodInfo {
        name: "terminal.notify",
        scope: Scope::TerminalWatch,
        summary: "A system notification about a session through the companion's menu bar program: the companion's \
                  own words by default, the program's (`text`) only in `allow`; a click comes back as \
                  `terminal.reveal`. Counted per connection and per session.",
        params: || schema_for!(TerminalNotifyParams),
        result: || schema_for!(TerminalNotified),
        stream: None,
    },
    MethodInfo {
        name: "terminal.end",
        scope: Scope::TerminalInput,
        summary: "Ends a page's session: a hang-up, then a kill if its program is still there; an exited one's \
                  record goes.",
        params: || schema_for!(TerminalEndParams),
        result: || schema_for!(TerminalSessionEnded),
        stream: None,
    },
    MethodInfo {
        name: "terminal.resolvePath",
        scope: Scope::TerminalInput,
        summary: "Whether a path the page read in a session's output is there: a file or a folder, the line and column \
                  it named, and the added project it is in; never an absolute path. A relative path starts where the \
                  session's program in front is.",
        params: || schema_for!(TerminalResolvePathParams),
        result: || schema_for!(TerminalPathResolved),
        stream: None,
    },
    MethodInfo {
        name: "terminal.findPath",
        scope: Scope::TerminalInput,
        summary: "Finds the path with spaces under the pointer in a session's output: the companion walks the folders \
                  from each start the page sent and compares the names in them with the text, read-only; the longest \
                  path that is there and covers the pointer, as offsets into the text — never a name or an absolute \
                  path.",
        params: || schema_for!(TerminalFindPathParams),
        result: || schema_for!(TerminalPathFoundIn),
        stream: None,
    },
    MethodInfo {
        name: "terminal.openPath",
        scope: Scope::TerminalInput,
        summary: "Opens a path the person clicked in a session's output: a file in the page's editor (outside the \
                  projects read-only), the path in the system's file manager, or a file with the system's default \
                  program for its type.",
        params: || schema_for!(TerminalOpenPathParams),
        result: || schema_for!(TerminalPathOpened),
        stream: None,
    },
    MethodInfo {
        name: "terminal.openAddress",
        scope: Scope::TerminalWatch,
        summary: "Opens an `http` or `https` address the person clicked in a session's output in the system's \
                  default browser.",
        params: || schema_for!(TerminalOpenAddressParams),
        result: || schema_for!(TerminalAddressOpened),
        stream: None,
    },
    MethodInfo {
        name: "terminal.readImage",
        scope: Scope::TerminalInput,
        summary: "The bytes of an image `terminal.openPath` opened for this connection's extension, read again from \
                  disk: its last name, its type by its first bytes, its size and the added project it is in.",
        params: || schema_for!(TerminalReadImageParams),
        result: || schema_for!(TerminalImage),
        stream: None,
    },
];

/// The methods that write files to a project. Every one needs a writable ("mine") project.
pub const WRITE_METHODS: &[&str] = &[
    "file.save",
    "file.create",
    "folder.create",
    "file.rename",
    "file.delete",
];

/// The methods that write with the companion's own git (and `git.rollback`, which also writes files; `git.push`,
/// which writes to the remote; `git.fetch`, which writes the remote's branches into the repository; `git.pull`,
/// which writes files and the branch; `git.checkout` and `git.createBranch`, which write files and branches;
/// `git.renameBranch` and `git.deleteBranch`, which write branches). Every one needs a writable ("mine") project.
/// Nothing trusts.
pub const GIT_WRITE_METHODS: &[&str] = &[
    "git.commit",
    "git.rollback",
    "git.undoCommit",
    "git.push",
    "git.fetch",
    "git.pull",
    "git.checkout",
    "git.createBranch",
    "git.renameBranch",
    "git.deleteBranch",
];

/// The methods that write the history: a file from its history, and the labels the companion keeps of it. Each needs
/// a writable ("mine") project. Deleting the history is not a write of the page: `history.requestPurge` asks the
/// person, who decides outside the browser.
pub const HISTORY_WRITE_METHODS: &[&str] = &[
    "history.restore",
    "history.putMark",
    "history.renameMark",
    "history.deleteMark",
];

/// The methods that write an open file. Each needs an open file in mode `edit`; the supervisor writes, never the
/// server.
pub const FILE_WRITE_METHODS: &[&str] = &["openFile.save", "openFile.restore"];

/// The methods that write scratches on disk. None needs a project or an open file: the supervisor writes only in
/// its own folder of scratches, never the server; each stops while writing is paused.
pub const SCRATCH_WRITE_METHODS: &[&str] = &["scratch.write", "scratch.rename", "scratch.delete"];

/// The names of every method, as `welcome.methods` lists them.
pub fn method_names() -> Vec<String> {
    METHODS.iter().map(|m| m.name.to_owned()).collect()
}

fn pretty(value: &Value) -> String {
    let mut s = serde_json::to_string_pretty(value).unwrap_or_default();
    s.push('\n');
    s
}

/// The contract's files, by path relative to `contract/companion-api-v1/` (vectors excepted: they come from a run
/// against the pinned server).
pub fn contract_files() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for m in METHODS {
        let mut doc = json!({
            "method": m.name,
            "summary": m.summary,
            "scope": m.scope.as_str(),
            "params": (m.params)(),
            "result": (m.result)(),
        });
        if let Some(stream) = m.stream {
            doc["stream"] = serde_json::to_value(stream()).unwrap_or_default();
        }
        files.insert(format!("methods/{}.schema.json", m.name), pretty(&doc));
    }
    let events: serde_json::Map<String, Value> = EVENTS
        .iter()
        .map(|e| {
            (
                e.name.to_owned(),
                json!({"summary": e.summary, "data": (e.schema)()}),
            )
        })
        .collect();
    files.insert("events.schema.json".into(), pretty(&Value::Object(events)));
    let errors: Vec<Value> = ErrorCode::ALL
        .iter()
        .map(|c| json!({"code": c.as_str(), "data": c.data_fields(), "since": c.since(), "description": c.description()}))
        .collect();
    files.insert("errors.json".into(), pretty(&json!({ "errors": errors })));
    files.insert("vectors/chunking.json".into(), pretty(&chunking_vector()));
    files.insert(
        "envelope.schema.json".into(),
        pretty(&json!({
            "client": schema_for!(ClientFrame),
            "server": schema_for!(ServerFrame),
        })),
    );
    files
}

/// A chunking example for the extension's reassembler: a message cut for a frame limit of 160 bytes (the real
/// limit is 900 KiB), with characters of 1–4 bytes and escapes across the cuts.
fn chunking_vector() -> Value {
    let message = serde_json::to_string(&crate::envelope::ServerFrame::Result {
        id: 7,
        result: json!({"text": "line \"one\"\n\u{e9}t\u{e9} \u{4e2d}\u{6587} \u{1f600} tab\there\n".repeat(6)}),
    })
    .unwrap_or_default();
    let frames: Vec<Value> = crate::chunk::split(&message, Some(7), 160)
        .iter()
        .map(|f| serde_json::from_str(f).unwrap_or_default())
        .collect();
    json!({"maxFrameBytes": 160, "message": message, "frames": frames})
}

/// The API reference, `docs/api.md`.
pub fn api_markdown() -> String {
    let limits = Limits::default();
    let mut s = String::new();
    s.push_str("<!-- Generated by `cargo run -p xtask -- gen-docs` from crates/devtab-companion-api; do not edit. -->\n\n");
    s.push_str("# Companion API, version 1\n\n");
    s.push_str(
        "The extension talks to the companion over Native Messaging: the browser starts the relay `devtab-host`, which \
         forwards frames to the supervisor `devtabd`. Every frame is a JSON object, prefixed by its length as a \
         32-bit integer in native byte order. The JSON schemas are in `contract/companion-api-v1/`.\n\n",
    );
    s.push_str("## Frames\n\n");
    s.push_str("| Frame | Direction | Shape |\n|---|---|---|\n");
    for (frame, dir, shape) in [
        (
            "hello",
            "extension →",
            r#"`{"type":"hello","extension":"1.4.0","api":[1],"install"?:"…","languages"?:[…],"profile"?:{…},"address"?:"…"}` — the first frame"#,
        ),
        (
            "welcome",
            "← companion",
            r#"`{"type":"welcome","companion","api","server","platform","methods":[…],"limits":{…}}`"#,
        ),
        (
            "call",
            "extension →",
            r#"`{"type":"call","id":12,"method":"file.read","params":{…}}`"#,
        ),
        (
            "result",
            "← companion",
            r#"`{"type":"result","id":12,"result":…}`"#,
        ),
        (
            "error",
            "← companion",
            r#"`{"type":"error","id":12,"error":{"code","message","data"?}}` (`id` null outside a call)"#,
        ),
        (
            "stream",
            "← companion",
            r#"`{"type":"stream","id":12,"seq":3,"data":{…}}` — parts of a streaming answer, ended by `result`"#,
        ),
        (
            "cancel",
            "extension →",
            r#"`{"type":"cancel","id":12}` — the call ends with `cancelled`"#,
        ),
        (
            "event",
            "← companion",
            r#"`{"type":"event","name":"files.changed","project":"p_…","data":{…}}`"#,
        ),
        (
            "chunk",
            "← companion",
            r#"`{"type":"chunk","id":12,"seq":0,"last":false,"data":"…"}` — see Chunking"#,
        ),
    ] {
        let _ = writeln!(s, "| `{frame}` | {dir} | {shape} |");
    }
    handshake_paragraph(&mut s);
    s.push_str("## Chunking\n\n");
    let _ = writeln!(
        s,
        "Chrome accepts at most 1 MiB in one frame from a native host. A message longer than {} bytes is sent as \
         `chunk` frames: the message is turned into one JSON string, cut at character boundaries so that every \
         frame, envelope included and measured after escaping, is at most {} bytes. Join `data` in `seq` order \
         until `last` and parse the joined string as a frame.\n",
        limits.max_frame_bytes, limits.max_frame_bytes
    );
    limits_section(&mut s, &limits);
    s.push_str("\n## Paths\n\n");
    s.push_str(
        "Paths are relative to the project root, with `/` separators; `\"\"` is the root. Refused with \
         `invalid-path`: absolute paths, `.`, `..` or empty segments, `\\`, NUL and control characters, more than \
         4096 bytes or a segment of more than 255 bytes. Every rule is applied to the canonical path (symlinks \
         resolved, names compared after Unicode NFC and case folding): a path that leads out of the project is \
         `outside-project`; any segment that folds to `.git` — `.GIT`, `.Git`, a symlink into `.git` — is \
         `protected-path` and never read or listed. History points are served only for regular files inside the \
         project, and for files that are gone (see History).\n\n\
         No answer carries an absolute path or the home folder, except `displayPath`, which starts with `~/` under \
         the home folder (an open file elsewhere, the person's own choice, is its absolute path). The output of git \
         and of hooks — the `stream` frames of `git.commit` and `git.push`, an error's `output` — is their own text \
         with two changes: credentials in addresses are written `***` (see Pushing), and the home folder is written \
         `~` as `displayPath` writes it, in its canonical spelling too: `<HOME>/work/app/src/x.ts` → \
         `~/work/app/src/x.ts`, a local remote `file://<HOME>/remotes/app.git` → `file://~/remotes/app.git`. A \
         path outside the home folder that git or a hook names (a remote on another disk) stays as they wrote it, as \
         `displayPath` keeps a file outside it.\n\n",
    );
    topic_sections(&mut s);
    reference_tables(&mut s);
    s
}

/// The sections of `docs/api.md` between Paths and the reference tables, one per topic.
fn topic_sections(s: &mut String) {
    classes_sections(s);
    writes_section(s);
    git_section(s);
    git_history_section(s);
    git_graph_section(s);
    push_section(s);
    history_section(s);
    renames_section(s);
    open_files_section(s);
    profile_section(s);
    scratch_section(s);
    pause_section(s);
    log_section(s);
    terminal_section(s);
    update_section(s);
}

/// The section of `docs/api.md` about the companion's update (`update.*`).
fn update_section(s: &mut String) {
    s.push_str(
        "## Updates

",
    );
    s.push_str(
        "The companion updates itself: once a day it asks for a newer version, takes one only when its statement is \
         signed by a key built into it, downloads, unpacks and checks it, and — in the mode `auto` — restarts into it \
         when no terminal session runs a program, no git operation runs, no confirmation waits and nothing was typed \
         or written in a page for ten minutes. A version that does not start with its server running is taken back. \
         The page sees all of it and may ask two things, nothing more:\n\n\
         - `update.status` (and `update.changed`, which carries the same answer whenever it changes, never the same \
         twice): the running version, the mode, channel and source with where each comes from, a newer version and \
         how far it got (`found`, `downloading`, `ready`, `installing`), what a ready one waits for (`waitsFor`), \
         the last check, why this installation never installs itself (`never`) or why this build checks nothing \
         (`unavailable`), and the versions taken back. No path, no address, no host of the build, no file name.\n\
         - `update.check`: the sources asked now, as `devtab update --check` asks them; at most once per \
         `limits.minUpdateCheckIntervalMs` from the pages together (`rate-limited`, `retryAfterMs`).\n\
         - `update.restart`: the restart into the version already ready — the same one the mode `auto` would \
         install, so the page gains no right: at worst it restarts the companion, closing the shells of the page's \
         terminal sessions. It names no version, address, source or file. Sessions that run programs, a git \
         operation or a waiting confirmation refuse it (`update-unavailable`, `reason` `busy`, `waitsFor`) unless \
         `endBusySessions`, which the page sends only after the person said yes in its own window; once per \
         version from the pages (`again`). The companion answers, tells every connection `companion.restarting` \
         (`to`), and leaves; after the next `welcome`, `update.status` says whether `to` runs or was taken back.\n\n\
         The page never changes the mode, the channel or the source: a page that could turn updates off would keep \
         a vulnerable version. Each setting is shown with the command that changes it (`devtab update \
         mode|channel|source`). A companion without these methods in `welcome.methods` has no update the page can \
         see.\n\n",
    );
}

/// The section of `docs/api.md` about the limits: every one, as `welcome.limits` announces them, with its default.
fn limits_section(s: &mut String, limits: &Limits) {
    s.push_str(
        "## Limits\n\n`welcome.limits` carries every limit below, with the value this companion enforces; the \
         table gives the default values. A companion older than this list sent only `maxRequestBytes` and \
         `maxTextBytes`.\n\n| Limit | Value |\n|---|---|\n",
    );
    if let Value::Object(map) = serde_json::to_value(limits).unwrap_or_default() {
        for (k, v) in map {
            let _ = writeln!(s, "| `{k}` | {v} |");
        }
    }
}

/// The paragraph after the table of frames: the handshake, errors without a call id, what is looked up first.
fn handshake_paragraph(s: &mut String) {
    s.push_str(
        "\nThe first frame must be `hello`; anything else is answered with `invalid-params` and the connection \
         closes. After `hello`, a frame that is not a valid message and a second `hello` are answered with \
         `invalid-params` and a null `id`, and the connection stays open. An `error` with a null `id` is the last \
         frame of a connection only when it is `unsupported-version`, `peer-not-allowed`, `too-many-connections`, \
         `not-running`, or `invalid-params` for a frame above `limits.maxRequestBytes` (the companion cannot tell \
         where the next frame would start): connect again. The project or the open file a call names is looked up \
         before its other parameters: an unknown one is `not-found`, whatever else the call carries. `api` lists the versions the extension speaks; the companion picks the highest it shares or \
         answers `unsupported-version` with `data.supported`. `install` (optional; older pages omit it) is the \
         page's install number: a random string of 16 to 64 characters `A–Z a–z 0–9 - _` (for example \
         `crypto.randomUUID()`), made once and kept in the extension's own `chrome.storage.local`, and the same in \
         every `hello` of that installation. On Linux and Windows the companion looks for it, as plain bytes, in the \
         extension's own settings folder of each browser profile to know which profile to start (see Open files; \
         macOS keeps those folders closed to it); a malformed one is ignored, and `hello` is answered the same either way. `languages` (optional; older pages omit it) is the \
         list of the languages of the page's editor, the ones a scratch's language is chosen from (D34): each \
         `{\"id\":\"python\",\"label\":\"Python\",\"extensions\":[\"py\",\"pyi\"]}` — the id a scratch keeps \
         (`^[a-z][a-z0-9_-]{0,31}$`), the name as the page shows it in its current language (1 to \
         `limits.maxScratchLanguageLabelChars` characters, no control, invisible or bidirectional character) and the \
         file extensions without the dot, the first the one a file of it is saved with (`^[a-z0-9][a-z0-9_+-]{0,15}$`, \
         at most `limits.maxScratchLanguageExtensions`); at most `limits.maxScratchLanguages` languages, each id once. \
         The companion keeps the last list a page of a named origin sent, on disk, for the menu bar's New Scratch… \
         (`devtab scratch languages` prints it); without one it offers its own built-in list. A list that breaks a \
         rule is not kept (the list before stays) and `hello` is answered the same; a field of another shape makes the \
         frame invalid, as any frame. Send it in every `hello`: the page's languages are the truth, and its names \
         follow the page's language.\n\n\
         `profile` (optional; older pages omit it) says that the page can ask the person which browser profile it is, \
         and carries the name the person gave it (see Browser profiles). A field of `hello` this \
         companion does not know is passed over. A companion up to 0.3.0 refuses a `hello` with one \
         (`invalid-params`, and the connection closes): connect again without the field, and send it again once \
         `welcome.limits` has `maxProfileNameChars`.\n\n\
         `address` (Firefox only) is the address of the extension's pages, `runtime.getURL('')`: \
         `moz-extension://<uuid>/`, another in every browser profile, so the companion cannot make it from the \
         extension's id. It keeps the last ones, and starts Firefox on one when an opening finds no page connected (see \
         Open files). It is taken only from the extension's id in Firefox, which the relay checked, and only in exactly \
         that form (32 lowercase hexadecimal digits in groups of 8, 4, 4, 4 and 12); any other is not kept, and `hello` \
         is answered the same. A companion that knows no `address` knows no Firefox either: its relay lets none in, so \
         the field needs no second try without it.\n\n\
         `welcome.events` lists every event this companion sends; a companion older than the field sends none. \
         `scratch.changed` among them means the page hears every change of a scratch on disk and need not ask \
         `scratch.list` on a timer (see Scratches).\n\n",
    );
}

/// The sections of `docs/api.md` about versions of a file, classes, trusted folders and confirmations.
fn classes_sections(s: &mut String) {
    s.push_str("## Versions of a file\n\n");
    s.push_str(
        "`file.read.hash`, `git.hunks.diskHash` and `git.status.diskHash` are one hash: SHA-256 (hex) of the \
         file's text as `file.read` returns it — decoded from its encoding, without a byte order mark, with `\\n` \
         line ends. A later write compares it with the file on disk before writing. A change of only the line \
         ends or the encoding on disk does not change it. Binary files have none (`null`). A file that is not \
         UTF-8 keeps the encoding it was first read in (`file.read.encoding`) from one read to the next while the \
         companion runs, even when its bytes alone would suggest another single-byte encoding after a save; a \
         file that becomes UTF-8 is read as UTF-8.\n\n",
    );
    s.push_str("## Classes, trusted folders and confirmations\n\n");
    s.push_str(
        "A project is `view` (read-only) or `mine` (writable: the page may also write files there). \
         `via` says how it got its class: `terminal` (a command in the person's terminal), `dialog` (the \
         companion's window), `location` (a trusted folder) or `person` (the person made it read-only; a trusted \
         folder does not raise it again). The person creates and removes trusted folders in a terminal \
         (`devtab trust`, `devtab untrust`); the page only reads them (`locations.list`) — no method creates, \
         changes or removes one.\n\n\
         `project.requestAdd`, `project.requestMine` and `env.requestCapture` ask the person. Inside a writable \
         trusted folder `project.requestAdd` and `project.requestMine` need no window (except for a folder inside \
         another added project or whose `.git` is a file). Otherwise the companion shows its own window — the page \
         cannot answer it. This version has no window yet: such requests answer `confirmation-unavailable` with \
         `data.command`, the command to run in a terminal instead. When a window is shown: one at a time \
         (`confirmation-busy`); no new request about the same folder within 30 seconds of a decline \
         (`rate-limited`); after three declines in ten minutes the page's requests are refused \
         (`confirmation-unavailable`, `reason: requests-off`) until `devtab resume-requests`; a window not \
         answered within 120 seconds is a decline; `cancel` closes it. Inside a trusted folder, every refusal \
         of the folder by `project.requestAdd` — no such folder, not a repository, not allowed — is the same \
         `not-found`; outside the trusted folders, every path is answered alike before anything about it is looked \
         at (in this version `confirmation-unavailable`), so that the answer never tells whether a path exists.\n\n\
         **The window to choose a folder.** `project.chooseFolder` needs no confirmation: the person chooses the \
         folder themselves, in the system's window that the companion's menu bar program shows. The page sends `{}`, \
         gets `{\"request\":\"w_…\"}` at once, and `project.folderChosen` with that `request` when the window closed; it \
         neither names a path nor answers the window. The folder is added as `devtab add` adds it: read-only, or with \
         the rights of the trusted folder it lies in; one the companion knows keeps its id and its rights. It goes to \
         the browser profile of the page that asked, also when that page has closed meanwhile (then nobody gets the \
         event, and the menu bar program tells the person). The window has no time limit. There is one at a time \
         (`confirmation-busy`). Closing it without a folder is no decline and turns nothing off; after five closed \
         within ten minutes the next one is `rate-limited`, with `retryAfterMs`. \
         While the menu bar program is not running, or the system has no such window, \
         `companion.state.folderWindow.available` is false (`companion.folderWindow` tells a change) and the method \
         answers `confirmation-unavailable` with `reason: no-window` and `command`, to run in the folder in a \
         terminal: offer the path and the command then, not the window.\n\n",
    );
}

/// The section of `docs/api.md` about writing files.
fn writes_section(s: &mut String) {
    s.push_str("## Writing files\n\n");
    s.push_str(
        "`file.save`, `file.create`, `folder.create`, `file.rename` and `file.delete` work only in a `mine` project \
         (`not-mine` in a `view` one, before anything else is looked at). Every write goes through the write \
         policy, on the canonical paths:\n\n\
         - any segment that folds to `.git`, at any depth, is refused (`protected-path`, `rule: git-dir`) — a \
           repository made of plain files inside the project would run its own configuration;\n\
         - a symlink as the file written, renamed or deleted, or as a folder on the way out of the project, is \
           refused (`protected-path`, `rule: symlink`; `outside-project`); after each write the companion checks \
           again that what was written is a plain file inside the project, and answers `internal` and writes a line \
           to its journal if not;\n\
         - secrets (`.env`, `.env.*`, keys, `.npmrc`, `.netrc`, credentials, …; not templates such as \
           `.env.example`; names only, and the person may add names and exceptions from the command line, never \
           the page) are never written: `secret-file`, also for creating one, renaming to or from one, and a folder \
           holding one;\n\
         - new names have no control characters and do not end with a space or a dot (`invalid-path`);\n\
         - files that run code or change what git runs (hooks, hook managers' configuration, `package.json`, tool \
           settings, `.envrc`, the folder of the repository's `core.hooksPath`, …) are written like any file, and \
           marked: the answer's `protected` names the rule, and the journal records the write with it. \
           `file.read.protected` and `tree.list`'s `protected` apply the same rules before any write.\n\n\
         Before it writes, the companion keeps a \"before\" copy of what is there (compressed, in its own state \
         folder, readable only by the person): one per editing session of a file — a session ends after 10 \
         minutes without a write to the file, whatever `session` the page sends — and another whenever the file \
         changed on disk since the companion last wrote it. Free space below `limits.diskFloorBytes` on the volume \
         of the state or of the project, or the copies reaching `limits.snapshotBudgetBytes`, refuse the write \
         (`disk-low`).\n\n\
         `file.save` compares `baseHash` with the text on disk (decoded, `\\n` line ends) and writes only if they \
         are equal; just before the server writes, the file is read once more, and a file changed in between is \
         not overwritten (`conflict`). The file keeps its encoding, byte order mark and line ends; a file with \
         mixed line ends (`file.read.lineEnding: mixed`) is written with the line end most of its lines had. A text \
         the encoding cannot hold is refused (`not-encodable`), never written with replacement characters. New \
         files are UTF-8 without a byte order mark, with LF; `.editorconfig` files are not applied (the companion \
         turns EditorConfig off for its server, so that a save keeps the file's own line ends).\n\n\
         `file.delete` moves to the Trash or deletes nothing (`trash-unavailable`), never deletes for good. On \
         Windows the Trash is the Recycle Bin: `file.delete` is listed in `welcome.methods` and \
         `companion.state.deletePolicy` is `trash`; an item the Recycle Bin cannot take (on a network share or a \
         removable drive, larger than the bin, the bin turned off) is refused with `trash-unavailable`. On macOS and \
         Linux this version has no Trash, so `file.delete` is not listed in `welcome.methods`, always answers \
         `trash-unavailable`, and `companion.state.deletePolicy` is `unavailable`. A development build of the \
         companion never uses the system's Trash, on any system.\n\n\
         Writes are limited to `limits.writesPerSecond` for the whole companion and one `file.save` of a file per \
         `limits.minSaveIntervalMs` (`rate-limited`).\n\n",
    );
}

/// The section of `docs/api.md` about committing, rolling back and undoing a commit.
fn git_section(s: &mut String) {
    s.push_str("## Committing\n\n");
    s.push_str(
        "`git.commit`, `git.rollback` and `git.undoCommit` work only in a `mine` project; the server stays \
         restricted and the companion runs the person's own git as a program. One git operation runs at a time in \
         a project (`rate-limited`).\n\n\
         **What is committed** is what the page checked, counted from HEAD: whole files (`selection[].path`; a new \
         file is added, a deleted one removed) and chosen hunks of a file (`selection[].chunks`, indices of \
         `git.hunks`). The companion gathers them in a temporary index in its own state folder; the person's index \
         is not used. Afterwards, the index entry of each committed path moves to the new commit only when it held \
         HEAD's version or exactly the committed one; a version staged from a terminal stays (`indexKept`). Entries \
         of other paths are not touched. Hunks can be chosen only when `git.hunks.chunkable` is true; a file not in \
         HEAD (untracked or newly added) is `chunkable: false`, `reason: new-file`, and is committed whole.\n\n\
         **Before anything runs**, `expect` is compared with the repository: HEAD must be `expect.headSha`, and every \
         checked file must still be the version `git.status` showed — `diskHash` for a text, `diskBytesHash` for a \
         binary file or one above the text limit, both null for a deleted file. Otherwise `stale-selection`. A \
         selection with no change against HEAD is `nothing-selected`; a git without `user.name`/`user.email` is \
         `identity-missing` — before any hook runs.\n\n\
         **Hooks** run as they do in a terminal: `pre-commit`, `prepare-commit-msg`, `commit-msg`, `post-commit`, \
         with the clean filters, fsmonitor and signing program of the person's configuration. They see the temporary \
         index in `GIT_INDEX_FILE` — exactly what is committed. Their environment holds only the captured `PATH`, \
         `LANG`, `LC_CTYPE`, `GNUPGHOME`, names the person kept (`devtab env keep`), `HOME`, `USER`, `LOGNAME`, \
         `SHELL`, `TMPDIR`, `SSH_AUTH_SOCK`, `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=:`, `GIT_PAGER=cat`, \
         `SSH_ASKPASS_REQUIRE=never` and what git itself adds; stdin is empty; descriptors other than 0–2 are \
         closed. `runHooks: false` commits with `--no-verify`: `pre-commit` and `commit-msg` are skipped, \
         `prepare-commit-msg` and `post-commit` still run, and the journal records it. The output of git and the \
         hooks is streamed (`stream` frames with `text`, at most `limits.maxHookStreamBytes`; credentials and the \
         home folder written as Paths says). A commit that runs \
         longer than `limits.commitTimeoutMs`, or that the page cancels, is stopped with everything it started \
         (SIGTERM, then SIGKILL after five seconds) and leaves no lock file behind: `hook-timeout`, `cancelled`. A \
         failed hook is `hook-failed`, or `hook-tool-missing` when it could not find a program; signing is \
         `signing-failed`; a lock of another git is `index-locked`. Nothing is committed in any of these cases.\n\n\
         **Rollback** brings whole files back to HEAD through the write policy, after a \"before\" copy of each: a \
         changed text file is written with HEAD's text through the server's document layer (keeping its encoding \
         and line ends); a deleted, binary or line-ends-only changed file is restored by the companion's git; the \
         index entry goes back to HEAD. A new file leaves the index and stays on disk; with `deleteAdded` it goes to \
         the Trash through the deletion policy — where the companion has no Trash (macOS and Linux in this \
         version) that is refused (`trash-unavailable`) before anything changes.\n\n\
         **Undo commit** undoes the last commit of the current branch when it is `headSha`, has one parent and no \
         remote branch contains it (`undo-unavailable` otherwise); its changes are uncommitted again, on disk as \
         they were, and its message is returned. `git.status.headUndoable` answers beforehand with the same check \
         (and `headUndoReason` says why not: `not-mine`, `detached`, `root`, `merge`, `pushed`, or `unknown` when \
         git could not tell), so that the page offers Undo only when it would work. Every git the companion runs \
         outside `add`, the commit itself and `git hook run` runs with guard options: nothing a repository's \
         configuration names (fsmonitor, hooks, filters, signature verifiers, external diff) runs. In a `view` \
         project the companion runs no git of its own.\n\n\
         `git.messages` returns the project's last 20 commit messages, kept by the companion (not in its journal).\n\n",
    );
}

/// The section of `docs/api.md` about the git history: the log, a commit, revisions compared, blame.
fn git_history_section(s: &mut String) {
    s.push_str(
        "## Git history

",
    );
    s.push_str(
        "`git.refs`, `git.log`, `git.show`, `git.changes`, `git.diff`, `git.fileAt`, `git.blame` and \
         `git.blockHistory` read the history of the project's repository, in any project (`view` too), and go on \
         while writing is paused. They read only through the server's restricted git: nothing a repository's \
         configuration names runs (hooks, fsmonitor, filters, external diff, textconv, signature programs); the \
         companion runs no git of its own for them. They count against `limits.readsPerSecond`.\n\n\
         **Revisions.** A revision the page sends (`ref`, `sha`, `rev`, `from`, `to`) is `HEAD` or a commit's id, 7 \
         to 64 hexadecimal characters; a branch or a tag is named by its commit from `git.refs`, never by its name, \
         so that nothing the page sends can be taken for an option or for another name. `to` of `git.changes` and \
         `git.diff` may also be `now`: the files on disk. Without `from` the old side is the first parent of `to` \
         (none for the first commit: every file is added). `mergeBase: true` compares with the best common ancestor \
         of `from` and `to` (HEAD for `now`): what a branch did since it parted from `main` is \
         `{from: <main's sha>, to: \"now\", mergeBase: true}`. An unknown commit is `not-found`.\n\n\
         **Paths.** A path read from a revision may be gone from disk: it follows the rules of Paths as text (no \
         `..`, no `.git`), and its content comes from git, not from the disk. What is read from disk — `to: now`, \
         `git.blame` and `git.blockHistory` of the file now — follows the rules of History: a regular file inside the \
         project, not a symlink. When the project is a folder inside a larger repository, files outside the project \
         are not listed (`outside` counts them) and the project's log is the commits that touched its folder. A \
         secret file is listed and read with `secret: true`, as `file.read` reads it. A project that is not in a \
         repository has an empty log, `git.refs.repository: false`, and `not-found` elsewhere.\n\n\
         **Pages and bounds.** `git.log` gives at most `limits.maxLogPage` commits a page; `next` is counted by \
         position, so commits made between two pages can repeat one already listed. `git.show` and `git.changes` \
         list at most `limits.maxGitFiles` files, `git.refs` at most `limits.maxGitRefs` branches and tags, \
         `git.blockHistory` at most `limits.maxBlockRevisions` commits (`truncated` beyond); `git.blame` of more \
         than `limits.maxBlameLines` lines and a side of `git.diff` or `git.fileAt` above `limits.maxTextBytes` are \
         `too-large`. `git.log` and `git.blockHistory` stop on `cancel`.\n\n\
         **You.** `mine` says the commit is the person's: its author's address is the repository's `user.email` \
         (as `git.status.head.mine`); in `git.blame`, whose lines carry no address, the author's name is \
         `user.name`.\n\n",
    );
}

/// The section of `docs/api.md` about the git graph: snapshots, windows of rows, finding, branches, comparing.
fn git_graph_section(s: &mut String) {
    s.push_str("## Git graph\n\n");
    s.push_str(
        "`git.graph.open`, `git.graph.rows`, `git.graph.find`, `git.graph.containing` and `git.graph.compare` draw \
         the history as a graph, in any project (`view` too), and go on while writing is paused. They read as the \
         git history does (through the server's restricted git only) and count against `limits.readsPerSecond`.\n\n\
         **Snapshots.** `git.graph.open` reads the structure of the whole log — HEAD, every local and remote branch \
         and every tag, `order` `date` (by commit time) or `grouped` (what a merge brought in, right under it) — \
         into a snapshot the companion keeps in memory: each commit's id, its parents and children as rows, its \
         lane and colour key; no texts. A row is a commit's number in the snapshot, 0 at the top; a child is \
         always above its parents. `text`, `author` and `path` filter as in `git.log` (`filtered: true`, as for a \
         project inside a larger repository), and an edge across commits a filter left out is `dashed`. The \
         companion keeps at most `limits.maxGraphSnapshots` snapshots, for every page and project together, of at \
         most `limits.maxGraphRows` rows each (`truncated`: the oldest commits are left out, `outside` counts a \
         row's parents below the cut). Opening the same query again while the refs are the same gives the same \
         snapshot (`reused`); a snapshot not read for 10 minutes, the one used longest ago when one more is opened, \
         and those of a removed project are dropped, and the companion keeps none across a restart. `cancel` stops \
         an opening.\n\n\
         **Rows.** `git.graph.rows` gives a window — `count` rows from `start`, at most `limits.maxGraphWindow`, \
         with up to 30 rows above and below it — or the rows of a `list` (at most `limits.maxGraphWindow` numbers \
         in at most `limits.maxGraphListRuns` runs of consecutive rows). A row carries what drawing it needs with \
         its neighbours: its lane and colour key, its parents' rows, lanes and colour keys, and the children of a \
         long edge (`longChildren`: at least `limits.graphLongEdgeRows` rows above, whose other end a window does \
         not reach); its refs, at most `limits.maxGraphRowRefs` (`refsMore` counts the rest). Its texts come from \
         the server's log of the same view. An answer above 2 MiB serves fewer rows of the core (`served`).\n\n\
         **Changes.** After `git.changed`, the next `git.graph.rows` reads the refs again; when they changed, or \
         when the server's rows are no longer the snapshot's, the snapshot is dropped and the answer is \
         `stale-snapshot` with `reason: changed`: open it again. An unknown snapshot — dropped, another project's, \
         from before a restart — is `stale-snapshot` with `reason: unknown`; refs that kept changing while a \
         snapshot was built, `reason: changing`.\n\n\
         **From memory.** `git.graph.find` (a commit's row by its id or the id's beginning), \
         `git.graph.containing` (the branches that hold a row's commit, at most `limits.maxGraphContaining`) and \
         `git.graph.compare` (the rows each of two rows reaches and the other does not, at most \
         `limits.maxGraphCompareRows` a side, and their best common ancestor) ask the server nothing. \
         `containing` and `compare` need a snapshot without a filter (`invalid-params`, `field: snapshot`): a \
         filter can hide what a branch reaches.\n\n\
         No answer of the graph carries a path. Branches and tags reach the page by name, as in `git.refs`, \
         without the names that hold a control character; the page never sends one.\n\n",
    );
}

/// The section of `docs/api.md` about pushing, then the one about fetching and pulling.
fn push_section(s: &mut String) {
    s.push_str("## Pushing\n\n");
    s.push_str(
        "`git.outgoing` and `git.push` work only in a `mine` project. Pushing is the one thing that takes something off \
         the machine — under the person's name, to the person's remote. With `git.fetch` (see Fetching and pulling) \
         it is the only time the companion uses the network for a project: through the person's git, when the page \
         asks (its other use of the network is its own update: see Updates). Nothing is fetched before a push; \
         `behindAtLastFetch` counts from the last fetch (the page's or the person's).\n\n\
         **What goes**: the current branch, to its upstream (the upstream's remote and branch). A branch without an \
         upstream is pushed to the branch of the same name and its upstream is set (`setUpstream`), on the remote \
         `branch.<name>.pushRemote` names, else `remote.pushDefault`, else the only remote, else `origin`; when none \
         of these chooses a remote of the repository: `push-remote-ambiguous` with the remotes' names and a command \
         for the terminal. A detached HEAD is `push-detached`. Never `--force` in any form, never `--no-verify` (the \
         `pre-push` hook always runs), never tags (`--no-follow-tags`), never submodules, never another branch. \
         `git.outgoing` answers what would go — the commits of `@{upstream}..HEAD`, or without an upstream \
         `HEAD --not --remotes` (at most 100, `more` beyond) — with the companion's guarded git, which runs nothing a \
         repository's configuration names; it answers the same `push-detached` and `push-remote-ambiguous` as the \
         push would.\n\n\
         **Before the push**, `expect` (HEAD, the remote's name, the branch, as `git.outgoing` gave them) is compared \
         with the repository: anything different is `stale-selection`. Writing is not paused (`paused`); one git \
         operation at a time in a project and one push per project in `limits.minPushIntervalMs` \
         (`rate-limited`).\n\n\
         **The first push of a project to a remote** waits for the person: the companion's window shows the project, \
         the remote's name, the host and path of its push address, the branch and the number of commits, and the page \
         cannot answer it. The permission is remembered for the project, the remote's name and its push address \
         after `url.<base>.insteadOf` and `pushInsteadOf` — a new address asks again — until the project is made \
         read-only (`project.setView`, `devtab read-only`, the trusted folder that made it writable removed), \
         removed, or `devtab push-forget` forgets it. This version has no window: the push answers \
         `confirmation-unavailable` with `data.command` — `devtab push-allow <remote>` in the project's folder — and \
         pushes after the person ran it. The same command comes with `reason: not-shown` when the push address has \
         control, invisible or bidirectional characters the window would not show plainly; `devtab push-allow` \
         prints the address with them written out (`\\u{202e}`). `git.outgoing.allowed` tells beforehand.\n\n\
         **Credentials** are only the person's git's: the credential helper for `https://`, the ssh agent and \
         `~/.ssh/config` for ssh. No question ever reaches the page: `GIT_TERMINAL_PROMPT=0`, no askpass program \
         (`GIT_ASKPASS`, `SSH_ASKPASS` unset, `core.askPass` emptied, `SSH_ASKPASS_REQUIRE=never`), stdin empty, \
         and git runs in a session of its own without a terminal. A push that needs an answer — a user name, a \
         password, a key's passphrase, a host key to confirm — is `push-needs-input` with the push to run in a \
         terminal. A window of the system (the keychain, an agent's Touch ID) may still appear: it is the system's, \
         not the page's. The page never sees credentials: every address with a user or a password \
         (`https://user:token@host/…`) is written `https://***@host/…` in the streamed output and in every error, \
         the home folder `~` (see Paths), and the journal holds no address at all.\n\n\
         **The run**: the person's whole configuration (the `pre-push` hook, `core.sshCommand`, the credential \
         helper run as in a terminal), the environment of the commit's hooks, a process group of its own, \
         `limits.pushTimeoutMs` and `cancel` (SIGTERM to everything it started, SIGKILL five seconds later): \
         `push-timeout`, `cancelled`. The output is streamed (`stream` frames with `text`, at most \
         `limits.maxHookStreamBytes`). The result counts the commits that went. Errors: `push-rejected` (the remote \
         branch has new commits: pull in a terminal), `push-remote-rejected` (a hook of the server, a protected \
         branch, or another failure, with git's output), `push-auth-failed`, `push-needs-input`, `push-network`, \
         `hook-failed` / `hook-tool-missing` with `hook: pre-push`. A push is never undone by the companion. The \
         journal records the branch, the remote's name, the number of commits and the outcome — never an address \
         or an output.\n\n",
    );
    fetch_section(s);
    branches_section(s);
}

/// The section of `docs/api.md` about fetching and pulling (D65: only when the page asks, only a fast-forward).
fn fetch_section(s: &mut String) {
    s.push_str(
        "## Fetching and pulling

",
    );
    s.push_str(
        "`git.fetch` and `git.pull` work only in a `mine` project and answer `paused` while writing is paused. The \
         companion never fetches on its own: only when the page asks (\"Check for new commits\"). `git.pull` then \
         only fast-forwards; merging, rebasing and conflicts stay in the terminal.\n\n\
         **Which remote**: the one `remote` names, else the remote of the current branch's upstream, else the only \
         remote, else `origin`; none of these, or a name that is not a remote of the repository, is \
         `fetch-unavailable` with `reason: no-remote`.\n\n\
         **Only where a push may go.** A fetch has no permission of its own: it goes only to a remote the person \
         already allowed this project to push to (`devtab push-allow`, see Pushing), at the push address allowed, \
         and only when the remote's fetch address is on the same host as that push address (for a local path, the \
         same address) — so the network reaches only a host the person chose for this project, and its credentials \
         go only where they go for a push. Otherwise `fetch-unavailable` with `reason: not-allowed` and \
         `devtab push-allow <remote>` in the project's folder as `data.command`, or `reason: address` and the fetch \
         to run in a terminal; there is no window. One fetch per project in `limits.minFetchIntervalMs` and one git \
         operation at a time in a project (`rate-limited`).\n\n\
         **The run**: `git fetch --no-recurse-submodules --no-prune <remote>` — nothing is deleted, no submodule is \
         fetched. Credentials as for a push: the person's credential helper, ssh agent and `core.sshCommand`, no \
         question ever reaches the page (no askpass, no terminal, a session of its own). Unlike a push, no hook of \
         the project runs (`reference-transaction` included): the hooks folder is one that cannot exist and the \
         filters and hooks of the configuration are emptied, as for every guarded run. `limits.fetchTimeoutMs` and \
         `cancel` stop git and everything it started. Failures are `fetch-failed` with `reason` `needs-input`, \
         `auth`, `network`, `timeout` or `other`, the fetch to run in a terminal as `command`, and the end of git's \
         output with credentials written `***` and the home folder `~`. The answer gives the remote, the upstream, \
         `ahead` and `behind` as `project.state` counts them now, `received` (how many of `behind` came with this \
         fetch) and `lastFetchMs`. Then `project.changed` with no data goes to the connections subscribed to the \
         project: `project.state` says something new (`behind`, `lastFetchMs`).\n\n\
         **`project.state.lastFetchMs`** is when `FETCH_HEAD` of the working tree was last written — by \
         `git.fetch` or by the person's own fetch — read from the repository's files in any class; null when it \
         never was.\n\n\
         **`git.pull`** fast-forwards the current branch to its upstream's remote-tracking branch as of the last \
         fetch: no network. It refuses, changing nothing, with `pull-unavailable` and the pull to run in a terminal \
         as `command`, when HEAD is detached (`detached`), the branch has no upstream or it was never fetched \
         (`no-upstream`), the branch has commits of its own the upstream does not have (`diverged`: the page offers \
         Pull only when there are none), a merge, rebase, cherry-pick or revert is in progress (`operation`), an \
         incoming file goes through a filter of the repository such as Git LFS (`filter`), more files come than \
         `limits.maxGitPaths` (`too-many-files`), or a file the fast-forward would write is not HEAD's version on \
         disk — changed, staged, new, ignored or deleted (`local-changes`, `paths` naming at most 100 of the \
         project's, `outside` counting the others). Up to date is not an error: `pulled: 0`. A secret by its name \
         comes in as any file: git writes what was committed, and the page still never writes a secret itself. It \
         keeps no \"before\" copies: every file it writes or deletes is HEAD's version, which git keeps in the commit the pull leaves (a \
         copy would add nothing, and copying thousands of files took tens of seconds). In a project inside a larger \
         repository the fast-forward moves the whole working tree, as in a terminal: the checks cover every file it \
         writes, files outside the project are counted and never named. The fast-forward is `git merge --ff-only` of the \
         upstream's commit with the guarded git: no hook runs (`post-merge`, `post-checkout`), no signature is \
         verified, no stash is made. The answer counts the commits and files and gives the new HEAD; \
         `project.changed` with no data follows, and `git.changed` and `files.changed` as for any change on disk.\n\n\
         **The journal** records, for a fetch, the remote's name, `behind` and `received`; for a pull, the numbers \
         of commits and files — never an address, a path or an output.\n\n",
    );
}

/// The section of `docs/api.md` about branches (D73: switching, making, renaming and deleting local branches).
fn branches_section(s: &mut String) {
    s.push_str("## Branches\n\n");
    s.push_str(
        "`git.refs` lists the branches in any project (see The git history). It gives each local branch its \
         upstream as the repository's configuration names it (read by the companion from the repository's files, as \
         `project.state` reads it: nothing runs), `ahead` and `behind` as `project.state` counts them for the \
         current branch (for the first `limits.maxBranchCounts` local branches with an upstream that was fetched, \
         most recently changed first; null for the rest and for remote branches), and every branch the time of its \
         commit (`timeMs`). `recent` names the local branches HEAD was switched to, newest first, from the end of \
         HEAD's reflog: each once, only branches that exist, at most 20.\n\n\
         `git.checkout`, `git.createBranch`, `git.renameBranch` and `git.deleteBranch` work only in a `mine` \
         project, answer `paused` while writing is paused, count against `limits.writesPerSecond`, and run one at a \
         time with the project's other git operations (`rate-limited`). They use the companion's guarded git: no \
         hook runs (`post-checkout`, `reference-transaction`), no filter, fsmonitor or submodule. They never touch \
         a remote: deleting a remote's branch, merging and rebasing stay in the terminal.\n\n\
         **Names.** A branch's name follows git's rules for a branch (`git check-ref-format --branch`): 1 to 255 \
         bytes, not `HEAD` or `@`, no leading `-`, no control character, space or any of `~ ^ : ? * [ \\`, no \
         `..`, `@{` or `//`, no leading or trailing `/`, no trailing `.`, no part between slashes that starts with \
         `.` or ends with `.lock`. A name that breaks one is `invalid-params` naming the field and the rule; no name \
         ever reaches git as an option.\n\n\
         **`git.checkout`** switches to a local branch, or (`remote: true`) to a remote's branch: through the local \
         branch `name` (by default the remote branch's name without its remote), made to track the remote branch \
         when there is none, used as it is when it tracks it already (it is not moved: pulling is `git.pull`), and \
         refused with `exists` when it tracks something else or nothing. The branch already checked out is not an \
         error (`files: 0`). Before the switch the companion checks what `git.pull` checks — no merge, rebase, \
         cherry-pick or revert in progress (`operation`), at most `limits.maxGitPaths` files to write (`too-many-files`), \
         none going through a filter of the repository (`filter`), and each file \
         the switch writes or deletes still HEAD's version on disk and in the index (`local-changes`, with `paths` \
         of the project's naming at most 100 and `outside` counting those outside the project); changes to other \
         files go along to the new branch, as in a terminal, and nothing is stashed. It keeps no \"before\" copies: \
         every file the switch writes or deletes is HEAD's version, which git keeps in the commit the switch leaves \
         (a copy would add nothing, and copying thousands of files took tens of seconds). A branch checked out \
         in another working tree is `worktree`. The answer gives the branch, its upstream, `ahead` and `behind` \
         after the switch, the number of files changed and the new HEAD.\n\n\
         **Smart and Force Checkout** (D78). After a refusal with `local-changes` the page offers the person a \
         choice, as IntelliJ does, and calls again with `mode`; without a mode nothing is ever stashed or \
         discarded. Every other check stays: a filter or too many files are refused as without a mode, before \
         anything is touched. With a mode, the files in the way (changed, staged, new, \
         ignored or deleted) first get a \"before\" copy each (`Before checkout`; \"nothing was there\" for one \
         deleted on disk; none for a secret by its name, which the local history never holds), all of them one \
         group of the local history named `Before switching <branch> → <branch>`; \
         then the companion's guarded git stashes exactly those files (`git stash push --all` with their paths; \
         the person's other changes and stashes are not touched) and switches. `smart` then puts the stash back \
         (`git stash pop`): when it all comes back the stash is gone (`restored: true`); when it does not — a \
         conflict, left with git's conflict markers and unmerged in the index as a terminal's `git stash pop` \
         leaves it, or a new or ignored file the new branch has too — the stash stays, and the answer names the \
         files (`conflicts`, at most 100, and `conflictsOutside`), the stash's commit (`stash`) and `command` (`git \
         -C … status`); after resolving, `git stash drop` removes the stash. `force` drops the stash: the \
         changes are discarded and stay in the local history — unless a copy could not keep a file's content (a \
         binary file, one above `limits.maxTextBytes`, a file outside the project, a secret), then the stash \
         stays and `stash` names it. A switch git refuses after the stash puts the stash back. `changes` in the answer says \
         all of it: `mode`, the files in the way (`paths`, `outside`), `group` and `groupTimeMs` of the copies, \
         `restored`, `stash`, `conflicts`, `command`; the journal gets the mode, how many files were in the way, \
         whether they came back and whether a stash stayed — never a name or a path.\n\n\
         **`git.createBranch`** makes a branch at `from` — `HEAD` or a commit's id, a branch named by its commit from \
         `git.refs` so that the new branch tracks nothing — and with `checkout` switches to it as `git.checkout` \
         does. A name taken is `exists`; a name that is a folder of existing branches, or under an existing branch, \
         is `clash`; a remote's branch's name (`origin/main`) is `remote-name`; an unknown commit is `not-found`.\n\n\
         **`git.renameBranch`** renames a local branch, the current one too; its upstream stays. Refused with \
         `not-found`, `exists`, `clash`, `remote-name`, `worktree` or `operation`.\n\n\
         **`git.deleteBranch`** deletes a local branch that is not checked out (`current`, `worktree`). One with \
         commits the current branch does not have is refused with `not-merged` and `commits`, unless `unmerged` \
         says the person confirmed on the page. The answer gives the commit the branch was on — `git.createBranch` \
         with it as `from` makes the branch again — its upstream and the number of commits that were not merged.\n\n\
         Every refusal is `branch-unavailable` with `reason` and the same thing for a terminal as `command`; \
         nothing was changed. After each change `project.changed` with no data goes to the connections subscribed \
         to the project (read `project.state` and `git.refs` again); `git.changed` and `files.changed` follow as for \
         any change on disk. The journal records whether a branch was made and how many files changed, or whether \
         a deleted branch was merged — never a branch's name or a path.\n\n",
    );
}

/// The part of the history's section of `docs/api.md` about the history across the renames the page made.
fn renames_section(s: &mut String) {
    s.push_str(
        "**Renamed and moved files.** When `file.rename` renamed or moved a file or a folder, the companion keeps a \
         link from the old path to the new one (`snapshots/<id>/renames.jsonl`; for a folder, the regular files it \
         moved). `history.file` with `renames: true` goes on across the links, newest first, at most \
         `limits.maxRenameHops` of them: each earlier path's points up to the rename, with `oldPath`; `renames` says \
         where the history crosses each (`timeMs`, `from`, `to`, and `folder` when the file moved with its folder), \
         and `renamedAway` that the path's earlier points went with a file renamed away from it (a file made at a \
         freed path does not take them; nor does a file made later in a renamed folder). A point of an earlier path \
         is served by S6 of that path; the rename itself says the companion saw a regular file there. A rename made \
         outside (a terminal, another program) has no link and is never guessed. Without `renames: true` the answer \
         is as before, with one hint: `renamedFrom`, the newest rename that brought the file to the path. \
         `history.project` with `renames: true` adds `renamedTo` to the copy `Before rename` of a file the page \
         renamed or moved (where it went), and leaves such a file out of `deleted` (its points are in the history of \
         its new path); without it the answer is as before. Whatever \
         was asked, `history.content` reads a point of an earlier path, and `diff.sides` compares it with the file \
         and `history.restore` writes it into the file as it is named now (the name stays) when the point is in the \
         stretch of the file's history (`invalid-params` and `not-found` for another file's point, as before). A link \
         lives as long as the copy `Before rename` taken with it, and goes with a purge. A companion that announces \
         `limits.maxRenameHops` understands `renames`; an older one answers `invalid-params`.\n\n",
    );
}

/// The part of the history's section about the groups of copies: the folded feed and `history.group`.
fn history_groups_section(s: &mut String) {
    s.push_str(
        "**Groups.** `history.project` with `groups: true` folds each group of the companion's copies that has two \
         points or more on the page — the same `group` and `timeMs`, among the points S6 serves — into one entry of \
         `groups`: `group`, `timeMs`, `label`, `action` (the method that took the copies), `files` (its points \
         served), `withText` (of them, those with `content`) and the first three `paths` by path; none of its points \
         is in `points`, and `cursor`, `limit` and `next` count only the points left. A group with one point served \
         stays that point, with its `group`. `groups` holds the groups of the page's window, as `marks` does, newest \
         first (by name within a millisecond); without `groups: true` the answer is as before. A file's history does \
         not fold. `history.group {project, group, groupTimeMs, cursor?, limit?}` lists one group's points — the \
         same points by the same rule (S6), without the hidden point of a deleted folder — by `path`, then by \
         `point`, at most `limit` a page (1 to `limits.maxHistoryPage`, that many when absent); `next` is the `point` \
         of the last one, null on the last page, and `cursor` takes it (any other is `invalid-params` with `field: \
         cursor`); `files` is how many points the group serves in all. A group with no point served now — gone with \
         retention or a purge, or never there — is `not-found`; a name above 8192 bytes is `invalid-params`. It \
         reads only the companion's store, in any project, and asks the server nothing. A companion that offers \
         `history.group` understands `groups`; an older one answers `invalid-params` (the parameters are strict).\n\n",
    );
}

/// The part of the history's section about the marks the companion puts after its own git operations.
fn history_operation_marks_section(s: &mut String) {
    s.push_str(
        "**Marks of git operations.** After each of its own git operations the page asked for has succeeded, the \
         companion puts a mark of kind `system` in that project, with the time of after the operation: `commit` \
         (`git.commit`: `sha` the commit, `branch` the current branch, absent on a detached HEAD; name `Commit \
         3f9a1c2 to main`), `undo-commit` (`git.undoCommit`: `sha` the commit taken back, `branch`; `Undo commit \
         3f9a1c2`), `push` (`git.push`: `sha` HEAD, `branch` the branch on the remote, `from` the local branch, \
         `remote`, `commits`; `Push of 2 commits to origin/main`, `Push to origin/main` with none), `pull` \
         (`git.pull` that brought commits: `sha` HEAD after, `branch`, `from` the upstream, `commits`; `Pull of 3 \
         commits from origin/main`) and `checkout` (`git.checkout`, and `git.createBranch` with `checkout`, that \
         switched: `sha` HEAD after, `branch` the branch now, `from` the branch left or HEAD's short commit; \
         `Checkout main → feature`, after the group of its copies with `mode`). `name` is English, for a client that \
         does not know the operation; a page says it in its own words from the fields. A fetch, a branch renamed or \
         deleted, a rollback (its copies are a group), an operation that failed, was refused or changed nothing, and \
         anything done outside the page leave no mark. A mark beyond `limits.maxMarks` is not put and the operation \
         goes on; one put is told with `history.changed` after the operation's answer.\n\n",
    );
}

/// The section of `docs/api.md` about the history: the feed, restoring, purging.
fn history_section(s: &mut String) {
    s.push_str("## History\n\n");
    s.push_str(
        "**The feed** merges three sources. `server`: the local history of the companion's server — `External \
         change` (a change on disk, the bytes as they were, when they are UTF-8 text of at most 2 MiB), `Saved` (a \
         save through the document layer: its text, with `\\n` line ends, without a byte order mark), `Deleted`; \
         kept only while the project is open, at most 500 paths of one batch of file events, by default five working \
         days and 512 MiB per project (`companion.state.history` says the term and size for every project without its \
         own and how many projects have their own; only the person changes them, `devtab history keep`). \
         `companion`: the companion's own copies of what the server does not keep — `Before save`, `Before edit`, `Before rename`, `Before delete`, `Before create`, `Before rollback`, `Before restore` \
         (the bytes before each write from the page; `Before create` without content); `Before checkout` (the files \
         a switch with `mode` moved out of its way, see Branches); `Uncommitted when added` and \
         `Uncommitted when made writable` (the files with uncommitted changes when the project was added or made \
         writable); `Changed while away` and `Deleted while away` (what changed while the companion was not \
         running, found when it started again); `External change` (what the server left out: a batch of more than \
         400 paths from the 401st on, files above 2 MiB up to the text limit, files that are not UTF-8). Its copies \
         leave out `.git`, files git ignores, secrets, binary files and files above the text limit, and what the \
         person excludes (`devtab history exclude`). `commit`: the commits that changed the file (the last 100).\n\n\
         **Points** are opaque: pass them back to `history.content`, `diff.sides` (`base: {point}`) and \
         `history.restore`. A point is served only while its path is a regular file inside the project; a symlink \
         at the path serves none of them (`not-found`). For a file that is gone, the companion's copies and the \
         commits are served, and the server's points only when the companion itself saw a regular file there (and \
         never a symlink). Each point's `content` says whether it keeps a version of the file: when true, \
         `history.content`, `diff.sides` and `history.restore` give its text (`too-large` above \
         `limits.maxTextBytes`); when false they answer `not-found` — a moment the companion noted without a text \
         (`Before create`, `Deleted while away`, a write's `Before …` of a binary file or of one above the text \
         limit), or a commit that does not hold the file (the commit that deleted it). One rule decides both. \
         `group` takes the companion's points of one action of several files together (D77), named as the history \
         shows it, with the same `timeMs` on each: `Before deleting the folder src/legacy` (`file.delete` of a \
         folder: a copy of each regular file in it, and a point of the folder itself, which no feed lists), `Before \
         discarding changes` (`git.rollback`: a copy of each path, a point without content for a path with no file) \
         and `Before switching init → main` (the copies of a switch with `mode`). An action keeps its group even for \
         one file. The pair (`group`, `timeMs`) is the group's key, one per action in a project: a new group takes \
         the time of now, or the millisecond after the project's latest group when the clock has not moved past it. \
         The answers of these actions name it (`group`, `groupTimeMs`). `group` is absent on a point of its own, and \
         on the server's points and the commits. `history.content` of a companion copy has `\\n` line ends; a copy \
         that is not UTF-8 reads as `windows-1252`. `history.project` is newest first, at most \
         `limits.maxHistoryPage` points a page; `next` is the cursor of the next page (stable while new points \
         arrive); `since` keeps points at or after a time; `deleted` lists every file that is gone and has a point \
         in the feed, also one whose only point has no content, whatever `since`, `cursor` and `limit` — \
         `history.file` of such a file adds its commits, from which it can be restored. A copy of the companion's \
         whose folder is gone too (a folder deleted from the page) is served as a copy of a file that is gone: \
         listed and read (`history.content`); `history.file`, `diff.sides` and `history.restore` of its path answer \
         `not-found` until the folder is there again.\n\n",
    );
    history_groups_section(s);
    s.push_str(
        "**Gaps.** The companion keeps its history only while it runs. When it starts again (also after its server \
         failed) and when a removed project is added again, it reconciles: files changed since it last watched \
         get a copy `Changed while away`, files gone a point `Deleted while away`, and the stretch becomes a gap — \
         the event `history.gap {from, to, paths}` to the pages subscribed to the project, `history.file.gaps` and \
         `project.state.historyGaps`. Versions in between that were overwritten before the companion returned are \
         not anywhere. A gap may say why (`cause`, also in `history.gap`): `lost-events` — the companion ran, the \
         system did not report some changes and the whole project was checked; absent when it did not watch.\n\n\
         **`history.restore`** works only in a `mine` project and goes through the write policy of the writes \
         (`secret-file`, `protected-path`, `outside-project`, `disk-low`, `rate-limited`). `currentHash` is the hash \
         of the file's text as the page showed it (null for a file that is gone); a file changed since is \
         `conflict`. Before it writes, the companion always keeps a copy `Before restore` of what is there; \
         `before` names it, and restoring it undoes the restore. The whole file is replaced through the server's \
         document layer: it keeps its encoding, byte order mark and line ends; a file that is gone is created again \
         with its folders (UTF-8, LF). A companion copy that is not UTF-8 goes back only into a `windows-1252` file \
         (`not-encodable` otherwise). A point of another file, or one S6 does not serve, is `not-found`.\n\n\
         **`history.requestPurge`** asks the person to delete the project's local history: the server's history \
         folder of the project and the companion's copies; the project is closed in the server and opened again. \
         The page cannot answer: this version has no window, so it answers `confirmation-unavailable` with \
         `data.command` (`devtab history purge <folder>`), which asks on the terminal.\n\n\
         **Marks** (\"labels\" to the person) name a moment of the project's history: a label a person put \
         (`kind: user`) or the companion's own git operation (`kind: system`, with its `operation`). A mark holds no \
         file. The companion keeps the marks beside its copies: they go with the points of their day (a day with \
         only a mark counts as a working day) and with a purge, and stay when the project is removed. \
         `history.project` with `marks: true` adds `marks`, those of the page's window, newest first: below the time \
         of `cursor` (no bound without one), at or above the time of `next` (every older one when `next` is null) \
         and at or after `since` — each mark comes on exactly one page, and none counts against `limit`. A companion \
         that announces `limits.maxMarks` understands `marks`; an older one answers `invalid-params` (the \
         parameters are strict). A project keeps at most `limits.maxMarks` marks of both kinds \
         (`too-many-marks`); a label's name is at most `limits.maxMarkNameChars` characters. When the marks change, \
         the pages subscribed to the project get `history.changed`, without data.\n\n\
         **Labels** are the marks a person puts, in a `mine` project and not while writing is paused (`not-mine`, \
         `paused`; counted against `limits.writesPerSecond`, `rate-limited`): `history.putMark {project, name}` puts \
         one with the time of now and answers it; `history.renameMark {project, mark, name}` renames one (its time \
         and id stay; a system mark is `invalid-params` with `field: mark`); `history.deleteMark {project, mark}` \
         deletes a mark of either kind — no version of a file goes with it, and nothing undoes it. A name is kept \
         without the spaces around it and is 1 to `limits.maxMarkNameChars` characters, with no control (a line end, \
         a tab) or invisible character (`invalid-params` with `field: name`); two labels may have the same name. A \
         mark's id is `m_` and 10 base32 characters (`invalid-params` with `field: mark` otherwise); one that is not \
         there is `not-found`. The server is not asked: the labels are the companion's alone. The journal records the \
         kind of the mark, never its name.\n\n\
         **A file at a label.** `history.file` with `marks: true` adds `marks`: the user marks the file's history \
         reaches — those with a point of the answer (of any source, commits too) at or before them — newest first, \
         each with `at`, the file at the mark's time: `version` with the `point` of the feed that holds it, `now` \
         (no change of the file is known after the mark), `absent` (the file did not exist then) or `unknown` (the \
         history keeps no version of that time). The companion works it out from what each point means, commits \
         left out: the server's points and the copies of the baseline, the reconciliation and the top-up hold the \
         file after a change (`Deleted`, `Deleted while away`: no file); every other copy (`Before …`) holds it as it \
         was before a write (`Before create`: no file). A point of the mark's millisecond counts as before the mark \
         when it holds the file after a change, and as after it when it is a copy before a write. The last point \
         before the mark gives the state when it holds the file after a change; otherwise the first point after the \
         mark when it is a copy before a write; otherwise `now` when no point comes after the mark and the file is \
         there; otherwise `unknown`. A point without a text gives `unknown`.\n\n",
    );
    history_operation_marks_section(s);
}

/// The section of `docs/api.md` about open files: one file outside the added projects.
fn open_files_section(s: &mut String) {
    s.push_str("## Open files\n\n");
    s.push_str(
        "A person opens one file outside the added projects from their terminal: `devtab open <file> [--line N[:M]] \
         [--read-only]`. The companion keeps it in its list of open files, at most `limits.maxOpenFiles`: opening one \
         more drops the one opened longest ago, a file not opened again for `limits.openFileIdleMs` (30 days) is \
         dropped, and `openFile.forget` or `devtab files forget` drop one at once — the page loses its right to it. \
         For such a file the companion runs no git and no hook, lists no folder, reads no other file (not even an \
         `.editorconfig`), creates, renames and deletes nothing, and does not open the file's folder in its server: it \
         reads and writes the one file itself. A file inside an added project is not an open file: it opens as that \
         project's file.\n\n\
         **How a page gets it.** The opening waits `limits.openTokenMs` (two minutes) for a page, as a token: 128 \
         random bits, claimed once, and only by a page of the extension it was first given to (the relay names the \
         origin of each connection to the companion; a connection without one is given nothing). The companion sends `open.requested {token}` to the connected \
         page that reported the latest focus with `page.activity` (a visible page before a hidden one); a page that \
         never sent `page.activity` gets no `open.requested`, so pages older than open files are left alone. A page \
         that connects later asks `openFile.pending`. When the companion knows the extension's id (`[browser] \
         extension`: those of the browsers' stores and the one in Firefox, and in a development build the development ids \
         `devtab install-host --dev` allowed), only its pages are told.\n\n\
         **No page connected.** The companion starts the browser in the profile that holds the extension, on \
         `chrome-extension://<id>/src/app/index.html#/projects/open/<token>`, and binds the token to that extension; \
         the page claims it as above (`openFile.claim` with the token from its address, or `openFile.pending`). Not \
         claimed within five seconds, a page of that extension that connected meanwhile gets `open.requested`, else \
         the same command line runs once more; still not claimed after five more seconds, the person is told — and \
         the opening still waits for its two minutes. With `[integration] when_closed = \"notify\"` the browser is \
         not started and the person is only told. The command line is the browser's own executable, \
         `--profile-directory=<folder>` and that address — nothing from a page, a path or an address of a request; \
         on macOS a browser that is not running is started through Launch Services. Which profile: the one the \
         person set; else the one a page claimed an opening in the last time the companion started the browser \
         there; else the one profile holding the extension (`Extensions/<id>` or `Local Extension Settings/<id>`, \
         looked up by path: on macOS only in the folders `Default` and `Profile 1` to `Profile 100`); with several, \
         on Linux and Windows the one whose extension settings hold the `install` number a page named in `hello`, \
         on macOS none — the browser is started with the address only and opens the profile it used last. `devtab \
         browser detect`, `set` and `show` say and change which.\n\n\
         **Firefox.** The same, with two differences. The page's address is the one a page of Firefox named in \
         `hello.address`, checked again: `moz-extension://<uuid>/src/app/index.html#/projects/open/<token>` is the \
         command line's one argument, and Firefox chooses the profile. When it is another profile than the address's, \
         the extension of that one connects as Firefox starts and gets `open.requested` in the second round. Firefox \
         is started when the person set it (`devtab browser set --browser firefox`), and, with no browser set, when its \
         page was the last to connect, when only its profiles hold what is opened, or when no other browser can be \
         started; never before a page of Firefox has connected once.\n\n\
         `openFile.claim` answers what was opened: `kind: file` with the \
         open file's id, mode and marks, `kind: project` with the project and the path of a file inside an added \
         project (read and written with the project's methods and class), or `kind: scratch` with a scratch on disk \
         the person made or opened from the terminal or the menu bar (see Scratches). A token that is unknown, claimed already, \
         expired or bound to another extension is `not-found`. At most `limits.maxPendingOpens` openings wait at \
         once and at most `limits.opensPerTenSeconds` are made in any ten seconds; `devtab open` is refused above \
         either. A binary file or one above `limits.maxTextBytes` is not opened.\n\n\
         **Mode.** `edit` (the page may write the file) or `read`, with `reason`:\n\n\
         - `secret` — a secret place, judged on the canonical path (symlinks resolved, names compared after NFC and \
           case folding): a secret's name as in projects (`.env`, keys, `.netrc`, …, the person's own names too — a \
           name the person makes a secret makes a file open already read-only), `~/.ssh`, `~/.gnupg`, `~/.aws`, \
           `~/.kube`, `~/.azure`, `~/.config/gh`, `~/.config/gcloud`, `~/.docker/config.json`, the keychains, the \
           browsers' data folders and the companion's own state folder;\n\
         - `executes` — a file that runs by itself (`executes: true`: `~/.zshrc`, `~/.bashrc`, `~/.profile`, the fish \
           configuration, `~/.gitconfig`, launch agents, autostart entries, systemd user units, anything inside a \
           repository's `.git`, …) while the setting \
           `[files] executes = \"read\"` holds (`devtab files policy --executes read`); with the default `edit` such \
           a file is writable, marked, and each write has a journal line of its own and a \"before\" copy;\n\
         - `remote` — not on a local volume;\n\
         - `not-utf8` — not UTF-8 text; it reads as `windows-1252`;\n\
         - `read-only-file` — the person cannot write the file (no write permission, or another owner);\n\
         - `requested` — `devtab open --read-only`;\n\
         - `replaced` — since the person opened it, the file was replaced by another (another inode), moved, or \
           became a symlink: read-only until a person opens it again.\n\n\
         Opening the same file again from the terminal gives it the mode the rules give it now.\n\n\
         **Links.** Once the person turned links on (`devtab integrate on url`), a link \
         `devtab://file/<path>[?line=N[&column=M]]` from any web page, message or program reaches the page the same \
         way, as a request only: a file of an added project opens as that project's file (`kind: project`), a file \
         already open as it is; a file outside them only after the person confirmed it in the companion's window, \
         then in mode `read` without a `reason`, `via: link` — a link never gives `edit`. A link never opens a secret \
         place or a file that runs by itself.\n\n\
         **Writing.** `openFile.save` and `openFile.restore` work only in mode `edit` (`not-editable` with the \
         `reason` otherwise). They compare the text on disk with `baseHash` or `currentHash` (`conflict`), keep a \
         \"before\" copy in the companion's own store (one per editing session, as for project files; always one \
         `Before restore`), write the new bytes to a temporary file beside the file, look once more that the file is \
         still the one opened — the same volume and inode, not a symlink, the same bytes (`conflict` or \
         `not-editable` with `replaced` otherwise) — and rename it over the file, keeping its permissions. The byte \
         order mark and the line ends stay as they were; a file with mixed line ends gets the line end most of its \
         lines had. `limits.writesPerSecond`, `limits.minSaveIntervalMs`, `limits.diskFloorBytes` and \
         `limits.snapshotBudgetBytes` apply as for project files. `openFile.history` lists the copies (opaque points \
         `f:…`), `openFile.historyContent` gives one's text and `openFile.restore` writes one back; forgetting a file \
         drops its copies.\n\n\
         `openFile.read` answers as `file.read` does: `secret` for a secret place, `protected` for a file that runs \
         by itself, `encoding` `utf-8` or `windows-1252`. `displayPath` starts with `~/` under the home folder and is \
         the canonical absolute path elsewhere. `companion.state.openFiles.executes` is the setting. The journal \
         records each opening (how it came, the mode, what confirmed it), each write (without path or content) and \
         each forgetting.\n\n",
    );
}

/// The section of `docs/api.md` about the pause of writing.
fn pause_section(s: &mut String) {
    s.push_str("## Pausing writes\n\n");
    s.push_str(
        "One switch turns writing off everywhere: `devtab pause` in a terminal, or `companion.pause` from the page. \
         While it is on, every write answers `paused` and does nothing — `file.save`, `file.create`, \
         `folder.create`, `file.rename`, `file.delete`, `git.commit`, `git.rollback`, `git.undoCommit`, \
         `git.push`, `git.fetch`, `git.pull`, `git.checkout`, `git.createBranch`, `git.renameBranch`, \
         `git.deleteBranch`, `history.restore`, `history.putMark`, `history.renameMark`, `history.deleteMark`, `openFile.save`, `openFile.restore`, `scratch.write`, `scratch.rename`, \
         `scratch.delete` — checked after the project or the open file is found (`not-found`, `not-mine` and `not-editable` come first) and before anything else is looked at. Reads \
         work as before; so do the requests to the person, making a project read-only and removing one, which only \
         take rights away or ask. A write that had already started when the pause came finishes. \
         `companion.state.paused` says whether writing is paused; `companion.paused` and `companion.resumed` tell \
         every connection when it changes. The pause is kept across restarts of the companion. Only a person at \
         the terminal turns writing on again (`devtab resume`); the page has no method for it. The journal records \
         who paused (channel `browser` or `devtab`) and each resume, with who had paused and for how long.\n\n",
    );
}

/// The section of `docs/api.md` about browser profiles (`profiles.list`, `profile.*`).
fn profile_section(s: &mut String) {
    s.push_str("## Browser profiles\n\n");
    s.push_str(
        "One companion serves the extension of several browser profiles; each has its own set of projects and \
         scratches. A profile is recognised by `hello.install`. The number is the page's own word, so this is a \
         convenience for one person with several profiles, not a boundary between two people: a folder's rights (its \
         class, its pushes, the trusted folder it lies in), the terminal's position and the local history are the \
         same in every profile that holds the folder.\n\n\
         **In the handshake.** A page that can ask the person sends `profile` in `hello`, `{}` or \
         `{\"name\":\"Work\",\"namedMs\":1700000000000}` when the person named it, and reads `welcome.profile`:\n\n\
         - `{\"state\":\"chosen\",\"id\":\"b_…\",\"name\":\"Work\",\"named\":true,\"namedMs\":…}` — the page's own \
         profile. A new install number gets one at once when there is no other profile: it holds everything there is.\n\
         - `{\"state\":\"choose\",\"profiles\":[{\"id\":\"b_…\",\"name\":\"Work\",\"projects\":3,\"scratches\":5,\"seenMs\":…}]}` \
         — the number is new and there are other profiles. Ask the person and call `profile.choose`: `{}` makes a new, \
         empty profile, `{\"profile\":\"b_…\"}` continues as that one (the number joins it). Until then every method \
         of projects, scratches and the terminal, and `project.requestAdd`, `project.chooseFolder`, \
         `profile.setName` and `profile.addProject`, answer `profile-not-chosen` with `reason: choose`.\n\
         - `{\"state\":\"unavailable\"}` — the companion could not read which profile holds what. Methods of \
         projects, scratches and the terminal answer `internal`: a list is never shorter than it should be without \
         a word.\n\n\
         A new number of a page that sends no `profile` in `hello` (an older extension) gets a profile that holds \
         everything there is, as before. A page that names no install number has no `welcome.profile` and sees every \
         project, scratch and session.\n\n\
         **The browser.** A person tells their profiles apart by the browser first, so the page says which one it runs \
         in with `profile.setBrowser` after each `welcome` that offers the method, also before the choice. The \
         companion keeps it for each install number, and `browsers` of `profiles.list` has every browser of a profile: \
         two when a browser continues as the profile of another. Of a page that does not say it the companion knows \
         Firefox and Edge by the extension's id, and nothing of the others. It is a word for people: nothing is allowed \
         or refused by it.\n\n\
         **The name.** A profile the person did not name is called as its browser (`Chrome`), and with 4 characters of \
         the hash of its number after it when another profile has that name (`Chrome-3f2a`; 6 when that is taken too). \
         While the companion does not know the browser, it is `DevTabDev-` and those characters. A profile made before \
         its browser was said takes the browser's name with the `profile.setBrowser` of the same connection; no name \
         changes by itself later. A name follows the rules of a scratch's (at most \
         `limits.maxProfileNameChars` characters). The page keeps the person's name with its time and sends both in \
         every `hello`; `devtab profile rename` changes it in the companion. Of the two the later counts: when `named` \
         is true and `namedMs` is later than the page's own, the page takes the companion's name. An open page hears of \
         it with `profiles.changed`, whose `profile` is the page's own profile as it is now; a closed one in its next \
         `welcome`. A name in `hello` that breaks a rule is not kept, and the connection goes on.\n\n\
         **What another profile holds is unknown to this one.** `projects.list` and `scratch.list` do not have it; a \
         call that names such a project or scratch answers `not-found`, as for an id that never was; no event tells of \
         it; a path in a terminal's output is in no project. A terminal session is seen by the profile it was \
         started in (`terminal.state`, `terminal.attach` and the rest: `session-gone` for another's); one started with \
         `devtab run` by every profile. `terminal.changed` counts the sessions this page sees.\n\n\
         **Adding and removing.** `project.requestAdd` adds to the page's profile; a folder the companion knows \
         already is added at once, with its id, its rights and its history; so does `project.chooseFolder` with the \
         folder the person chooses. `profile.addProject` does the same by the \
         id of a project of another profile, as `profiles.list` gives it. `project.remove` and `scratch.delete` take it \
         out of the page's profile; when no other profile holds it, the project leaves the companion and the scratch \
         is deleted, as before. A page of the profile hears `projects.changed` or `scratch.changed`; the other \
         profiles hear nothing.\n\n\
         **From the person.** `devtab add`, `devtab scratch new`, the menu bar and \"Open With\" use the profile named \
         with `--profile`, else the one of `devtab profile use`, else the one whose page was active last \
         (`page.activity`, then the last connected). An opening of a project's file or of a scratch goes to a page of a \
         profile that holds it; `openFile.claim` of another profile's page answers `not-found` and leaves the token.\n\n",
    );
}

/// The section of `docs/api.md` about scratches on disk (`scratch.*`).
fn scratch_section(s: &mut String) {
    s.push_str("## Scratches\n\n");
    s.push_str(
        "A scratch is a file of no project that the page makes, edits and deletes; the companion keeps it on disk in \
         its own folder (`scratches/` in its state folder, 0700, each file 0600, never executable). The page names a \
         scratch only by the id the companion gave it (`s_` and 10 base32 characters), never by a path, and no \
         answer carries a path. A scratch is a `name` (without its extension, as the page shows it), a `language` \
         of the page's editor (a lowercase word, `[a-z][a-z0-9_-]{0,31}`; one the companion does not know is kept, \
         its file written with `.txt`) and a UTF-8 `text`. A name is 1 to `limits.maxScratchNameChars` characters, \
         holds no control, invisible or bidirectional character and none of `/ \\ : * ? \" < > |`, and starts and \
         ends with neither a space nor a dot; anything else is `invalid-params` with `field: name`. Names may repeat.\n\n\
         **Versions.** `version` is an opaque string, compared only for equality. Every change of the text gives a \
         new one — a write from the page, or an edit of the file outside the page (the person's own editor): \
         `scratch.write` with `id` needs the `baseVersion` it started from and answers `conflict` with \
         `data.currentVersion` when the text changed since; nothing is written then. A rename keeps the version.\n\n\
         **Limits.** At most `limits.maxScratches` scratches (`too-many-scratches` for one more) of at most \
         `limits.maxScratchBytes` bytes of UTF-8 each (`too-large`); a write needs `limits.diskFloorBytes` free on \
         the volume of the companion's state (`disk-low`, with `usedBytes` the scratches' bytes and `budgetBytes` \
         their most) and counts against `limits.writesPerSecond`. A write goes to a temporary file in the same \
         folder, then is renamed over the scratch: a scratch is either its old text or its new one.\n\n\
         **Deleting.** `scratch.delete` takes the scratch out of the list at once and moves its file and record \
         to `scratches/.deleted/`, where the person can take it back by hand; the companion empties that folder of \
         what was deleted more than 30 days ago, and keeps at most 200 deleted scratches. It never deletes a \
         scratch for good at the page's request.\n\n\
         **Pause and journal.** The three writes (`scratch.write`, `scratch.rename`, `scratch.delete`) answer \
         `paused` while writing is paused. The journal records making, renaming and deleting a scratch, by its id \
         — never its name or text; a write of a scratch's text alone leaves no line.\n\n\
         **From the person.** `devtab scratch new` makes an empty scratch in plain text, or in the language \
         `--language` names; the menu bar's \"New Scratch…\" first lets the person choose the language in its own \
         window, from the list the page named in `hello.languages`. It is named as the page names a new one \
         (`scratch`, `scratch_1`, …), and the page shows it (`devtab scratch open <id>` the same for one there \
         already): a connected page that named `scratch` in `page.activity.opens` gets `open.requested` (the page \
         with the latest focus among them, a visible one first, as for open files) and has five seconds to claim it \
         with `openFile.claim`, which answers `{\"kind\":\"scratch\",\"scratch\":{…}}` — the scratch as \
         `scratch.list` gives it. With no such page, or when the opening is not claimed in time (it is taken back \
         then, and a later claim is `not-found`), the companion starts the browser and profile an opening would \
         start, at `#/projects/scratches/<id>`. A page that did not name `scratch` is never given a scratch's \
         opening, not even by `openFile.pending`. `devtab scratch list` shows the scratches with their files.\n\n\
         **Told at once.** Every change of a scratch is sent to every connection that sees it as `scratch.changed` \
         (`project` null): `{\"id\",\"deleted\",\"version\",\"name\",\"language\"}`, the last three null when \
         `deleted`. It comes after the answer of the call that made the change (to the page that made it, too), and \
         for a scratch made from the terminal or the menu bar before its opening. A change made outside the page \
         — the file edited, put there or removed by hand, its record in `.meta/` edited — is seen by watching the \
         folder (the system's file events, never a poll): the companion lists the folder again and tells what \
         differs from what it told last; a change of folder (`devtab scratch dir`) tells what moved differently. \
         The same state is never told twice. Read the scratch again (`scratch.read`) when `version` is not the \
         one the page has; a rename keeps the version and changes `name` or `language`.\n\n",
    );
}

/// The section of `docs/api.md` about the page's diagnostics (`log.write`).
fn log_section(s: &mut String) {
    s.push_str("## Diagnostics from the page\n\n");
    s.push_str(
        "`log.write` hands records of the page's own log to the companion. It is off until the person turns it on \
         in a terminal (`devtab log browser on`, `[browser] accept` in `logging.toml`): while it is off the method is \
         not listed in `welcome.methods` and a call answers `unknown-method`, as for a companion without it. \
         `companion.state.log.browser` says `off` or the level taken; the page cannot change either. A page that \
         connected before the person turned it on sees it in `companion.state`, and in `welcome.methods` when it \
         connects again.\n\n\
         A batch holds 1 to 50 records and at most 32 KiB of JSON (`invalid-params` otherwise); `visit` groups one \
         tab's records. Each record is checked on its own: one not of the schema's shape (an unknown field, a \
         category or a field's name outside its pattern, more than 12 fields, a value that is not a text, a number, \
         a flag or null) is dropped and counted in `dropped`, the others are written. A `msg` or a field's text \
         above 200 characters is cut and the record marked `cut: true`; so is a record longer than the person's \
         `[browser] max_record` once written. A record below the level in `level` is dropped: the answer always \
         names the level in effect, so that the page sends nothing below it.\n\n\
         The companion writes the records to `logs/browser.log` only — never to its own log or to the journal — with \
         its own time (`ts`; the page's `t` is kept as `pageTs`), the connection's number `conn` (taken from the \
         connection, never from the record), `src: \"browser\"` and the target `browser`; the page's fields stay \
         inside `fields`. Values are cleaned as in the companion's own log: the home folder is written `~`, \
         credentials in addresses and values that look like tokens `***`, fields named like secrets `***`, a path in \
         `msg` `<path>`, a path in a field `p_<id>:<relative>` inside an added project and `<path>` elsewhere. \
         Control, bidirectional and invisible characters cannot forge a line: they are escaped.\n\n\
         Records are limited for the whole companion, not per connection: at most `[browser] records_per_minute` \
         (600 by default) for all pages together. A batch that finds no room answers `rate-limited` with \
         `data.retryAfterMs` and nothing written; one that finds room for part of it writes that part, drops the \
         rest and says when to send again in `retryAfterMs`. Below `limits.diskFloorBytes` of free space on the \
         volume of the companion's state nothing is written (`disk-low`). `browser.log` rotates by itself within its \
         own budget (`[browser] max_bytes`, 8 MiB by default), inside the budget of the logs folder, and never \
         pushes out the companion's own log. What was dropped is said once a minute in the companion's own log, \
         not record by record.\n\n",
    );
}

/// The section of `docs/api.md` about the terminal (`terminal.*`).
fn terminal_section(s: &mut String) {
    s.push_str("## Terminal\n\n");
    s.push_str(
        "The companion keeps terminal sessions of its own: a session of the page (`origin: page`) is the person's \
         shell in a pseudo-terminal of the companion, opened by `terminal.open`; a session of the person (`origin: \
         person`) is a program they started in a terminal of their own with `devtab run`, which the page may watch \
         and never type into. A session lives on when the page that opened it closes: a page attaches to it again. \
         The page never names a program, an argument, a variable or an absolute path, and no answer carries a path. \
         Session ids are `t_` and attachment ids `a_`, each followed by 10 base32 characters.\n\n\
         **Position.** One setting of the companion guards every method: the terminal's position, `off` (the \
         default), `watch` or `allow`. The person sets it with `devtab terminal off|watch|allow` or the menu bar, \
         the page with `terminal.setPosition`; each change is kept across restarts and journaled with who made it. \
         The companion knows no edition of the extension. Before any handler, a terminal method of scope \
         `terminal-watch`, `terminal-input` or `terminal-switch` needs a caller the system said is not sandboxed \
         (else `terminal-unsafe-peer`), and the first two the position: `watch` or `allow` for `terminal-watch`, \
         `allow` for `terminal-input` (else `terminal-not-allowed` with `data.position` and `data.needs`). \
         `terminal.state` is open to every caller; with the position `off` or a caller of unknown sandboxing it \
         lists no session. A move to `watch` turns typing off in every stream (an `input` frame); `off` ends the \
         page's sessions and every stream (`reason: position`).\n\n\
         | Method | `off` | `watch` | `allow` |\n|---|---|---|---|\n\
         | `terminal.state` | the position, no sessions | sessions of both origins | the same |\n\
         | `terminal.open` | `terminal-not-allowed` | `terminal-not-allowed` | yes |\n\
         | `terminal.attach` | `terminal-not-allowed` | yes, `input: false` | yes; `input: true` for the page's sessions |\n\
         | `terminal.ack` | `terminal-not-allowed` | yes | yes |\n\
         | `terminal.notify` | `terminal-not-allowed` | yes, in the companion's words | yes; the program's words \
         too (`text`) |\n\
         | `terminal.input`, `terminal.resize`, `terminal.end` | `terminal-not-allowed` | `terminal-not-allowed` | \
         yes, the page's sessions only (`session-read-only` for the person's) |\n\
         | `terminal.setPosition` | yes | yes | yes |\n\
         | `terminal.resolvePath`, `terminal.openPath`, `terminal.readImage` | `terminal-not-allowed` | \
         `terminal-not-allowed` | yes |\n\
         | `terminal.openAddress` | `terminal-not-allowed` | yes | yes |\n\n\
         **Output.** `terminal.attach` streams a `start` frame (the attachment's id, where its output starts, the \
         size, `input`, `lead`), then `output` frames of base64 bytes from `offset`, each at most \
         `limits.terminalFrameBytes` before base64; small pieces that come within a few milliseconds go as one frame. \
         The companion keeps the last `limits.terminalRingBytes` of a session's output: `from` older than that \
         starts at the oldest kept, with `truncated: true`; no `from`, the same without it; beyond the end, \
         `invalid-params`. An attachment is sent at most `limits.terminalCreditBytes` ahead of what it acknowledged \
         with `terminal.ack`; while every attachment's credit is used up, the companion stops reading the program, \
         which then waits on its own writes. An attachment that holds the program up for more than ten seconds is \
         told `lagging` and no longer waited for; output it missed is a `skip` frame (reset the screen, go on from \
         `to`). The stream ends with the result `{reason, code}`: `exited` (the program exited), `ended` (the \
         session was ended), `position` (the position became `off`), `dropped` (the companion dropped the exited \
         session); a `cancel` ends it with `cancelled`, and a closed connection the same. `code` is the exit code: \
         0 to 255 on macOS and Linux; on Windows the process's exit code as the system gives it, an unsigned 32-bit \
         number (`0xC000013A`, a console's Ctrl+C, is 3221225786).\n\n\
         **The cursor's position.** A program's request for the cursor's position (`CSI 6 n`; Windows's pseudo \
         console sends one first and shows nothing until it is answered) is answered by the page's terminal while an \
         attachment that can type is there: the request comes in `output` like any byte. While none is, the \
         companion answers it itself with the first row and column, as tmux does, and takes it out of the output: an \
         attachment that comes later never gets a request that was answered.\n\n\
         **Input and size.** `terminal.input` takes base64 of 1 to `limits.maxTerminalInputBytes` bytes; the \
         attachment that typed last leads the size: `terminal.resize` from another one answers `applied: false`. \
         Columns are 2 to `limits.maxTerminalColumns`, rows 1 to `limits.maxTerminalRows` (`invalid-params`). At \
         most `limits.maxTerminalSessions` sessions run at once and at most `limits.maxTerminalViewers` attachments \
         of one session (`too-many-sessions`). Every terminal method counts against `limits.terminalCallsPerSecond`, \
         apart from the reads.\n\n",
    );
    terminal_kept_told_and_opened(s);
    terminal_paths_with_spaces(s);
}

/// The part of the terminal's section of `docs/api.md` after its sessions and streams: sessions without a view, the
/// shell's marks, notifications, what is journaled, and the links and images in the output.
fn terminal_kept_told_and_opened(s: &mut String) {
    s.push_str(
        "**Sessions without a view.** A view is an open stream of `terminal.attach`. A running session of the page \
         with no view left is kept, to be attached to again: `withoutViewSinceMs` in `terminal.state` says since \
         when (the last view's end, not the last output), and `endsAtMs` when it ends by itself after `lostAfterMs` \
         (`15m`, `1h`, `8h`, `24h` — the default — `1w`, or null for never). It ends whether or not a program runs in \
         it, only once the companion was also awake five minutes since the last view left (after a sleep of the \
         machine the page reconnects first); the companion looks once a minute. A session of the person and a \
         session with a view never end so. The person sets `lostAfterMs` with `devtab terminal lost-after` or the \
         menu bar, the page with `terminal.setLostAfter` (scope `terminal-switch`: any position, like \
         `terminal.setPosition`); the last one wins. The sessions without a view count against \
         `limits.maxTerminalSessions`: `too-many-sessions` of `terminal.open` carries `data.withoutView`, how many \
         of the running sessions have no view, and nothing is ended to make room. A stream stays a view while its \
         page holds it; where the extension cannot tell a closed page by its stream, it sends `terminal.lease` \
         (scope `terminal-watch`) once a minute with the attachments of this connection that open pages hold: one \
         older than a minute that it leaves out is detached, and after a first lease, three minutes of the \
         companion's awake clock without one detach every attachment of the connection. `terminal.changed` is sent \
         also when a session's views go to none or from none and when `lostAfterMs` changes. A successful \
         `terminal.lease` leaves no line in the journal; `terminal.setLostAfter` and each end by the setting \
         (`terminal-lost-ended`) leave one.\n\n\
         **Shell marks.** `terminal.open` with `shellMarks: true` lets the companion mark the shell's prompts and \
         commands (OSC 133: `A` a prompt starts, `B` it ends, `C` a command starts, `D;<code>` it ended) — the only \
         way the page can tell that a command finished. The person's own files are never changed: the companion \
         writes scripts of its own into its state folder (`shell/`) and starts zsh with `ZDOTDIR` there, bash in \
         POSIX mode with `ENV` naming its script, fish with its folder first in `XDG_DATA_DIRS`, and PowerShell \
         with a command after the person's profile; each script gives the person's setting back and reads the \
         person's files as the shell would. The answer's `marks` says `on`, `off` (not asked, or the scripts could \
         not be written) or `unsupported` (sh, dash, ksh, tcsh, csh, cmd: no way without the person's files). The \
         person can add the same marks to their own start file instead: `devtab shell-integration \
         <bash|zsh|fish|pwsh>` prints them, and they do nothing outside DevTab.Dev's terminal.\n\n\
         **Notifications.** `terminal.notify` asks for a system notification about a session — a program waits \
         (`waiting`, with `need`), a command finished or failed (`seconds`, `code`), a program sent a message — \
         which the companion's menu bar program shows. Without `text` the companion words it itself, in English, \
         from `kind`, the numbers and the session's title (the name of the program in front, which the companion \
         knows itself): no word of the page or of the program. `text` is the program's own title and text, taken \
         only in `allow` (in `watch`: `terminal-not-allowed`), cleaned (control characters and marks of direction \
         out, every run of white space one space, the ends trimmed) and then at most \
         `limits.maxTerminalNoticeTitleChars` and `limits.maxTerminalNoticeBodyChars` characters, neither empty \
         (`invalid-params` with `text.title` or `text.body`). A connection may ask for \
         `limits.terminalNoticesPerMinute` in any minute, and one session's notifications are at least ten seconds \
         apart (`rate-limited`). The answer's `menuBar` is `running` when the menu bar program asked the companion \
         within the last ten seconds (it asks every three); `absent` otherwise, and then the notification is not \
         kept for later. A click on the notification lets the browser come in front, then the connection that \
         asked is sent `terminal.reveal` with the session and the notification's id; the companion remembers the \
         last 64 ids until it restarts. The journal's line says the session, `kind`, whether `text` came and \
         `menuBar` — never the title, the text, `need` or the numbers. The companion knows no edition: what offers \
         notifications is the extension's.\n\n\
         **Told and journaled.** `terminal.changed` goes to every connection when the position changes or a session \
         starts or ends. The journal records each opening, each end of a stream, each end of a session, each change \
         of the position and every refusal — never a byte of input or output, a title, a program or a path; a \
         successful `terminal.state`, `terminal.ack`, `terminal.input` or `terminal.resize` leaves no line. The pause \
         of writing does not touch the terminal.\n\n\
         **Links in the output.** The page finds paths and addresses in a session's output itself; at `allow` the \
         companion checks a path and opens what the person clicked — no more than the person's shell can, and never at \
         `watch`, where only an address opens (as a click on a link does in other terminals). The page sends the text \
         it read on the screen: 1 to `limits.maxTerminalPathChars` characters, no control character (`invalid-params` \
         with `field: text`), an absolute path, `~/…` (the home folder of the companion's sessions) or a path relative \
         to the folder of the session's program in front (the person's sessions have none: `no-directory`), then \
         perhaps a line and column, `:12`, `:12:5`, `(12)` or `(12,5)`, counted from 1. `terminal.resolvePath` answers \
         whether it is a file or a folder, the line and column, and the added project and path inside it (null outside \
         the projects and inside `.git`) — never an absolute path; it counts against \
         `limits.terminalResolvesPerSecond` on top of the terminal's own budget, and its answers leave no line in the \
         journal. `terminal.openPath` resolves the text again: `editor` makes an opening for a page of the \
         connection's extension (`openFile.claim` takes its token; no `open.requested`, no browser started) — a file \
         of an added project as that project's file at the line and column, another file as an open file of its own, \
         read-only, `via: terminal-page`, except a secret place or a file that runs by itself (`not-found`, the answer \
         of a missing file); `reveal` shows the path in the system's file manager (`reveal-unavailable`); `system` \
         hands a file to the system's default program for its type — the system decides what runs, the person chose it \
         in the page's settings — under the same two refusals, for a file of a project too (`.git` runs by itself), \
         and the file does not become an open file (`open-unavailable`). A folder is always shown as with `reveal`. \
         `terminal.openAddress`, at `watch` and `allow`, opens an `http` or `https` address with a host, 1 to \
         `limits.maxTerminalAddressChars` characters without a space or a control character (every other scheme: \
         `invalid-params` with `field: url`), in the system's default browser (`browser-unavailable`); the companion \
         never fetches it. The openings of both methods count together against `limits.opensPerTenSeconds`, apart from \
         a person's openings and the links' (`rate-limited`). A disk that does not answer (a mapped drive whose \
         server is gone), or not in time, or is still busy with an earlier question, is `rate-limited` too, for \
         `terminal.resolvePath`, `terminal.openPath` and `terminal.readImage` alike — never `not-found`, for it is not \
         known; nothing opens, then or later. The journal records each opening with what it did, \
         whether it was a file or a folder and whether it was in a project, and an address's scheme — never a path, an \
         address or a host.\n\n\
         **Images in the output.** At `allow` the page may also read the bytes of an image it opened from the \
         terminal, up to `limits.maxTerminalImageBytes`, read-only — no more than `cat` in its shell; never at \
         `watch`. An image is a file whose first 64 bytes are PNG, JPEG, GIF, WebP, AVIF, BMP or ICO — never told by \
         its name; an SVG is text and opens in the editor. `terminal.resolvePath` marks such a file `image: true`. \
         `editor` in `terminal.openPath` opens it as `{opened: image, image}` instead of a token, under the rules of \
         an editor opening (outside the projects never a secret place or a file that runs by itself: `not-found`), \
         counted with the other openings: HEIC and TIFF are `unsupported-image` with their `format`, a larger file \
         `too-large`. The companion keeps the last 64 images opened until it restarts, each for the extension of the \
         connection that opened it; the same file from the same extension keeps its id. `terminal.readImage` reads the \
         file again at every call, without following a symlink in its last name and under the same rules: its last \
         name, its type by its first bytes, its size, its time, the added project and path inside it (null outside \
         them) and its bytes in base64, split into `chunk` frames like any long answer. An id that is not there, \
         forgotten or another extension's is `not-found` (one answer for the three); a file gone or no longer a \
         regular file `not-found`, larger `too-large`, no longer an image the page shows `unsupported-image` (`format: \
         other` when neither HEIC nor TIFF). Its answers leave no line in the journal; opening an image is journaled \
         as `kind: image`.\n\n",
    );
}

/// The tables of methods, events and errors of `docs/api.md`.
fn reference_tables(s: &mut String) {
    s.push_str("## Methods\n\n| Method | Scope | What it does |\n|---|---|---|\n");
    for m in METHODS {
        let stream = if m.stream.is_some() { " Streams." } else { "" };
        let _ = writeln!(
            s,
            "| `{}` | {} | {}{stream} |",
            m.name,
            m.scope.words(),
            m.summary
        );
    }
    s.push_str(
        "\nA method not in this table is answered with `unknown-method`; `welcome.methods` lists the methods a \
         companion offers. Parameters and results: `contract/companion-api-v1/methods/<method>.schema.json`.\n\n",
    );
    s.push_str("## Events\n\n| Event | When |\n|---|---|\n");
    for e in EVENTS {
        let _ = writeln!(s, "| `{}` | {} |", e.name, e.summary);
    }
    s.push_str(
        "\n## Errors\n\n`command`, in every error that has it, is what the person can run in a terminal of this \
         computer instead, written for the system's shells: git as `git -C <folder> …`; on macOS and Linux a word \
         single-quoted when it needs it, on Windows double-quoted. It is null when a word cannot be written safely (on \
         Windows, a `\"` in a name): the page then shows no command. Inside double quotes cmd still expands `%VAR%` \
         and PowerShell `$name`; such names are rare, and only `\"` is refused.\n\n| Code | `data` | Sent by | Meaning |\n|---|---|---|---|\n",
    );
    for c in ErrorCode::ALL {
        let since = if c.since() == "write" {
            "later"
        } else {
            "this version"
        };
        let _ = writeln!(
            s,
            "| `{}` | `{}` | {since} | {} |",
            c.as_str(),
            c.data_fields(),
            c.description()
        );
    }
}

/// The paragraph of `docs/api.md` on `terminal.findPath` and `terminal.openPath`'s base, after the terminal's
/// section.
fn terminal_paths_with_spaces(s: &mut String) {
    s.push_str(
        "**Paths with spaces in the output.** At `allow` the page may ask where a path with spaces under the pointer \
         ends: `terminal.findPath` takes the text (as `terminal.resolvePath`'s), `hover` (a character of it that is not \
         white space), 1 to `limits.maxTerminalPathStarts` starts at or before `hover` (`root`, `quoted`, `line`, \
         `word`, `style`; a relative path from a `root` start is taken from the session's folder only, from any other \
         from the session's folder and then each base), 0 to `limits.maxTerminalPathBases` bases (as \
         `terminal.resolvePath`'s text; one that is not a folder finds nothing) and the views to try (`plain`, \
         `unescaped` for a shell's `\\ `, `percent` for a `file://` address); offsets count Unicode scalar values. The \
         companion walks the folders from each start, reading the names in a folder only where a space comes before the \
         next `/` and comparing them with the text in NFD, any white space equal to any other, without case where the \
         volume has none: at most `limits.terminalPathReaddirs` folders and `limits.terminalPathDirEntries` names in \
         each (a bigger folder, or one on a network or removable volume, is looked up by the text up to each end \
         instead, at most `limits.terminalPathStats` lookups), within `limits.terminalPathMs`. The first path there in \
         the order of views, then starts, then the session's folder and the bases, the longest of its start, comes back \
         as `start` and `end` in the text (its line suffix and trailing punctuation left out, escapes in it included), \
         `kind`, `image`, `line`, `column`, `place` as `terminal.resolvePath`'s, `base` (its place in `bases`, or null) \
         and `view` — never a name read in a folder, never an absolute path. Else `missing`, `no-directory` (relative \
         starts only and no folder to take them from) or `too-slow` (the time ran out, or the session's previous \
         question is still being answered, or the drive is busy: never queued). It counts one unit of the terminal's budget and one of \
         `limits.terminalResolvesPerSecond`, shared with `terminal.resolvePath`; an answer leaves no journal line, \
         `too-slow` one with counts only. To open what it found, the page sends `terminal.openPath` the found text \
         (with its suffix; escapes and `%XX` taken out) and `base` (the base it was found in): a relative text is \
         resolved from that base instead of the session's folder, and a text with a space that is not there as \
         written is looked for by the same walk, the whole text one path (a name with U+202F opens from a plain \
         space).\n\n",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_names_are_unique_and_dotted() {
        let mut names = method_names();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
        assert!(
            names
                .iter()
                .all(|m| m.contains('.') && m.chars().all(|c| c.is_ascii_alphabetic() || c == '.'))
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one table of every method
    fn only_the_file_git_and_history_writes_write_and_each_needs_a_writable_project() {
        // Stage 5 added the writes of files, stage 6 the git writes (commit, rollback, undo), stage 7 the restore
        // from history, open files their own two writes, stage 6a the push; trust is still not a method, and
        // purging the history is a request to the person.
        for m in METHODS {
            assert_eq!(
                m.scope == Scope::EditFile,
                FILE_WRITE_METHODS.contains(&m.name),
                "{}",
                m.name
            );
            if m.name.starts_with("openFile.") || m.name == "page.activity" {
                assert!(
                    matches!(m.scope, Scope::Companion | Scope::File | Scope::EditFile),
                    "{}",
                    m.name
                );
                continue;
            }
            // Scratches: the companion's own folder, no project; their writes are listed apart.
            if m.name.starts_with("scratch.") {
                assert_eq!(m.scope, Scope::Companion, "{}", m.name);
                let writes = ["write", "rename", "delete"]
                    .iter()
                    .any(|w| m.name.ends_with(w));
                assert_eq!(
                    writes,
                    SCRATCH_WRITE_METHODS.contains(&m.name),
                    "{}",
                    m.name
                );
                continue;
            }
            assert!(
                !matches!(m.scope, Scope::File | Scope::EditFile),
                "{}",
                m.name
            );
            let history_writes = m.name.starts_with("history.")
                && [
                    "restore", "put", "write", "save", "set", "delete", "purge", "label", "mark",
                ]
                .iter()
                .any(|w| m.name.to_ascii_lowercase().contains(w));
            if m.name == "history.requestPurge" {
                assert_eq!(m.scope, Scope::AnyProject);
            } else {
                assert_eq!(
                    history_writes,
                    HISTORY_WRITE_METHODS.contains(&m.name),
                    "{}",
                    m.name
                );
            }
            if HISTORY_WRITE_METHODS.contains(&m.name) {
                assert_eq!(m.scope, Scope::MineProject, "{}", m.name);
                continue;
            }
            // The branches' writes (D73) name what they do to a branch; they are git writes, not file writes.
            let writes = !m.name.starts_with("git.")
                && ["save", "create", "delete", "rename"]
                    .iter()
                    .any(|w| m.name.contains(w));
            assert_eq!(writes, WRITE_METHODS.contains(&m.name), "{}", m.name);
            let git_writes = [
                "commit", "rollback", "undo", "push", "fetch", "pull", "checkout", "branch",
            ]
            .iter()
            .any(|w| m.name.to_ascii_lowercase().contains(w));
            assert_eq!(
                git_writes,
                GIT_WRITE_METHODS.contains(&m.name),
                "{}",
                m.name
            );
            if writes || git_writes {
                assert_eq!(m.scope, Scope::MineProject, "{}", m.name);
            }
            for word in [
                "restore", "trust", "amend", "stage", "discard", "reset", "force", "merge",
                "rebase",
            ] {
                assert!(!m.name.contains(word), "{} looks like a write", m.name);
            }
        }
        assert_eq!(
            HISTORY_WRITE_METHODS,
            [
                "history.restore",
                "history.putMark",
                "history.renameMark",
                "history.deleteMark"
            ]
        );
        assert_eq!(FILE_WRITE_METHODS, ["openFile.save", "openFile.restore"]);
        assert!(METHODS.iter().any(|m| m.name == "history.restore"));
        assert_eq!(
            METHODS
                .iter()
                .filter(|m| WRITE_METHODS.contains(&m.name))
                .count(),
            WRITE_METHODS.len()
        );
        assert_eq!(
            METHODS
                .iter()
                .filter(|m| GIT_WRITE_METHODS.contains(&m.name))
                .count(),
            GIT_WRITE_METHODS.len()
        );
    }

    #[test]
    fn the_page_cannot_name_an_author_amend_sign_off_a_hooks_folder_or_where_a_push_goes() {
        // §4.1: what decides what runs is the supervisor's; the page sets only `runHooks` (§6.4), and for a push
        // nothing but what it saw — no address, refspec, force or tags (§6.9).
        for name in [
            "git.commit",
            "git.rollback",
            "git.undoCommit",
            "git.push",
            "git.fetch",
            "git.pull",
            "git.checkout",
            "git.createBranch",
            "git.renameBranch",
            "git.deleteBranch",
        ] {
            let m = METHODS.iter().find(|m| m.name == name).unwrap();
            let params = serde_json::to_value((m.params)()).unwrap();
            let mut names = Vec::new();
            properties(&params, &mut names);
            for word in [
                "author",
                "amend",
                "signoff",
                "signOff",
                "hooksPath",
                "env",
                "noVerify",
                "gpg",
                "force",
                "url",
                "refspec",
                "tags",
                "upstream",
                "target",
                "setUpstream",
            ] {
                assert!(
                    !names.iter().any(|n| n.eq_ignore_ascii_case(word)),
                    "{name} takes `{word}`"
                );
            }
        }
    }

    /// Every property name anywhere in a schema (definitions included).
    fn properties(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                if let Some(Value::Object(props)) = map.get("properties") {
                    out.extend(props.keys().cloned());
                }
                for child in map.values() {
                    properties(child, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| properties(i, out)),
            _ => {}
        }
    }

    #[test]
    fn no_method_creates_changes_or_removes_a_trusted_folder() {
        // The page reads trusted folders and never changes them (§3.7): the only method about them lists them and
        // takes nothing; no method's parameters can name a folder to trust, a mode or a name.
        let about_locations: Vec<&str> = METHODS
            .iter()
            .map(|m| m.name)
            .filter(|n| n.starts_with("location") || n.contains("trust"))
            .collect();
        assert_eq!(about_locations, ["locations.list"]);
        for m in METHODS {
            let params = serde_json::to_value((m.params)()).unwrap();
            let mut names = Vec::new();
            properties(&params, &mut names);
            for name in &names {
                let folded = name.to_ascii_lowercase();
                // A scratch's `name` is its label in the companion's own folder, not a folder's.
                if m.name.starts_with("scratch.") && name == "name" {
                    continue;
                }
                // The `name` of `symbols.find` is a declaration's name looked up in the index, not a folder's.
                if m.name == "symbols.find" && name == "name" {
                    continue;
                }
                // The `name` of a branch's methods is a branch's name, checked by git's rules for one (D73).
                if ["git.checkout", "git.createBranch", "git.deleteBranch"].contains(&m.name)
                    && name == "name"
                {
                    continue;
                }
                // The `name` of a label is the person's name of a moment of the history, kept by the companion.
                if ["history.putMark", "history.renameMark"].contains(&m.name) && name == "name" {
                    continue;
                }
                // The `renames` of the history's feeds is a flag: the history across the renames the page made,
                // which names no folder.
                if ["history.file", "history.project"].contains(&m.name) && name == "renames" {
                    continue;
                }
                // The `name` of `profile.setName` is the person's name of their browser profile, kept by the companion.
                if m.name == "profile.setName" && name == "name" {
                    continue;
                }
                // The `mode` of `git.checkout` is how changes in a switch's way are moved aside (`smart` or
                // `force`, D78), an enumeration that names no folder and no class.
                if m.name == "git.checkout" && name == "mode" {
                    continue;
                }
                for word in ["location", "trust", "mode", "name", "folder", "writable"] {
                    assert!(
                        !folded.contains(word),
                        "{} takes `{name}`: a parameter that could change trusted folders",
                        m.name
                    );
                }
            }
            if m.name == "locations.list" {
                assert!(names.is_empty(), "locations.list takes parameters");
            }
            if m.name == "project.requestAdd" {
                assert_eq!(names, ["path"], "project.requestAdd takes only a path");
            }
        }
    }

    #[test]
    fn the_page_never_names_an_open_file_by_its_path() {
        // F6: what the page may open is decided by the person (`devtab open`); the page names an open file only by
        // the id the companion gave, or a one-time token.
        for m in METHODS
            .iter()
            .filter(|m| m.name.starts_with("openFile.") || m.name == "page.activity")
        {
            let params = serde_json::to_value((m.params)()).unwrap();
            let mut names = Vec::new();
            properties(&params, &mut names);
            for name in &names {
                assert!(
                    [
                        "file",
                        "token",
                        "baseHash",
                        "text",
                        "point",
                        "currentHash",
                        "visible",
                        "focusedAt",
                        "opens"
                    ]
                    .contains(&name.as_str()),
                    "{} takes `{name}`",
                    m.name
                );
            }
        }
    }

    #[test]
    fn the_page_never_names_a_scratch_by_a_path() {
        // The page names a scratch only by the id the companion gave it; the companion builds every path.
        let scratch: Vec<&MethodInfo> = METHODS
            .iter()
            .filter(|m| m.name.starts_with("scratch."))
            .collect();
        assert_eq!(scratch.len(), 5);
        for m in scratch {
            let params = serde_json::to_value((m.params)()).unwrap();
            let mut names = Vec::new();
            properties(&params, &mut names);
            for name in &names {
                assert!(
                    ["id", "name", "language", "text", "baseVersion"].contains(&name.as_str()),
                    "{} takes `{name}`",
                    m.name
                );
            }
        }
        assert_eq!(
            SCRATCH_WRITE_METHODS,
            ["scratch.write", "scratch.rename", "scratch.delete"]
        );
    }

    /// Every `summary` and `description` anywhere in a JSON value, with where it is.
    fn texts(v: &Value, at: &str, out: &mut Vec<(String, String)>) {
        match v {
            Value::Object(map) => {
                for (k, child) in map {
                    let here = format!("{at}/{k}");
                    match (k.as_str(), child) {
                        ("summary" | "description", Value::String(s)) => {
                            out.push((here, s.clone()));
                        }
                        _ => texts(child, &here, out),
                    }
                }
            }
            Value::Array(items) => {
                for (i, child) in items.iter().enumerate() {
                    texts(child, &format!("{at}/{i}"), out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn no_summary_or_description_holds_a_run_of_spaces_or_an_indented_line() {
        // A Rust string continued on the next line without `\` keeps the next line's indent; it reached the
        // contract once (the summaries of the git writes).
        let mut all = Vec::new();
        for (file, body) in contract_files() {
            let value: Value = serde_json::from_str(&body).unwrap();
            texts(&value, &file, &mut all);
        }
        all.extend(
            METHODS
                .iter()
                .map(|m| (m.name.to_owned(), m.summary.to_owned())),
        );
        all.extend(
            EVENTS
                .iter()
                .map(|e| (e.name.to_owned(), e.summary.to_owned())),
        );
        all.extend(
            ErrorCode::ALL
                .iter()
                .map(|c| (c.as_str().to_owned(), c.description().to_owned())),
        );
        assert!(all.len() > 100, "{}", all.len());
        let bad: Vec<String> = all
            .iter()
            .filter(|(_, s)| {
                s.contains("  ")
                    || s.contains("\n ")
                    || s.contains('\t')
                    || s.starts_with(char::is_whitespace)
                    || s.ends_with(char::is_whitespace)
            })
            .map(|(at, s)| format!("{at}: {s:?}"))
            .collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// The limits a text names: `limits.<name>` anywhere, and the rows of the table under `## Limits`.
    fn named_limits(text: &str, out: &mut std::collections::BTreeSet<String>) {
        for (i, _) in text.match_indices("limits.") {
            let name: String = text[i + "limits.".len()..]
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            if name.starts_with(|c: char| c.is_ascii_lowercase()) {
                out.insert(name);
            }
        }
        if let Some((_, rest)) = text.split_once("## Limits\n") {
            let table = rest.split("\n## ").next().unwrap_or_default();
            for row in table.lines().filter(|l| l.starts_with("| `")) {
                if let Some(name) = row.split('`').nth(1) {
                    out.insert(name.to_owned());
                }
            }
        }
    }

    #[test]
    fn every_limit_the_documentation_names_is_in_welcome_limits() {
        let mut named = std::collections::BTreeSet::new();
        named_limits(&api_markdown(), &mut named);
        for body in contract_files().values() {
            named_limits(body, &mut named);
        }
        // The hand-written documents too (the guide, the security notes).
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        let mut folders = vec![docs];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "md") {
                    named_limits(&std::fs::read_to_string(&path).unwrap(), &mut named);
                }
            }
        }
        let table = serde_json::to_value(Limits::default()).unwrap();
        assert_eq!(named.len(), table.as_object().unwrap().len(), "{named:?}");
        let announced = serde_json::to_value(Limits::default().announced()).unwrap();
        let envelope: Value =
            serde_json::from_str(&contract_files()["envelope.schema.json"]).unwrap();
        let required = &envelope["server"]["$defs"]["AnnouncedLimits"]["required"];
        for name in &named {
            assert!(
                announced.get(name).is_some(),
                "{name} is documented but not in welcome.limits"
            );
            assert!(
                required
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r == name.as_str()),
                "{name} is documented but not required in the welcome schema: {required}"
            );
        }
    }

    #[test]
    fn the_contract_has_a_schema_per_method() {
        let files = contract_files();
        for m in METHODS {
            assert!(files.contains_key(&format!("methods/{}.schema.json", m.name)));
        }
        assert!(files.contains_key("errors.json"));
    }
}
