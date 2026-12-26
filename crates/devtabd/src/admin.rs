//! The command line's requests on `admin.sock`: status, list, add (read-only or writable), read-only, remove,
//! trusted folders, the environment (capture, show, path-add, keep), the history (purge, exclude, include, keep,
//! status, the labels: label, labels, relabel, unlabel, and the report),
//! push-allow, push-forget, resume-requests, pause and resume of writing, the terminal's position (status, set,
//! end; a raise only from a caller the system said is not sandboxed) and the mirror of `devtab run`, doctor (and its dry run of a project's
//! `pre-commit` hook), journal, open files (open, list, forget, policy), the person's secret names (list, add,
//! except), the browser an opening starts (detect, set,
//! show, open the page), what it does without a page and the system's
//! entries "Open With" and links (integrate: status, on, off), the scratches on disk (list, new, open), what the
//! menu bar program shows, stop. A raise for another folder than the caller's current one — which the system reports, not
//! the request — is confirmed on the caller's terminal (`confirm::TtyConfirmer`), or refused without one (§3.3, S2);
//! so is a purge of a project's history, and a shorter term of it that removes versions, unless `--yes` says the
//! person decided. `open` needs no confirmation: the
//! person chose the file (a sandboxed caller never reaches this socket).

use crate::api::history_marks;
use crate::changes::{Caller, ChangeError, Ctx, ProjectOutcome};
use crate::confirm::Confirmer;
use crate::dirs::mode;
use crate::open_files::{FileEntry, reason_name};
use crate::policy::classes;
use crate::profiles::{Holder, Thing};
use crate::state::{Supervisor, class_name, lock, state_name, via_name};
use crate::sys;
use devtab_companion_api::admin::{
    Added, AdminRequest, AdminResponse, Check, CommitCheck, EXIT_CODES, FilesForgotten,
    FilesPolicyShown, HistoryWatch, LineSeparator, LineSeparatorShown, LogShown, MIRROR_DATA_BYTES,
    MenuBarState, MirrorFrame, NotWatchedReason, Notice, OpenFileLine, PauseShown, PausedLine,
    ProjectLine, ProjectWatching, SecretFrom, SecretPattern, SecretsShown, ServerGit,
    ServerGitShown, Status, TerminalPosition, TerminalShown, mirror_title_ok,
};
use devtab_companion_api::methods::{FileMode, ServerRunState};
use devtab_companion_api::scratch::{
    ScratchDirShown, ScratchDirSource, ScratchListed, ScratchOpened,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

fn ok(value: impl serde::Serialize) -> AdminResponse {
    match serde_json::to_value(value) {
        Ok(result) => AdminResponse::Ok { result },
        Err(e) => AdminResponse::Error {
            code: "internal".into(),
            message: e.to_string(),
        },
    }
}

fn error(code: &str, message: impl Into<String>) -> AdminResponse {
    AdminResponse::Error {
        code: code.into(),
        message: message.into(),
    }
}

fn changed<T: serde::Serialize>(result: Result<T, ChangeError>) -> AdminResponse {
    match result {
        Ok(v) => ok(v),
        Err(e) => {
            let (code, message) = e.for_terminal();
            error(&code, message)
        }
    }
}

/// The journal's note of a label put, renamed or deleted from the terminal: the project and the mark's kind, never
/// its name.
fn marked_note(
    answer: &Result<devtab_companion_api::admin::HistoryMarked, ChangeError>,
) -> Option<(Option<String>, Option<String>, Value)> {
    answer
        .as_ref()
        .ok()
        .map(|m| (None, Some(m.id.clone()), json!({ "kind": m.mark.kind })))
}

pub fn run_state_name(state: ServerRunState) -> &'static str {
    match state {
        ServerRunState::Running => "running",
        ServerRunState::Restarting => "restarting",
        ServerRunState::Refused => "refused",
    }
}

/// Who is on the other end of `admin.sock`, as the system reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdminCaller {
    /// Its current folder.
    pub cwd: Option<PathBuf>,
    /// Whether it is sandboxed, as `peer::check` found it (`None`: the system cannot tell).
    pub sandboxed: Option<bool>,
}

/// Whether this caller may widen the terminal's position (`off → watch`, `off → allow`, `watch → allow`): only one
/// the system said is not sandboxed (`peer::terminal_allowed`). Narrowing it is always allowed.
pub fn may_raise_terminal(caller: &AdminCaller) -> bool {
    crate::peer::terminal_allowed(caller.sandboxed)
}

/// `profiles`: the ids the project was added to.
fn added(sup: &Supervisor, o: &ProjectOutcome, profiles: &[String]) -> Added {
    Added {
        id: o.id.clone(),
        class: class_name(o.class).into(),
        via: via_name(o.via).into(),
        new: o.new,
        display_path: sup.display(&o.root),
        location: o.location.clone(),
        changed: o.changed,
        profiles: sup.profiles.names(profiles),
        joined: sup.profiles.names(&o.joined),
    }
}

