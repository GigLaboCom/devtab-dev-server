//! Events (§4.7): `events.subscribe` / `events.unsubscribe`, and the translation of the server's notifications.
//! Only `fsChanged` and `vcsChanged` are forwarded; paths become project-relative and those outside the root or
//! under `.git` are dropped. Everything else the server sends (`indexState`, `task`, `projectTrustChanged`, …)
//! stays inside the supervisor.

use super::{Call, params, to_value};
use crate::policy::paths::server_path_to_rel;
use crate::state::{Supervisor, lock};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::events::FilesChanged;
use devtab_companion_api::methods::{Empty, ProjectParams};
use serde_json::{Value, json};

pub fn subscribe(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    lock(&call.conn.subscriptions).insert(project.id.clone());
    to_value(&Empty {})
}

pub fn unsubscribe(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    lock(&call.conn.subscriptions).remove(&project.id);
    to_value(&Empty {})
}

/// A server notification for a window.
pub fn on_server_event(sup: &Supervisor, window: Option<&str>, event: &Value) {
    let Some(project) = window else { return };
    let Some(root) = lock(&sup.config).project(project).map(|p| p.root.clone()) else {
        return;
    };
    match event.get("type").and_then(Value::as_str) {
        Some("fsChanged") => {
            let mut paths: Vec<String> = ["created", "modified", "removed"]
                .iter()
                .filter_map(|k| event.get(*k).and_then(Value::as_array))
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|p| server_path_to_rel(&root, p))
                .collect();
            paths.sort();
            paths.dedup();
            if paths.is_empty() {
                return;
            }
            let max = usize::try_from(sup.limits.max_changed_paths).unwrap_or(500);
            let more = paths.len() > max;
            paths.truncate(max);
            if let Ok(data) = serde_json::to_value(FilesChanged { paths, more }) {
                sup.hub.publish(project, "files.changed", data);
            }
        }
        Some("vcsChanged") => sup.hub.publish(project, "git.changed", json!({})),
        _ => {}
    }
}
