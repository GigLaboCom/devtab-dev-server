//! Events (§4.7): sent as `event` frames, for projects the connection subscribed to (`events.subscribe`), or
//! about the companion itself (`project` null).

use crate::methods::{GapCause, ProjectClass, ProjectRunState, RelPath, SymbolsStatus, Via};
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

/// `server.restarted`: a new server is ready; read again what is shown. No data. Sent once, to every page connected
/// at that moment (`project` null), when the server inside a `devtabd` that just started becomes ready: until then
/// that page's reads were answered `server-restarting`. A server that fails ends `devtabd` (the page sees its
/// connection end and connects again); a page that connects after the server is ready gets nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerRestarted {}

/// `project.changed`: the project's class or state changed, or what `project.state` says changed after a
/// `git.fetch` or `git.pull` of the page (no data then: read `project.state` again).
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

/// `history.gap`: the companion did not watch the project from `from` to `to` (it was stopped, also when its server
/// failed, or the project was removed), or — with `cause` — it watched but the system did not report every change;
/// then it checked the files and kept copies of `paths` files changed or gone meanwhile. The history may miss
/// versions in between.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryGap {
    /// When the companion last watched the project (ms since the epoch), or last checked it whole.
    pub from: u64,
    /// When it watched again, or checked it whole again.
    pub to: u64,
    /// Files changed or gone in between that the companion kept a point of.
    pub paths: u64,
    /// As the `cause` of a gap in `history.file`: absent when the companion did not watch the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<GapCause>,
}

/// `history.changed`: the project's marks changed — put, renamed, deleted, or put by the companion after its git
/// operation; read the feeds again if they are shown. No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryChanged {}

/// `open.requested`: a person opened a file (`devtab open`), or made or opened a scratch (`devtab scratch new`, the
/// menu bar's New Scratch…, `devtab scratch open`; only to a page that named `scratch` in `page.activity.opens`), and
/// this page was chosen to show it. Claim the token with `openFile.claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenRequested {
    /// One-time, `limits.openTokenMs` long, only for a page of the same extension.
    pub token: String,
}

/// `companion.paused`: writing was paused (`devtab pause` or `companion.pause`); every write answers `paused` until
/// `devtab resume`. No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompanionPaused {}

/// `companion.resumed`: writing is on again (`devtab resume`). No data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompanionResumed {}

/// `profiles.changed`: a browser profile was made, chosen, renamed or cleared. `profile` is this page's own as it is
/// now: keep its name when the person gave it later than the page's. Read `profiles.list` again if it is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfilesChanged {
    /// The page's own profile; absent while it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<crate::profile::OwnProfile>,
}

/// `scratch.changed`: a scratch on disk was made, written, renamed or deleted — by a page, by `devtab scratch new`
/// or the menu bar's New Scratch…, by a change of the scratches' folder, or by an edit in the folder outside the page
/// (the companion watches the folder). The same state is not sent twice. Read the scratch again (`scratch.read`) when
/// `version` is not the one the page has; drop it when `deleted`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchChanged {
    /// The scratch's id: `s_` and 10 base32 characters.
    #[schemars(regex(pattern = r"^s_[a-z2-7]{10}$"))]
    pub id: String,
    /// The scratch is gone (deleted, its file removed outside the page, or taken out of this page's profile only);
    /// `version`, `name` and `language` are null then.
    pub deleted: bool,
    /// The version of its text now, as `scratch.list` gives it (a rename keeps it).
    pub version: Option<String>,
    /// Its name now, without its extension.
    pub name: Option<String>,
    /// Its language now.
    pub language: Option<String>,
}

/// `companion.restarting`: the companion leaves now and starts again (`reason` is `update`: into the version `to`);
/// the connection closes. After the next `welcome`, `update.status` says whether `to` runs or was taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompanionRestarting {
    pub reason: String,
    pub to: String,
}

