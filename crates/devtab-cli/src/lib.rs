//! `devtab`, the companion's command line: setup, projects, state and diagnosis. It talks to the supervisor over
//! `admin.sock`; it never talks to the browser's socket or to the server. Under its second name `devtab-git` it is the
//! server's git (`server_git`). `devtab run` runs a program in the person's terminal and mirrors it (`program`,
//! `mirror`); the person's terminal is behind `tty`, whose Windows file is the only one that uses `unsafe`.

#![deny(unsafe_code)]

pub mod cli;
pub mod doctor;
pub mod elevate;
pub mod help;
pub mod install;
pub mod log;
pub mod mirror;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod program;
pub mod run;
pub mod server_git;
#[cfg(any(windows, test))]
pub mod task_definition;
pub mod tty;
pub mod uninstall;
pub mod update;
#[cfg(windows)]
pub mod windows;

pub use cli::command;
