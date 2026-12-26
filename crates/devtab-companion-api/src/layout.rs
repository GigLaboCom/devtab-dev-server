//! Where the companion keeps its state, derived from the home directory only (§2.5). Every part of the companion
//! — supervisor, relay, command line — takes its paths from here, so a temporary `HOME` moves all of them.

use std::path::{Path, PathBuf};

/// The browser socket's file name inside `run/`.
pub const BROWSER_SOCKET: &str = "browser.sock";
/// The command line's socket file name inside `run/`.
pub const ADMIN_SOCKET: &str = "admin.sock";
/// The file of the supervisor's stderr inside `logs/`, named in the launchd agent (`packaging/launchd/`).
pub const STDERR_LOG: &str = "devtabd.stderr.log";
/// The file of the menu bar program's stderr inside `logs/`, named in its launchd agent (`packaging/launchd/`).
pub const MENU_BAR_STDERR_LOG: &str = "devtab-menubar.stderr.log";

/// The state directory and what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// `~/Library/Application Support/DevTab.Dev` on macOS (`platform::STATE_IN_HOME`).
    pub root: PathBuf,
    pub home: PathBuf,
}

impl Layout {
    pub fn for_home(home: &Path) -> Self {
        Self {
            root: home.join(crate::platform::STATE_IN_HOME),
            home: home.to_path_buf(),
        }
    }

    /// From `$HOME` (on Windows, `HOME` when set, else `USERPROFILE`: `platform::HOME_VARIABLES`); `None` when it
    /// is unset, empty or relative.
    pub fn from_env() -> Option<Self> {
        let home = crate::platform::HOME_VARIABLES
            .iter()
            .find_map(|name| std::env::var_os(name).filter(|v| !v.is_empty()))
            .map(PathBuf::from)?;
        home.is_absolute().then(|| Self::for_home(&home))
    }

