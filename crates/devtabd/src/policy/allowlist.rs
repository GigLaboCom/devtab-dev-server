//! The allowlist as data (§4.10, §5.1): each method of the browser's API, who may call it, its handler, and the
//! only server commands it may send. A method that is not here does not exist for the browser (`unknown-method`);
//! a handler that tries a command outside its row gets `internal` and a line in the debug log.

use crate::api::{
    Call, classes, completion, events, files, files_write, git_branch, git_graph, git_history,
    git_push, git_read, git_remote, git_write, history, history_marks, log, open_files, profiles,
    projects, scratch, search, symbols, terminal, tree, update,
};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::schema::Scope;
use serde_json::Value;

pub type Handler = fn(&Call, Value) -> Result<Value, ErrorBody>;

pub struct MethodRule {
    pub name: &'static str,
    pub scope: Scope,
    /// Runs on its own thread and may send `stream` frames.
    pub streams: bool,
    /// Runs on its own thread without streaming: it may wait for the person, for a long read of the server, or for a
    /// slow disk, and `cancel` must reach it or the page's other calls must not wait for it.
    pub waits: bool,
    /// The server commands this method may send, in the project's window (the supervisor's own opening and
    /// closing of a project it adds or removes included).
    pub commands: &'static [&'static str],
    pub handler: Handler,
}

const fn row(
    name: &'static str,
    scope: Scope,
    commands: &'static [&'static str],
    handler: Handler,
) -> MethodRule {
    MethodRule {
        name,
        scope,
        streams: false,
        waits: false,
        commands,
        handler,
    }
}

/// A method that may wait for the person's confirmation, for a long read of the server that `cancel` stops, or for a
/// slow disk.
const fn waiting(
    name: &'static str,
    scope: Scope,
    commands: &'static [&'static str],
    handler: Handler,
) -> MethodRule {
    MethodRule {
        name,
        scope,
        streams: false,
        waits: true,
        commands,
        handler,
    }
}

