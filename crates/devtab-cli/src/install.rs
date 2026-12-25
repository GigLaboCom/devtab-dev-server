//! What `devtab init`, `devtab menubar on` and `devtab install-host` write: the supervisor's and the menu bar
//! program's agent files (macOS: the launchd agents' property lists; Linux: `systemd --user` units; Windows: the Task
//! Scheduler's task definitions) and the Native Messaging host manifests, every path derived from `HOME`.

use devtab_companion_api::NATIVE_HOST_NAME;
use devtab_companion_api::layout::{HostConfig, Layout, extension_origin, valid_extension_id};
use std::path::{Path, PathBuf};

/// The Task Scheduler's task with autostart on (Windows).
#[cfg(target_os = "windows")]
pub const TASK_TEMPLATE: &str =
    include_str!("../../../packaging/taskscheduler/dev.devtab.companion.xml.in");
/// The menu bar program's task (Windows).
#[cfg(target_os = "windows")]
pub const MENU_BAR_TASK_TEMPLATE: &str =
    include_str!("../../../packaging/taskscheduler/dev.devtab.menubar.xml.in");
/// The `systemd --user` unit with autostart on (Linux).
#[cfg(target_os = "linux")]
pub const UNIT_TEMPLATE: &str =
    include_str!("../../../packaging/systemd/dev.devtab.companion.service.in");
/// The menu bar program's `systemd --user` unit, with the graphical session (Linux).
#[cfg(target_os = "linux")]
pub const MENU_BAR_UNIT_TEMPLATE: &str =
    include_str!("../../../packaging/systemd/dev.devtab.menubar.service.in");
/// The agent with autostart on.
pub const PLIST_TEMPLATE: &str =
    include_str!("../../../packaging/launchd/dev.devtab.companion.plist.in");
/// The menu bar program's agent.
pub const MENU_BAR_PLIST_TEMPLATE: &str =
    include_str!("../../../packaging/launchd/dev.devtab.menubar.plist.in");
/// The Native Messaging host manifest.
pub const MANIFEST_TEMPLATE: &str = include_str!("../../../packaging/nm-host.json.in");
/// The same for Firefox, which allows extensions by their ids.
pub const FIREFOX_MANIFEST_TEMPLATE: &str =
    include_str!("../../../packaging/nm-host-firefox.json.in");

/// Browsers whose profile folders the system knows (`platform::BROWSERS`).
pub use devtab_companion_api::platform::BROWSERS;

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The person a task runs for (`USERDOMAIN\\USERNAME`).
#[cfg(target_os = "windows")]
fn task_user() -> String {
    // A local account's domain is the computer's name; some sessions (OpenSSH's) report `WORKGROUP` instead, which
    // the Task Scheduler cannot map to an account.
    let domain = std::env::var("USERDOMAIN")
        .ok()
        .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("WORKGROUP"))
        .or_else(|| std::env::var("COMPUTERNAME").ok());
    match (domain, std::env::var("USERNAME")) {
        (Some(domain), Ok(name)) => format!("{domain}\\{name}"),
        (None, Ok(name)) => name,
        _ => String::new(),
    }
}

/// The agent's file for `devtabd` at `devtabd`: on Windows the Task Scheduler's definition of the task, which runs
/// it when this person signs in (`USERDOMAIN\\USERNAME`), in the state folder.
#[cfg(target_os = "windows")]
pub fn plist(layout: &Layout, devtabd: &Path) -> String {
    TASK_TEMPLATE
        .replace("@DEVTABD@", &xml_escape(&devtabd.to_string_lossy()))
        .replace("@STATE@", &xml_escape(&layout.root.to_string_lossy()))
        .replace("@USER@", &xml_escape(&task_user()))
}

/// The agent's property list for `devtabd` at `devtabd`.
#[cfg(target_os = "macos")]
pub fn plist(layout: &Layout, devtabd: &Path) -> String {
    PLIST_TEMPLATE
        .replace("@DEVTABD@", &xml_escape(&devtabd.to_string_lossy()))
        .replace("@LOGS@", &xml_escape(&layout.logs().to_string_lossy()))
}

