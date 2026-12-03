//! `devtabd`: the companion's supervisor. launchd starts it (or `devtab start`); it runs in the foreground.

// The Task Scheduler starts it in the person's session: a program of the console subsystem would get a console window
// of its own, open as long as it runs, and closing that window would end the companion. This one has none; from a
// terminal it borrows the terminal's console, under the Task Scheduler its stderr goes to its log
// (`sys::attach_console`, `sys::stderr_to_log`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

const HELP: &str = "\
devtabd — the supervisor of the DevTab.Dev companion

Usage: devtabd [--foreground]

Runs in the foreground until `devtab stop`. launchd starts it as the agent dev.devtab.companion; you can also run
it in a terminal to watch it (`--foreground` only says so; it is the default). It reads and writes only its state
folder, ~/Library/Application Support/DevTab.Dev/, and runs the pinned OpenIDEA server inside itself. Its debug log
is logs/devtabd.log there, set by logging.toml (`devtab log`); DEVTAB_LOG in the environment overrides its levels,
as directives like RUST_LOG (DEVTAB_LOG=debug devtabd --foreground).

On Windows the Task Scheduler starts it (the task \\DevTab.Dev\\dev.devtab.companion) without a console window, its
state folder being %LOCALAPPDATA%\\DevTab.Dev\\; started so, its stderr goes to logs\\devtabd.stderr.log there. From a
terminal it writes to the terminal, but the shell does not wait for it: `start /wait devtabd --foreground` in cmd,
`Start-Process -Wait -NoNewWindow devtabd --foreground` in PowerShell.

Options:
  --foreground   Run in the foreground and also print the debug log to stderr
  -h, --help     Print this help
  -V, --version  Print the version
";

fn main() -> ExitCode {
    #[cfg(windows)]
    let console = devtabd::sys::attach_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut echo = false;
    for arg in &args {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("devtabd {}", devtab_companion_api::COMPANION_VERSION);
                return ExitCode::SUCCESS;
            }
            "--foreground" => echo = true,
            other => {
                eprintln!("devtabd: unknown argument {other}; see devtabd --help");
                return ExitCode::from(2);
            }
        }
    }
    let Some(layout) = devtab_companion_api::layout::Layout::from_env() else {
        eprintln!("devtabd: HOME is not set to an absolute path");
        return ExitCode::from(2);
    };
    #[cfg(windows)]
    if !console {
        devtabd::sys::stderr_to_log(&layout.stderr_log());
    }
    // A repetition of the Task Scheduler's task after the person's `devtab stop`: nothing to do (Windows only).
    if devtabd::sys::stays_stopped(&layout.stop_marker()) {
        return ExitCode::SUCCESS;
    }
    // A repetition while a supervisor started otherwise runs (from a terminal): nothing to do either, and nothing to
    // say — it comes every minute, and "another devtabd is running" would fill the stderr log.
    #[cfg(windows)]
    if devtabd::sys::started_by_service_manager() && devtabd::dirs::held_by_another(&layout) {
        return ExitCode::SUCCESS;
    }
    // Before the environment: `config.toml` says how the server runs git, which is part of it (D52).
    let startup = devtabd::Startup::read(&layout);
    // Before any thread: the server inside reads this process's environment and passes it on (D51).
    if !devtabd::adopt_server_environment(&layout, startup.server_git.openidea_git()) {
        eprintln!("devtabd: cannot set the server's environment: another thread is running");
        return ExitCode::FAILURE;
    }
    match devtabd::run(&layout, echo, startup) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("devtabd: {e}");
            ExitCode::FAILURE
        }
    }
}
