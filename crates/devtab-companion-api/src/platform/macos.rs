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
/// Where the menu bar program's icon is, as the person reads it.
pub const MENU_BAR_PLACE: &str = "menu bar";

/// Folders the system guards from a program in the background (macOS's privacy controls, TCC): the first use of a
/// file inside them by the supervisor, a launchd agent, asks the person to allow it, or is refused until allowed in
/// System Settings, Privacy & Security, Files and Folders. Relative to the home folder, with how to name each.
/// `devtab scratch dir` warns when the scratches' folder is inside one.
pub const SYSTEM_GUARDED_IN_HOME: &[(&str, &str)] = &[
    ("Desktop", "the Desktop folder"),
    ("Documents", "the Documents folder"),
    ("Downloads", "the Downloads folder"),
    ("Library/Mobile Documents", "iCloud Drive"),
    (
        "Library/CloudStorage",
        "a cloud storage folder (File Provider)",
    ),
];
/// Absolute folders the system guards the same way: other volumes (removable and network ones).
pub const SYSTEM_GUARDED: &[(&str, &str)] =
    &[("/Volumes", "another volume (removable or network)")];

/// The bundle identifier of a browser's application: what a helper the person just started (the "Open With"
/// helper, the menu bar program after its window to choose a file) yields its activation to, so that the browser
/// can come in front.
pub fn browser_bundle_id(kind: crate::admin::BrowserKind) -> &'static str {
    use crate::admin::BrowserKind;
    match kind {
        BrowserKind::Chrome => "com.google.Chrome",
        BrowserKind::Edge => "com.microsoft.edgemac",
        BrowserKind::Brave => "com.brave.Browser",
        BrowserKind::Vivaldi => "com.vivaldi.Vivaldi",
        BrowserKind::Chromium => "org.chromium.Chromium",
    }
}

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

/// Who keeps a browser's data folder closed to the companion, as a sentence names it at its start.
pub const DATA_CLOSED_BY: &str = "macOS";

/// The file manager and its menu of "Open With", as the companion's sentences name them.
pub const FILE_MANAGER: &str = "Finder";
pub const OPEN_WITH_MENU: &str = "Finder's Open With";
