//! `devtab`, the companion's command line: setup, projects, state and diagnosis. It talks to the supervisor over
//! `admin.sock`; it never talks to the browser's socket or to the server.

#![forbid(unsafe_code)]

pub mod cli;
pub mod doctor;
pub mod elevate;
pub mod help;
pub mod install;
pub mod run;

pub use cli::command;