    /// `config.toml`: projects and settings (0600).
    pub fn config(&self) -> PathBuf {
        self.root.join("config.toml")
    }
    /// `host.toml`: what `devtab install-host` registered (origins the relay accepts, manifests written).
    pub fn host_config(&self) -> PathBuf {
        self.root.join("host.toml")
    }
    /// `run/`: sockets and the lock (0700).
    pub fn run(&self) -> PathBuf {
        self.root.join("run")
    }
    pub fn browser_socket(&self) -> PathBuf {
        self.run().join(BROWSER_SOCKET)
    }
    pub fn admin_socket(&self) -> PathBuf {
        self.run().join(ADMIN_SOCKET)
    }
    /// `open.sock`: the system's entry "Open With" (`devtab-open`), one request per connection.
    pub fn open_socket(&self) -> PathBuf {
        self.run().join(crate::open::OPEN_SOCKET)
    }
    pub fn lock(&self) -> PathBuf {
        self.run().join("devtabd.lock")
    }
    /// When the relay last asked launchd to start the supervisor.
    pub fn kickstart_stamp(&self) -> PathBuf {
        self.run().join("kickstart.stamp")
    }
    /// `run/stopped`: written by the supervisor when the person stops it (`devtab stop`, the menu bar's Quit). On
    /// Windows the Task Scheduler's repetition, which starts the supervisor every minute when it is not running, then
    /// leaves it stopped for the rest of that sign-in; `devtab start`, `devtab init` and the relay remove the file
    /// before they ask the service manager to start it.
    pub fn stop_marker(&self) -> PathBuf {
        self.run().join("stopped")
    }
    /// `run/menubar-stopped` (Windows): written by the menu bar program when the person chooses its Quit. Its task's
    /// repetition, which starts it every minute when it is not running, then leaves it off for the rest of that
    /// sign-in; `devtab menubar on` (a step of `devtab init`) and a start by hand remove the file. Its own, not
    /// [`Layout::stop_marker`]: `devtab stop` leaves the program running (its menu starts the companion again), the
    /// relay's start of the companion must not bring back a program the person quit, and a Quit while the companion
    /// is not running writes no `stopped`.
    pub fn menu_bar_stop_marker(&self) -> PathBuf {
        self.run().join("menubar-stopped")
    }
    /// `run/menubar.lock` (Windows): held by the running menu bar program, so that its task's repetition starts no
    /// second one beside one started by hand.
    pub fn menu_bar_lock(&self) -> PathBuf {
        self.run().join("menubar.lock")
    }
    /// `server-home/`: the server's own state (`OPENIDEA_SERVER_HOME`).
    pub fn server_home(&self) -> PathBuf {
        self.root.join("server-home")
    }
    /// `snapshots/`: the companion's "before" copies of files, one folder per project or open file (0700, files
    /// 0600).
    pub fn snapshots(&self) -> PathBuf {
        self.root.join("snapshots")
    }
    /// `scratches/`: the scratches the page keeps on disk (`scratch.*`), `<id>.<extension>` each, their names and
    /// languages in `.meta/`, deleted ones in `.deleted/` for a while (0700, files 0600; `crate::scratch`).
    pub fn scratches(&self) -> PathBuf {
        self.root.join("scratches")
    }
    /// `open-files.json`: the files a person opened outside the added projects (`devtab open`), 0600.
    pub fn open_files(&self) -> PathBuf {
        self.root.join("open-files.json")
    }
    /// `browser.json`: the install numbers pages named in `hello` and the browser profile each was found in, and the
    /// profile a page claimed an opening in after the companion started the browser there, 0600.
    pub fn browser(&self) -> PathBuf {
        self.root.join("browser.json")
    }
    /// `firefox.json`: the addresses of the extension's pages Firefox pages named in `hello`, and whether an opening
    /// starts Firefox (`devtab browser set --browser firefox`), 0600. No earlier version reads it, and none of what it
    /// says is written anywhere else: `browser.json` and `config.toml` know no browser of this name.
    pub fn firefox(&self) -> PathBuf {
        self.root.join("firefox.json")
    }
    /// `profiles.json`: which projects and scratches each browser profile holds, the profiles' names and install
    /// numbers, 0600. No earlier version reads it, and none of what it says is written anywhere else.
    pub fn profiles(&self) -> PathBuf {
        self.root.join("profiles.json")
    }
    /// `scratch-languages.json`: the languages of the page's editor the last page named in `hello` (D62), which the
    /// menu bar's New Scratch… shows; absent until a page has named them, 0600.
    pub fn scratch_languages(&self) -> PathBuf {
        self.root.join("scratch-languages.json")
    }
    /// `integration.json`: what `devtab integrate on` put into the system (the copied helper, whether it was
    /// registered), so that `off` undoes exactly that, 0600.
    pub fn integration(&self) -> PathBuf {
        self.root.join("integration.json")
    }
    /// `pause.json`: whether writing is paused (`devtab pause`, `companion.pause`), since when and by whom; absent
    /// when writing is on, 0600.
    pub fn pause(&self) -> PathBuf {
        self.root.join("pause.json")
    }
    /// `terminal-lost.json`: after how long a session of the page without a view ends (`devtab terminal
    /// lost-after`, the menu bar, `terminal.setLostAfter`), since when and who set it; absent until it is first set
    /// (24 hours), 0600. A file of its own: an older companion reads a `terminal.json` with a field it does not
    /// know as unreadable.
    pub fn terminal_lost(&self) -> PathBuf {
        self.root.join("terminal-lost.json")
    }
    /// `terminal.json`: the terminal's position (`devtab terminal`, the menu bar), since when and who set it; absent
    /// until it is first set (the terminal is then off), 0600.
    pub fn terminal(&self) -> PathBuf {
        self.root.join("terminal.json")
    }
    /// `shell/`: the companion's own scripts that mark the prompts of the shells it starts when the page asks
    /// (`terminal.open` with `shellMarks`), written again when they differ (0700, files 0600). The person's files are
    /// never changed.
    pub fn shell(&self) -> PathBuf {
        self.root.join("shell")
    }
    /// `server-failures.json`: how many times in a row the server inside the supervisor failed and when it last did,
    /// for the pause before the next supervisor starts it; absent until it first fails, 0600.
    pub fn server_failures(&self) -> PathBuf {
        self.root.join("server-failures.json")
    }
    /// `history-report.json`: the counts of the history's report (`devtab history report`) by project id and day —
    /// working sessions, gaps by cause, large and dropped batches — and how the last run ended; no path, 0600.
    pub fn history_report(&self) -> PathBuf {
        self.root.join("history-report.json")
    }
    /// `messages/`: the recent commit messages of each project, for the page's message history (0700, files 0600).
    pub fn messages(&self) -> PathBuf {
        self.root.join("messages")
    }
    /// `run/git/`: the temporary indexes of commits in progress (0700).
    pub fn git_run(&self) -> PathBuf {
        self.run().join("git")
    }
    /// `journal/`: the action journal.
    pub fn journal(&self) -> PathBuf {
        self.root.join("journal")
    }
    /// `logs/`: the debug log and the server's stderr.
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// `logs/devtabd.stderr.log`: what the supervisor wrote to its stderr under launchd (`StandardErrorPath`).
    pub fn stderr_log(&self) -> PathBuf {
        self.logs().join(STDERR_LOG)
    }
    /// `logs/devtab-menubar.stderr.log`: what the menu bar program wrote to its stderr under launchd.
    pub fn menu_bar_stderr_log(&self) -> PathBuf {
        self.logs().join(MENU_BAR_STDERR_LOG)
    }
    /// `menubar.toml`: the menu bar program's own settings, its shortcuts (0600; `crate::menubar`).
    pub fn menu_bar_settings(&self) -> PathBuf {
        self.root.join(crate::menubar::MENU_BAR_SETTINGS)
    }
    /// `bin/`: the installed binaries (development install).
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }
    /// `bin.previous/`: the binaries an update replaced, kept until the next successful update (a symbolic link to
    /// `versions/<version>/bin` where `bin` is one too).
    pub fn bin_previous(&self) -> PathBuf {
        self.root.join("bin.previous")
    }
    /// `versions/`: each update's unpacked archive, `versions/<version>/`.
    pub fn versions(&self) -> PathBuf {
        self.root.join("versions")
    }
    /// `updates/`: each update's download and its job, `updates/<version>/`.
    pub fn updates(&self) -> PathBuf {
        self.root.join("updates")
    }
    /// `update-state.json`: what the update remembers between runs (0600).
    pub fn update_state(&self) -> PathBuf {
        self.root.join("update-state.json")
    }
    /// The supervisor's agent file: the launchd agent's property list on macOS, the `systemd --user` unit on Linux.
    pub fn launch_agent_plist(&self) -> PathBuf {
        self.home
            .join(crate::platform::AGENT_DIR_IN_HOME)
            .join(crate::platform::agent_file_name(crate::LAUNCHD_LABEL))
    }
    /// The menu bar program's agent file (`devtab menubar on`).
    pub fn menu_bar_agent_plist(&self) -> PathBuf {
        self.home
            .join(crate::platform::AGENT_DIR_IN_HOME)
            .join(crate::platform::agent_file_name(
                crate::MENU_BAR_LAUNCHD_LABEL,
            ))
    }

    /// `path` with `~/` for the home directory (paths outside it unchanged).
    pub fn display(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
            // `displayPath` of the page's API is `~/` and the rest with `/` on every system.
            Ok(rest) if cfg!(windows) => format!("~/{}", rest.display()).replace('\\', "/"),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

/// Connects to a socket in `dir` by its file name: `sun_path` holds only 104 bytes (108 on Windows), and a state
/// directory under a long home path is longer. The process's working directory is changed to `dir`: call this only
/// from a single-threaded process (the relay, the command line) or before other threads start.
pub fn connect_in(dir: &Path, name: &str) -> std::io::Result<crate::platform::net::UnixStream> {
    std::env::set_current_dir(dir)?;
    crate::platform::net::UnixStream::connect(name)
}

/// `host.toml`, written by `devtab install-host`: the origins the relay accepts and the manifests written.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HostConfig {
    /// `chrome-extension://<id>/` for each allowed extension.
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    /// The Native Messaging manifests written, to remove them later.
    #[serde(default)]
    pub manifests: Vec<PathBuf>,
    /// The registry keys that name the manifest to the browsers (Windows: `HKCU\…\NativeMessagingHosts\<name>`),
    /// to remove them later; empty on the other systems.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registry_keys: Vec<String>,
    /// The keys above those that writing them created (a browser's `NativeMessagingHosts` that held no host yet),
    /// outermost first: removed with them, each only when it is left empty; empty on the other systems.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registry_created: Vec<String>,
    /// Keys of a later version, kept. Versions 0.2.0 and 0.3.0 do not use the file for a key they do not know, and then
    /// no page connects: a new fact goes into a file of its own.
    #[serde(flatten)]
    pub other: toml::Table,
}

