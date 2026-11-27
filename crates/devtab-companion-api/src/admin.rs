//! The command line's protocol on `admin.sock` (not part of the browser's API): one request frame, one answer
//! frame, framed like Native Messaging. The role is given by the socket: `browser.sock` never accepts these.

use serde::{Deserialize, Serialize};

/// A request of `devtab`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminRequest {
    /// The supervisor's and the server's state.
    Status,
    /// The projects.
    List,
    /// Add a project for reading. `path` must be `cwd` or inside it; both canonical.
    Add { path: String, cwd: String },
    /// Remove a project, by its root (canonical) or id.
    Remove { project: String },
    /// What `devtab doctor` checks inside the supervisor.
    Doctor,
    /// The last `lines` lines of the action journal.
    Journal { lines: usize },
    /// Stop the supervisor (and the server).
    Stop,
}

/// The answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AdminResponse {
    Ok { result: serde_json::Value },
    Error { code: String, message: String },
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
}

/// `add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub id: String,
    pub class: String,
    /// False when the project was already added.
    pub new: bool,
    pub display_path: String,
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