/// Every method of this companion. They read, change what the supervisor knows about projects (adding, removing,
/// classes), write files in a writable project (scope `MineProject`, through `policy::write`), or commit, roll back
/// and undo a commit there with the companion's own git, and push from there (scope `MineProject`; the server gets
/// only reads, and `git.rollback` the document writes of `file.save`), or restore a file from its history there (scope
/// `MineProject`, through `policy::write`, the document writes of `file.save` and `file.create`); none creates,
/// changes or removes a trusted folder. A person's labels in a project's history are put, renamed and deleted in a
/// writable project only, and ask the server nothing (`history_marks`). Purging a project's history is a request to the person
/// (`history.requestPurge`). The page may pause writing (`companion.pause`), never resume it. No method may send
/// `fs_delete`: it is not in the server enum.
pub const METHODS: &[MethodRule] = &[
    row(
        "companion.state",
        Scope::Companion,
        &[],
        projects::companion_state,
    ),
    // Pausing only takes rights away: the page may do it; only `devtab resume` in a terminal undoes it.
    row(
        "companion.pause",
        Scope::Companion,
        &[],
        projects::companion_pause,
    ),
    // The page's diagnostics: only while the person accepts them (`Supervisor::offers`), to `logs/browser.log` only;
    // the server is never asked anything.
    row(log::METHOD, Scope::Companion, &[], log::write),
    row(
        "projects.list",
        Scope::Companion,
        &["vcs_branch_info"],
        projects::projects_list,
    ),
    row(
        "project.state",
        Scope::AnyProject,
        &["vcs_branch_info"],
        projects::project_state,
    ),
    row(
        "events.subscribe",
        Scope::AnyProject,
        &[],
        events::subscribe,
    ),
    row(
        "events.unsubscribe",
        Scope::AnyProject,
        &[],
        events::unsubscribe,
    ),
    row("tree.list", Scope::AnyProject, &["fs_read_dir"], tree::list),
    row(
        "file.read",
        Scope::AnyProject,
        &["fs_probe", "doc_open", "doc_set_encoding", "doc_close"],
        files::read,
    ),
    row(
        "files.find",
        Scope::AnyProject,
        &["find_files", "fs_read_dir"],
        files::find,
    ),
    // Completion (D66): names from the server's index and the entries of a folder, both reads, in any project.
    row(
        "completion.names",
        Scope::AnyProject,
        &["index_status", "find_symbols"],
        completion::names,
    ),
    row(
        "completion.paths",
        Scope::AnyProject,
        &["fs_read_dir"],
        completion::paths,
    ),
    // Navigation by name (D64): the server's index and a file's outline from its syntax, all reads, in any project;
    // the outline's document is opened and closed as `file.read` opens it.
    row(
        "symbols.find",
        Scope::AnyProject,
        &["index_status", "find_symbols"],
        symbols::find,
    ),
    row(
        "symbols.outline",
        Scope::AnyProject,
        &[
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
            "doc_outline",
        ],
        symbols::outline,
    ),
    row(
        "symbols.status",
        Scope::AnyProject,
        &["index_status"],
        symbols::status,
    ),
    MethodRule {
        name: "search.start",
        scope: Scope::AnyProject,
        streams: true,
        waits: false,
        commands: &["search_start", "cancel_request", "fs_read_dir"],
        handler: search::start,
    },
    row(
        "git.status",
        Scope::AnyProject,
        &[
            "vcs_status",
            "vcs_branch_info",
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
        ],
        git_read::status,
    ),
    row(
        "git.identity",
        Scope::AnyProject,
        &["vcs_config_get"],
        git_read::identity,
    ),
    row(
        "diff.sides",
        Scope::AnyProject,
        &[
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
            "vcs_file_at",
            "vcs_revision_children",
            "vcs_diff_hunks",
            "vcs_status",
            "history_list",
            "history_content",
        ],
        git_read::sides,
    ),
    row(
        "git.hunks",
        Scope::AnyProject,
        &[
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
            "vcs_file_at",
            "vcs_line_hunks",
            "vcs_status",
        ],
        git_read::hunks,
    ),
    // The git history (D71): reads of the server's restricted git only, in any project; the companion runs no git of
    // its own. The repository is the one `vcs_roots` names for the project's root; a log and a block's history run on
    // their own thread, where `cancel` reaches them and the server's request.
    row(
        "git.refs",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_branch_info",
            "vcs_branches",
            "vcs_log_refs",
        ],
        git_history::refs,
    ),
    waiting(
        "git.log",
        Scope::AnyProject,
        &["vcs_roots", "vcs_log", "vcs_config_get", "cancel_request"],
        git_history::log,
    ),
    row(
        "git.show",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_log",
            "vcs_commit_files",
            "vcs_diff_numstat",
            "vcs_config_get",
        ],
        git_history::show,
    ),
    row(
        "git.changes",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_log",
            "vcs_merge_base",
            "vcs_diff_revisions",
            "vcs_diff_with_worktree",
            "vcs_diff_numstat",
            "vcs_commit_files",
        ],
        git_history::changes,
    ),
    row(
        "git.diff",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_log",
            "vcs_merge_base",
            "vcs_revision_children",
            "vcs_file_at",
            "vcs_diff_hunks",
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
        ],
        git_history::diff,
    ),
    row(
        "git.fileAt",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_log",
            "vcs_revision_children",
            "vcs_file_at",
        ],
        git_history::file_at,
    ),
    row(
        "git.blame",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_log",
            "vcs_revision_children",
            "vcs_file_at",
            "vcs_blame",
            "vcs_config_get",
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
        ],
        git_history::blame,
    ),
    waiting(
        "git.blockHistory",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_block_history",
            "cancel_request",
            "vcs_config_get",
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
        ],
        git_history::block_history,
    ),
    // The git graph: a snapshot of the history's structure the supervisor keeps (crates/devtabd/src/graph/), read
    // through the server's vcs_log like the log; windows of rows with their neighbourhood; nothing written, any
    // project.
    waiting(
        "git.graph.open",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_branch_info",
            "vcs_branches",
            "vcs_log_refs",
            "vcs_log",
            "vcs_config_get",
            "cancel_request",
        ],
        git_graph::open,
    ),
    row(
        "git.graph.rows",
        Scope::AnyProject,
        &[
            "vcs_roots",
            "vcs_branch_info",
            "vcs_branches",
            "vcs_log_refs",
            "vcs_log",
        ],
        git_graph::rows,
    ),
    row("git.graph.find", Scope::AnyProject, &[], git_graph::find),
    row(
        "git.graph.containing",
        Scope::AnyProject,
        &[],
        git_graph::containing,
    ),
    row(
        "git.graph.compare",
        Scope::AnyProject,
        &[],
        git_graph::compare,
    ),
    row(
        "history.file",
        Scope::AnyProject,
        &["history_list", "vcs_log", "vcs_revision_children"],
        history::file,
    ),
    row(
        "history.project",
        Scope::AnyProject,
        &["history_list_dir"],
        history::project,
    ),
    // One group of the companion's copies: its store only, the server is not asked.
    row("history.group", Scope::AnyProject, &[], history::group),
    row(
        "history.content",
        Scope::AnyProject,
        &[
            "history_list",
            "history_content",
            "vcs_revision_children",
            "vcs_file_at",
        ],
        history::content,
    ),
    row(
        "history.restore",
        Scope::MineProject,
        &[
            "history_list",
            "history_content",
            "vcs_revision_children",
            "vcs_file_at",
            "fs_probe",
            "fs_create_file",
            "doc_open",
            "doc_set_encoding",
            "doc_edit",
            "doc_save",
            "doc_set_line_ending",
            "doc_close",
        ],
        history::restore,
    ),
    // A person's labels in the history: the companion keeps them, the server is not asked; a writable project only.
    row(
        "history.putMark",
        Scope::MineProject,
        &[],
        history_marks::put_mark,
    ),
    row(
        "history.renameMark",
        Scope::MineProject,
        &[],
        history_marks::rename_mark,
    ),
    row(
        "history.deleteMark",
        Scope::MineProject,
        &[],
        history_marks::delete_mark,
    ),
    waiting(
        "history.requestPurge",
        Scope::AnyProject,
        &["close_project", "open_project"],
        history::request_purge,
    ),
    row(
        "locations.list",
        Scope::Companion,
        &[],
        classes::locations_list,
    ),
    waiting(
        "project.requestAdd",
        Scope::Companion,
        &["open_project"],
        classes::request_add,
    ),
    // The folder is the person's, chosen in the system's window: the page names none (`crate::folder_window`).
    row(
        "project.chooseFolder",
        Scope::Companion,
        &["open_project"],
        classes::choose_folder,
    ),
    waiting(
        "project.requestMine",
        Scope::AnyProject,
        &[],
        classes::request_mine,
    ),
    row(
        "project.setView",
        Scope::MineProject,
        &[],
        classes::set_view,
    ),
    row(
        "project.remove",
        Scope::AnyProject,
        &["close_project"],
        classes::remove,
    ),
    // Browser profiles: which projects and scratches the page's profile holds (`profiles.json`); a class, a permission
    // or a file is never changed here, and the server is never asked. A project is added only by the id of one the person added.
    row("profiles.list", Scope::Companion, &[], profiles::list),
    row("profile.choose", Scope::Companion, &[], profiles::choose),
    row("profile.setName", Scope::Companion, &[], profiles::set_name),
    row(
        "profile.setBrowser",
        Scope::Companion,
        &[],
        profiles::set_browser,
    ),
    row(
        "profile.addProject",
        Scope::Companion,
        &[],
        profiles::add_project,
    ),
    waiting(
        "env.requestCapture",
        Scope::Companion,
        &[],
        classes::env_request_capture,
    ),
    row(
        "file.save",
        Scope::MineProject,
        &[
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_edit",
            "doc_save",
            "doc_set_line_ending",
            "doc_close",
        ],
        files_write::save,
    ),
    row(
        "file.create",
        Scope::MineProject,
        &[
            "fs_create_file",
            "doc_open",
            "doc_set_encoding",
            "doc_edit",
            "doc_save",
            "doc_set_line_ending",
            "doc_close",
        ],
        files_write::create,
    ),
    row(
        "folder.create",
        Scope::MineProject,
        &["fs_create_dir"],
        files_write::create_folder,
    ),
    row(
        "file.rename",
        Scope::MineProject,
        &["fs_rename"],
        files_write::rename,
    ),
    row(
        "file.delete",
        Scope::MineProject,
        &["fs_probe", "doc_open", "doc_set_encoding", "doc_close"],
        files_write::delete,
    ),
    MethodRule {
        name: "git.commit",
        scope: Scope::MineProject,
        streams: true,
        waits: false,
        commands: &[
            "vcs_status",
            "vcs_line_hunks",
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_close",
        ],
        handler: git_write::commit,
    },
    row(
        "git.rollback",
        Scope::MineProject,
        &[
            "fs_probe",
            "doc_open",
            "doc_set_encoding",
            "doc_edit",
            "doc_save",
            "doc_close",
            "vcs_file_at",
        ],
        git_write::rollback,
    ),
    row(
        "git.undoCommit",
        Scope::MineProject,
        &[],
        git_write::undo_commit,
    ),
    row("git.messages", Scope::AnyProject, &[], git_write::messages),
    // Push (§6.9): the companion's own git only — the guarded one for what would go, the person's whole
    // configuration for the push itself; the server is never asked anything.
    row("git.outgoing", Scope::MineProject, &[], git_push::outgoing),
    MethodRule {
        name: "git.push",
        scope: Scope::MineProject,
        streams: true,
        waits: false,
        commands: &[],
        handler: git_push::push,
    },
    // New commits of the upstream (D65): the companion's own git only — guarded, with the person's credentials for
    // the fetch, which goes only where a push may; the pull is a fast-forward to what was fetched, without network.
    // The server is never asked anything.
    waiting("git.fetch", Scope::MineProject, &[], git_remote::fetch),
    row("git.pull", Scope::MineProject, &[], git_remote::pull),
    // Branches (D73): the companion's own guarded git only — switching, making, renaming and deleting local
    // branches; nothing goes to a remote. The server is never asked anything.
    row(
        "git.checkout",
        Scope::MineProject,
        &[],
        git_branch::checkout,
    ),
    row(
        "git.createBranch",
        Scope::MineProject,
        &[],
        git_branch::create_branch,
    ),
    row(
        "git.renameBranch",
        Scope::MineProject,
        &[],
        git_branch::rename_branch,
    ),
    row(
        "git.deleteBranch",
        Scope::MineProject,
        &[],
        git_branch::delete_branch,
    ),
    // Open files: the supervisor reads and writes the one file itself; the server is never asked anything.
    row(
        "page.activity",
        Scope::Companion,
        &[],
        open_files::page_activity,
    ),
    row(
        open_files::BRING_FORWARD,
        Scope::Companion,
        &[],
        open_files::bring_forward,
    ),
    row(
        "openFile.pending",
        Scope::Companion,
        &[],
        open_files::pending,
    ),
    row("openFile.claim", Scope::Companion, &[], open_files::claim),
    row("openFile.list", Scope::Companion, &[], open_files::list),
    row("openFile.read", Scope::File, &[], open_files::read),
    row("openFile.save", Scope::EditFile, &[], open_files::save),
    row("openFile.history", Scope::File, &[], open_files::history),
    row(
        "openFile.historyContent",
        Scope::File,
        &[],
        open_files::history_content,
    ),
    row(
        "openFile.restore",
        Scope::EditFile,
        &[],
        open_files::restore,
    ),
    row("openFile.forget", Scope::File, &[], open_files::forget),
    // Scratches on disk: the supervisor reads and writes only its own folder of scratches, by the ids it gave; the
    // server is never asked anything.
    row("scratch.list", Scope::Companion, &[], scratch::list),
    row("scratch.read", Scope::Companion, &[], scratch::read),
    row("scratch.write", Scope::Companion, &[], scratch::write),
    row("scratch.rename", Scope::Companion, &[], scratch::rename),
    row("scratch.delete", Scope::Companion, &[], scratch::delete),
    // The terminal (D79): the companion's own sessions (crates/devtabd/src/terminal/), never a server command; what a
    // call may do is the terminal's position (`TerminalWatch`, `TerminalInput`) and a peer the system said is not
    // sandboxed, checked by the dispatcher before the handler. The page may set the position itself (D81); which
    // interface offers that is the extension's business — the companion knows no edition.
    // The companion's update (spec §5.4): its state, a check now, the restart into the version already ready. None
    // changes the mode, the channel or the source; the server is never asked anything.
    row("update.status", Scope::Companion, &[], update::status),
    waiting("update.check", Scope::Companion, &[], update::check),
    waiting("update.restart", Scope::Companion, &[], update::restart),
    row("terminal.state", Scope::Companion, &[], terminal::state),
    row(
        "terminal.setPosition",
        Scope::TerminalSwitch,
        &[],
        terminal::set_position,
    ),
    row("terminal.open", Scope::TerminalInput, &[], terminal::open),
    // As `git.push`: a stream of its own, where `cancel` reaches it.
    MethodRule {
        name: "terminal.attach",
        scope: Scope::TerminalWatch,
        streams: true,
        waits: false,
        commands: &[],
        handler: terminal::attach,
    },
    row("terminal.ack", Scope::TerminalWatch, &[], terminal::ack),
    // The leases of the page's background part: they only take this connection's own attachments away.
    row("terminal.lease", Scope::TerminalWatch, &[], terminal::lease),
    // The setting of sessions without a view, in any position, as the position itself (D80, D81).
    row(
        "terminal.setLostAfter",
        Scope::TerminalSwitch,
        &[],
        terminal::set_lost_after,
    ),
    row("terminal.input", Scope::TerminalInput, &[], terminal::input),
    row(
        "terminal.resize",
        Scope::TerminalInput,
        &[],
        terminal::resize,
    ),
    row(
        "terminal.notify",
        Scope::TerminalWatch,
        &[],
        terminal::notify,
    ),
    row("terminal.end", Scope::TerminalInput, &[], terminal::end),
    row(
        "terminal.resolvePath",
        Scope::TerminalInput,
        &[],
        terminal::resolve_path,
    ),
    // The page's question where a path with spaces under the pointer ends: the companion reads the names in
    // folders to answer it, never tells one.
    row(
        "terminal.findPath",
        Scope::TerminalInput,
        &[],
        terminal::find_path,
    ),
    // Off the connection's thread: a click may wait for a slow disk, the page's other calls not for it.
    waiting(
        "terminal.openPath",
        Scope::TerminalInput,
        &[],
        terminal::open_path,
    ),
    // An address opens on a click at `watch` too, as in other terminals: the browser shows it, nothing runs.
    row(
        "terminal.openAddress",
        Scope::TerminalWatch,
        &[],
        terminal::open_address,
    ),
    waiting(
        "terminal.readImage",
        Scope::TerminalInput,
        &[],
        terminal::read_image,
    ),
];

