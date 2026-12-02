//! macOS: the state in `~/Library/Application Support`, a launchd agent in `~/Library/LaunchAgents`, browsers'
//! Native Messaging hosts in their profile folders under `~/Library/Application Support`.

/// The companion's state folder, relative to the home folder.
pub const STATE_IN_HOME: &str = "Library/Application Support/DevTab.Dev";
/// Where the supervisor's agent file goes, relative to the home folder.
pub const AGENT_DIR_IN_HOME: &str = "Library/LaunchAgents";
/// The program that loads the agent and asks it to start the supervisor.
pub const SERVICE_MANAGER: &str = "/bin/launchctl";
/// The folder holding the browsers' profile folders, relative to the home folder.
pub const BROWSER_PROFILES_IN_HOME: &str = "Library/Application Support";
/// Browsers and their profile folders inside [`BROWSER_PROFILES_IN_HOME`].
pub const BROWSERS: &[(&str, &str)] = &[
    ("Google Chrome", "Google/Chrome"),
    ("Google Chrome Beta", "Google/Chrome Beta"),
    ("Google Chrome Canary", "Google/Chrome Canary"),
    ("Chromium", "Chromium"),
    ("Brave", "BraveSoftware/Brave-Browser"),
    ("Microsoft Edge", "Microsoft Edge"),
];
/// The folder inside a browser's profile folder that holds host manifests.
pub const NATIVE_HOSTS_DIR: &str = "NativeMessagingHosts";
/// The menu bar program inside its application bundle, relative to the folder of the companion's binaries (the
/// state folder's `bin/`, or the build's `target/<profile>/`): the bundle gives its notifications a name and an icon.
pub const MENU_BAR_IN_BIN: &str =
    "helpers.noindex/DevTab.Dev Companion.app/Contents/MacOS/devtab-menubar";

/// The service manager as the person reads it, and its program's name.
pub const SERVICE_MANAGER_NAME: &str = "launchd";
pub const SERVICE_TOOL: &str = "launchctl";
/// What the service manager calls the supervisor's registration.
pub const AGENT_KIND: &str = "launchd agent";
/// The file name of an agent `label`, inside [`AGENT_DIR_IN_HOME`].
pub fn agent_file_name(label: &str) -> String {
    format!("{label}.plist")
}

/// The commands (arguments of [`SERVICE_MANAGER`]) for `action` on the agent `label` of the user `uid` whose agent
/// file is `file`, in order.
pub fn service_commands(
    action: super::ServiceAction,
    label: &str,
    uid: u32,
    file: &str,
) -> Vec<Vec<String>> {
    use super::ServiceAction as A;
    let target = format!("gui/{uid}/{label}");
    vec![match action {
        A::Loaded => vec!["print".into(), target],
        A::Load => vec!["bootstrap".into(), format!("gui/{uid}"), file.into()],
        A::Start => vec!["kickstart".into(), target],
        A::Restart => vec!["kickstart".into(), "-k".into(), target],
        A::Unload => vec!["bootout".into(), target],
    }]
}

/// The file manager and its menu of "Open With", as the companion's sentences name them.
pub const FILE_MANAGER: &str = "Finder";
pub const OPEN_WITH_MENU: &str = "Finder's Open With";