/// The text of a stop marker ([`Layout::stop_marker`], [`Layout::menu_bar_stop_marker`]; Windows): the sign-in it
/// holds for, as `(session, boot)` — the logon session's identifier (`TOKEN_STATISTICS.AuthenticationId`) and when the
/// system started, in seconds since the epoch (the clock less the time since the start).
pub fn stop_mark((session, boot): (u64, u64)) -> String {
    format!("{session:x} {boot}\n")
}

/// Whether the text of a stop marker names the sign-in `(session, boot)` ([`stop_mark`]): the same logon session of
/// the same start of the system (its time as two readings of the clock give it, within half a minute — a session's
/// identifier is used again after a restart).
pub fn stop_mark_names(text: &str, (session, boot): (u64, u64)) -> bool {
    let mut words = text.split_whitespace();
    let marked = words.next().and_then(|w| u64::from_str_radix(w, 16).ok());
    let booted = words.next().and_then(|w| w.parse::<u64>().ok());
    marked == Some(session) && booted.is_some_and(|b| b.abs_diff(boot) <= 30)
}

/// Whether `id` is a Chrome extension id: 32 letters `a`–`p`.
pub fn valid_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// The origin of an extension id.
pub fn extension_origin(id: &str) -> String {
    format!("chrome-extension://{id}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_mark_names_one_sign_in_only() {
        let now = (0x1_0000_2a3b_u64, 1_800_000_000_u64);
        assert_eq!(stop_mark(now), "100002a3b 1800000000\n");
        assert!(stop_mark_names(&stop_mark(now), now));
        // Two readings of the clock: the start of the system within half a minute.
        assert!(stop_mark_names("100002a3b 1799999975", now));
        assert!(stop_mark_names("100002a3b 1800000030", now));
        // Another sign-in, another start of the system, a file that says nothing.
        assert!(!stop_mark_names("100002a3c 1800000000", now));
        assert!(!stop_mark_names("100002a3b 1800000031", now));
        assert!(!stop_mark_names("100002a3b", now));
        assert!(!stop_mark_names("", now));
        assert!(!stop_mark_names("zz 1800000000", now));
    }

    #[test]
    fn extension_ids_are_32_letters_a_to_p() {
        assert!(valid_extension_id("abcdefghijklmnopabcdefghijklmnop"));
        assert!(!valid_extension_id("abcdefghijklmnopabcdefghijklmnoq"));
        assert!(!valid_extension_id("abc"));
        assert!(!valid_extension_id("ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP"));
    }

    #[test]
    fn everything_lives_under_the_home() {
        let l = Layout::for_home(Path::new("/h/someone"));
        #[cfg(target_os = "macos")]
        assert_eq!(
            l.browser_socket(),
            Path::new("/h/someone/Library/Application Support/DevTab.Dev/run/browser.sock")
        );
        #[cfg(target_os = "linux")]
        assert_eq!(
            l.browser_socket(),
            Path::new("/h/someone/.local/share/devtab/run/browser.sock")
        );
        assert_eq!(l.display(Path::new("/h/someone/work/app")), "~/work/app");
        assert_eq!(l.display(Path::new("/opt/x")), "/opt/x");
        assert_eq!(l.display(Path::new("/h/someone")), "~");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn everything_lives_under_the_home_in_its_local_application_data() {
        let l = Layout::for_home(Path::new(r"C:\Users\someone"));
        assert_eq!(
            l.browser_socket(),
            Path::new(r"C:\Users\someone\AppData\Local\DevTab.Dev\run\browser.sock")
        );
        assert_eq!(
            l.launch_agent_plist(),
            Path::new(r"C:\Users\someone\AppData\Local\DevTab.Dev\agent\dev.devtab.companion.xml")
        );
        assert_eq!(
            l.display(Path::new(r"C:\Users\someone\work\app")),
            "~/work/app"
        );
        assert_eq!(l.display(Path::new(r"D:\x")), r"D:\x");
        assert_eq!(l.display(Path::new(r"C:\Users\someone")), "~");
    }

    #[test]
    fn a_later_version_s_host_toml_still_names_the_pages_and_keeps_its_words() {
        let file =
            "allowed_origins = [\"chrome-extension://a/\"]\nlater = 1\n\n[of-later]\na = \"b\"\n";
        let host: HostConfig = toml::from_str(file).unwrap();
        assert_eq!(host.allowed_origins, ["chrome-extension://a/"]);
        let written: toml::Table = toml::from_str(&toml::to_string_pretty(&host).unwrap()).unwrap();
        assert_eq!(written["later"], toml::Value::Integer(1));
        assert_eq!(written["of-later"]["a"], toml::Value::String("b".into()));
        // Versions 0.2.0 and 0.3.0 let no page connect when the file has any other key than these: a field added to
        // the struct fails here.
        let HostConfig {
            allowed_origins: _,
            manifests: _,
            registry_keys: _,
            registry_created: _,
            other: _,
        } = host;
    }
}
