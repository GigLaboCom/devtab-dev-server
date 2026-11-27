//! Events (§4.7): sent as `event` frames, for projects the connection subscribed to (`events.subscribe`), or
//! about the companion itself (`project` null).

use crate::methods::{ProjectClass, ProjectRunState, RelPath, Via};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `files.changed`: files created, changed or removed on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilesChanged {
    /// At most 500 paths.
    pub paths: Vec<RelPath>,
    /// More paths changed than listed.
    pub more: bool,
}

/// `git.changed`: something under `.git` changed (branch, index, commits). No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GitChanged {}

/// `server.restarted`: a new server process is ready; read again what is shown. No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerRestarted {}

/// `project.changed`: the project's class or state changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectChanged {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<ProjectClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ProjectRunState>,
    /// How the project got its class, sent with `class`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
}

/// `projects.changed`: a project was added or removed, a class changed, or a trusted folder was added, changed or
/// removed; read `projects.list` and `locations.list` again. No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectsChanged {}

/// The events this companion sends: name, what it means, and the schema of its data.
pub struct EventInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub schema: fn() -> schemars::Schema,
}

pub const EVENTS: &[EventInfo] = &[
    EventInfo {
        name: "files.changed",
        summary: "Files created, changed or removed on disk (a batch; paths relative to the root).",
        schema: || schemars::schema_for!(FilesChanged),
    },
    EventInfo {
        name: "git.changed",
        summary: "Something under .git changed: branch, index, commits.",
        schema: || schemars::schema_for!(GitChanged),
    },
    EventInfo {
        name: "server.restarted",
        summary: "A new server process is ready (sent to every connection); read again what is shown.",
        schema: || schemars::schema_for!(ServerRestarted),
    },
    EventInfo {
        name: "project.changed",
        summary: "The project's class or state changed (for example, its folder went missing).",
        schema: || schemars::schema_for!(ProjectChanged),
    },
    EventInfo {
        name: "projects.changed",
        summary: "Sent to every connection (`project` null): a project was added or removed, a class changed, or a \
                  trusted folder changed; read `projects.list` and `locations.list` again.",
        schema: || schemars::schema_for!(ProjectsChanged),
    },
];
