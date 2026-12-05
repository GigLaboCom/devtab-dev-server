//! The registry and the PTY seam with the system's PTYs (macOS and Linux): only harmless local programs (`sh -c`,
//! `printf`, `stty`, `head`, `sleep`, `env`, `ls`), each shell with a temporary home folder and `/bin/sh` as its
//! shell (bash and zsh for the companion's marks, with start files of the test's own). A wait for a real program
//! polls with a guard against a hang only.

use super::pty::{PortablePtyHost, PtyHost};
use super::*;
use crate::clock::ManualClock;
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;

const PATIENCE: Duration = Duration::from_secs(120);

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
        Self(dir.canonicalize().unwrap())
    }

    fn launch(&self, extra: &[(&str, &str)]) -> Launch {
        let mut vars: Vec<(OsString, OsString)> = vec![
            ("SHELL".into(), "/bin/sh".into()),
            ("HOME".into(), self.0.clone().into_os_string()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ];
        vars.extend(
            extra
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
        );
        Launch { vars }
    }

    fn request(&self, program: &str, args: &[&str], columns: u16, rows: u16) -> PtyRequest {
        PtyRequest {
            program: PathBuf::from(program),
            args: args.iter().map(OsString::from).collect(),
            cwd: self.0.clone(),
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), self.0.clone().into_os_string()),
                ("SHELL".into(), "/bin/sh".into()),
            ],
            columns,
            rows,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ok() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The output of a PTY, read on a thread of its own, until it closes.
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
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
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
    fn until(&mut self, want: &str) -> &str {
        while !self.text.contains(want) {
            let chunk = self
                .chunks
                .recv_timeout(PATIENCE)
                .unwrap_or_else(|_| panic!("{want:?} in {:?}", self.text));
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

#[test]
fn real_output_and_exit() {
    let home = Home::new("exit");
    let pty = spawn(&home.request("/bin/sh", &["-c", "printf hello; exit 4"], 80, 24));
    let mut out = Output::of(&pty);
    assert!(out.all().contains("hello"), "{:?}", out.text);
    assert_eq!(pty.wait(), Some(4));
}

#[test]
fn real_size_reaches_the_program() {
    let home = Home::new("size");
    let pty = spawn(&home.request("/bin/sh", &["-c", "stty size; read x; stty size"], 100, 30));
    let mut out = Output::of(&pty);
    out.until("30 100");
    pty.resize(132, 43).unwrap();
    pty.write(b"\n").unwrap();
    out.until("43 132");
    assert_eq!(pty.wait(), Some(0));
}

#[test]
fn real_credit_stops_the_program() {
    let home = Home::new("credit");
    let (terminals, clock) = registry(&home);
    // The program writes only after the attachment is there: before it, output is read freely.
    let opened = terminals
        .open_request(&home.request(
            "/bin/sh",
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
    let pty = spawn(&home.request("/bin/sh", &["-c", listing], 80, 24));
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
    wait_until("no shell left", || {
        shells.iter().all(|&pid| !crate::sys::group_alive(pid))
    });
    assert_eq!(terminals.live_count(), 0);
}

/// Every file of a folder with its bytes.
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
/// companion changed to get there is given back.
#[test]
fn real_shell_marks_leave_the_person_s_files_alone() {
    // The shell, the person's start files, a line one of them prints, the shell's own history file.
    type Shell<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a str);
    let shells: [Shell<'_>; 2] = [
        (
            "/bin/bash",
            &[
                (
                    ".bash_profile",
                    "printf 'person-%s\\n' profile\nPS1='p$ '\nPROMPT_COMMAND='printf \"person-%s\\n\" pc'\n",
                ),
                (".bashrc", "printf 'person-%s\\n' rc\n"),
            ],
            "person-profile",
            ".bash_history",
        ),
        (
            "/bin/zsh",
            &[
                (".zshenv", "printf 'person-%s\\n' zshenv\n"),
                (".zshrc", "printf 'person-%s\\n' zshrc\nPS1='z%# '\n"),
            ],
            "person-zshrc",
            ".zsh_history",
        ),
    ];
    let mut ran = 0;
    for (program, files, marker, history) in shells {
        if !Path::new(program).exists() {
            continue;
        }
        ran += 1;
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
        let scripts = shell_marks::CompanionScripts::new(state.0.join("shell"));
        assert_eq!(
            shell_marks::ShellMarks::apply(&scripts, &mut request),
            devtab_companion_api::methods::ShellMarksState::On,
            "{program}"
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
        pty.write(b"exit\n").unwrap();
        let text = out.all().to_owned();
        assert_eq!(pty.wait(), Some(0), "{program}: {text:?}");
        let at = |what: &str| {
            text.find(what)
                .unwrap_or_else(|| panic!("{program}: {what} in {text:?}"))
        };
        assert!(at(marker) < at("133;A"), "{program}: {text:?}");
        assert!(at("133;A") < at("133;B"), "{program}: {text:?}");
        assert!(at("133;B") < at("133;C"), "{program}: {text:?}");
        assert!(at("133;C") < at("133;D;3"), "{program}: {text:?}");
        if program.ends_with("bash") {
            // A login bash reads its profile, not .bashrc.
            assert!(!text.contains("person-rc"), "{text:?}");
            // The person's own PROMPT_COMMAND still runs, inside the marks: after A, before B, and after D.
            assert!(
                text[at("133;A")..at("133;B")].contains("person-pc"),
                "{text:?}"
            );
            assert!(text[at("133;D;3")..].contains("person-pc"), "{text:?}");
        }
        // The person's files are as they were; the shell's own history is where it would be without the marks.
        let after: Vec<(PathBuf, Vec<u8>)> = files_of(&home.0)
            .into_iter()
            .filter(|(p, _)| !p.ends_with(history))
            .collect();
        assert_eq!(after, before, "{program}");
        assert!(!home.0.join(".sh_history").exists(), "{program}");
    }
    assert!(
        ran >= 1,
        "bash is there on every unix the companion runs on"
    );
}
