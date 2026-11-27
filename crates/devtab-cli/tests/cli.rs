//! `devtab` against a temporary `HOME` and stand-ins: a `launchctl` on `PATH` that records its arguments (and, for
//! `bootstrap`, starts `devtabd` the way launchd would), browser profile folders under the temporary home. Nothing
//! here touches the real launchd, browsers or `~/Library`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::unnecessary_wraps,
    clippy::match_same_arms
)] // test code

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Home {
    dir: PathBuf,
}

impl Home {
    fn new(label: &str) -> Self {
        let dir = workspace()
            .join(".state/test-tmp")
            .join(format!("cli-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let dir = dir.canonicalize().unwrap();
        // The stand-in launchctl: records every call; like launchd, `bootstrap` loads the agent once (and starts
        // devtabd), and `print` answers whether it is loaded.
        let devtabd = Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name("devtabd");
        let stand_in = format!(
            "#!/bin/sh\necho \"$@\" >> '{log}'\ncase \"$1\" in\n  bootstrap) [ -e '{loaded}' ] && exit 5; touch '{loaded}'; HOME='{home}' nohup '{devtabd}' >/dev/null 2>&1 & exit 0 ;;\n  print) [ -e '{loaded}' ] ;;\n  *) exit 0 ;;\nesac\n",
            log = dir.join("launchctl.log").display(),
            loaded = dir.join("loaded").display(),
            home = dir.join("home").display(),
            devtabd = devtabd.display(),
        );
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin/launchctl"), stand_in).unwrap();
        std::fs::set_permissions(
            dir.join("bin/launchctl"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        Self { dir }
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn devtab(&self, args: &[&str], cwd: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_devtab"))
            .args(args)
            .env("HOME", self.home())
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("bin").display()),
            )
            .current_dir(cwd)
            .output()
            .unwrap()
    }

    fn launchctl_calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("launchctl.log")).unwrap_or_default()
    }

    fn state(&self) -> PathBuf {
        self.home().join("Library/Application Support/DevTab.Dev")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_devtab"))
            .arg("stop")
            .env("HOME", self.home())
            .env("PATH", "/usr/bin:/bin")
            .output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";

#[test]
fn install_host_writes_validated_manifests_and_removes_them() {
    let h = Home::new("host");
    let bad = h.devtab(
        &["install-host", "--dev", "--extension-id", "not-an-id"],
        &h.home(),
    );
    assert_eq!(bad.status.code(), Some(2), "{}", text(&bad));
    let no_dev = h.devtab(&["install-host", "--extension-id", ID], &h.home());
    assert_eq!(no_dev.status.code(), Some(2), "{}", text(&no_dev));
    let none_found = h.devtab(&["install-host", "--dev", "--extension-id", ID], &h.home());
    assert_eq!(none_found.status.code(), Some(1), "{}", text(&none_found));

    let chrome = h.home().join("Library/Application Support/Google/Chrome");
    std::fs::create_dir_all(&chrome).unwrap();
    let custom = h.dir.join("test-profile");
    let dry = h.devtab(
        &["install-host", "--dev", "--extension-id", ID, "--dry-run"],
        &h.home(),
    );
    assert!(dry.status.success(), "{}", text(&dry));
    assert!(
        !chrome.join("NativeMessagingHosts").exists(),
        "a dry run wrote something"
    );

    let ok = h.devtab(&["install-host", "--dev", "--extension-id", ID], &h.home());
    assert!(ok.status.success(), "{}", text(&ok));
    let manifest = chrome.join("NativeMessagingHosts/dev.devtab.companion.json");
    let m: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    assert_eq!(m["name"], "dev.devtab.companion");
    assert_eq!(m["type"], "stdio");
    assert_eq!(
        m["allowed_origins"],
        serde_json::json!([format!("chrome-extension://{ID}/")])
    );
    assert!(m["path"].as_str().unwrap().ends_with("devtab-host"));
    let ok = h.devtab(
        &[
            "install-host",
            "--dev",
            "--extension-id",
            ID,
            "--browser-dir",
            custom.to_str().unwrap(),
        ],
        &h.home(),
    );
    assert!(ok.status.success(), "{}", text(&ok));
    assert!(
        custom
            .join("NativeMessagingHosts/dev.devtab.companion.json")
            .is_file()
    );
    let host = h.state().join("host.toml");
    assert_eq!(
        std::fs::metadata(&host).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(std::fs::read_to_string(&host).unwrap().contains(ID));

    let removed = h.devtab(&["install-host", "--remove"], &h.home());
    assert!(removed.status.success(), "{}", text(&removed));
    assert!(
        !manifest.exists()
            && !custom
                .join("NativeMessagingHosts/dev.devtab.companion.json")
                .exists()
            && !host.exists()
    );
}

#[test]
fn init_dry_run_writes_nothing_and_runs_nothing() {
    let h = Home::new("dry");
    let out = h.devtab(&["init", "--extension-id", ID, "--dry-run"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    let t = text(&out);
    assert!(
        t.contains("would write ~/Library/LaunchAgents/dev.devtab.companion.plist")
            && t.contains("<key>RunAtLoad</key>"),
        "{t}"
    );
    assert!(!h.home().join("Library/LaunchAgents").exists());
    assert_eq!(h.launchctl_calls(), "");
}

#[test]
fn init_registers_the_agent_through_launchctl_and_the_companion_answers() {
    let h = Home::new("init");
    std::fs::create_dir_all(h.home().join("Library/Application Support/Google/Chrome")).unwrap();
    let out = h.devtab(&["init", "--extension-id", ID], &h.home());
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    let plist = std::fs::read_to_string(
        h.home()
            .join("Library/LaunchAgents/dev.devtab.companion.plist"),
    )
    .unwrap();
    assert!(
        plist.contains("<string>dev.devtab.companion</string>")
            && plist.contains("devtabd</string>"),
        "{plist}"
    );
    let calls = h.launchctl_calls();
    assert_eq!(calls.matches("bootstrap").count(), 1, "{calls}");
    let uid = std::fs::metadata(h.home())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap();
    assert!(
        calls.contains(&format!("print gui/{uid}/dev.devtab.companion")),
        "{calls}"
    );
    assert!(
        calls.contains(&format!(
            "bootstrap gui/{uid} {}",
            h.home()
                .join("Library/LaunchAgents/dev.devtab.companion.plist")
                .display()
        )),
        "{calls}"
    );
    assert!(t.contains("the companion answers"), "{t}");
    assert!(h.home().join("Library/Application Support/Google/Chrome/NativeMessagingHosts/dev.devtab.companion.json").is_file());
    // Running it again changes nothing that is set up.
    let again = h.devtab(&["init", "--extension-id", ID], &h.home());
    assert!(again.status.success(), "{}", text(&again));
    assert_eq!(
        h.launchctl_calls().matches("bootstrap").count(),
        1,
        "a loaded agent is not loaded again"
    );
    let status = h.devtab(&["status"], &h.home());
    assert!(text(&status).contains("companion"), "{}", text(&status));
}

#[test]
fn add_is_only_for_the_current_folder_and_needs_the_companion() {
    let h = Home::new("add");
    let project = h.dir.join("p");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let elsewhere = h.devtab(&["add", project.to_str().unwrap()], &h.home());
    assert_eq!(elsewhere.status.code(), Some(3), "{}", text(&elsewhere));
    assert!(text(&elsewhere).contains("cd"), "{}", text(&elsewhere));
    let up = h.devtab(&["add", ".."], &project);
    assert_eq!(up.status.code(), Some(3), "{}", text(&up));
    let not_running = h.devtab(&["add"], &project);
    assert_eq!(not_running.status.code(), Some(4), "{}", text(&not_running));
    assert!(
        text(&not_running).contains("devtab start"),
        "{}",
        text(&not_running)
    );
    let status = h.devtab(&["status"], &h.home());
    assert_eq!(status.status.code(), Some(4));
}

#[test]
fn about_and_completions() {
    let h = Home::new("about");
    let about = h.devtab(&["about"], &h.home());
    let t = text(&about);
    assert!(
        t.contains("openidea-server 0.1.44")
            && t.contains("95ae453f")
            && t.contains("Apache License 2.0"),
        "{t}"
    );
    let licence = h.devtab(&["about", "--licence"], &h.home());
    assert!(
        text(&licence).contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION")
    );
    let zsh = h.devtab(&["completions", "zsh"], &h.home());
    assert!(text(&zsh).contains("#compdef devtab"));
}
