//! The companion a run talks to.
//!
//! - **Isolated** (the default): a temporary home folder of the tool's own with a host manifest for the tool's test
//!   extension (written by `devtab install-host --dev`, as a developer would), its own `devtabd`, stand-ins for
//!   `launchctl`, the login shell and the companion's confirmation window, an empty applications folder (no
//!   browser is ever found or started), a clock of the tool's (`DEVTAB_TEST_CLOCK`: the system's until a scenario
//!   stops it, [`Target::stop_clock`]) and throwaway projects inside. Nothing reaches the real system; everything is
//!   removed afterwards.
//! - **Installed** (`--installed`): the companion registered on this machine, reached through the relay its
//!   installed manifest names, as the allowed extension. The tool configures nothing there: what a person must do
//!   (trust a folder, add a project) it prints and waits for.
//!
//! What depends on the operating system (the home folder as `HOME`, the stand-in scripts, `launchctl`) is in this
//! file; Linux and Windows change it here.

use crate::port::{Launch, Port};
use devtab_companion_api::layout::{HostConfig, Layout};
use devtab_companion_api::test_clock;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The tool's own test extension id (32 letters a–p), allowed only in the isolated home.
pub const PROBE_EXTENSION_ID: &str = "abcdefghijklmnopponmlkjihgfedcba";
/// Another extension's id, never allowed: for the relay's refusal.
pub const OTHER_EXTENSION_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Which companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Isolated,
    Installed,
}

/// The companion's programs.
#[derive(Debug, Clone)]
pub struct Bins {
    pub devtab: PathBuf,
    pub devtabd: PathBuf,
    pub host: PathBuf,
    pub open: PathBuf,
}

impl Bins {
    /// The programs in `dir` (default: the folder of this tool, where cargo builds them all).
    pub fn in_dir(dir: Option<&Path>) -> Self {
        let dir = dir.map_or_else(
            || {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .unwrap_or_default()
            },
            Path::to_path_buf,
        );
        let exe = |name: &str| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        Self {
            devtab: exe("devtab"),
            devtabd: exe("devtabd"),
            host: exe("devtab-host"),
            open: exe("devtab-open"),
        }
    }

    /// The first program that is missing.
    pub fn missing(&self) -> Option<&Path> {
        [&self.devtab, &self.devtabd, &self.host, &self.open]
            .into_iter()
            .find(|p| !p.is_file())
            .map(PathBuf::as_path)
    }
}

/// A program's run.
#[derive(Debug, Clone, Default)]
pub struct CmdOut {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
}

impl CmdOut {
    /// Standard output and error together.
    pub fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// Runs `cmd`, its output collected; a program that cannot start is code -1 with the reason.
pub fn run(cmd: &mut Command) -> CmdOut {
    let started = Instant::now();
    match cmd.stdin(Stdio::null()).output() {
        Ok(out) => CmdOut {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            elapsed: started.elapsed(),
        },
        Err(e) => CmdOut {
            code: -1,
            stdout: String::new(),
            stderr: format!("cannot run {}: {e}", cmd.get_program().to_string_lossy()),
            elapsed: started.elapsed(),
        },
    }
}

/// How to set up an isolated companion.
#[derive(Debug, Clone)]
pub struct IsolatedOpts {
    /// Where the run's temporary folder goes (not under a system folder: the companion refuses projects there).
    pub base: PathBuf,
    /// Keep the temporary folder afterwards (to look at the journal).
    pub keep: bool,
    /// `[server] git` of the companion (`devtab-git` or `direct`); unset, its default.
    pub server_git: Option<String>,
}

/// How to reach the installed companion.
#[derive(Debug, Clone, Default)]
pub struct InstalledOpts {
    pub relay: Option<PathBuf>,
    pub origin: Option<String>,
    /// The throwaway folder's parent (default: the home folder).
    pub work_parent: Option<PathBuf>,
}

/// The companion of a run.
pub struct Target {
    pub mode: Mode,
    /// The home folder the companion runs in.
    pub home: PathBuf,
    pub relay: PathBuf,
    pub origin: String,
    pub bins: Bins,
    /// The run's throwaway folder: projects and files are made only here.
    pub work: PathBuf,
    /// Added to every program the tool starts (the relay, `devtab`, `devtab-open`).
    env: Vec<(OsString, OsString)>,
    /// The `PATH` for `devtab` and `devtab-open`.
    path: Option<OsString>,
    sandbox: Option<Sandbox>,
    /// Whether the companion has its server (always, now that it runs inside `devtabd`).
    pub has_server: bool,
    /// The file of the isolated companion's clock (`DEVTAB_TEST_CLOCK`): it follows the system clock until a
    /// scenario stops it ([`Target::stop_clock`]).
    clock: Option<PathBuf>,
}

/// The isolated companion's time, stopped by the tool: it moves only by [`StillClock::advance`]. Dropped, the time
/// follows the system clock again from where it stood (ahead of it, never back).
pub struct StillClock {
    path: PathBuf,
    at: u64,
}

impl StillClock {
    /// The companion's time now, milliseconds since the Unix epoch.
    pub fn now(&self) -> u64 {
        self.at
    }

