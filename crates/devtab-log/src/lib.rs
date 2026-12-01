//! The companion's logs, the same on every system. `devtabd` writes through it, `devtab log` reads and changes
//! the setting with it:
//!
//! - [`config`]: `logging.toml` next to `config.toml` — read leniently (an unknown key or a bad value is a problem
//!   and the default, a broken file keeps the settings before it), written with its comments kept;
//! - [`directives`]: the filter, directives as in `RUST_LOG` (`warn,devtabd=info,devtabd::git=debug`);
//! - [`record`]: one record, JSON Lines with the fields of the OpenTelemetry log model (`ts`, `level`, `target`,
//!   `msg`, attributes) or one line of text;
//! - [`clean`] and [`redact`]: what never reaches a log — credentials in addresses, values that look like tokens,
//!   values of fields named like secrets, paths outside the added projects; the home folder written `~`;
//! - [`writer`]: a file that rotates at a size, keeps N files, and a budget for the whole folder;
//! - [`layer`]: the one `tracing` subscriber of a process, its filter reloadable, its settings changeable while it
//!   runs;
//! - [`read`]: the files for `devtab log tail`, the records shown to a person;
//! - [`browser`]: the records of the extension's pages (`log.write`) — checked against the level and the rate of
//!   the whole process, cleaned, cut, written to `browser.log` with its own budget.
//!
//! What depends on the system stays out: the caller opens files (0600 on unix: [`writer::Opener`]) and says where the
//! folder is.

#![forbid(unsafe_code)]

pub mod browser;
pub mod clean;
pub mod config;
pub mod directives;
pub mod layer;
pub mod read;
pub mod record;
pub mod redact;
pub mod size;
pub mod writer;

/// The supervisor's log inside the logs folder: the supervisor and the server inside it.
pub const DEVTABD_LOG: &str = "devtabd.log";
/// The file of the setting, next to `config.toml`.
pub const CONFIG_FILE: &str = "logging.toml";
/// The variable that overrides `[filter] directives` for a supervisor started in a terminal.
pub const ENV_VAR: &str = "DEVTAB_LOG";
