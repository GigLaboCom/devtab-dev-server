//! `devtab-menubar`: see the library's documentation.

#![deny(unsafe_code)]

use std::process::ExitCode;

const USAGE: &str = "\
devtab-menubar: the DevTab.Dev companion's menu bar program.

It is started at login by its launchd agent (`devtab menubar on`, a step of `devtab init`) from inside
DevTab.Dev Companion.app. `devtab menubar off` takes it away.

  --settings   open the Settings window at start (development: to look at it without the menu)";

fn main() -> ExitCode {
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
    // The GPUI implementation, unless the program was built with the alternative alone (D57).
    #[cfg(all(target_os = "macos", feature = "gpui"))]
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
    #[cfg(not(all(target_os = "macos", any(feature = "gpui", feature = "appkit"))))]
    {
        let _ = (layout, settings);
        eprintln!(
            "devtab-menubar: only macOS has a menu bar program yet, built with the feature `gpui` or `appkit`"
        );
        ExitCode::from(1)
    }
}
