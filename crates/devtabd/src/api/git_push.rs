//! The push (§6.9): `git.outgoing` (what would go, read with the guarded git) and `git.push`. Only in a writable
//! project (the dispatcher answers `not-mine` first). In `git.push`, in this order: the parameters; writing not
//! paused; the write rate; the project's single git turn; one push per `limits.minPushIntervalMs`; where the push
//! goes (`push-detached`, `push-remote-ambiguous`) against what the page saw (`stale-selection`); the person's
//! permission for this remote's address (the companion's window, or `confirmation-unavailable` naming
//! `devtab push-allow`); then the person's git, its output redacted (credentials, the home folder). The journal gets the branch, the remote's
//! name, the number of commits and the outcome — never an address or an output. A push that went leaves a mark of the
//! companion's own in the project's history (`history::mark_operation`).

use super::conn::Cancel;
use super::{Call, invalid_field, params, to_value};
use crate::confirm::render::{PushFacts, push_prompt};
use crate::confirm::{Asked, Origin, Outcome, Request};
use crate::git::push::{self, ResolveError, Target};
use crate::git::redact::{self, redact};
use crate::git::{Git, GitError, allow, outgoing};
use crate::state::{ProjectCtx, lock};
use devtab_companion_api::command::{Arg, InFolder};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{Outgoing, ProjectParams, PushOutput, PushParams, Pushed};
use serde_json::{Value, json};
use std::sync::PoisonError;
use std::time::Duration;

fn git_error(call: &Call, e: &GitError) -> ErrorBody {
    tracing::warn!(
        "{}: git failed ({})",
        call.rule.name,
        match e {
            GitError::Start => "not started".to_owned(),
            GitError::Failed(o) => format!("exit {:?}", o.code),
        }
    );
    ErrorBody::new(
        ErrorCode::Internal,
        "git could not read where this branch would be pushed; nothing was pushed. Try it in a terminal",
    )
}

/// The commands for a terminal in the project's folder, in this system's form.
fn folder(call: &Call, project: &ProjectCtx) -> InFolder {
    call.sup.in_folder(&project.root)
}

/// The command as the messages name it; when it cannot be written for this system's shells, what it is.
fn named(command: Option<&str>) -> String {
    command.map_or_else(
        || "`devtab push-allow <remote>` in the project's folder".to_owned(),
        |c| format!("`{c}`"),
    )
}

fn target(call: &Call, git: &Git, project: &ProjectCtx) -> Result<Target, ErrorBody> {
    push::resolve(git, &folder(call, project)).map_err(|e| match e {
        ResolveError::Api(e) => e,
        ResolveError::Git(e) => git_error(call, &e),
    })
}

/// `git.outgoing`.
pub fn outgoing(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    let (git, _) = call.sup.git_for(project)?;
    let t = target(call, &git, project)?;
    let pending = outgoing::pending(&git, &t).map_err(|e| git_error(call, &e))?;
    let allowed = allow::allowed(&lock(&call.sup.config), &project.id, &t);
    to_value(&Outgoing {
        branch: t.branch.clone(),
        head_sha: t.head.clone(),
        remote: t.remote.clone(),
        host: t.urls.first().and_then(|u| push::host(u)),
        target: t.target.clone(),
        upstream: t.upstream.clone(),
        set_upstream: t.set_upstream,
        commits: pending.commits,
        more: pending.more,
        behind_at_last_fetch: pending.behind,
        allowed,
    })
}

fn check_name(field: &str, name: &str) -> Result<(), ErrorBody> {
    if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
        return Err(invalid_field(
            field,
            "a remote's or a branch's name as git.outgoing gives it",
        ));
    }
    Ok(())
}

/// Turns output bytes into text frames for the page (credentials replaced, the home folder written `~`), at most
/// `limit` bytes in all.
struct Streamer<'a> {
    call: &'a Call,
    redact: redact::Stream,
    sent: u64,
    limit: u64,
    told_cut: bool,
}