/// A path in a unit's command line: in double quotes, its backslashes and quotes escaped, `%` (a specifier) doubled.
#[cfg(target_os = "linux")]
fn unit_quoted(path: &Path) -> String {
    let p = path.to_string_lossy();
    format!(
        "\"{}\"",
        p.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    )
}

/// The agent's file for `devtabd` at `devtabd`: on Linux the `systemd --user` unit (the name `plist` is the
/// command line's for every system).
#[cfg(target_os = "linux")]
pub fn plist(layout: &Layout, devtabd: &Path) -> String {
    let log = layout.stderr_log().to_string_lossy().replace('%', "%%");
    UNIT_TEMPLATE
        .replace("@DEVTABD@", &unit_quoted(devtabd))
        .replace("@STDERR_LOG@", &log)
}

/// The menu bar program's agent's property list for the program at `program` (inside its bundle).
#[cfg(target_os = "macos")]
pub fn menu_bar_plist(layout: &Layout, program: &Path) -> String {
    MENU_BAR_PLIST_TEMPLATE
        .replace("@MENUBAR@", &xml_escape(&program.to_string_lossy()))
        .replace("@LOGS@", &xml_escape(&layout.logs().to_string_lossy()))
}

/// The menu bar program's agent file for the program at `program`: on Linux its `systemd --user` unit, which starts
/// it with the graphical session (the name `plist` is the command line's for every system).
#[cfg(target_os = "linux")]
pub fn menu_bar_plist(layout: &Layout, program: &Path) -> String {
    let log = layout
        .menu_bar_stderr_log()
        .to_string_lossy()
        .replace('%', "%%");
    MENU_BAR_UNIT_TEMPLATE
        .replace("@MENUBAR@", &unit_quoted(program))
        .replace("@STDERR_LOG@", &log)
}

/// The menu bar program's agent file for the program at `program`: on Windows the Task Scheduler's definition of its
/// task, which starts it when this person signs in. Its stderr goes to its log by the program's own doing
/// (Windows has no redirection in a task).
#[cfg(target_os = "windows")]
pub fn menu_bar_plist(layout: &Layout, program: &Path) -> String {
    MENU_BAR_TASK_TEMPLATE
        .replace("@MENUBAR@", &xml_escape(&program.to_string_lossy()))
        .replace("@STATE@", &xml_escape(&layout.root.to_string_lossy()))
        .replace("@USER@", &xml_escape(&task_user()))
}

/// The menu bar program: on macOS inside `DevTab.Dev Companion.app`, elsewhere the bare program; in the state
/// folder's `bin/` (a development install), else next to `devtab` (a build's `target/<profile>/`, on macOS after
/// `cargo run -p xtask -- assemble-apps`).
pub fn menu_bar_program(layout: &Layout) -> Option<PathBuf> {
    let rel = devtab_companion_api::platform::MENU_BAR_IN_BIN;
    let installed = layout.bin().join(rel);
    if installed.is_file() {
        return Some(installed);
    }
    let me = std::env::current_exe().ok()?;
    let sibling = devtab_companion_api::platform::canonicalize(me.parent()?)
        .ok()?
        .join(rel);
    sibling.is_file().then_some(sibling)
}

/// The host manifest for the relay at `relay`, allowing `origins`.
pub fn manifest(relay: &Path, origins: &[String]) -> String {
    let path = serde_json::to_string(&relay.to_string_lossy()).unwrap_or_default();
    let origins = serde_json::to_string(origins).unwrap_or_default();
    MANIFEST_TEMPLATE
        .replace("@RELAY@", &path)
        .replace("@ORIGINS@", &origins)
}

/// The host manifest for Firefox and the relay at `relay`, allowing the extension's id there.
pub fn firefox_manifest(relay: &Path) -> String {
    let path = serde_json::to_string(&relay.to_string_lossy()).unwrap_or_default();
    let extensions =
        serde_json::to_string(&[devtab_companion_api::firefox::EXTENSION_ID]).unwrap_or_default();
    FIREFOX_MANIFEST_TEMPLATE
        .replace("@RELAY@", &path)
        .replace("@EXTENSIONS@", &extensions)
}

