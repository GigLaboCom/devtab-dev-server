//! Descriptors 0–2 only (S19): the one sweep that marks every descriptor above 2 close-on-exec, so that the next
//! exec closes it. Two programs use it, and it lives here so that neither has a copy of its own:
//!
//! - `devtabd`, for each child it starts, between fork and exec (`sys::pass_only_standard_descriptors`);
//! - `devtab` under its second name `devtab-git`, the git of the server inside `devtabd` (`[server] git =
//!   "devtab-git"`), before it execs the real git: whatever the server's process was opening on another thread when
//!   it started `devtab-git` ends there and never reaches git.
//!
//! What depends on the system is behind this crate's own boundary, one file per system: `macos.rs`, `linux.rs` and
//! `windows.rs`, the only modules here with `unsafe`. Linux marks every descriptor at once (`close_range` with
//! `CLOSE_RANGE_CLOEXEC`); macOS has no such call and goes through the list of the process's descriptors. Windows,
//! which has no fork, clears the inherit flag of the parent's own handles instead (`windows.rs`).

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
compile_error!(
    "the sweep of descriptors exists for macOS, Linux and Windows only: add it in crates/devtab-fds/src/ for this system"
);

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
pub use linux::{mark_all_above_stderr_close_on_exec, mark_close_on_exec};
#[cfg(target_os = "macos")]
pub use macos::{mark_all_above_stderr_close_on_exec, mark_close_on_exec};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{
    Inheritable, inheritable_handles, mark_all_above_stderr_close_on_exec, mark_not_inherited,
};
