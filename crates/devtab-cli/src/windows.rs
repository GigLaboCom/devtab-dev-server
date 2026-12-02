//! What the command line does its own way on Windows: the Native Messaging host is one manifest in the state
//! folder (`NativeMessagingHosts\dev.devtab.companion.json`), named to each browser found by a key of the person's
//! registry (`HKCU\Software\<browser>\NativeMessagingHosts\dev.devtab.companion`, default value: the manifest's
//! path), written and removed with the system's `reg.exe` — no `HKEY_LOCAL_MACHINE`, no administrator.

use crate::install::{found_browsers, manifest, read_host_config, write_file};
use crate::run::{Done, Fail, fail, indent, save_host_config};
use devtab_companion_api::NATIVE_HOST_NAME;
use devtab_companion_api::layout::{HostConfig, Layout};
use devtab_companion_api::platform::{NATIVE_HOSTS_DIR, NATIVE_HOSTS_IN_REGISTRY};
use std::path::{Path, PathBuf};

/// The exit code of a failure (as `run`'s).
const EXIT_FAILED: u8 = 1;

/// `reg.exe` of the system (`%SystemRoot%\System32`).
fn reg_exe() -> PathBuf {
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32").join("reg.exe")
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
    if targets.is_empty() {
        if !required {
            println!("   no browser found: later, `devtab install-host --dev --extension-id <id>`");
            return Ok(());
        }
        return Err(fail(
            EXIT_FAILED,
            "no browser found: install Chrome, Edge, Brave or Chromium for this person first",
        ));
    }
    let text = manifest(relay, origins);
    let path = manifest_file(layout);
    let mut keys: Vec<String> = targets.iter().filter_map(|t| registry_key(t)).collect();
    keys.dedup();
    if dry_run {
        println!(
            "   would write {}:\n{}",
            layout.display(&path),
            indent(&text)
        );
        for key in &keys {
            println!(
                "   would run: reg add \"{key}\" /ve /t REG_SZ /d \"{}\" /f",
                path.display()
            );
        }
        return Ok(());
    }
    write_file(&path, &text, 0o644).map_err(|e| {
        fail(
            EXIT_FAILED,
            format!("cannot write {}: {e}", layout.display(&path)),
        )
    })?;
    println!("   wrote {}", layout.display(&path));
    let value = path.to_string_lossy().into_owned();
    let mut host: HostConfig = read_host_config(layout);
    for key in &keys {
        if !reg(&["add", key, "/ve", "/t", "REG_SZ", "/d", &value, "/f"])? {
            return Err(fail(EXIT_FAILED, format!("reg.exe could not write {key}")));
        }
        println!("   named it in {key}");
        if !host.registry_keys.contains(key) {
            host.registry_keys.push(key.clone());
        }
    }
    host.allowed_origins = origins.to_vec();
    if !host.manifests.contains(&path) {
        host.manifests.push(path);
    }
    save_host_config(layout, &host)?;
    println!("   allowed: {}", origins.join(", "));
    Ok(())
}

/// `devtab install-host --remove` on Windows: deletes the registry keys `install-host` wrote (only the companion's
/// own: named after its host).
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

/// `devtab menubar off` on Windows: removes that key, when it is there.
pub fn remove_app_user_model_id(dry_run: bool) {
    let key = app_user_model_id_key();
    if !reg(&["query", &key]).unwrap_or(false) {
        return;
    }
    if dry_run {
        println!("would run: reg delete \"{key}\" /f");
    } else if reg(&["delete", &key, "/f"]).unwrap_or(false) {
        println!("removed {key}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let layout = Layout::for_home(Path::new(r"C:\h\a"));
        assert!(
            manifest_file(&layout)
                .ends_with(r"DevTab.Dev\NativeMessagingHosts\dev.devtab.companion.json")
        );
    }

    #[test]
    fn the_name_of_the_menu_bar_s_notifications_is_a_key_of_the_person_s_classes_named_after_its_task()
     {
        assert_eq!(
            app_user_model_id_key(),
            r"HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar"
        );
    }
}
