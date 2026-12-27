//! `devtab` against a temporary `HOME` and stand-ins: a `launchctl` on `PATH` that records its arguments (and, for
//! `bootstrap` of the companion's agent, starts `devtabd` the way launchd would; the menu bar's agent is only noted
//! as loaded), browser profile folders under the temporary home, a stand-in menu bar program in the state folder's
//! `bin/`; on Linux a `systemctl` and a `busctl` instead. Nothing here touches the real launchd or systemd, the
//! session's D-Bus, browsers or `~/Library`.

// Unix only for now: its stand-in programs (the service manager, a login shell, git) are shell scripts; Windows runs its own tests of the same code paths elsewhere.
#![cfg(unix)]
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

/// `devtab-git` next to the built programs, as the install puts it there (a link to `devtab`, D52): `devtabd` does not
/// start its server without it, and no build makes it. Another test making it at the same moment is as good.
fn devtab_git() {
    let link = Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name("devtab-git");
    if std::fs::symlink_metadata(&link).is_err() {
        let _ = std::os::unix::fs::symlink("devtab", &link);
    }
}

struct Home {
    dir: PathBuf,
}

impl Home {
    fn new(label: &str) -> Self {
        devtab_git();
        let dir = workspace()
            .join(".state/test-tmp")
            .join(format!("cli-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let dir = dir.canonicalize().unwrap();
        // A stand-in login shell for devtabd's captures (the real one never runs in a test): it exports a secret
        // among the variables, records where it ran, and runs the companion's script.
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let shell = dir.join("bin/fake-shell");
        std::fs::write(
            &shell,
            format!(
                "#!/bin/sh\npwd -P > '{pwd}'\nexport PATH=\"/opt/fake/bin:$PATH\" LANG=en_US.UTF-8 TOKEN=not-kept-secret\n\
                 [ \"$1\" = \"-ilc\" ] || exit 9\nexec /bin/sh -c \"$2\"\n",
                pwd = dir.join("shell-pwd").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The stand-in launchctl: records every call; like launchd, `bootstrap` loads an agent once (the companion's
        // starts devtabd, which never looks at the machine's browsers: an applications folder of its own; the menu
        // bar's starts nothing), `kickstart` of the companion's loaded agent starts devtabd the same way, `bootout`
        // unloads one (`devtab uninstall` stops the companion first), and `print` answers whether one is loaded.
        #[cfg(target_os = "macos")]
        let devtabd = Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name("devtabd");
        #[cfg(target_os = "macos")]
        let stand_in = format!(
            "#!/bin/sh\necho \"$@\" >> '{log}'\ncase \"$1\" in\n  bootstrap) case \"$3\" in *dev.devtab.menubar*) [ -e '{loaded}-menubar' ] && exit 5; touch '{loaded}-menubar'; exit 0 ;; esac; [ -e '{loaded}' ] && exit 5; touch '{loaded}'; HOME='{home}' SHELL='{shell}' DEVTAB_APPLICATIONS='{apps}' nohup '{devtabd}' >/dev/null 2>&1 & exit 0 ;;\n  kickstart) case \"$2\" in -k|*dev.devtab.menubar*) exit 0 ;; esac; [ -e '{loaded}' ] || exit 113; HOME='{home}' SHELL='{shell}' DEVTAB_APPLICATIONS='{apps}' nohup '{devtabd}' >/dev/null 2>&1 & exit 0 ;;\n  bootout) case \"$2\" in *dev.devtab.menubar*) [ -e '{loaded}-menubar' ] || exit 3; rm -f '{loaded}-menubar' ;; *) rm -f '{loaded}' ;; esac; exit 0 ;;\n  print) case \"$2\" in *dev.devtab.menubar*) [ -e '{loaded}-menubar' ] ;; *) [ -e '{loaded}' ] ;; esac ;;\n  *) exit 0 ;;\nesac\n",
            log = dir.join("launchctl.log").display(),
            loaded = dir.join("loaded").display(),
            home = dir.join("home").display(),
            shell = shell.display(),
            apps = dir.join("Applications").display(),
            devtabd = devtabd.display(),
        );
        // On Linux the same stand-in as `systemctl --user`: `enable --now` loads (the companion's unit starts the
        // program its `ExecStart=` names), `start` of the loaded unit starts it when it does not run, `disable --now`
        // unloads, `is-enabled` answers whether one is loaded. The program runs under a process that notes its pid,
        // and is told (`DEVTAB_CGROUP`, read by a debug build) that it is in the cgroup of the companion's unit, as
        // under `systemd --user`: the supervisor says the service manager started it, however the test runs.
        #[cfg(target_os = "linux")]
        let stand_in = {
            let manager = dir.join("manager/service");
            std::fs::create_dir_all(manager.parent().unwrap()).unwrap();
            std::fs::write(
                dir.join("manager/cgroup"),
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/dev.devtab.companion.service\n",
            )
            .unwrap();
            std::fs::write(
                &manager,
                format!(
                    "#!/bin/sh\n\"$1\" &\necho $! > '{pid}'\nwait\n",
                    pid = dir.join("companion.pid").display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&manager, std::fs::Permissions::from_mode(0o755)).unwrap();
            // The stand-in `systemd-run`: what the companion starts in a scope of its own runs in place. No manager is
            // asked for its environment (`DEVTAB_BUSCTL`).
            let scope = dir.join("manager/systemd-run");
            std::fs::write(
                &scope,
                "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
            )
            .unwrap();
            std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o755)).unwrap();
            let run = format!(
                "HOME='{home}' SHELL='{shell}' DEVTAB_APPLICATIONS='{apps}' DEVTAB_CGROUP='{cgroup}' DEVTAB_SYSTEMD_RUN='{scope}' DEVTAB_BUSCTL=/bin/false nohup '{manager}' \"$(sed -n 's/^ExecStart=\"\\(.*\\)\"$/\\1/p' '{unit}')\" >/dev/null 2>&1 &",
                home = dir.join("home").display(),
                shell = shell.display(),
                apps = dir.join("Applications").display(),
                manager = manager.display(),
                cgroup = dir.join("manager/cgroup").display(),
                scope = scope.display(),
                unit = dir
                    .join("home/.config/systemd/user/dev.devtab.companion.service")
                    .display(),
            );
            format!(
                "#!/bin/sh\necho \"$@\" >> '{log}'\n[ \"$1\" = --user ] && shift\ncase \"$1\" in\n  enable) case \"$3\" in *menubar*) touch '{loaded}-menubar'; exit 0 ;; esac; [ -e '{loaded}' ] && exit 0; touch '{loaded}'; {run} exit 0 ;;\n  start) case \"$2\" in *menubar*) exit 0 ;; esac; [ -e '{loaded}' ] || exit 5; kill -0 \"$(cat '{pid}' 2>/dev/null)\" 2>/dev/null && exit 0; {run} exit 0 ;;\n  disable) case \"$3\" in *menubar*) [ -e '{loaded}-menubar' ] || exit 3; rm -f '{loaded}-menubar' ;; *) rm -f '{loaded}' ;; esac; exit 0 ;;\n  is-enabled) case \"$3\" in *menubar*) [ -e '{loaded}-menubar' ] ;; *) [ -e '{loaded}' ] ;; esac ;;\n  *) exit 0 ;;\nesac\n",
                log = dir.join("launchctl.log").display(),
                loaded = dir.join("loaded").display(),
                pid = dir.join("companion.pid").display(),
            )
        };
        let tool = dir
            .join("bin")
            .join(devtab_companion_api::platform::SERVICE_TOOL);
        std::fs::write(&tool, stand_in).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        // On Linux the stand-in `busctl` `devtab menubar status` asks whether a StatusNotifierItem host is on the
        // session's bus: none (plain GNOME), unless the test writes `sni-host`. `devtab doctor` asks it for the answer the
        // system keeps about a Firefox from a Snap: the test's `snap-answer`, else none.
        #[cfg(target_os = "linux")]
        {
            let busctl = dir.join("bin/busctl");
            std::fs::write(
                &busctl,
                format!(
                    "#!/bin/sh\ncase \"$*\" in *' Lookup ss webextensions dev.devtab.companion') exec cat '{answer}' ;; esac\n\
                     if [ -e '{host}' ]; then echo 'b true'; else echo 'b false'; fi\n",
                    answer = dir.join("snap-answer").display(),
                    host = dir.join("sni-host").display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&busctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Stand-in `pgrep` and `pkill` (Linux, where `devtab` looks for and ends the menu bar program by name): they
        // see only processes whose executable lies in this test's folder, so a test never ends the developer's own
        // tray program, nor another test's. In a folder of their own, first on PATH also for `Drop`'s `devtab stop`.
        #[cfg(target_os = "linux")]
        {
            let guard = dir.join("guard");
            std::fs::create_dir_all(&guard).unwrap();
            let pids = format!(
                "for d in /proc/[0-9]*; do e=$(readlink \"$d/exe\" 2>/dev/null) || continue; case \"$e\" in '{dir}'/*) \
                 [ \"$(basename \"$e\")\" = \"$name\" ] && echo \"${{d#/proc/}}\" ;; esac; done",
                dir = dir.display()
            );
            for (tool, act) in [
                ("pgrep", "[ -n \"$found\" ]"),
                ("pkill", "[ -n \"$found\" ] && kill $found"),
            ] {
                let path = guard.join(tool);
                std::fs::write(
                    &path,
                    format!("#!/bin/sh\nfor a; do name=$a; done\nfound=$({pids})\n{act}\n"),
                )
                .unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        // The menu bar program, where an install puts it (never run: the menu bar's agent starts nothing here).
        let program = dir
            .join("home")
            .join(devtab_companion_api::platform::STATE_IN_HOME)
            .join("bin")
            .join(devtab_companion_api::platform::MENU_BAR_IN_BIN);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn devtab(&self, args: &[&str], cwd: &Path) -> Output {
        self.devtab_of_stores("", args, cwd)
    }

    /// The same for a companion whose extension has the ids `store` in the browsers' stores (separated by commas;
    /// `devtab`: none, whatever this version knows).
    fn devtab_of_stores(&self, store: &str, args: &[&str], cwd: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_devtab"))
            .args(args)
            .env(devtab_companion_api::store::TEST_VAR, store)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_STATE_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_RUNTIME_DIR")
            .env_remove("XDG_DATA_DIRS")
            .env_remove("XDG_CONFIG_DIRS")
            .env("HOME", self.home())
            .env(
                "PATH",
                format!(
                    "{}:{}:/usr/bin:/bin",
                    self.dir.join("guard").display(),
                    self.dir.join("bin").display()
                ),
            )
            .current_dir(cwd)
            .output()
            .unwrap()
    }

    fn launchctl_calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("launchctl.log")).unwrap_or_default()
    }

    fn layout(&self) -> Layout {
        Layout::for_home(&self.home())
    }

    /// The service manager's commands for `action` on the companion's agent, each as the stand-in logs it.
    fn commands(&self, action: ServiceAction) -> Vec<String> {
        let uid = std::fs::metadata(self.home())
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .unwrap();
        let file = self.layout().launch_agent_plist();
        service_commands(action, "dev.devtab.companion", uid, &file.to_string_lossy())
            .iter()
            .map(|c| c.join(" "))
            .collect()
    }

    fn state(&self) -> PathBuf {
        self.home()
            .join(devtab_companion_api::platform::STATE_IN_HOME)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_devtab"))
            .arg("stop")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_STATE_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_RUNTIME_DIR")
            .env_remove("XDG_DATA_DIRS")
            .env_remove("XDG_CONFIG_DIRS")
            .env("HOME", self.home())
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.join("guard").display()),
            )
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

use devtab_companion_api::layout::Layout;
use devtab_companion_api::platform::{ServiceAction, service_commands};

/// The word of the stand-in's log for loading an agent, and how many agents `init` loads: the companion's and the
/// menu bar program's.
#[cfg(target_os = "macos")]
const LOAD: &str = "bootstrap";
#[cfg(target_os = "linux")]
const LOAD: &str = "enable --now";
#[cfg(not(target_os = "linux"))]
const AGENTS_AT_INIT: usize = 2;
/// Linux: only the companion's unit; the menu bar program starts at login from its XDG autostart entry.
#[cfg(target_os = "linux")]
const AGENTS_AT_INIT: usize = 1;
/// A line of the agent file that says it starts at login.
#[cfg(target_os = "macos")]
const AT_LOGIN: &str = "<key>RunAtLoad</key>";
#[cfg(target_os = "linux")]
const AT_LOGIN: &str = "WantedBy=default.target";

/// Chrome's profile folder of this system, relative to the home folder.
fn chrome_dir() -> String {
    let (_, dir) = devtab_companion_api::platform::BROWSERS[0];
    format!(
        "{}/{dir}",
        devtab_companion_api::platform::BROWSER_PROFILES_IN_HOME
    )
}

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

    let chrome = h.home().join(chrome_dir());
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

/// The manifest for Firefox in the test's home folder, and the folder that shows Firefox is there.
fn firefox_manifest(h: &Home) -> PathBuf {
    let manifest = devtab_companion_api::firefox::manifest_file(&h.layout());
    assert!(manifest.starts_with(h.home()));
    manifest
}

fn install_firefox(h: &Home) {
    std::fs::create_dir_all(
        h.home()
            .join(devtab_companion_api::platform::FIREFOX_DATA_IN_HOME[0]),
    )
    .unwrap();
}

#[test]
fn firefox_gets_a_manifest_of_its_own_only_when_it_is_there_and_loses_it_again() {
    let h = Home::new("host-firefox");
    std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
    let manifest = firefox_manifest(&h);
    let run = |args: &[&str]| {
        let out = h.devtab_of_stores(CHROME_STORE, args, &h.home());
        assert!(out.status.success(), "{}", text(&out));
        text(&out)
    };
    let doctor = || text(&h.devtab_of_stores(CHROME_STORE, &["doctor"], &h.home()));
    // Without Firefox, no word of it and no folder for it.
    let t = run(&["init", "--yes", "--no-menubar"]);
    assert!(!t.contains("Firefox"), "{t}");
    assert!(!manifest.parent().unwrap().exists());
    assert!(!doctor().contains("Firefox"));
    // Firefox came later: `doctor` says so, a dry run writes nothing, `init` registers it.
    install_firefox(&h);
    assert!(doctor().contains("not registered in Firefox: run `devtab init`"));
    let t = run(&["install-host", "--dry-run"]);
    assert!(
        t.contains("(Firefox)") && t.contains("allowed_extensions"),
        "{t}"
    );
    assert!(!manifest.exists());
    let id = devtab_companion_api::firefox::EXTENSION_ID;
    for _ in 0..2 {
        let t = run(&["init", "--yes", "--no-menubar"]);
        assert!(t.contains(&format!("allowed in Firefox: {id}\n")), "{t}");
    }
    let m: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    assert_eq!(m["name"], "dev.devtab.companion");
    assert_eq!(m["allowed_extensions"], serde_json::json!([id]));
    assert_eq!(m.get("allowed_origins"), None);
    assert!(m["path"].as_str().unwrap().ends_with("devtab-host"));
    let told = doctor();
    assert!(
        told.contains("dev.devtab.companion.json for Firefox (1 allowed extension id(s))")
            && !told.contains("not registered in Firefox"),
        "{told}"
    );
    // The other browsers' manifests and the list the relay checks are as without Firefox, and `host.toml` has no field
    // an earlier companion does not know: the id is not in it.
    assert_eq!(allowed(&h), origins(&[CHROME_STORE]));
    let host = std::fs::read_to_string(h.state().join("host.toml")).unwrap();
    assert!(
        host.contains(manifest.to_str().unwrap()) && !host.contains(id),
        "{host}"
    );
    // A manifest that lets another id in (a version whose id was another one) is told.
    std::fs::write(
        &manifest,
        r#"{"allowed_extensions": ["other@example.com"]}"#,
    )
    .unwrap();
    assert!(doctor().contains("for Firefox does not let the extension connect: run `devtab init`"));
    let t = run(&["install-host", "--remove"]);
    assert!(
        t.contains("removed ") && t.contains(&h.layout().display(&manifest)),
        "{t}"
    );
    assert!(!manifest.exists());
    // Its folder was made for it and goes with it; Firefox's own stays.
    assert!(!manifest.parent().unwrap().exists());
    assert!(devtab_companion_api::firefox::data_folder(&h.home()).is_some());
    // With no browser registered, a build without the stores' ids registers Firefox by the same command.
    let told = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        told.contains("not registered: run `devtab install-host`"),
        "{told}"
    );
}

/// A Firefox from a Snap gets the same manifest, with a word about the question the system asks; `doctor` says when the
/// answer kept is a no, and how to be asked again. Without the Snap, not a word of either.
#[cfg(target_os = "linux")]
#[test]
fn firefox_from_a_snap_is_registered_and_a_kept_no_of_the_system_is_told() {
    let h = Home::new("host-firefox-snap");
    let manifest = firefox_manifest(&h);
    let run = |args: &[&str]| text(&h.devtab_of_stores(CHROME_STORE, args, &h.home()));
    let answer = |word: &str| {
        std::fs::write(
            h.dir.join("snap-answer"),
            format!(
                r#"{{"type":"a{{sas}}v","data":[{{"snap.firefox":["{word}"]}},{{"type":"y","data":0}}]}}"#
            ),
        )
        .unwrap();
    };
    // Another Firefox: the system asks nothing about it, whatever is kept.
    install_firefox(&h);
    answer("no");
    let t = run(&["init", "--yes", "--no-menubar"]);
    assert!(t.contains("(Firefox)") && !t.contains("Snap"), "{t}");
    assert!(!run(&["doctor"]).contains("Snap"));
    std::fs::remove_dir_all(
        h.home()
            .join(devtab_companion_api::platform::FIREFOX_DATA_IN_HOME[0]),
    )
    .unwrap();
    assert!(!run(&["install-host", "--remove"]).contains("Snap"));
    assert!(!manifest.exists());
    // The Snap alone: its folder of profiles is in a home folder of its own, the manifest in the person's.
    std::fs::create_dir_all(h.home().join("snap/firefox/common/.mozilla/firefox")).unwrap();
    let t = run(&["init", "--yes", "--no-menubar"]);
    assert!(manifest.is_file(), "{t}");
    assert_eq!(t.matches("your system asks whether Firefox").count(), 1);
    assert!(!t.contains("not registered"), "{t}");
    assert!(!h.home().join(".mozilla/firefox").exists());
    assert!(run(&["doctor"]).contains("does not let it start the companion"));
    answer("yes");
    assert!(!run(&["doctor"]).contains("(Snap)"));
    std::fs::remove_file(h.dir.join("snap-answer")).unwrap();
    assert!(!run(&["doctor"]).contains("(Snap)"));
    answer("no");
    let told = run(&["doctor"]);
    assert!(
        told.contains("DeletePermission sss webextensions dev.devtab.companion snap.firefox`"),
        "{told}"
    );
    run(&["install-host", "--remove"]);
    assert!(!h.home().join(".mozilla").exists());
}

#[test]
fn firefox_alone_is_a_browser_and_another_program_s_host_stays() {
    let h = Home::new("host-firefox-alone");
    install_firefox(&h);
    let manifest = firefox_manifest(&h);
    let folder = manifest.parent().unwrap();
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join("other.json"), "{}").unwrap();
    let out = h.devtab_of_stores(CHROME_STORE, &["install-host"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(manifest.is_file());
    // The Chromium ids are allowed too, for a browser that comes later.
    let host: devtab_companion_api::layout::HostConfig =
        toml::from_str(&std::fs::read_to_string(h.state().join("host.toml")).unwrap()).unwrap();
    assert_eq!(host.allowed_origins, origins(&[CHROME_STORE]));
    assert_eq!(host.manifests, vec![manifest.clone()]);
    // A folder named with --browser-dir is that folder only.
    std::fs::remove_file(&manifest).unwrap();
    let custom = h.dir.join("test-profile");
    let out = h.devtab_of_stores(
        CHROME_STORE,
        &["install-host", "--browser-dir", custom.to_str().unwrap()],
        &h.home(),
    );
    assert!(out.status.success(), "{}", text(&out));
    assert!(!manifest.exists());
    let out = h.devtab(&["install-host", "--remove"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(folder.join("other.json").is_file());
}

/// The ids two browsers' stores could give (no extension has them).
const CHROME_STORE: &str = "cccccccccccccccccccccccccccccccc";
const EDGE_STORE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

/// The origins the manifest in Chrome's folder allows, and those of `host.toml`, which the relay checks: the same.
fn allowed(h: &Home) -> Vec<String> {
    let manifest = h
        .home()
        .join(chrome_dir())
        .join("NativeMessagingHosts/dev.devtab.companion.json");
    let m: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
    let in_manifest: Vec<String> = serde_json::from_value(m["allowed_origins"].clone()).unwrap();
    let host: devtab_companion_api::layout::HostConfig =
        toml::from_str(&std::fs::read_to_string(h.state().join("host.toml")).unwrap()).unwrap();
    assert_eq!(host.allowed_origins, in_manifest);
    in_manifest
}

fn origins(ids: &[&str]) -> Vec<String> {
    ids.iter()
        .map(|id| devtab_companion_api::layout::extension_origin(id))
        .collect()
}

#[test]
fn with_a_store_id_init_and_install_host_need_no_extension_id() {
    for (label, args) in [
        ("store-init", &["init", "--yes", "--no-menubar"][..]),
        ("store-host", &["install-host"][..]),
    ] {
        let h = Home::new(label);
        std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
        let out = h.devtab_of_stores(CHROME_STORE, args, &h.home());
        let t = text(&out);
        assert!(out.status.success(), "{t}");
        assert!(
            t.contains(&format!("allowed: chrome-extension://{CHROME_STORE}/\n")),
            "{t}"
        );
        assert!(!t.contains("--extension-id"), "{t}");
        assert_eq!(allowed(&h), origins(&[CHROME_STORE]));
        // Nothing of development in it for `doctor` to warn of.
        let doctor = text(&h.devtab_of_stores(CHROME_STORE, &["doctor"], &h.home()));
        assert!(!doctor.contains("development extension id"), "{doctor}");
        assert!(!doctor.contains("from the browser's store"), "{doctor}");
        // The second store's id, in a later version, joins it.
        let both = format!("{CHROME_STORE},{EDGE_STORE}");
        let out = h.devtab_of_stores(&both, args, &h.home());
        assert!(out.status.success(), "{}", text(&out));
        assert_eq!(allowed(&h), origins(&[CHROME_STORE, EDGE_STORE]));
    }
}

#[test]
fn a_store_id_and_a_development_id_do_not_remove_each_other() {
    let h = Home::new("store-and-dev");
    std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
    let run = |store: &str, args: &[&str]| {
        let out = h.devtab_of_stores(store, args, &h.home());
        assert!(out.status.success(), "{}", text(&out));
        text(&out)
    };
    // Set up by a companion that knew no store id, for the development extension.
    run("", &["init", "--extension-id", ID, "--yes", "--no-menubar"]);
    assert_eq!(allowed(&h), origins(&[ID]));
    let doctor = text(&h.devtab_of_stores(CHROME_STORE, &["doctor"], &h.home()));
    assert!(
        doctor.contains("does not let the extension from the browser's store connect"),
        "{doctor}"
    );
    // A dry run of the version that knows one says both and changes nothing.
    let dry = run(CHROME_STORE, &["install-host", "--dry-run"]);
    assert!(dry.contains(CHROME_STORE) && dry.contains(ID), "{dry}");
    assert_eq!(allowed(&h), origins(&[ID]));
    // `init` of that version keeps the development id, and again.
    for _ in 0..2 {
        run(CHROME_STORE, &["init", "--yes", "--no-menubar"]);
        assert_eq!(allowed(&h), origins(&[CHROME_STORE, ID]));
    }
    let doctor = text(&h.devtab_of_stores(CHROME_STORE, &["doctor"], &h.home()));
    assert!(doctor.contains("development extension id"), "{doctor}");
    // The store's own id given by hand is not a development id: no --dev, and the development one stays.
    run(
        CHROME_STORE,
        &["install-host", "--extension-id", CHROME_STORE],
    );
    assert_eq!(allowed(&h), origins(&[CHROME_STORE, ID]));
    // Another development id takes the place of the one before it, beside the store's.
    run(
        CHROME_STORE,
        &["install-host", "--dev", "--extension-id", EDGE_STORE],
    );
    assert_eq!(allowed(&h), origins(&[CHROME_STORE, EDGE_STORE]));
    // Any other id still asks for --dev.
    let out = h.devtab_of_stores(
        CHROME_STORE,
        &["install-host", "--extension-id", ID],
        &h.home(),
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("add --dev"), "{}", text(&out));
}

#[test]
fn without_a_store_id_the_host_waits_for_a_development_id() {
    let h = Home::new("no-store-id");
    std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
    let out = h.devtab(&["install-host"], &h.home());
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("store id does not exist yet"));
    let out = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    assert!(
        t.contains("3. Browser host\n   skipped: run `devtab install-host --dev"),
        "{t}"
    );
    assert!(!h.state().join("host.toml").exists());
}

#[test]
fn init_dry_run_writes_nothing_and_runs_nothing() {
    let h = Home::new("dry");
    let out = h.devtab(&["init", "--extension-id", ID, "--dry-run"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    let t = text(&out);
    let agent = h.layout().launch_agent_plist();
    assert!(
        t.contains(&format!("would write {}", h.layout().display(&agent))) && t.contains(AT_LOGIN),
        "{t}"
    );
    assert!(!agent.parent().unwrap().exists());
    assert_eq!(h.launchctl_calls(), "");
}

#[test]
fn init_without_the_menu_bar_program_says_how_to_leave_the_step_out() {
    let h = Home::new("no-menubar-program");
    // No menu bar program in bin/, and devtab with devtabd in a folder of their own: none next to it (a build's target/
    // may have one).
    std::fs::remove_file(
        h.layout()
            .bin()
            .join(devtab_companion_api::platform::MENU_BAR_IN_BIN),
    )
    .unwrap();
    let solo = h.dir.join("solo");
    std::fs::create_dir_all(&solo).unwrap();
    let built = Path::new(env!("CARGO_BIN_EXE_devtab"));
    for name in ["devtab", "devtabd"] {
        if std::fs::hard_link(built.with_file_name(name), solo.join(name)).is_err() {
            std::fs::copy(built.with_file_name(name), solo.join(name)).unwrap();
        }
    }
    let devtab = solo.join("devtab");
    let out = Command::new(&devtab)
        .args(["init", "--dry-run"])
        .env(devtab_companion_api::store::TEST_VAR, "")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_DATA_DIRS")
        .env_remove("XDG_CONFIG_DIRS")
        .env("HOME", h.home())
        .env(
            "PATH",
            format!(
                "{}:{}:/usr/bin:/bin",
                h.dir.join("guard").display(),
                h.dir.join("bin").display()
            ),
        )
        .current_dir(h.home())
        .output()
        .unwrap();
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    assert!(
        t.contains("2. Menu bar\n   not on: ")
            && t.contains("\n   to leave it out: devtab init --no-menubar\n3. Browser host"),
        "{t}"
    );
}

#[test]
fn init_registers_the_agent_through_launchctl_and_the_companion_answers() {
    let h = Home::new("init");
    std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
    let out = h.devtab(&["init", "--extension-id", ID], &h.home());
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    let agent = std::fs::read_to_string(h.layout().launch_agent_plist()).unwrap();
    #[cfg(target_os = "macos")]
    assert!(
        agent.contains("<string>dev.devtab.companion</string>")
            && agent.contains("devtabd</string>"),
        "{agent}"
    );
    #[cfg(target_os = "linux")]
    assert!(
        agent.contains("ExecStart=\"") && agent.contains("devtabd\"\n"),
        "{agent}"
    );
    let calls = h.launchctl_calls();
    // The companion's agent and the menu bar's.
    assert_eq!(calls.matches(LOAD).count(), AGENTS_AT_INIT, "{calls}");
    for command in h
        .commands(ServiceAction::Loaded)
        .into_iter()
        .chain(h.commands(ServiceAction::Load))
    {
        assert!(calls.contains(&command), "{command}: {calls}");
    }
    assert!(t.contains("the companion answers"), "{t}");
    assert!(
        h.home()
            .join(chrome_dir())
            .join("NativeMessagingHosts/dev.devtab.companion.json")
            .is_file()
    );
    // Running it again changes nothing that is set up.
    let again = h.devtab(&["init", "--extension-id", ID], &h.home());
    assert!(again.status.success(), "{}", text(&again));
    assert_eq!(
        h.launchctl_calls().matches(LOAD).count(),
        AGENTS_AT_INIT,
        "a loaded agent is not loaded again"
    );
    let status = h.devtab(&["status"], &h.home());
    assert!(text(&status).contains("companion"), "{}", text(&status));
}

/// macOS: `init` with the companion's agent loaded and the companion stopped (`devtab stop`, before an update) starts
/// it, as step 1 of its help says; with the companion running it starts nothing.
#[cfg(target_os = "macos")]
#[test]
fn init_starts_a_stopped_companion_whose_agent_is_loaded() {
    let h = Home::new("init-stopped");
    let init = |h: &Home| {
        let out = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
        assert!(out.status.success(), "{}", text(&out));
        text(&out)
    };
    let started = |h: &Home| {
        let start = &h.commands(ServiceAction::Start)[0];
        h.launchctl_calls().lines().filter(|l| l == start).count()
    };
    let first = init(&h);
    assert!(first.contains("the companion answers"), "{first}");
    let stop = h.devtab(&["stop"], &h.home());
    assert!(stop.status.success(), "{}", text(&stop));
    assert_eq!(started(&h), 0);
    let second = init(&h);
    assert!(
        second.contains("already loaded in launchd: started\n")
            && second.contains("the companion answers"),
        "{second}"
    );
    assert_eq!(started(&h), 1);
    // Running: only said, not started again, and the agent is never loaded twice.
    let third = init(&h);
    assert!(
        third.contains("already loaded in launchd\n") && third.contains("the companion answers"),
        "{third}"
    );
    assert_eq!(started(&h), 1);
    assert_eq!(h.launchctl_calls().matches(LOAD).count(), 1);
}

/// An update replaced the program the agent starts while the companion ran (macOS: another Mach-O UUID): `init` stops
/// that companion as `devtab stop` does and starts the agent, so the installed build runs without `devtab stop`; with
/// the build the same it touches nothing.
#[cfg(target_os = "macos")]
#[test]
fn init_starts_again_a_running_companion_of_another_build() {
    let h = Home::new("init-build");
    let init = |h: &Home| {
        let out = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
        assert!(out.status.success(), "{}", text(&out));
        text(&out)
    };
    let started = |h: &Home| {
        let start = &h.commands(ServiceAction::Start)[0];
        h.launchctl_calls().lines().filter(|l| l == start).count()
    };
    let pid = |h: &Home| {
        let out = h.devtab(&["status", "--verbose"], &h.home());
        let t = text(&out);
        assert!(out.status.success(), "{t}");
        let pid: u32 = t
            .split("(pid ")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let build = t
            .lines()
            .find_map(|l| l.trim().strip_prefix("program build "))
            .map(str::to_owned);
        (pid, build)
    };
    let first = init(&h);
    assert!(first.contains("the companion answers"), "{first}");
    let (before, build) = pid(&h);
    assert!(build.as_ref().is_some_and(|b| b.len() == 36), "{build:?}");
    // The same build (the agent starts the devtabd next to devtab, which runs): nothing is started again.
    let same = init(&h);
    assert!(same.contains("already loaded in launchd\n"), "{same}");
    assert_eq!((started(&h), pid(&h).0), (0, before));
    // An install puts another build where the agent looks first: a program of another UUID.
    let installed = h
        .home()
        .join(devtab_companion_api::platform::STATE_IN_HOME)
        .join("bin/devtabd");
    std::fs::hard_link(env!("CARGO_BIN_EXE_devtab"), &installed).unwrap();
    let other = init(&h);
    assert!(
        other.contains(
            "already loaded in launchd: started again, the companion that ran was another build\n"
        ) && other.contains("the companion answers"),
        "{other}"
    );
    assert_eq!(started(&h), 1);
    let (after, _) = pid(&h);
    assert_ne!(after, before);
    assert!(!h.launchctl_calls().contains("kickstart -k"));
    // That build runs now (here the stand-in starts the same devtabd again): nothing more is started.
    std::fs::remove_file(&installed).unwrap();
    let again = init(&h);
    assert!(again.contains("already loaded in launchd\n"), "{again}");
    assert_eq!((started(&h), pid(&h).0), (1, after));
    assert_eq!(h.launchctl_calls().matches(LOAD).count(), 1);
}

/// Linux: an update replaced the program the companion's unit starts while the companion ran (the process's program
/// is a deleted file): `init` stops that companion as `devtab stop` does and starts the unit, so the installed program
/// runs without `devtab stop`; with the program in place it touches nothing.
#[cfg(target_os = "linux")]
#[test]
fn init_starts_again_a_running_companion_whose_program_an_install_replaced() {
    let h = Home::new("init-replaced");
    let init = |h: &Home| {
        let out = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
        assert!(out.status.success(), "{}", text(&out));
        text(&out)
    };
    let started = |h: &Home| {
        let start = &h.commands(ServiceAction::Start)[0];
        h.launchctl_calls().lines().filter(|l| l == start).count()
    };
    // The companion's pid, who started it, and the program its process runs.
    let running = |h: &Home| {
        let out = h.devtab(&["status"], &h.home());
        let t = text(&out);
        assert!(out.status.success(), "{t}");
        let (pid, by) = t
            .split("(pid ")
            .nth(1)
            .unwrap()
            .split_once(", started by ")
            .unwrap();
        let pid: u32 = pid.parse().unwrap();
        let by = by.split(')').next().unwrap().to_owned();
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap();
        (pid, by, exe.to_string_lossy().into_owned())
    };
    // An install puts devtabd in the state folder's bin/, where the unit looks first; again, the name is a new file's
    // (here the same program linked anew: the running process's own name is gone, as an install leaves it).
    let installed = h.state().join("bin/devtabd");
    let install = || {
        let _ = std::fs::remove_file(&installed);
        std::fs::hard_link(
            Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name("devtabd"),
            &installed,
        )
        .unwrap();
    };
    install();
    let first = init(&h);
    assert!(first.contains("the companion answers"), "{first}");
    let (before, by, exe) = running(&h);
    assert_eq!(
        (by.as_str(), Path::new(&exe)),
        ("systemd --user", installed.as_path())
    );
    // The program in place: nothing is started again.
    let same = init(&h);
    assert!(
        same.contains("already loaded in systemd --user\n"),
        "{same}"
    );
    assert_eq!((started(&h), running(&h).0), (0, before));
    // An install again, under the companion that runs.
    install();
    assert!(running(&h).2.ends_with(" (deleted)"));
    let other = init(&h);
    assert!(
        other.contains(
            "already loaded in systemd --user: started again, the companion that ran was another build\n"
        ) && other.contains("the companion answers"),
        "{other}"
    );
    assert_eq!(started(&h), 1);
    let (after, _, exe) = running(&h);
    assert_ne!(after, before);
    assert_eq!(Path::new(&exe), installed);
    assert!(!h.launchctl_calls().contains("restart dev.devtab.companion"));
    // The installed program runs now: nothing more is started.
    let again = init(&h);
    assert!(
        again.contains("already loaded in systemd --user\n"),
        "{again}"
    );
    assert_eq!((started(&h), running(&h).0), (1, after));
}

/// Linux: a companion started from a terminal is the person's, whatever its parent is named — the person's
/// `systemd --user` takes in a terminal's orphans, and its name is `systemd` too. Only the cgroup of the companion's
/// unit says the service manager started it; `init` leaves this one alone, also once an install replaced its program.
#[cfg(target_os = "linux")]
#[test]
fn init_leaves_a_companion_from_a_terminal_alone_whatever_its_parent_is_named() {
    let h = Home::new("init-terminal");
    let installed = h.state().join("bin/devtabd");
    let install = || {
        let _ = std::fs::remove_file(&installed);
        std::fs::hard_link(
            Path::new(env!("CARGO_BIN_EXE_devtab")).with_file_name("devtabd"),
            &installed,
        )
        .unwrap();
    };
    install();
    let first = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
    assert!(
        text(&first).contains("the companion answers"),
        "{}",
        text(&first)
    );
    assert!(h.devtab(&["stop"], &h.home()).status.success());
    // From a terminal's scope (`DEVTAB_CGROUP`, as a debug build reads it), under a process named `systemd`.
    let terminal = h.dir.join("terminal");
    std::fs::create_dir_all(&terminal).unwrap();
    let parent = terminal.join("systemd");
    std::fs::write(&parent, "#!/bin/sh\n\"$1\"\n").unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cgroup = terminal.join("cgroup");
    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.gnome.Terminal.slice/vte-spawn-1.scope\n",
    )
    .unwrap();
    let mut command = Command::new(&parent);
    command
        .arg(&installed)
        .env_clear()
        .env("HOME", h.home())
        .env(
            "PATH",
            format!(
                "{}:{}:/usr/bin:/bin",
                h.dir.join("guard").display(),
                h.dir.join("bin").display()
            ),
        )
        .env("SHELL", h.dir.join("bin/fake-shell"))
        .env("DEVTAB_APPLICATIONS", h.dir.join("Applications"))
        .env("DEVTAB_CGROUP", &cgroup);
    // Another test's child, forked while the script above was being written, holds it open until its own exec: Linux
    // starts no program that is open for writing.
    let mut shell = (0..1000)
        .find_map(|_| match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10));
                None
            }
            started => Some(started.unwrap()),
        })
        .expect("nobody holds the script open");
    // It answers once its sockets are up (at most 30 seconds).
    let status = (0..300)
        .find_map(|_| {
            let out = h.devtab(&["status"], &h.home());
            if out.status.success() {
                return Some(text(&out));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            None
        })
        .expect("the companion from the terminal answers");
    let pid: u32 = status
        .split("(pid ")
        .nth(1)
        .and_then(|t| t.split(',').next())
        .unwrap()
        .parse()
        .unwrap();
    assert!(status.contains(", started by terminal)"), "{status}");
    let fields = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let parent = fields
        .rsplit(") ")
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(format!("/proc/{parent}/comm")).unwrap(),
        "systemd\n"
    );
    // An install under it, then init: nothing is stopped or started.
    install();
    let again = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
    let t = text(&again);
    assert!(again.status.success(), "{t}");
    assert!(t.contains("already loaded in systemd --user\n"), "{t}");
    let start = &h.commands(ServiceAction::Start)[0];
    assert_eq!(
        h.launchctl_calls().lines().filter(|l| l == start).count(),
        0
    );
    let now = text(&h.devtab(&["status"], &h.home()));
    assert!(
        now.contains(&format!("(pid {pid}, started by terminal)")),
        "{now}"
    );
    assert!(h.devtab(&["stop"], &h.home()).status.success());
    let _ = shell.wait();
}

#[test]
fn init_yes_without_a_terminal_sets_up_captures_asks_nothing_and_is_idempotent() {
    let h = Home::new("init-yes");
    let project = h.dir.join("p");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    // Run inside a repository, without a terminal: nothing is asked, nothing is added or trusted.
    let first = h.devtab(&["init", "--yes"], &project);
    let t = text(&first);
    assert!(first.status.success(), "{t}");
    for step in [
        "1. Background agent",
        "2. Menu bar",
        "4. Environment for git hooks",
        "5. Trusted folder",
        "6. This folder",
        "7. Updates",
        "8. State",
    ] {
        assert!(t.contains(step), "{step}: {t}");
    }
    assert!(t.contains("/opt/fake/bin") && t.contains("captured"), "{t}");
    assert!(t.contains("skipped") && !t.contains("Add ~"), "{t}");
    // The shell ran in the home folder, not in the project's.
    let pwd = std::fs::read_to_string(h.dir.join("shell-pwd")).unwrap();
    assert_eq!(
        pwd.trim(),
        h.home().canonicalize().unwrap().to_str().unwrap()
    );
    let config = std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    assert!(
        config.contains("/opt/fake/bin") && !config.contains("not-kept-secret"),
        "{config}"
    );
    assert!(
        !config.contains("[[locations]]") && !config.contains("[[projects]]"),
        "{config}"
    );
    // Again: the agent is not loaded twice, nothing breaks, the same environment.
    let second = h.devtab(&["init", "--yes"], &project);
    assert!(second.status.success(), "{}", text(&second));
    assert_eq!(h.launchctl_calls().matches(LOAD).count(), AGENTS_AT_INIT);
    let again = std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    let path_lines = |c: &str| c.lines().filter(|l| l.contains("/opt/fake/bin")).count();
    assert_eq!(path_lines(&config), path_lines(&again));
    // Without --yes and without a terminal: the same, nothing asked.
    let third = h.devtab(&["init"], &project);
    assert!(
        text(&third).contains("5. Trusted folder\n   skipped"),
        "{}",
        text(&third)
    );
    let env = h.devtab(&["env", "show"], &h.home());
    assert!(
        text(&env).contains("PATH       /opt/fake/bin"),
        "{}",
        text(&env)
    );
}

#[test]
fn classes_and_trusted_folders_from_the_command_line() {
    let h = Home::new("classes");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let work = h.home().join("work");
    for p in ["shop", "blog"] {
        std::fs::create_dir_all(work.join(p).join(".git")).unwrap();
    }
    let other = h.home().join("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    // Writable in the project's own folder; in another folder it needs a terminal to confirm on.
    let out = h.devtab(&["add", "--write"], &other);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("writable (mine, via terminal)"),
        "{}",
        text(&out)
    );
    let out = h.devtab(
        &["add", "--write", work.join("shop").to_str().unwrap()],
        &h.home(),
    );
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(
        text(&out).contains("no terminal to ask on")
            && text(&out).contains("cd ~/work/shop && devtab add --write"),
        "{}",
        text(&out)
    );
    // Trusting another folder needs the terminal too; the folder itself does not.
    let out = h.devtab(&["trust", work.to_str().unwrap()], &h.home());
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    let out = h.devtab(&["trust", ".", "--name", "Work"], &work);
    assert!(out.status.success(), "{}", text(&out));
    let out = h.devtab(&["trust", ".", "--name", "work"], &other);
    assert_eq!(
        out.status.code(),
        Some(3),
        "a second folder named work: {}",
        text(&out)
    );
    let out = h.devtab(&["trust", "/"], &h.home());
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("too broad"), "{}", text(&out));
    let out = h.devtab(&["add", work.join("shop").to_str().unwrap()], &h.home());
    assert!(
        text(&out).contains("in the trusted folder Work"),
        "{}",
        text(&out)
    );
    let out = h.devtab(&["add"], &work.join("blog"));
    assert!(
        text(&out).contains("writable (mine, via location"),
        "{}",
        text(&out)
    );
    let out = h.devtab(&["read-only"], &work.join("blog"));
    assert!(out.status.success(), "{}", text(&out));
    let list = text(&h.devtab(&["list"], &h.home()));
    assert!(
        list.contains("view  person") && list.contains("mine  location") && list.contains("[Work]"),
        "{list}"
    );
    let trusted = text(&h.devtab(&["trust", "--list"], &h.home()));
    assert!(
        trusted.contains("Work") && trusted.contains("2 project(s), 1 writable through it"),
        "{trusted}"
    );
    let out = h.devtab(&["untrust", "Work"], &h.home());
    assert!(
        text(&out).contains("1 project(s) writable only through it"),
        "{}",
        text(&out)
    );
    let list = text(&h.devtab(&["list"], &h.home()));
    assert!(
        list.contains("mine  terminal") && !list.contains("location"),
        "{list}"
    );
    let resumed = h.devtab(&["resume-requests"], &h.home());
    assert!(resumed.status.success());
}

#[test]
fn history_from_the_command_line() {
    let h = Home::new("history");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let project = h.home().join("app");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    assert!(h.devtab(&["add", "--write"], &project).status.success());
    // Patterns: excluded, shown, taken back; a bad one and one not excluded are refused.
    let out = h.devtab(&["history", "exclude", "*.log"], &project);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Excluded besides the defaults: *.log"),
        "{}",
        text(&out)
    );
    let out = h.devtab(&["history", "exclude", "a/../b"], &project);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    let out = h.devtab(&["history", "include", "*.log"], &project);
    assert!(text(&out).contains("nothing"), "{}", text(&out));
    let out = h.devtab(&["history", "include", "*.log"], &project);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("is not excluded"), "{}", text(&out));
    // A purge without a terminal asks for --yes; with it, the companion's folder of the project is gone.
    let snapshots = h.state().join("snapshots");
    let out = h.devtab(&["history", "purge"], &project);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("--yes"), "{}", text(&out));
    let out = h.devtab(&["history", "purge", "--yes"], &project);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Deleted the local history of ~/app"),
        "{}",
        text(&out)
    );
    // The project is still watched: its own watching begins again (`watch.json`, its index), with no version kept.
    let left: Vec<_> = std::fs::read_dir(&snapshots)
        .unwrap()
        .flatten()
        .flat_map(|e| std::fs::read_dir(e.path()).unwrap().flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name == "points.jsonl" || name == "blobs")
        .collect();
    assert!(left.is_empty(), "{left:?}");
    // A removed project, by its folder: its id is forgotten afterwards.
    assert!(h.devtab(&["remove"], &project).status.success());
    let out = h.devtab(&["history", "purge", "--yes", "."], &project);
    assert!(text(&out).contains("its id is forgotten"), "{}", text(&out));
    let out = h.devtab(&["history", "purge", "--yes", "."], &project);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
}

#[test]
fn history_labels_from_the_command_line() {
    let h = Home::new("labels");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let project = h.home().join("app");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    // A read-only project: the terminal labels it all the same.
    assert!(h.devtab(&["add"], &project).status.success());
    let out = h.devtab(&["history", "label", "before refactoring"], &project);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    assert!(
        said.contains("Put the label \"before refactoring\" in the history of ~/app (p_"),
        "{said}"
    );
    assert!(
        said.contains("To undo: devtab history unlabel --project p_"),
        "{said}"
    );
    let out = h.devtab(&["history", "label", "--json", "tests pass"], &project);
    assert!(out.status.success(), "{}", text(&out));
    let put: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 1);
    assert_eq!(put["displayPath"], "~/app");
    assert_eq!(put["mark"]["name"], "tests pass");
    assert_eq!(put["mark"]["kind"], "user");
    let id = put["mark"]["id"].as_str().unwrap().to_owned();
    // The list, newest first; and as JSON.
    let out = h.devtab(&["history", "labels"], &project);
    assert!(out.status.success(), "{}", text(&out));
    let listed = text(&out);
    assert!(listed.contains("Labels of ~/app (p_"), "{listed}");
    let tests = listed.find("label   tests pass").expect("the newer label");
    let before = listed
        .find("label   before refactoring")
        .expect("the older label");
    assert!(tests < before, "{listed}");
    let out = h.devtab(&["history", "labels", "--json"], &project);
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(listed["marks"].as_array().unwrap().len(), 2);
    // Renamed, with the way back.
    let out = h.devtab(&["history", "relabel", &id, "tests pass again"], &project);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("To undo: devtab history relabel --project "),
        "{}",
        text(&out)
    );
    assert!(text(&out).contains("'tests pass'"), "{}", text(&out));
    // Refused (3): a name with a line end; no such label (1); no such project (1).
    let out = h.devtab(&["history", "label", "two\nlines"], &project);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("1 to 100 characters"), "{}", text(&out));
    let out = h.devtab(&["history", "unlabel", "m_zzzzzzzzzz"], &project);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    let elsewhere = h.home().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let out = h.devtab(&["history", "labels"], &elsewhere);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    // Deleted.
    let out = h.devtab(&["history", "unlabel", &id], &project);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Deleted the label \"tests pass again\""),
        "{}",
        text(&out)
    );
    let out = h.devtab(&["history", "unlabel", "--json", &id], &project);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    // The labels live in the companion's store of the project.
    let marks = std::fs::read_dir(h.state().join("snapshots"))
        .unwrap()
        .flatten()
        .map(|e| e.path().join("marks.jsonl"))
        .find(|p| p.exists())
        .expect("marks.jsonl");
    let kept = std::fs::read_to_string(marks).unwrap();
    assert_eq!(kept.lines().count(), 1, "{kept}");
    assert!(kept.contains("before refactoring"));
}