/// `terminal.changed`: the terminal's position changed, a session started or ended, a session's views went to none
/// or from none, or the setting of sessions without a view changed. Read `terminal.state` again; a title or `busy`
/// changing is not told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalChanged {
    /// The position now.
    pub position: crate::admin::TerminalPosition,
    /// Sessions running that this connection may see: 0 when the position is `off` or the companion cannot tell
    /// that the caller is not sandboxed.
    pub sessions: u32,
}

/// `terminal.reveal`: the person clicked the system notification this connection asked for with `terminal.notify`;
/// bring the session's terminal in front.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalReveal {
    /// The session the notification was about.
    #[schemars(regex(pattern = r"^t_[a-z2-7]{10}$"))]
    pub session: String,
    /// The notification's id, as `terminal.notify` answered it.
    #[schemars(regex(pattern = r"^n_[a-z2-7]{10}$"))]
    pub notice: String,
}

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
        name: "symbols.changed",
        summary: "The state of the server's index of the project, as `symbols.status` answers it: sent when it starts \
                  building, when it is built and after each batch of changed files it parsed again. Once `indexing` \
                  is false, ask again what `symbols.find` answered while it was true.",
        schema: || schemars::schema_for!(SymbolsStatus),
    },
    EventInfo {
        name: "server.restarted",
        summary: "Sent once to every connection past `hello` at that moment (`project` null), when the server of a \
                  `devtabd` that just started becomes ready: reads answered `server-restarting` until then work now; \
                  read again what is shown. A server that fails ends `devtabd` and the connection (`not-running`); a \
                  page that connects after the server is ready gets nothing.",
        schema: || schemars::schema_for!(ServerRestarted),
    },
    EventInfo {
        name: "project.changed",
        summary: "The project's class or state changed (for example, its folder went missing), or — with no data — \
                  what `project.state` says changed after the page's `git.fetch` or `git.pull`: read it again.",
        schema: || schemars::schema_for!(ProjectChanged),
    },
    EventInfo {
        name: "history.gap",
        summary: "The companion did not watch the project for a while (stopped, also when its server failed, or \
                  project removed); it reconciled the files on its return: the history may miss versions from \
                  `from` to `to`.",
        schema: || schemars::schema_for!(HistoryGap),
    },
    EventInfo {
        name: "history.changed",
        summary: "The project's marks changed (put, renamed, deleted, or put by the companion after its git \
                  operation); read the feeds again if they are shown. No data: the event names no mark.",
        schema: || schemars::schema_for!(HistoryChanged),
    },
    EventInfo {
        name: "projects.changed",
        summary: "Sent (`project` null) to every connection whose list it changes: a project was added or removed, a \
                  class changed, or a trusted folder changed; read `projects.list` and `locations.list` again.",
        schema: || schemars::schema_for!(ProjectsChanged),
    },
    EventInfo {
        name: "project.folderChosen",
        summary: "Sent to one connection (`project` null), once after each answered `project.chooseFolder` of it: how \
                  the window ended. `added`: the folder is in the page's profile (`projects.changed` came before, \
                  unless it was there already); \
                  `cancelled`: the person closed the window; `refused`: the folder cannot be a project; `unavailable`: \
                  no window was shown, or its program ended.",
        schema: || schemars::schema_for!(crate::folder_window::FolderChosen),
    },
    EventInfo {
        name: "companion.folderWindow",
        summary: "Sent to every connection (`project` null): the window to choose a folder can be shown now, or no \
                  longer (the menu bar program started or ended). The data is `companion.state.folderWindow`.",
        schema: || schemars::schema_for!(crate::folder_window::FolderWindowState),
    },
    EventInfo {
        name: "profiles.changed",
        summary: "Sent to every connection (`project` null): a browser profile was made, chosen, renamed or cleared. \
                  `profile` is the page's own as it is now (absent while it has none).",
        schema: || schemars::schema_for!(ProfilesChanged),
    },
    EventInfo {
        name: "open.requested",
        summary: "Sent to one connection (`project` null): a person opened a file, or made or opened a scratch, and \
                  this page reported the latest focus (`page.activity`; for a scratch, only a page that named \
                  `scratch` in its `opens`); claim `token` with `openFile.claim`.",
        schema: || schemars::schema_for!(OpenRequested),
    },
    EventInfo {
        name: "companion.paused",
        summary: "Sent to every connection (`project` null): writing was paused (`devtab pause` or `companion.pause`); \
                  every write answers `paused` until `devtab resume`.",
        schema: || schemars::schema_for!(CompanionPaused),
    },
    EventInfo {
        name: "companion.resumed",
        summary: "Sent to every connection (`project` null): writing is on again (`devtab resume` in a terminal).",
        schema: || schemars::schema_for!(CompanionResumed),
    },
    EventInfo {
        name: "scratch.changed",
        summary: "Sent to every connection of the browser profiles that hold it (`project` null): a scratch on disk was made, written, renamed or deleted — \
                  by a page (the one that wrote it too), from the terminal or the menu bar, by a change of the \
                  scratches' folder, or outside the page in the folder; read it again when `version` changed, drop it \
                  when `deleted` (also when only this page's profile gave it up). The same state is not sent twice. Its name in `welcome.events` tells the page it \
                  need not ask `scratch.list` on a timer.",
        schema: || schemars::schema_for!(ScratchChanged),
    },
    EventInfo {
        name: "companion.restarting",
        summary: "Sent to every connection (`project` null) right before the companion leaves to be updated \
                  (`reason` `update`, into the version `to`; by its clock in the mode `auto`, `devtab update`, the \
                  menu bar or `update.restart`); the connection then closes. Show that the companion is being \
                  updated rather than that it was lost; after the next `welcome`, `update.status` says whether `to` \
                  runs or was taken back.",
        schema: || schemars::schema_for!(CompanionRestarting),
    },
    EventInfo {
        name: "update.changed",
        summary: "Sent to every connection (`project` null) when what `update.status` answers changed: a check, a \
                  version found, downloading or ready, what a ready version waits for, a setting the person \
                  changed. The data is `update.status`'s answer; the same state is not sent twice, and the state a \
                  page connects to is not sent (it asks `update.status` then). Its name in `welcome.events` tells \
                  the page it need not ask `update.status` on a timer.",
        schema: || schemars::schema_for!(crate::updates::UpdatePageStatus),
    },
    EventInfo {
        name: "terminal.changed",
        summary: "Sent to every connection (`project` null): the terminal's position changed (`devtab terminal`, the \
                  menu bar, `terminal.setPosition`), or a session started or ended; `sessions` counts the running \
                  ones this connection may see. The same state is not sent twice in a row, except after a session's \
                  views went to none or from none, or a change of the setting of sessions without a view \
                  (`terminal.setLostAfter`, `devtab terminal lost-after`): those are sent even when `position` and \
                  `sessions` stay. Read `terminal.state` \
                  again for the sessions.",
        schema: || schemars::schema_for!(TerminalChanged),
    },
    EventInfo {
        name: "terminal.reveal",
        summary: "Sent to one connection (`project` null): the person clicked the system notification it asked for \
                  with `terminal.notify` (the companion's menu bar program, which first let the browser come in \
                  front); bring the tab of `session` in front and select it.",
        schema: || schemars::schema_for!(TerminalReveal),
    },
];

/// The names of [`EVENTS`], as `welcome.events` gives them.
pub fn event_names() -> Vec<String> {
    EVENTS.iter().map(|e| e.name.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_the_marks_is_told_without_data() {
        assert!(event_names().contains(&"history.changed".to_owned()));
        let schema = serde_json::to_value(schemars::schema_for!(HistoryChanged)).unwrap();
        assert!(
            schema
                .get("properties")
                .is_none_or(|p| p.as_object().is_some_and(serde_json::Map::is_empty)),
            "{schema}"
        );
        assert_eq!(schema["additionalProperties"], false, "{schema}");
        assert!(serde_json::from_str::<HistoryChanged>(r#"{"mark":"m_aaaaaaaaaa"}"#).is_err());
    }
}
