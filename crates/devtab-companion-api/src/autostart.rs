//! Start at login of the menu bar program (its tray icon on Linux and Windows), done as the owner's `SMBAct` does it:
//! the system's own entry is the truth, read at every start of the program and by `devtab menubar status`, the
//! person's off switch in the system is kept, and an entry for a program that moved is written again.
//!
//! | | where | the person's off switch, kept | a start at login |
//! |---|---|---|---|
//! | macOS | the launchd agent `dev.devtab.menubar` (`devtab menubar on`): an app's Login Items need the app to register itself, which a program inside a helper bundle started by launchd is not | `launchctl disable gui/<uid>/dev.devtab.menubar` (the setting's Off), shown by `launchctl print-disabled` | `--autostart` in the agent's arguments |
//! | Linux | `$XDG_CONFIG_HOME/autostart/dev.devtab.menubar.desktop` (XDG Autostart): the desktop starts it once its panel is up, where a `systemd --user` unit could start before it and fail again and again | `Hidden=true`, `X-GNOME-Autostart-enabled=false` | `Exec=… --autostart` |
//! | Windows | the value `dev.devtab.menubar` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | Task Manager's / Settings' Startup apps off: `…\Explorer\StartupApproved\Run`, first byte odd | `"<exe>" --autostart` |
//!
//! The pure part is here, with tests; [`os`] asks the system (one block per system, the Linux and Windows ones built
//! there only).

use std::path::{Path, PathBuf};

/// Given by every start at login (the agent's arguments, the autostart entry, the Run value): this start was the
/// system's. The program has no window to keep hidden: it only says so in its log, and on Windows a start at login
/// ends at once while another program runs, saying nothing.
pub const AUTOSTART_ARG: &str = "--autostart";

/// The autostart entry's name (Linux), as the companion names its agents: `dev.devtab.menubar`.
pub const DESKTOP_FILE: &str = "dev.devtab.menubar.desktop";

/// The Run value's name (Windows): the program's `AppUserModelID`, as `SMBAct` names its value.
pub const RUN_VALUE: &str = crate::MENU_BAR_LAUNCHD_LABEL;
/// `HKCU\…\Run`, for `reg.exe`.
pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager keeps an entry of `Run` it turned off.
pub const APPROVED_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// What the system has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OsEntry {
    /// An entry exists and is not deleted in its own file (Linux `Hidden=true`): the system starts the program at
    /// login, unless `blocked`; `devtab start` starts it either way.
    pub registered: bool,
    /// Registered, but turned off by the system's own switch (Linux `X-GNOME-Autostart-enabled=false`, Windows
    /// Startup apps, macOS `launchctl disable`): no start at login until the person turns it on there or in Settings.
    pub blocked: bool,
    /// Registered for another program or other arguments (a moved install): to be written again.
    pub stale: bool,
    /// The system's own words, for `devtab menubar status` and the log.
    pub detail: Option<String>,
}

impl OsEntry {
    /// Whether the program starts at login: what Settings' "Start at login" shows.
    pub fn starts(&self) -> bool {
        self.registered && !self.blocked
    }

    /// In words, after "Start at login: ".
    pub fn words(&self) -> String {
        let head = match (self.registered, self.blocked, self.stale) {
            (false, _, _) => "off",
            (true, true, _) => "off (turned off by the system's own switch)",
            (true, false, true) => {
                "on, for another program (written again at the program's next start)"
            }
            (true, false, false) => "on",
        };
        match &self.detail {
            Some(d) => format!("{head}: {d}"),
            None => head.to_owned(),
        }
    }

    /// At a start of the program: the entry is written again for this program when it names another one (kept off
    /// where the person turned it off).
    pub fn wants_repair(&self) -> bool {
        self.registered && self.stale
    }
}

// ---- Linux: the XDG autostart entry ----

/// `$XDG_CONFIG_HOME/autostart`, else `~/.config/autostart` (a relative `XDG_CONFIG_HOME` is invalid and ignored).
pub fn linux_autostart_dir(xdg_config_home: Option<&Path>, home: &Path) -> PathBuf {
    match xdg_config_home {
        Some(x) if x.is_absolute() => x.join("autostart"),
        _ => home.join(".config").join("autostart"),
    }
}

