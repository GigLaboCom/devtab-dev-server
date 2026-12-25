//! What the companion's three programs need to know about the operating system that is data rather than a system
//! call: where the state lives under the home folder, where the service manager's agent file goes and the program
//! that asks it to start the supervisor, where the menu bar program sits (in its bundle on macOS) and where its icon is, the browsers' bundle identifiers, where browsers look for Native Messaging hosts, the folders the system guards from a program in the background. The system calls are behind
//! the supervisor's own boundary (`devtabd`'s `sys`). One implementation per system: `macos.rs`, `linux.rs` and
//! `windows.rs`.
//!
//! The local sockets (`net`) are named here too: every program reaches the supervisor through one, and the type is
//! the system's (the standard library's unix sockets, or the unix sockets of Windows 10 1803 and later).

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
compile_error!(
    "the companion knows the paths of macOS, Linux and Windows only: add them in crates/devtab-companion-api/src/platform/ for this system"
);

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

pub use imp::{
    AGENT_DIR_IN_HOME, AGENT_KIND, BROWSER_PROFILES_IN_HOME, BROWSERS, DATA_CLOSED_BY,
    FILE_MANAGER, FIREFOX_DATA_IN_HOME, FIREFOX_HOSTS_IN_HOME, MENU_BAR_IN_BIN, MENU_BAR_PLACE,
    NATIVE_HOSTS_DIR, OPEN_WITH_MENU, SANDBOXED_BROWSERS, SERVICE_MANAGER, SERVICE_MANAGER_NAME,
    SERVICE_TOOL, STATE_IN_HOME, SYSTEM_GUARDED, SYSTEM_GUARDED_IN_HOME, agent_file_name,
    browser_bundle_id, reload_commands, service_commands,
};

#[cfg(unix)]
mod unix;
#[cfg(target_os = "windows")]
pub use imp::{
    HOME_VARIABLES, canonicalize, check_absolute, create_dirs_with_mode, exe_name, is_executable,
    mode_bits, path_of_url_path, path_segments, set_mode, url_path_of, user_id, with_mode,
};
#[cfg(unix)]
pub use unix::{
    COMMAND_LINK_IN_HOME, HOME_VARIABLES, STARTUP_FILES_IN_HOME, canonicalize, check_absolute,
    create_dirs_with_mode, exe_name, is_executable, mode_bits, path_of_url_path, path_segments,
    set_mode, url_path_of, user_id, with_mode,
};

#[cfg(target_os = "windows")]
pub use imp::{
    EXE_SUFFIX, FIREFOX_HOSTS_IN_REGISTRY, NATIVE_HOSTS_IN_REGISTRY, TASK_FOLDER, reserved_name,
    task_name,
};

/// The build of the program `path`, read from its first bytes: on macOS the UUID its linker derived from its content
/// (`LC_UUID`), so two programs of the same build give the same text and two builds two texts — the version is the
/// same in every build. `None` when it cannot be read or tells none, and on Linux and Windows, where it is not read
/// (Linux: [`program_replaced`]). The supervisor tells its own (`status.build`); `devtab init` compares it with the
/// program its agent starts.
#[cfg(target_os = "macos")]
pub fn program_build(path: &std::path::Path) -> Option<String> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(imp::PROGRAM_HEAD)
        .read_to_end(&mut head)
        .ok()?;
    imp::program_build(&head)
}
#[cfg(not(target_os = "macos"))]
pub fn program_build(_path: &std::path::Path) -> Option<String> {
    None
}

/// Whether the program the process `pid` runs was replaced since it started: an install put a new file in its place,
/// and the process goes on with the old one. On Linux its `/proc/<pid>/exe` then names the file with ` (deleted)`
/// after it (a process of the same person: only it may read that link). `false` when it cannot be read, and on macOS
/// and Windows, where it is not read: macOS compares the builds ([`program_build`]).
#[cfg(target_os = "linux")]
pub fn program_replaced(pid: u32) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .is_ok_and(|exe| exe.as_os_str().as_bytes().ends_with(b" (deleted)"))
}
#[cfg(not(target_os = "linux"))]
pub fn program_replaced(_pid: u32) -> bool {
    false
}

