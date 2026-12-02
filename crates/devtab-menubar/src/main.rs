//! `devtab-menubar`: see the library's documentation.

#![deny(unsafe_code)]
// On Windows a program of the console subsystem gets a console window of its own when the Task Scheduler starts it,
// open as long as the program runs: this one has none, and borrows its terminal's when started from one
// (`win32::stderr_to_console_or`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

/// What `--help` prints: how the program is started on this system.
fn usage() -> String {
    let started = if cfg!(target_os = "macos") {
        "its launchd agent (`devtab menubar on`, a step of `devtab init`) from inside DevTab.Dev Companion.app"
    } else if cfg!(windows) {
        "its task of the Task Scheduler, \\DevTab.Dev\\dev.devtab.menubar (`devtab menubar on`, a step of `devtab init`)"
    } else {
        "its systemd user unit dev.devtab.menubar.service, with the graphical session (`devtab menubar on`, a step \
         of `devtab init`)"
    };
    format!(
        "\
devtab-menubar: the DevTab.Dev companion's menu bar program (its tray icon on Linux and Windows).

It is started at login by {started}. `devtab menubar off` takes it away.

  --settings   open the Settings window at start (development: to look at it without the menu)"
    )
}

fn main() -> ExitCode {
    let layout = devtab_menubar::layout();
    // Windows: the terminal's console when started from one, else stderr into the program's log.
    #[cfg(windows)]
    devtab_menubar::win32::stderr_to_console_or(
        layout
            .as_ref()
            .map(devtab_companion_api::layout::Layout::menu_bar_stderr_log)
            .as_deref(),
    );
    let mut settings = false;
    // Older systems pass a process serial number (`-psn_…`) to a program Launch Services starts.
    for arg in std::env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with("-psn_"))
    {
        if arg == "--settings" {
            settings = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            println!("{}", usage());
            return ExitCode::SUCCESS;
        }
        eprintln!("{}", usage());
        return ExitCode::from(2);
    }
    let Some(layout) = layout else {
        eprintln!("devtab-menubar: HOME is not set to an absolute path");
        return ExitCode::from(1);
    };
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