    /// Moves the time on by `ms`.
    pub fn advance(&mut self, ms: u64) -> io::Result<()> {
        self.at = self.at.saturating_add(ms);
        test_clock::write(&self.path, &self.at.to_string())
    }
}

impl Drop for StillClock {
    fn drop(&mut self) {
        let ahead = self.at.saturating_sub(test_clock::system_ms());
        let _ = test_clock::write(&self.path, &format!("+{ahead}"));
    }
}

struct Sandbox {
    root: PathBuf,
    daemon: Child,
    keep: bool,
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn write_exe(path: &Path, body: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

impl Target {
    /// Sets up and starts an isolated companion.
    pub fn isolated(bins: Bins, opts: &IsolatedOpts) -> Result<Self, String> {
        if let Some(missing) = bins.missing() {
            return Err(format!(
                "{} is not built: run `cargo build --workspace` first, or name the folder with --bin-dir",
                missing.display()
            ));
        }
        let root = opts
            .base
            .join(format!("run-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&root)
            .map_err(|e| format!("cannot create {}: {e}", root.display()))?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let result = Self::isolated_in(&root, bins, opts);
        if result.is_err() && !opts.keep {
            let _ = std::fs::remove_dir_all(&root);
        }
        result
    }

    #[allow(clippy::too_many_lines)] // the isolated home, piece by piece
    fn isolated_in(root: &Path, bins: Bins, opts: &IsolatedOpts) -> Result<Self, String> {
        let io = |e: io::Error| e.to_string();
        let home = root.join("home");
        let layout = Layout::for_home(&home);
        std::fs::create_dir_all(&layout.root).map_err(io)?;
        // Links are turned on as `devtab integrate on url --outside confirm` would leave them (the companion's window
        // is the stand-in below, which cancels); registering the scheme in the system is what an isolated run must
        // never do, so the setting is written directly.
        let server_git = opts
            .server_git
            .as_ref()
            .map(|way| format!("\n[server]\ngit = \"{way}\"\n"))
            .unwrap_or_default();
        std::fs::write(
            layout.config(),
            format!(
                "version = 1\n{server_git}\n[integration.url]\non = true\noutside = \"confirm\"\n"
            ),
        )
        .map_err(io)?;
        // `devtab-git` next to that `devtabd`, as the install makes it (a link to `devtab`): its server's git goes
        // through it unless `[server] git = "direct"`. Cargo builds no such link; it is made here when missing.
        let devtab_git = bins
            .devtabd
            .with_file_name(devtab_companion_api::platform::exe_name("devtab-git"));
        if std::fs::symlink_metadata(&devtab_git).is_err() {
            // On Windows a hard link: a symlink needs a right a person does not have by default.
            #[cfg(unix)]
            let made = std::os::unix::fs::symlink("devtab", &devtab_git);
            #[cfg(windows)]
            let made = std::fs::hard_link(bins.devtabd.with_file_name("devtab.exe"), &devtab_git);
            match made {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {
                    return Err(format!("cannot make {}: {e}", devtab_git.display()));
                }
                _ => {}
            }
        }
        // The companion's git reads this home's configuration only: an identity of the tool's, no signing.
        std::fs::write(
            home.join(".gitconfig"),
            "[user]\n\tname = Probe Person\n\temail = probe@example.invalid\n[commit]\n\tgpgsign = false\n\
             [init]\n\tdefaultBranch = main\n",
        )
        .map_err(io)?;
        let stand_in = root.join("stand-in");
        // The login shell: never the person's own.
        let shell = stand_in.join("login-shell");
        write_exe(
            &shell,
            &format!(
                "#!/bin/sh\nexport LANG=en_US.UTF-8\nexport PATH=/usr/bin:/bin:/usr/sbin:/sbin\nexport GNUPGHOME={}\n\
                 [ \"$1\" = \"-ilc\" ] || exit 9\nexec /bin/sh -c \"$2\"\n",
                crate::scenario::shell_quote(&home.join(".gnupg").to_string_lossy())
            ),
        )
        .map_err(io)?;
        // launchctl: the relay and the helper ask it to start the supervisor; never the real launchd.
        let launchctl = stand_in.join("bin/launchctl");
        write_exe(&launchctl, "#!/bin/sh\nexit 1\n").map_err(io)?;
        // The companion's confirmation window: every question is cancelled.
        let confirmer = stand_in.join("confirmer");
        write_exe(&confirmer, "#!/bin/sh\ncat >/dev/null\nexit 1\n").map_err(io)?;
        let applications = root.join("Applications");
        std::fs::create_dir_all(&applications).map_err(io)?;
        let work = root.join("work");
        std::fs::create_dir_all(&work).map_err(io)?;
        let path = OsString::from(format!(
            "{}:/usr/bin:/bin:/usr/sbin:/sbin",
            stand_in.join("bin").display()
        ));
        // The companion's clock: the system's until a scenario stops it.
        let clock = root.join("clock");
        let env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), home.clone().into()),
            ("DEVTAB_LAUNCHCTL".into(), launchctl.into()),
            ("DEVTAB_APPLICATIONS".into(), applications.clone().into()),
            (test_clock::VAR.into(), clock.clone().into()),
        ];
        // The host manifest, as a developer registers the unpacked extension: into a browser folder of the run's.
        let browser = root.join("browser-profile");
        std::fs::create_dir_all(&browser).map_err(io)?;
        let out = run(Command::new(&bins.devtab)
            .args([
                "install-host",
                "--dev",
                "--extension-id",
                PROBE_EXTENSION_ID,
                "--browser-dir",
            ])
            .arg(&browser)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env("PATH", &path));
        if out.code != 0 {
            return Err(format!(
                "`devtab install-host --dev` failed: {}",
                out.text().trim()
            ));
        }
        let relay = relay_of_manifests(&[browser
            .join(devtab_companion_api::platform::NATIVE_HOSTS_DIR)
            .join(format!("{}.json", devtab_companion_api::NATIVE_HOST_NAME))])?;
        let stderr = std::fs::File::create(root.join("devtabd.stderr")).map_err(io)?;
        let daemon = Command::new(&bins.devtabd)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env("SHELL", &shell)
            .env("DEVTAB_CONFIRMER", &confirmer)
            // Never the person's agent: an agent socket of the run's (a scenario starts an agent there).
            .env("SSH_AUTH_SOCK", root.join("agent.sock"))
            .env("GNUPGHOME", home.join(".gnupg"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .spawn()
            .map_err(|e| format!("cannot start devtabd: {e}"))?;
        let target = Self {
            mode: Mode::Isolated,
            home,
            relay,
            origin: devtab_companion_api::layout::extension_origin(PROBE_EXTENSION_ID),
            bins,
            work,
            env,
            path: Some(path),
            sandbox: Some(Sandbox {
                root: root.to_path_buf(),
                daemon,
                keep: opts.keep,
            }),
            has_server: true,
            clock: Some(clock),
        };
        target.wait_ready()?;
        Ok(target)
    }

    fn wait_ready(&self) -> Result<(), String> {
        let layout = Layout::for_home(&self.home);
        let deadline = Instant::now() + crate::port::PATIENCE;
        let mut last = String::new();
        loop {
            if layout.browser_socket().exists() {
                let out = self.devtab(&["status"], &self.home);
                last = out.text();
                let ready = if self.has_server {
                    last.contains("server     running")
                } else {
                    out.code == 0
                };
                if ready {
                    return Ok(());
                }
                if self.has_server && last.contains("server     refused") {
                    return Err(format!("the companion refused the server:\n{last}"));
                }
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "the isolated companion did not get ready in {} s; last status:\n{last}",
                    crate::port::PATIENCE.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The installed companion: the relay its manifest names, the extension it allows.
    pub fn installed(opts: &InstalledOpts) -> Result<Self, String> {
        let layout = Layout::from_env().ok_or("HOME is not set")?;
        let host: HostConfig = std::fs::read_to_string(layout.host_config())
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .ok_or("no host.toml: the companion is not registered for a browser (`devtab install-host`)")?;
        let relay = match &opts.relay {
            Some(r) => r.clone(),
            None => relay_of_manifests(&host.manifests)?,
        };
        let origin =
            match (&opts.origin, host.allowed_origins.as_slice()) {
                (Some(o), allowed) if allowed.contains(o) => o.clone(),
                (Some(o), _) => {
                    return Err(format!(
                        "{o} is not an origin the installed companion allows"
                    ));
                }
                (None, [one]) => one.clone(),
                (None, []) => return Err("the installed companion allows no extension".to_owned()),
                (None, _) => return Err(
                    "the installed companion allows several extensions: choose one with --origin"
                        .to_owned(),
                ),
            };
        let devtab = relay.with_file_name(format!("devtab{}", std::env::consts::EXE_SUFFIX));
        let bins = Bins {
            devtab: if devtab.is_file() {
                devtab
            } else {
                PathBuf::from("devtab")
            },
            devtabd: relay.with_file_name("devtabd"),
            host: relay.clone(),
            open: relay.with_file_name("devtab-open"),
        };
        let parent = opts
            .work_parent
            .clone()
            .unwrap_or_else(|| layout.home.clone());
        let work = parent.join(format!("devtab-probe-{}", now_ms()));
        std::fs::create_dir_all(&work)
            .map_err(|e| format!("cannot create {}: {e}", work.display()))?;
        let work = work.canonicalize().map_err(|e| e.to_string())?;
        Ok(Self {
            mode: Mode::Installed,
            home: layout.home,
            relay,
            origin,
            bins,
            work,
            env: Vec::new(),
            path: None,
            sandbox: None,
            has_server: true,
            clock: None,
        })
    }

    /// A relay of any kind with no companion of the tool's behind it (the tool's own tests start a stand-in):
    /// treated as isolated, with a server, and `work` as the throwaway folder.
    pub fn raw(
        relay: PathBuf,
        origin: &str,
        env: Vec<(OsString, OsString)>,
        work: PathBuf,
    ) -> Self {
        Self {
            mode: Mode::Isolated,
            home: work.clone(),
            relay,
            origin: origin.to_owned(),
            bins: Bins::in_dir(None),
            work,
            env,
            path: None,
            sandbox: None,
            has_server: true,
            clock: None,
        }
    }

    /// The relay as Chrome would start it for this extension.
    pub fn launch(&self) -> Launch {
        self.launch_as(&self.origin)
    }

    /// The relay as Chrome would start it for another extension.
    pub fn launch_as(&self, origin: &str) -> Launch {
        Launch {
            relay: self.relay.clone(),
            origin: origin.to_owned(),
            env: self.env.clone(),
        }
    }

    pub fn open_port(&self) -> io::Result<Port> {
        Port::open(&self.launch())
    }

    pub fn is_isolated(&self) -> bool {
        self.mode == Mode::Isolated
    }

    /// Stops the isolated companion's time where it is now; `None` for a companion whose clock is not the tool's
    /// (the installed one).
    pub fn stop_clock(&self) -> Option<io::Result<StillClock>> {
        let path = self.clock.clone()?;
        let at = test_clock::read(&path);
        Some(test_clock::write(&path, &at.to_string()).map(|()| StillClock { path, at }))
    }

    fn command(&self, program: &Path, args: &[&str], cwd: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        if let Some(path) = &self.path {
            cmd.env("PATH", path);
        }
        cmd
    }

    /// `devtab <args>` in `cwd`, as the person would run it in this companion's home.
    pub fn devtab(&self, args: &[&str], cwd: &Path) -> CmdOut {
        run(&mut self.command(&self.bins.devtab, args, cwd))
    }

    /// The helper of "Open With" and of links, `devtab-open <args>`.
    pub fn helper(&self, args: &[&str]) -> CmdOut {
        run(&mut self.command(&self.bins.open, args, &self.work))
    }

    /// The ssh agent socket the isolated companion's git sees (nothing listens until a scenario starts an agent).
    pub fn agent_socket(&self) -> Option<PathBuf> {
        self.sandbox.as_ref().map(|s| s.root.join("agent.sock"))
    }

    /// The run's temporary root (isolated), for the report.
    pub fn sandbox_root(&self) -> Option<&Path> {
        self.sandbox.as_ref().map(|s| s.root.as_path())
    }

    /// The folders a report writes as names.
    pub fn redactor(&self) -> crate::redact::Redactor {
        let mut pairs: Vec<(PathBuf, &str)> = Vec::new();
        if let Some(root) = self.sandbox_root() {
            pairs.push((root.join("home"), "<sandbox-home>"));
            pairs.push((root.join("work"), "<work>"));
            pairs.push((root.to_path_buf(), "<sandbox>"));
        } else {
            pairs.push((self.work.clone(), "~/<work>"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            pairs.push((PathBuf::from(home), "~"));
        }
        crate::redact::Redactor::new(&pairs)
    }

    /// Stops what the run started and removes its folders (isolated), or tells what is left (installed).
    pub fn finish(mut self) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(mut sandbox) = self.sandbox.take() {
            let out = self.devtab(&["stop"], &self.home);
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match sandbox.daemon.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    _ => {
                        notes.push(format!(
                            "devtabd did not stop by `devtab stop` ({}); killed",
                            out.text().trim()
                        ));
                        let _ = sandbox.daemon.kill();
                        let _ = sandbox.daemon.wait();
                        break;
                    }
                }
            }
            if sandbox.keep {
                notes.push(format!(
                    "the run's folder is kept: {}",
                    sandbox.root.display()
                ));
            } else if let Err(e) = std::fs::remove_dir_all(&sandbox.root) {
                notes.push(format!("cannot remove {}: {e}", sandbox.root.display()));
            }
        } else {
            notes.push(format!(
                "the throwaway folder {} is left for you to look at; remove it when done",
                self.work.display()
            ));
        }
        notes
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(sandbox) = &mut self.sandbox {
            if matches!(sandbox.daemon.try_wait(), Ok(None)) {
                let _ = sandbox.daemon.kill();
                let _ = sandbox.daemon.wait();
            }
            if !sandbox.keep {
                let _ = std::fs::remove_dir_all(&sandbox.root);
            }
        }
    }
}

/// The relay a host manifest names (the first manifest that reads).
fn relay_of_manifests(manifests: &[PathBuf]) -> Result<PathBuf, String> {
    for m in manifests {
        let Ok(text) = std::fs::read_to_string(m) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(path) = v.get("path").and_then(serde_json::Value::as_str) {
            return Ok(PathBuf::from(path));
        }
    }
    Err("no host manifest names the relay".to_owned())
}

/// Where isolated runs go by default: `.state/probe/` of the repository this tool was built in (the companion
/// refuses projects under system folders such as the temporary folder), else `.devtab-probe/` in the current folder.
pub fn default_base() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if repo.join("Cargo.toml").is_file() {
        repo.canonicalize().unwrap_or(repo).join(".state/probe")
    } else {
        PathBuf::from(".devtab-probe")
    }
}