#[allow(clippy::too_many_lines)]
pub fn handle(
    sup: &Arc<Supervisor>,
    request: &AdminRequest,
    caller: &AdminCaller,
    confirmer: &dyn Confirmer,
) -> AdminResponse {
    let started = sup.clock.now_ms();
    let cancel = AtomicBool::new(false);
    let ctx = Ctx {
        caller: Caller::Terminal {
            cwd: caller.cwd.clone(),
        },
        confirmer,
        cancel: &cancel,
        profiles: Vec::new(),
    };
    // A line of the journal with more than the outcome: the open file or project, and a detail (never a path).
    let mut note: Option<(Option<String>, Option<String>, Value)> = None;
    let (name, answer) = match request {
        AdminRequest::Status => ("status", ok(status(sup))),
        AdminRequest::List => ("list", ok(list(sup))),
        AdminRequest::Add {
            path,
            write,
            profiles,
            ..
        } => (
            "add",
            changed(sup.target_profiles(profiles).and_then(|ids| {
                let ctx = Ctx {
                    caller: ctx.caller.clone(),
                    profiles: ids,
                    ..ctx
                };
                sup.terminal_add(Path::new(path), *write, &ctx)
                    .map(|o| added(sup, &o, &ctx.profiles))
            })),
        ),
        AdminRequest::ReadOnly { project } => (
            "read-only",
            changed(
                sup.lower(project, "read-only", &ctx)
                    .map(|o| added(sup, &o, &[])),
            ),
        ),
        AdminRequest::Remove { project, profile } => (
            "remove",
            changed(
                profile
                    .as_deref()
                    .map(|key| sup.profiles.find(key))
                    .transpose()
                    .and_then(|from| sup.remove(project, from.as_deref(), "remove", &ctx)),
            ),
        ),
        AdminRequest::ProfileList => ("profile-list", changed(sup.profile_lines())),
        AdminRequest::ProfileRename { profile, name } => {
            let answer = sup.profile_rename(profile, name);
            // The journal names a profile by its id, never its name.
            note = answer
                .as_ref()
                .ok()
                .map(|p| (None, None, json!({ "profile": p.id })));
            ("profile-rename", changed(answer))
        }
        AdminRequest::ProfileUse { profile, none } => {
            let answer = if profile.is_some() == *none {
                Err(ChangeError::Refused(
                    "name one browser profile, or none of them with --none".into(),
                ))
            } else {
                sup.profile_use(profile.as_deref())
            };
            note = answer.as_ref().ok().map(|p| {
                let id = p.as_ref().filter(|p| p.used).map(|p| p.id.clone());
                (None, None, json!({ "profile": id }))
            });
            ("profile-use", changed(answer))
        }
        AdminRequest::ProfileClear { profile } => {
            let answer = sup.profile_clear(profile);
            note = answer.as_ref().ok().map(|c| {
                (
                    None,
                    None,
                    json!({"profile": c.profile.id, "projects": c.projects.len(),
                           "scratches": c.scratches.len()}),
                )
            });
            ("profile-clear", changed(answer))
        }
        AdminRequest::Trust {
            path,
            name,
            mode,
            origin,
            ..
        } => (
            "trust",
            changed(sup.trust(Path::new(path), name.as_deref(), *mode, *origin, &ctx)),
        ),
        AdminRequest::TrustList => ("trust-list", ok(sup.trust_list())),
        AdminRequest::Untrust { location } => ("untrust", changed(sup.untrust(location, &ctx))),
        AdminRequest::EnvCapture => ("env-capture", changed(sup.capture_env(&ctx))),
        AdminRequest::EnvShow => ("env-show", ok(sup.env_shown())),
        AdminRequest::EnvPathAdd {
            folder,
            project,
            inside_project,
            remove,
            ..
        } => (
            "env-path-add",
            changed(sup.env_path_add(folder, project.as_deref(), *inside_project, *remove, &ctx)),
        ),
        AdminRequest::EnvKeep {
            name,
            value,
            project,
            remove,
            ..
        } => (
            "env-keep",
            changed(sup.env_keep(name, value.as_deref(), project.as_deref(), *remove, &ctx)),
        ),
        AdminRequest::DoctorCommit { project } => {
            ("doctor-commit", changed(doctor_commit(sup, project)))
        }
        AdminRequest::HistoryPurge { project, yes, .. } => (
            "history-purge",
            changed(sup.purge_history(project, &ctx, *yes)),
        ),
        AdminRequest::HistoryExclude { project, pattern } => (
            "history-exclude",
            changed(sup.history_exclude(project, pattern, false, &ctx)),
        ),
        AdminRequest::HistoryInclude { project, pattern } => (
            "history-include",
            changed(sup.history_exclude(project, pattern, true, &ctx)),
        ),
        AdminRequest::HistoryKeep {
            project,
            all,
            days,
            max_mib,
            reset,
            yes,
            ..
        } => (
            "history-keep",
            changed(sup.history_keep(
                &crate::history_keep::KeepChange {
                    project: project.clone(),
                    all: *all,
                    days: *days,
                    max_mib: *max_mib,
                    reset: *reset,
                    yes: *yes,
                },
                &ctx,
            )),
        ),
        AdminRequest::HistoryStatus { project } => (
            "history-status",
            changed(sup.history_status(project.as_deref())),
        ),
        AdminRequest::HistoryLabel { project, name } => {
            let answer = history_marks::terminal_label(sup, project, name);
            note = marked_note(&answer);
            ("history-label", changed(answer))
        }
        AdminRequest::HistoryLabels { project } => (
            "history-labels",
            changed(history_marks::terminal_labels(sup, project)),
        ),
        AdminRequest::HistoryRelabel {
            project,
            mark,
            name,
        } => {
            let answer = history_marks::terminal_relabel(sup, project, mark, name);
            note = marked_note(&answer);
            ("history-relabel", changed(answer))
        }
        AdminRequest::HistoryUnlabel { project, mark } => {
            let answer = history_marks::terminal_unlabel(sup, project, mark);
            note = marked_note(&answer);
            ("history-unlabel", changed(answer))
        }
        AdminRequest::HistoryWatch { set } => {
            let answer = sup.history_watch(*set);
            // The setting and whether it changed; never a project or a path.
            if let Ok(shown) = &answer {
                note = Some((
                    None,
                    None,
                    json!({ "watch": shown.setting.as_str(), "changed": shown.changed }),
                ));
            }
            ("history-watch", changed(answer))
        }
        AdminRequest::HistoryReport { project, reset } => {
            let answer = sup.history_report_shown(project.as_deref(), *reset);
            // A reset is journaled with how many projects' counts went; the report itself is a read.
            if let (true, Ok((_, cleared))) = (*reset, &answer) {
                note = Some((None, None, json!({ "projects": cleared })));
            }
            (
                if *reset {
                    "history-report-reset"
                } else {
                    "history-report"
                },
                changed(answer.map(|(shown, _)| shown)),
            )
        }
        AdminRequest::PushAllow { remote } => {
            let answer = push_allow(sup, caller, remote.as_deref());
            if let Ok(a) = &answer {
                note = Some((
                    None,
                    Some(a.id.clone()),
                    json!({"remote": crate::git::redact::redact(&a.remote), "changed": a.changed}),
                ));
            }
            ("push-allow", changed(answer))
        }
        AdminRequest::PushForget { remote } => {
            let answer = push_forget(sup, caller, remote.as_deref());
            if let Ok(f) = &answer {
                note = Some((
                    None,
                    Some(f.id.clone()),
                    json!({"forgotten": f.remotes.len()}),
                ));
            }
            ("push-forget", changed(answer))
        }
        AdminRequest::ResumeRequests => {
            sup.requests.resume();
            ("resume-requests", ok(json!({ "resumed": true })))
        }
        AdminRequest::Pause => {
            let switched = sup.pause_writes(crate::pause::PausedBy::Terminal);
            note = Some((
                None,
                None,
                json!({"by": "terminal", "changed": switched.changed, "kept": switched.warning.is_none()}),
            ));
            ("pause", ok(pause_shown(true, switched)))
        }
        AdminRequest::Resume => match sup.resume_writes() {
            Ok(switched) => {
                // Who had paused, and for how long (the line's own time is when writing came back on).
                let detail = switched.pause.map_or_else(
                    || json!({"changed": false}),
                    |p| {
                        json!({"changed": true, "pausedBy": p.by.as_str(),
                               "pausedMs": sup.clock.now_ms().saturating_sub(p.since_ms)})
                    },
                );
                note = Some((None, None, detail));
                ("resume", ok(pause_shown(false, switched)))
            }
            Err(message) => ("resume", error("failed", message)),
        },
        AdminRequest::TerminalLostAfter { after, via } => {
            let (answer, detail) = terminal_lost_after(sup, after, via.as_deref());
            note = Some((None, None, detail));
            ("terminal-lost-after", answer)
        }
        AdminRequest::TerminalStatus => {
            ("terminal-status", ok(terminal_shown(sup, false, 0, None)))
        }
        AdminRequest::TerminalSet { position, via } => {
            let (answer, detail) = terminal_set(sup, caller, *position, via.as_deref());
            note = Some((None, None, detail));
            ("terminal-set", answer)
        }
        AdminRequest::TerminalEnd {
            session,
            page,
            without_view,
        } => {
            let answer = if *without_view {
                Ok(sup
                    .terminals
                    .end_without_view(crate::terminal::EndedBy::Devtab))
            } else {
                terminal_end(sup, session.as_deref(), *page)
            };
            let ended = match &answer {
                Ok(n) => json!(n),
                Err(_) => json!(0),
            };
            note = Some((
                None,
                None,
                if *without_view {
                    json!({ "ended": ended, "withoutView": true })
                } else {
                    json!({ "ended": ended })
                },
            ));
            match answer {
                Ok(ended) => (
                    "terminal-end",
                    ok(devtab_companion_api::admin::TerminalEnded { ended }),
                ),
                Err(answer) => ("terminal-end", answer),
            }
        }
        // `sockets::admin_conn` gives the mirror its connection (`terminal_mirror`); one answer cannot carry it.
        AdminRequest::TerminalMirror { .. } => (
            "terminal-mirror",
            error(
                "invalid-params",
                "the mirror of devtab run needs a connection of its own",
            ),
        ),
        AdminRequest::TerminalReveal { notice } => {
            let revealed = terminal_reveal(sup, notice);
            note = Some((None, None, json!({ "revealed": revealed })));
            (
                "terminal-reveal",
                ok(devtab_companion_api::admin::TerminalRevealed { revealed }),
            )
        }
        AdminRequest::Doctor => ("doctor", ok(doctor(sup))),
        AdminRequest::Journal { lines } => ("journal", ok(sup.journal.tail((*lines).min(10_000)))),
        AdminRequest::LogStatus => ("log-status", log_shown(sup, false)),
        AdminRequest::LogReload => ("log-reload", log_shown(sup, true)),
        AdminRequest::Open {
            path,
            line,
            column,
            read_only,
        } => match sup.open_from_terminal(Path::new(path), *line, *column, *read_only) {
            Ok(o) => {
                note = Some((o.file, o.project, o.detail));
                ("open", ok(o.answer))
            }
            Err(e) => ("open", error(e.code.as_str(), e.message)),
        },
        AdminRequest::FilesList => ("files-list", ok(files_list(sup))),
        AdminRequest::FilesForget { file, all } => {
            let (answer, detail) = files_forget(sup, file.as_deref(), *all);
            note = Some((None, None, detail));
            ("files-forget", answer)
        }
        AdminRequest::FilesPolicy { executes } => {
            let answer = files_policy(sup, *executes);
            if let AdminResponse::Ok { result } = &answer {
                note = Some((None, None, result.clone()));
            }
            ("files-policy", answer)
        }
        AdminRequest::SecretsList => ("secrets-list", secrets(sup, None)),
        AdminRequest::SecretsAdd { pattern, remove }
        | AdminRequest::SecretsExcept { pattern, remove } => {
            let except = matches!(request, AdminRequest::SecretsExcept { .. });
            let answer = secrets(sup, Some((pattern, except, *remove)));
            // The journal counts the lists; it never names a pattern (one may name a project or a customer).
            let config = lock(&sup.config);
            note = Some((
                None,
                None,
                json!({"remove": remove, "changed": matches!(&answer, AdminResponse::Ok { result } if result["changed"] == true),
                       "names": config.secrets.names.len(), "except": config.secrets.except.len()}),
            ));
            drop(config);
            (
                if except {
                    "secrets-except"
                } else {
                    "secrets-add"
                },
                answer,
            )
        }
        AdminRequest::ServerGit { git } => {
            let answer = server_git(sup, *git);
            if let AdminResponse::Ok { result } = &answer {
                note = Some((None, None, result.clone()));
            }
            ("server-git", answer)
        }
        AdminRequest::ServerLineSeparator { line_separator } => {
            let answer = server_line_separator(sup, *line_separator);
            if let AdminResponse::Ok { result } = &answer {
                note = Some((None, None, result.clone()));
            }
            ("server-line-separator", answer)
        }
        AdminRequest::BrowserDetect => ("browser-detect", ok(sup.browser_detect())),
        AdminRequest::BrowserShow => ("browser-show", ok(sup.browser_shown(false, Vec::new()))),
        AdminRequest::ScratchList { profile } => {
            ("scratch-list", scratch_list(sup, profile.as_deref()))
        }
        AdminRequest::ScratchNew {
            open,
            language,
            profile,
        } => {
            let answer = scratch_new(sup, *open, language.as_deref(), profile.as_ref());
            if let AdminResponse::Ok { result } = &answer {
                note = Some((
                    None,
                    None,
                    json!({"scratch": result["scratch"]["scratch"]["id"],
                           "language": result["scratch"]["scratch"]["language"], "opened": result["opened"],
                           "claimed": result["claimed"]}),
                ));
            }
            ("scratch-new", answer)
        }
        AdminRequest::ScratchLanguages => (
            "scratch-languages",
            ok(sup.scratch_languages.shown(&sup.limits)),
        ),
        AdminRequest::ScratchOpen { scratch } => {
            let answer = scratch_open(sup, scratch);
            if let AdminResponse::Ok { result } = &answer {
                note = Some((
                    None,
                    None,
                    json!({"scratch": result["scratch"]["scratch"]["id"], "opened": result["opened"],
                           "claimed": result["claimed"]}),
                ));
            }
            ("scratch-open", answer)
        }
        AdminRequest::ScratchDir { dir, reset } => {
            let answer = scratch_dir(sup, dir.as_deref(), *reset);
            // The journal says what changed, never the folder.
            if let AdminResponse::Ok { result } = &answer {
                note = Some((
                    None,
                    None,
                    json!({"source": result["source"], "changed": result["changed"], "moved": result["moved"],
                           "movedDeleted": result["movedDeleted"],
                           "left": result["left"].as_array().map_or(0, Vec::len)}),
                ));
            }
            ("scratch-dir", answer)
        }
        AdminRequest::BrowserOpen => {
            let answer = match sup.open_page(None) {
                Ok(started) => ok(started),
                Err(problem) => error("not-started", problem.sentence()),
            };
            ("browser-open", answer)
        }
        AdminRequest::MenuBar => ("menu-bar", ok(menu_bar(sup))),
        // Served on its own connection (`sockets::admin_conn`), as `terminal-mirror` is.
        AdminRequest::FolderWindow => (
            "folder-window",
            error("invalid-params", "this request keeps its connection"),
        ),
        AdminRequest::BrowserSet {
            kind,
            path,
            profile,
            extension,
            reset,
        } => {
            // The journal names what was set, never a path or a profile's folder.
            note = Some((
                None,
                None,
                json!({"browser": kind.map(devtab_companion_api::admin::BrowserKind::as_str), "path": path.is_some(),
                       "profile": profile.is_some(), "extension": extension, "reset": reset}),
            ));
            let answer = match sup.browser_set(
                *kind,
                path.as_deref(),
                profile.as_deref(),
                *extension,
                *reset,
            ) {
                Ok(shown) => ok(shown),
                Err(crate::browser::SetRefused(code, message)) => error(code, message),
            };
            ("browser-set", answer)
        }
        AdminRequest::Integrate { when_closed } => {
            let answer = match sup.integrate(*when_closed) {
                Ok(shown) => {
                    note = Some((
                        None,
                        None,
                        json!({"whenClosed": shown.when_closed, "changed": shown.changed}),
                    ));
                    ok(shown)
                }
                Err(crate::browser::SetRefused(code, message)) => error(code, message),
            };
            ("integrate", answer)
        }
        AdminRequest::IntegrateStatus => (
            "integrate-status",
            ok(sup.integration_shown(Vec::new(), false)),
        ),
        AdminRequest::IntegrateOn {
            entry,
            types,
            no_extension,
            outside,
        } => {
            note = Some((
                None,
                None,
                json!({"entry": entry, "types": types.is_some(), "noExtension": no_extension,
                       "outside": outside}),
            ));
            let answer = match sup.integrate_on(*entry, types.as_deref(), *no_extension, *outside) {
                Ok(shown) => ok(shown),
                Err(crate::integration::Refused(code, message)) => error(code, message),
            };
            ("integrate-on", answer)
        }
        AdminRequest::IntegrateOff { entry } => {
            note = Some((None, None, json!({ "entry": entry })));
            let answer = match sup.integrate_off(*entry) {
                Ok(shown) => ok(shown),
                Err(crate::integration::Refused(code, message)) => error(code, message),
            };
            ("integrate-off", answer)
        }
        AdminRequest::IntegrateRefresh => {
            let shown = sup.integrate_refresh();
            note = Some((None, None, json!({ "copied": shown.done.len() })));
            ("integrate-refresh", ok(shown))
        }
        AdminRequest::UpdateCheck { via } => (
            "update-check",
            ok(sup.update_check_now(crate::update::Asker::via(via.as_deref()))),
        ),
        AdminRequest::Update { end_busy, via } => (
            "update",
            match sup.update_now(crate::update::Asker::via(via.as_deref()), *end_busy) {
                Ok(started) => ok(started),
                Err(refused) => error(refused.code(), refused.sentence()),
            },
        ),
        AdminRequest::UpdateStatus => ("update-status", ok(sup.update_shown())),
        AdminRequest::UpdateSet {
            mode,
            channel,
            source,
            via,
        } => (
            "update-set",
            match sup.update_set(
                *mode,
                channel.as_deref(),
                source.as_deref(),
                crate::update::Asker::via(via.as_deref()),
            ) {
                Ok(shown) => ok(shown),
                Err((code, message)) => error(&code, message),
            },
        ),
        AdminRequest::Stop => ("stop", ok(Value::Null)),
    };
    let outcome = match &answer {
        AdminResponse::Ok { .. } => "ok".to_owned(),
        AdminResponse::Error { code, .. } => code.clone(),
        AdminResponse::Confirm { .. } => "confirm".to_owned(),
    };
    let ms = sup.clock.now_ms().saturating_sub(started);
    // The menu bar program asks every few seconds and changes nothing: not journaled (each message it takes was
    // journaled when it was made, `browser.notify`); nor is a look at the terminal's position.
    // The update's requests write their own lines (`update-check`, `update-install`, `update-setting`, …), and its
    // status only reads.
    if matches!(
        request,
        AdminRequest::MenuBar
            | AdminRequest::TerminalStatus
            | AdminRequest::UpdateCheck { .. }
            | AdminRequest::Update { .. }
            | AdminRequest::UpdateStatus
            | AdminRequest::UpdateSet { .. }
    ) {
        return answer;
    }
    match note {
        Some((Some(file), _, detail)) => {
            sup.journal
                .record_file("devtab", name, Some(&file), &outcome, ms, Some(detail));
        }
        Some((None, project, detail)) => sup.journal.record_detail(
            "devtab",
            name,
            project.as_deref(),
            &outcome,
            ms,
            Some(detail),
        ),
        None => sup.journal.record("devtab", name, None, &outcome, ms),
    }
    answer
}