/// The methods that write — project files, the companion's own git, a restore from history, open files, scratches. While
/// writing is paused (`devtab pause`, `companion.pause`) each answers `paused` after its project or open file is
/// found and before anything else (`api::call`). Every method that sends a server write, needs a writable project
/// (but `project.setView`, which only takes rights away, and `git.outgoing`, which only reads), an open file in mode `edit`, or writes a scratch is here (tested below).
pub const PAUSED_WRITES: &[&str] = &[
    "file.save",
    "file.create",
    "folder.create",
    "file.rename",
    "file.delete",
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
    "history.restore",
    "history.putMark",
    "history.renameMark",
    "history.deleteMark",
    "openFile.save",
    "openFile.restore",
    "scratch.write",
    "scratch.rename",
    "scratch.delete",
];

/// The methods counted against `limits.completionsPerSecond` instead of `readsPerSecond` (the editor asks them while
/// the person types).
pub const COMPLETIONS: &[&str] = &["completion.names", "completion.paths"];

/// Whether a method takes its token from the completions' budget.
pub fn completion(name: &str) -> bool {
    COMPLETIONS.contains(&name)
}

/// The methods counted against `limits.terminalCallsPerSecond` instead of `readsPerSecond`: acknowledgements and
/// typing come hundreds a second and never eat the reads of projects.
pub const TERMINAL: &[&str] = &[
    "terminal.state",
    "terminal.setPosition",
    "terminal.open",
    "terminal.attach",
    "terminal.ack",
    "terminal.lease",
    "terminal.setLostAfter",
    "terminal.input",
    "terminal.resize",
    "terminal.notify",
    "terminal.end",
    "terminal.resolvePath",
    "terminal.findPath",
    "terminal.openPath",
    "terminal.openAddress",
    "terminal.readImage",
];