/// One argument of `Exec` (Desktop Entry Specification 1.5): quoted when it has a reserved character, `"`, `` ` ``,
/// `$` and `\` escaped inside the quotes, `%` doubled; `None` for a control character.
pub fn quote_exec_arg(arg: &str) -> Option<String> {
    if arg.chars().any(char::is_control) {
        return None;
    }
    let reserved = |c: char| " \t\n\"'\\><~|&;$*?#()`".contains(c);
    let quoted = if arg.is_empty() || arg.chars().any(reserved) {
        let mut s = String::from("\"");
        for c in arg.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                s.push('\\');
            }
            s.push(c);
        }
        s.push('"');
        s
    } else {
        arg.to_owned()
    };
    Some(quoted.replace('%', "%%"))
}

/// The `Exec` value as written in the file: the arguments quoted, then every backslash doubled (the `string` type's
/// own escape).
pub fn exec_value(argv: &[&str]) -> Option<String> {
    let quoted: Option<Vec<String>> = argv.iter().map(|a| quote_exec_arg(a)).collect();
    Some(quoted?.join(" ").replace('\\', "\\\\"))
}

/// The autostart entry for the program at `program`; `None` when its path has a control character.
pub fn desktop_entry(program: &Path) -> Option<String> {
    let exec = exec_value(&[&program.to_string_lossy(), AUTOSTART_ARG])?;
    Some(format!(
        "[Desktop Entry]
Type=Application
Version=1.0
Name=DevTab.Dev
Comment=Puts the DevTab.Dev companion's icon in the tray when you log in
Exec={exec}
Icon=dev.devtab.menubar
Terminal=false
StartupNotify=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
"
    ))
}

/// The keys of the `[Desktop Entry]` group, raw.
pub fn parse_desktop_entry(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_group = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_group = line == "[Desktop Entry]";
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && in_group
            && !k.trim().is_empty()
        {
            out.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    out
}

fn key<'a>(entry: &'a [(String, String)], name: &str) -> Option<&'a str> {
    entry
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// What the autostart entry `text` (`None`: no file) means for the program at `program`.
pub fn linux_state(text: Option<&str>, program: &Path) -> OsEntry {
    let Some(text) = text else {
        return OsEntry::default();
    };
    let e = parse_desktop_entry(text);
    // `Hidden=true` is XDG's "deleted": no entry. `X-GNOME-Autostart-enabled=false` is the desktop's off switch for an
    // entry that stays, as Windows' Startup apps and `launchctl disable` are: registered and blocked, so that an
    // explicit `devtab start` still starts the program on every system.
    if key(&e, "Hidden") == Some("true") {
        return OsEntry {
            detail: Some("deleted in the autostart entry (Hidden=true)".into()),
            ..OsEntry::default()
        };
    }
    let blocked = key(&e, "X-GNOME-Autostart-enabled") == Some("false");
    let wanted = desktop_entry(program).map(|w| parse_desktop_entry(&w));
    let wanted_exec = wanted.as_deref().and_then(|w| key(w, "Exec"));
    let exec = key(&e, "Exec");
    let stale = exec != wanted_exec;
    OsEntry {
        registered: true,
        blocked,
        stale,
        detail: if stale {
            Some(format!("Exec={}", exec.unwrap_or("")))
        } else {
            blocked.then(|| "X-GNOME-Autostart-enabled=false".into())
        },
    }
}

// ---- Windows: the Run value ----

/// The Run value for the program at `program`: `"<exe>" --autostart`.
pub fn run_command(program: &str) -> String {
    format!("\"{program}\" {AUTOSTART_ARG}")
}

/// The data of the value `name` in what `reg query <key> /v <name>` printed (`REG_SZ` or `REG_EXPAND_SZ`, else
/// `REG_BINARY` as hex).
pub fn reg_query_data(output: &str, name: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(name)?;
        let rest = rest.trim_start();
        let (kind, data) = rest.split_once(char::is_whitespace)?;
        kind.starts_with("REG_").then(|| data.trim().to_owned())
    })
}

