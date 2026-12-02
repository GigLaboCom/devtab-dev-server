//! What the companion's three programs need to know about the operating system that is data rather than a system
//! call: where the state lives under the home folder, where the service manager's agent file goes and the program
//! that asks it to start the supervisor, where the menu bar program sits in its bundle, the browsers' bundle identifiers, where browsers look for Native Messaging hosts, the folders the system guards from a program in the background. The system calls are behind
//! the supervisor's own boundary (`devtabd`'s `sys`). One implementation per system: `macos.rs` and `linux.rs`.

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!(
    "the companion knows the paths of macOS and Linux only: add them in crates/devtab-companion-api/src/platform/ for this system"
);

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use macos as imp;

pub use imp::{
    AGENT_DIR_IN_HOME, AGENT_KIND, BROWSER_PROFILES_IN_HOME, BROWSERS, FILE_MANAGER,
    MENU_BAR_IN_BIN, NATIVE_HOSTS_DIR, OPEN_WITH_MENU, SERVICE_MANAGER, SERVICE_MANAGER_NAME,
    SERVICE_TOOL, STATE_IN_HOME, SYSTEM_GUARDED, SYSTEM_GUARDED_IN_HOME, agent_file_name,
    browser_bundle_id, service_commands,
};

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
