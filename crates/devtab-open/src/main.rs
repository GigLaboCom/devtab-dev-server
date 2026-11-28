//! `devtab-open`: see the library's documentation.

#![deny(unsafe_code)]

use devtab_open::args::{self, Mode, USAGE};
use devtab_open::send;
use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args::parse(&given, args::in_bundle()) {
        Ok(Mode::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Mode::File(path)) => {
            let Some(layout) = devtab_open::layout() else {
                eprintln!("devtab-open: HOME is not set to an absolute path");
                return ExitCode::from(send::EXIT_FAILED);
            };
            match send::open(&layout, &path, &mut |_| {}) {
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
        #[cfg(target_os = "macos")]
        Ok(Mode::AppleEvents) => devtab_open::cocoa::run(),
        #[cfg(not(target_os = "macos"))]
        Ok(Mode::AppleEvents) => ExitCode::from(2),
        Err(message) => {
            eprintln!("devtab-open: {message}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
