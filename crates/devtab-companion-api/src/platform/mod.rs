//! What the companion's three programs need to know about the operating system that is data rather than a system
//! call: where the state lives under the home folder, where the service manager's agent file goes and the program
//! that asks it to start the supervisor, where the menu bar program sits in its bundle, the browsers' bundle identifiers, where browsers look for Native Messaging hosts, the folders the system guards from a program in the background. The system calls are behind
//! the supervisor's own boundary (`devtabd`'s `sys`). One implementation per system: `macos.rs` today.

#[cfg(not(target_os = "macos"))]
compile_error!(
    "the companion knows the paths of macOS only: add them in crates/devtab-companion-api/src/platform/ for this system"
);

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

pub use imp::{
    AGENT_DIR_IN_HOME, BROWSER_PROFILES_IN_HOME, BROWSERS, MENU_BAR_IN_BIN, NATIVE_HOSTS_DIR,
    SERVICE_MANAGER, STATE_IN_HOME, SYSTEM_GUARDED, SYSTEM_GUARDED_IN_HOME, browser_bundle_id,
};
