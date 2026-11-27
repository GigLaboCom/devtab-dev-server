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
            /// trusted folders and confirmations), `"files"` (writing files), all sent by this companion; `"write"`
            /// for the later part of the API (git writes, restore).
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
    InvalidParams = "invalid-params", "{field}", "read", "The request does not match the method's schema: an unknown field, a wrong type, a frame above the limit.";
    UnknownMethod = "unknown-method", "{method}", "read", "The method is not one this companion knows or offers; `welcome.methods` lists those it offers.";
    InvalidPath = "invalid-path", "—", "read", "The path breaks the path rules: absolute, `.`/`..`/empty segments, `\\`, NUL or control characters, too long.";
    NotFound = "not-found", "—", "read", "No such project, file or history point.";
    OutsideProject = "outside-project", "—", "read", "After canonicalisation the path lies outside the project root (a symlink leading out).";
    ProtectedPath = "protected-path", "{rule}", "read", "The path is in a protected place: any segment that folds to `.git` is never read, shown or written (`rule`: `git-dir`); a write through a symlink or to one (`symlink`) and a write to a file that is read-only on disk (`read-only-file`) are refused.";
    SecretFile = "secret-file", "—", "files", "A write to a secret file (secrets are readable, never written from the browser): saving, creating, renaming, deleting.";
    NotMine = "not-mine", "—", "classes", "A method that needs a writable (\"mine\") project, called in a view project.";
    Paused = "paused", "—", "write", "A write while writing is paused.";
    Binary = "binary", "{size}", "read", "The file is binary: not read, not edited.";
    TooLarge = "too-large", "{size, limit}", "read", "The text is above `limits.maxTextBytes`.";
    TooManyFiles = "too-many-files", "{size, limit}", "files", "A folder with too many files for the operation (`limits.maxFolderFiles`).";
    Conflict = "conflict", "{currentHash}", "files", "The file changed since `baseHash`; nothing was written. `currentHash` is the version on disk now.";
    Exists = "exists", "—", "files", "Create or rename over an existing file or folder.";
    StaleSelection = "stale-selection", "{paths}", "write", "HEAD or files on disk changed since they were shown.";
    HunksUnsupported = "hunks-unsupported", "{reason}", "write", "Hunks of a binary, non-UTF-8 or conflicted file or a submodule.";
    NothingSelected = "nothing-selected", "—", "write", "A commit with nothing selected.";
    IdentityMissing = "identity-missing", "—", "write", "git has no `user.name` / `user.email`.";
    HookFailed = "hook-failed", "{hook, exitCode, output}", "write", "A hook exited with a non-zero code.";
    HookToolMissing = "hook-tool-missing", "{hook, tool, output, pathCapturedAt}", "write", "A hook could not find a tool (code 127, \"command not found\").";
    HookTimeout = "hook-timeout", "{hook?, afterMs}", "write", "A hook ran out of time and was stopped.";
    IndexLocked = "index-locked", "—", "write", "Someone else holds `.git/index.lock`.";
    SigningFailed = "signing-failed", "{output}", "write", "Signing the commit failed.";
    UndoUnavailable = "undo-unavailable", "{reason}", "write", "The last commit cannot be undone.";
    PushRejected = "push-rejected", "{remote, branch}", "write", "The remote branch has new commits (not a fast-forward).";
    PushRemoteRejected = "push-remote-rejected", "{output}", "write", "The remote refused the push.";
    PushAuthFailed = "push-auth-failed", "{remote}", "write", "No credentials for the remote.";
    PushNeedsInput = "push-needs-input", "{command}", "write", "git or ssh wanted to ask something in a terminal.";
    PushRemoteAmbiguous = "push-remote-ambiguous", "{remotes?}", "write", "No remote can be chosen.";
    PushDetached = "push-detached", "—", "write", "HEAD is detached.";
    PushTimeout = "push-timeout", "{afterMs?}", "write", "The push ran out of time.";
    PushNetwork = "push-network", "—", "write", "The network is unreachable.";
    ConfirmationDeclined = "confirmation-declined", "—", "classes", "The person declined in the companion's window, or did not answer within 120 seconds.";
    ConfirmationUnavailable = "confirmation-unavailable", "{reason, command}", "classes", "The companion cannot show its window (`reason`: `no-window` — no window in this version or no graphical session; `requests-off` — after three declines in ten minutes, until `devtab resume-requests`). `command` is what the person can run in a terminal instead.";
    ConfirmationBusy = "confirmation-busy", "—", "classes", "Another confirmation is already waiting.";
    RateLimited = "rate-limited", "{retryAfterMs}", "read", "Too many calls; retry after the given time.";
    ServerRestarting = "server-restarting", "{retryAfterMs}", "read", "The server is restarting; retry after the given time.";
    UnsupportedVersion = "unsupported-version", "{supported}", "read", "No API version in common (`hello`).";
    Cancelled = "cancelled", "—", "read", "The call was cancelled by a `cancel` frame.";
    TrashUnavailable = "trash-unavailable", "—", "files", "The Trash is unavailable; nothing was deleted. This version has no Trash yet, so `file.delete` always answers this and is not listed in `welcome.methods`.";
    ConfirmationRequired = "confirmation-required", "{reason, files}", "write", "A commit or push waits for the companion's window.";
    DiskLow = "disk-low", "{freeBytes, floorBytes, usedBytes, budgetBytes}", "files", "Free disk space is below the floor, or the companion's \"before\" copies reached their budget; nothing was written.";
    NotEncodable = "not-encodable", "{encoding}", "files", "The text has characters the file's encoding cannot hold; nothing was written.";
    NotRunning = "not-running", "—", "read", "The relay could not reach the supervisor; sent by the relay just before it exits.";
    PeerNotAllowed = "peer-not-allowed", "—", "read", "The connection's peer is not allowed: a wrong origin at the relay, a process other than the relay on the browser socket, a sandboxed process, another user. Sent just before the connection closes.";
    TooManyConnections = "too-many-connections", "{limit}", "read", "The supervisor already has as many browser connections as it allows.";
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
