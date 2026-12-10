//! `devtab-menubar`: see the library's documentation.

#![deny(unsafe_code)]
// On Windows a program of the console subsystem gets a console window of its own when the Task Scheduler starts it,
// open as long as the program runs: this one has none, and borrows its terminal's when started from one
// (`win32::stderr_to_console_or`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

/// How long `--quit` waits for the program it asked to quit (Windows): it quits at its next look, every half second.
#[cfg(windows)]
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// What `--help` prints: how the program is started on this system.
fn usage() -> String {
    let started = if cfg!(target_os = "macos") {
        "its launchd agent (`devtab menubar on`, a step of `devtab init`) from inside DevTab.Dev Companion.app"
    } else if cfg!(windows) {
        "its value dev.devtab.menubar of HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run (`devtab menubar on`, \
         a step of `devtab init`)"
    } else {
        "its autostart entry ~/.config/autostart/dev.devtab.menubar.desktop, once the desktop is up (`devtab menubar \
         on`, a step of `devtab init`)"
    };
    let windows = if cfg!(windows) {
        "
  --from-task  the same as --autostart without \"started at login\" in the log (`devtab start`, `devtab menubar on`, \
the Task Scheduler's task of an earlier install): it ends at once \
while its Quit holds (until the next sign-in, `devtab menubar on` or `devtab start`), or while another one runs
  --quit       ask the running one to quit, as its Quit does but without stopping the companion (`devtab menubar \
off`), and wait for it up to 5 seconds: exit code 0 it quit, 1 none was running, 3 it still runs"
    } else {
        ""
    };
    format!(
        "\
devtab-menubar: the DevTab.Dev companion's menu bar program (its tray icon on Linux and Windows).

It is started at login by {started}. `devtab menubar off` takes it away.

  --settings   open the Settings window at start (development: to look at it without the menu)
  --autostart  how the system starts it at login (Settings' \"Start at login\", `devtab menubar autostart`): \
it opens no window{windows}"
    )
}

/// Start at login, checked against the system at every start (an entry for a moved program is written again), said
/// in the program's log.
fn note_autostart(layout: &devtab_companion_api::layout::Layout, autostart: bool) {
    if let Ok(me) = std::env::current_exe() {
        let me = devtab_companion_api::platform::canonicalize(&me).unwrap_or(me);
        let started = if autostart { "started at login; " } else { "" };
        eprintln!(
            "devtab-menubar: {started}{}",
            devtab_companion_api::autostart::os::check_at_start(layout, &me)
        );
    }
}

/// Windows: the terminal's console when started from one by hand, else stderr into the program's log (not for
/// `--quit`, which asks another program and writes nothing). A start by `devtab` (`--from-task`) or at sign-in
/// (`--autostart`) never joins a console: Windows ends every process of a console when its window closes, and
/// `devtab init` or `devtab menubar on` usually still runs in it when the program starts.
#[cfg(windows)]
fn stderr_place(layout: Option<&devtab_companion_api::layout::Layout>) {
    let args: Vec<_> = std::env::args_os().collect();
    let quit = args.iter().any(|a| a == "--quit");
    let attach = !args
        .iter()
        .any(|a| a == "--from-task" || a == devtab_companion_api::autostart::AUTOSTART_ARG);
    devtab_menubar::win32::stderr_to_console_or(
        attach,
        layout
            .filter(|_| !quit)
            .map(devtab_companion_api::layout::Layout::menu_bar_stderr_log)
            .as_deref(),
    );
}

fn main() -> ExitCode {
    let layout = devtab_menubar::layout();
    #[cfg(windows)]
    stderr_place(layout.as_ref());
    let (mut settings, mut autostart) = (false, false);
    #[cfg(windows)]
    let (mut from_task, mut quit) = (false, false);
    // Older systems pass a process serial number (`-psn_…`) to a program Launch Services starts.
    for arg in std::env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with("-psn_"))
    {
        if arg == "--settings" {
            settings = true;
            continue;
        }
        if arg == devtab_companion_api::autostart::AUTOSTART_ARG {
            autostart = true;
            continue;
        }
        #[cfg(windows)]
        if arg == "--from-task" {
            from_task = true;
            continue;
        }
        #[cfg(windows)]
        if arg == "--quit" {
            quit = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            println!("{}", usage());
            return ExitCode::SUCCESS;
        }
        eprintln!("{}", usage());
        return ExitCode::from(2);
    }
    #[cfg(windows)]
    if quit {
        use devtab_menubar::win32::{Asked, ask_to_quit};
        return match ask_to_quit(QUIT_WAIT) {
            Asked::Quit => ExitCode::SUCCESS,
            Asked::NoneRunning => ExitCode::from(1),
            Asked::StillRunning => ExitCode::from(3),
        };
    }
    let Some(layout) = layout else {
        eprintln!("devtab-menubar: HOME is not set to an absolute path");
        return ExitCode::from(1);
    };
    // Windows: before anything is drawn, whether this start goes on (`startup`); the lock is held until the end.
    #[cfg(windows)]
    let _running = {
        use devtab_menubar::startup::{Start, start};
        let from_task = from_task || autostart;
        match start(&layout, from_task) {
            Start::Run(lock) => lock,
            Start::StaysQuit => return ExitCode::SUCCESS,
            Start::Running => {
                if !from_task {
                    devtab_menubar::say!(
                        "devtab-menubar: it runs already (its icon is in the notification area)"
                    );
                }
                return ExitCode::SUCCESS;
            }
        }
    };
    note_autostart(&layout, autostart);
    // The GPUI implementation, unless the program was built with the macOS alternative alone (D57).
    #[cfg(feature = "gpui")]
    {
        devtab_menubar::app::run(layout, settings)
    }
    #[cfg(all(target_os = "macos", feature = "appkit", not(feature = "gpui")))]
    {
        if settings {
            eprintln!(
                "devtab-menubar: this build (the alternative, `appkit`) has no Settings window"
            );
        }
        devtab_menubar::cocoa::run(layout)
    }
    #[cfg(not(any(feature = "gpui", all(target_os = "macos", feature = "appkit"))))]
    {
        let _ = (layout, settings);
        eprintln!(
            "devtab-menubar: this build has nothing to run: build it with the feature `gpui` (the default), or on \
             macOS `appkit`"
        );
        ExitCode::from(1)
    }
}