/// The rules a chosen scratches' folder is held to, with the projects added now.
fn scratch_dir_rules(sup: &Supervisor) -> crate::scratches::DirRules<'_> {
    crate::scratches::DirRules {
        home: &sup.layout.home,
        state: &sup.layout.root,
        default: sup.scratches.default_dir(),
        projects: lock(&sup.config)
            .projects
            .iter()
            .map(|p| p.root.clone())
            .collect(),
        uid: sys::uid(),
    }
}

/// What the person should know about the folder in effect: for a chosen one, the warnings of
/// `scratches::check_dir`, or why it would be refused now (a project added around it since).
fn scratch_dir_warnings(sup: &Supervisor) -> Vec<String> {
    if sup.scratches.source() == ScratchDirSource::Default {
        return Vec::new();
    }
    match crate::scratches::check_dir(&sup.scratches.dir(), &scratch_dir_rules(sup)) {
        Ok(checked) => checked.warnings,
        Err(refusal) => vec![format!(
            "{}; choose another with `devtab scratch dir`",
            refusal.sentence()
        )],
    }
}

/// `devtab scratch dir [<folder> | --default]` and the menu bar's settings window: the folder in effect, or a
/// change of it. A chosen folder passes `scratches::check_dir`; the folder is made (0700) before `config.toml` is
/// written, and the scratches move after it, so a failure leaves the setting and the scratches together.
fn scratch_dir(sup: &Supervisor, dir: Option<&str>, reset: bool) -> AdminResponse {
    use crate::scratches::{Moved, check_dir};
    if dir.is_some() && reset {
        return error("invalid-params", "a folder or --default, not both");
    }
    let default = sup.scratches.default_dir().to_path_buf();
    let wanted = if reset {
        Some((default.clone(), false, Vec::new()))
    } else if let Some(dir) = dir {
        match check_dir(Path::new(dir), &scratch_dir_rules(sup)) {
            Ok(c) if c.is_default => Some((default.clone(), false, c.warnings)),
            Ok(c) => Some((c.dir, true, c.warnings)),
            Err(refusal) => return error("invalid-folder", refusal.sentence()),
        }
    } else {
        None
    };
    let mut config = lock(&sup.config);
    let before = sup.scratches.dir();
    let mut moved = Moved::default();
    let mut changed = false;
    let warnings = match wanted {
        None => {
            drop(config);
            scratch_dir_warnings(sup)
        }
        Some((to, chosen, warnings)) => {
            let was_chosen = sup.scratches.source() == ScratchDirSource::Setting;
            if to != before || chosen != was_chosen {
                if let Err(e) = crate::scratches::Scratches::prepare(&to, chosen) {
                    return error("invalid-folder", format!("the folder cannot be used: {e}"));
                }
                let mut next = config.clone();
                next.scratches.dir = chosen.then(|| to.clone());
                if let Err(e) = next.save(&sup.layout) {
                    return error("failed", format!("config.toml cannot be written: {e}"));
                }
                match sup.scratches.switch(to, chosen) {
                    Ok(m) => moved = m,
                    Err(e) => {
                        let _ = config.save(&sup.layout);
                        return error("invalid-folder", format!("the folder cannot be used: {e}"));
                    }
                }
                *config = next;
                changed = true;
            }
            warnings
        }
    };
    if changed {
        // What moved is told to the pages (a copy across volumes is a new version); the watch follows the folder.
        sup.rescan_scratches();
        sup.scratch_events.poke();
    }
    let now = sup.scratches.dir();
    ok(ScratchDirShown {
        path: now.to_string_lossy().into_owned(),
        display_path: sup.display(&now),
        source: sup.scratches.source(),
        default_display_path: sup.display(&default),
        changed,
        moved: moved.moved,
        moved_deleted: moved.moved_deleted,
        left_in: (!moved.left.is_empty()).then(|| sup.display(&before)),
        left: moved.left,
        warnings,
    })
}

/// `devtab doctor`'s line about the browser profiles: how many, and where the next folder goes. A file that cannot be
/// read is among the companion's problems.
fn profile_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    let Ok(lines) = sup.profile_lines() else {
        return;
    };
    let detail = match lines.iter().find(|p| p.target) {
        None => "none yet: the first page that connects makes one".to_owned(),
        Some(p) => format!(
            "{} (`devtab profile list`); a folder added now goes to {}",
            lines.len(),
            p.name
        ),
    };
    checks.push(check("ok", "browser profiles", detail));
}

/// `devtab doctor`'s lines about the scratches on disk: the folder (where it comes from, its mode, what to know about
/// it), then how many, their bytes, where.
fn scratch_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    let limits = &sup.limits;
    let dir = sup.scratches.dir();
    let at = sup.display(&dir);
    let source = sup.scratches.source();
    // The count first: it makes the folder if it is not there.
    let usage = sup.scratches.usage();
    let from = format!("{}: {at}", source.words());
    match (mode(&dir), source) {
        (Some(0o700), _) => checks.push(check("ok", "scratches folder", format!("700, {from}"))),
        (Some(m), ScratchDirSource::Default) => checks.push(check(
            "fail",
            "scratches folder",
            format!("mode {m:o}, expected 700, {from}"),
        )),
        // A chosen folder's mode is the person's; its warning comes from the rules below.
        (Some(m), ScratchDirSource::Setting) => {
            checks.push(check("ok", "scratches folder", format!("{m:o}, {from}")));
        }
        (None, _) => checks.push(check(
            "fail",
            "scratches folder",
            format!("missing, {from}"),
        )),
    }
    for warning in scratch_dir_warnings(sup) {
        checks.push(check("warn", "scratches folder", warning));
    }
    match usage {
        Ok((n, bytes)) => {
            let level = if n as u64 >= limits.max_scratches {
                "warn"
            } else {
                "ok"
            };
            checks.push(check(
                level,
                "scratches",
                format!(
                    "{n} of at most {} on disk, {bytes} bytes, in {at} (deleted ones in its .deleted folder)",
                    limits.max_scratches
                ),
            ));
        }
        Err(e) => checks.push(check(
            "fail",
            "scratches",
            format!(
                "{at} cannot be used ({e}): the page keeps its scratches in the browser instead"
            ),
        )),
    }
}

fn scratch_listed(sup: &Supervisor, entry: crate::scratches::Entry) -> ScratchListed {
    ScratchListed {
        display_path: sup.display(&entry.path),
        profiles: sup
            .profiles
            .names(&sup.profiles.holders(Thing::Scratch, &entry.summary.id)),
        scratch: entry.summary,
    }
}

fn scratch_refused(e: crate::scratches::Refused, limit: u64) -> AdminResponse {
    use crate::scratches::Refused;
    match e {
        Refused::NotFound => error(
            "not-found",
            "no such scratch: `devtab scratch list` shows their ids",
        ),
        Refused::TooMany => error(
            "too-many-scratches",
            format!("the companion keeps {limit} scratches at most: delete one on the page first"),
        ),
        Refused::Conflict(_) => error("conflict", "the scratch changed meanwhile; try again"),
        Refused::Io(e) => error(
            "internal",
            format!("the scratches' folder could not be used: {e}"),
        ),
    }
}

/// `devtab scratch list`: every scratch, or those of one browser profile.
fn scratch_list(sup: &Supervisor, profile: Option<&str>) -> AdminResponse {
    let holder = match profile.map(|key| sup.profiles.find(key)).transpose() {
        Ok(id) => id.map_or(Holder::Everyone, Holder::Of),
        Err(e) => return changed(Err::<(), _>(e)),
    };
    match sup.scratches_seen(&holder) {
        Ok(all) => ok(all
            .into_iter()
            .map(|e| scratch_listed(sup, e))
            .collect::<Vec<_>>()),
        Err(e) => scratch_refused(e.into(), sup.limits.max_scratches),
    }
}

/// Shows the scratch when asked: in a connected page that claims scratches, else in the browser started on it
/// (`Supervisor::show_scratch`); the scratch stays whatever the page or the browser does.
fn scratch_opened(sup: &Supervisor, entry: crate::scratches::Entry, open: bool) -> ScratchOpened {
    use crate::open_files::ScratchShown;
    let shown = open.then(|| sup.show_scratch(&entry.summary.id));
    let (opened, claimed, problem) = match shown {
        None => (false, false, None),
        Some(ScratchShown::Claimed) => (true, true, None),
        Some(ScratchShown::Started(Ok(_))) => (true, false, None),
        Some(ScratchShown::Started(Err(problem))) => (false, false, Some(problem.sentence())),
    };
    ScratchOpened {
        scratch: scratch_listed(sup, entry),
        opened,
        claimed,
        problem,
    }
}

/// `devtab scratch new` and the menu bar's "New Scratch…": an empty scratch in `language` (plain text without
/// one) and in a browser profile (`profile`, else the one in effect), then a page of that profile on it. The person
/// asked, so the pause of writing (which stops the page) does not stop it. A
/// language is any id `scratch.write` takes (D34: the page's editor decides which it has), not only the ones of the
/// list the companion keeps.
fn scratch_new(
    sup: &Supervisor,
    open: bool,
    language: Option<&str>,
    profile: Option<&String>,
) -> AdminResponse {
    let language = language.unwrap_or(devtab_companion_api::scratch::DEFAULT_LANGUAGE);
    if !devtab_companion_api::scratch::valid_language(language) {
        return error(
            "invalid-params",
            format!(
                "`{}` is not a language id: a lowercase word such as `python` (`devtab scratch languages` lists them)",
                language.escape_debug()
            ),
        );
    }
    let profiles = match sup.target_profiles(profile.map_or(&[], std::slice::from_ref)) {
        Ok(ids) => ids,
        Err(e) => return changed(Err::<(), _>(e)),
    };
    let limit = sup.limits.max_scratches;
    match sup.scratch_made(&profiles, || {
        sup.scratches
            .create_new(language, limit, sup.clock.now_ms())
    }) {
        Ok(entry) => {
            // Told before the page is asked to show it: the page's copy knows the scratch when the opening comes.
            sup.scratch_saw(&entry.summary);
            ok(scratch_opened(sup, entry, open))
        }
        Err(e) => scratch_refused(e, limit),
    }
}

/// `devtab scratch open <id>`.
fn scratch_open(sup: &Supervisor, id: &str) -> AdminResponse {
    match sup.scratches.find(id) {
        Ok(entry) => ok(scratch_opened(sup, entry, true)),
        Err(e) => scratch_refused(e, sup.limits.max_scratches),
    }
}

/// "by the page 5 min ago", for `devtab doctor`.
pub fn paused_words(p: crate::pause::Paused, now_ms: u64) -> String {
    let by = match p.by {
        crate::pause::PausedBy::Browser => "by the page",
        crate::pause::PausedBy::Terminal => "by `devtab pause`",
    };
    if p.since_ms == 0 {
        return format!("{by} (pause.json could not be read)");
    }
    let s = now_ms.saturating_sub(p.since_ms) / 1000;
    let ago = match s {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    };
    format!("{by}, {ago}")
}

fn paused_line(p: crate::pause::Paused) -> PausedLine {
    PausedLine {
        since_ms: p.since_ms,
        by: p.by.as_str().to_owned(),
    }
}

