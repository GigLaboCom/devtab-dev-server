//! Linux: the state in `~/.local/share/devtab` (the XDG data folder's default), a `systemd --user` unit in
//! `~/.config/systemd/user`, browsers' Native Messaging hosts in their configuration folders under `~/.config`.
//!
//! Every path is relative to the home folder, as on macOS, so that a temporary `HOME` moves all of them: the
//! variables `XDG_DATA_HOME` and `XDG_CONFIG_HOME` are not read. The three programs must agree on the paths whatever
//! environment each was started in (a terminal, `systemd --user`, a browser), and the supervisor replaces its own
//! environment at start.

/// The companion's state folder, relative to the home folder.
pub const STATE_IN_HOME: &str = ".local/share/devtab";
/// Where the supervisor's unit file goes, relative to the home folder (`systemd --user`'s own folder).
pub const AGENT_DIR_IN_HOME: &str = ".config/systemd/user";
/// The program that asks the service manager to start the supervisor (`systemctl --user`).
pub const SERVICE_MANAGER: &str = "/usr/bin/systemctl";
/// The folder holding the browsers' configuration folders, relative to the home folder.
pub const BROWSER_PROFILES_IN_HOME: &str = ".config";
/// Browsers and their configuration folders inside [`BROWSER_PROFILES_IN_HOME`]: the packages of the vendors and
/// of the distributions (deb, rpm). Flatpak and Snap keep theirs elsewhere and run in a sandbox that does not start a
/// host outside it: not supported, but for Firefox from a Snap ([`FIREFOX_DATA_IN_HOME`]).
pub const BROWSERS: &[(&str, &str)] = &[
    ("Google Chrome", "google-chrome"),
    ("Google Chrome Beta", "google-chrome-beta"),
    ("Google Chrome Dev", "google-chrome-unstable"),
    ("Chromium", "chromium"),
    ("Brave", "BraveSoftware/Brave-Browser"),
    ("Microsoft Edge", "microsoft-edge"),
    ("Vivaldi", "vivaldi"),
];
/// Browsers in a sandbox (Snap, Flatpak) and the folder, relative to the home folder, that shows one is installed for
/// this person. Their sandbox does not start a Native Messaging host outside it, so the companion cannot be
/// registered with them: `devtab init` names the one it sees and says to install a browser's deb or rpm package.
/// Ubuntu's own Chromium is a Snap. Its Firefox is one too and is registered: the desktop's portal starts the host for
/// it ([`FIREFOX_HOSTS_IN_HOME`]).
pub const SANDBOXED_BROWSERS: &[(&str, &str)] = &[
    ("Chromium (Snap)", "snap/chromium"),
    ("Chromium (Flatpak)", ".var/app/org.chromium.Chromium"),
    ("Google Chrome (Flatpak)", ".var/app/com.google.Chrome"),
    ("Brave (Flatpak)", ".var/app/com.brave.Browser"),
    ("Microsoft Edge (Flatpak)", ".var/app/com.microsoft.Edge"),
    ("Firefox (Flatpak)", ".var/app/org.mozilla.firefox"),
];
/// The folder inside a browser's configuration folder that holds host manifests.
pub const NATIVE_HOSTS_DIR: &str = "NativeMessagingHosts";
/// Firefox's folders of profiles, relative to the home folder: Firefox counts as installed for this person when one
/// exists. The second is where a newer Firefox keeps the profiles when it had none in the first; the last two are the
/// same folders of the Firefox from a Snap, whose home folder is its own. Not one of [`BROWSERS`]: Firefox reads the
/// manifests elsewhere and in a form of its own.
pub const FIREFOX_DATA_IN_HOME: &[&str] = &[
    ".mozilla/firefox",
    ".config/mozilla/firefox",
    "snap/firefox/common/.mozilla/firefox",
    "snap/firefox/common/.config/mozilla/firefox",
];
/// The folder Firefox reads a person's host manifests from, relative to the home folder: the same wherever the
/// profiles are. A Firefox from a Snap asks the desktop's portal to start a host instead: the portal of Ubuntu reads
/// this folder too, asks the person once and starts the host outside the sandbox. One from a Flatpak is not registered
/// ([`SANDBOXED_BROWSERS`]).
pub const FIREFOX_HOSTS_IN_HOME: &str = ".mozilla/native-messaging-hosts";
/// The menu bar program, relative to the folder of the companion's binaries: on Linux its icon is in the desktop's
/// tray (a `StatusNotifierItem`), and the program is started by its own `systemd --user` unit.
pub const MENU_BAR_IN_BIN: &str = "devtab-menubar";
/// Where the menu bar program's icon is, as the person reads it.
pub const MENU_BAR_PLACE: &str = "tray";

