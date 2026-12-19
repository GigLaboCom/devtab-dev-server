//! `devtab uninstall [--purge]`: what `devtab init` and an install put on this machine, taken away again, in the order
//! `packaging/uninstall-dev.sh` takes it — the system's entries, the menu bar's icon, the companion itself, the
//! browsers' host, the service manager's agent, the command on `PATH`, the programs, and with `--purge` the state
//! folder. Each step runs even when one before it failed; the exit code says that one did.
//!
//! A startup file loses a line only when the line is exactly one the install script writes ([`SH_PATH_LINE`],
//! [`FISH_PATH_LINE`]; a test holds `packaging/install.sh.in` to them), and only a file under the home folder.

use crate::cli::UninstallArgs;
use crate::run::Done;
use devtab_companion_api::layout::Layout;

/// The line the install script adds to a shell's startup file (`sh_path_line` in `packaging/install.sh.in`).
pub const SH_PATH_LINE: &str = r#"export PATH="$HOME/.local/bin:$PATH" # DevTab.Dev"#;

/// The line it puts in fish's `conf.d/devtab.fish` (`fish_path_line`).
pub const FISH_PATH_LINE: &str =
    "contains -- $HOME/.local/bin $PATH; or set -gx PATH $HOME/.local/bin $PATH # DevTab.Dev";

/// `text` without the lines that are exactly [`SH_PATH_LINE`] or [`FISH_PATH_LINE`] (spaces and a `\r` at a line's
/// end aside); `None` when it has none of them.
pub fn without_path_line(text: &str) -> Option<String> {
    let mut kept = String::with_capacity(text.len());
    let mut removed = false;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r', ' ', '\t']);
        if bare == SH_PATH_LINE || bare == FISH_PATH_LINE {
            removed = true;
        } else {
            kept.push_str(line);
        }
    }
    removed.then_some(kept)
}

