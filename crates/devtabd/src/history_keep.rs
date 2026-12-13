//! How long and how much local history is kept (`devtab history keep`, `devtab history status`): the term in working
//! days and the size per project in each store, for every project (`[history]`) and per project
//! (`[history.projects.<id>]`), set only by the person — the page has no method for it.
//!
//! A change is checked, then what it would remove from the companion's copies is counted; when versions would go,
//! or an open project's term or size gets smaller (its server's history is pruned when it opens), the person is
//! asked on the terminal (the folder's name, or `all`) unless `--yes`. Then config.toml is written, the copies are
//! pruned at once, and the open projects whose values got smaller are opened again in the server, which prunes its
//! own history by the values it is given before the opening (`Supervisor::open_project_as`). A larger value removes
//! nothing and opens nothing again. The journal has a line with numbers only.
//!
//! Who records the changes made outside the page (`devtab history watch`, `[history] watch`) is set here too: the
//! companion's own watching or the server's own history; only the person sets it, and its journal line has the value.

use crate::changes::{ChangeError, Ctx};
use crate::config::{HistoryKeep, HistorySection};
use crate::confirm::render::{ShortenFacts, ShortenRow, shorten_prompt};
use crate::confirm::{Asked, Origin, Request};
use crate::snapshots::retention::{
    self, DEFAULT_DAYS, DEFAULT_MAX_MIB, Effective, KeepFrom, MAX_DAYS, MAX_MAX_MIB, MIN_DAYS,
    MIN_MAX_MIB, effective,
};
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{
    HistoryKeepFrom, HistoryKeepValues, HistoryKept, HistoryLastCheck, HistoryLayerNote,
    HistoryNotReopened, HistoryStatusDetail, HistoryStatusLine, HistoryStatusShown, HistoryWatch,
    HistoryWatchProject, HistoryWatchShown, HistoryWatchToday, HistoryWatchingCounts,
    ProjectWatching,
};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{ProjectRunState, ServerRunState};
use serde_json::json;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, ChangeError>;

/// What `devtab history keep` asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeepChange {
    /// The project (its root, absolute, or id; also a removed one), or `None` with `all`.
    pub project: Option<String>,
    pub all: bool,
    pub days: Option<u32>,
    pub max_mib: Option<u32>,
    pub reset: bool,
    pub yes: bool,
}

/// One store the change touches.
struct Touched {
    /// A project's id or an open file's.
    id: String,
    root: Option<PathBuf>,
    file: bool,
    added: bool,
    open: bool,
    before: Effective,
    after: Effective,
}

impl Touched {
    fn shorter(&self) -> bool {
        self.after.days < self.before.days || self.after.max_mib < self.before.max_mib
    }
}

fn invalid(message: impl Into<String>) -> ChangeError {
    ChangeError::Api(ErrorBody::new(ErrorCode::InvalidParams, message))
}

/// The values as the answers say them.
pub fn values(e: Effective) -> HistoryKeepValues {
    let from = |f: KeepFrom| match f {
        KeepFrom::Default => HistoryKeepFrom::Default,
        KeepFrom::AllProjects => HistoryKeepFrom::AllProjects,
        KeepFrom::Project => HistoryKeepFrom::Project,
    };
    HistoryKeepValues {
        days: e.days,
        days_from: from(e.days_from),
        max_mib: e.max_mib,
        max_mib_from: from(e.max_mib_from),
    }
}

/// Applies the change to the section: the project's own values (`Some(id)`) or those of all projects; a value equal
/// to the default is not kept for all projects, and a project's table without values goes. False when `reset` found
/// nothing of the project's own to take back.
fn apply(history: &mut HistorySection, id: Option<&str>, c: &KeepChange) -> bool {
    if let Some(id) = id {
        let own = history.projects.entry(id.to_owned()).or_default();
        let had = !own.is_empty();
        if c.reset {
            *own = HistoryKeep::default();
        } else {
            own.days = c.days.or(own.days);
            own.max_mib = c.max_mib.or(own.max_mib);
        }
        if own.is_empty() {
            history.projects.remove(id);
        }
        return had || !c.reset;
    }
    if c.reset {
        history.days = None;
        history.max_mib = None;
    } else {
        history.days = c.days.or(history.days);
        history.max_mib = c.max_mib.or(history.max_mib);
    }
    history.days = history.days.filter(|d| *d != DEFAULT_DAYS);
    history.max_mib = history.max_mib.filter(|m| *m != DEFAULT_MAX_MIB);
    true
}

