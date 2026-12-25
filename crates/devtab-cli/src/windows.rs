//! What the command line does its own way on Windows: the Native Messaging host is one manifest in the state
//! folder (`NativeMessagingHosts\dev.devtab.companion.json`), named to each browser found by a key of the person's
//! registry (`HKCU\Software\<browser>\NativeMessagingHosts\dev.devtab.companion`, default value: the manifest's
//! path), written and removed with the system's `reg.exe` — no `HKEY_LOCAL_MACHINE`, no administrator. The Task
//! Scheduler's copy of a task's definition is read with `schtasks.exe`.

use crate::install::{found_browsers, manifest, read_host_config, write_file};
use crate::run::{Done, Fail, fail, indent, save_host_config};
use devtab_companion_api::NATIVE_HOST_NAME;
use devtab_companion_api::layout::{HostConfig, Layout};
use devtab_companion_api::platform::{NATIVE_HOSTS_DIR, NATIVE_HOSTS_IN_REGISTRY, task_name};
use std::path::{Path, PathBuf};

/// The exit code of a failure (as `run`'s).
const EXIT_FAILED: u8 = 1;

/// The system's folder of programs, `%SystemRoot%\System32`.
fn system32() -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32")
}

/// `reg.exe` of the system.
fn reg_exe() -> PathBuf {
    system32().join("reg.exe")
}

/// What `devtab-menubar --quit` answered (its exit code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuBarQuit {
    /// It quit, its icon with it (0).
    Quit,
    /// None of this build was running (1); an older build has nothing to ask, and may still run.
    NoneRunning,
    /// One still runs after the program's wait (3).
    StillRunning,
    /// The program could not be run, or does not know `--quit` (an older build).
    NotAsked,
}

/// Asks the tray program that runs to quit, as its Quit does but without stopping the companion: `program --quit`
/// closes the program's own message-only window and waits for the process, a few seconds at most. Its icon goes with
/// it; the Task Scheduler's `/end` would leave the icon in the notification area until the pointer passes over it.
/// `devtab menubar off` and `devtab menubar on` ask before they end the task, which stays the fallback.
/// `run` runs it and waits for it.
pub(crate) fn quit_menu_bar(program: &Path, run: crate::run::RunProgram<'_>) -> MenuBarQuit {
    let status = run(std::process::Command::new(program)
        .arg("--quit")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()));
    match status.ok().and_then(|s| s.code()) {
        Some(0) => MenuBarQuit::Quit,
        Some(1) => MenuBarQuit::NoneRunning,
        Some(3) => MenuBarQuit::StillRunning,
        _ => MenuBarQuit::NotAsked,
    }
}

