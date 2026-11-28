//! `devtab-open`: see the library's documentation.

#![deny(unsafe_code)]

use devtab_open::args::{self, Mode, USAGE};
use devtab_open::send::{self, What};
use std::ffi::OsString;
use std::process::ExitCode;

fn hand_over(what: What<'_>) -> ExitCode {
    let Some(layout) = devtab_open::layout() else {
        eprintln!("devtab-open: HOME is not set to an absolute path");
        return ExitCode::from(send::EXIT_FAILED);
    };
    match send::open(&layout, what, &mut |_| {}) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(send::Failure { exit, message }) => {
            eprintln!("devtab-open: {message}");
            ExitCode::from(exit)
        }
    }
}

fn main() -> ExitCode {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args::parse(&given, args::in_bundle()) {
        Ok(Mode::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Mode::File(path)) => hand_over(What::File(&path)),
        Ok(Mode::Url(link)) => hand_over(What::Link(&link)),
        #[cfg(target_os = "macos")]
        Ok(Mode::AppleEvents) => {
            let entry = std::env::current_exe()
                .ok()
                .and_then(|exe| args::bundle_entry(&exe));
            if let Some(entry) = entry {
                devtab_open::cocoa::run(entry)
            } else {
                eprintln!(
                    "devtab-open: this bundle is neither DevTab.Dev Open.app nor DevTab.Dev Link.app"
                );
                ExitCode::from(2)
            }
        }
        #[cfg(not(target_os = "macos"))]
        Ok(Mode::AppleEvents) => ExitCode::from(2),
        Err(message) => {
            eprintln!("devtab-open: {message}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