pub fn run(layout: &Layout, a: &UninstallArgs) -> Done {
    #[cfg(windows)]
    {
        let _ = (layout, a);
        Err(crate::run::fail(
            crate::run::EXIT_FAILED,
            "on Windows this version does not remove itself: remove it as the install guide says \
             (packaging\\uninstall-dev.ps1 for a development install)",
        ))
    }
    #[cfg(not(windows))]
    {
        imp::run(layout, a)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::without_path_line;
    use crate::cli::UninstallArgs;
    use crate::elevate;
    use crate::run::{
        Done, EXIT_FAILED, EXIT_REFUSED, Fail, admin, end_stop, fail, gone, launchctl_loaded,
        menubar_off, parse, reload_agent_files, remove_host, run_service, service_line, uid,
        wait_for_companion,
    };
    use devtab_companion_api::LAUNCHD_LABEL;
    use devtab_companion_api::admin::{AdminRequest, IntegrationEntry, IntegrationShown};
    use devtab_companion_api::layout::Layout;
    use devtab_companion_api::platform::{
        COMMAND_LINK_IN_HOME, STARTUP_FILES_IN_HOME, ServiceAction,
    };
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    pub(super) fn run(layout: &Layout, a: &UninstallArgs) -> Done {
        if a.purge && !a.yes && !a.dry_run {
            confirm_purge(layout)?;
        }
        let mut failed: Vec<&str> = Vec::new();
        println!("1. Open With and links");
        if !integrations_off(layout, a.dry_run) {
            failed.push("Open With and links");
        }
        println!("2. Menu bar");
        if let Err(Fail(_, m)) = menubar_off(layout, a.dry_run) {
            println!("   not off: {m}");
            failed.push("the menu bar");
        }
        #[cfg(target_os = "macos")]
        menu_bar_login_record(layout, a.dry_run);
        println!("3. Companion");
        if !stop(layout, a.dry_run) {
            failed.push("stopping the companion");
        }
        println!("4. Browser host");
        if remove_host(layout, a.dry_run) == 0 {
            println!("   no manifest to remove");
        }
        println!("5. Background agent {LAUNCHD_LABEL}");
        if !agent_off(layout, a.dry_run) {
            failed.push("the background agent");
        }
        println!("6. The devtab command");
        if !command_off(layout, a.dry_run) {
            failed.push("the devtab command");
        }
        println!("7. Programs");
        if !programs_off(layout, a.dry_run) {
            failed.push("the programs");
        }
        if a.purge {
            println!("8. State");
            if !state_off(layout, a.dry_run) {
                failed.push("the state folder");
            }
        }
        println!();
        if a.dry_run {
            println!("(dry run: nothing was removed or run)");
        } else if a.purge {
            println!("The companion is removed, with everything it kept.");
        } else {
            println!(
                "The companion is removed. Its state stays in {} (your projects list, settings, local history, the \
                 journal): an install takes it up again; delete that folder to remove it too.",
                layout.display(&layout.root)
            );
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(fail(
                EXIT_FAILED,
                format!("not everything was removed: {}", failed.join(", ")),
            ))
        }
    }

    /// `--purge` deletes what cannot be brought back: asked on this terminal, refused without one.
    fn confirm_purge(layout: &Layout) -> Done {
        if !elevate::has_terminal() {
            return Err(fail(
                EXIT_REFUSED,
                "--purge also deletes your projects list and local history: add --yes to confirm (there is no \
                 terminal to ask on); nothing was removed",
            ));
        }
        let answer = elevate::read_line(&format!(
            "--purge also deletes {}: your projects list, settings and local history. Delete them? [y/N] ",
            layout.display(&layout.root)
        ));
        match answer.as_deref().map(str::trim) {
            Some("y" | "Y" | "yes") => Ok(()),
            _ => Err(fail(EXIT_REFUSED, "not confirmed: nothing was removed")),
        }
    }

    /// Step 1. Only the companion takes its helpers off; one that does not run is started for it when a helper was
    /// ever placed (its record, `integration.json`, exists), as `devtab start` starts it.
    fn integrations_off(layout: &Layout, dry_run: bool) -> bool {
        let running = admin(layout, &AdminRequest::Status).is_ok();
        let recorded = layout.integration().is_file();
        if !running && !recorded {
            println!("   none was turned on");
            return true;
        }
        if dry_run {
            println!(
                "   would ask the companion to take them off (`devtab integrate off all`){}",
                if running { "" } else { ", started for it" }
            );
            return true;
        }
        if !running && !start(layout) {
            println!(
                "   not taken off: the companion did not start; a helper `devtab integrate on` placed stays until you \
                 delete it"
            );
            return false;
        }
        let request = AdminRequest::IntegrateOff {
            entry: IntegrationEntry::All,
        };
        match admin(layout, &request).and_then(parse::<IntegrationShown>) {
            Ok(shown) if shown.done.is_empty() => {
                println!("   none was on");
                true
            }
            Ok(shown) => {
                for line in &shown.done {
                    println!("   {line}");
                }
                true
            }
            Err(Fail(_, m)) => {
                println!("   not taken off: {m}");
                false
            }
        }
    }

    /// The companion started through its agent, when that is loaded; whether it answers.
    fn start(layout: &Layout) -> bool {
        let Some(uid) = uid(layout) else {
            return false;
        };
        if launchctl_loaded(layout, LAUNCHD_LABEL) != Some(true) {
            return false;
        }
        end_stop(layout);
        run_service(uid, ServiceAction::Start, LAUNCHD_LABEL, Path::new("")).unwrap_or(false)
            && wait_for_companion(layout, Duration::from_secs(10))
    }

    /// Step 2, macOS: start at login turned off (`launchctl disable`, the menu bar's Settings) is kept by launchd
    /// past the agent, and would keep a later install's icon from starting at login: the record is cleared.
    #[cfg(target_os = "macos")]
    fn menu_bar_login_record(layout: &Layout, dry_run: bool) {
        use devtab_companion_api::MENU_BAR_LAUNCHD_LABEL;
        let Some(uid) = uid(layout) else {
            return;
        };
        let disabled =
            crate::run::launchctl_output(&["print-disabled".to_owned(), format!("gui/{uid}")])
                .is_some_and(|out| {
                    devtab_companion_api::autostart::launchd_disabled(&out, MENU_BAR_LAUNCHD_LABEL)
                });
        if !disabled {
            return;
        }
        let args = [
            "enable".to_owned(),
            format!("gui/{uid}/{MENU_BAR_LAUNCHD_LABEL}"),
        ];
        if dry_run {
            println!("   would run: launchctl {}", args.join(" "));
        } else if crate::run::run_launchctl(&args).unwrap_or(false) {
            println!(
                "   cleared launchd's record that the menu bar program does not start at login"
            );
        }
    }

    /// Step 3, as `devtab stop`.
    fn stop(layout: &Layout, dry_run: bool) -> bool {
        if admin(layout, &AdminRequest::Status).is_err() {
            println!("   not running");
            return true;
        }
        if dry_run {
            println!("   would stop it (`devtab stop`)");
            return true;
        }
        if admin(layout, &AdminRequest::Stop).is_ok() && gone(layout) {
            println!("   stopped");
            true
        } else {
            println!("   it is still answering");
            false
        }
    }

    /// Step 5: the agent unloaded and its file removed (launchd's property list, systemd's unit).
    fn agent_off(layout: &Layout, dry_run: bool) -> bool {
        let path = layout.launch_agent_plist();
        let Some(uid) = uid(layout) else {
            println!("   the home folder cannot be read");
            return false;
        };
        let loaded = launchctl_loaded(layout, LAUNCHD_LABEL) == Some(true);
        let there = path.is_file();
        let unload = service_line(layout, uid, ServiceAction::Unload, LAUNCHD_LABEL, &path);
        if !loaded && !there {
            println!("   not set up");
            return true;
        }
        if dry_run {
            if loaded {
                println!("   would run: {unload}");
            }
            if there {
                println!("   would remove {}", layout.display(&path));
            }
            return true;
        }
        let mut done = true;
        if loaded {
            if run_service(uid, ServiceAction::Unload, LAUNCHD_LABEL, &path).unwrap_or(false) {
                println!("   unloaded: {unload}");
            } else {
                println!("   {unload} failed");
                done = false;
            }
        }
        if there {
            match std::fs::remove_file(&path) {
                Ok(()) => println!("   removed {}", layout.display(&path)),
                Err(e) => {
                    println!("   cannot remove {}: {e}", layout.display(&path));
                    done = false;
                }
            }
            reload_agent_files();
        }
        done
    }

    /// Step 6: `~/.local/bin/devtab` when it links into the state folder, and the marked line of each startup file.
    fn command_off(layout: &Layout, dry_run: bool) -> bool {
        let mut done = true;
        let link = layout.home.join(COMMAND_LINK_IN_HOME);
        let shown = layout.display(&link);
        match std::fs::read_link(&link) {
            Ok(target) if target.starts_with(&layout.root) => {
                if dry_run {
                    println!("   would remove {shown}");
                } else if let Err(e) = std::fs::remove_file(&link) {
                    println!("   cannot remove {shown}: {e}");
                    done = false;
                } else {
                    println!("   removed {shown}");
                }
            }
            Ok(target) => println!(
                "   left {shown}: it links to {}, not into the companion's folder",
                target.display()
            ),
            Err(_) if std::fs::symlink_metadata(&link).is_ok() => {
                println!("   left {shown}: it is not a link to the companion");
            }
            Err(_) => println!("   no {shown}"),
        }
        let mut found = false;
        for file in startup_files(layout) {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let Some(kept) = without_path_line(&text) else {
                continue;
            };
            found = true;
            let shown = layout.display(&file);
            if dry_run {
                println!("   would remove the line marked # DevTab.Dev from {shown}");
                continue;
            }
            // Written in place, not renamed over: a startup file that is a link (a dotfiles folder) stays one.
            let written = if kept.trim().is_empty() {
                std::fs::remove_file(&file)
            } else {
                std::fs::write(&file, kept)
            };
            match written {
                Ok(()) => println!("   removed the line marked # DevTab.Dev from {shown}"),
                Err(e) => {
                    println!("   cannot change {shown}: {e}");
                    done = false;
                }
            }
        }
        if !found {
            println!("   no startup file has the line marked # DevTab.Dev");
        }
        done
    }

    /// The startup files the install script may have written: the usual ones, zsh's under `ZDOTDIR` and fish's under
    /// `XDG_CONFIG_HOME` as this shell names them; only under the home folder.
    fn startup_files(layout: &Layout) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = STARTUP_FILES_IN_HOME
            .iter()
            .map(|name| layout.home.join(name))
            .collect();
        let dir = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.starts_with(&layout.home))
        };
        let more = [
            dir("ZDOTDIR").map(|d| d.join(".zshrc")),
            dir("XDG_CONFIG_HOME").map(|d| d.join("fish/conf.d/devtab.fish")),
        ];
        for file in more.into_iter().flatten() {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }

    /// Step 7: the programs and what updates downloaded.
    fn programs_off(layout: &Layout, dry_run: bool) -> bool {
        let mut done = true;
        let mut any = false;
        for path in [
            layout.bin(),
            layout.bin_previous(),
            layout.root.join("bin.new"),
            layout.versions(),
            layout.updates(),
        ] {
            if std::fs::symlink_metadata(&path).is_err() {
                continue;
            }
            any = true;
            let shown = layout.display(&path);
            if dry_run {
                println!("   would remove {shown}");
            } else if let Err(e) = remove_all(&path) {
                println!("   cannot remove {shown}: {e}");
                done = false;
            } else {
                println!("   removed {shown}");
            }
        }
        if !any {
            println!("   no programs in {}", layout.display(&layout.root));
        }
        done
    }

    /// Step 8, `--purge`: the whole state folder.
    fn state_off(layout: &Layout, dry_run: bool) -> bool {
        let shown = layout.display(&layout.root);
        if std::fs::symlink_metadata(&layout.root).is_err() {
            println!("   no {shown}");
            return true;
        }
        if dry_run {
            println!("   would remove {shown}");
            return true;
        }
        match remove_all(&layout.root) {
            Ok(()) => {
                println!("   removed {shown}");
                true
            }
            Err(e) => {
                println!("   cannot remove {shown}: {e}");
                false
            }
        }
    }

    /// A folder with what is in it, or a file or a link (never what a link names).
    fn remove_all(path: &Path) -> std::io::Result<()> {
        if std::fs::symlink_metadata(path)?.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_install_scripts_own_lines_go() {
        let text = format!(
            "# mine\nexport PATH=\"$HOME/bin:$PATH\"\n{SH_PATH_LINE}\nalias ll='ls -l'\n{SH_PATH_LINE}  \r\n"
        );
        assert_eq!(
            without_path_line(&text).as_deref(),
            Some("# mine\nexport PATH=\"$HOME/bin:$PATH\"\nalias ll='ls -l'\n")
        );
        assert_eq!(
            without_path_line(&format!("{FISH_PATH_LINE}\n")).as_deref(),
            Some("")
        );
        // A line that only resembles one, or carries the mark in a comment of its own, stays.
        for other in [
            "export PATH=\"$HOME/.local/bin:$PATH\"",
            "# DevTab.Dev",
            "export PATH=\"$HOME/.local/bin:$PATH\" # DevTab.Dev and mine",
            "  export PATH=\"$HOME/.local/bin:$PATH\" # DevTab.Dev",
        ] {
            assert_eq!(without_path_line(&format!("{other}\n")), None, "{other}");
        }
        assert_eq!(without_path_line(SH_PATH_LINE).as_deref(), Some(""));
    }

    #[test]
    fn the_install_script_writes_the_lines_uninstall_removes() {
        let template = include_str!("../../../packaging/install.sh.in");
        assert!(
            template.contains(&format!("sh_path_line='{SH_PATH_LINE}'")),
            "packaging/install.sh.in no longer writes SH_PATH_LINE"
        );
        assert!(
            template.contains(&format!("fish_path_line='{FISH_PATH_LINE}'")),
            "packaging/install.sh.in no longer writes FISH_PATH_LINE"
        );
    }
}