/// Whether the tray program `program` knows the keys its autostart entry and `devtab menubar off` give it:
/// `--autostart` and `--quit`. Asked without running anything: followed by `--help`, they make a program that knows them print its
/// usage and end with 0, while one of an older build stops at the first it does not know (its usage, exit code 2).
/// Under a Run value that passes `--autostart` such a program would end at each sign-in.
pub fn menu_bar_knows_task_keys(program: &Path) -> bool {
    std::process::Command::new(program)
        .args(["--autostart", "--quit", "--help"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether the Task Scheduler holds the task of the agent `label` with the definition `wanted` (what this build
/// writes), compared by what the two set (`task_definition`): its copy (`schtasks /query /xml`) is never the same
/// text. A copy that cannot be read counts as another definition: registering the task again changes nothing for
/// its running program (Windows 10 22H2: `schtasks /create /f` leaves a running instance running, and still the
/// task's — a `/run` meanwhile is dropped, `/end` ends it).
pub fn task_is(label: &str, wanted: &str) -> bool {
    std::process::Command::new(system32().join("schtasks.exe"))
        .args(["/query", "/tn", &task_name(label), "/xml"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| {
            o.status.success()
                && crate::task_definition::same(&String::from_utf8_lossy(&o.stdout), wanted)
        })
}

/// Runs `reg.exe` with `args`, quietly; whether it succeeded.
fn reg(args: &[&str]) -> Result<bool, Fail> {
    std::process::Command::new(reg_exe())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .map_err(|e| fail(EXIT_FAILED, format!("reg.exe cannot be run: {e}")))
}

/// The policy that hides the whole notification area, in the person's registry and the machine's.
const TRAY_POLICY_KEYS: &[&str] = &[
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
];

/// Whether `reg query <key> /v NoTrayItemsDisplay` lists the value set (a `REG_DWORD` other than 0).
fn policy_on(listed: &str) -> bool {
    listed.lines().any(|l| {
        let mut words = l.split_whitespace();
        words
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("NoTrayItemsDisplay"))
            && words.next() == Some("REG_DWORD")
            && words
                .next()
                .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                .is_some_and(|v| v != 0)
    })
}

/// Whether a policy (`NoTrayItemsDisplay`) hides the notification area, and with it every icon there.
pub fn tray_hidden_by_policy() -> bool {
    TRAY_POLICY_KEYS.iter().any(|key| {
        std::process::Command::new(reg_exe())
            .args(["query", key, "/v", "NoTrayItemsDisplay"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success() && policy_on(&String::from_utf8_lossy(&o.stdout)))
    })
}

/// Where the icon is, as `devtab menubar on` and `status` say it on Windows: Windows 11 puts a new program's icon
/// among the hidden icons, and a policy may hide the whole area.
/// `running`: whether the tray program runs now (`status` asks; `on` has just started it).
pub fn tray_place_words(running: bool) -> String {
    if tray_hidden_by_policy() {
        let head = if running {
            "the program runs, but a policy"
        } else {
            "the program is not running, and a policy"
        };
        format!(
            "{head} of this computer (NoTrayItemsDisplay) hides the whole notification area: no icon can show; ask \
             whoever set it, or use the shortcuts"
        )
    } else if !running {
        "no icon: the program is not running (`devtab start` or `devtab menubar on` starts it)"
            .to_owned()
    } else {
        "the icon is in the notification area; Windows may first put it among the hidden icons (the ^ arrow on the \
         taskbar): drag it out, or turn it on in Settings, Personalization, Taskbar, Other system tray icons"
            .to_owned()
    }
}

/// The keys between `HKCU\Software` and `key` (outermost first, `key` itself not among them):
/// `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\dev.devtab.companion` has `HKCU\Software\Microsoft`,
/// `HKCU\Software\Microsoft\Edge` and `…\NativeMessagingHosts`.
fn parents(key: &str) -> Vec<String> {
    let Some(rest) = key.strip_prefix(r"HKCU\Software\") else {
        return Vec::new();
    };
    let parts: Vec<&str> = rest.split('\\').collect();
    (1..parts.len())
        .map(|n| format!(r"HKCU\Software\{}", parts[..n].join("\\")))
        .collect()
}

/// Whether `reg query` lists nothing in a key: neither a value (an indented line) nor a subkey (a line naming a key
/// below it), only the key itself.
fn lists_nothing(key: &str, listed: &str) -> bool {
    let full = key.replacen("HKCU\\", "HKEY_CURRENT_USER\\", 1);
    listed
        .lines()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_end().eq_ignore_ascii_case(&full))
}

/// Whether the key `key` is there and holds nothing.
fn is_empty(key: &str) -> bool {
    std::process::Command::new(reg_exe())
        .args(["query", key])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| {
            o.status.success() && lists_nothing(key, &String::from_utf8_lossy(&o.stdout))
        })
}

/// The manifest's file: one, in the state folder.
pub fn manifest_file(layout: &Layout) -> PathBuf {
    layout
        .root
        .join(NATIVE_HOSTS_DIR)
        .join(format!("{NATIVE_HOST_NAME}.json"))
}

/// The key of the person's registry that names the manifest to the browser `name`.
pub fn registry_key(name: &str) -> Option<String> {
    NATIVE_HOSTS_IN_REGISTRY
        .iter()
        .find(|(browser, _)| *browser == name)
        .map(|(_, key)| format!(r"HKCU\{key}\{NATIVE_HOST_NAME}"))
}

/// The key of the person's registry that names Firefox's manifest to it.
pub fn firefox_registry_key() -> String {
    format!(
        r"HKCU\{}\{NATIVE_HOST_NAME}",
        devtab_companion_api::platform::FIREFOX_HOSTS_IN_REGISTRY
    )
}

/// `devtab install-host` on Windows: writes the manifest for the relay `relay`, allowing `origins`, and names it in
/// the registry key of each browser found (or each browser named by `--browser-dir`, by its data folder).
pub fn register_host(
    layout: &Layout,
    relay: &Path,
    origins: &[String],
    dirs: &[PathBuf],
    dry_run: bool,
    required: bool,
) -> Done {
    let found = found_browsers(layout);
    let targets: Vec<String> = if dirs.is_empty() {
        found.iter().map(|(name, _)| name.clone()).collect()
    } else {
        found
            .iter()
            .filter(|(_, dir)| dirs.iter().any(|d| d == dir))
            .map(|(name, _)| name.clone())
            .collect()
    };
    let firefox =
        dirs.is_empty() && devtab_companion_api::firefox::data_folder(&layout.home).is_some();
    if targets.is_empty() && !firefox {
        if !required {
            println!(
                "   no browser found: install Chrome, Edge, Brave, Chromium or Firefox, open it once, then run \
                 `devtab init` again"
            );
            return Ok(());
        }
        return Err(fail(
            EXIT_FAILED,
            "no browser found: install Chrome, Edge, Brave, Chromium or Firefox for this person first",
        ));
    }
    let mut keys: Vec<String> = targets.iter().filter_map(|t| registry_key(t)).collect();
    keys.dedup();
    // Each manifest with the keys that name it: the Chromium browsers', and Firefox's of its own form.
    let mut files: Vec<(PathBuf, String, Vec<String>)> = Vec::new();
    if !keys.is_empty() {
        files.push((manifest_file(layout), manifest(relay, origins), keys));
    }
    if firefox {
        files.push((
            devtab_companion_api::firefox::manifest_file(layout),
            crate::install::firefox_manifest(relay),
            vec![firefox_registry_key()],
        ));
    }
    let mut host: HostConfig = read_host_config(layout);
    for (path, text, keys) in &files {
        if dry_run {
            println!("   would write {}:\n{}", layout.display(path), indent(text));
            for key in keys {
                println!(
                    "   would run: reg add \"{key}\" /ve /t REG_SZ /d \"{}\" /f",
                    path.display()
                );
            }
            continue;
        }
        write_file(path, text, 0o644).map_err(|e| {
            fail(
                EXIT_FAILED,
                format!("cannot write {}: {e}", layout.display(path)),
            )
        })?;
        println!("   wrote {}", layout.display(path));
        name_in_registry(&mut host, keys, path)?;
        if !host.manifests.contains(path) {
            host.manifests.push(path.clone());
        }
    }
    if dry_run {
        return Ok(());
    }
    host.allowed_origins = origins.to_vec();
    save_host_config(layout, &host)?;
    println!("   allowed: {}", origins.join(", "));
    if firefox {
        println!(
            "   allowed in Firefox: {}",
            devtab_companion_api::firefox::EXTENSION_ID
        );
    }
    Ok(())
}

/// Names the manifest at `path` in each key, and notes them in `host`.
fn name_in_registry(host: &mut HostConfig, keys: &[String], path: &Path) -> Done {
    let value = path.to_string_lossy().into_owned();
    for key in keys {
        // The keys on the way that are not there yet (a browser that names no host yet has no
        // `NativeMessagingHosts`): `reg add` makes them, so the removal takes them away again when left empty.
        let missing: Vec<String> = parents(key)
            .into_iter()
            .skip_while(|parent| reg(&["query", parent]).unwrap_or(true))
            .collect();
        if !reg(&["add", key, "/ve", "/t", "REG_SZ", "/d", &value, "/f"])? {
            return Err(fail(EXIT_FAILED, format!("reg.exe could not write {key}")));
        }
        for parent in missing {
            if !host.registry_created.contains(&parent) {
                host.registry_created.push(parent);
            }
        }
        println!("   named it in {key}");
        if !host.registry_keys.contains(key) {
            host.registry_keys.push(key.clone());
        }
    }
    Ok(())
}

/// `devtab install-host --remove` on Windows: deletes the registry keys `install-host` wrote (only the companion's
/// own: named after its host), then the keys writing them created on the way, innermost first, each only when it
/// holds nothing now (another program's host keeps it) and only one above a key of the companion's.
pub fn remove_registry_keys(host: &HostConfig, dry_run: bool) {
    for key in &host.registry_keys {
        if !key.starts_with("HKCU\\") || !key.ends_with(&format!(r"\{NATIVE_HOST_NAME}")) {
            continue;
        }
        if dry_run {
            println!("would run: reg delete \"{key}\" /f");
        } else if reg(&["delete", key, "/f"]).unwrap_or(false) {
            println!("removed {key}");
        }
    }
    let mut created: Vec<&String> = host
        .registry_created
        .iter()
        .filter(|parent| {
            host.registry_keys.iter().any(|key| {
                key.ends_with(&format!(r"\{NATIVE_HOST_NAME}")) && parents(key).contains(parent)
            })
        })
        .collect();
    created.sort_by_key(|parent| std::cmp::Reverse(parent.len()));
    created.dedup();
    for parent in created {
        if dry_run {
            println!("would run: reg delete \"{parent}\" /f, if it is left empty");
        } else if is_empty(parent) && reg(&["delete", parent, "/f"]).unwrap_or(false) {
            println!("removed {parent}, left empty");
        }
    }
}

/// The key under which Windows knows the name of the menu bar program's notifications ("DevTab.Dev"): GPUI writes it
/// the first time the program posts one, as Windows wants for a program without a Start menu shortcut (an
/// `AppUserModelID`, the label of its task).
pub fn app_user_model_id_key() -> String {
    format!(
        r"HKCU\Software\Classes\AppUserModelId\{}",
        devtab_companion_api::MENU_BAR_LAUNCHD_LABEL
    )
}

/// The key above it, where Windows keeps the notification names of every program that registered one.
const APP_USER_MODEL_IDS: &str = r"HKCU\Software\Classes\AppUserModelId";

/// The file that says `devtab menubar on` found no [`APP_USER_MODEL_IDS`] key, next to the menu bar program's task
/// definition: the program makes that key with its own, so `off` removes it too once it is left empty.
pub fn app_user_model_ids_note(layout: &Layout) -> PathBuf {
    layout.menu_bar_agent_plist().with_file_name(format!(
        "{}.registry.txt",
        devtab_companion_api::MENU_BAR_LAUNCHD_LABEL
    ))
}

/// `devtab menubar on` on Windows: notes that no program has a notification name yet (no [`APP_USER_MODEL_IDS`]).
pub fn note_app_user_model_ids(note: &Path) {
    if !note.exists() && !reg(&["query", APP_USER_MODEL_IDS]).unwrap_or(true) {
        let _ = std::fs::write(note, format!("{APP_USER_MODEL_IDS}\n"));
    }
}

/// `devtab menubar off` on Windows: removes that key, when it is there, then [`APP_USER_MODEL_IDS`] when `on` noted
/// that it was not there before and it holds nothing now (another program's name keeps it).
pub fn remove_app_user_model_id(dry_run: bool, note: &Path) {
    let key = app_user_model_id_key();
    if reg(&["query", &key]).unwrap_or(false) {
        if dry_run {
            println!("would run: reg delete \"{key}\" /f");
        } else if reg(&["delete", &key, "/f"]).unwrap_or(false) {
            println!("removed {key}");
        }
    }
    let noted = std::fs::read_to_string(note).unwrap_or_default();
    if !noted.lines().any(|l| l.trim() == APP_USER_MODEL_IDS) {
        return;
    }
    if dry_run {
        println!("would run: reg delete \"{APP_USER_MODEL_IDS}\" /f, if it is left empty");
        return;
    }
    if is_empty(APP_USER_MODEL_IDS) && reg(&["delete", APP_USER_MODEL_IDS, "/f"]).unwrap_or(false) {
        println!("removed {APP_USER_MODEL_IDS}, left empty");
    }
    let _ = std::fs::remove_file(note);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_that_hides_the_notification_area_is_read() {
        let key = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer\r\n";
        assert!(policy_on(&format!(
            "{key}    NoTrayItemsDisplay    REG_DWORD    0x1\r\n"
        )));
        assert!(!policy_on(&format!(
            "{key}    NoTrayItemsDisplay    REG_DWORD    0x0\r\n"
        )));
        assert!(!policy_on(&format!(
            "{key}    NoDriveTypeAutoRun    REG_DWORD    0x91\r\n"
        )));
        assert!(!policy_on(""));
    }

    #[test]
    fn every_browser_has_a_key_of_the_person_s_registry_named_after_the_host() {
        for (name, _) in devtab_companion_api::platform::BROWSERS {
            let key = registry_key(name).unwrap();
            assert!(
                key.starts_with(r"HKCU\Software\")
                    && key.ends_with(r"\NativeMessagingHosts\dev.devtab.companion")
            );
        }
        assert_eq!(registry_key("Netscape"), None);
        assert_eq!(
            firefox_registry_key(),
            r"HKCU\Software\Mozilla\NativeMessagingHosts\dev.devtab.companion"
        );
        let layout = Layout::for_home(Path::new(r"C:\h\a"));
        assert!(
            manifest_file(&layout)
                .ends_with(r"DevTab.Dev\NativeMessagingHosts\dev.devtab.companion.json")
        );
        assert_ne!(
            devtab_companion_api::firefox::manifest_file(&layout),
            manifest_file(&layout)
        );
    }

    #[test]
    fn the_keys_on_the_way_to_a_host_key_are_the_ones_below_the_person_s_software() {
        assert_eq!(
            parents(r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts\dev.devtab.companion"),
            [
                r"HKCU\Software\Microsoft",
                r"HKCU\Software\Microsoft\Edge",
                r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts",
            ]
        );
        assert!(parents(r"HKLM\Software\Google\Chrome\NativeMessagingHosts\x").is_empty());
        assert!(parents(r"HKCU\Software\dev.devtab.companion").is_empty());
    }

    #[test]
    fn a_key_is_empty_only_when_reg_lists_nothing_but_the_key_itself() {
        let key = r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts";
        assert!(lists_nothing(
            key,
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Edge\\NativeMessagingHosts\r\n\r\n"
        ));
        assert!(lists_nothing(key, ""));
        // A value, a subkey (another program's host): not empty.
        assert!(!lists_nothing(
            key,
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Edge\\NativeMessagingHosts\r\n    (Default)    REG_SZ    x\r\n"
        ));
        assert!(!lists_nothing(
            key,
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Edge\\NativeMessagingHosts\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Edge\\NativeMessagingHosts\\com.example.host\r\n"
        ));
    }

    #[test]
    fn the_name_of_the_menu_bar_s_notifications_is_a_key_of_the_person_s_classes_named_after_its_task()
     {
        assert_eq!(
            app_user_model_id_key(),
            r"HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar"
        );
        assert!(app_user_model_id_key().starts_with(APP_USER_MODEL_IDS));
        // The note that the key above was not there sits with the task's definition, which the uninstall removes.
        let layout = Layout::for_home(Path::new(r"C:\h\a"));
        assert_eq!(
            app_user_model_ids_note(&layout).parent(),
            layout.menu_bar_agent_plist().parent()
        );
    }
}