fn pause_shown(paused: bool, s: crate::pause::Switched) -> PauseShown {
    PauseShown {
        paused,
        changed: s.changed,
        pause: s.pause.map(paused_line),
        warning: s.warning,
    }
}

/// The message of `terminal-unsafe-peer`: a raise of the terminal's position from a caller whose sandboxing the
/// system cannot tell.
pub const TERMINAL_UNSAFE_PEER: &str = "the companion cannot tell whether this process is sandboxed, so it may not allow the terminal; see devtab doctor";

/// The answer of `terminal-status` and `terminal-set`: the position as it is now, whether this request moved it, the
/// sessions it ended.
fn terminal_shown(
    sup: &Supervisor,
    changed: bool,
    ended: u32,
    warning: Option<String>,
) -> TerminalShown {
    let chosen = sup.terminal_switch.current();
    let sessions = sup
        .terminals
        .list()
        .into_iter()
        .map(|s| devtab_companion_api::admin::TerminalSessionLine {
            session: s.session,
            origin: s.origin.to_owned(),
            state: s.state.to_owned(),
            code: s.code,
            title: s.title,
            columns: s.columns,
            rows: s.rows,
            started_ms: s.started_ms,
            viewers: s.viewers,
            busy: s.busy,
            without_view_since_ms: s.without_view.map(|w| w.since_wall_ms),
            ends_at_ms: s.ends_at_ms,
        })
        .collect();
    let lost = sup.terminal_lost.current();
    TerminalShown {
        position: chosen.position,
        since_ms: chosen.since_ms,
        by: chosen.by.as_str().to_owned(),
        changed,
        ended,
        sessions,
        warning,
        lost_after: Some(devtab_companion_api::admin::LostAfterShown {
            after: lost.lost_after,
            since_ms: lost.since_ms,
            by: lost.by.as_str().to_owned(),
        }),
    }
}

/// `devtab terminal lost-after <15m|1h|8h|24h|1w|never>` and the menu bar's submenu: anyone may change it (it
/// guards nothing; the page may too). The answer and the journal's detail (`via` as in `terminal-set`).
fn terminal_lost_after(sup: &Supervisor, after: &str, via: Option<&str>) -> (AdminResponse, Value) {
    use crate::terminal::switch::SetBy;
    let by = if via == Some("menu-bar") {
        SetBy::MenuBar
    } else {
        SetBy::Terminal
    };
    let Some(choice) = crate::terminal::lost::LostAfter::parse(after) else {
        return (
            error(
                "invalid-params",
                format!(
                    "sessions without a view end after one of {}",
                    devtab_companion_api::admin::LOST_AFTER_WORDS.replace('|', ", ")
                ),
            ),
            json!({"via": by.as_str(), "changed": false}),
        );
    };
    let s = sup.set_terminal_lost_after(choice, by);
    let detail = json!({"before": s.before.word(), "after": s.after.word(), "via": by.as_str(),
                        "changed": s.changed, "kept": s.warning.is_none()});
    (
        ok(devtab_companion_api::admin::LostAfterSet {
            after: s.after,
            changed: s.changed,
            warning: s.warning,
        }),
        detail,
    )
}

/// The message of `session-read-only` on `admin.sock`.
pub const TERMINAL_SESSION_READ_ONLY: &str =
    "the session runs in a terminal with devtab run: end it there";

/// `devtab terminal end <id> | --page` and the menu bar's End Page Sessions: how many sessions it ended. A session
/// that is not there, or ended already, counts 0; a person's own (`devtab run`) is refused.
fn terminal_end(sup: &Supervisor, session: Option<&str>, page: bool) -> Result<u32, AdminResponse> {
    use crate::terminal::{EndedBy, TermError};
    if page {
        return Ok(sup.terminals.end_page_sessions(EndedBy::Devtab));
    }
    let Some(session) = session else {
        return Ok(0);
    };
    match sup.terminals.end_as(session, EndedBy::Devtab) {
        Ok(true) => Ok(1),
        Ok(false) | Err(TermError::SessionGone(_)) => Ok(0),
        Err(TermError::ReadOnly(_)) => Err(error("session-read-only", TERMINAL_SESSION_READ_ONLY)),
        Err(e) => Err(error("failed", e.to_string())),
    }
}

/// The message of `terminal-not-allowed` for `devtab run` when the terminal is off.
pub const TERMINAL_MIRROR_OFF: &str = "the terminal is off on this computer; devtab run is shown at `watch` or `allow` (`devtab terminal watch`)";

/// The message of `terminal-unsafe-peer` for `devtab run`.
pub const TERMINAL_MIRROR_UNSAFE_PEER: &str = "the companion cannot tell whether this process is sandboxed, so it does not show its sessions; see devtab doctor";

/// The largest frame on a mirror.
const MIRROR_FRAME_BYTES: usize = 1 << 20;

/// How long one wait of the mirror's reader lasts before it looks whether the companion closed the mirror.
const MIRROR_READ_TURN: std::time::Duration = std::time::Duration::from_millis(200);

/// A reader that waits out read timeouts: a `TimedOut` or `WouldBlock` is tried again, so a frame's bytes already read
/// are never lost, until `closing` is set; then it gives the end of the stream (inside a frame `read_frame` makes that
/// an error, which ends the mirror all the same). Windows needs it: a `shutdown` there does not wake a `recv` on the
/// same socket.
struct PatientReader<'a, R> {
    inner: &'a mut R,
    closing: &'a std::sync::atomic::AtomicBool,
}

impl<R: std::io::Read> std::io::Read for PatientReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.closing.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(0);
            }
            match self.inner.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) => {}
                other => return other,
            }
        }
    }
}

/// `devtab run`'s mirror (`terminal-mirror`) on its own connection: the checks, the `ok` answer with the session,
/// then the frames of `devtab` until `exit` or the end of the connection. A frame above 1 MiB or not a
/// [`MirrorFrame`] closes the connection; a session whose mirror ends without `exit`, or with a code outside
/// [`EXIT_CODES`], exited with no code. When the
/// companion closes the mirror (the terminal turned off, a stop), `devtab` gets one `closed` frame and the connection
/// ends.
pub fn terminal_mirror(
    sup: &Arc<Supervisor>,
    request: (&str, u16, u16),
    caller: &AdminCaller,
    mut stream: sys::UnixStream,
) {
    use devtab_companion_api::frames::{read_frame, write_frame};
    let (title, columns, rows) = request;
    let started = sup.clock.now_ms();
    let answer = |stream: &mut sys::UnixStream, response: &AdminResponse| {
        serde_json::to_vec(response)
            .is_ok_and(|bytes| write_frame(stream, &bytes, MIRROR_FRAME_BYTES).is_ok())
    };
    let opened = open_mirror(sup, title, columns, rows, caller);
    let ms = sup.clock.now_ms().saturating_sub(started);
    let mirror = match opened {
        Ok(mirror) => Arc::new(mirror),
        Err(response) => {
            if let AdminResponse::Error { code, .. } = &response {
                sup.journal
                    .record("devtab", "terminal-mirror", None, code, ms);
            }
            answer(&mut stream, &response);
            return;
        }
    };
    sup.journal.record_detail(
        "devtab",
        "terminal-mirror",
        None,
        "ok",
        ms,
        Some(json!({ "session": mirror.id() })),
    );
    let opened = ok(devtab_companion_api::admin::MirrorOpened {
        session: mirror.id().to_owned(),
    });
    if !answer(&mut stream, &opened) {
        mirror.exit(None);
        return;
    }
    // On Windows a `shutdown` does not wake a `recv` blocked on the same socket (the peer still sees the end), so the
    // reader waits in short turns and looks at `closing` between them; see `PatientReader`.
    let closing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _ = stream.set_read_timeout(Some(MIRROR_READ_TURN));
    let watcher = stream.try_clone().ok().and_then(|mut closer| {
        let mirror = mirror.clone();
        let closing = closing.clone();
        std::thread::Builder::new()
            .name("devtabd-mirror-close".into())
            .spawn(move || {
                let Some(why) = mirror.wait_closed() else {
                    return;
                };
                let reason = match why {
                    crate::terminal::MirrorClosed::Position => "position",
                    crate::terminal::MirrorClosed::Ended => "ended",
                };
                let frame = devtab_companion_api::admin::MirrorClosed::Closed {
                    reason: reason.into(),
                };
                if let Ok(bytes) = serde_json::to_vec(&frame) {
                    let _ = write_frame(&mut closer, &bytes, MIRROR_FRAME_BYTES);
                }
                closing.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = closer.shutdown(std::net::Shutdown::Both);
            })
            .ok()
    });
    let limits = sup.terminals.limits();
    let mut reader = PatientReader {
        inner: &mut stream,
        closing: &closing,
    };
    let code = loop {
        let Ok(Some(bytes)) = read_frame(&mut reader, MIRROR_FRAME_BYTES) else {
            break None;
        };
        match serde_json::from_slice::<MirrorFrame>(&bytes) {
            Ok(MirrorFrame::Output { data }) => match devtab_companion_api::base64::decode(&data) {
                Some(bytes) if bytes.len() <= MIRROR_DATA_BYTES => mirror.push(&bytes),
                _ => break None,
            },
            Ok(MirrorFrame::Resize { columns, rows }) => mirror.resize(
                columns.clamp(2, limits.max_columns),
                rows.clamp(1, limits.max_rows),
            ),
            Ok(MirrorFrame::Gap { bytes }) => mirror.gap(bytes),
            // A code no system gives is no code.
            Ok(MirrorFrame::Exit { code }) => break code.filter(|c| EXIT_CODES.contains(c)),
            Err(_) => break None,
        }
    };
    mirror.exit(code);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    if let Some(watcher) = watcher {
        let _ = watcher.join();
    }
}

/// The checks of `terminal-mirror`, then the mirror: the terminal not off, a caller the system said is not sandboxed,
/// a title of 1 to 64 characters without control characters; a size beyond the limits is cut to them.
fn open_mirror(
    sup: &Supervisor,
    title: &str,
    columns: u16,
    rows: u16,
    caller: &AdminCaller,
) -> Result<crate::terminal::Mirror, AdminResponse> {
    use crate::terminal::TermError;
    if sup.terminal_switch.current().position == TerminalPosition::Off {
        return Err(error("terminal-not-allowed", TERMINAL_MIRROR_OFF));
    }
    if !crate::peer::terminal_allowed(caller.sandboxed) {
        return Err(error("terminal-unsafe-peer", TERMINAL_MIRROR_UNSAFE_PEER));
    }
    if !mirror_title_ok(title) {
        return Err(error(
            "invalid-params",
            "a session's title is 1 to 64 characters without control characters",
        ));
    }
    let limits = sup.terminals.limits();
    let (columns, rows) = (
        columns.clamp(2, limits.max_columns),
        rows.clamp(1, limits.max_rows),
    );
    sup.terminals
        .add_mirror(title.to_owned(), columns, rows)
        .map_err(|e| match e {
            TermError::TooMany { limit, .. } => error(
                "too-many-sessions",
                format!("the companion already shows {limit} terminal sessions, its limit"),
            ),
            e => error("failed", e.to_string()),
        })
}

/// `devtab terminal off|watch|allow` and the menu bar's items: a raise only for a caller the system said is not
/// sandboxed (`may_raise_terminal`), a lowering always. The answer and the journal's detail (`via`: who asked, by
/// the request's own word for the menu bar).
fn terminal_set(
    sup: &Supervisor,
    caller: &AdminCaller,
    position: TerminalPosition,
    via: Option<&str>,
) -> (AdminResponse, Value) {
    use crate::terminal::switch::SetBy;
    let by = if via == Some("menu-bar") {
        SetBy::MenuBar
    } else {
        SetBy::Terminal
    };
    match sup.set_terminal_position(position, by, may_raise_terminal(caller)) {
        Ok(s) => {
            let detail = json!({"before": s.before.as_str(), "after": s.after.as_str(), "via": by.as_str(),
                                "changed": s.changed, "kept": s.warning.is_none(), "ended": s.ended});
            (
                ok(terminal_shown(sup, s.changed, s.ended, s.warning)),
                detail,
            )
        }
        Err(s) => (
            error("terminal-unsafe-peer", TERMINAL_UNSAFE_PEER),
            json!({"before": s.before.as_str(), "after": s.after.as_str(), "asked": position.as_str(),
                   "via": by.as_str(), "changed": false}),
        ),
    }
}