/// The service manager as the person reads it, and its program's name.
pub const SERVICE_MANAGER_NAME: &str = "systemd --user";
pub const SERVICE_TOOL: &str = "systemctl";
/// What the service manager calls the supervisor's registration.
pub const AGENT_KIND: &str = "systemd user unit";
/// The file name of the unit of `label`, inside [`AGENT_DIR_IN_HOME`].
pub fn agent_file_name(label: &str) -> String {
    format!("{label}.service")
}

/// The commands (arguments of [`SERVICE_MANAGER`]) for `action` on the unit of `label`, in order. `systemctl --user`
/// finds the person's own service manager through `XDG_RUNTIME_DIR`; the user id and the unit file are not needed.
/// Loading reads the unit files again first (a changed file is taken), then enables the unit, which starts it now
/// and at every login.
pub fn service_commands(
    action: super::ServiceAction,
    label: &str,
    _uid: u32,
    _file: &str,
) -> Vec<Vec<String>> {
    use super::ServiceAction as A;
    let unit = agent_file_name(label);
    let user = |args: &[&str]| -> Vec<String> {
        std::iter::once("--user")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect()
    };
    match action {
        A::Loaded => vec![user(&["is-enabled", "--quiet", &unit])],
        A::Load => vec![user(&["daemon-reload"]), user(&["enable", "--now", &unit])],
        A::Start => vec![user(&["start", &unit])],
        A::Restart => vec![user(&["restart", &unit])],
        A::Unload => vec![user(&["disable", "--now", &unit])],
    }
}

/// The commands to run after an agent's file was written while the agent is registered (enabled): systemd reads a unit
/// file again only when asked; until then it goes on with the old definition and says the file "changed on disk".
pub fn reload_commands() -> Vec<Vec<String>> {
    vec![vec!["--user".to_owned(), "daemon-reload".to_owned()]]
}

/// Who keeps a browser's data folder closed to the companion, as a sentence names it at its start.
pub const DATA_CLOSED_BY: &str = "The system";

/// The file manager and its menu of "Open With", as the companion's sentences name them (working words: the desktops
/// differ — Nautilus, Dolphin, Thunar — and none is named).
pub const FILE_MANAGER: &str = "your file manager";
pub const OPEN_WITH_MENU: &str = "the file manager's Open With";

/// Folders the system guards from a program in the background, relative to the home folder (on macOS the folders
/// of documents, TCC). Linux guards none: the supervisor, a `systemd --user` unit, reads the person's files as the
/// person does. `devtab scratch dir` warns about none.
pub const SYSTEM_GUARDED_IN_HOME: &[(&str, &str)] = &[];
/// Absolute folders the system guards the same way: none on Linux.
pub const SYSTEM_GUARDED: &[(&str, &str)] = &[];

/// The browser's desktop entry (its desktop file id): what stands on Linux for the bundle identifier a helper the
/// person just started yields its activation to, so that the browser can come in front.
pub fn browser_bundle_id(kind: crate::admin::BrowserKind) -> &'static str {
    use crate::admin::BrowserKind;
    match kind {
        BrowserKind::Chrome => "google-chrome.desktop",
        BrowserKind::Edge => "microsoft-edge.desktop",
        BrowserKind::Brave => "brave-browser.desktop",
        BrowserKind::Vivaldi => "vivaldi-stable.desktop",
        BrowserKind::Chromium => "chromium.desktop",
        BrowserKind::Firefox => "firefox.desktop",
    }
}