/// The local sockets every program uses to reach the supervisor: a stream and a listener with the standard
/// library's interface (connect, bind, accept, timeouts, half-close).
pub mod net {
    #[cfg(unix)]
    pub use std::os::unix::net::{UnixListener, UnixStream};
    #[cfg(windows)]
    pub use uds_windows::{UnixListener, UnixStream};
}

/// What the command line and the relay ask the service manager about the supervisor's agent (on macOS a launchd
/// agent, on Linux a `systemd --user` unit); [`service_commands`] gives the system's own commands for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    /// Whether the agent is registered (loaded, enabled): the command succeeds when it is.
    Loaded,
    /// Registers the agent from its file, which starts it now and at every login.
    Load,
    /// Starts the registered agent.
    Start,
    /// Starts it again (a new build takes over).
    Restart,
    /// Stops it and takes the registration back.
    Unload,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that runs, then another file put in its place (as an install does: a new file renamed over it).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_replaced_under_its_process_is_told_and_one_in_place_is_not() {
        use std::os::unix::fs::PermissionsExt as _;
        assert!(!program_replaced(std::process::id()));
        assert!(!program_replaced(u32::MAX));
        let dir = std::env::temp_dir().join(format!("devtab-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("sleeper");
        std::fs::copy("/bin/sleep", &program).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut child = std::process::Command::new(&program)
            .arg("30")
            .spawn()
            .unwrap();
        let in_place = program_replaced(child.id());
        let new = dir.join("sleeper.new");
        std::fs::copy("/bin/sleep", &new).unwrap();
        std::fs::rename(&new, &program).unwrap();
        let replaced = program_replaced(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!in_place);
        assert!(replaced);
    }

    #[test]
    fn every_action_has_at_least_one_command_and_names_the_agent() {
        for action in [
            ServiceAction::Loaded,
            ServiceAction::Load,
            ServiceAction::Start,
            ServiceAction::Restart,
            ServiceAction::Unload,
        ] {
            let commands = service_commands(action, "dev.devtab.companion", 501, "/h/agent");
            assert!(!commands.is_empty(), "{action:?}");
            assert!(commands.iter().all(|c| !c.is_empty()), "{action:?}");
            let all = commands.concat().join(" ");
            assert!(
                all.contains("dev.devtab.companion")
                    || all.contains("gui/501")
                    || action == ServiceAction::Load,
                "{action:?}: {all}"
            );
        }
        assert!(agent_file_name("dev.devtab.companion").starts_with("dev.devtab.companion."));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_commands_are_the_ones_launchctl_takes() {
        assert_eq!(
            service_commands(ServiceAction::Start, "dev.devtab.companion", 501, ""),
            vec![vec![
                "kickstart".to_owned(),
                "gui/501/dev.devtab.companion".to_owned()
            ]]
        );
        assert_eq!(
            service_commands(ServiceAction::Load, "l", 501, "/h/l.plist"),
            vec![vec![
                "bootstrap".to_owned(),
                "gui/501".to_owned(),
                "/h/l.plist".to_owned()
            ]]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_commands_are_user_ones_on_the_unit() {
        assert_eq!(
            service_commands(ServiceAction::Start, "dev.devtab.companion", 1000, ""),
            vec![vec![
                "--user".to_owned(),
                "start".to_owned(),
                "dev.devtab.companion.service".to_owned()
            ]]
        );
        let load = service_commands(ServiceAction::Load, "l", 1000, "");
        assert_eq!(
            load[0],
            vec!["--user".to_owned(), "daemon-reload".to_owned()]
        );
        assert_eq!(load[1].last().map(String::as_str), Some("l.service"));
    }
}