impl Streamer<'_> {
    fn push(&mut self, bytes: &[u8]) {
        let text = self.redact.push(bytes);
        self.send(text);
    }

    fn finish(&mut self) {
        let text = self.redact.finish();
        self.send(text);
    }

    fn send(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if self.sent >= self.limit {
            if !self.told_cut {
                self.told_cut = true;
                self.frame("\n[… more output was not streamed]\n".to_owned());
            }
            return;
        }
        self.sent += text.len() as u64;
        self.frame(text);
    }

    fn frame(&self, text: String) {
        if let Ok(data) = serde_json::to_value(PushOutput { text }) {
            self.call.stream(data);
        }
    }
}

/// `confirmation-unavailable` for a first push without a window: the command that allows it from a terminal.
fn no_window(command: Option<&str>, remote: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ConfirmationUnavailable,
        format!(
            "the first push of this project to `{remote}` needs your permission, and the companion cannot show its \
             window; run {} in a terminal, then push again",
            named(command)
        ),
    )
    .with_data(json!({"reason": "no-window", "command": command}))
}

/// `confirmation-unavailable` for a first push whose window cannot show the remote's address plainly (control,
/// invisible or bidirectional characters, §6.9): the same command as without a window — `devtab push-allow` in the
/// project's folder, which prints the address with those characters written out — never a push to run instead,
/// which would skip the person's look at the address.
fn not_shown(why: &str, command: Option<&str>) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ConfirmationUnavailable,
        format!(
            "{why}, so the companion's window cannot show it plainly; check the address in a terminal (`git remote \
             -v`) and, if it is yours, run {} there, then push again",
            named(command)
        ),
    )
    .with_data(json!({"reason": "not-shown", "command": command}))
}

/// The person's permission for this push: remembered, or asked in the companion's window now.
fn permission(
    call: &Call,
    project: &ProjectCtx,
    t: &Target,
    commits: u32,
) -> Result<(), ErrorBody> {
    let sup = &call.sup;
    if allow::allowed(&lock(&sup.config), &project.id, t) {
        return Ok(());
    }
    let command = folder(call, project).devtab(&[Arg::Word("push-allow"), Arg::Value(&t.remote)]);
    let confirmer = sup.browser_confirmer();
    if !confirmer.available() {
        return Err(no_window(command.as_deref(), &t.remote));
    }
    sup.requests.page_allowed()?;
    let _busy = sup.requests.begin()?;
    let key = format!(
        "push:{}:{}:{}",
        project.id,
        t.remote,
        allow::address_key(&t.urls)
    );
    sup.requests.page_may_ask(&key)?;
    let facts = PushFacts {
        display_path: sup.display(&project.root),
        remote: t.remote.clone(),
        address: t
            .urls
            .iter()
            .map(|u| push::shown_address(u))
            .collect::<Vec<_>>()
            .join(", "),
        branch: t.branch.clone(),
        target: t.target.clone(),
        commits,
    };
    let prompt =
        push_prompt(Origin::Browser, &facts).map_err(|e| not_shown(e.0, command.as_deref()))?;
    let request = Request {
        origin: Origin::Browser,
        asked: Asked::Push,
        prompt,
    };
    match confirmer.confirm(&request, &call.cancel) {
        Outcome::Yes { .. } => {
            sup.allow_push(&project.id, &t.remote, &t.urls, "window")
                .map_err(|_| {
                    tracing::warn!("git.push: config.toml could not be written");
                    ErrorBody::new(
                        ErrorCode::Internal,
                        "the permission could not be kept; nothing was pushed",
                    )
                })?;
            Ok(())
        }
        Outcome::No | Outcome::TimedOut => {
            sup.requests.page_declined(&key);
            Err(ErrorBody::new(
                ErrorCode::ConfirmationDeclined,
                "the push was not allowed; nothing was pushed",
            ))
        }
        Outcome::Cancelled => Err(ErrorBody::new(
            ErrorCode::Cancelled,
            "the push was cancelled before it started; nothing was pushed",
        )),
        Outcome::Unavailable => Err(no_window(command.as_deref(), &t.remote)),
    }
}