fn mode_word(mode: FileMode) -> &'static str {
    match mode {
        FileMode::Edit => "edit",
        FileMode::Read => "read",
    }
}

fn file_line(sup: &Supervisor, f: &FileEntry) -> OpenFileLine {
    let (mode, reason) = sup.file_mode(f);
    OpenFileLine {
        id: f.id.clone(),
        display_path: sup.display(&f.path),
        mode: mode_word(mode).into(),
        reason: reason.map(|r| reason_name(r).to_owned()),
        executes: f.executes,
        via: crate::open_files::via_name(f.via).into(),
        opened_ms: f.opened_ms,
    }
}

/// `devtab files list`.
fn files_list(sup: &Supervisor) -> Vec<OpenFileLine> {
    sup.open_file_list()
        .iter()
        .map(|f| file_line(sup, f))
        .collect()
}

/// `devtab files forget <path or id> | --all`: the answer and the journal's detail.
fn files_forget(sup: &Supervisor, key: Option<&str>, all: bool) -> (AdminResponse, Value) {
    let canonical = key.and_then(|k| devtab_companion_api::platform::canonicalize(k).ok());
    let matches = |f: &FileEntry| {
        all || key.is_some_and(|k| {
            f.id == k || f.path == Path::new(k) || canonical.as_ref().is_some_and(|c| *c == f.path)
        })
    };
    let gone = sup.forget_open_files("devtab", "terminal", matches);
    let detail = json!({"files": gone.len()});
    if gone.is_empty() && !all {
        return (
            error(
                "not-found",
                "no such open file; `devtab files list` shows the open files",
            ),
            detail,
        );
    }
    (
        ok(FilesForgotten {
            forgotten: gone.iter().map(|f| sup.display(&f.path)).collect(),
        }),
        detail,
    )
}

/// `devtab files policy [--executes edit|read]`.
fn files_policy(sup: &Supervisor, executes: Option<FileMode>) -> AdminResponse {
    let mut config = lock(&sup.config);
    let before = config.files.executes;
    let after = executes.unwrap_or(before);
    if after != before {
        let mut next = config.clone();
        next.files.executes = after;
        if let Err(e) = next.save(&sup.layout) {
            return error("failed", format!("config.toml cannot be written: {e}"));
        }
        *config = next;
    }
    ok(FilesPolicyShown {
        executes: mode_word(config.files.in_effect()).into(),
        changed: after != before,
    })
}

/// The effective list of secret names in the order `devtab secrets list` prints it.
fn secrets_shown(section: &crate::config::SecretsSection, changed: bool) -> SecretsShown {
    use crate::policy::secrets::{NOT_SECRET_NAMES, SECRET_NAMES, unsecrets};
    let line = |pattern: &str, from: SecretFrom, unsecrets: Vec<String>| SecretPattern {
        pattern: pattern.to_owned(),
        from,
        unsecrets,
    };
    let mut patterns: Vec<SecretPattern> = SECRET_NAMES
        .iter()
        .map(|p| line(p, SecretFrom::BuiltIn, Vec::new()))
        .collect();
    patterns.extend(
        NOT_SECRET_NAMES
            .iter()
            .map(|p| line(p, SecretFrom::BuiltInException, Vec::new())),
    );
    patterns.extend(
        section
            .names
            .iter()
            .map(|p| line(p, SecretFrom::Yours, Vec::new())),
    );
    patterns.extend(section.except.iter().map(|p| {
        let taken = unsecrets(p).into_iter().map(str::to_owned).collect();
        line(p, SecretFrom::YourException, taken)
    }));
    SecretsShown { patterns, changed }
}

/// `devtab secrets list|add|except`: shows the effective list, or adds a pattern to (or with `remove` takes one from)
/// the person's own secret names (`except` false) or exceptions (`except` true). The page has no method for it.
fn secrets(sup: &Supervisor, change: Option<(&str, bool, bool)>) -> AdminResponse {
    use crate::policy::fold::fold;
    use crate::policy::secrets::{MAX_PATTERNS, NOT_SECRET_NAMES, SECRET_NAMES, check_pattern};
    let mut config = lock(&sup.config);
    let Some((raw, except, remove)) = change else {
        return ok(secrets_shown(&config.secrets, false));
    };
    let pattern = match check_pattern(raw) {
        Ok(p) => p,
        Err(e) => return error("invalid", format!("`{}` is refused: {}", raw.trim(), e.0)),
    };
    let folded = fold(&pattern);
    let same = |p: &String| fold(p) == folded;
    let quoted = shell_quote(&pattern);
    let mut next = config.clone();
    let (list, other, built_in, this, that) = if except {
        (
            &mut next.secrets.except,
            &next.secrets.names,
            NOT_SECRET_NAMES,
            "exceptions",
            "patterns",
        )
    } else {
        (
            &mut next.secrets.names,
            &next.secrets.except,
            SECRET_NAMES,
            "patterns",
            "exceptions",
        )
    };
    if remove {
        if !list.iter().any(same) {
            let why = match (built_in.contains(&folded.as_str()), except) {
                (true, false) => format!(
                    "`{pattern}` is a built-in secret pattern and cannot be removed; \
                     `devtab secrets except {quoted}` makes the names it matches not secret"
                ),
                (true, true) => format!(
                    "`{pattern}` is a built-in exception and cannot be removed; \
                     `devtab secrets add {quoted}` makes it a secret again"
                ),
                (false, _) => format!(
                    "`{pattern}` is not one of your {this}; `devtab secrets list` shows them"
                ),
            };
            return error("not-found", why);
        }
        list.retain(|p| !same(p));
    } else if !list.iter().any(same) {
        if other.iter().any(same) {
            let (command, flag) = if except {
                ("add", "--remove ")
            } else {
                ("except", "--remove ")
            };
            return error(
                "invalid",
                format!(
                    "`{pattern}` is one of your {that}; take it back first with `devtab secrets {command} {flag}{quoted}`"
                ),
            );
        }
        if built_in.contains(&folded.as_str()) {
            return ok(secrets_shown(&config.secrets, false));
        }
        if list.len() >= MAX_PATTERNS {
            return error(
                "invalid",
                format!(
                    "you have {MAX_PATTERNS} {this} already, the most there can be; remove one first"
                ),
            );
        }
        list.push(pattern);
    }
    let changed = next != *config;
    if changed {
        if let Err(e) = next.save(&sup.layout) {
            return error("failed", format!("config.toml cannot be written: {e}"));
        }
        *config = next;
    }
    ok(secrets_shown(&config.secrets, changed))
}

/// A pattern as the person would type it again in a terminal of this system; `<pattern>` when it cannot be written
/// for its shells (a `"` on Windows).
fn shell_quote(pattern: &str) -> String {
    devtab_companion_api::command::Form::HERE
        .word(pattern)
        .unwrap_or_else(|| "<pattern>".to_owned())
}

/// `devtab server git [--use devtab-git|direct]`: writes `[server] git`; this process keeps what it started with.
fn server_git(sup: &Supervisor, git: Option<ServerGit>) -> AdminResponse {
    let mut config = lock(&sup.config);
    let before = config.server.git;
    let after = git.unwrap_or(before);
    if after != before {
        let mut next = config.clone();
        next.server.git = after;
        if let Err(e) = next.save(&sup.layout) {
            return error("failed", format!("config.toml cannot be written: {e}"));
        }
        *config = next;
    }
    let start = sup.server_git();
    ok(ServerGitShown {
        setting: after,
        running: start.as_ref().map(|g| g.way),
        problem: start.and_then(|g| g.problem),
        changed: after != before,
    })
}

/// `devtab server line-separator [--use lf|crlf|system]`: writes `[server] line_separator`; the running server keeps
/// the line ends it was started with (its settings are written once, when it starts).
fn server_line_separator(sup: &Supervisor, value: Option<LineSeparator>) -> AdminResponse {
    let mut config = lock(&sup.config);
    let before = config.server.line_separator;
    let after = value.unwrap_or(before);
    if after != before {
        let mut next = config.clone();
        next.server.line_separator = after;
        if let Err(e) = next.save(&sup.layout) {
            return error("failed", format!("config.toml cannot be written: {e}"));
        }
        *config = next;
    }
    ok(LineSeparatorShown {
        setting: after,
        before,
        running: sup.server_line_separator(),
        changed: after != before,
    })
}

/// The line ends a setting gives new files here, in words: `LF`, `CRLF`, or either with `system` named.
fn line_ends_words(setting: LineSeparator) -> String {
    let ends = crate::new_line_ends(setting).as_str().to_ascii_uppercase();
    match setting {
        LineSeparator::System => format!("{ends} (the system's)"),
        _ => ends,
    }
}

/// `devtab doctor --commit`: runs the project's `pre-commit` hook the way a commit would — the composed
/// environment, a temporary index holding HEAD in `GIT_INDEX_FILE`, its own process group, the commit's time limit —
/// and reports what it printed and, when it could not find a program, which. Only in a writable project: in a
/// read-only one the companion runs nothing.
/// The writable project whose folder holds the caller's current folder (the deepest one).
fn project_here(
    sup: &Supervisor,
    caller: &AdminCaller,
    command: &str,
) -> Result<crate::state::ProjectCtx, ChangeError> {
    use devtab_companion_api::methods::ProjectClass;
    let cwd = caller
        .cwd
        .as_deref()
        .and_then(|c| devtab_companion_api::platform::canonicalize(c).ok());
    let id = cwd.and_then(|cwd| {
        lock(&sup.config)
            .projects
            .iter()
            .filter(|p| cwd.starts_with(&p.root))
            .max_by_key(|p| p.root.components().count())
            .map(|p| p.id.clone())
    });
    let Some(id) = id else {
        return Err(ChangeError::Refused(format!(
            "the current folder is not in a project the companion has; run it in the project's folder: cd <project> \
             && devtab {command}"
        )));
    };
    let project = sup.project(&id).map_err(ChangeError::Api)?;
    if project.class != ProjectClass::Mine {
        return Err(ChangeError::Refused(
            "the project is read-only (view): the page cannot push from it; `devtab add --write` in its folder makes \
             it writable"
                .into(),
        ));
    }
    Ok(project)
}

/// `devtab push-allow [remote]`: the page may push the project of the current folder to the remote at its push
/// address as it is now (the remote a push of the current branch goes to, when none is named).
fn push_allow(
    sup: &Arc<Supervisor>,
    caller: &AdminCaller,
    remote: Option<&str>,
) -> Result<devtab_companion_api::admin::PushAllowed, ChangeError> {
    use crate::git::push;
    let project = project_here(sup, caller, "push-allow")?;
    let (git, _) = sup.git_for(&project).map_err(ChangeError::Api)?;
    let failed = |_| ChangeError::Failed("git could not read the repository's remotes".into());
    let (remote, urls) = if let Some(name) = remote {
        let remotes = push::remotes_of(&git).map_err(failed)?;
        if !remotes.iter().any(|r| r == name) {
            return Err(ChangeError::Refused(format!(
                "this repository has no remote named {}; its remotes: {}",
                crate::git::redact::redact(name),
                if remotes.is_empty() {
                    "none".to_owned()
                } else {
                    remotes.join(", ")
                }
            )));
        }
        (name.to_owned(), push::urls_of(&git, name).map_err(failed)?)
    } else {
        match push::resolve(&git, &sup.in_folder(&project.root)) {
            Ok(t) => (t.remote, t.urls),
            Err(push::ResolveError::Api(e)) => {
                return Err(ChangeError::Refused(format!(
                    "{}; name the remote: devtab push-allow <remote>",
                    e.message
                )));
            }
            Err(push::ResolveError::Git(e)) => return Err(failed(e)),
        }
    };
    if urls.is_empty() {
        return Err(ChangeError::Refused(format!(
            "the remote {remote} has no address to push to"
        )));
    }
    let changed = sup
        .allow_push(&project.id, &remote, &urls, "terminal")
        .map_err(|e| ChangeError::Failed(format!("config.toml cannot be written: {e}")))?;
    Ok(devtab_companion_api::admin::PushAllowed {
        id: project.id.clone(),
        display_path: sup.display(&project.root),
        // With control, invisible or bidirectional characters written out: the window refuses such an address, and
        // the person sees here what they allowed.
        address: urls
            .iter()
            .map(|u| crate::confirm::render::escape_all(&crate::git::push::shown_address(u)))
            .collect::<Vec<_>>()
            .join(", "),
        remote,
        changed,
    })
}

