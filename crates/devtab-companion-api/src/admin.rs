//! The command line's protocol on `admin.sock` (not part of the browser's API): one request frame; when the
//! request needs the person's confirmation, `confirm` frames each answered by a [`ConfirmAnswer`] frame; then one
//! answer frame. Framed like Native Messaging. The role is given by the socket: `browser.sock` never accepts
//! these. The supervisor takes the caller's current folder and whether it has a terminal from the system, not from
//! the request; `tty` here only says that `devtab` itself can ask on its terminal.

use crate::methods::{CreatedVia, LocationMode};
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
    /// The captured environment.
    EnvShow,
    /// Accept the page's requests for a confirmation again (after three declines in ten minutes).
    ResumeRequests,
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