/// Whether `path` is the manifest for Firefox, whose form is its own.
pub fn is_firefox_manifest(layout: &Layout, path: &Path) -> bool {
    path == devtab_companion_api::firefox::manifest_file(layout)
}

/// After the manifest for Firefox at `path` was removed: its folder and the one above, each only when it is left
/// empty (Firefox makes neither: `devtab install-host` did, unless another program's host is or was there).
pub fn remove_empty_firefox_folders(path: &Path) {
    let hosts = path.parent();
    if hosts.is_some_and(|dir| std::fs::remove_dir(dir).is_ok())
        && let Some(above) = hosts.and_then(Path::parent)
    {
        let _ = std::fs::remove_dir(above);
    }
}

/// The profile folders of the browsers installed for this user.
pub fn found_browsers(layout: &Layout) -> Vec<(String, PathBuf)> {
    let support = layout
        .home
        .join(devtab_companion_api::platform::BROWSER_PROFILES_IN_HOME);
    BROWSERS
        .iter()
        .map(|(name, dir)| ((*name).to_owned(), support.join(dir)))
        .filter(|(_, dir)| dir.is_dir())
        .collect()
}

/// The manifest's file inside a browser profile folder.
pub fn manifest_path(profile: &Path) -> PathBuf {
    profile
        .join(devtab_companion_api::platform::NATIVE_HOSTS_DIR)
        .join(format!("{NATIVE_HOST_NAME}.json"))
}

/// A binary of the companion: in the state folder's `bin/` (a development install), else next to `devtab`.
pub fn companion_binary(layout: &Layout, name: &str) -> Option<PathBuf> {
    let name = &devtab_companion_api::platform::exe_name(name);
    let installed = layout.bin().join(name);
    if installed.is_file() {
        return Some(installed);
    }
    let me = std::env::current_exe().ok()?;
    let sibling = me.parent()?.join(name);
    devtab_companion_api::platform::canonicalize(sibling)
        .ok()
        .filter(|p| p.is_file())
}