/// The command for a terminal that makes the same change without the question.
fn command_with_yes(id: Option<&str>, c: &KeepChange) -> String {
    let mut words = vec!["devtab history keep".to_owned()];
    match id {
        Some(id) => words.push(format!("--project {id}")),
        None => words.push("--all".to_owned()),
    }
    if c.reset {
        words.push("--reset".to_owned());
    }
    if let Some(days) = c.days {
        words.push(format!("--days {days}"));
    }
    if let Some(mib) = c.max_mib {
        words.push(format!("--size {mib}MiB"));
    }
    words.push("--yes".to_owned());
    words.join(" ")
}

/// A size as the person reads it: `512 MiB`, `1 GiB`.
fn per_store(mib: u32) -> String {
    devtab_log::size::exact(u64::from(mib) * 1024 * 1024)
}

impl Supervisor {
    /// `devtab history keep` (see the module's text).
    #[allow(clippy::too_many_lines)] // one sequence: check, count, ask, write, prune, reopen, journal
    pub fn history_keep(&self, c: &KeepChange, ctx: &Ctx<'_>) -> Result<HistoryKept> {
        if c.project.is_some() && c.all {
            return Err(invalid("--project and --all cannot go together"));
        }
        if c.project.is_none() && !c.all {
            return Err(invalid("say the project or --all"));
        }
        if c.reset && (c.days.is_some() || c.max_mib.is_some()) {
            return Err(invalid("--reset takes no --days or --size"));
        }
        if !c.reset && c.days.is_none() && c.max_mib.is_none() {
            return Err(invalid(
                "say --days, --size or --reset; `devtab history status` shows the values",
            ));
        }
        if let Some(n) = c.days.filter(|n| !(MIN_DAYS..=MAX_DAYS).contains(n)) {
            return Err(invalid(format!(
                "--days {n}: a whole number of working days from {MIN_DAYS} to {MAX_DAYS}"
            )));
        }
        if let Some(n) = c
            .max_mib
            .filter(|n| !(MIN_MAX_MIB..=MAX_MAX_MIB).contains(n))
        {
            return Err(invalid(format!(
                "--size {n} MiB: a whole number of MiB from {MIN_MAX_MIB} MiB to 2 GiB (512 MiB, 1 GiB)"
            )));
        }
        let target = match &c.project {
            Some(key) => Some(self.history_project(key)?),
            None => None,
        };
        let id = target.as_ref().map(|(id, _, _)| id.clone());
        let display = target.as_ref().map(|(_, root, _)| self.display(root));
        let (before, config_projects, removed) = {
            let config = lock(&self.config);
            (
                config.history.clone(),
                config
                    .projects
                    .iter()
                    .map(|p| (p.id.clone(), p.root.clone()))
                    .collect::<Vec<_>>(),
                config
                    .removed
                    .iter()
                    .map(|r| (r.id.clone(), r.root.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        let mut after = before.clone();
        let had_own = apply(&mut after, id.as_deref(), c);
        let now = effective(&after, id.as_deref());
        let answer = |changed: bool, no_own: bool| HistoryKept {
            id: id.clone(),
            display_path: display.clone(),
            keep: values(now),
            changed,
            no_own,
            shorter: false,
            removed_points: 0,
            removed_bytes: 0,
            reopened: 0,
            not_reopened: Vec::new(),
            server_running: self.server.status().state == ServerRunState::Running,
            layer_notes: Vec::new(),
        };
        if !had_own {
            return Ok(answer(false, true));
        }
        let then = effective(&before, id.as_deref());
        if (then.days, then.max_mib) == (now.days, now.max_mib) {
            // The same values, also when they would come from another level: nothing is written.
            return Ok(answer(false, false));
        }
        // The stores whose values change: the project's, or every one without its own (and open files).
        let runtime: std::collections::HashMap<String, ProjectRunState> = lock(&self.runtime)
            .iter()
            .map(|(id, r)| (id.clone(), r.state))
            .collect();
        let mut touched: Vec<Touched> = config_projects
            .iter()
            .map(|(p, root)| (p, root, true))
            .chain(removed.iter().map(|(p, root)| (p, root, false)))
            .filter(|(p, _, _)| id.as_deref().is_none_or(|t| t == p.as_str()))
            .map(|(p, root, added)| Touched {
                id: p.clone(),
                root: Some(root.clone()),
                file: false,
                added,
                open: runtime.get(p) == Some(&ProjectRunState::Open),
                before: effective(&before, Some(p)),
                after: effective(&after, Some(p)),
            })
            .collect();
        if id.is_none() {
            let (b, a) = (effective(&before, None), effective(&after, None));
            touched.extend(self.open_files.list().into_iter().map(|f| Touched {
                id: f.id,
                root: None,
                file: true,
                added: false,
                open: false,
                before: b,
                after: a,
            }));
        }
        touched.retain(|t| (t.before.days, t.before.max_mib) != (t.after.days, t.after.max_mib));
        let shorter = touched.iter().any(Touched::shorter);
        // What would go from the companion's copies; the server's history is not counted (its files are not read).
        let previews: Vec<crate::snapshots::store::Retained> = touched
            .iter()
            .map(|t| {
                if t.shorter() {
                    retention::preview(self, &t.id, t.after.keep())
                } else {
                    crate::snapshots::store::Retained::default()
                }
            })
            .collect();
        let going: u64 = previews.iter().map(|r| r.removed as u64).sum();
        let reopen: Vec<&Touched> = touched
            .iter()
            .filter(|t| t.added && t.open && t.shorter())
            .collect();
        let layer_notes: Vec<HistoryLayerNote> = touched
            .iter()
            .filter(|t| t.added)
            .flat_map(|t| {
                let root = t.root.clone().unwrap_or_default();
                crate::policy::project_settings::history_differs(&root, &t.after.keep())
                    .into_iter()
                    .map(move |(key, value, ours)| (t.id.clone(), root.clone(), key, value, ours))
            })
            .map(|(id, root, key, value, ours)| HistoryLayerNote {
                id,
                display_path: self.display(&root),
                key: key.to_owned(),
                value,
                ours,
            })
            .collect();
        let asked = going > 0 || !reopen.is_empty();
        let mut by = "none";
        if asked && c.yes {
            by = "yes";
        } else if asked {
            let command = command_with_yes(id.as_deref(), c);
            if !ctx.confirmer.available() {
                return Err(ChangeError::Api(
                    ErrorBody::new(
                        ErrorCode::ConfirmationUnavailable,
                        format!(
                            "removing versions needs your answer on a terminal; run it in a terminal, or add --yes: \
                             {command}"
                        ),
                    )
                    .with_data(json!({"reason": "no-window", "command": command})),
                ));
            }
            let _busy = self.gate(ctx, Some(&command))?;
            let answer_word = match &target {
                Some((_, root, _)) => root
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned()),
                None => "all".to_owned(),
            };
            let facts = ShortenFacts {
                subject: display.clone(),
                days: now.days,
                size: per_store(now.max_mib),
                rows: touched
                    .iter()
                    .zip(&previews)
                    .filter(|(t, _)| t.shorter() && !t.file)
                    .map(|(t, r)| ShortenRow {
                        display_path: t.root.as_deref().map(|r| self.display(r)),
                        id: Some(t.id.clone()),
                        points: r.removed as u64,
                        size: devtab_log::size::human(r.removed_bytes),
                        removed: !t.added,
                    })
                    .chain(id.is_none().then(|| {
                        let files = touched.iter().zip(&previews).filter(|(t, _)| t.file);
                        ShortenRow {
                            display_path: None,
                            id: None,
                            points: files.clone().map(|(_, r)| r.removed as u64).sum(),
                            size: devtab_log::size::human(
                                files.map(|(_, r)| r.removed_bytes).sum(),
                            ),
                            removed: false,
                        }
                    }))
                    .collect(),
                reopened: reopen
                    .iter()
                    .filter_map(|t| t.root.as_deref().map(|r| self.display(r)))
                    .collect(),
                answer: answer_word,
            };
            let prompt = shorten_prompt(Origin::Terminal, &facts).map_err(|e| {
                ChangeError::Refused(format!("the folder cannot be shown to you: {}", e.0))
            })?;
            self.confirm_prompt(
                ctx,
                &Request {
                    origin: Origin::Terminal,
                    asked: Asked::ShortenHistory,
                    prompt,
                },
                &format!("history-keep:{}", id.as_deref().unwrap_or("all")),
                Some(&command),
            )?;
            by = "confirmed";
        }
        self.change(ctx, "history.keep", "devtab", |cfg| {
            apply(&mut cfg.history, id.as_deref(), c);
            Ok(())
        })?;
        // The copies, at once: the same pass as every hour, between two jobs of the history.
        let (mut removed_points, mut removed_bytes) = (0u64, 0u64);
        {
            let _turn = lock(&self.history_turn);
            for t in touched.iter().filter(|t| t.shorter()) {
                let r = if t.file {
                    retention::run(self, &t.id, t.after.keep())
                } else {
                    self.history.retain(self, &t.id, t.after.keep())
                };
                removed_points += r.removed as u64;
                removed_bytes += r.removed_bytes;
            }
        }
        // The server prunes its history only when it opens a project: the open ones with a shorter term, now.
        let server_running = self.server.status().state == ServerRunState::Running;
        let mut reopened = 0u32;
        let mut not_reopened = Vec::new();
        for t in reopen.iter().filter(|_| server_running) {
            let Some(entry) = lock(&self.config).project(&t.id).cloned() else {
                continue;
            };
            if !self.layer_allows(&entry) {
                let why = lock(&self.project_problems)
                    .get(&t.id)
                    .cloned()
                    .unwrap_or_default();
                not_reopened.push(HistoryNotReopened {
                    id: t.id.clone(),
                    display_path: self.display(&entry.root),
                    why,
                });
                continue;
            }
            if let Some(window) = devtab_server_client::Window::for_project(&t.id) {
                let _ = self
                    .server
                    .invoke(&window, &devtab_server_client::Command::CloseProject);
            }
            if self.open_project_as(&entry, Some(crate::snapshots::Opened::Reopened))
                == ProjectRunState::Open
            {
                reopened += 1;
            } else {
                not_reopened.push(HistoryNotReopened {
                    id: t.id.clone(),
                    display_path: self.display(&entry.root),
                    why: lock(&self.project_problems)
                        .get(&t.id)
                        .cloned()
                        .unwrap_or_else(|| "the server did not open it again".to_owned()),
                });
            }
        }
        self.journal.record_detail(
            "devtab",
            "history.keep",
            id.as_deref(),
            "ok",
            0,
            Some(json!({
                "scope": if id.is_some() { "project" } else { "all" },
                "days": now.days,
                "maxMib": now.max_mib,
                "reset": c.reset,
                "removedPoints": removed_points,
                "removedBytes": removed_bytes,
                "reopened": reopened,
                "by": by,
            })),
        );
        Ok(HistoryKept {
            id,
            display_path: display,
            keep: values(now),
            changed: true,
            no_own: false,
            shorter,
            removed_points,
            removed_bytes,
            reopened,
            not_reopened,
            server_running,
            layer_notes,
        })
    }

    /// `devtab history watch [own|server]`: who records the changes made outside the page, and how each added project
    /// is watched now; with `set`, writes `[history] watch` first (only `config.toml` changes).
    pub fn history_watch(&self, set: Option<HistoryWatch>) -> Result<HistoryWatchShown> {
        let (before, after, projects) = {
            let mut config = lock(&self.config);
            let before = config.history.watch;
            let after = set.unwrap_or(before);
            if after != before {
                let mut next = config.clone();
                next.history.watch = after;
                next.save(&self.layout).map_err(|e| {
                    ChangeError::Failed(format!("config.toml cannot be written: {e}"))
                })?;
                *config = next;
            }
            let projects: Vec<(String, PathBuf)> = config
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.root.clone()))
                .collect();
            (before, after, projects)
        };
        if after != before {
            // The watchers start or stop with the setting (`own`: the projects' own watching begins now).
            self.history.sync_watching(self);
        }
        let projects = projects
            .into_iter()
            .map(|(id, root)| HistoryWatchProject {
                display_path: self.display(&root),
                watching: self.history.watch_state(self, &id),
                id,
            })
            .collect();
        Ok(HistoryWatchShown {
            setting: after,
            default: HistoryWatch::default(),
            changed: after != before,
            projects,
        })
    }

    /// `companion.state.history`: the values of all projects and how many added projects have their own.
    pub fn history_keep_state(&self) -> devtab_companion_api::methods::HistoryKeepState {
        let config = lock(&self.config);
        let all = effective(&config.history, None).keep();
        devtab_companion_api::methods::HistoryKeepState {
            days: all.days,
            max_bytes: all.max_bytes,
            own_projects: u32::try_from(
                config
                    .projects
                    .iter()
                    .filter(|p| config.history.projects.contains_key(&p.id))
                    .count(),
            )
            .unwrap_or(u32::MAX),
        }
    }

    /// `devtab history status`: the values in effect, the room the history takes, every project (added, then
    /// removed) or one in more detail.
    pub fn history_status(&self, key: Option<&str>) -> Result<HistoryStatusShown> {
        let one = match key {
            Some(key) => Some(self.history_project(key)?),
            None => None,
        };
        let (history, projects): (HistorySection, Vec<(String, PathBuf, bool)>) = {
            let config = lock(&self.config);
            let all = config
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.root.clone(), false))
                .chain(
                    config
                        .removed
                        .iter()
                        .map(|r| (r.id.clone(), r.root.clone(), true)),
                )
                .collect();
            (config.history.clone(), all)
        };
        let projects = match one {
            Some((id, root, added)) => vec![(id, root, !added)],
            None => projects,
        };
        let detailed = key.is_some();
        let lines: Vec<HistoryStatusLine> = projects
            .into_iter()
            .map(|(id, root, removed)| self.status_line(&history, &id, &root, removed, detailed))
            .collect();
        let mut watching = HistoryWatchingCounts::default();
        for w in lines.iter().filter_map(|l| l.watching.as_ref()) {
            match w {
                ProjectWatching::Events { .. } => watching.events += 1,
                ProjectWatching::Polling { .. } => watching.polling += 1,
                ProjectWatching::Starting | ProjectWatching::NotWatched { .. } => {
                    watching.not_watched += 1;
                }
                ProjectWatching::Server => {}
            }
        }
        Ok(HistoryStatusShown {
            default_days: DEFAULT_DAYS,
            default_max_mib: DEFAULT_MAX_MIB,
            all: values(effective(&history, None)),
            used_bytes: self.snapshots.used_bytes(),
            budget_bytes: self.limits.snapshot_budget_bytes,
            free_bytes: crate::sys::free_bytes(&self.layout.root).ok(),
            floor_bytes: self.limits.disk_floor_bytes,
            watch: history.watch,
            watching,
            projects: lines,
        })
    }

    /// What `devtab history status <project>` says of the companion's own watching of an added project: its last
    /// check, today's counts, and since when the server's own history is no longer served.
    fn watch_detail(
        &self,
        history: &HistorySection,
        id: &str,
    ) -> (
        Option<HistoryLastCheck>,
        Option<HistoryWatchToday>,
        Option<u64>,
    ) {
        if history.watch != HistoryWatch::Own {
            return (None, None, None);
        }
        let watch = self.history.watch();
        let last_check = watch.last_check(id).map(|c| HistoryLastCheck {
            at_ms: c.at_ms,
            found: c.found,
            at_start: c.at_start,
        });
        let c = watch.counts(id, self.clock.now_ms());
        let today = HistoryWatchToday {
            kept: c.kept,
            unchanged: c.unchanged,
            left_out: c.left_out,
            no_text: c.no_text,
            no_room: c.no_room,
            failed: c.failed,
        };
        (last_check, Some(today), self.history.own_since(self, id))
    }

    fn status_line(
        &self,
        history: &HistorySection,
        id: &str,
        root: &Path,
        removed: bool,
        detailed: bool,
    ) -> HistoryStatusLine {
        let e = effective(history, Some(id));
        let server = crate::snapshots::purge::server_history_dirs(&self.layout.server_home(), root);
        let detail = detailed.then(|| {
            let points = self.snapshots.points(id);
            let relative = |p: &Path| {
                p.strip_prefix(&self.layout.root).map_or_else(
                    |_| self.display(p),
                    |r| format!("{}/", r.to_string_lossy().replace('\\', "/")),
                )
            };
            let (last_check, today, server_until_ms) = if removed {
                (None, None, None)
            } else {
                self.watch_detail(history, id)
            };
            HistoryStatusDetail {
                last_check,
                today,
                server_until_ms,
                versions: points.len() as u64,
                oldest_ms: points.iter().map(|p| p.time_ms).min(),
                copies_folder: relative(&self.layout.snapshots().join(id)),
                server_folders: server.iter().map(|d| relative(d)).collect(),
                layer_notes: if removed {
                    Vec::new()
                } else {
                    crate::policy::project_settings::history_differs(root, &e.keep())
                        .into_iter()
                        .map(|(key, value, ours)| HistoryLayerNote {
                            id: id.to_owned(),
                            display_path: self.display(root),
                            key: key.to_owned(),
                            value,
                            ours,
                        })
                        .collect()
                },
            }
        });
        HistoryStatusLine {
            id: id.to_owned(),
            display_path: self.display(root),
            removed,
            keep: values(e),
            copies_bytes: self.snapshots.project_bytes(id),
            server_bytes: server
                .iter()
                .map(|d| crate::snapshots::store::folder_bytes(d))
                .sum(),
            watching: (!removed).then(|| self.history.watch_state(self, id)),
            detail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_keeps_only_what_differs_from_the_level_below() {
        let mut h = HistorySection::default();
        let all = |days: Option<u32>, max_mib: Option<u32>, reset: bool| KeepChange {
            all: true,
            days,
            max_mib,
            reset,
            ..KeepChange::default()
        };
        assert!(apply(&mut h, None, &all(Some(10), None, false)));
        assert_eq!((h.days, h.max_mib), (Some(10), None));
        // The default for all projects is not written.
        apply(&mut h, None, &all(Some(5), Some(512), false));
        assert!(h.is_default());
        // A project's own: set, kept per value, taken back.
        let mine = |days, max_mib, reset| KeepChange {
            project: Some("p_abcdefgh23".into()),
            days,
            max_mib,
            reset,
            ..KeepChange::default()
        };
        assert!(apply(
            &mut h,
            Some("p_abcdefgh23"),
            &mine(Some(30), None, false)
        ));
        assert!(apply(
            &mut h,
            Some("p_abcdefgh23"),
            &mine(None, Some(256), false)
        ));
        assert_eq!(
            h.projects["p_abcdefgh23"],
            HistoryKeep {
                days: Some(30),
                max_mib: Some(256)
            }
        );
        assert!(apply(&mut h, Some("p_abcdefgh23"), &mine(None, None, true)));
        assert!(h.is_default());
        // Nothing of its own to take back.
        assert!(!apply(
            &mut h,
            Some("p_abcdefgh23"),
            &mine(None, None, true)
        ));
        assert_eq!(
            command_with_yes(Some("p_abcdefgh23"), &mine(Some(3), Some(256), false)),
            "devtab history keep --project p_abcdefgh23 --days 3 --size 256MiB --yes"
        );
        assert_eq!(
            command_with_yes(None, &all(None, None, true)),
            "devtab history keep --all --reset --yes"
        );
    }
}