#[test]
fn history_report_prints_its_counts_and_its_json() {
    let h = Home::new("history-report");
    let code = |args: &[&str], cwd: &Path| {
        let out = h.devtab(args, cwd);
        (out.status.code(), text(&out))
    };
    // The companion is not running: 4.
    assert_eq!(code(&["history", "report"], &h.home()).0, Some(4));
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let project = h.home().join("app");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    assert!(h.devtab(&["add"], &project).status.success());
    // A new installation: nothing counted yet; no condition, no verdict.
    let (exit, said) = code(&["history", "report"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("Sessions with a hole: 0 of 0 (while the companion was running: 0)")
            && said.contains(
                "Changes recorded: 0; without a version for lack of room: 0; failed to write: 0."
            )
            && !said.contains("Condition")
            && !said.contains("Batches of file events")
            && said.contains("Starts of the companion: 1.")
            && said.contains("By project")
            && said.contains("~/app"),
        "{said}"
    );
    let (exit, said) = code(&["history", "report", "--project", "."], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(said.starts_with("History report of ~/app (p_"), "{said}");
    assert!(!said.contains("By project"), "{said}");
    // As JSON: one object on one line, no folder.
    let out = h.devtab(&["history", "report", "--json"], &project);
    assert!(out.status.success(), "{}", text(&out));
    let printed = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(printed.lines().count(), 1, "{printed}");
    assert!(
        !printed.contains("displayPath") && !printed.contains("/app"),
        "{printed}"
    );
    let report: serde_json::Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(report["version"], 1);
    assert!(report.get("verdict").is_none(), "{report}");
    assert_eq!(report["watch"], "own");
    assert_eq!(report["gaps"]["lostEvents"]["count"], 0);
    assert_eq!(report["gaps"]["notStopped"]["count"], 0);
    assert_eq!(report["projects"].as_array().unwrap().len(), 1);
    // A reset; wrong usage (2); no such project (1).
    let (exit, said) = code(&["history", "report", "--reset"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("Counting starts again from now (")
            && said.contains("UTC). Nothing else changed: the history itself is untouched."),
        "{said}"
    );
    for args in [
        &["history", "report", "--reset", "--project", "."][..],
        &["history", "report", "--reset", "--json"],
    ] {
        let (exit, said) = code(args, &project);
        assert_eq!(exit, Some(2), "{args:?}: {said}");
        assert!(
            said.contains("--reset takes no --project or --json"),
            "{said}"
        );
    }
    let (exit, said) = code(
        &["history", "report", "--project", "p_zzzzzzzzzz"],
        &project,
    );
    assert_eq!(exit, Some(1), "{said}");
    // Stopped: the file says how the run ended; the report needs the companion (4).
    assert!(h.devtab(&["stop"], &h.home()).status.success());
    let file = h.state().join("history-report.json");
    let start = std::time::Instant::now();
    while !std::fs::read_to_string(&file).is_ok_and(|t| t.contains("\"end\": \"stop\"")) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(120),
            "{:?}",
            std::fs::read_to_string(&file)
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(code(&["history", "report"], &project).0, Some(4));
}

#[test]
fn history_keep_and_status() {
    let h = Home::new("history-keep");
    let code = |args: &[&str], cwd: &Path| {
        let out = h.devtab(args, cwd);
        (out.status.code(), text(&out))
    };
    // The companion is not running: 4.
    assert_eq!(code(&["history", "status"], &h.home()).0, Some(4));
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let project = h.home().join("app");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    assert!(h.devtab(&["add", "--write"], &project).status.success());
    // Wrong usage: 2.
    for args in [
        &["history", "keep"][..],
        &["history", "keep", "--all", "--project", ".", "--days", "3"],
        &["history", "keep", "--reset", "--days", "3"],
        &["history", "keep", "--days", "three"],
    ] {
        let (exit, said) = code(args, &project);
        assert_eq!(exit, Some(2), "{args:?}: {said}");
    }
    assert!(
        code(&["history", "keep"], &project)
            .1
            .contains("say --days, --size or --reset"),
    );
    // A value out of its bounds, or no such project: 1.
    for (args, says) in [
        (
            &["history", "keep", "--days", "0"][..],
            "--days 0: a whole number of working days from 1 to 365",
        ),
        (&["history", "keep", "--days", "366"], "--days 366"),
        (
            &["history", "keep", "--size", "512"],
            "--size 512: a whole number of MiB from 64 MiB to 2 GiB",
        ),
        (&["history", "keep", "--size", "3 GiB"], "--size 3 GiB"),
        (&["history", "keep", "--size", "63MiB"], "--size 63MiB"),
        (
            &[
                "history",
                "keep",
                "--project",
                "p_zzzzzzzzzz",
                "--days",
                "3",
            ],
            "no such project",
        ),
    ] {
        let (exit, said) = code(args, &project);
        assert_eq!(exit, Some(1), "{args:?}: {said}");
        assert!(said.contains(says), "{args:?}: {said}");
    }
    // A longer term for the project here: done, nothing asked.
    let (exit, said) = code(&["history", "keep", "--days", "30"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("Local history of ~/app (p_")
            && said.contains("30 working days (this project), 512 MiB per store (default).")
            && said.contains(
                "A longer term removes nothing; versions removed before do not come back."
            )
            && said.contains("To undo: devtab history keep --project p_"),
        "{said}"
    );
    let config = std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    assert!(
        config.contains("[history.projects.p_") && config.contains("days = 30"),
        "{config}"
    );
    let (exit, said) = code(&["history", "status"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("all projects  5 working days (default), 512 MiB (default)")
            && said.contains("30 working days (own)")
            && said.contains("~/app")
            && said.contains("the hard budget for all projects, not a setting")
            && said.contains("PROJECT"),
        "{said}"
    );
    let (exit, said) = code(&["history", "status", "."], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("Local history of ~/app (p_")
            && said.contains("term          30 working days (this project)")
            && said.contains("size          512 MiB per store (default)")
            && said.contains("snapshots/p_"),
        "{said}"
    );
    // Shorter while the project is open in the server: asked, so refused without a terminal and without --yes.
    let open = (0..1200).any(|_| {
        if text(&h.devtab(&["list"], &project)).contains(" open ") {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        false
    });
    assert!(
        open,
        "the project did not open: {}",
        text(&h.devtab(&["list"], &project))
    );
    let (exit, said) = code(&["history", "keep", "--days", "3"], &project);
    assert_eq!(exit, Some(3), "{said}");
    assert!(said.contains("--days 3 --yes"), "{said}");
    let (exit, said) = code(&["history", "keep", "--days", "3", "--yes"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("Removed 0 versions (0 B) of the companion's copies; reopened 1 project(s) in the server"),
        "{said}"
    );
    // Back, and nothing of its own left to take back.
    assert_eq!(code(&["history", "keep", "--reset"], &project).0, Some(0));
    let (exit, said) = code(&["history", "keep", "--reset"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("~/app has no term or size of its own; it follows all projects."),
        "{said}"
    );
    // For all projects, with a size.
    let (exit, said) = code(&["history", "keep", "--all", "--size", "1GiB"], &h.home());
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains(
            "Every project without a term of its own keeps 5 working days (default), 1 GiB per store (all projects)."
        ) && said.contains("To undo the setting (not the removed versions): devtab history keep --all --reset"),
        "{said}"
    );
    let (exit, said) = code(&["history", "keep", "--all", "--size", "1 GiB"], &h.home());
    assert_eq!(exit, Some(0), "{said}");
    assert!(said.contains("Nothing changed"), "{said}");
}

#[test]
fn history_watch_from_the_command_line() {
    let h = Home::new("history-watch");
    let code = |args: &[&str], cwd: &Path| {
        let out = h.devtab(args, cwd);
        (out.status.code(), text(&out))
    };
    // The companion is not running: 4.
    assert_eq!(code(&["history", "watch"], &h.home()).0, Some(4));
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let project = h.home().join("app");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    assert!(h.devtab(&["add"], &project).status.success());
    let config = || std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    // Neither own nor server: 2, nothing written.
    let (exit, said) = code(&["history", "watch", "off"], &project);
    assert_eq!(exit, Some(2), "{said}");
    assert!(!config().contains("watch = "));
    // The default: the companion's own watching, started with the companion (its first walk may or may not have
    // counted the files yet).
    let (exit, said) = code(&["history", "watch"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains(
            "Changes made outside the page are recorded by the companion's own watching (the default)."
        ) && said.contains("~/app  watched since ")
            && said.contains(" files known\n")
            && said.contains(
                "`devtab history watch server` goes back to the server's own history; that way is kept for one \
                 release."
            ),
        "{said}"
    );
    // The server's own history, and back.
    let (exit, said) = code(&["history", "watch", "server"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains(
            "Changes both recorded meanwhile show twice in the history; nothing is lost."
        ) && said.contains("To go back: devtab history watch own"),
        "{said}"
    );
    assert!(
        config().contains("[history]\nwatch = \"server\"\n"),
        "{}",
        config()
    );
    let (exit, said) = code(&["history", "watch", "server"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains(
            "Changes made outside the page are recorded by the server's own history, as before."
        ) && said.contains("the server's own history\n")
            && said.contains("`devtab history watch own` turns the companion's own watching on."),
        "{said}"
    );
    let (exit, said) = code(&["history", "watch", "own"], &project);
    assert_eq!(exit, Some(0), "{said}");
    assert!(
        said.contains("recorded by the companion's own watching from now on")
            && said.contains("~/app  watched since ")
            && said.contains("To go back: devtab history watch server"),
        "{said}"
    );
    assert!(!config().contains("watch = "), "{}", config());
}

#[test]
fn secret_names_from_the_command_line() {
    let h = Home::new("secrets");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    // A row of the list: its words, the padding aside.
    let row = |out: &str, words: &[&str]| {
        out.lines()
            .any(|l| l.split_whitespace().collect::<Vec<_>>() == words)
    };
    let list = text(&h.devtab(&["secrets", "list"], &h.home()));
    assert!(
        row(&list, &[".env.*", "built-in"])
            && row(&list, &[".env.example", "built-in", "exception"])
            && list.contains("devtab secrets add '<pattern>'"),
        "{list}"
    );
    // Add, shown as yours with the way back, written to config.toml; again changes nothing.
    let out = h.devtab(&["secrets", "add", "*.vault"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains(
            "Files named *.vault are secrets now. To undo: devtab secrets add --remove '*.vault'"
        ) && row(&text(&out), &["*.vault", "yours"]),
        "{}",
        text(&out)
    );
    let config = || std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    assert!(
        config().contains("[secrets]\nnames = [\"*.vault\"]"),
        "{}",
        config()
    );
    let again = text(&h.devtab(&["secrets", "add", "*.VAULT"], &h.home()));
    assert!(again.contains("Nothing changed"), "{again}");
    // An exception of a built-in name: shown with what it takes, and doctor warns.
    let out = h.devtab(&["secrets", "except", ".env"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out)
            .contains("your exception (takes names from the built-in .env; see `devtab doctor`)"),
        "{}",
        text(&out)
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains("ok    secret names: the built-in list (17 patterns, 5 exceptions for templates such as \
                         .env.example); yours: 1 pattern (*.vault), 1 exception (.env)")
            && doctor.contains("warn  secret names: your exception .env takes names from the built-in .env: the page \
                                may write such files and the companion's copies keep them; `devtab secrets except \
                                --remove .env` takes it back"),
        "{doctor}"
    );
    // Refusals: a bad pattern, one that is not yours, a built-in one, one of the other list.
    let out = h.devtab(&["secrets", "add", "a/b"], &h.home());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("a path"), "{}", text(&out));
    let out = h.devtab(&["secrets", "add", "--remove", ".env"], &h.home());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("built-in secret pattern and cannot be removed"),
        "{}",
        text(&out)
    );
    let out = h.devtab(&["secrets", "add", ".env"], &h.home());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("take it back first with `devtab secrets except --remove .env`"),
        "{}",
        text(&out)
    );
    // Both taken back: config.toml has no [secrets] left.
    for args in [
        &["secrets", "except", "--remove", ".env"][..],
        &["secrets", "add", "--remove", "*.vault"][..],
    ] {
        let out = h.devtab(args, &h.home());
        assert!(out.status.success(), "{}", text(&out));
    }
    assert!(!config().contains("[secrets]"), "{}", config());
    let journal = text(&h.devtab(&["journal"], &h.home()));
    assert!(
        journal.contains(r#""method":"secrets-add""#) && !journal.contains("vault"),
        "{journal}"
    );
}

#[test]
fn pause_and_resume_from_the_command_line() {
    let h = Home::new("pause");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let out = h.devtab(&["pause"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Writing is paused everywhere")
            && text(&out).contains("To undo: devtab resume"),
        "{}",
        text(&out)
    );
    let again = text(&h.devtab(&["pause"], &h.home()));
    assert!(
        again.contains("already paused (by `devtab pause`, just now)"),
        "{again}"
    );
    let status = text(&h.devtab(&["status"], &h.home()));
    assert!(
        status
            .contains("writing    paused by `devtab pause`, just now: `devtab resume` turns it on"),
        "{status}"
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains("warn  writing: paused by `devtab pause`, just now"),
        "{doctor}"
    );
    let out = h.devtab(&["resume"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("Writing is on again (it was paused by `devtab pause`, just now)"),
        "{}",
        text(&out)
    );
    let status = text(&h.devtab(&["status"], &h.home()));
    assert!(status.contains("writing    on"), "{status}");
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(doctor.contains("ok    writing: on"), "{doctor}");
    let again = text(&h.devtab(&["resume"], &h.home()));
    assert!(again.contains("Writing was not paused."), "{again}");
    let journal = text(&h.devtab(&["journal"], &h.home()));
    assert!(
        journal.contains(r#""method":"pause""#) && journal.contains(r#""pausedBy":"terminal""#),
        "{journal}"
    );
}

#[test]
fn cli_prints() {
    let h = Home::new("terminal");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let out = h.devtab(&["terminal"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        text(&out),
        "Terminal: off (the default).\nSessions without a view end after 24 hours.\n"
    );
    let status = text(&h.devtab(&["status"], &h.home()));
    assert!(status.contains("terminal   off\n"), "{status}");
    // Raising it needs a process the system says is not sandboxed: what the system says of this test's process is
    // its own answer, so each outcome is checked for what it must print.
    let out = h.devtab(&["terminal", "allow"], &h.home());
    if out.status.success() {
        assert_eq!(
            text(&out),
            "Terminal: allowed. The extension's page can now open shells on this computer and type into them as \
             you. Turn it off with devtab terminal off.\n"
        );
        let shown = text(&h.devtab(&["terminal", "status"], &h.home()));
        assert!(
            shown.starts_with("Terminal: allowed since ")
                && shown.ends_with(", set here.\nSessions without a view end after 24 hours.\n"),
            "{shown}"
        );
        let status = text(&h.devtab(&["status"], &h.home()));
        assert!(
            status.contains("terminal   allowed · no sessions\n"),
            "{status}"
        );
        let watch = h.devtab(&["terminal", "watch"], &h.home());
        assert_eq!(
            text(&watch),
            "Terminal: watch only. The page shows sessions you start with devtab run, and types nothing.\n"
        );
    } else {
        assert_eq!(out.status.code(), Some(3), "{}", text(&out));
        assert_eq!(
            text(&out),
            "devtab: the companion cannot tell whether this process is sandboxed, so it may not allow the \
             terminal; see devtab doctor\n"
        );
    }
    let out = h.devtab(&["terminal", "off"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(text(&out), "Terminal: off.\n");
    let out = h.devtab(&["terminal", "end", "t_k3m9q2x7aa"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(text(&out), "No session t_k3m9q2x7aa.\n");
    let out = h.devtab(&["terminal", "end", "--page"], &h.home());
    assert_eq!(text(&out), "Ended 0 sessions the page had opened.\n");
    let out = h.devtab(&["terminal", "end"], &h.home());
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    let out = h.devtab(&["terminal", "end", "--without-view"], &h.home());
    assert_eq!(text(&out), "Ended 0 sessions that had no view.\n");
    let out = h.devtab(&["terminal", "end", "--without-view", "--page"], &h.home());
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    // Sessions without a view: the setting, in any position.
    let out = h.devtab(&["terminal", "lost-after", "8h"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(
        text(&out),
        "Sessions without a view now end after 8 hours. Change it with devtab terminal lost-after \
         <15m|1h|8h|24h|1w|never>.\n"
    );
    let shown = text(&h.devtab(&["terminal", "status"], &h.home()));
    assert!(
        shown.contains("\nSessions without a view end after 8 hours (set here at "),
        "{shown}"
    );
    let out = h.devtab(&["terminal", "lost-after", "2h"], &h.home());
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    let journal = text(&h.devtab(&["journal"], &h.home()));
    assert!(
        journal.contains(r#""method":"terminal-set""#)
            && journal.contains(r#""method":"terminal-end""#)
            && journal.contains(r#""method":"terminal-lost-after""#)
            && !journal.contains(r#""method":"terminal-status""#),
        "{journal}"
    );
}

#[test]
fn scratches_from_the_command_line() {
    let h = Home::new("scratch");
    // The folder is known without the companion; the rest needs it.
    let path = h.devtab(&["scratch", "path"], &h.home());
    assert!(path.status.success());
    assert_eq!(
        String::from_utf8_lossy(&path.stdout).trim(),
        h.state().join("scratches").to_str().unwrap()
    );
    assert_eq!(
        h.devtab(&["scratch", "list"], &h.home()).status.code(),
        Some(4)
    );
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let empty = text(&h.devtab(&["scratch", "list"], &h.home()));
    assert!(empty.contains("No scratches on disk"), "{empty}");
    let made = h.devtab(&["scratch", "new", "--no-open"], &h.home());
    assert!(made.status.success(), "{}", text(&made));
    let made = text(&made);
    assert!(
        made.contains("Made the scratch s_")
            && made.contains(&format!(
                "(scratch): ~/{}/scratches/s_",
                devtab_companion_api::platform::STATE_IN_HOME
            )),
        "{made}"
    );
    let list = text(&h.devtab(&["scratch", "list"], &h.home()));
    assert!(
        list.contains("text") && list.contains("  scratch  ~/"),
        "{list}"
    );
    // No browser in this home: the scratch is made, the page not opened, and the message says why.
    let opened = h.devtab(&["scratch", "new"], &h.home());
    assert_eq!(opened.status.code(), Some(1), "{}", text(&opened));
    assert!(
        text(&opened).contains("the page was not opened"),
        "{}",
        text(&opened)
    );
    let missing = h.devtab(&["scratch", "open", "s_aaaaaaaaaa"], &h.home());
    assert_eq!(missing.status.code(), Some(1), "{}", text(&missing));
    assert!(
        text(&missing).contains("no such scratch"),
        "{}",
        text(&missing)
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(doctor.contains("ok    scratches folder: 700"), "{doctor}");
    assert!(
        doctor.contains(&format!(
            "ok    scratches folder: 700, the default: ~/{}/scratches",
            devtab_companion_api::platform::STATE_IN_HOME
        )),
        "{doctor}"
    );
    assert!(
        doctor.contains("ok    scratches: 2 of at most 200 on disk"),
        "{doctor}"
    );
}

#[test]
fn browser_profiles_from_the_command_line() {
    let h = Home::new("profiles");
    let run = |args: &[&str], cwd: &Path| {
        let out = h.devtab(args, cwd);
        (out.status.code(), text(&out))
    };
    // Two profiles, as pages of two install numbers made them.
    std::fs::create_dir_all(h.state()).unwrap();
    std::fs::set_permissions(h.state(), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        h.state().join("profiles.json"),
        r#"{"version":1,"profiles":[
            {"id":"b_aaaaaaaaaa","name":"Work","named":true,"namedMs":1,"installs":["11111111-aaaa-4aaa-8aaa-111111111111"],"projects":[],"scratches":[],"seenMs":2},
            {"id":"b_bbbbbbbbbb","name":"DevTabDev-3f2a","named":false,"namedMs":0,"installs":["22222222-bbbb-4bbb-8bbb-222222222222","33333333-cccc-4ccc-8ccc-333333333333"],"projects":[],"scratches":[],"seenMs":1,
             "browsers":{"22222222-bbbb-4bbb-8bbb-222222222222":"chrome","33333333-cccc-4ccc-8ccc-333333333333":"firefox"}}]}"#,
    )
    .unwrap();
    assert_eq!(run(&["profile", "list"], &h.home()).0, Some(4));
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let (code, list) = run(&["profile", "list"], &h.home());
    assert_eq!(code, Some(0), "{list}");
    assert!(
        list.contains(
            "b_aaaaaaaaaa  Work                  -             0 projects     0 scratches  "
        ) && list.contains("b_bbbbbbbbbb  DevTabDev-3f2a        Chrome, Firefox    0 projects ")
            && list.contains("(a folder added without --profile goes to Work: active last;"),
        "{list}"
    );
    assert_eq!(
        run(&["profile", "rename", "devtabdev-3F2A", "Home"], &h.home()),
        (Some(0), "b_bbbbbbbbbb is now named Home.\n".to_owned())
    );
    let (code, out) = run(&["profile", "rename", "Home", "a/b"], &h.home());
    assert_eq!(code, Some(3), "{out}");
    let (code, out) = run(&["profile", "use", "nobody"], &h.home());
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("devtab profile list"), "{out}");
    assert_eq!(run(&["profile", "use"], &h.home()).0, Some(2));
    // Where a folder goes, and what each command says of it.
    let shop = h.home().join("shop");
    let blog = h.home().join("blog");
    for p in [&shop, &blog] {
        std::fs::create_dir_all(p.join(".git")).unwrap();
    }
    let (code, out) = run(&["add"], &shop);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("It is in the browser profile Work.\n"),
        "{out}"
    );
    let (_, out) = run(&["profile", "use", "Home"], &h.home());
    assert!(out.contains("go to Home (b_bbbbbbbbbb)"), "{out}");
    let (_, out) = run(&["add"], &blog);
    assert!(
        out.contains("It is in the browser profile Home.\n"),
        "{out}"
    );
    let (_, out) = run(&["add", "--profile", "Work", "--profile", "Home"], &blog);
    assert!(
        out.contains("Now in the browser profile Work too, with the same class and history."),
        "{out}"
    );
    let (code, out) = run(&["add", "--profile", "Play"], &blog);
    assert_eq!(code, Some(1), "{out}");
    let (_, list) = run(&["list"], &h.home());
    assert!(
        list.lines()
            .any(|l| l.contains("shop") && l.ends_with("  (Work)"))
            && list
                .lines()
                .any(|l| l.contains("blog") && l.ends_with("  (Work, Home)")),
        "{list}"
    );
    // Scratches.
    let (_, made) = run(&["scratch", "new", "--no-open"], &h.home());
    assert!(
        made.trim_end().ends_with(", in the browser profile Home"),
        "{made}"
    );
    let (_, list) = run(&["scratch", "list", "--profile", "Home"], &h.home());
    assert!(list.trim_end().ends_with("  (Home)"), "{list}");
    assert_eq!(
        run(&["scratch", "list", "--profile", "Work"], &h.home()).1,
        "No scratches in the browser profile Work.\n"
    );
    // Emptied of what the others have, then taken out by name, then everywhere.
    let (code, out) = run(&["profile", "clear", "Work"], &h.home());
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Out of Work, still in another browser profile: 1 projects, 0 scratches.")
            && out.contains("Stays in Work, the only browser profile that has it:\n  ~/shop"),
        "{out}"
    );
    let (code, out) = run(&["remove", "--profile", "Work"], &blog);
    assert_eq!(code, Some(3), "{out}");
    assert_eq!(
        run(&["add", "--profile", "Work", "--profile", "Home"], &shop).0,
        Some(0)
    );
    let (_, out) = run(&["remove", "--profile", "Work"], &shop);
    assert!(
        out.contains(" out of the browser profile Work. It stays in the browser profile Home;"),
        "{out}"
    );
    let (_, out) = run(&["remove"], &shop);
    assert!(
        out.contains(" (it was in the browser profile Home). Its history stays"),
        "{out}"
    );
    let (_, out) = run(&["profile", "use", "--none"], &h.home());
    assert!(
        out.contains("go to the browser profile active last"),
        "{out}"
    );
}

#[test]
fn the_scratches_folder_is_changed_only_by_the_person_and_the_scratches_move_with_it() {
    let h = Home::new("scratch-dir");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    for _ in 0..2 {
        assert!(
            h.devtab(&["scratch", "new", "--no-open"], &h.home())
                .status
                .success()
        );
    }
    let shown = text(&h.devtab(&["scratch", "dir"], &h.home()));
    assert!(
        shown.contains(&format!(
            "Scratches folder: ~/{}/scratches (the default).",
            devtab_companion_api::platform::STATE_IN_HOME
        )),
        "{shown}"
    );
    // Refused: a symlink, inside an added project, another user's folder, the home folder; nothing changes.
    let project = h.home().join("code/p");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    assert!(
        h.devtab(&["add", project.to_str().unwrap()], &h.home())
            .status
            .success()
    );
    let real = h.home().join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, h.home().join("link")).unwrap();
    for (folder, says) in [
        ("link", "is a symlink"),
        ("code/p/scratches", "inside the added project ~/code/p"),
        (".", "not the root, your home folder"),
        ("missing/scratches", "is not there: make it first"),
    ] {
        let refused = h.devtab(&["scratch", "dir", folder], &h.home());
        assert_eq!(
            refused.status.code(),
            Some(3),
            "{folder}: {}",
            text(&refused)
        );
        assert!(
            text(&refused).contains(says),
            "{folder}: {}",
            text(&refused)
        );
    }
    let theirs = h.devtab(&["scratch", "dir", "/usr/share"], &h.home());
    assert_eq!(theirs.status.code(), Some(3), "{}", text(&theirs));
    assert!(text(&theirs).contains("another user"), "{}", text(&theirs));
    assert!(!h.home().join("missing").exists());
    // A folder of its own, relative to the current folder: made 0700, the scratches moved there.
    let changed = h.devtab(&["scratch", "dir", "scratches"], &h.home());
    assert!(changed.status.success(), "{}", text(&changed));
    let changed = text(&changed);
    assert!(
        changed.contains("Scratches folder: ~/scratches (set in config.toml, [scratches] dir).")
            && changed.contains("Moved 2 scratches there."),
        "{changed}"
    );
    let chosen = h.home().join("scratches");
    assert_eq!(
        std::fs::symlink_metadata(&chosen)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let path = h.devtab(&["scratch", "path"], &h.home());
    assert_eq!(
        String::from_utf8_lossy(&path.stdout).trim(),
        chosen.to_str().unwrap()
    );
    assert!(
        String::from_utf8_lossy(&path.stderr).contains("set in config.toml, [scratches] dir"),
        "{}",
        text(&path)
    );
    let list = text(&h.devtab(&["scratch", "list"], &h.home()));
    assert_eq!(list.matches("~/scratches/s_").count(), 2, "{list}");
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains(
            "ok    scratches folder: 700, set in config.toml, [scratches] dir: ~/scratches"
        ) && doctor.contains("ok    scratches: 2 of at most 200 on disk"),
        "{doctor}"
    );
    // Documents: accepted, with the system's guard said (macOS; Linux guards no folder).
    std::fs::create_dir_all(h.home().join("Documents")).unwrap();
    let guarded = h.devtab(&["scratch", "dir", "Documents/scratches"], &h.home());
    assert!(guarded.status.success(), "{}", text(&guarded));
    assert_eq!(
        String::from_utf8_lossy(&guarded.stderr)
            .contains("warning: the folder is in the Documents folder"),
        cfg!(target_os = "macos"),
        "{}",
        text(&guarded)
    );
    // Back to the default: they move back, the setting goes.
    let back = text(&h.devtab(&["scratch", "dir", "--default"], &h.home()));
    assert!(
        back.contains("(the default).") && back.contains("Moved 2 scratches there."),
        "{back}"
    );
    let path = h.devtab(&["scratch", "path"], &h.home());
    assert_eq!(
        String::from_utf8_lossy(&path.stdout).trim(),
        h.state().join("scratches").to_str().unwrap()
    );
    let config = std::fs::read_to_string(h.state().join("config.toml")).unwrap();
    assert!(!config.contains("[scratches]"), "{config}");
    // The journal says what changed, never the folder.
    let journal = text(&h.devtab(&["journal"], &h.home()));
    assert!(
        journal.contains("scratch-dir") && !journal.contains("Documents"),
        "{journal}"
    );
}

#[test]
fn add_needs_the_companion() {
    let h = Home::new("add");
    let project = h.dir.join("p");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    // A read-only add of another folder is allowed (stage 4); without the companion it cannot be done.
    let elsewhere = h.devtab(&["add", project.to_str().unwrap()], &h.home());
    assert_eq!(elsewhere.status.code(), Some(4), "{}", text(&elsewhere));
    let missing = h.devtab(&["add", "no-such-folder"], &h.home());
    assert_eq!(missing.status.code(), Some(1), "{}", text(&missing));
    let not_running = h.devtab(&["add"], &project);
    assert_eq!(not_running.status.code(), Some(4), "{}", text(&not_running));
    assert!(
        text(&not_running).contains("devtab start"),
        "{}",
        text(&not_running)
    );
    let status = h.devtab(&["status"], &h.home());
    assert_eq!(status.status.code(), Some(4));
    for command in ["pause", "resume"] {
        let out = h.devtab(&[command], &h.home());
        assert_eq!(out.status.code(), Some(4), "{command}: {}", text(&out));
    }
}

#[test]
fn about_and_completions() {
    let h = Home::new("about");
    let about = h.devtab(&["about"], &h.home());
    let t = text(&about);
    assert!(
        t.contains("openidea-server 0.1.44, inside devtabd")
            && t.contains(devtab_server_client::pin::UPSTREAM_COMMIT)
            && t.contains("Apache License 2.0")
            && t.contains(
                "Parts of the server's file watching are built into the companion's own code, changed \
                 (crates/devtab-watch)."
            )
            && t.contains("FCL-1.0-ALv2"),
        "{t}"
    );
    let licence = h.devtab(&["about", "--licence"], &h.home());
    let l = text(&licence);
    assert!(l.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"));
    assert!(
        l.contains("Fair Core License"),
        "the companion's own licence"
    );
    assert!(
        l.contains(&format!(
            "THIRD_PARTY_LICENSES.md in ~/{}/bin/licenses/openidea-server",
            devtab_companion_api::platform::STATE_IN_HOME
        )) && !l.contains("Project Lombok"),
        "the server's third-party notices are named, not printed: {l}"
    );
    let zsh = h.devtab(&["completions", "zsh"], &h.home());
    assert!(text(&zsh).contains("#compdef devtab"));
}

/// The marks of each shell, printed whole for the person's start file, with no companion running and nothing
/// written; the click of a notification needs the companion.
#[test]
fn shell_integration_prints_the_marks_and_reveal_needs_the_companion() {
    use devtab_companion_api::shell_marks::MarkedShell;
    let h = Home::new("marks");
    let listing = || {
        let mut names: Vec<_> = std::fs::read_dir(h.home())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        names.sort();
        names
    };
    let before = listing();
    for shell in MarkedShell::ALL {
        let out = h.devtab(&["shell-integration", shell.name()], &h.home());
        assert!(out.status.success(), "{}", text(&out));
        assert_eq!(String::from_utf8(out.stdout).unwrap(), shell.marks());
    }
    let unknown = h.devtab(&["shell-integration", "tcsh"], &h.home());
    assert_eq!(unknown.status.code(), Some(2), "{}", text(&unknown));
    assert_eq!(listing(), before, "nothing written");
    let reveal = h.devtab(&["terminal", "reveal", "n_q2x7aak3m9"], &h.home());
    assert_eq!(reveal.status.code(), Some(4), "{}", text(&reveal));
}

/// The debug log end to end: a real devtabd writes JSON Lines; `devtab log level` writes logging.toml with its
/// comments kept and the running companion takes it at once; a broken file keeps the setting before it and is named
/// by `status` and `doctor`; `tail` shows records as text; `clear` deletes the logs, not the journal.
#[test]
fn the_debug_log_is_set_by_logging_toml_while_the_companion_runs() {
    let h = Home::new("log");
    assert!(h.devtab(&["init", "--yes"], &h.home()).status.success());
    let logs = h.state().join("logs");
    let path = text(&h.devtab(&["log", "path"], &h.home()));
    assert_eq!(path.trim(), logs.display().to_string());
    let status = text(&h.devtab(&["log", "status"], &h.home()));
    assert!(
        status.contains("levels     warn,devtabd=info (defaults)"),
        "{status}"
    );
    assert!(status.contains("browser    off"), "{status}");
    let log = std::fs::read_to_string(logs.join("devtabd.log")).unwrap();
    let first: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(first["level"], "info", "{log}");
    assert!(
        first["target"].as_str().unwrap().starts_with("devtabd"),
        "{log}"
    );
    assert!(log.contains(r#""msg":"devtabd "#), "{log}");

    let out = h.devtab(&["log", "init"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("the companion took it: levels warn,devtabd=info (logging.toml)"),
        "{}",
        text(&out)
    );
    assert_eq!(h.devtab(&["log", "init"], &h.home()).status.code(), Some(1));
    let out = h.devtab(&["log", "level", "devtabd=debug", "ide=info"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out)
            .contains("the companion took it: levels warn,devtabd=debug,ide=info (logging.toml)"),
        "{}",
        text(&out)
    );
    let file = std::fs::read_to_string(h.state().join("logging.toml")).unwrap();
    assert!(
        file.contains("directives = \"warn,devtabd=debug,ide=info\""),
        "{file}"
    );
    assert!(
        file.contains("# Careful: \"devtab\" takes both devtabd and devtab_host."),
        "{file}"
    );
    assert_eq!(
        std::fs::metadata(h.state().join("logging.toml"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let out = h.devtab(&["log", "level", "devtabd=loud"], &h.home());
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));

    // A file that is not TOML: the setting before it stays, status and doctor name it.
    std::fs::write(h.state().join("logging.toml"), "[filter\n").unwrap();
    let out = h.devtab(&["log", "level", "info"], &h.home());
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    std::fs::write(
        h.state().join("logging.toml"),
        "[filter]\ndirectives = \"warn,devtabd=debug\"\n[files]\nkeep = 0\n",
    )
    .unwrap();
    let status = text(&h.devtab(&["log", "status"], &h.home()));
    assert!(
        status.contains("problem    logging.toml: [files] keep:"),
        "{status}"
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains("ok    log levels: warn,devtabd=debug (logging.toml), json"),
        "{doctor}"
    );
    assert!(
        doctor.contains("warn  logging.toml: [files] keep:"),
        "{doctor}"
    );
    assert!(doctor.contains("ok    browser records: off"), "{doctor}");
    assert!(doctor.contains("ok    logs: logs/ ("), "{doctor}");

    let tail = text(&h.devtab(&["log", "tail", "--lines", "200"], &h.home()));
    assert!(
        tail.contains(" INFO  devtabd::logging logging.toml read again"),
        "{tail}"
    );
    assert!(!tail.contains("{\""), "{tail}");
    let json = text(&h.devtab(&["log", "tail", "--json", "--level", "warn"], &h.home()));
    assert!(json.lines().all(|l| l.starts_with("{\"ts\":")), "{json}");
    assert!(!json.contains("\"level\":\"info\""), "{json}");

    let out = h.devtab(&["log", "clear", "--yes"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        !logs.join("devtabd.log").exists()
            || std::fs::metadata(logs.join("devtabd.log")).unwrap().len() < 4096
    );
    assert!(h.state().join("journal/actions.jsonl").exists());
    let out = h.devtab(&["log", "level", "--reset"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("levels in logging.toml: warn,devtabd=info"),
        "{}",
        text(&out)
    );

    // The extension's records: on from a level, then a directive makes it stricter, then off; status, doctor and
    // `devtab status` say so.
    let out = h.devtab(&["log", "browser", "on", "--level", "info"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("records from the extension: on, from info; untrusted input"),
        "{}",
        text(&out)
    );
    let file = std::fs::read_to_string(h.state().join("logging.toml")).unwrap();
    assert!(
        file.contains("[browser]\naccept = true\nlevel = \"info\"\n"),
        "{file}"
    );
    let status = text(&h.devtab(&["log", "status"], &h.home()));
    assert!(
        status.contains("browser    on from info: untrusted input, written to browser.log only"),
        "{status}"
    );
    assert!(
        status.contains("           0 written, 0 dropped since the companion started"),
        "{status}"
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains("ok    browser records: on from info: untrusted input"),
        "{doctor}"
    );
    let companion = text(&h.devtab(&["status"], &h.home()));
    assert!(
        companion.contains("page logs  accepted from info, to logs/browser.log"),
        "{companion}"
    );
    let out = h.devtab(&["log", "level", "browser=error"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    let status = text(&h.devtab(&["log", "status"], &h.home()));
    assert!(status.contains("browser    on from error:"), "{status}");
    let out = h.devtab(&["log", "browser", "off"], &h.home());
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("records from the extension: off"),
        "{}",
        text(&out)
    );
    let doctor = text(&h.devtab(&["doctor"], &h.home()));
    assert!(
        doctor.contains("ok    browser records: off (`devtab log browser on` to accept them)"),
        "{doctor}"
    );
    let companion = text(&h.devtab(&["status"], &h.home()));
    assert!(companion.contains("page logs  off"), "{companion}");
}

#[cfg(target_os = "linux")]
#[test]
fn init_and_menubar_on_ask_systemd_only_about_the_companion_s_unit() {
    let h = Home::new("reload-linux");
    let first = h.devtab(&["init", "--yes"], &h.home());
    assert!(first.status.success(), "{}", text(&first));
    // Again: the companion's unit file is written while enabled, so systemd reads it again; the tray program has its
    // XDG autostart entry and no unit, so nothing about it goes to systemd.
    let before = h.launchctl_calls().len();
    let again = h.devtab(&["init", "--yes"], &h.home());
    assert!(again.status.success(), "{}", text(&again));
    let calls = h.launchctl_calls()[before..].to_owned();
    assert!(
        calls.starts_with(
            "--user is-enabled --quiet dev.devtab.companion.service\n--user daemon-reload\n"
        ),
        "{calls}"
    );
    // Asked at most whether a unit of an earlier install is enabled; none is written, enabled or started.
    assert!(
        calls
            .lines()
            .filter(|l| l.contains("menubar"))
            .all(|l| l == "--user is-enabled --quiet dev.devtab.menubar.service"),
        "{calls}"
    );
    // `menubar on` alone: no unit of an earlier install, so systemd is asked only whether one is enabled.
    let before = h.launchctl_calls().len();
    assert!(h.devtab(&["menubar", "on"], &h.home()).status.success());
    let calls = h.launchctl_calls()[before..].to_owned();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        ["--user is-enabled --quiet dev.devtab.menubar.service"],
        "{calls}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn menubar_on_off_and_status_write_and_remove_the_xdg_autostart_entry_of_the_program() {
    let h = Home::new("menubar-linux");
    let entry = h
        .home()
        .join(".config/autostart/dev.devtab.menubar.desktop");
    // A dry run writes nothing and asks systemd nothing.
    let dry = h.devtab(&["menubar", "on", "--dry-run"], &h.home());
    assert!(dry.status.success(), "{}", text(&dry));
    assert!(
        text(&dry).contains(
            "would write the autostart entry ~/.config/autostart/dev.devtab.menubar.desktop"
        ),
        "{}",
        text(&dry)
    );
    assert!(!entry.exists());
    assert_eq!(h.launchctl_calls(), "");
    // Off: no entry; no StatusNotifierItem host on this (stand-in) desktop, which the status says.
    let off = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(off.contains("autostart    off ("), "{off}");
    assert!(
        off.contains(
            "tray         no StatusNotifierItem host on this desktop: the icon does not show"
        ),
        "{off}"
    );
    assert!(
        off.contains("program      ~/.local/share/devtab/bin/devtab-menubar"),
        "{off}"
    );
    // The shortcuts in Linux's words: the same three keys as ⌃⌥⌘ on a Mac.
    assert!(
        off.contains(
            "shortcut     Ctrl+Alt+Super+O (Ctrl+Alt+Super+O), the default: Open File in DevTab.Dev…"
        ),
        "{off}"
    );
    // A Mac's file names Control twice here: not used, and the line says why.
    std::fs::create_dir_all(h.state()).unwrap();
    let settings = h.state().join("menubar.toml");
    std::fs::write(
        &settings,
        "[shortcuts]\nopen-file = \"CmdOrCtrl+Ctrl+Alt+O\"\n",
    )
    .unwrap();
    let mac = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        mac.contains("\"CmdOrCtrl\" and \"Ctrl\" are one key on Linux (Ctrl)"),
        "{mac}"
    );
    std::fs::remove_file(&settings).unwrap();
    std::fs::write(h.dir.join("sni-host"), "").unwrap();
    let hosted = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        hosted.contains("tray         a StatusNotifierItem host is running: the icon can show"),
        "{hosted}"
    );
    // On: the entry starts the program in the state folder's bin/ with --autostart; no unit, nothing enabled.
    let on = h.devtab(&["menubar", "on"], &h.home());
    assert!(on.status.success(), "{}", text(&on));
    assert!(
        text(&on).contains("the icon is in the tray"),
        "{}",
        text(&on)
    );
    let written = std::fs::read_to_string(&entry).unwrap();
    assert!(
        written.contains("/.local/share/devtab/bin/devtab-menubar")
            && written.contains("--autostart"),
        "{written}"
    );
    assert!(
        !h.home()
            .join(".config/systemd/user/dev.devtab.menubar.service")
            .exists()
    );
    assert!(
        !h.launchctl_calls().contains("enable --now"),
        "{}",
        h.launchctl_calls()
    );
    let status = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(status.contains("autostart    on ("), "{status}");
    // Off: the entry goes; off again says so.
    let off = h.devtab(&["menubar", "off"], &h.home());
    assert!(off.status.success(), "{}", text(&off));
    assert!(text(&off).contains("gone from the tray"), "{}", text(&off));
    assert!(!entry.exists());
    // `init --no-menubar` leaves it off.
    let init = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
    assert!(init.status.success(), "{}", text(&init));
    assert!(
        text(&init).contains("skipped (--no-menubar)"),
        "{}",
        text(&init)
    );
    assert!(!entry.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn menubar_on_off_and_status_write_and_load_the_agent_of_the_program_in_its_bundle() {
    let h = Home::new("menubar");
    let plist = h
        .home()
        .join("Library/LaunchAgents/dev.devtab.menubar.plist");
    let uid = std::fs::metadata(h.home())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap();
    // A dry run writes and loads nothing.
    let dry = h.devtab(&["menubar", "on", "--dry-run"], &h.home());
    assert!(dry.status.success(), "{}", text(&dry));
    assert!(
        text(&dry).contains("would run: launchctl bootstrap"),
        "{}",
        text(&dry)
    );
    assert!(!plist.exists());
    assert!(!h.launchctl_calls().contains("bootstrap"));
    let off = h.devtab(&["menubar", "status"], &h.home());
    assert!(text(&off).contains("not there"), "{}", text(&off));
    // The shortcut of Open File, as the program's own settings file sets it.
    assert!(
        text(&off).contains("shortcut     ⌃⌥⌘O (CmdOrCtrl+Ctrl+Alt+O), the default"),
        "{}",
        text(&off)
    );
    let settings = h.state().join("menubar.toml");
    std::fs::create_dir_all(h.state()).unwrap();
    std::fs::write(
        &settings,
        "[shortcuts]\nopen-file = \"CmdOrCtrl+Shift+E\"\n",
    )
    .unwrap();
    let set = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        set.contains("shortcut     ⇧⌘E (CmdOrCtrl+Shift+E)"),
        "{set}"
    );
    // New Scratch…: its own line, ⌃⌥⌘N by default.
    assert!(
        set.contains("shortcut     ⌃⌥⌘N (CmdOrCtrl+Ctrl+Alt+N), the default: New Scratch…"),
        "{set}"
    );
    std::fs::write(&settings, "[shortcuts]\nopen-file = \"\"\n").unwrap();
    let cleared = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        cleared.contains("shortcut     none (cleared in Settings)"),
        "{cleared}"
    );
    // A value naming one key twice (⌘ as CmdOrCtrl and as Super) is no shortcut, and the line says why.
    std::fs::write(
        &settings,
        "[shortcuts]\nopen-file = \"CmdOrCtrl+Super+O\"\n",
    )
    .unwrap();
    let doubled = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        doubled.contains("is not a shortcut (\"CmdOrCtrl\" and \"Super\" are one key on macOS (⌘)"),
        "{doubled}"
    );
    // The same chord twice: the first action has it, the second says so.
    std::fs::write(
        &settings,
        "[shortcuts]\nnew-scratch = \"CmdOrCtrl+Ctrl+Alt+O\"\n",
    )
    .unwrap();
    let twice = text(&h.devtab(&["menubar", "status"], &h.home()));
    assert!(
        twice.contains("New Scratch… — not active: an action above has the same shortcut"),
        "{twice}"
    );
    std::fs::remove_file(&settings).unwrap();
    // On: the agent names the program inside its bundle, in the graphical session; loaded once.
    let on = h.devtab(&["menubar", "on"], &h.home());
    assert!(on.status.success(), "{}", text(&on));
    let agent = std::fs::read_to_string(&plist).unwrap();
    assert!(
        agent.contains("helpers.noindex/DevTab.Dev Companion.app/Contents/MacOS/devtab-menubar")
            && agent.contains("<string>Aqua</string>")
            && agent.contains("<string>dev.devtab.menubar</string>"),
        "{agent}"
    );
    // Its stderr is a log like the others: made 0600 before launchd would create it 0644, so `doctor` is quiet.
    let stderr = h.state().join("logs/devtab-menubar.stderr.log");
    assert!(agent.contains(&stderr.display().to_string()), "{agent}");
    assert_eq!(
        std::fs::metadata(&stderr).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        h.launchctl_calls()
            .contains(&format!("bootstrap gui/{uid} {}", plist.display())),
        "{}",
        h.launchctl_calls()
    );
    let status = h.devtab(&["menubar", "status"], &h.home());
    assert!(
        text(&status).contains("dev.devtab.menubar is loaded"),
        "{}",
        text(&status)
    );
    // On again: started again (a new build takes over), not loaded twice.
    assert!(h.devtab(&["menubar", "on"], &h.home()).status.success());
    let calls = h.launchctl_calls();
    assert_eq!(calls.matches("bootstrap").count(), 1, "{calls}");
    assert!(
        calls.contains(&format!("kickstart -k gui/{uid}/dev.devtab.menubar")),
        "{calls}"
    );
    // Off: unloaded and removed; off again says so.
    let off = h.devtab(&["menubar", "off"], &h.home());
    assert!(off.status.success(), "{}", text(&off));
    assert!(!plist.exists());
    assert!(
        h.launchctl_calls()
            .contains(&format!("bootout gui/{uid}/dev.devtab.menubar")),
        "{}",
        h.launchctl_calls()
    );
    let again = h.devtab(&["menubar", "off"], &h.home());
    assert!(text(&again).contains("off already"), "{}", text(&again));
    // `init --no-menubar` leaves it off.
    let init = h.devtab(&["init", "--yes", "--no-menubar"], &h.home());
    assert!(init.status.success(), "{}", text(&init));
    assert!(
        text(&init).contains("skipped (--no-menubar)"),
        "{}",
        text(&init)
    );
    assert!(!plist.exists());
}

/// What an install puts beside `init`'s work: `~/.local/bin/devtab` linked into the state folder, the marked PATH line
/// in zsh's and fish's startup files (with lines of the person's own around it), an update's folders.
fn put_an_install(h: &Home) {
    use devtab_cli::uninstall::{FISH_PATH_LINE, SH_PATH_LINE};
    let state = h.state();
    std::fs::write(state.join("bin/devtab"), "#!/bin/sh\n").unwrap();
    for folder in ["bin.previous", "versions/0.1.9/bin", "updates/0.1.9"] {
        std::fs::create_dir_all(state.join(folder)).unwrap();
    }
    let link = h.home().join(".local/bin/devtab");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(state.join("bin/devtab"), &link).unwrap();
    std::fs::write(
        h.home().join(".zshrc"),
        format!("# mine\n{SH_PATH_LINE}\nalias ll='ls -l'\n"),
    )
    .unwrap();
    let fish = h.home().join(".config/fish/conf.d/devtab.fish");
    std::fs::create_dir_all(fish.parent().unwrap()).unwrap();
    std::fs::write(&fish, format!("{FISH_PATH_LINE}\n")).unwrap();
}

#[test]
fn uninstall_undoes_init_and_the_install_and_keeps_the_state() {
    let h = Home::new("uninstall");
    std::fs::create_dir_all(h.home().join(chrome_dir())).unwrap();
    let init = h.devtab(&["init", "--extension-id", ID], &h.home());
    assert!(init.status.success(), "{}", text(&init));
    put_an_install(&h);
    let manifest = h
        .home()
        .join(chrome_dir())
        .join("NativeMessagingHosts/dev.devtab.companion.json");
    assert!(manifest.is_file());
    let state = h.state();

    let out = h.devtab(&["uninstall"], &h.home());
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    // Steps 1–5: Open With and links (asked of the companion: both were off), the menu bar, the companion, the host,
    // the agent.
    assert!(
        t.contains("1. Open With and links\n   Open With was off")
            && t.contains("\n   Links were off"),
        "{t}"
    );
    assert!(t.contains("3. Companion\n   stopped\n"), "{t}");
    assert_eq!(h.devtab(&["stop"], &h.home()).status.code(), Some(4));
    assert!(!manifest.exists(), "{t}");
    assert!(!h.layout().host_config().exists(), "{t}");
    assert!(!h.layout().launch_agent_plist().exists(), "{t}");
    #[cfg(target_os = "macos")]
    assert!(!h.layout().menu_bar_agent_plist().exists(), "{t}");
    let calls = h.launchctl_calls();
    for command in h.commands(ServiceAction::Unload) {
        assert!(calls.contains(&command), "{command}: {calls}");
    }
    // Step 6: the link and the marked lines only; a startup file left with nothing is removed.
    assert!(
        std::fs::symlink_metadata(h.home().join(".local/bin/devtab")).is_err(),
        "{t}"
    );
    assert_eq!(
        std::fs::read_to_string(h.home().join(".zshrc")).unwrap(),
        "# mine\nalias ll='ls -l'\n"
    );
    assert!(
        !h.home().join(".config/fish/conf.d/devtab.fish").exists(),
        "{t}"
    );
    // Step 7: the programs and the update's folders; the state stays.
    for folder in ["bin", "bin.previous", "versions", "updates"] {
        assert!(!state.join(folder).exists(), "{folder}: {t}");
    }
    assert!(state.is_dir());
    assert!(t.contains("Its state stays in ~/"), "{t}");

    // Again: nothing is left, and each step says so.
    let again = h.devtab(&["uninstall"], &h.home());
    let t = text(&again);
    assert!(again.status.success(), "{t}");
    for said in [
        "   none was turned on",
        "   not running",
        "   no manifest to remove",
        "   not set up",
        "   no ~/.local/bin/devtab",
        "   no startup file has the line marked # DevTab.Dev",
        "   no programs in ~/",
    ] {
        assert!(t.contains(said), "{said}: {t}");
    }
}

#[test]
fn uninstall_dry_run_changes_nothing_and_runs_nothing() {
    let h = Home::new("uninstall-dry");
    let init = h.devtab(&["init", "--yes"], &h.home());
    assert!(init.status.success(), "{}", text(&init));
    put_an_install(&h);
    let before = h.launchctl_calls().len();
    for args in [
        &["uninstall", "--dry-run"][..],
        &["uninstall", "--purge", "--dry-run"][..],
    ] {
        let out = h.devtab(args, &h.home());
        let t = text(&out);
        assert!(out.status.success(), "{args:?}: {t}");
        assert!(
            t.contains("would stop it")
                && t.contains("would remove ~/.local/bin/devtab")
                && t.contains("would remove the line marked # DevTab.Dev from ~/.zshrc")
                && t.contains("(dry run: nothing was removed or run)"),
            "{args:?}: {t}"
        );
    }
    let calls = h.launchctl_calls()[before..].to_owned();
    for command in h.commands(ServiceAction::Unload) {
        assert!(!calls.contains(&command), "{command}: {calls}");
    }
    assert!(!calls.contains("bootout"), "{calls}");
    assert!(h.layout().launch_agent_plist().is_file());
    assert!(h.state().join("bin/devtab").is_file());
    assert!(h.state().join("versions/0.1.9").is_dir());
    assert!(
        std::fs::symlink_metadata(h.home().join(".local/bin/devtab")).is_ok_and(|m| m.is_symlink())
    );
    assert!(
        std::fs::read_to_string(h.home().join(".zshrc"))
            .unwrap()
            .contains("# DevTab.Dev")
    );
    assert!(h.devtab(&["status"], &h.home()).status.success());
}

#[test]
fn uninstall_purge_asks_first_and_takes_the_whole_state_folder() {
    let h = Home::new("uninstall-purge");
    let state = h.state();
    std::fs::write(state.join("config.toml"), "# projects\n").unwrap();
    // A link of someone else's is left where it is.
    let link = h.home().join(".local/bin/devtab");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", &link).unwrap();
    // --yes is for --purge alone.
    let yes = h.devtab(&["uninstall", "--yes"], &h.home());
    assert_eq!(yes.status.code(), Some(2), "{}", text(&yes));
    // Without a terminal, --purge needs --yes, and nothing is removed.
    let refused = h.devtab(&["uninstall", "--purge"], &h.home());
    assert_eq!(refused.status.code(), Some(3), "{}", text(&refused));
    assert!(text(&refused).contains("add --yes"), "{}", text(&refused));
    assert!(state.join("config.toml").is_file() && state.join("bin").is_dir());
    let out = h.devtab(&["uninstall", "--purge", "--yes"], &h.home());
    let t = text(&out);
    assert!(out.status.success(), "{t}");
    assert!(!state.exists(), "{t}");
    assert!(t.contains("8. State\n   removed ~/"), "{t}");
    assert!(
        t.contains("left ~/.local/bin/devtab: it links to /usr/bin/true"),
        "{t}"
    );
    assert!(std::fs::symlink_metadata(&link).is_ok());
    assert_eq!(h.launchctl_calls().matches("bootout").count(), 0);
}
