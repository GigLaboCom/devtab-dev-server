//! The allowlist as data (§4.10, §5.1): each method of the browser's API, who may call it, its handler, and the
//! only server commands it may send. A method that is not here does not exist for the browser (`unknown-method`);
//! a handler that tries a command outside its row gets `internal` and a line in the debug log.

use crate::api::{Call, events, files, git_read, history_read, projects, search, tree};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::schema::Scope;
use serde_json::Value;

pub type Handler = fn(&Call, Value) -> Result<Value, ErrorBody>;

pub struct MethodRule {
    pub name: &'static str,
    pub scope: Scope,
    /// Runs on its own thread and may send `stream` frames.
    pub streams: bool,
    /// The server commands this method may send, in the project's window.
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
        commands,
        handler,
    }
}

/// Every method of this companion. All of them read; none writes.
pub const METHODS: &[MethodRule] = &[
    row(
        "companion.state",
        Scope::Companion,
        &[],
        projects::companion_state,
    ),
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
        &["fs_probe", "doc_open", "doc_close"],
        files::read,
    ),
    row(
        "files.find",
        Scope::AnyProject,
        &["find_files", "fs_read_dir"],
        files::find,
    ),
    MethodRule {
        name: "search.start",
        scope: Scope::AnyProject,
        streams: true,
        commands: &["search_start", "cancel_request", "fs_read_dir"],
        handler: search::start,
    },
    row(
        "git.status",
        Scope::AnyProject,
        &["vcs_status", "vcs_branch_info"],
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
            "doc_close",
            "vcs_file_at",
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
            "doc_close",
            "vcs_file_at",
            "vcs_line_hunks",
            "vcs_status",
        ],
        git_read::hunks,
    ),
    row(
        "history.file",
        Scope::AnyProject,
        &["history_list", "vcs_log"],
        history_read::file,
    ),
    row(
        "history.project",
        Scope::AnyProject,
        &["history_list_dir"],
        history_read::project,
    ),
    row(
        "history.content",
        Scope::AnyProject,
        &["history_list", "history_content", "vcs_file_at"],
        history_read::content,
    ),
];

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
    fn every_command_named_is_in_the_server_enum() {
        for rule in METHODS {
            for c in rule.commands {
                assert!(Command::ALL.contains(c), "{} names {c}", rule.name);
            }
        }
    }

    #[test]
    fn lookups_are_exact() {
        assert!(rule("tree.list").is_some());
        for near in [
            "tree.list ",
            "TREE.LIST",
            "tree.listx",
            "tree",
            "file.save",
            "project_trust_set",
            "invoke",
        ] {
            assert!(rule(near).is_none(), "{near}");
        }
    }
}
