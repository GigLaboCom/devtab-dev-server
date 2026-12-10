//! The registry and the PTY seam with the system's PTYs, on each system with its own harmless local programs: on
//! macOS and Linux `sh -c`, `printf`, `stty`, `head`, `sleep`, `env`, `ls`, with `/bin/sh` as the shell (bash and zsh
//! for the companion's marks, with start files of the test's own); on Windows `cmd /c echo`, `powershell -NoProfile
//! -Command …` and `ping` of the loopback address, with the shell the companion chooses there, started without the
//! person's profile. Each program gets a temporary home folder. A wait for a real program polls with a guard against a
//! hang only.
//!
//! A test whose program differs on Windows has the same name there with the suffix `_windows`. Not on Windows:
//! `the_shell_inherits_no_descriptor` (a child gets no handle at all: the pseudo console's programs are started
//! without inheritance), `real_shell_path_is_the_start_environment_s` (the shell there takes no login start-up) and
//! `real_shell_marks_leave_the_person_s_files_alone` (bash and zsh; PowerShell's marks are tested in
//! `tests/policy.rs`).

use super::pty::{PortablePtyHost, PtyHost};
use super::*;
use crate::clock::ManualClock;
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;

const PATIENCE: Duration = Duration::from_secs(120);

/// A request for the cursor's position, which the pseudo console of Windows sends first and waits to have answered,
/// and the answer a terminal gives (the first row and column).
const CURSOR_REQUEST: &[u8] = b"\x1b[6n";
const CURSOR_ANSWER: &[u8] = b"\x1b[1;1R";