/// Whether the repository has an executable `pre-push` hook.
fn has_pre_push(git: &Git) -> bool {
    git.hooks_dir().is_ok_and(|dir| {
        let hook = dir.join("pre-push");
        std::fs::metadata(&hook).is_ok_and(|m| crate::sys::runs_as_hook(&hook, &m))
    })
}

/// `git.push`.
// One straight sequence of checks, then the push.
#[allow(clippy::too_many_lines)]
pub fn push(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PushParams = params(raw)?;
    let sha_ok = (p.expect.head_sha.len() == 40 || p.expect.head_sha.len() == 64)
        && p.expect
            .head_sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !sha_ok {
        return Err(invalid_field(
            "expect",
            "a commit id is 40 or 64 lowercase hexadecimal characters, as git.outgoing gives it",
        ));
    }
    check_name("expect", &p.expect.remote)?;
    check_name("expect", &p.expect.branch)?;
    let sup = &call.sup;
    if sup.writes_paused() {
        return Err(ErrorBody::new(
            ErrorCode::Paused,
            "writing is paused; nothing was pushed",
        ));
    }
    sup.writes.take()?;
    let project = call.project()?;
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
    let _turn = sup.git_turn(&project.id)?;
    if let Some(wait) = sup.push_wait_ms(&project.id) {
        return Err(ErrorBody::new(
            ErrorCode::RateLimited,
            "this project pushed a moment ago; push again later",
        )
        .with_data(json!({"retryAfterMs": wait})));
    }
    let (git, composed) = sup.git_for(project)?;
    let t = target(call, &git, project)?;
    let journal = |commits: Option<u32>| {
        call.journal_detail(json!({
            "branch": redact(&t.branch),
            "remote": redact(&t.remote),
            "commits": commits,
            "setUpstream": t.set_upstream,
        }));
    };
    if t.head.as_deref() != Some(p.expect.head_sha.as_str())
        || t.remote != p.expect.remote
        || t.branch != p.expect.branch
    {
        journal(None);
        return Err(ErrorBody::new(
            ErrorCode::StaleSelection,
            "HEAD, the branch or the remote changed since the page showed the push; nothing was pushed. Read it \
             again",
        )
        .with_data(json!({"paths": []})));
    }
    let pending = outgoing::pending(&git, &t).map_err(|e| git_error(call, &e))?;
    journal(Some(pending.count));
    permission(call, project, &t, pending.count)?;
    if call.cancelled() {
        return Err(ErrorBody::new(
            ErrorCode::Cancelled,
            "the push was cancelled before it started; nothing was pushed",
        ));
    }
    let limits = &sup.limits;
    let home = redact::Home::new(&sup.layout.home);
    let mut streamer = Streamer {
        call,
        redact: redact::Stream::new(home.clone()),
        sent: 0,
        limit: limits.max_hook_stream_bytes,
        told_cut: false,
    };
    let keep = usize::try_from(limits.max_hook_output_bytes.max(1 << 20)).unwrap_or(1 << 20);
    sup.push_starts(&project.id);
    let out = git
        .push_run(
            &push::args(&t),
            Duration::from_millis(limits.push_timeout_ms),
            Some(&call.cancel),
            keep,
            &mut |b| streamer.push(b),
        )
        .map_err(|e| git_error(call, &e))?;
    streamer.finish();
    if !push::succeeded(&out, &t) {
        return Err(push::Failure {
            out: &out,
            target: &t,
            pre_push: has_pre_push(&git),
            command: push::terminal_command(&folder(call, project), &t),
            captured_ms: composed.captured_ms,
            limit: limits.max_hook_output_bytes,
            home: &home,
        }
        .classify());
    }
    super::history::mark_operation(
        call,
        project,
        &super::history::SystemMark::push(
            t.head.clone(),
            &t.remote,
            &t.target,
            &t.branch,
            pending.count,
        ),
    );
    to_value(&Pushed {
        pushed: pending.count,
        remote: t.remote.clone(),
        branch: t.branch.clone(),
        set_upstream: t.set_upstream,
    })
}