/// Whether Task Manager turned the entry off: the `StartupApproved` value's first byte is odd (`03`, `07`; on is
/// `02`, `06`). No value: on.
pub fn approved_blocked(hex: Option<&str>) -> bool {
    hex.and_then(|h| h.get(..2))
        .and_then(|b| u8::from_str_radix(b, 16).ok())
        .is_some_and(|b| b & 1 == 1)
}

/// What the Run value (`None`: none) and its `StartupApproved` value mean for the program at `program`. Paths are
/// compared without case, as Windows does.
pub fn windows_state(value: Option<&str>, approved_hex: Option<&str>, program: &str) -> OsEntry {
    let Some(value) = value else {
        return OsEntry::default();
    };
    let stale = !value.eq_ignore_ascii_case(&run_command(program));
    OsEntry {
        registered: true,
        blocked: approved_blocked(approved_hex),
        stale,
        detail: stale.then(|| format!("registered as {value}")),
    }
}

// ---- macOS: the launchd agent ----

/// Whether `launchctl print-disabled gui/<uid>` names `label` disabled (`"label" => disabled`, older systems `=>
/// true`).
pub fn launchd_disabled(output: &str, label: &str) -> bool {
    let quoted = format!("\"{label}\"");
    output.lines().any(|line| {
        line.trim()
            .strip_prefix(&quoted)
            .and_then(|r| r.trim_start().strip_prefix("=>"))
            .is_some_and(|v| matches!(v.trim(), "disabled" | "true"))
    })
}