/// `devtab push-forget [remote]`: forgets the permissions of the project of the current folder (also of a project
/// that is read-only now: there is none to forget then).
fn push_forget(
    sup: &Arc<Supervisor>,
    caller: &AdminCaller,
    remote: Option<&str>,
) -> Result<devtab_companion_api::admin::PushForgotten, ChangeError> {
    let project = match project_here(sup, caller, "push-forget") {
        Ok(p) => p,
        Err(ChangeError::Refused(m)) if m.starts_with("the project is read-only") => {
            return Err(ChangeError::Refused(
                "the project is read-only (view): it has no permission to push to forget".into(),
            ));
        }
        Err(e) => return Err(e),
    };
    let remotes = sup
        .forget_push(&project.id, remote)
        .map_err(|e| ChangeError::Failed(format!("config.toml cannot be written: {e}")))?;
    Ok(devtab_companion_api::admin::PushForgotten {
        id: project.id.clone(),
        display_path: sup.display(&project.root),
        remotes,
    })
}

fn doctor_commit(sup: &Arc<Supervisor>, key: &str) -> Result<CommitCheck, ChangeError> {
    use devtab_companion_api::methods::ProjectClass;
    let id = sup.find_project(key)?;
    let project = sup.project(&id).map_err(ChangeError::Api)?;
    if project.class != ProjectClass::Mine {
        return Err(ChangeError::Refused(
            "the project is read-only (view): the companion runs no hook there; `devtab add --write` in its folder \
             makes it writable"
                .into(),
        ));
    }
    let (git, composed) = sup.git_for(&project).map_err(ChangeError::Api)?;
    let hooks = git.commit_hooks();
    let mut names: Vec<String> = composed.vars.iter().map(|(k, _)| k.clone()).collect();
    names.sort();
    let mut check = CommitCheck {
        id: project.id.clone(),
        display_path: sup.display(&project.root),
        git: composed.git.to_string_lossy().into_owned(),
        path: composed.path.clone(),
        captured_at: composed.captured_ms,
        names,
        hooks: hooks.clone(),
        ran: false,
        exit_code: None,
        timed_out: false,
        ms: 0,
        output: String::new(),
        tool_missing: None,
    };
    if !hooks.iter().any(|h| h == "pre-commit") {
        return Ok(check);
    }
    let failed =
        |_| ChangeError::Failed("git could not run the hook; see `devtab env show`".into());
    let temp = crate::git::tempindex::TempIndex::new(&sup.layout.git_run())
        .map_err(|_| ChangeError::Failed("the temporary index could not be made".into()))?;
    let head = git.head().map_err(failed)?;
    temp.read_tree(&git, head.as_deref()).map_err(failed)?;
    let args: Vec<&std::ffi::OsStr> = ["hook", "run", "--ignore-missing", "pre-commit"]
        .iter()
        .map(std::ffi::OsStr::new)
        .collect();
    let out = git
        .full(
            &args,
            Some(temp.path()),
            None,
            std::time::Duration::from_millis(sup.limits.commit_timeout_ms),
            None,
            1 << 20,
            &mut |_| {},
        )
        .map_err(failed)?;
    let text = String::from_utf8_lossy(&out.combined).into_owned();
    check.ran = true;
    check.exit_code = out.code;
    check.timed_out = out.stopped.is_some();
    check.ms = out.ms;
    check.output = crate::git::errors::output_text(&out, sup.limits.max_hook_output_bytes);
    check.tool_missing = if out.ok() {
        None
    } else {
        crate::git::errors::missing_tool(&text)
    };
    Ok(check)
}

/// The build of this supervisor's program, read once as it starts ([`note_program_build`]): an install replaces the
/// file under the running program, which then is no longer what the file says.
static PROGRAM_BUILD: OnceLock<Option<String>> = OnceLock::new();

/// Reads the build of this supervisor's program (`platform::program_build`) for `status`; `run` calls it first.
pub(crate) fn note_program_build() {
    let build = std::env::current_exe()
        .ok()
        .and_then(|exe| devtab_companion_api::platform::program_build(&exe));
    let _ = PROGRAM_BUILD.set(build);
}

fn status(sup: &Supervisor) -> Status {
    // Before the line below that holds the configuration's lock: the update's line reads it too.
    let update = sup.update_line();
    let server = sup.server.status();
    let mut problems = sup.all_problems();
    problems.extend(server.problem.clone());
    Status {
        companion: crate::update::companion_version(),
        pid: std::process::id(),
        started_by: if started_by_service_manager() {
            devtab_companion_api::platform::SERVICE_MANAGER_NAME.into()
        } else {
            "terminal".into()
        },
        server_state: run_state_name(server.state).to_owned(),
        server_version: server.version,
        server_commit: Some(devtab_server_client::pin::UPSTREAM_COMMIT.to_owned()),
        build: PROGRAM_BUILD.get().cloned().flatten(),
        projects: lock(&sup.config).projects.len(),
        browser_connections: sup.browser_slots.in_use(),
        firefox_connections: Some(
            sup.hub
                .count_of(devtab_companion_api::firefox::EXTENSION_ID),
        )
        .filter(|n| *n > 0),
        problems,
        paused: sup.pause_state().map(paused_line),
        server_git: sup.server_git().map(|g| g.way),
        browser_log: Some(crate::api::log::level_name(sup.browser_log.level()).into()),
        terminal: Some(sup.terminal_line()),
        update: Some(update),
    }
}

/// `menu-bar`: the state in words and counts, and the messages for the person since the last asking (`sys::notify`).
fn menu_bar(sup: &Supervisor) -> MenuBarState {
    let s = status(sup);
    // The menu bar program is there: a terminal's notification is kept for it from now on.
    sup.notices.menu_bar_asked();
    let mut notices: Vec<Notice> = sys::take_notifications()
        .into_iter()
        .map(|(title, body)| Notice {
            title,
            body,
            reveal: None,
        })
        .collect();
    notices.extend(sup.notices.take());
    MenuBarState {
        companion: s.companion,
        server_state: s.server_state,
        browser_connections: s.browser_connections,
        paused: s.paused,
        problems: s.problems.len(),
        notices,
        terminal: s.terminal,
        update: s.update.map(Box::new),
        profiles: sup.menu_bar_profiles(),
    }
}

/// A click on a terminal's notification: the connection that asked for it is told `terminal.reveal` (only it).
/// False when that connection closed, the id is unknown or older than the ids the companion remembers, or the
/// connection's queue is full.
fn terminal_reveal(sup: &Supervisor, notice: &str) -> bool {
    let Some((session, conn)) = sup.notices.reveal(notice) else {
        return false;
    };
    conn.send_event(&devtab_companion_api::envelope::ServerFrame::Event {
        name: "terminal.reveal".to_owned(),
        project: None,
        data: json!({ "session": session, "notice": notice }),
    })
}

fn list(sup: &Supervisor) -> Vec<ProjectLine> {
    let config = lock(&sup.config);
    config
        .projects
        .iter()
        .map(|p| {
            let e = classes::effective(p, &config.locations);
            ProjectLine {
                id: p.id.clone(),
                class: class_name(e.class).into(),
                via: via_name(e.via).into(),
                state: state_name(sup.project_state(&p.id)).into(),
                display_path: sup.display(&p.root),
                location: e.location.map(|l| l.name.clone()),
                profiles: sup
                    .profiles
                    .names(&sup.profiles.holders(Thing::Project, &p.id)),
            }
        })
        .collect()
}

fn check(level: &str, name: &str, detail: impl Into<String>) -> Check {
    Check {
        level: level.into(),
        name: name.into(),
        detail: detail.into(),
    }
}

/// The debug log's setting in effect, after reading `logging.toml` again when `reload` (else only when it changed
/// since it was read, as the watch would within seconds).
fn log_shown(sup: &Supervisor, reload: bool) -> AdminResponse {
    let Some(logging) = sup.logging.get() else {
        return error(
            "failed",
            "the companion has no debug log: it could not start one (devtabd.stderr.log says why)",
        );
    };
    if reload {
        logging.reload();
        sup.apply_logging();
    } else if logging.poll() {
        sup.apply_logging();
    }
    ok(browser_shown(sup, logging.shown()))
}

/// The debug log's setting with what the intake of the page's records says.
fn browser_shown(sup: &Supervisor, mut shown: LogShown) -> LogShown {
    let (dropped, written) = sup.browser_log.totals();
    shown.browser_level = crate::api::log::level_name(sup.browser_log.level()).into();
    shown.browser_written = written;
    shown.browser_dropped = dropped.total();
    shown
}

/// `devtab doctor`'s lines of the debug log: the levels in effect and where they come from, what overrides the file,
/// what was wrong in it, records lost, and the records from the browser: accepted or not, from which level, how many
/// were dropped.
fn log_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    let Some(logging) = sup.logging.get() else {
        checks.push(check(
            "warn",
            "logs",
            "no debug log: it could not be started",
        ));
        return;
    };
    let shown = browser_shown(sup, logging.shown());
    checks.push(check(
        "ok",
        "log levels",
        format!("{} ({}), {}", shown.directives, shown.source, shown.format),
    ));
    if shown.source == devtab_log::ENV_VAR {
        checks.push(check(
            "warn",
            "log levels",
            format!(
                "DEVTAB_LOG overrides logging.toml ({}); logging.toml says {}",
                shown.directives, shown.file_directives
            ),
        ));
    }
    for p in &shown.problems {
        checks.push(check(
            "warn",
            "logging.toml",
            p.trim_start_matches("logging.toml: "),
        ));
    }
    if shown.failed_writes > 0 {
        checks.push(check(
            "warn",
            "logs",
            format!(
                "{} record(s) could not be written since the start",
                shown.failed_writes
            ),
        ));
    }
    checks.push(match (shown.browser_accept, shown.browser_level.as_str()) {
        (false, _) => check(
            "ok",
            "browser records",
            "off (`devtab log browser on` to accept them)",
        ),
        (true, "off") => check(
            "warn",
            "browser records",
            "[browser] accept = true, but every level is off ([browser] level, categories or a directive browser=off)",
        ),
        (true, level) => check(
            "ok",
            "browser records",
            format!(
                "on from {level}: untrusted input, written to logs/browser.log only ({} so far)",
                shown.browser_written
            ),
        ),
    });
    if shown.browser_dropped > 0 {
        checks.push(check(
            "warn",
            "browser records",
            format!(
                "{} dropped since the start (shape, level, rate or free space; the debug log says which)",
                shown.browser_dropped
            ),
        ));
    }
}

/// `devtab doctor`'s lines about sandboxed peers, from whether the system can tell them (`available`): the sockets,
/// and the terminal, which a peer of unknown sandboxing never reaches (`peer::terminal_allowed`).
fn sandbox_checks(available: bool, checks: &mut Vec<Check>) {
    if available {
        checks.push(check(
            "ok",
            "sandbox detection",
            "sandboxed processes are refused on every socket",
        ));
        checks.push(check(
            "ok",
            "terminal",
            "the terminal can be allowed: sandboxed processes are told apart and refused",
        ));
    } else {
        checks.push(check(
            "warn",
            "sandbox detection",
            "unavailable on this system: sandboxed processes cannot be told apart",
        ));
        checks.push(check(
            "warn",
            "terminal",
            "the terminal cannot be allowed on this system: sandboxed processes cannot be told apart",
        ));
    }
}

