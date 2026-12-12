//! Events (§4.7): `events.subscribe` / `events.unsubscribe`, and the translation of the server's notifications.
//! Only `fsChanged`, `vcsChanged` and `indexState` (as `symbols.changed`, its counts only) are forwarded; paths
//! become project-relative and those outside the root or under `.git` are dropped. Everything else the server sends
//! (`task`, `projectTrustChanged`, …) stays inside the supervisor. Each `fsChanged` batch is also queued for the history's top-up
//! (`snapshots::topup`) and counted in the history's report (`snapshots::report`); `history.gap` comes from the
//! reconciliation (`snapshots::reconcile`).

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
            let list = |key: &str| -> Vec<String> {
                event
                    .get(key)
                    .and_then(Value::as_array)
                    .map_or_default(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
            };
            // The history's top-up looks at the batch in the server's order, on its own thread.
            let mut changed = list("created");
            changed.extend(list("modified"));
            let removed = list("removed");
            if !changed.is_empty() || !removed.is_empty() {
                // Counted before it is queued: a batch the full queue drops was a batch all the same.
                sup.history_report
                    .batch(project, sup.clock.now_ms(), changed.len(), removed.len());
                sup.queue_history(crate::snapshots::worker::Job::Changed(
                    project.to_owned(),
                    crate::snapshots::Batch { changed, removed },
                ));
            }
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
        Some("vcsChanged") => {
            // A snapshot of the graph checks its refs again before it is read.
            sup.graphs.mark_dirty(project);
            sup.hub.publish(project, "git.changed", json!({}));
        }
        Some("indexState") => {
            if let Some(data) =
                super::symbols::changed(event).and_then(|s| serde_json::to_value(s).ok())
            {
                sup.hub.publish(project, "symbols.changed", data);
            }
        }
        _ => {}
    }
}
