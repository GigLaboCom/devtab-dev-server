//! `devtab-menubar`: see the library's documentation.

#![deny(unsafe_code)]

use std::process::ExitCode;

const USAGE: &str = "\
devtab-menubar: the DevTab.Dev companion's menu bar program.

It is started at login by its launchd agent (`devtab menubar on`, a step of `devtab init`) from inside
DevTab.Dev Companion.app, and takes no arguments. `devtab menubar off` takes it away.";

fn main() -> ExitCode {
    let mut given = std::env::args_os().skip(1);
    // Older systems pass a process serial number (`-psn_…`) to a program Launch Services starts.
    if let Some(arg) = given.find(|a| !a.to_string_lossy().starts_with("-psn_")) {
        let help = arg == "-h" || arg == "--help";
        if help {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let Some(layout) = devtab_menubar::layout() else {
        eprintln!("devtab-menubar: HOME is not set to an absolute path");
        return ExitCode::from(1);
    };
    #[cfg(target_os = "macos")]
    {
        devtab_menubar::cocoa::run(layout)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = layout;
        eprintln!("devtab-menubar: only macOS has a menu bar program yet");
        ExitCode::from(1)
    }
}
