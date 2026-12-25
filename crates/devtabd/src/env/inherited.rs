//! The environment `devtabd` was started with (launchd's, or a terminal's), kept before `devtabd` makes its own
//! environment the server's (D51, `devtabd::adopt_server_environment`): the server inside the process reads the
//! process's environment and passes it on to git and the language servers it starts, which must see what a separate
//! server process saw — the variables of `devtab_server_client::setup::ServerEnv`, nothing else.
//!
//! The supervisor itself reads only from here: `SHELL`, `USER`, `LOGNAME`, `TMPDIR` and `SSH_AUTH_SOCK` for its own
//! git and the login shell (`env::capture`, `env::compose`), the stand-ins of a debug build (`DEVTAB_CONFIRMER`,
//! `DEVTAB_REGISTRAR`, `DEVTAB_APPLICATIONS`, `DEVTAB_OPENER`, `DEVTAB_REVEALER`, `DEVTAB_URL_OPENER`,
//! `DEVTAB_FILE_OPENER`, `DEVTAB_TEST_PANIC_MS`, `DEVTAB_TEST_CLOCK`, `DEVTAB_CGROUP`, `DEVTAB_SYSTEMD_RUN`, `DEVTAB_BUSCTL`, and the update's
//! `DEVTAB_UPDATE_BASE`, `DEVTAB_UPDATE_TEST_KEY`, `DEVTAB_UPDATE_TEST_RELEASE`, `DEVTAB_TEST_COMPANION_VERSION`), the
//! update's `DEVTAB_UPDATE_SOURCE`, the graphical session's `DISPLAY` and `WAYLAND_DISPLAY` and Windows's
//! `SystemRoot`; and the programs it starts without composing their environment (a browser, `open`, `xdg-open`,
//! `explorer.exe`, the registrar of a debug build, the confirmer, `lsregister`, the update's helper) get this
//! environment back ([`restore`], [`vars`]). A supervisor built inside a test, where nothing was kept, reads the process's environment.

use std::ffi::OsString;
use std::process::Command;
use std::sync::OnceLock;

static KEPT: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Keeps the process's environment as it is now; once (a second call changes nothing).
pub fn keep() {
    let _ = KEPT.set(std::env::vars_os().collect());
}

/// A variable of the environment `devtabd` was started with.
pub fn var_os(name: &str) -> Option<OsString> {
    match KEPT.get() {
        Some(vars) => vars
            .iter()
            .find(|(k, _)| k.as_os_str() == name)
            .map(|(_, v)| v.clone()),
        None => std::env::var_os(name),
    }
}

/// [`var_os`] when it is valid UTF-8.
pub fn var(name: &str) -> Option<String> {
    var_os(name).and_then(|v| v.into_string().ok())
}

/// Every variable of the environment `devtabd` was started with.
pub fn vars() -> Vec<(OsString, OsString)> {
    KEPT.get()
        .cloned()
        .unwrap_or_else(|| std::env::vars_os().collect())
}

/// Gives `command` the environment `devtabd` was started with instead of its own: what it got before the server
/// moved inside.
pub fn restore(command: &mut Command) -> &mut Command {
    command.env_clear().envs(vars())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_kept_environment_the_process_s_is_read() {
        // Nothing is kept in a test process: the process's own environment answers.
        assert_eq!(var_os("PATH"), std::env::var_os("PATH"));
        assert_eq!(vars().len(), std::env::vars_os().count());
    }
}
