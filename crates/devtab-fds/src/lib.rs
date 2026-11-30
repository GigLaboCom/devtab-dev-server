//! Descriptors 0–2 only (S19): the one sweep that marks every descriptor above 2 close-on-exec, so that the next
//! exec closes it. Two programs use it, and it lives here so that neither has a copy of its own:
//!
//! - `devtabd`, for each child it starts, between fork and exec (`sys::pass_only_standard_descriptors`);
//! - `devtab` under its second name `devtab-git`, the git of the server inside `devtabd` (`[server] git =
//!   "devtab-git"`), before it execs the real git: whatever the server's process was opening on another thread when
//!   it started `devtab-git` ends there and never reaches git.
//!
//! What depends on the system is behind this crate's own boundary, one file per system: `macos.rs` today, the only
//! module here with `unsafe`. On a system where every descriptor is made close-on-exec at once (`pipe2`,
//! `accept4`, `SOCK_CLOEXEC`), the sweep may have nothing to do.

#[cfg(not(target_os = "macos"))]
compile_error!(
    "the sweep of descriptors exists for macOS only: add it in crates/devtab-fds/src/ for this system"
);

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{mark_all_above_stderr_close_on_exec, mark_close_on_exec};
