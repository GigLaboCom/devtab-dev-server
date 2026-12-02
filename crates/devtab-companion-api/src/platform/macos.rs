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
