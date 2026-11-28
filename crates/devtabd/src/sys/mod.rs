//! Everything the supervisor needs from the operating system, behind one boundary. The companion is built for macOS
//! today and is meant for Linux and Windows later: the rest of the supervisor uses only the names this module
//! exports, and each system has one implementation file — `macos.rs` now. The implementation is the only place in
//! the companion with `unsafe` code.
//!
//! The interface:
//!
//! | Name | What it answers or does |
//! |---|---|
//! | `PLATFORM` | the system's name in `welcome.platform` |
//! | `PeerCred`, `AuditToken`, `peer_cred` | who is on the other end of a unix socket (user, process, audit token) |
//! | `sandboxed`, `sandbox_detection_available` | whether that process runs in a sandbox, if the system can tell |
//! | `process_path`, `process_cwd`, `has_controlling_tty` | a process's executable, current folder, terminal |
//! | `user_shell` | the person's login shell from the user database |
//! | `new_process_group`, `term_group`, `kill_group`, `group_alive` | the process group of a child the supervisor starts: made at spawn, stopped (SIGTERM, then SIGKILL), gone or not |
//! | `is_local_volume`, `case_sensitive`, `free_bytes` | about the volume of a path |
//! | `open_read_nofollow` | opens a file for reading without following a symlink in its last component |
//! | `create_new_nofollow` | creates a new file, never over an existing entry nor through a symlink |
//! | `set_umask`, `close_inherited_on_exec`, `uid` | the process itself |
//! | `folders` | the system's folders that never hold a project or a trusted folder; the default `PATH` and git of the companion's own git; the secret places and the files that run by themselves, for open files |
//! | [`Trash`], [`trash`] | moving a file to the person's Trash (none yet: see [`trash`]) |

#[cfg(not(target_os = "macos"))]
compile_error!(
    "the companion has a system implementation for macOS only: add one in crates/devtabd/src/sys/ for this system"
);

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

pub use imp::{
    AuditToken, PLATFORM, PeerCred, case_sensitive, close_inherited_on_exec, create_new_nofollow,
    folders, free_bytes, group_alive, has_controlling_tty, is_local_volume, kill_group,
    new_process_group, open_read_nofollow, peer_cred, process_cwd, process_path,
    sandbox_detection_available, sandboxed, set_umask, term_group, uid, user_shell,
};

use std::path::Path;
use std::sync::Arc;

/// Why a file was not moved to the Trash. Nothing was deleted in any of these cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashError {
    /// The system has no Trash for this file (another volume, no session, no permission).
    Unavailable,
    /// The file changed or vanished while it was being moved.
    Gone,
}

/// Moves one file or folder to the person's Trash, or fails without deleting anything (S9). The supervisor never
/// deletes in any other way: `fs_delete` of the server, which deletes for good when its Trash fails, is not in the
/// command enum.
pub trait Trash: Send + Sync {
    fn trash(&self, path: &Path) -> Result<(), TrashError>;
}

/// The system's Trash, when the companion has one. `None` in this version: whether a background agent can use the
/// macOS Trash (`NSFileManager trashItemAtURL`) is an open probe (Д8), so there is no implementation yet, and
/// `file.delete` answers `trash-unavailable` and is not announced in `welcome.methods`.
pub fn trash() -> Option<Arc<dyn Trash>> {
    imp::trash()
}
