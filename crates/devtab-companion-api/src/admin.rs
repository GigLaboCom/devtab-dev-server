//! The command line's protocol on `admin.sock` (not part of the browser's API): one request frame; when the
//! request needs the person's confirmation, `confirm` frames each answered by a [`ConfirmAnswer`] frame; then one
//! answer frame. Framed like Native Messaging. The role is given by the socket: `browser.sock` never accepts
//! these. The supervisor takes the caller's current folder and whether it has a terminal from the system, not from
//! the request; `tty` here only says that `devtab` itself can ask on its terminal.

use crate::methods::{CreatedVia, FileMode, LocationMode};
use serde::{Deserialize, Serialize};

/// A request of `devtab`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminRequest {
    /// The supervisor's and the server's state.
    Status,
    /// The projects.
    List,
    /// Add a project (`path` absolute): read-only, or writable with `write`; with `write`, an added project
    /// becomes writable.
    Add {
        path: String,
        #[serde(default)]
        write: bool,
        /// `devtab` can ask on its terminal (its stdin and stderr are terminals).
        #[serde(default)]
        tty: bool,
    },
    /// Make a project read-only, by its root (absolute) or id.
    ReadOnly { project: String },
    /// Remove a project, by its root (absolute) or id.
    Remove { project: String },
    /// Trust a folder, or change a trusted folder's mode or name.
    Trust {
        path: String,
        #[serde(default)]
        name: Option<String>,
        /// `None` keeps an existing folder's mode and makes a new one `write`.
        #[serde(default)]
        mode: Option<LocationMode>,
        /// `terminal` or `init`; `dialog` is refused here (only the companion's window creates those).
        #[serde(default = "terminal")]
        origin: CreatedVia,
        #[serde(default)]
        tty: bool,
    },
    /// The trusted folders.
    TrustList,
    /// Stop trusting a folder, by its path (absolute) or its name.
    Untrust { location: String },
    /// Capture the environment from the login shell now.
    EnvCapture,
    /// The captured environment and what was added to it.
    EnvShow,
    /// Put a folder in front of `PATH` for git and its hooks: for every project, or for one (`project`: its root,
    /// absolute, or its id); `remove` takes it away. A folder inside an added project needs `inside_project`.
    EnvPathAdd {
        folder: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        inside_project: bool,
        #[serde(default)]
        remove: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Keep a variable for git and its hooks: for every project a name taken from the login shell at the next
    /// capture (`value` absent), for one project a name with its value; `remove` forgets it.
    EnvKeep {
        name: String,
        #[serde(default)]
        value: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        remove: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Run a writable project's `pre-commit` hook as a commit would (`devtab doctor --commit`): the composed
    /// environment, a temporary index holding HEAD, the time limit.
    DoctorCommit { project: String },
    /// Delete a project's local history (the server's and the companion's copies), by its root (absolute) or id —
    /// also of a removed project whose id is remembered. Asked on the terminal unless `yes`.
    HistoryPurge {
        project: String,
        #[serde(default)]
        yes: bool,
        #[serde(default)]
        tty: bool,
    },
    /// Leave paths matching `pattern` out of a project's automatic copies.
    HistoryExclude { project: String, pattern: String },
    /// Take an excluded pattern back.
    HistoryInclude { project: String, pattern: String },
    /// Accept the page's requests for a confirmation again (after three declines in ten minutes).
    ResumeRequests,
    /// Open a file for the extension's page (`path` absolute, as typed; the supervisor canonicalises it): writable
    /// unless `read_only` or the rules of places say otherwise; a file inside an added project opens as that
    /// project's file. `line` and `column` are 0-based.
    Open {
        path: String,
        #[serde(default)]
        line: Option<u32>,
        #[serde(default)]
        column: Option<u32>,
        #[serde(default)]
        read_only: bool,
    },
    /// The open files.
    FilesList,
    /// Forget an open file (its path, absolute, or its id), or every one with `all`.
    FilesForget {
        #[serde(default)]
        file: Option<String>,
        #[serde(default)]
        all: bool,
    },
    /// Show the setting for open files that run by themselves, or set it (`edit` or `read`).
    FilesPolicy {
        #[serde(default)]
        executes: Option<FileMode>,
    },
    /// What `devtab doctor` checks inside the supervisor.
    Doctor,
    /// The last `lines` lines of the action journal.
    Journal { lines: usize },
    /// Stop the supervisor (and the server).
    Stop,
}

fn terminal() -> CreatedVia {
    CreatedVia::Terminal
}

/// The answer, or a question for the person at `devtab`'s terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminResponse {
    Ok {
        result: serde_json::Value,
    },
    Error {
        code: String,
        message: String,
    },
    /// Print `lines`, read one line and send it back as a [`ConfirmAnswer`]. The request goes on only if the line
    /// is `answer`; anything else, end of input or 120 seconds without an answer cancel it.
    Confirm {
        lines: Vec<String>,
        answer: String,
    },
}

/// What the person typed after a `confirm` frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmAnswer {
    pub typed: String,
}

/// `status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub companion: String,
    pub pid: u32,
    /// `launchd` when launchd is the parent, otherwise `terminal`.
    pub started_by: String,
    pub server_state: String,
    pub server_version: Option<String>,
    pub projects: usize,
    pub browser_connections: usize,
    pub problems: Vec<String>,
}