fn doctor(sup: &Supervisor) -> Vec<Check> {
    let mut checks = Vec::new();
    let layout = &sup.layout;
    for (name, path, want) in [
        ("state folder", layout.root.clone(), 0o700),
        ("run folder", layout.run(), 0o700),
        ("server state folder", layout.server_home(), 0o700),
        ("browser socket", layout.browser_socket(), 0o600),
        ("command-line socket", layout.admin_socket(), 0o600),
        ("open-with socket", layout.open_socket(), 0o600),
    ] {
        match mode(&path) {
            Some(m) if m == want => checks.push(check("ok", name, format!("{m:o}"))),
            Some(m) => checks.push(check(
                "fail",
                name,
                format!("mode {m:o}, expected {want:o}"),
            )),
            None => checks.push(check("fail", name, "missing")),
        }
    }
    let server = sup.server.status();
    match server.state {
        ServerRunState::Running => checks.push(check(
            "ok",
            "server",
            format!(
                "openidea-server {} running inside devtabd (OpenIDEA commit {}), handshake passed",
                server.version.unwrap_or_default(),
                devtab_server_client::pin::UPSTREAM_COMMIT
            ),
        )),
        ServerRunState::Restarting => checks.push(check("warn", "server", "restarting")),
        ServerRunState::Refused => checks.push(check(
            "fail",
            "server",
            server.problem.unwrap_or_else(|| "refused".into()),
        )),
    }
    server_git_checks(sup, &mut checks);
    secrets_checks(sup, &mut checks);
    match sup.server.trust_empty() {
        Some(true) => checks.push(check(
            "ok",
            "server trust list",
            "empty (the server trusts nothing)",
        )),
        Some(false) => checks.push(check("fail", "server trust list", "not empty")),
        None => checks.push(check(
            "warn",
            "server trust list",
            "not checked: the server is not running",
        )),
    }
    sandbox_checks(sys::sandbox_detection_available(), &mut checks);
    match &sup.relay_path {
        Some(p) => checks.push(check(
            "warn",
            "relay check",
            format!("development build: the browser socket accepts the executable {}, not a signed relay", sup.display(p)),
        )),
        None => checks.push(check("fail", "relay check", "devtab-host is not next to devtabd: the browser socket accepts nothing")),
    }
    let helpers = sup.open_helpers();
    checks.push(check(
        "warn",
        "open-with helper check",
        format!(
            "development build: the open-with socket accepts the executables {}, not a signed helper",
            helpers.iter().map(|h| sup.display(h)).collect::<Vec<_>>().join(", ")
        ),
    ));
    projects_and_folders(sup, &mut checks);
    profile_checks(sup, &mut checks);
    scratch_checks(sup, &mut checks);
    log_checks(sup, &mut checks);
    sup.browser_checks(&mut checks);
    sup.integration_checks(&mut checks);
    checks.push(sup.update_check_line());
    checks
}

/// How the server runs git (D52): through `devtab-git` (ok), directly (warn: the known limitation of S19), or not at
/// all because `devtab-git` is missing (fail, with the way out); and a setting changed since the start.
fn server_git_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    let Some(start) = sup.server_git() else {
        return;
    };
    let shown = start.program.as_deref().map_or_default(|p| sup.display(p));
    checks.push(match (start.way, &start.problem) {
        (ServerGit::DevtabGit, None) => check(
            "ok",
            "server git",
            format!(
                "through {shown}: every descriptor above 2 is closed before git runs (S19); `devtab server git` \
                 shows the setting"
            ),
        ),
        (ServerGit::DevtabGit, Some(problem)) => check(
            "fail",
            "server git",
            format!("{problem} (looked for: {shown})"),
        ),
        (ServerGit::Direct, _) => check(
            "warn",
            "server git",
            "direct ([server] git = \"direct\"): the server runs /usr/bin/git itself, and a descriptor the \
             companion is opening at that very moment may reach it (a known limitation, docs/security.md); \
             `devtab server git --use devtab-git` closes it from the next start",
        ),
    });
    let setting = lock(&sup.config).server.git;
    if setting != start.way {
        checks.push(check(
            "warn",
            "server git setting",
            format!(
                "config.toml says {}, this companion started with {}: it takes effect when the companion starts \
                 again ({})",
                setting.as_str(),
                start.way.as_str(),
                crate::server_git::RESTART
            ),
        ));
    }
}

/// The line ends of new files (D60): what the server was started with and where it comes from (ok), and a setting
/// changed since the start (warn).
fn line_separator_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    let setting = lock(&sup.config).server.line_separator;
    let running = sup.server_line_separator().unwrap_or(setting);
    checks.push(check(
        "ok",
        "line ends of new files",
        format!(
            "{} ([server] line_separator = \"{}\"{}); a file that exists keeps its own; the project's \
             .editorconfig, .gitattributes and .openidea/settings.toml are stronger, in this order; `devtab \
             server line-separator` changes it",
            line_ends_words(running),
            running.as_str(),
            if running == LineSeparator::default() {
                ", the default"
            } else {
                ""
            }
        ),
    ));
    if setting != running {
        checks.push(check(
            "warn",
            "line ends setting",
            format!(
                "config.toml says {}, this companion started with {}: it takes effect when the companion starts \
                 again ({})",
                setting.as_str(),
                running.as_str(),
                crate::server_git::RESTART
            ),
        ));
    }
}

/// The secret names: the built-in list and the person's additions (ok), and a warning for each exception of the
/// person's that takes names from a built-in pattern (an exception `.env` makes `.env` writable from the page).
fn secrets_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    use crate::policy::secrets::{NOT_SECRET_NAMES, SECRET_NAMES, unsecrets};
    let section = lock(&sup.config).secrets.clone();
    let some = |list: &[String], one: &str, many: &str| match list.len() {
        0 => format!("no {many}"),
        1 => format!("1 {one} ({})", list[0]),
        n => format!("{n} {many} ({})", list.join(", ")),
    };
    checks.push(check(
        "ok",
        "secret names",
        format!(
            "the built-in list ({} patterns, {} exceptions for templates such as .env.example); yours: {}, {};              `devtab secrets list` shows them",
            SECRET_NAMES.len(),
            NOT_SECRET_NAMES.len(),
            some(&section.names, "pattern", "patterns"),
            some(&section.except, "exception", "exceptions"),
        ),
    ));
    for e in &section.except {
        let taken = unsecrets(e);
        if taken.is_empty() {
            continue;
        }
        checks.push(check(
            "warn",
            "secret names",
            format!(
                "your exception {e} takes names from the built-in {}: the page may write such files and the \
                 companion's copies keep them; `devtab secrets except --remove {}` takes it back",
                taken.join(", "),
                shell_quote(e)
            ),
        ));
    }
}

/// The checks of writing files: the server's settings, deletions, the copies of files, free space.
fn writes_checks(sup: &Supervisor, checks: &mut Vec<Check>) {
    match sup.pause_state() {
        Some(p) => checks.push(check(
            "warn",
            "writing",
            format!(
                "paused {}: the page reads but writes nothing — no save, create, rename, delete, restore, commit, \
                 rollback or undo, no write to an open file; `devtab resume` turns writing on again",
                paused_words(p, sup.clock.now_ms())
            ),
        )),
        None => checks.push(check("ok", "writing", "on (`devtab pause` switches it off everywhere)")),
    }
    checks.push(check(
        "ok",
        "server settings",
        "EditorConfig is off for the server: a save keeps each file's own line ends and encoding",
    ));
    line_separator_checks(sup, checks);
    checks.push(check(
        if sup.trash().is_some() { "ok" } else { "warn" },
        "deletions",
        if sup.trash().is_some() {
            "delete = \"trash\" (the only value in this version; it does not change): to the Trash, or nothing"
        } else if cfg!(windows) {
            "delete = \"trash\" (the only value in this version; it does not change); a development build never \
             uses the Recycle Bin, so the page's deletions are refused and nothing is deleted"
        } else {
            "delete = \"trash\" (the only value in this version; it does not change); this version has no Trash, \
             so the page's deletions are refused and nothing is deleted"
        },
    ));
    let limits = &sup.limits;
    let used = sup.snapshots.used_bytes();
    checks.push(check(
        if used >= limits.snapshot_budget_bytes { "fail" } else { "ok" },
        "copies of files",
        format!(
            "{} MiB of {} MiB in snapshots/ (a copy before each write from the page, and the companion's own history; \
             when full, the page's writes are refused and no new copies are kept)",
            used / (1024 * 1024),
            limits.snapshot_budget_bytes / (1024 * 1024)
        ),
    ));
    let (gaps, all, own): (usize, _, usize) = {
        let config = lock(&sup.config);
        (
            config
                .projects
                .iter()
                .map(|p| sup.history.known(&p.id).gaps.len())
                .sum(),
            crate::snapshots::retention::effective(&config.history, None),
            config
                .projects
                .iter()
                .filter(|p| config.history.projects.contains_key(&p.id))
                .count(),
        )
    };
    checks.push(check(
        "ok",
        "local history",
        format!(
            "{gaps} gap(s) in the projects' history (the companion was not running); {} working days and {} per \
             project in each store are kept ({own} project(s) with their own: `devtab history status`); `devtab \
             history purge` deletes a project's",
            all.days,
            devtab_log::size::exact(u64::from(all.max_mib) * 1024 * 1024)
        ),
    ));
    checks.extend(history_watching_checks(&watching_facts(sup)));
    history_report_check(sup, checks);
    match sys::free_bytes(&sup.layout.root) {
        Ok(free) if free < limits.disk_floor_bytes => checks.push(check(
            "fail",
            "free space",
            format!(
                "{} MiB free, below {} MiB: the page's writes are refused",
                free / (1024 * 1024),
                limits.disk_floor_bytes / (1024 * 1024)
            ),
        )),
        Ok(free) => checks.push(check(
            "ok",
            "free space",
            format!("{} MiB free", free / (1024 * 1024)),
        )),
        Err(_) => checks.push(check("warn", "free space", "cannot be read")),
    }
}

/// What `devtab doctor` says of the history's watching from: the setting, each added project's watching, the gaps of
/// lost events in the last 24 hours, and whether the automatic copies reached their reserve.
struct WatchingFacts {
    setting: HistoryWatch,
    projects: Vec<(String, ProjectWatching)>,
    lost_today: usize,
    reserve_reached: bool,
}

fn watching_facts(sup: &Supervisor) -> WatchingFacts {
    use devtab_companion_api::methods::GapCause;
    let now = sup.clock.now_ms();
    let (setting, ids): (HistoryWatch, Vec<String>) = {
        let config = lock(&sup.config);
        (
            config.history.watch,
            config.projects.iter().map(|p| p.id.clone()).collect(),
        )
    };
    let lost_today = ids
        .iter()
        .map(|id| {
            sup.history
                .known(id)
                .gaps
                .iter()
                .filter(|g| {
                    g.known_cause() == Some(GapCause::LostEvents)
                        && g.to.saturating_add(86_400_000) >= now
                })
                .count()
        })
        .sum();
    let projects = ids
        .into_iter()
        .map(|id| {
            let w = sup.history.watch_state(sup, &id);
            (id, w)
        })
        .collect();
    let used = sup.snapshots.used_bytes();
    let budget = sup.limits.snapshot_budget_bytes;
    WatchingFacts {
        setting,
        projects,
        lost_today,
        reserve_reached: used < budget
            && used.saturating_add(crate::snapshots::watch::AUTOMATIC_RESERVE_BYTES) >= budget,
    }
}