/// The browsers in a sandbox (Snap, Flatpak) installed for this user, which are not registered: they cannot start the
/// relay. Named when no browser was found, so that the person knows why. A Firefox from a Snap is not one of them.
pub fn sandboxed_browsers(layout: &Layout) -> Vec<String> {
    devtab_companion_api::platform::SANDBOXED_BROWSERS
        .iter()
        .filter(|(_, dir)| layout.home.join(dir).is_dir())
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

/// What `devtab init` and `install-host` say when no browser that can start the relay was found.
pub fn no_browser_hint(layout: &Layout) -> String {
    let sandboxed = sandboxed_browsers(layout);
    let why = if sandboxed.is_empty() {
        String::new()
    } else {
        format!(
            " to register the companion in: {} run(s) in a sandbox, where this version does not register it; install \
             Google Chrome (or Chromium, Brave, Edge, Firefox) from its deb or rpm package",
            sandboxed.join(", ")
        )
    };
    format!("no browser found{why}: open the browser once, then run `devtab init` again")
}

/// What `devtab init` and `install-host` say when Firefox is there only in a sandbox, whatever other browser was
/// found; `None` when it is there as an ordinary program, or not at all.
pub fn sandboxed_firefox_hint(layout: &Layout) -> Option<String> {
    if devtab_companion_api::firefox::data_folder(&layout.home).is_some() {
        return None;
    }
    let found = sandboxed_browsers(layout);
    let firefox = found.iter().find(|name| name.starts_with("Firefox"))?;
    Some(format!(
        "not registered in {firefox}: it runs in a sandbox, where this version does not register the companion; use \
         Firefox from Mozilla's deb or rpm package"
    ))
}

/// What `devtab init` and `install-host` say after registering Firefox when it is there from a Snap: the system asks
/// before it starts the relay, once.
pub const SNAP_FIREFOX_IS_ASKED: &str = "Firefox (Snap): the first time it connects, your system asks whether Firefox \
                                         may start the companion; choose Allow (Ubuntu 24.04 waits 25 seconds for it)";

/// The shared libraries `ldd` cannot find for a program, from its output: the lines `name => not found`.
pub fn not_found_libraries(ldd_output: &str) -> Vec<String> {
    ldd_output
        .lines()
        .filter_map(|l| l.trim().strip_suffix("=> not found"))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The packages that give a missing library, as a sentence names them (Ubuntu and Debian, then Fedora).
pub fn library_packages(library: &str) -> String {
    let stem = library.split(".so").next().unwrap_or(library);
    match stem {
        "libxkbcommon-x11" => {
            "libxkbcommon-x11-0 (Ubuntu, Debian; libxkbcommon-x11 on Fedora)".to_owned()
        }
        "libxkbcommon" => "libxkbcommon0 (Ubuntu, Debian; libxkbcommon on Fedora)".to_owned(),
        "libxcb" => "libxcb1 (Ubuntu, Debian; libxcb on Fedora)".to_owned(),
        "libwayland-client" => {
            "libwayland-client0 (Ubuntu, Debian; libwayland-client on Fedora)".to_owned()
        }
        _ => format!("the package that has {library}"),
    }
}

/// Linux: the libraries the menu bar program needs and the system lacks (`ldd`), with what to install; `None` when
/// none is missing or `ldd` cannot be run. Without them the program ends at once and the tray shows no icon.
#[cfg(target_os = "linux")]
pub fn menu_bar_missing_libraries(program: &Path) -> Option<String> {
    let out = std::process::Command::new("ldd")
        .arg(program)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let missing = not_found_libraries(&String::from_utf8_lossy(&out.stdout));
    if missing.is_empty() {
        return None;
    }
    let packages: Vec<String> = missing.iter().map(|l| library_packages(l)).collect();
    Some(format!(
        "the tray program cannot start: the system lacks {}; install {} (`sudo apt install …`), then run \
         `devtab menubar on`",
        missing.join(", "),
        packages.join(", ")
    ))
}

/// The text the documentation showed before the Chrome Web Store gave the extension its id.
const STORE_ID_PLACEHOLDER: &str = "STORE_EXTENSION_ID_PENDING";

/// Checks an extension id and gives its origin.
pub fn origin_for(id: &str) -> Result<String, String> {
    if valid_extension_id(id) {
        Ok(extension_origin(id))
    } else if id == STORE_ID_PLACEHOLDER || id.contains("{{") {
        Err(format!(
            "`{id}` only stands for the store's extension id: run `devtab init` without --extension-id, or give the id \
             of your development build from chrome://extensions"
        ))
    } else {
        Err(format!(
            "`{id}` is not an extension id: it must be 32 letters a to p, as chrome://extensions shows it"
        ))
    }
}

pub fn read_host_config(layout: &Layout) -> HostConfig {
    std::fs::read_to_string(layout.host_config())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

/// Creates the file of the supervisor's stderr (0600, in `logs/` 0700) before launchd loads the agent, which would
/// create it 0644; an existing file is left as it is (`devtabd` makes it 0600 when it starts).
pub fn prepare_stderr_log(layout: &Layout) -> std::io::Result<()> {
    prepare_private_log(layout, &layout.stderr_log())
}

/// The same for the menu bar program's stderr (`devtab menubar on`); an existing file is made 0600.
pub fn prepare_menu_bar_stderr_log(layout: &Layout) -> std::io::Result<()> {
    let path = layout.menu_bar_stderr_log();
    prepare_private_log(layout, &path)?;
    devtab_companion_api::platform::set_mode(&path, 0o600)
}

fn prepare_private_log(layout: &Layout, path: &Path) -> std::io::Result<()> {
    devtab_companion_api::platform::create_dirs_with_mode(&layout.logs(), 0o700)?;
    devtab_companion_api::platform::with_mode(
        std::fs::OpenOptions::new().create(true).append(true),
        0o600,
    )
    .open(path)
    .map(drop)
}

/// Writes a file 0600 (creating its folder), replacing it atomically.
pub fn write_file(path: &Path, contents: &str, mode: u32) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("devtab-tmp");
    {
        let mut f = devtab_companion_api::platform::with_mode(
            std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true),
            mode,
        )
        .open(&tmp)?;
        f.write_all(contents.as_bytes())?;
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_ldd_cannot_find_is_named_with_its_package() {
        let out = "\tlinux-vdso.so.1 (0x00007ffd)\n\tlibxkbcommon-x11.so.0 => not found\n\
                   \tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x00007f)\n";
        assert_eq!(not_found_libraries(out), vec!["libxkbcommon-x11.so.0"]);
        assert!(not_found_libraries("\tlibc.so.6 => /lib/libc.so.6 (0x1)\n").is_empty());
        assert!(library_packages("libxkbcommon-x11.so.0").starts_with("libxkbcommon-x11-0 "));
        assert_eq!(
            library_packages("libfoo.so.3"),
            "the package that has libfoo.so.3"
        );
    }

    #[test]
    fn the_documentation_placeholder_is_explained_and_a_real_id_is_taken() {
        assert!(origin_for("abcdefghijklmnopabcdefghijklmnop").is_ok());
        let e = origin_for("STORE_EXTENSION_ID_PENDING").unwrap_err();
        assert!(e.contains("only stands for"), "{e}");
        assert!(e.contains("without --extension-id"), "{e}");
        let e = origin_for("ABC").unwrap_err();
        assert!(e.contains("32 letters a to p"), "{e}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_browser_in_a_sandbox_is_named_when_no_browser_is_found() {
        let home = std::env::temp_dir().join(format!("devtab-snap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let layout = Layout::for_home(&home);
        assert!(!no_browser_hint(&layout).contains("sandbox"));
        std::fs::create_dir_all(home.join("snap/chromium")).unwrap();
        let hint = no_browser_hint(&layout);
        assert!(hint.contains("Chromium (Snap)"), "{hint}");
        assert!(hint.contains("deb or rpm"), "{hint}");
        assert!(hint.contains("`devtab init` again"), "{hint}");
        // A Firefox from a Flatpak is said beside another browser too, until one is there that can be registered.
        assert_eq!(sandboxed_firefox_hint(&layout), None);
        std::fs::create_dir_all(home.join(".var/app/org.mozilla.firefox")).unwrap();
        let hint = sandboxed_firefox_hint(&layout).unwrap();
        assert!(
            hint.starts_with("not registered in Firefox (Flatpak)"),
            "{hint}"
        );
        std::fs::create_dir_all(home.join("snap/firefox/common/.mozilla/firefox")).unwrap();
        assert_eq!(sandboxed_firefox_hint(&layout), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_manifest_is_json_with_exactly_the_given_origins() {
        let m = manifest(
            Path::new("/x/dev \"tab\"/devtab-host"),
            &["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into()],
        );
        let v: serde_json::Value = serde_json::from_str(&m).unwrap();
        assert_eq!(v["name"], "dev.devtab.companion");
        assert_eq!(v["type"], "stdio");
        assert_eq!(v["path"], "/x/dev \"tab\"/devtab-host");
        assert_eq!(v["allowed_origins"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_manifest_for_firefox_allows_the_extension_by_its_id_there_only() {
        let m = firefox_manifest(Path::new("/x/dev \"tab\"/devtab-host"));
        let v: serde_json::Value = serde_json::from_str(&m).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "name": "dev.devtab.companion",
                "description": "DevTab.Dev companion",
                "path": "/x/dev \"tab\"/devtab-host",
                "type": "stdio",
                "allowed_extensions": [devtab_companion_api::firefox::EXTENSION_ID],
            })
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_unit_starts_the_supervisor_at_login_and_quotes_its_path() {
        let layout = Layout::for_home(Path::new("/h/a b"));
        let u = plist(&layout, Path::new("/h/a b/100%/\"x\"/devtabd"));
        assert!(
            u.contains("ExecStart=\"/h/a b/100%%/\\\"x\\\"/devtabd\"\n"),
            "{u}"
        );
        assert!(u.contains("Restart=on-failure\n"));
        assert!(u.contains("WantedBy=default.target\n"));
        assert!(
            u.contains("StandardError=append:/h/a b/.local/share/devtab/logs/devtabd.stderr.log\n")
        );
        assert!(!u.contains('@'));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_plist_names_the_supervisor_and_escapes_it() {
        let layout = Layout::for_home(Path::new("/h/a&b"));
        let p = plist(&layout, Path::new("/h/a&b/devtabd"));
        assert!(p.contains("<string>/h/a&amp;b/devtabd</string>"));
        assert!(p.contains("<key>RunAtLoad</key>"));
        assert!(!p.contains('@'));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_menu_bar_plist_names_the_program_in_its_bundle_runs_in_the_graphical_session_and_escapes_it()
     {
        let layout = Layout::for_home(Path::new("/h/a&b"));
        let program = layout
            .bin()
            .join(devtab_companion_api::platform::MENU_BAR_IN_BIN);
        let p = menu_bar_plist(&layout, &program);
        assert!(p.contains(
            "<string>/h/a&amp;b/Library/Application Support/DevTab.Dev/bin/helpers.noindex/DevTab.Dev \
             Companion.app/Contents/MacOS/devtab-menubar</string>"
        ));
        assert!(p.contains("<string>dev.devtab.menubar</string>"));
        assert!(p.contains("<string>Aqua</string>"));
        assert!(p.contains("<key>SuccessfulExit</key>"));
        assert!(!p.contains('@'));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_menu_bar_unit_starts_the_program_with_the_graphical_session_and_quotes_its_path() {
        let layout = Layout::for_home(Path::new("/h/a b"));
        let u = menu_bar_plist(&layout, Path::new("/h/a b/100%/devtab-menubar"));
        assert!(
            u.contains("ExecStart=\"/h/a b/100%%/devtab-menubar\"\n"),
            "{u}"
        );
        // With the desktop's session only: started with it, stopped with it, never without it.
        assert!(u.contains("PartOf=graphical-session.target\n"));
        assert!(u.contains("Requisite=graphical-session.target\n"));
        assert!(u.contains("WantedBy=graphical-session.target\n"));
        // Again after a failure, not after its own Quit.
        assert!(u.contains("Restart=on-failure\n"));
        assert!(u.contains(
            "StandardError=append:/h/a b/.local/share/devtab/logs/devtab-menubar.stderr.log\n"
        ));
        assert!(!u.contains('@'));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_companion_s_task_starts_at_sign_in_and_every_minute_it_is_not_running() {
        let layout = Layout::for_home(Path::new(r"C:\Users\a&b"));
        let t = plist(
            &layout,
            Path::new(r"C:\Users\a&b\AppData\Local\DevTab.Dev\bin\devtabd.exe"),
        );
        assert!(
            t.contains(
                r"<Command>C:\Users\a&amp;b\AppData\Local\DevTab.Dev\bin\devtabd.exe</Command>"
            ),
            "{t}"
        );
        assert!(t.contains(r"<URI>\DevTab.Dev\dev.devtab.companion</URI>"));
        assert!(t.contains("<LogonTrigger>"));
        // The keep-alive: a start every minute, dropped while one runs.
        assert!(t.contains("<TimeTrigger>"));
        assert!(t.contains("<Interval>PT1M</Interval>"));
        assert!(t.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(t.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        // In the person's session (the browser it starts is on their desktop), never a service's session 0.
        assert!(t.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(!t.contains('@'));
        assert!(!t.contains("<?xml"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_menu_bar_task_starts_the_program_at_sign_in_and_every_minute_it_is_not_running_and_escapes_it()
     {
        let layout = Layout::for_home(Path::new(r"C:\Users\a&b"));
        let program = layout
            .bin()
            .join(devtab_companion_api::platform::MENU_BAR_IN_BIN);
        let t = menu_bar_plist(&layout, &program);
        assert!(
            t.contains(
                r"<Command>C:\Users\a&amp;b\AppData\Local\DevTab.Dev\bin\devtab-menubar.exe</Command>"
            ),
            "{t}"
        );
        assert!(t.contains(r"<URI>\DevTab.Dev\dev.devtab.menubar</URI>"));
        assert!(t.contains("<LogonTrigger>"));
        // The keep-alive: a start every minute, dropped while one runs; the program knows the task's starts, which
        // end at once after its Quit.
        assert!(t.contains("<TimeTrigger>"));
        assert!(t.contains("<Interval>PT1M</Interval>"));
        assert!(t.contains("<Arguments>--from-task</Arguments>"));
        assert!(t.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(t.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(t.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(!t.contains('@'));
        // schtasks refuses a file that declares UTF-8.
        assert!(!t.contains("<?xml"));
    }
}
