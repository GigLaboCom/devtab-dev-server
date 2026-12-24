//! Errors: one shape for every failure — a kebab-case `code`, an English `message` without paths outside the
//! project or the home directory, and `data` whose fields depend on the code.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The body of an `error` frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

macro_rules! error_codes {
    ($( $variant:ident = $name:literal, $data:literal, $since:literal, $desc:literal; )*) => {
        /// Every error code of API version 1.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
        pub enum ErrorCode {
            $( #[doc = $desc] #[serde(rename = $name)] $variant, )*
        }

        impl ErrorCode {
            /// Every code, in the order of the contract's `errors.json`.
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$variant),*];

            /// The code as it appears on the wire.
            pub fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$variant => $name,)* }
            }

            /// The fields of `data` for this code (`"—"` when there is none).
            pub fn data_fields(self) -> &'static str {
                match self { $(ErrorCode::$variant => $data,)* }
            }

            /// When the companion starts sending the code: `"read"` (the read methods), `"classes"` (classes,
            /// trusted folders and confirmations), `"files"` (writing files), `"git"` (commit, rollback, undo),
            /// `"open"` (open files), `"pause"` (the pause of writing), `"push"` (push), `"fetch"` (fetch and pull), `"scratch"` (scratches on disk), `"graph"` (the git graph), `"terminal"` (the terminal), `"profiles"` (browser profiles), `"update"` (the companion's update), `"marks"` (the marks of the history), all sent by this companion;
            /// `"write"` for the part of the API not sent yet.
            pub fn since(self) -> &'static str {
                match self { $(ErrorCode::$variant => $since,)* }
            }

            /// What the code means.
            pub fn description(self) -> &'static str {
                match self { $(ErrorCode::$variant => $desc,)* }
            }
        }
    };
}