/// A temporary home folder, removed when dropped.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "devtabd-term-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // macOS's temporary folder is behind a symlink; Windows would answer a `\\?\` path, which is no folder to
        // start a program in.
        if cfg!(windows) {
            Self(dir)
        } else {
            Self(dir.canonicalize().unwrap())
        }
    }

    /// What every program of a test gets: the home folder, a short `PATH` of the system's own programs, and on
    /// Windows the system's folders a program needs to start, with the profile's folders in the home folder (where
    /// PowerShell keeps what it caches).
    fn base(&self) -> Vec<(OsString, OsString)> {
        #[cfg(unix)]
        {
            vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), self.0.clone().into_os_string()),
                ("SHELL".into(), "/bin/sh".into()),
            ]
        }
        #[cfg(windows)]
        {
            let root = system_root();
            let path = std::env::join_paths([
                root.join("System32"),
                root.clone(),
                root.join(r"System32\WindowsPowerShell\v1.0"),
            ])
            .unwrap();
            let mut vars: Vec<(OsString, OsString)> = vec![
                ("PATH".into(), path),
                ("USERPROFILE".into(), self.0.clone().into_os_string()),
                ("APPDATA".into(), self.0.join(r"AppData\Roaming").into()),
                ("LOCALAPPDATA".into(), self.0.join(r"AppData\Local").into()),
                ("TEMP".into(), self.0.clone().into_os_string()),
                ("TMP".into(), self.0.clone().into_os_string()),
                ("SystemRoot".into(), root.clone().into_os_string()),
                ("windir".into(), root.clone().into_os_string()),
                ("ComSpec".into(), root.join(r"System32\cmd.exe").into()),
            ];
            for name in ["SystemDrive", "PATHEXT"] {
                if let Some(value) = std::env::var_os(name) {
                    vars.push((name.into(), value));
                }
            }
            vars
        }
    }

    fn launch(&self, extra: &[(&str, &str)]) -> Launch {
        let mut vars = self.base();
        vars.extend(
            extra
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
        );
        Launch { vars }
    }

    fn request(&self, program: &Path, args: &[&str], columns: u16, rows: u16) -> PtyRequest {
        PtyRequest {
            program: program.to_path_buf(),
            args: args.iter().map(OsString::from).collect(),
            cwd: self.0.clone(),
            env: self.base(),
            columns,
            rows,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // Windows keeps a folder while a process that is ending still has it as its current folder: there the
        // removal is tried again for a while (a clean-up, not a check).
        let mut tries = if cfg!(windows) { 100 } else { 1 };
        while std::fs::remove_dir_all(&self.0)
            .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
        {
            tries -= 1;
            if tries == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until no process of these groups is left; a failure tells which are and their state (`E` is one that
/// cannot finish exiting).
#[cfg(unix)]
fn wait_gone(groups: &[i32]) {
    let deadline = Instant::now() + PATIENCE;
    while groups.iter().any(|&g| crate::sys::group_alive(g)) {
        if Instant::now() >= deadline {
            let ps = std::process::Command::new("ps")
                .args(["-A", "-o", "pid=,ppid=,pgid=,stat=,command="])
                .output()
                .map_or_else(
                    |e| format!("no ps: {e}"),
                    |o| String::from_utf8_lossy(&o.stdout).into_owned(),
                );
            let left: Vec<&str> = ps
                .lines()
                .filter(|l| {
                    let mut words = l.split_whitespace().map(str::parse::<i32>);
                    matches!(words.nth(2), Some(Ok(g)) if groups.contains(&g))
                })
                .collect();
            panic!(
                "left of the groups {groups:?} (pid, ppid, pgid, stat, command):\n{}",
                left.join("\n")
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The output of a PTY, read on a thread of its own, until it closes. A request for the cursor's position is
/// answered, as a terminal answers it.
struct Output {
    chunks: mpsc::Receiver<Vec<u8>>,
    text: String,
}

impl Output {
    fn of(pty: &Arc<dyn Pty>) -> Self {
        let (tx, chunks) = mpsc::channel();
        let pty = pty.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = pty.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if asks_for_the_cursor(&buf[..n]) {
                    let _ = pty.write(CURSOR_ANSWER);
                }
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            chunks,
            text: String::new(),
        }
    }

    /// Reads until the output holds `want`.
    #[cfg(unix)]
    fn until(&mut self, want: &str) -> &str {
        self.until_seen(want, |text| text.contains(want))
    }

    /// Reads until `seen` holds for the output.
    fn until_seen(&mut self, what: &str, seen: impl Fn(&str) -> bool) -> &str {
        while !seen(&self.text) {
            let chunk = self
                .chunks
                .recv_timeout(PATIENCE)
                .unwrap_or_else(|_| panic!("{what} in {:?}", self.text));
            self.text.push_str(&String::from_utf8_lossy(&chunk));
        }
        &self.text
    }

    /// Reads until the PTY closes.
    fn all(&mut self) -> &str {
        while let Ok(chunk) = self.chunks.recv_timeout(PATIENCE) {
            self.text.push_str(&String::from_utf8_lossy(&chunk));
        }
        &self.text
    }
}

fn asks_for_the_cursor(bytes: &[u8]) -> bool {
    bytes
        .windows(CURSOR_REQUEST.len())
        .any(|w| w == CURSOR_REQUEST)
}

/// The text without its escape sequences (CSI `ESC [ … final`, OSC `ESC ] … BEL` or `ESC ] … ESC \`, and two-byte
/// `ESC x`), each replaced by a line break: the pseudo console of Windows moves the cursor between what it paints,
/// so what it shows is checked word by word.
#[cfg(windows)]
fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        out.push('\n');
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn spawn(request: &PtyRequest) -> Arc<dyn Pty> {
    Arc::from(PortablePtyHost.spawn(request).expect("a pty"))
}

fn registry(home: &Home) -> (Terminals, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::at(1_000_000));
    let terminals = Terminals::new(
        Arc::new(PortablePtyHost),
        clock.clone(),
        TerminalLimits::default(),
    );
    terminals.set_launch(home.launch(&[]));
    (terminals, clock)
}

/// Takes `bytes` of output from an attachment, moving the clock where small pieces wait.
fn take(att: &Attachment, clock: &ManualClock, bytes: u64) {
    let mut got = 0;
    let mut idle = 0;
    while got < bytes {
        match att.try_next() {
            Some(AttachStep::Part(AttachPart::Output { data, .. })) => got += data.len() as u64,
            Some(AttachStep::Part(_)) => {}
            Some(AttachStep::End(end)) => panic!("{end:?} after {got} bytes"),
            None => {
                idle += 1;
                assert!(idle < 1_000, "{got} of {bytes} bytes");
                clock.advance(COALESCE_MS);
            }
        }
    }
    assert_eq!(got, bytes);
}

// ---------------------------------------------------------------------------------------------------------------
// macOS and Linux.

#[cfg(unix)]
#[test]
fn real_output_and_exit() {
    let home = Home::new("exit");
    let pty = spawn(&home.request(
        Path::new("/bin/sh"),
        &["-c", "printf hello; exit 4"],
        80,
        24,
    ));
    let mut out = Output::of(&pty);
    assert!(out.all().contains("hello"), "{:?}", out.text);
    assert_eq!(pty.wait(), Some(4));
}

#[cfg(unix)]
#[test]
fn real_size_reaches_the_program() {
    let home = Home::new("size");
    let pty = spawn(&home.request(
        Path::new("/bin/sh"),
        &["-c", "stty size; read x; stty size"],
        100,
        30,
    ));
    let mut out = Output::of(&pty);
    out.until("30 100");
    pty.resize(132, 43).unwrap();
    pty.write(b"\n").unwrap();
    out.until("43 132");
    assert_eq!(pty.wait(), Some(0));
}

#[cfg(unix)]
#[test]
fn real_credit_stops_the_program() {
    let home = Home::new("credit");
    let (terminals, clock) = registry(&home);
    // The program writes only after the attachment is there: before it, output is read freely.
    let opened = terminals
        .open_request(&home.request(
            Path::new("/bin/sh"),
            &["-c", "read x; head -c 2000000 /dev/zero"],
            80,
            24,
        ))
        .unwrap();
    let id = opened.session;
    let att = terminals.attach(&id, None, true).unwrap();
    terminals.input(&att.id, b"\n").unwrap();
    terminals.wait_state(&id, "256 KiB read", |st| {
        st.ring.end() >= 262_144 && st.reader == session::Reader::AtGate
    });
    let end = |t: &Terminals| t.list()[0].end;
    assert_eq!(end(&terminals), 262_144);
    take(&att, &clock, 262_144);
    assert_eq!(
        end(&terminals),
        262_144,
        "nothing more without an acknowledgement"
    );
    terminals.ack(&att.id, 262_144).unwrap();
    terminals.wait_state(&id, "512 KiB read", |st| {
        st.ring.end() >= 524_288 && st.reader == session::Reader::AtGate
    });
    assert_eq!(end(&terminals), 524_288);
    terminals.stop_all();
}

#[cfg(unix)]
#[test]
fn real_shell_is_a_login_shell() {
    let home = Home::new("login");
    let launch = home.launch(&[
        ("DEVTAB_TEST_CLOCK", "/nowhere"),
        ("OPENIDEA_SKIP_SHELL_ENV", "1"),
        ("TERM_PROGRAM", "iTerm.app"),
        ("LC_TERMINAL", "iTerm2"),
        ("ITERM_SESSION_ID", "w0t0p0:1"),
        ("WT_SESSION", "1"),
        ("TMUX", "/tmp/tmux-1/default,1,0"),
        ("COLORFGBG", "0;15"),
    ]);
    let request = shell::shell_request_in(&launch, home.0.clone(), 80, 24, None);
    assert_eq!(request.program, PathBuf::from("/bin/sh"));
    assert_eq!(request.args, vec![OsString::from("-l")]);
    // The login shell itself prints what its environment is.
    let mut printing = request.clone();
    printing.args.extend(["-c".into(), "env".into()]);
    let pty = spawn(&printing);
    let mut out = Output::of(&pty);
    let text = out.all().replace('\r', "");
    let vars: Vec<&str> = text.lines().collect();
    let home_line = format!("HOME={}", home.0.display());
    for want in [
        "TERM=xterm-256color",
        "TERM_PROGRAM=DevTab.Dev",
        "COLORTERM=truecolor",
        home_line.as_str(),
    ] {
        assert!(vars.contains(&want), "{want} in {vars:?}");
    }
    for line in &vars {
        let name = line.split('=').next().unwrap_or_default();
        assert!(
            !name.starts_with("DEVTAB_")
                && !name.starts_with("OPENIDEA_")
                && !name.starts_with("CARGO")
                && !shell::FOREIGN_TERMINAL_NAMES.contains(&name),
            "{line}"
        );
    }
    assert_eq!(pty.wait(), Some(0));
}

/// The shell's `PATH` is the start environment's — on Linux the short one `systemd --user` starts the companion
/// with — never this process's (in `devtabd`, the server's environment): as it is without a login, and with the login
/// shell's start-up, which may add to it but keeps what it had.
#[cfg(unix)]
#[test]
fn real_shell_path_is_the_start_environment_s() {
    let home = Home::new("path");
    let path = format!(
        "{}:/usr/bin:/bin",
        home.0.join("bin-of-the-start").display()
    );
    let mut launch = home.launch(&[]);
    launch.vars.retain(|(name, _)| name != "PATH");
    launch.vars.push(("PATH".into(), path.clone().into()));
    assert_ne!(std::env::var("PATH").ok(), Some(path.clone()));
    let request = shell::shell_request_in(&launch, home.0.clone(), 80, 24, None);
    let given: Vec<&OsString> = request
        .env
        .iter()
        .filter(|(name, _)| name == "PATH")
        .map(|(_, value)| value)
        .collect();
    assert_eq!(given, [&OsString::from(&path)]);
    let printed = |args: Vec<OsString>| {
        let mut printing = request.clone();
        printing.args = args;
        printing
            .args
            .extend(["-c".into(), "printf '%s\\n' \"$PATH\"".into()]);
        let pty = spawn(&printing);
        let mut out = Output::of(&pty);
        let text = out.all().trim().to_owned();
        assert_eq!(pty.wait(), Some(0));
        text
    };
    assert_eq!(printed(Vec::new()), path, "without a login");
    let login = printed(request.args.clone());
    let entries: Vec<&str> = login.split(':').collect();
    for want in path.split(':') {
        assert!(
            entries.contains(&want),
            "{want} in the login shell's {login}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_shell_inherits_no_descriptor() {
    let home = Home::new("fds");
    // Descriptors of this process that a child would inherit (not close-on-exec).
    let (_read, _write) = crate::sys::inheritable_pipe();
    // The shell lists them itself (one descriptor for the folder it reads): macOS's `ls` walks a folder with two.
    let listing = if cfg!(target_os = "linux") {
        "echo /proc/self/fd/*"
    } else {
        "echo /dev/fd/*"
    };
    let pty = spawn(&home.request(Path::new("/bin/sh"), &["-c", listing], 80, 24));
    let mut out = Output::of(&pty);
    let text = out.all().to_owned();
    let open: Vec<u32> = text
        .split_whitespace()
        .filter_map(|w| w.rsplit('/').next()?.parse().ok())
        .collect();
    assert!(open.contains(&0), "{text:?}");
    assert!(
        open.len() <= 4 && open.iter().all(|&fd| fd <= 3),
        "{open:?}"
    );
    pty.wait();
}

#[cfg(unix)]
#[test]
fn real_busy() {
    let home = Home::new("busy");
    let (terminals, clock) = registry(&home);
    let id = terminals.open(Start::Home, 80, 24).unwrap().session;
    let att = terminals.attach(&id, None, true).unwrap();
    assert!(!terminals.list()[0].busy);
    terminals.input(&att.id, b"sleep 30\n").unwrap();
    // Busy from the fork on; named after the program once it is executed.
    wait_until("busy with sleep", || {
        let line = &terminals.list()[0];
        line.busy && line.title == "sleep"
    });
    let (Some(shell), Some(front)) = terminals.pids(&id) else {
        panic!("pids")
    };
    assert_ne!(shell, front);
    assert_eq!(terminals.end(&id), Ok(true));
    clock.advance(KILL_GRACE_MS);
    terminals.wait_state(&id, "ended", |st| matches!(st.life, Life::Exited { .. }));
    let front = i32::try_from(front).unwrap();
    wait_until("no sleep left", || !crate::sys::group_alive(front));
    assert_eq!(terminals.list()[0].state, "exited");
}

#[cfg(unix)]
#[test]
fn real_end_leaves_nothing() {
    let home = Home::new("stop");
    let (terminals, _clock) = registry(&home);
    let shells: Vec<i32> = (0..3)
        .map(|_| {
            let id = terminals.open(Start::Home, 80, 24).unwrap().session;
            i32::try_from(terminals.pids(&id).0.unwrap()).unwrap()
        })
        .collect();
    for &pid in &shells {
        assert!(crate::sys::group_alive(pid));
    }
    terminals.stop_all();
    wait_gone(&shells);
    assert_eq!(terminals.live_count(), 0);
}

/// On macOS a program that leads a session does not finish exiting, whatever it is sent, while its terminal holds
/// output nobody read: a stop with the reader held at the gate still reads it.
#[cfg(unix)]
#[test]
fn real_end_with_unread_output_leaves_nothing() {
    let home = Home::new("unread");
    let (terminals, _clock) = registry(&home);
    let id = terminals
        .open_request(&home.request(
            Path::new("/bin/sh"),
            &["-c", "read x; exec head -c 2000000 /dev/zero"],
            80,
            24,
        ))
        .unwrap()
        .session;
    let pid = i32::try_from(terminals.pids(&id).0.unwrap()).unwrap();
    let att = terminals.attach(&id, None, true).unwrap();
    terminals.input(&att.id, b"\n").unwrap();
    // Nothing is acknowledged: the gate closes, and the program writes on until the terminal is full.
    terminals.wait_state(&id, "the reader at the gate", |st| {
        st.reader == session::Reader::AtGate
    });
    terminals.stop_all();
    wait_gone(&[pid]);
}

/// Every file of a folder with its bytes.
#[cfg(unix)]
fn files_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| (e.path(), std::fs::read(e.path()).unwrap()))
        .collect();
    out.sort();
    out
}

/// The companion's marks in a real bash (and zsh, where the system has it): the person's files are read as the shell
/// reads them and stay as they were, the shell marks the prompt and a command's end with its code, and what the
/// companion changed to get there is given back. Bash runs twice: as the companion starts the system's bash, and as
/// it starts a bash that reads no `ENV` (macOS's own, Apple's 3.2: `--rcfile`, the login files read by the script).
/// On macOS the two are the same; elsewhere the second shows that a bash which does read `ENV` takes that way too.
#[cfg(unix)]
#[test]
#[allow(clippy::too_many_lines)] // one session of each shell, its steps in their order
fn real_shell_marks_leave_the_person_s_files_alone() {
    // The shell, whether the companion takes it for a bash that reads no `ENV`, the person's start files, a line one
    // of them prints, the shell's own history file.
    type Shell<'a> = (&'a str, bool, &'a [(&'a str, &'a str)], &'a str, &'a str);
    let bash: &[(&str, &str)] = &[
        (
            ".bash_profile",
            "printf 'person-%s\\n' profile\nPS1='p$ '\nPROMPT_COMMAND='printf \"person-%s\\n\" pc'\n",
        ),
        (".bashrc", "printf 'person-%s\\n' rc\n"),
    ];
    let shells: [Shell<'_>; 3] = [
        ("/bin/bash", false, bash, "person-profile", ".bash_history"),
        ("/bin/bash", true, bash, "person-profile", ".bash_history"),
        (
            "/bin/zsh",
            false,
            &[
                (".zshenv", "printf 'person-%s\\n' zshenv\n"),
                (".zshrc", "printf 'person-%s\\n' zshrc\nPS1='z%# '\n"),
            ],
            "person-zshrc",
            ".zsh_history",
        ),
    ];
    let mut ran = 0;
    for (program, without_env, files, marker, history) in shells {
        if !Path::new(program).exists() {
            continue;
        }
        ran += 1;
        let what = if without_env {
            format!("{program} as a bash without ENV")
        } else {
            program.to_owned()
        };
        let home = Home::new("marks");
        let state = Home::new("marks-state");
        for (name, text) in files {
            std::fs::write(home.0.join(name), text).unwrap();
        }
        let before = files_of(&home.0);
        let launch = Launch {
            vars: vec![
                ("SHELL".into(), program.into()),
                ("HOME".into(), home.0.clone().into_os_string()),
                ("PATH".into(), "/usr/bin:/bin".into()),
            ],
        };
        let mut request = shell::shell_request_in(&launch, home.0.clone(), 80, 24, None);
        let dir = state.0.join("shell");
        let scripts = if without_env {
            shell_marks::CompanionScripts::with_bash_without_env(dir, Some(PathBuf::from(program)))
        } else {
            shell_marks::CompanionScripts::new(dir)
        };
        assert_eq!(
            shell_marks::ShellMarks::apply(&scripts, &mut request),
            devtab_companion_api::methods::ShellMarksState::On,
            "{what}"
        );
        let pty = spawn(&request);
        let mut out = Output::of(&pty);
        out.until("133;B");
        pty.write(b"sh -c 'exit 3'\n").unwrap();
        out.until("133;D;3");
        // What the companion changed is the person's again: no ENV, ZDOTDIR or HISTFILE of its own exported.
        pty.write(b"printf '[%s|%s|%s]\\n' \"${ENV-none}\" \"${ZDOTDIR-none}\" \"$(sh -c 'printf %s \"${HISTFILE-none}\"')\"\n")
            .unwrap();
        out.until("[none|none|none]");
        if program.ends_with("bash") {
            // POSIX mode is off again, and none of the companion's own variables is left for a child.
            pty.write(b"printf '[%s|%s]\\n' \"$(shopt -oq posix && echo posix || echo plain)\" \"$(env | grep -c '^DEVTAB_SHELL_')\"\n")
                .unwrap();
            out.until("[plain|0]");
        }
        pty.write(b"exit\n").unwrap();
        let text = out.all().to_owned();
        assert_eq!(pty.wait(), Some(0), "{what}: {text:?}");
        let at = |mark: &str| {
            text.find(mark)
                .unwrap_or_else(|| panic!("{what}: {mark} in {text:?}"))
        };
        assert!(at(marker) < at("133;A"), "{what}: {text:?}");
        assert!(at("133;A") < at("133;B"), "{what}: {text:?}");
        assert!(at("133;B") < at("133;C"), "{what}: {text:?}");
        assert!(at("133;C") < at("133;D;3"), "{what}: {text:?}");
        if program.ends_with("bash") {
            // A login bash reads its profile, not .bashrc; so does the script for the bash that is started as none.
            assert!(!text.contains("person-rc"), "{what}: {text:?}");
            // The person's own PROMPT_COMMAND still runs, inside the marks: after A, before B, and after D.
            assert!(
                text[at("133;A")..at("133;B")].contains("person-pc"),
                "{what}: {text:?}"
            );
            assert!(
                text[at("133;D;3")..].contains("person-pc"),
                "{what}: {text:?}"
            );
        }
        // The person's files are as they were; the shell's own history is where it would be without the marks.
        let after: Vec<(PathBuf, Vec<u8>)> = files_of(&home.0)
            .into_iter()
            .filter(|(p, _)| !p.ends_with(history))
            .collect();
        assert_eq!(after, before, "{what}");
        assert!(!home.0.join(".sh_history").exists(), "{what}");
    }
    assert!(
        ran >= 1,
        "bash is there on every unix the companion runs on"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Windows.

/// The system's folder, where Windows's own programs are.
#[cfg(windows)]
fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

#[cfg(windows)]
fn cmd() -> PathBuf {
    system_root().join(r"System32\cmd.exe")
}

#[cfg(windows)]
fn powershell() -> PathBuf {
    system_root().join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// A child of the shell that runs longer than [`PATIENCE`]: one that ended by itself cannot pass for one that was
/// ended.
#[cfg(windows)]
const PING: &[u8] = b"ping -n 600 127.0.0.1\r";

/// The shell the companion starts on Windows, in the home folder, without the person's profile: `-NoProfile` for
/// PowerShell, `/d` (no `AutoRun`) for `cmd`.
#[cfg(windows)]
fn shell_without_profile(home: &Home) -> PtyRequest {
    let mut request = shell::shell_request_in(&home.launch(&[]), home.0.clone(), 120, 30, None);
    request.args = if shell::shell_name(&request.program).eq_ignore_ascii_case("cmd") {
        vec!["/d".into()]
    } else {
        vec!["-NoLogo".into(), "-NoProfile".into()]
    };
    request
}

/// The processes a test watches; whatever still runs when it is dropped is ended, so a failing test leaves none.
#[cfg(windows)]
#[derive(Default)]
struct Watched(Vec<crate::sys::WatchedProcess>);

#[cfg(windows)]
impl Watched {
    fn add(&mut self, pid: u32) {
        self.0
            .push(crate::sys::WatchedProcess::of(pid).unwrap_or_else(|| panic!("{pid} runs")));
    }

    fn all_ended(&self) -> bool {
        self.0.iter().all(crate::sys::WatchedProcess::ended)
    }
}

#[cfg(windows)]
impl Drop for Watched {
    fn drop(&mut self) {
        for process in &self.0 {
            process.end();
        }
    }
}

/// An attachment read as the page reads it: its output gathered (the clock moved where small pieces wait), and the
/// pseudo console's request for the cursor's position answered.
#[cfg(windows)]
struct View<'a> {
    terminals: &'a Terminals,
    att: &'a Attachment,
    clock: &'a ManualClock,
    text: String,
    /// The offset after the last output taken.
    sent: u64,
}

#[cfg(windows)]
impl<'a> View<'a> {
    fn new(terminals: &'a Terminals, att: &'a Attachment, clock: &'a ManualClock) -> Self {
        Self {
            terminals,
            att,
            clock,
            text: String::new(),
            sent: 0,
        }
    }

    /// Reads until what it shows (without escape sequences) holds `want`.
    fn until(&mut self, want: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !visible(&self.text).contains(want) {
            assert!(Instant::now() < deadline, "{want:?} in {:?}", self.text);
            match self.att.try_next() {
                Some(AttachStep::Part(AttachPart::Output { offset, data })) => {
                    if asks_for_the_cursor(&data) {
                        self.terminals.input(&self.att.id, CURSOR_ANSWER).unwrap();
                    }
                    self.sent = offset + data.len() as u64;
                    self.text.push_str(&String::from_utf8_lossy(&data));
                }
                Some(AttachStep::Part(_)) => {}
                Some(AttachStep::End(end)) => panic!("{end:?} before {want:?} in {:?}", self.text),
                None => {
                    self.clock.advance(COALESCE_MS);
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}

/// Opens the shell in `terminals` and has it run a long `ping`; once the session is busy, the shell and its
/// children are watched. The session's id, the shell's pid and its children's.
#[cfg(windows)]
fn busy_shell(
    terminals: &Terminals,
    clock: &ManualClock,
    home: &Home,
    watched: &mut Watched,
) -> (String, u32, Vec<u32>) {
    let id = terminals
        .open_request(&shell_without_profile(home))
        .unwrap()
        .session;
    let att = terminals.attach(&id, None, true).unwrap();
    // The prompt, once the cursor's position is answered.
    View::new(terminals, &att, clock).until(">");
    let line = |t: &Terminals| t.list().into_iter().find(|l| l.session == id).unwrap();
    assert!(!line(terminals).busy);
    terminals.input(&att.id, PING).unwrap();
    wait_until("busy with ping", || line(terminals).busy);
    let (Some(shell), None) = terminals.pids(&id) else {
        panic!("the shell's pid, and none in front")
    };
    let children = crate::sys::child_processes(shell);
    assert!(!children.is_empty());
    watched.add(shell);
    for &child in &children {
        watched.add(child);
    }
    (id, shell, children)
}

#[cfg(windows)]
#[test]
fn real_output_and_exit_windows() {
    let home = Home::new("exit");
    let pty = spawn(&home.request(&cmd(), &["/d", "/c", "echo hello& exit /b 4"], 80, 24));
    let mut out = Output::of(&pty);
    // The pseudo console's output ends once it is closed, after the program's end.
    assert_eq!(pty.wait(), Some(4));
    assert!(out.all().contains("hello"), "{:?}", out.text);
}

/// No page attached: the companion answers the pseudo console's request for the cursor's position, so what the
/// program writes comes out (Windows 10 shows nothing before the answer), and a page that attaches later does not get
/// the request to answer again.
#[cfg(windows)]
#[test]
fn real_output_without_a_viewer_windows() {
    let home = Home::new("alone");
    let (terminals, clock) = registry(&home);
    let id = terminals
        .open_request(&home.request(&cmd(), &["/d", "/c", "echo hello& exit /b 4"], 80, 24))
        .unwrap()
        .session;
    terminals.wait_state(&id, "exited", |st| matches!(st.life, Life::Exited { .. }));
    let line = terminals
        .list()
        .into_iter()
        .find(|l| l.session == id)
        .unwrap();
    assert_eq!(line.code, Some(4));
    let att = terminals.attach(&id, None, true).unwrap();
    let mut seen = Vec::new();
    let deadline = Instant::now() + PATIENCE;
    let end = loop {
        assert!(Instant::now() < deadline, "the output");
        match att.try_next() {
            Some(AttachStep::Part(AttachPart::Output { data, .. })) => seen.extend(data),
            Some(AttachStep::Part(_)) => {}
            Some(AttachStep::End(end)) => break end,
            None => clock.advance(COALESCE_MS),
        }
    };
    assert_eq!(
        end,
        AttachEnd {
            reason: EndReason::Exited,
            code: Some(4)
        }
    );
    let text = String::from_utf8_lossy(&seen);
    assert!(text.contains("hello"), "{text:?}");
    assert!(!asks_for_the_cursor(&seen), "{text:?}");
}

/// An exit code above `i32::MAX` comes whole: `-1073741510` is `0xC000013A` (a console's Ctrl+C) as a signed number,
/// and the process's exit code, unsigned, is 3221225786.
#[cfg(windows)]
#[test]
fn real_large_exit_code_windows() {
    let home = Home::new("code");
    let pty = spawn(&home.request(&cmd(), &["/d", "/c", "exit -1073741510"], 80, 24));
    let _answers = Output::of(&pty);
    assert_eq!(pty.wait(), Some(3_221_225_786));
}

#[cfg(windows)]
#[test]
fn real_size_reaches_the_program_windows() {
    let home = Home::new("size");
    let pty = spawn(&home.request(
        &powershell(),
        &[
            "-NoLogo",
            "-NoProfile",
            "-Command",
            "$Host.UI.RawUI.WindowSize.Width; Read-Host; $Host.UI.RawUI.WindowSize.Width",
        ],
        100,
        30,
    ));
    let mut out = Output::of(&pty);
    let shown =
        |word: &'static str| move |text: &str| visible(text).split_whitespace().any(|w| w == word);
    out.until_seen("100", shown("100"));
    pty.resize(132, 30).unwrap();
    pty.write(b"\r").unwrap();
    out.until_seen("132", shown("132"));
    assert_eq!(pty.wait(), Some(0));
}

#[cfg(windows)]
#[test]
fn real_credit_stops_the_program_windows() {
    let home = Home::new("credit");
    let (terminals, clock) = registry(&home);
    // The program writes only after the attachment is there and has answered the pseudo console.
    let id = terminals
        .open_request(&home.request(
            &powershell(),
            &[
                "-NoLogo",
                "-NoProfile",
                "-Command",
                "'ready'; $null = Read-Host; 'x' * 2000000",
            ],
            80,
            24,
        ))
        .unwrap()
        .session;
    let mut watched = Watched::default();
    watched.add(terminals.pids(&id).0.unwrap());
    let att = terminals.attach(&id, None, true).unwrap();
    let mut view = View::new(&terminals, &att, &clock);
    view.until("ready");
    let taken = view.sent;
    terminals.input(&att.id, b"\r").unwrap();
    terminals.wait_state(&id, "256 KiB read", |st| {
        st.ring.end() >= 262_144 && st.reader == session::Reader::AtGate
    });
    let end = |t: &Terminals| t.list()[0].end;
    assert_eq!(end(&terminals), 262_144);
    take(&att, &clock, 262_144 - taken);
    assert_eq!(
        end(&terminals),
        262_144,
        "nothing more without an acknowledgement"
    );
    terminals.ack(&att.id, 262_144).unwrap();
    terminals.wait_state(&id, "512 KiB read", |st| {
        st.ring.end() >= 524_288 && st.reader == session::Reader::AtGate
    });
    assert_eq!(end(&terminals), 524_288);
    terminals.stop_all();
    wait_until("the program ended", || watched.all_ended());
}

#[cfg(windows)]
#[test]
fn real_shell_is_a_login_shell_windows() {
    let home = Home::new("login");
    let launch = home.launch(&[
        ("DEVTAB_TEST_CLOCK", "nowhere"),
        ("OPENIDEA_SKIP_SHELL_ENV", "1"),
        ("TERM_PROGRAM", "vscode"),
        ("WT_SESSION", "1"),
        ("WT_PROFILE_ID", "x"),
        ("COLORFGBG", "0;15"),
    ]);
    let request = shell::shell_request_in(&launch, home.0.clone(), 500, 50, None);
    // The server's choice — pwsh, powershell, else COMSPEC — without arguments: no login start-up on Windows.
    assert_eq!(
        request.program,
        PathBuf::from(ide_terminal::default_shell_path())
    );
    assert!(request.args.is_empty(), "{:?}", request.args);
    let name = shell::shell_name(&request.program).to_ascii_lowercase();
    let get = |want: &str| {
        request
            .env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(want))
            .map(|(_, v)| v.clone())
    };
    assert_eq!(get("USERPROFILE"), Some(home.0.clone().into_os_string()));
    assert_eq!(
        get("POWERSHELL_UPDATECHECK"),
        (name == "pwsh").then(|| OsString::from("Off"))
    );
    // The shell itself prints what its environment is (without the person's profile).
    let mut printing = request.clone();
    printing.args = if name == "cmd" {
        vec!["/d".into(), "/c".into(), "set".into()]
    } else {
        Vec::from(
            [
                "-NoLogo",
                "-NoProfile",
                "-Command",
                "Get-ChildItem env: | ForEach-Object { $_.Name + '=' + $_.Value }",
            ]
            .map(OsString::from),
        )
    };
    let pty = spawn(&printing);
    let mut out = Output::of(&pty);
    assert_eq!(pty.wait(), Some(0));
    let text = visible(out.all());
    let vars: Vec<&str> = text.lines().map(str::trim).collect();
    let home_line = format!("USERPROFILE={}", home.0.display());
    for want in [
        "TERM=xterm-256color",
        "TERM_PROGRAM=DevTab.Dev",
        "COLORTERM=truecolor",
        home_line.as_str(),
    ] {
        assert!(
            vars.iter().any(|v| v.eq_ignore_ascii_case(want)),
            "{want} in {vars:?}"
        );
    }
    for line in &vars {
        let name = line
            .split('=')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        assert!(
            !name.starts_with("DEVTAB_")
                && !name.starts_with("OPENIDEA_")
                && !name.starts_with("CARGO")
                && !shell::FOREIGN_TERMINAL_NAMES.contains(&name.as_str()),
            "{line}"
        );
    }
}

#[cfg(windows)]
#[test]
fn real_busy_windows() {
    let home = Home::new("busy");
    let (terminals, clock) = registry(&home);
    let mut watched = Watched::default();
    let (id, shell, _) = busy_shell(&terminals, &clock, &home, &mut watched);
    // Busy, named after the shell all the same: Windows has nothing in front.
    let line = terminals
        .list()
        .into_iter()
        .find(|l| l.session == id)
        .unwrap();
    let program = shell_without_profile(&home).program;
    assert_eq!(line.title, shell::shell_name(&program));
    assert_eq!(terminals.end(&id), Ok(true));
    clock.advance(KILL_GRACE_MS);
    terminals.wait_state(&id, "ended", |st| matches!(st.life, Life::Exited { .. }));
    wait_until("no shell and no ping left", || watched.all_ended());
    assert!(crate::sys::child_processes(shell).is_empty());
    assert_eq!(terminals.list()[0].state, "exited");
}

#[cfg(windows)]
#[test]
fn real_end_leaves_nothing_windows() {
    let home = Home::new("stop");
    let (terminals, clock) = registry(&home);
    let mut watched = Watched::default();
    for _ in 0..3 {
        busy_shell(&terminals, &clock, &home, &mut watched);
    }
    terminals.stop_all();
    wait_until("no shell and no ping left", || watched.all_ended());
    assert_eq!(terminals.live_count(), 0);
}

/// The variable that makes [`windows_helper_holds_shells_then_exits`] run: the home folder of its shells.
#[cfg(windows)]
const HELPER_HOME: &str = "DEVTAB_TEST_TERMINAL_HELPER_HOME";

/// What comes before the pids the helper says: the test harness may have written the test's name on that line.
#[cfg(windows)]
const HELPER_PIDS: &str = "the helper's pids:";

/// The helper process, ended if a test fails while it runs.
#[cfg(windows)]
struct Helper(std::process::Child);

#[cfg(windows)]
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What `devtabd` ending does to the shells of its pseudo consoles: after a stop (the registry dropped, as the
/// supervisor's end drops it), and when its process ends without one — a process of its own holds the registry,
/// says its shells' and their children's pids, and ends. No shell and no child of one is left either way.
#[cfg(windows)]
#[test]
fn windows_supervisor_exit_ends_shells() {
    use std::io::{BufRead as _, Write as _};
    {
        let home = Home::new("exit-stop");
        let (terminals, clock) = registry(&home);
        let mut watched = Watched::default();
        for _ in 0..2 {
            busy_shell(&terminals, &clock, &home, &mut watched);
        }
        drop(terminals);
        wait_until("no shell and no ping left after the stop", || {
            watched.all_ended()
        });
    }
    let home = Home::new("exit-gone");
    let mut helper = Helper(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "terminal::real_tests::windows_helper_holds_shells_then_exits",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HELPER_HOME, &home.0)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // Read on a thread of its own: the wait for it is guarded against a hang.
    let stdout = helper.0.stdout.take().unwrap();
    let (tx, said) = mpsc::channel();
    std::thread::spawn(move || {
        let found = std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .find_map(|line| {
                line.split_once(HELPER_PIDS)
                    .map(|(_, pids)| pids.to_owned())
            });
        let _ = tx.send(found);
    });
    let said = said
        .recv_timeout(PATIENCE)
        .ok()
        .flatten()
        .expect("the helper says its pids");
    let mut watched = Watched::default();
    let pids: Vec<u32> = said
        .split_whitespace()
        .map(|p| p.parse().unwrap())
        .collect();
    assert!(pids.len() >= 4, "{said}");
    for &pid in &pids {
        watched.add(pid);
    }
    // Watched (so no pid can go to another process meanwhile): now the helper ends, without a stop.
    helper.0.stdin.take().unwrap().write_all(b"\n").unwrap();
    wait_until("the helper ended", || {
        !matches!(helper.0.try_wait(), Ok(None))
    });
    assert!(helper.0.wait().unwrap().success());
    wait_until("no shell and no ping left after the process ended", || {
        watched.all_ended()
    });
}

/// The helper process of [`windows_supervisor_exit_ends_shells`]: two shells running `ping`, their pids said on its
/// output, and once the parent answers, the process ends — no stop, no drop.
#[cfg(windows)]
#[test]
#[ignore = "a process of its own for windows_supervisor_exit_ends_shells, which starts it"]
fn windows_helper_holds_shells_then_exits() {
    use std::io::Write as _;
    let Some(dir) = std::env::var_os(HELPER_HOME) else {
        return;
    };
    // The parent's folder: this process ends without dropping it.
    let home = std::mem::ManuallyDrop::new(Home(PathBuf::from(dir)));
    let (terminals, clock) = registry(&home);
    // Ended only if this process fails: on its way out it drops nothing.
    let mut watched = Watched::default();
    let mut pids = Vec::new();
    for _ in 0..2 {
        let (_, shell, children) = busy_shell(&terminals, &clock, &home, &mut watched);
        pids.push(shell);
        pids.extend(children);
    }
    let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
    println!("{HELPER_PIDS} {}", pids.join(" "));
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_line(&mut String::new());
    std::process::exit(0);
}