/// One project of `list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLine {
    pub id: String,
    pub class: String,
    pub via: String,
    pub state: String,
    pub display_path: String,
    /// The name of the trusted folder it lies in.
    #[serde(default)]
    pub location: Option<String>,
}

/// The answer of `add` and `read-only`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub id: String,
    pub class: String,
    pub via: String,
    /// False when the project was already added.
    pub new: bool,
    pub display_path: String,
    /// The name of the trusted folder it lies in.
    #[serde(default)]
    pub location: Option<String>,
    /// Whether its class changed.
    #[serde(default)]
    pub changed: bool,
}

/// One trusted folder of `trust-list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationLine {
    pub id: String,
    pub name: String,
    pub display_path: String,
    pub mode: LocationMode,
    pub created_via: CreatedVia,
    pub created_ms: u64,
    /// Added projects inside it.
    pub projects: u32,
    /// Of those, the ones writable only through this folder.
    pub mine_through_it: u32,
    /// The folder moved or became a symlink: it trusts nothing until `devtab trust` names it again.
    pub lost: bool,
}

/// The answer of `trust` and `untrust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trusted {
    pub location: LocationLine,
    /// `created`, `changed`, `unchanged` or `removed`.
    pub action: String,
    /// Projects that became writable, and read-only, by this change.
    pub raised: u32,
    pub lowered: u32,
    /// Warnings that do not refuse (many repositories inside, a network volume).
    pub warnings: Vec<String>,
}

/// The answer of `env-capture` and `env-show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvShown {
    pub captured_at: Option<u64>,
    /// The folders of the captured `PATH`, in order.
    pub path: Vec<String>,
    /// The other captured variables (`LANG`, `LC_CTYPE`, `GNUPGHOME`) with their values.
    pub vars: Vec<(String, String)>,
    /// The first `git` on the captured `PATH`.
    pub git: Option<String>,
    /// The login shell the supervisor runs to capture.
    pub shell: Option<String>,
    /// Folders put in front of `PATH` for every project (`devtab env path-add`).
    #[serde(default)]
    pub path_add: Vec<String>,
    /// Names taken from the login shell besides the four (`devtab env keep NAME`).
    #[serde(default)]
    pub keep: Vec<String>,
    /// What was added for single projects.
    #[serde(default)]
    pub projects: Vec<ProjectEnvLine>,
}

/// What was added to the environment of one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEnvLine {
    pub id: String,
    pub display_path: String,
    pub path_add: Vec<String>,
    /// Names with their values.
    pub keep: Vec<(String, String)>,
}

/// The answer of `doctor-commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCheck {
    pub id: String,
    pub display_path: String,
    /// The git that runs.
    pub git: String,
    /// The folders of the composed `PATH`.
    pub path: Vec<String>,
    /// When the environment was captured; `None`: the default `PATH` is used.
    pub captured_at: Option<u64>,
    /// The names of the composed environment (values are not shown: they may be private).
    pub names: Vec<String>,
    /// The commit hooks present (`pre-commit`, `prepare-commit-msg`, `commit-msg`, `post-commit`).
    pub hooks: Vec<String>,
    /// Whether `pre-commit` ran.
    pub ran: bool,
    /// Its exit code (`None`: stopped, or it did not run).
    pub exit_code: Option<i32>,
    /// It ran out of time and was stopped.
    pub timed_out: bool,
    pub ms: u64,
    /// The end of its output.
    pub output: String,
    /// The program it could not find, if that is why it failed.
    pub tool_missing: Option<String>,
}

/// One check of `doctor`, as the supervisor sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// `ok`, `warn` or `fail`.
    pub level: String,
    pub name: String,
    pub detail: String,
}

/// `history-purge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Purged {
    pub id: String,
    pub display_path: String,
    /// The server's history folders removed (normally one; none when it had kept nothing).
    pub server_folders: usize,
    /// Whether the project is still added (it was opened again); false for a removed project, whose id is now
    /// forgotten.
    pub added: bool,
}

/// `history-exclude`, `history-include`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPatterns {
    pub id: String,
    pub display_path: String,
    /// The patterns the project's automatic copies leave out now, besides the defaults.
    pub exclude: Vec<String>,
}

/// `open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// `file` (an open file of its own) or `project` (a file inside an added project).
    pub target: String,
    /// The open file's id, or the project's.
    pub id: String,
    pub display_path: String,
    /// For a file: `edit` or `read`; for a project's file: the project's class (`mine` or `view`).
    pub mode: String,
    /// Why it is read-only (`openFile.list.reason`), if it is.
    #[serde(default)]
    pub reason: Option<String>,
    /// A file that runs by itself: writable with a mark.
    #[serde(default)]
    pub executes: bool,
    /// Whether a page was told now (`open.requested`); otherwise the opening waits `wait_ms` for a page.
    pub delivered: bool,
    pub wait_ms: u64,
}

/// One open file of `files-list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFileLine {
    pub id: String,
    pub display_path: String,
    /// `edit` or `read`.
    pub mode: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub executes: bool,
    /// `terminal`, `open-with` or `link`.
    pub via: String,
    pub opened_ms: u64,
}

/// `files-forget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesForgotten {
    /// The display paths of the files forgotten.
    pub forgotten: Vec<String>,
}

/// `files-policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesPolicyShown {
    /// `edit` or `read`.
    pub executes: String,
    /// Whether the request changed it.
    pub changed: bool,
}