/// The first `<string>` of the agent's `ProgramArguments`: the program it starts.
pub fn plist_program(text: &str) -> Option<String> {
    let after = text.split_once("<key>ProgramArguments</key>")?.1;
    let s = after.split_once("<string>")?.1.split_once("</string>")?.0;
    Some(
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// What the agent file (`None`: none) and launchd's disabled list mean for the program at `program`.
pub fn mac_state(plist: Option<&str>, disabled: bool, program: &Path) -> OsEntry {
    let Some(plist) = plist else {
        return OsEntry {
            detail: Some("no agent file (`devtab menubar on`)".into()),
            ..OsEntry::default()
        };
    };
    let theirs = plist_program(plist);
    let stale = theirs.as_deref() != Some(&*program.to_string_lossy());
    OsEntry {
        registered: true,
        blocked: disabled,
        stale,
        detail: if disabled {
            Some("launchctl print-disabled names it".into())
        } else {
            stale.then(|| format!("the agent starts {}", theirs.unwrap_or_default()))
        },
    }
}

/// The system's side: reads and writes the entry. Built on every system, each with its own block.
pub mod os {
    use super::OsEntry;
    use crate::layout::Layout;
    use std::path::Path;

    /// Where the entry is, for the person.
    pub fn place(layout: &Layout) -> String {
        imp::place(layout)
    }

    /// What the system has for the program at `program`.
    pub fn read(layout: &Layout, program: &Path) -> OsEntry {
        imp::read(layout, program)
    }

    /// Turns start at login on or off for the program at `program`. `over_off_switch`: the person's own choice
    /// (Settings, `devtab menubar autostart`), which also clears an off switch of the system's list; else (`devtab
    /// menubar on`, the repair at a start) an entry the person turned off there stays off.
    pub fn write(
        layout: &Layout,
        program: &Path,
        on: bool,
        over_off_switch: bool,
    ) -> Result<(), String> {
        imp::write(layout, program, on, over_off_switch)
    }

    /// At a start of the program: the entry is checked against the system and written again when it names another
    /// program. What was done, for the log.
    pub fn check_at_start(layout: &Layout, program: &Path) -> String {
        let entry = read(layout, program);
        if entry.wants_repair() && cfg!(not(target_os = "macos")) {
            return match write(layout, program, true, false) {
                Ok(()) => format!(
                    "start at login: written again for this program ({})",
                    entry.words()
                ),
                Err(e) => format!("start at login: {} — not written again: {e}", entry.words()),
            };
        }
        format!("start at login: {}", entry.words())
    }

    #[cfg(target_os = "linux")]
    mod imp {
        use super::super::{
            DESKTOP_FILE, OsEntry, desktop_entry, linux_autostart_dir, linux_state,
        };
        use crate::layout::Layout;
        use std::path::{Path, PathBuf};

        pub fn file(layout: &Layout) -> PathBuf {
            let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
            linux_autostart_dir(xdg.as_deref(), &layout.home).join(DESKTOP_FILE)
        }

        pub fn place(layout: &Layout) -> String {
            layout.display(&file(layout))
        }

        pub fn read(layout: &Layout, program: &Path) -> OsEntry {
            linux_state(
                std::fs::read_to_string(file(layout)).ok().as_deref(),
                program,
            )
        }

        pub fn write(layout: &Layout, program: &Path, on: bool, over: bool) -> Result<(), String> {
            let path = file(layout);
            if !on {
                return match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                    _ => Ok(()),
                };
            }
            let now = read(layout, program);
            if !over && !now.registered && path.exists() {
                return Ok(()); // deleted by the person in the entry itself (Hidden=true)
            }
            let mut text =
                desktop_entry(program).ok_or("the program's path has a control character")?;
            if !over && now.blocked {
                // A repair keeps the desktop's off switch.
                text = text.replace(
                    "X-GNOME-Autostart-enabled=true",
                    "X-GNOME-Autostart-enabled=false",
                );
            }
            let dir = path.parent().ok_or("no folder")?;
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let tmp = path.with_extension("desktop.tmp");
            std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
        }
    }

    #[cfg(windows)]
    mod imp {
        use super::super::{
            APPROVED_KEY, OsEntry, RUN_KEY, RUN_VALUE, reg_query_data, run_command, windows_state,
        };
        use crate::layout::Layout;
        use std::path::{Path, PathBuf};
        use std::process::{Command, Stdio};

        fn reg_exe() -> PathBuf {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            PathBuf::from(root).join("System32").join("reg.exe")
        }

        fn reg(args: &[&str]) -> Option<String> {
            let o = Command::new(reg_exe())
                .args(args)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            o.status
                .success()
                .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        }

        fn query(key: &str) -> Option<String> {
            reg_query_data(&reg(&["query", key, "/v", RUN_VALUE])?, RUN_VALUE)
        }

        pub fn place(_layout: &Layout) -> String {
            format!(r"{RUN_KEY}\{RUN_VALUE}")
        }

        pub fn read(_layout: &Layout, program: &Path) -> OsEntry {
            windows_state(
                query(RUN_KEY).as_deref(),
                query(APPROVED_KEY).as_deref(),
                &program.to_string_lossy(),
            )
        }

        pub fn write(_layout: &Layout, program: &Path, on: bool, over: bool) -> Result<(), String> {
            if on {
                let data = run_command(&program.to_string_lossy());
                reg(&[
                    "add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &data, "/f",
                ])
                .ok_or("reg add failed")?;
            } else {
                // No value: deleted already.
                let _ = reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]);
            }
            // Off, or the person's own On: Task Manager's off goes too (as Electron's setLoginItemSettings does).
            if !on || over {
                let _ = reg(&["delete", APPROVED_KEY, "/v", RUN_VALUE, "/f"]);
            }
            Ok(())
        }
    }

    #[cfg(target_os = "macos")]
    mod imp {
        use super::super::{OsEntry, launchd_disabled, mac_state};
        use crate::MENU_BAR_LAUNCHD_LABEL as LABEL;
        use crate::layout::Layout;
        use std::path::Path;
        use std::process::{Command, Stdio};

        fn launchctl(args: &[&str]) -> Option<String> {
            let o = Command::new(crate::platform::SERVICE_MANAGER)
                .args(args)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            o.status
                .success()
                .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        }

        pub fn place(layout: &Layout) -> String {
            layout.display(&layout.menu_bar_agent_plist())
        }

        fn domain(layout: &Layout) -> Option<String> {
            crate::platform::user_id(&layout.home).map(|uid| format!("gui/{uid}"))
        }

        pub fn read(layout: &Layout, program: &Path) -> OsEntry {
            let plist = std::fs::read_to_string(layout.menu_bar_agent_plist()).ok();
            let disabled = domain(layout)
                .and_then(|d| launchctl(&["print-disabled", &d]))
                .is_some_and(|out| launchd_disabled(&out, LABEL));
            mac_state(plist.as_deref(), disabled, program)
        }

        /// On and Off are launchd's own switch, kept over logins, which leaves a running program running: a
        /// disabled agent is not started at login (nor by `launchctl bootstrap`). On needs the agent file.
        pub fn write(layout: &Layout, _program: &Path, on: bool, over: bool) -> Result<(), String> {
            if on && !layout.menu_bar_agent_plist().is_file() {
                return Err("there is no agent file: run `devtab menubar on`".into());
            }
            if on && !over {
                return Ok(());
            }
            let d = domain(layout).ok_or("the home folder cannot be read")?;
            let target = format!("{d}/{LABEL}");
            launchctl(&[if on { "enable" } else { "disable" }, &target])
                .map(|_| ())
                .ok_or_else(|| {
                    format!(
                        "launchctl {} {target} failed",
                        if on { "enable" } else { "disable" }
                    )
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_quotes_reserved_characters_and_doubles_backslashes_and_percent() {
        assert_eq!(quote_exec_arg("/usr/bin/x").unwrap(), "/usr/bin/x");
        assert_eq!(quote_exec_arg("/a b/x").unwrap(), "\"/a b/x\"");
        assert_eq!(quote_exec_arg("a$b").unwrap(), "\"a\\$b\"");
        assert_eq!(quote_exec_arg("50%").unwrap(), "50%%");
        assert_eq!(quote_exec_arg("").unwrap(), "\"\"");
        assert!(quote_exec_arg("a\nb").is_none());
        assert_eq!(
            exec_value(&["/a b/x", "--autostart"]).unwrap(),
            "\"/a b/x\" --autostart"
        );
        // A `$` in quotes is `\$`, and the string escape doubles that backslash.
        assert_eq!(exec_value(&["a$b"]).unwrap(), "\"a\\\\$b\"");
    }

    #[test]
    fn the_desktop_entry_starts_this_program_with_the_autostart_argument() {
        let p = Path::new("/h/.local/share/devtab/bin/devtab-menubar");
        let e = desktop_entry(p).unwrap();
        let keys = parse_desktop_entry(&e);
        assert_eq!(
            key(&keys, "Exec"),
            Some("/h/.local/share/devtab/bin/devtab-menubar --autostart")
        );
        assert_eq!(key(&keys, "X-GNOME-Autostart-enabled"), Some("true"));
        assert_eq!(
            linux_state(Some(&e), p),
            OsEntry {
                registered: true,
                ..OsEntry::default()
            }
        );
    }

    #[test]
    fn linux_keeps_the_desktops_off_switch_and_finds_a_moved_program() {
        let p = Path::new("/new/devtab-menubar");
        assert_eq!(linux_state(None, p), OsEntry::default());
        let old = desktop_entry(Path::new("/old/devtab-menubar")).unwrap();
        let s = linux_state(Some(&old), p);
        assert!(s.registered && s.stale && s.wants_repair() && s.starts());
        let hidden = format!("{old}Hidden=true\n");
        let s = linux_state(Some(&hidden), p);
        assert!(!s.registered && !s.wants_repair() && !s.starts());
        let gnome = old.replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false",
        );
        let s = linux_state(Some(&gnome), p);
        assert!(s.registered && s.blocked && !s.starts() && s.stale);
        let gnome_here = desktop_entry(p).unwrap().replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false",
        );
        let s = linux_state(Some(&gnome_here), p);
        assert!(s.registered && s.blocked && !s.stale);
        assert_eq!(s.detail.as_deref(), Some("X-GNOME-Autostart-enabled=false"));
        // Keys of another group do not count.
        let other = format!(
            "{}\n[Desktop Action x]\nHidden=true\n",
            desktop_entry(p).unwrap()
        );
        assert!(linux_state(Some(&other), p).starts());
    }

    #[test]
    #[cfg(unix)] // "/x" is not an absolute path on Windows
    fn the_autostart_folder_follows_xdg_config_home_when_absolute() {
        let home = Path::new("/h");
        assert_eq!(
            linux_autostart_dir(None, home),
            Path::new("/h/.config/autostart")
        );
        assert_eq!(
            linux_autostart_dir(Some(Path::new("rel")), home),
            Path::new("/h/.config/autostart")
        );
        assert_eq!(
            linux_autostart_dir(Some(Path::new("/x")), home),
            Path::new("/x/autostart")
        );
    }

    #[test]
    fn windows_reads_reg_query_and_task_managers_off() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    \
                   dev.devtab.menubar    REG_SZ    \"C:\\Users\\u\\AppData\\Local\\DevTab.Dev\\bin\\devtab-menubar.exe\" --autostart\r\n\r\n";
        let value = reg_query_data(out, RUN_VALUE).unwrap();
        let program = r"c:\users\u\AppData\Local\DevTab.Dev\bin\devtab-menubar.exe";
        assert_eq!(
            windows_state(Some(&value), None, program),
            OsEntry {
                registered: true,
                ..OsEntry::default()
            }
        );
        let approved = "    dev.devtab.menubar    REG_BINARY    030000000000000000000000\r\n";
        let hex = reg_query_data(approved, RUN_VALUE).unwrap();
        let s = windows_state(Some(&value), Some(&hex), program);
        assert!(s.registered && s.blocked && !s.starts() && !s.stale);
        assert!(!approved_blocked(Some("020000000000000000000000")));
        assert!(!approved_blocked(Some("06")));
        assert!(approved_blocked(Some("07")));
        assert!(!approved_blocked(None));
        let s = windows_state(Some(&value), None, r"D:\moved\devtab-menubar.exe");
        assert!(s.stale && s.wants_repair());
        // Started by hand, no flag: another command.
        assert!(windows_state(Some(&format!("\"{program}\"")), None, program).stale);
        assert_eq!(windows_state(None, Some("03"), program), OsEntry::default());
    }

    #[test]
    fn macos_reads_launchds_disabled_list_and_the_agents_program() {
        let out = "disabled services = {\n\t\"com.x\" => enabled\n\t\"dev.devtab.menubar\" => disabled\n}\n";
        assert!(launchd_disabled(out, "dev.devtab.menubar"));
        assert!(!launchd_disabled(out, "com.x"));
        assert!(launchd_disabled(
            "\t\"dev.devtab.menubar\" => true\n",
            "dev.devtab.menubar"
        ));
        assert!(!launchd_disabled(
            "\t\"dev.devtab.menubar.x\" => disabled\n",
            "dev.devtab.menubar"
        ));
        let plist = "<key>ProgramArguments</key>\n<array>\n\t<string>/a &amp; b/devtab-menubar</string>\n\t\
                     <string>--autostart</string>\n</array>";
        assert_eq!(
            plist_program(plist).as_deref(),
            Some("/a & b/devtab-menubar")
        );
        let p = Path::new("/a & b/devtab-menubar");
        assert!(mac_state(Some(plist), false, p).starts());
        let s = mac_state(Some(plist), true, p);
        assert!(s.registered && s.blocked && !s.starts());
        assert!(mac_state(Some(plist), false, Path::new("/other")).stale);
        assert!(!mac_state(None, false, p).registered);
    }

    #[test]
    fn words_say_what_the_system_does() {
        assert_eq!(OsEntry::default().words(), "off");
        assert_eq!(
            OsEntry {
                registered: true,
                ..OsEntry::default()
            }
            .words(),
            "on"
        );
        assert!(
            OsEntry {
                registered: true,
                blocked: true,
                ..OsEntry::default()
            }
            .words()
            .starts_with("off")
        );
    }
}