/// The lines `history watching` of `devtab doctor`: one per cause of a warning (projects polled for one reason, each
/// project not watched, lost events, the reserve), or one `ok` line.
fn history_watching_checks(f: &WatchingFacts) -> Vec<Check> {
    const NAME: &str = "history watching";
    if f.setting == HistoryWatch::Server {
        return vec![check(
            "ok",
            NAME,
            "the server's own history, as before (`devtab history watch own` turns the companion's on)",
        )];
    }
    let mut out = Vec::new();
    let all = f.projects.len();
    let mut polled: Vec<(&str, usize)> = Vec::new();
    for (_, w) in &f.projects {
        if let ProjectWatching::Polling { reason, .. } = w {
            match polled.iter_mut().find(|(r, _)| r == reason) {
                Some((_, n)) => *n += 1,
                None => polled.push((reason, 1)),
            }
        }
    }
    for (reason, n) in polled {
        out.push(check(
            "warn",
            NAME,
            format!(
                "{n} of {all} projects {} checked every 2 seconds instead of by file events: {reason}",
                if n == 1 { "is" } else { "are" }
            ),
        ));
    }
    for (id, w) in &f.projects {
        let why = match w {
            ProjectWatching::NotWatched {
                reason: NotWatchedReason::FolderGone,
            } => "is not watched: the folder is not there",
            ProjectWatching::NotWatched {
                reason: NotWatchedReason::NetworkVolume,
            } => "is not watched: the folder is on a network volume",
            ProjectWatching::Starting => "is not watched yet: its watching is starting",
            _ => continue,
        };
        out.push(check("warn", NAME, format!("project {id} {why}")));
    }
    if f.lost_today > 0 {
        out.push(check(
            "warn",
            NAME,
            format!(
                "file events were lost {} in the last 24 hours; the companion checked the whole project each time \
                 (`devtab history report`)",
                if f.lost_today == 1 {
                    "1 time".to_owned()
                } else {
                    format!("{} times", f.lost_today)
                }
            ),
        ));
    }
    if f.reserve_reached {
        out.push(check(
            "warn",
            NAME,
            "automatic copies are not kept: the companion's copies of files are within 256 MiB of their budget. \
             `devtab history purge` in a project's folder frees its share",
        ));
    }
    if out.is_empty() {
        let events = f
            .projects
            .iter()
            .filter(|(_, w)| matches!(w, ProjectWatching::Events { .. }))
            .count();
        out.push(check(
            "ok",
            NAME,
            format!(
                "the companion's own: {events} {} by the system's file events",
                if events == 1 { "project" } else { "projects" }
            ),
        ));
    }
    out
}

/// The history report in one line (always `ok`: it informs, it is not a problem).
fn history_report_check(sup: &Supervisor, checks: &mut Vec<Check>) {
    let now = sup.clock.now_ms();
    let all = sup.history_report.tally(None, now);
    let (_, since, _, _) = sup.history_report.bounds(now);
    checks.push(check(
        "ok",
        "history report",
        format!(
            "{} working sessions since {since}, {} with a hole (`devtab history report`)",
            all.sessions, all.hole_sessions
        ),
    ));
}

/// The checks of classes, trusted folders, the environment and each project.
fn projects_and_folders(sup: &Supervisor, checks: &mut Vec<Check>) {
    checks.push(check(
        "warn",
        "confirmation window",
        "not in this version: the page's requests that need one answer with the command to run in a terminal",
    ));
    writes_checks(sup, checks);
    if sup.requests.requests_off() {
        checks.push(check(
            "warn",
            "page requests",
            "off after three declines: `devtab resume-requests` turns them on again",
        ));
    }
    let config = lock(&sup.config);
    match &config.env {
        Some(env) => checks.push(check(
            "ok",
            "environment",
            format!(
                "captured: {} PATH folder(s), git {}",
                env.path.len(),
                if env.git.is_some() {
                    "found"
                } else {
                    "not found"
                }
            ),
        )),
        None => checks.push(check(
            "warn",
            "environment",
            "not captured: run `devtab env capture`",
        )),
    }
    for l in &config.locations {
        if crate::policy::locations::is_lost(l) {
            checks.push(check(
                "warn",
                &format!("trusted folder {}", l.id),
                "moved or became a symlink: it trusts nothing until `devtab trust` names it again",
            ));
        }
    }
    for p in &config.projects {
        let state = sup.project_state(&p.id);
        let level = if state == devtab_companion_api::methods::ProjectRunState::Open {
            "ok"
        } else {
            "warn"
        };
        let case = match sys::case_sensitive(&p.root) {
            Some(true) => "case-sensitive volume",
            Some(false) => "case-insensitive volume",
            None => "volume case unknown",
        };
        let e = classes::effective(p, &config.locations);
        checks.push(check(
            level,
            &format!("project {}", p.id),
            format!(
                "{} ({}, via {}, {case})",
                state_name(state),
                class_name(e.class),
                via_name(e.via)
            ),
        ));
    }
    drop(config);
    for problem in sup.all_problems() {
        checks.push(check("warn", "problem", problem));
    }
}

/// Whether the service manager started this supervisor: on macOS launchd is its parent (pid 1).
#[cfg(target_os = "macos")]
pub(crate) fn started_by_service_manager() -> bool {
    std::os::unix::process::parent_id() == 1
}

/// Windows: its parent is the Task Scheduler's service host (`sys::started_by_service_manager`).
#[cfg(target_os = "windows")]
pub(crate) fn started_by_service_manager() -> bool {
    sys::started_by_service_manager()
}

/// Linux: it runs in the cgroup of the companion's unit (`sys::started_by_service_manager`), not only under a parent
/// named `systemd`: the person's `systemd --user` also takes in a terminal's orphans.
#[cfg(target_os = "linux")]
pub(crate) fn started_by_service_manager() -> bool {
    sys::started_by_service_manager()
}

#[cfg(test)]
mod patient_reader_tests {
    use super::PatientReader;
    use devtab_companion_api::frames::read_frame;
    use std::collections::VecDeque;
    use std::io::{self, ErrorKind, Read};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Gives its steps in order: bytes, or a timeout of the given kind; then the end of the stream.
    struct Steps(VecDeque<Result<Vec<u8>, ErrorKind>>);

    impl Read for Steps {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(Err(kind)) => Err(io::Error::from(kind)),
                Some(Ok(bytes)) => {
                    buf[..bytes.len()].copy_from_slice(&bytes);
                    Ok(bytes.len())
                }
            }
        }
    }

    #[test]
    fn timeouts_inside_a_frame_lose_no_bytes() {
        let mut steps = Steps(VecDeque::from([
            Ok(vec![5, 0]),
            Err(ErrorKind::TimedOut),
            Ok(vec![0, 0]),
            Err(ErrorKind::WouldBlock),
            Ok(b"he".to_vec()),
            Err(ErrorKind::TimedOut),
            Ok(b"llo".to_vec()),
        ]));
        let closing = AtomicBool::new(false);
        let mut reader = PatientReader {
            inner: &mut steps,
            closing: &closing,
        };
        let len = u32::from_ne_bytes([5, 0, 0, 0]).to_ne_bytes();
        reader.inner.0[0] = Ok(len[..2].to_vec());
        reader.inner.0[2] = Ok(len[2..].to_vec());
        assert_eq!(read_frame(&mut reader, 64).unwrap().unwrap(), b"hello");
        assert_eq!(read_frame(&mut reader, 64).unwrap(), None);
    }

    #[test]
    fn closing_ends_the_wait_and_other_errors_pass() {
        let mut steps = Steps(VecDeque::from([Err(ErrorKind::TimedOut)]));
        let closing = AtomicBool::new(true);
        let mut reader = PatientReader {
            inner: &mut steps,
            closing: &closing,
        };
        assert_eq!(read_frame(&mut reader, 64).unwrap(), None);
        closing.store(false, Ordering::SeqCst);
        let mut broken = Steps(VecDeque::from([Err(ErrorKind::BrokenPipe)]));
        let mut reader = PatientReader {
            inner: &mut broken,
            closing: &closing,
        };
        assert_eq!(
            read_frame(&mut reader, 64).unwrap_err().kind(),
            ErrorKind::BrokenPipe
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_caller_keeps_its_peer() {
        let unknown = AdminCaller {
            sandboxed: None,
            ..AdminCaller::default()
        };
        assert!(!may_raise_terminal(&unknown));
        let known = AdminCaller {
            sandboxed: Some(false),
            ..AdminCaller::default()
        };
        assert!(may_raise_terminal(&known));
        let sandboxed = AdminCaller {
            sandboxed: Some(true),
            ..AdminCaller::default()
        };
        assert!(!may_raise_terminal(&sandboxed));
    }

    #[test]
    fn doctor_says_who_watches_the_projects_and_what_keeps_a_project_from_it() {
        let lines = |f: &WatchingFacts| -> Vec<(String, String)> {
            history_watching_checks(f)
                .into_iter()
                .map(|c| {
                    assert_eq!(c.name, "history watching");
                    (c.level, c.detail)
                })
                .collect()
        };
        let events = ProjectWatching::Events {
            since_ms: 1,
            files: 3,
            full: false,
        };
        let limit = "the inotify watch limit is exhausted (fs.inotify.max_user_watches); raise it, e.g. `sudo \
                     sysctl -w fs.inotify.max_user_watches=524288`";
        let polling = ProjectWatching::Polling {
            since_ms: 1,
            files: 3,
            full: false,
            reason: limit.to_owned(),
        };
        let gone = ProjectWatching::NotWatched {
            reason: NotWatchedReason::FolderGone,
        };
        let facts = |projects: Vec<ProjectWatching>| WatchingFacts {
            setting: HistoryWatch::Own,
            projects: projects
                .into_iter()
                .enumerate()
                .map(|(i, w)| (format!("p_{i}"), w))
                .collect(),
            lost_today: 0,
            reserve_reached: false,
        };
        let ok = |d: &str| vec![("ok".to_owned(), d.to_owned())];
        assert_eq!(
            lines(&facts(vec![events.clone(); 4])),
            ok("the companion's own: 4 projects by the system's file events")
        );
        assert_eq!(
            lines(&facts(vec![
                events.clone(),
                polling.clone(),
                events.clone(),
                events.clone()
            ])),
            vec![(
                "warn".to_owned(),
                format!(
                    "1 of 4 projects is checked every 2 seconds instead of by file events: {limit}"
                )
            )]
        );
        assert_eq!(
            lines(&facts(vec![events.clone(), gone.clone()])),
            vec![(
                "warn".to_owned(),
                "project p_1 is not watched: the folder is not there".to_owned()
            )]
        );
        let mut lost = facts(vec![events.clone(), polling, gone]);
        lost.lost_today = 2;
        lost.reserve_reached = true;
        let got = lines(&lost);
        assert_eq!(got.len(), 4, "{got:?}");
        assert!(got.iter().all(|(level, _)| level == "warn"));
        assert_eq!(
            got[2].1,
            "file events were lost 2 times in the last 24 hours; the companion checked the whole project each time \
             (`devtab history report`)"
        );
        assert_eq!(
            got[3].1,
            "automatic copies are not kept: the companion's copies of files are within 256 MiB of their budget. \
             `devtab history purge` in a project's folder frees its share"
        );
        let mut server = facts(vec![ProjectWatching::Server]);
        server.setting = HistoryWatch::Server;
        assert_eq!(
            lines(&server),
            ok(
                "the server's own history, as before (`devtab history watch own` turns the companion's on)"
            )
        );
    }

    #[test]
    fn doctor_says_whether_the_terminal_can_be_allowed() {
        let terminal = |available: bool| {
            let mut checks = Vec::new();
            sandbox_checks(available, &mut checks);
            let lines: Vec<Check> = checks
                .into_iter()
                .filter(|c| c.name == "terminal")
                .collect();
            assert_eq!(lines.len(), 1, "{lines:?}");
            (lines[0].level.clone(), lines[0].detail.clone())
        };
        assert_eq!(
            terminal(true),
            (
                "ok".to_owned(),
                "the terminal can be allowed: sandboxed processes are told apart and refused"
                    .to_owned()
            )
        );
        assert_eq!(
            terminal(false),
            (
                "warn".to_owned(),
                "the terminal cannot be allowed on this system: sandboxed processes cannot be told apart"
                    .to_owned()
            )
        );
    }
}
