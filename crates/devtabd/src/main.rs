//! `devtabd`: the companion's supervisor. launchd starts it (or `devtab start`); it runs in the foreground.

use std::process::ExitCode;

const HELP: &str = "\
devtabd — the supervisor of the DevTab.Dev companion

Usage: devtabd [--foreground]

Runs in the foreground until `devtab stop`. launchd starts it as the agent dev.devtab.companion; you can also run
it in a terminal to watch it (`--foreground` only says so; it is the default). It reads and writes only its state
folder, ~/Library/Application Support/DevTab.Dev/, and runs the pinned OpenIDEA server inside itself. Its debug log
is logs/devtabd.log there, set by logging.toml (`devtab log`); DEVTAB_LOG in the environment overrides its levels,
as directives like RUST_LOG (DEVTAB_LOG=debug devtabd --foreground).

Options:
  --foreground   Run in the foreground and also print the debug log to stderr
  -h, --help     Print this help
  -V, --version  Print the version
";

fn main() -> ExitCode {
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