error_codes! {
    InvalidParams = "invalid-params", "{field}", "read", "The request does not match the method's schema: an unknown field, a wrong type, a frame above the limit (the connection closes after it).";
    UnknownMethod = "unknown-method", "{method}", "read", "The method is not one this companion knows or offers; `welcome.methods` lists those it offers.";
    InvalidPath = "invalid-path", "—", "read", "The path breaks the path rules: absolute, `.`/`..`/empty segments, `\\`, NUL or control characters, too long.";
    NotFound = "not-found", "—", "read", "No such project, file or history point.";
    OutsideProject = "outside-project", "—", "read", "After canonicalisation the path lies outside the project root (a symlink leading out).";
    ProtectedPath = "protected-path", "{rule}", "read", "The path is in a protected place: any segment that folds to `.git` is never read, shown or written (`rule`: `git-dir`); a write through a symlink or to one (`symlink`) and a write to a file that is read-only on disk (`read-only-file`) are refused; `git.rollback` does not bring back a file whose restoring would run a filter of the repository (`git-filter`), a submodule (`submodule`) or a symlink (`symlink`).";
    SecretFile = "secret-file", "—", "files", "A write to a secret file (secrets are readable, never written from the browser): saving, creating, renaming, deleting, restoring from history.";
    NotMine = "not-mine", "—", "classes", "A method that needs a writable (\"mine\") project, called in a view project.";
    Paused = "paused", "—", "pause", "A write while writing is paused (`companion.state.paused`); nothing was done. Only `devtab resume` in a terminal turns writing on again.";
    Binary = "binary", "{size}", "read", "The file is binary: not read, not edited.";
    TooLarge = "too-large", "{size, limit}", "read", "The text is above `limits.maxTextBytes` (a scratch's above `limits.maxScratchBytes`; the lines of `git.blame` above `limits.maxBlameLines`, `size` and `limit` then counted in lines; an image from a terminal above `limits.maxTerminalImageBytes`).";
    TooManyFiles = "too-many-files", "{size, limit}", "files", "A folder with too many files for the operation (`limits.maxFolderFiles`).";
    Conflict = "conflict", "{currentHash} or {currentVersion}", "files", "The file changed since `baseHash`; nothing was written. `currentHash` is the version on disk now. For a scratch (`scratch.write`): its text changed since `baseVersion`, and `currentVersion` is its version now.";
    Exists = "exists", "—", "files", "Create or rename over an existing file or folder.";
    StaleSelection = "stale-selection", "{paths}", "git", "HEAD or files on disk changed since the page showed them (`git.commit`, `git.rollback`), or HEAD, the branch or the remote a push would go to changed since `git.outgoing` (`git.push`); nothing was done. `paths` names the files that changed (empty when HEAD moved, and for a push): read the status again.";
    HunksUnsupported = "hunks-unsupported", "{reason, path}", "git", "Hunks were chosen of a file that can only be committed whole (`reason` as `git.hunks.reason`, `new-file` included, or `does-not-apply`); nothing was committed.";
    NothingSelected = "nothing-selected", "—", "git", "A commit with nothing checked, or whose checked files hold no change against HEAD.";
    IdentityMissing = "identity-missing", "—", "git", "git has no `user.name` / `user.email` for the repository; checked before any hook runs. git's own text (with a guessed address) is not passed on.";
    HookFailed = "hook-failed", "{hook, exitCode, output}", "git", "A hook stopped the commit, or the `pre-push` hook stopped a push; nothing was committed or pushed. `hook` is the hook that most likely failed, `exitCode` git's exit code, `output` the end of the output (at most `limits.maxHookOutputBytes`), with credentials in addresses replaced by `***` and the home folder written `~`.";
    HookToolMissing = "hook-tool-missing", "{hook, tool, output, pathCapturedAt}", "git", "A hook (also `pre-push`) could not find a program (\"command not found\", \"No such file or directory\"); nothing was committed or pushed. `pathCapturedAt` is when the environment's `PATH` was captured (null: never, the default `PATH` was used).";
    HookTimeout = "hook-timeout", "{hook?, afterMs}", "git", "The commit ran out of time (`limits.commitTimeoutMs`): git and everything it started were stopped, no lock file of it is left; nothing was committed.";
    IndexLocked = "index-locked", "—", "git", "A lock file of the repository (`.git/index.lock`, a ref's lock) belongs to another git; nothing was done.";
    SigningFailed = "signing-failed", "{output}", "git", "Signing the commit failed (the signing program of the person's git configuration); nothing was committed.";
    UndoUnavailable = "undo-unavailable", "{reason}", "git", "The last commit cannot be undone: `reason` is `moved` (HEAD is not the commit shown), `pushed` (a remote branch has it), `merge`, `root` (the first commit) or `detached` (no branch).";
    OperationInProgress = "operation-in-progress", "{operation}", "git", "A merge, rebase, cherry-pick or revert is in progress in the repository (`operation`): finish it in a terminal; nothing was committed.";
    PushRejected = "push-rejected", "{remote, branch}", "push", "The remote branch has commits the local branch does not (not a fast-forward); nothing was pushed. Pull in a terminal, then push again. `remote` is the remote's name, `branch` the local branch.";
    PushRemoteRejected = "push-remote-rejected", "{output}", "push", "The remote refused the push (a hook of the server, a protected branch), or git failed for a reason no other code names; `output` is the end of git's output with credentials in addresses replaced by `***` and the home folder written `~`.";
    PushAuthFailed = "push-auth-failed", "{remote, output}", "push", "The person's credential helper or ssh agent gave no credentials the remote accepted; nothing was pushed. `output` as for `push-remote-rejected`.";
    PushNeedsInput = "push-needs-input", "{command, output}", "push", "git or ssh wanted to ask something in a terminal (a user name, a password, a key's passphrase, a host key to confirm) — the companion never asks, and never lets the page answer; nothing was pushed. `command` is the push to run in a terminal; `output` as for `push-remote-rejected`. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    PushRemoteAmbiguous = "push-remote-ambiguous", "{remotes, command}", "push", "The branch has no upstream and no rule chooses a remote (`branch.<name>.pushRemote`, `remote.pushDefault`, the only remote, `origin`), or the branch's upstream is not a remote of the repository; `remotes` lists the remotes' names, `command` sets the upstream in a terminal. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    PushDetached = "push-detached", "—", "push", "HEAD is detached: there is no branch to push.";
    PushTimeout = "push-timeout", "{afterMs}", "push", "The push ran longer than `limits.pushTimeoutMs`: git and everything it started (the `pre-push` hook, ssh, the credential helper) were stopped.";
    PushNetwork = "push-network", "{output}", "push", "The remote could not be reached (no network, a name that does not resolve, a refused connection); nothing was pushed. `output` as for `push-remote-rejected`.";
    FetchUnavailable = "fetch-unavailable", "{reason, remote, command}", "fetch", "`git.fetch` did not start: `reason` is `no-remote` (no remote to fetch: none, several and nothing chooses one, or the one named is not a remote of the repository; `remote` is null or the name given), `not-allowed` (the person has not allowed pushes of this project to this remote's address — fetch goes only where a push may) or `address` (the remote's fetch address is on another host than the push address allowed). `command` is what to run in a terminal: `git remote -v`, `devtab push-allow <remote>` in the project's folder, or the fetch itself. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    FetchFailed = "fetch-failed", "{reason, command, output}", "fetch", "git fetched nothing: `reason` is `needs-input` (git or ssh wanted to ask something in a terminal — the companion never asks), `auth` (the remote did not accept the credentials), `network` (the remote could not be reached), `timeout` (longer than `limits.fetchTimeoutMs`: git and everything it started were stopped) or `other`. `command` is the fetch to run in a terminal; `output` as for `push-remote-rejected`. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    PullUnavailable = "pull-unavailable", "{reason, command, paths?, outside?}", "fetch", "`git.pull` only fast-forwards, and did not: `reason` is `detached` (no branch), `no-upstream` (the branch has no upstream, or it was never fetched), `diverged` (the branch has commits of its own the upstream does not have: merge or rebase in a terminal), `local-changes` (files changed, new, ignored or deleted on disk that the fast-forward would overwrite; `paths` names at most 100 of the project's, `outside` counts the ones outside the project — a project inside a larger repository), `operation` (a merge, rebase, cherry-pick or revert is in progress), `filter` (an incoming file goes through a filter of the repository, such as Git LFS, which the companion does not run) or `too-many-files` (more incoming files than `limits.maxGitPaths`). Nothing was changed; `command` is the pull to run in a terminal. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    BranchUnavailable = "branch-unavailable", "{reason, command, paths?, outside?, commits?}", "branches", "A branch was not switched to, made, renamed or deleted; nothing was changed. `reason` is `not-found` (no such local branch, remote branch or commit), `exists` (a local branch has that name; for a remote branch's checkout, one that does not track it), `clash` (the name is a folder of existing branches, or an existing branch is a folder of the name), `remote-name` (the name is a remote's branch, such as `origin/main`), `current` (the branch checked out cannot be deleted), `worktree` (the branch is checked out in another working tree), `not-merged` (the branch has commits the current branch does not have, `commits` of them, and `unmerged` was not set), `operation` (a merge, rebase, cherry-pick or revert is in progress), `local-changes` (files the switch would write or delete are changed, staged, new, ignored or deleted on disk; `paths` names at most 100 of the project's, `outside` counts the ones outside the project), `filter` (a file the switch would write goes through a filter of the repository, such as Git LFS, which the companion does not run) or `too-many-files` (more files than `limits.maxGitPaths`). `command` is the same for a terminal, in the project's folder. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    ConfirmationDeclined = "confirmation-declined", "—", "classes", "The person declined in the companion's window, or did not answer within 120 seconds.";
    ConfirmationUnavailable = "confirmation-unavailable", "{reason, command}", "classes", "The companion cannot show its window (`reason`: `no-window` — no window in this version or no graphical session, and for `project.chooseFolder` a menu bar program that is not running; `requests-off` — after three declines in ten minutes, until `devtab resume-requests`; `not-shown` — the window cannot show plainly what it would ask about, such as a remote's address with control, invisible or bidirectional characters). `command` is what the person can run in a terminal instead — for the first push of a project to a remote, with any reason, `devtab push-allow <remote>` in the project's folder, which prints the address with such characters written out. `command` is null when the system's shells cannot take it (on Windows, a `\"` in a name): the page then shows no command.";
    ConfirmationBusy = "confirmation-busy", "—", "classes", "Another confirmation is already waiting, or the window to choose a folder is open already.";
    RateLimited = "rate-limited", "{retryAfterMs}", "read", "Too many calls, or a disk that is busy or did not answer in time (a path or an image from a terminal's output); retry after the given time.";
    ServerRestarting = "server-restarting", "{retryAfterMs}", "read", "The server is starting (a `devtabd` that just started, or one waiting out the pause after earlier failures); retry after the given time. The page is also told `server.restarted` when it is ready.";
    UnsupportedVersion = "unsupported-version", "{supported}", "read", "No API version in common (`hello`).";
    Cancelled = "cancelled", "—", "read", "The call was cancelled by a `cancel` frame.";
    TrashUnavailable = "trash-unavailable", "—", "files", "The Trash is unavailable; nothing was deleted. On Windows the Recycle Bin cannot take the item (on a network share or a removable drive, larger than the bin, the bin turned off); on macOS and Linux this version has no Trash yet, so `file.delete` always answers this and is not listed in `welcome.methods`.";
    ConfirmationRequired = "confirmation-required", "{reason, files}", "write", "A commit or push waits for the companion's window.";
    DiskLow = "disk-low", "{freeBytes, floorBytes, usedBytes, budgetBytes}", "files", "Free disk space is below the floor, or the companion's \"before\" copies reached their budget; nothing was written.";
    NotEncodable = "not-encodable", "{encoding}", "files", "The text has characters the file's encoding cannot hold, or (`history.restore`) a copy that is not UTF-8 would go into a file that is not `windows-1252`; nothing was written.";
    NotEditable = "not-editable", "{reason}", "open", "A write to an open file the page may only read (`openFile.save`, `openFile.restore`); nothing was written. `reason` is as `openFile.list.reason` — `replaced` when the file was replaced, moved or became a symlink since it was opened (it is read-only from now on, until a person opens it again).";
    NotRunning = "not-running", "—", "read", "The relay could not reach the supervisor; sent by the relay just before it exits.";
    PeerNotAllowed = "peer-not-allowed", "—", "read", "The connection's peer is not allowed: a wrong origin at the relay, a process other than the relay on the browser socket, a sandboxed process, another user. Sent just before the connection closes.";
    TooManyConnections = "too-many-connections", "{limit}", "read", "The supervisor already has as many browser connections as it allows.";
    TooManyScratches = "too-many-scratches", "{limit}", "scratch", "A new scratch while the companion keeps `limits.maxScratches` already; nothing was made.";
    ProfileNotChosen = "profile-not-chosen", "{reason}", "profiles", "The page's browser profile is not known, so its projects, scratches and terminal are not either: `reason` is `choose` (the install number is new and there are other profiles: ask the person, then `profile.choose`) or `no-install` (`profile.choose`, `profile.setName` or `profile.addProject` of a page that named no install number in `hello`: it has no profile and sees everything). Nothing was done.";
    ProfileChosen = "profile-chosen", "{profile}", "profiles", "`profile.choose` of a page that has a profile already, another one than it asks for: `profile` is the id of the one it has. Nothing changed.";
    TooManyMarks = "too-many-marks", "{limit}", "marks", "A new label while the project keeps `limits.maxMarks` marks already; nothing was put.";
    StaleSnapshot = "stale-snapshot", "{reason}", "graph", "The graph snapshot is unknown (dropped, the companion restarted, another project's), the history changed since it was opened, or the refs kept changing while it was built: open it again.";
    TerminalNotAllowed = "terminal-not-allowed", "{position, needs}", "terminal", "The terminal's position on this computer does not allow the call: `position` is the current one, `needs` the least it takes (`devtab terminal`).";
    TerminalUnsafePeer = "terminal-unsafe-peer", "—", "terminal", "The companion cannot tell that the caller is not sandboxed, so no terminal method is open to it (`devtab doctor`).";
    SessionGone = "session-gone", "{session} or {attachment}", "terminal", "No such terminal session or attachment: it ended, was dropped, or the companion restarted.";
    SessionReadOnly = "session-read-only", "{session}", "terminal", "The session was started in a terminal with `devtab run`: the page may watch it, not type into, resize or end it.";
    TooManySessions = "too-many-sessions", "{limit, withoutView}", "terminal", "As many terminal sessions (or views of one session) as the companion allows are open. For sessions, `withoutView` counts the running sessions of the page with no view among them (they count too, and none is ended to make room); for views of one session it is absent.";
    PtyFailed = "pty-failed", "{reason}", "terminal", "The pseudo-terminal could not be opened (`open`) or the shell could not start (`spawn`).";
    RevealUnavailable = "reveal-unavailable", "{reason}", "terminal", "`terminal.openPath` could not show the path in the system's file manager: `reason` is `no-file-manager` (none found: on Linux no `xdg-open`, or no graphical session) or `failed` (it did not start).";
    BrowserUnavailable = "browser-unavailable", "{reason}", "terminal", "`terminal.openAddress` could not open the address in the system's default browser: `reason` is `no-opener` (nothing to open it with: on Linux no `xdg-open`, or no graphical session) or `failed` (it did not start).";
    OpenUnavailable = "open-unavailable", "{reason}", "terminal", "`terminal.openPath` could not hand the file to the system's default program for its type: `reason` is `no-opener` (nothing to open it with: on Linux no `xdg-open`, or no graphical session), `no-association` (no program for the type: on Windows, and on Linux when `xdg-open` has no way to open it) or `failed` (it did not start, or said it failed).";
    UpdateUnavailable = "update-unavailable", "{reason, waitsFor?}", "update", "`update.restart` did not hand over to the update: `reason` is `not-ready` (no newer version is downloaded, unpacked and checked yet), `busy` (terminal sessions run programs, a git operation runs or a confirmation waits; `waitsFor` says which — ask the person in the page's own window, then call again with `endBusySessions`), `never` (this installation does not install updates itself: `devtab update status` says why), `again` (a page already asked to restart into this version) or `failed` (the helper could not be started). Nothing changed.";
    UnsupportedImage = "unsupported-image", "{format}", "terminal", "An image from a terminal that Chrome does not show, by its first bytes (`format` is `heic` or `tiff`), or, for `terminal.readImage`, a file that is no longer an image the page shows (`format` is then `other` when it is neither).";
    Internal = "internal", "—", "read", "Anything else; details go to the supervisor's debug log only.";
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_is_kebab_case_and_round_trips() {
        for &code in ErrorCode::ALL {
            let name = code.as_str();
            assert!(
                name.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{name}"
            );
            let json = serde_json::to_string(&code).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<ErrorCode>(&json).unwrap(), code);
            assert!(!code.description().is_empty(), "{name}");
        }
    }
}