/// Whether a method takes its token from the terminal's budget.
pub fn terminal_budget(name: &str) -> bool {
    TERMINAL.contains(&name)
}

/// The methods counted against `limits.terminalResolvesPerSecond` as well, on top of the terminal's budget: the
/// page asks whether a path is there (or where one with spaces ends) while the pointer rests on it with the
/// modifier held. One unit each per call.
pub const RESOLVES: &[&str] = &["terminal.resolvePath", "terminal.findPath"];

/// Whether a method takes a token of the resolves' budget too.
pub fn resolve_budget(name: &str) -> bool {
    RESOLVES.contains(&name)
}

/// The methods the journal of actions never records, whatever the outcome: the page's diagnostics, which would
/// otherwise let a page fill the audit with its own lines.
pub const UNJOURNALED: &[&str] = &["log.write"];

/// Whether a call of this method leaves no line in the journal.
pub fn unjournaled(name: &str) -> bool {
    UNJOURNALED.contains(&name)
}

/// Whether a method is about scratches: its `id` names one.
pub fn of_scratches(name: &str) -> bool {
    name.starts_with("scratch.")
}

/// Whether a method is about what a browser profile holds — its projects, scratches and terminal sessions — or about
/// the profile itself: refused until the page's profile is chosen, and for what another profile holds
/// (`api::profiles::refused`). The rest is the companion's own (its state, its update, the trusted folders' names), an
/// open file, which belongs to no profile, or how a profile is chosen.
pub fn of_a_profile(rule: &MethodRule) -> bool {
    match rule.scope {
        Scope::AnyProject
        | Scope::MineProject
        | Scope::TerminalWatch
        | Scope::TerminalInput
        | Scope::TerminalSwitch => true,
        Scope::File | Scope::EditFile => false,
        Scope::Companion => {
            of_scratches(rule.name)
                || rule.name.starts_with("terminal.")
                || [
                    "projects.list",
                    "project.requestAdd",
                    "project.chooseFolder",
                    "profile.setName",
                    "profile.addProject",
                ]
                .contains(&rule.name)
        }
    }
}

/// Whether a method is refused while writing is paused.
pub fn paused_write(name: &str) -> bool {
    PAUSED_WRITES.contains(&name)
}

/// Exact lookup: a method name is matched byte for byte.
pub fn rule(name: &str) -> Option<&'static MethodRule> {
    METHODS.iter().find(|m| m.name == name)
}

pub fn method_names() -> Vec<String> {
    METHODS.iter().map(|m| m.name.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_server_client::Command;

    #[test]
    fn the_update_asks_the_server_nothing_and_needs_no_project() {
        for name in ["update.status", "update.check", "update.restart"] {
            let rule = rule(name).unwrap();
            assert_eq!(rule.scope, Scope::Companion, "{name}");
            assert!(rule.commands.is_empty(), "{name}");
            assert!(
                !devtab_companion_api::schema::WRITE_METHODS.contains(&name),
                "{name}"
            );
        }
        // The check and the restart may wait (the sources, the helper): on a thread of their own.
        assert!(rule("update.check").unwrap().waits && rule("update.restart").unwrap().waits);
    }

    #[test]
    fn the_allowlist_matches_the_contract() {
        let contract = devtab_companion_api::schema::METHODS;
        assert_eq!(
            method_names(),
            contract
                .iter()
                .map(|m| m.name.to_owned())
                .collect::<Vec<_>>()
        );
        for (rule, info) in METHODS.iter().zip(contract) {
            assert_eq!(rule.scope, info.scope, "{}", rule.name);
            assert_eq!(rule.streams, info.stream.is_some(), "{}", rule.name);
        }
    }

    #[test]
    fn only_the_file_writes_rollback_and_restore_send_commands_that_write() {
        // Stage 6: `git.rollback` writes HEAD's text the way `file.save` does; commit and undo send no write.
        // Stage 7: `history.restore` writes a point's text the way `file.save` (and `file.create`) do.
        for rule in METHODS {
            let writes: Vec<&&str> = rule
                .commands
                .iter()
                .filter(|c| Command::WRITES.contains(c))
                .collect();
            if !writes.is_empty() {
                assert_eq!(rule.scope, Scope::MineProject, "{}", rule.name);
                assert!(
                    devtab_companion_api::schema::WRITE_METHODS.contains(&rule.name)
                        || rule.name == "git.rollback"
                        || rule.name == "history.restore",
                    "{}",
                    rule.name
                );
            }
        }
        let restore = rule("history.restore").unwrap();
        assert!(
            restore
                .commands
                .iter()
                .filter(|c| Command::WRITES.contains(c))
                .all(|c| [
                    "fs_create_file",
                    "doc_edit",
                    "doc_save",
                    "doc_set_line_ending"
                ]
                .contains(c))
        );
        for name in [
            "git.commit",
            "git.undoCommit",
            "git.outgoing",
            "git.push",
            "git.fetch",
            "git.pull",
            "git.checkout",
            "git.createBranch",
            "git.renameBranch",
            "git.deleteBranch",
            "git.messages",
            "history.file",
            "history.project",
            "history.group",
            "history.content",
            "history.requestPurge",
        ] {
            let r = rule(name).unwrap();
            assert!(
                r.commands.iter().all(|c| !Command::WRITES.contains(c)),
                "{name}"
            );
        }
    }

    #[test]
    fn every_method_that_writes_stops_while_paused_and_nothing_else_does() {
        for rule in METHODS {
            let writes = rule.commands.iter().any(|c| Command::WRITES.contains(c))
                || (rule.scope == Scope::MineProject
                    && rule.name != "project.setView"
                    && rule.name != "git.outgoing")
                || rule.scope == Scope::EditFile
                || devtab_companion_api::schema::SCRATCH_WRITE_METHODS.contains(&rule.name);
            assert_eq!(writes, paused_write(rule.name), "{}", rule.name);
        }
        for name in PAUSED_WRITES {
            assert!(rule(name).is_some(), "{name} is not a method");
        }
        // Reads, requests to the person and what only takes rights away go on while paused.
        for name in [
            "companion.state",
            "companion.pause",
            "git.outgoing",
            "project.setView",
            "project.remove",
            "project.requestAdd",
            "project.chooseFolder",
            "project.requestMine",
            "history.requestPurge",
            "openFile.forget",
        ] {
            assert!(!paused_write(name), "{name}");
        }
    }

    #[test]
    fn a_push_a_fetch_and_a_pull_ask_the_server_nothing_and_need_a_writable_project() {
        for name in ["git.outgoing", "git.push", "git.fetch", "git.pull"] {
            let r = rule(name).unwrap();
            assert!(r.commands.is_empty(), "{name}");
            assert_eq!(r.scope, Scope::MineProject, "{name}");
        }
        assert!(rule("git.push").unwrap().streams);
        // A fetch waits for the network on its own thread, where `cancel` reaches it; a pull is local.
        let fetch = rule("git.fetch").unwrap();
        assert!(fetch.waits && !fetch.streams);
        let pull = rule("git.pull").unwrap();
        assert!(!pull.waits && !pull.streams);
    }

    #[test]
    fn labels_ask_the_server_nothing_and_need_a_writable_project() {
        for name in [
            "history.putMark",
            "history.renameMark",
            "history.deleteMark",
        ] {
            let r = rule(name).unwrap();
            assert!(r.commands.is_empty(), "{name}");
            assert_eq!(r.scope, Scope::MineProject, "{name}");
            assert!(!r.waits && !r.streams, "{name}");
            assert!(paused_write(name), "{name}");
            assert!(!unjournaled(name), "{name}");
        }
    }

    #[test]
    fn a_group_of_copies_is_read_in_any_project_without_the_server() {
        let r = rule("history.group").unwrap();
        assert!(r.commands.is_empty());
        assert_eq!(r.scope, Scope::AnyProject);
        assert!(!r.waits && !r.streams);
        assert!(!paused_write("history.group"));
    }

    #[test]
    fn the_branches_ask_the_server_nothing_and_need_a_writable_project() {
        for name in [
            "git.checkout",
            "git.createBranch",
            "git.renameBranch",
            "git.deleteBranch",
        ] {
            let r = rule(name).unwrap();
            assert!(r.commands.is_empty(), "{name}");
            assert_eq!(r.scope, Scope::MineProject, "{name}");
            assert!(!r.waits && !r.streams, "{name}");
            assert!(paused_write(name), "{name}");
        }
    }

    #[test]
    fn the_methods_of_open_files_send_no_server_command() {
        // The server is never opened on an open file's folder: it would watch and index all of it.
        let open: Vec<&MethodRule> = METHODS
            .iter()
            .filter(|r| r.name.starts_with("openFile.") || r.name == "page.activity")
            .collect();
        assert_eq!(open.len(), 10);
        for rule in open {
            assert!(rule.commands.is_empty(), "{}", rule.name);
        }
    }

    #[test]
    fn the_methods_of_scratches_send_no_server_command_and_need_no_project() {
        let scratch: Vec<&MethodRule> = METHODS
            .iter()
            .filter(|r| r.name.starts_with("scratch."))
            .collect();
        assert_eq!(scratch.len(), 5);
        for rule in scratch {
            assert!(rule.commands.is_empty(), "{}", rule.name);
            assert_eq!(rule.scope, Scope::Companion, "{}", rule.name);
            assert!(!rule.streams && !rule.waits, "{}", rule.name);
        }
        for name in ["scratch.list", "scratch.read"] {
            assert!(!paused_write(name), "{name}");
        }
    }

    #[test]
    fn the_page_diagnostics_ask_the_server_nothing_and_leave_the_journal_alone() {
        let r = rule("log.write").unwrap();
        assert!(r.commands.is_empty());
        assert_eq!(r.scope, Scope::Companion);
        assert!(!r.streams && !r.waits);
        assert!(!paused_write("log.write"));
        assert_eq!(UNJOURNALED, ["log.write"]);
        for name in UNJOURNALED {
            assert!(rule(name).is_some(), "{name} is not a method");
        }
    }

    #[test]
    fn completion_reads_in_any_project_with_its_own_rate_and_sends_nothing_that_writes() {
        assert_eq!(COMPLETIONS, ["completion.names", "completion.paths"]);
        for name in COMPLETIONS {
            let r = rule(name).unwrap();
            assert_eq!(r.scope, Scope::AnyProject, "{name}");
            assert!(!r.streams && !r.waits, "{name}");
            assert!(!paused_write(name), "{name}");
            assert!(!unjournaled(name), "{name}: its refusals are journaled");
            assert!(
                r.commands.iter().all(|c| !Command::WRITES.contains(c)),
                "{name}"
            );
        }
        assert_eq!(
            rule("completion.names").unwrap().commands,
            ["index_status", "find_symbols"]
        );
        // Paths go through the companion's own listing of a folder, never the server's `path_completions` (which
        // looks outside the project and lists secrets).
        assert_eq!(rule("completion.paths").unwrap().commands, ["fs_read_dir"]);
        assert!(!Command::ALL.contains(&"path_completions"));
        assert!(!completion("tree.list") && !completion("files.find"));
    }

    #[test]
    fn navigation_reads_in_any_project_from_the_reads_budget_and_asks_no_language_server() {
        for name in ["symbols.find", "symbols.outline", "symbols.status"] {
            let r = rule(name).unwrap();
            assert_eq!(r.scope, Scope::AnyProject, "{name}");
            assert!(!r.streams && !r.waits, "{name}");
            assert!(
                !paused_write(name) && !unjournaled(name) && !completion(name),
                "{name}"
            );
            assert!(
                r.commands
                    .iter()
                    .all(|c| !Command::WRITES.contains(c) && !c.starts_with("lsp_")),
                "{name}"
            );
        }
        assert_eq!(
            rule("symbols.find").unwrap().commands,
            ["index_status", "find_symbols"]
        );
        // The outline's document is opened and closed as `file.read` opens it, then asked for its outline.
        let read = rule("file.read").unwrap().commands;
        let outline = rule("symbols.outline").unwrap().commands;
        assert!(read.iter().all(|c| outline.contains(c)));
        assert_eq!(outline.len(), read.len() + 1);
        assert!(outline.contains(&"doc_outline"));
        assert_eq!(rule("symbols.status").unwrap().commands, ["index_status"]);
        // Only this method may send `doc_outline`; nothing may send the index's other lookups.
        for other in METHODS.iter().filter(|m| m.name != "symbols.outline") {
            assert!(!other.commands.contains(&"doc_outline"), "{}", other.name);
        }
        for absent in [
            "nav_index_definitions",
            "find_files_named",
            "find_dirs",
            "lsp_goto",
        ] {
            assert!(!Command::ALL.contains(&absent), "{absent}");
        }
    }

    #[test]
    fn the_graph_reads_in_any_project_and_only_open_and_rows_ask_the_server() {
        let refs = [
            "vcs_roots",
            "vcs_branch_info",
            "vcs_branches",
            "vcs_log_refs",
            "vcs_log",
        ];
        let open = rule("git.graph.open").unwrap();
        assert!(open.waits && !open.streams);
        assert_eq!(
            open.commands,
            [&refs[..], &["vcs_config_get", "cancel_request"]].concat()
        );
        let rows = rule("git.graph.rows").unwrap();
        assert!(!rows.waits && !rows.streams);
        assert_eq!(rows.commands, refs);
        for name in [
            "git.graph.find",
            "git.graph.containing",
            "git.graph.compare",
        ] {
            let r = rule(name).unwrap();
            assert!(r.commands.is_empty() && !r.waits && !r.streams, "{name}");
        }
        for r in METHODS.iter().filter(|r| r.name.starts_with("git.graph.")) {
            assert_eq!(r.scope, Scope::AnyProject, "{}", r.name);
            assert!(
                !paused_write(r.name) && !completion(r.name) && !unjournaled(r.name),
                "{}",
                r.name
            );
            assert!(
                r.commands.iter().all(|c| !Command::WRITES.contains(c)),
                "{}",
                r.name
            );
        }
    }

    #[test]
    fn every_command_named_is_in_the_server_enum() {
        for rule in METHODS {
            for c in rule.commands {
                assert!(Command::ALL.contains(c), "{} names {c}", rule.name);
            }
        }
    }

    #[test]
    fn the_terminal_asks_the_server_nothing_goes_on_while_paused_and_has_its_own_budget() {
        let rows: Vec<&MethodRule> = METHODS
            .iter()
            .filter(|r| r.name.starts_with("terminal."))
            .collect();
        assert_eq!(
            rows.iter().map(|r| r.name).collect::<Vec<_>>(),
            TERMINAL,
            "every terminal method takes the terminal's budget"
        );
        for r in &rows {
            assert!(r.commands.is_empty(), "{}", r.name);
            assert!(!paused_write(r.name), "{}", r.name);
            assert!(
                !unjournaled(r.name),
                "{}: its refusals are journaled",
                r.name
            );
            assert!(!completion(r.name), "{}", r.name);
            assert_eq!(r.streams, r.name == "terminal.attach", "{}", r.name);
            // For a slow disk: neither holds up the connection.
            let reads = ["terminal.openPath", "terminal.readImage"].contains(&r.name);
            assert_eq!(r.waits, reads, "{}", r.name);
        }
        let scope = |name: &str| rule(name).unwrap().scope;
        assert_eq!(scope("terminal.state"), Scope::Companion);
        assert_eq!(scope("terminal.setPosition"), Scope::TerminalSwitch);
        for name in [
            "terminal.attach",
            "terminal.ack",
            "terminal.openAddress",
            "terminal.notify",
        ] {
            assert_eq!(scope(name), Scope::TerminalWatch, "{name}");
        }
        for name in [
            "terminal.open",
            "terminal.input",
            "terminal.resize",
            "terminal.end",
            "terminal.resolvePath",
            "terminal.findPath",
            "terminal.openPath",
            "terminal.readImage",
        ] {
            assert_eq!(scope(name), Scope::TerminalInput, "{name}");
        }
        // Only the questions about a path have a budget of their own besides.
        for r in METHODS {
            assert_eq!(
                resolve_budget(r.name),
                matches!(r.name, "terminal.resolvePath" | "terminal.findPath"),
                "{}",
                r.name
            );
        }
        // No other method takes a terminal scope.
        for r in METHODS.iter().filter(|r| !r.name.starts_with("terminal.")) {
            assert!(
                !matches!(
                    r.scope,
                    Scope::TerminalWatch | Scope::TerminalInput | Scope::TerminalSwitch
                ),
                "{}",
                r.name
            );
        }
        // Sessions without a view: the lease watches, the setting switches.
        assert_eq!(scope("terminal.lease"), Scope::TerminalWatch);
        assert_eq!(scope("terminal.setLostAfter"), Scope::TerminalSwitch);
    }

    #[test]
    fn lookups_are_exact() {
        assert!(rule("tree.list").is_some());
        for near in [
            "tree.list ",
            "TREE.LIST",
            "tree.listx",
            "tree",
            "file.saved",
            "file.save ",
            "fs_delete",
            "project_trust_set",
            "invoke",
        ] {
            assert!(rule(near).is_none(), "{near}");
        }
    }
}
