//! The command line of `devtab-open`: `--file -- <path>`, `--help`, or nothing at all inside the application bundle
//! (Launch Services starts it so). Anything else is wrong usage; nothing after `--` is an option.

use devtab_companion_api::open::path_from_argument;
use std::ffi::OsString;
use std::path::Path;

pub const USAGE: &str = "\
usage: devtab-open --file -- <path>

Hands one file to the DevTab.Dev companion, the way Finder's \"Open With\" does: the companion opens it on the
DevTab.Dev page (editable unless the place forbids it), or starts the browser on the page. <path> is the file's
absolute path or a file:// address; it is taken as it is, never as an option.

Started by the system inside DevTab.Dev Open.app, without arguments, it receives the files Finder hands it.
It shows no window. `devtab integrate on open-with` puts it into Finder's Open With menu.

Exit codes: 0 opened; 1 the companion is not running or did not answer; 2 wrong usage; 3 refused.";

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Open one file named on the command line (already checked: an absolute path, no control characters).
    File(String),
    /// Started by the system inside the bundle: wait for the "open documents" Apple events.
    AppleEvents,
    Help,
}

/// Whether `exe` is the executable of an application bundle: `….app/Contents/MacOS/<name>`.
pub fn is_in_bundle(exe: &Path) -> bool {
    let mut up = exe.ancestors().skip(1);
    let names = (up.next(), up.next(), up.next());
    matches!(names, (Some(macos), Some(contents), Some(app))
        if macos.file_name().is_some_and(|n| n == "MacOS")
            && contents.file_name().is_some_and(|n| n == "Contents")
            && app.extension().is_some_and(|e| e == "app"))
}

/// Whether this process runs from inside an application bundle.
pub fn in_bundle() -> bool {
    std::env::current_exe().is_ok_and(|e| is_in_bundle(&e))
}

/// The mode for the arguments after the program's name. Without arguments outside a bundle it is wrong usage — the
/// Apple-event mode is only for the system's start (a process serial number argument, `-psn_…`, older systems pass,
/// is allowed there).
pub fn parse(args: &[OsString], in_bundle: bool) -> Result<Mode, String> {
    let words: Vec<Option<&str>> = args.iter().map(|a| a.to_str()).collect();
    match words.as_slice() {
        [] if in_bundle => Ok(Mode::AppleEvents),
        [Some(psn)] if in_bundle && psn.starts_with("-psn_") => Ok(Mode::AppleEvents),
        [] => Err("name the file: devtab-open --file -- <path>".into()),
        [Some("--help" | "-h")] => Ok(Mode::Help),
        [Some("--file"), Some("--"), _] => path_from_argument(&args[2])
            .map(Mode::File)
            .map_err(str::to_owned),
        [Some("--file"), Some("--")] => Err("name the file after --".into()),
        [Some("--file"), Some("--"), ..] => Err("exactly one path after --".into()),
        [Some("--file"), ..] => Err("put -- before the path: devtab-open --file -- <path>".into()),
        _ => Err("unknown arguments".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn exactly_one_path_after_the_separator() {
        assert_eq!(
            parse(&os(&["--file", "--", "/a/b.md"]), false),
            Ok(Mode::File("/a/b.md".into()))
        );
        assert_eq!(
            parse(&os(&["--file", "--", "/a/--help"]), false),
            Ok(Mode::File("/a/--help".into()))
        );
        assert_eq!(
            parse(&os(&["--file", "--", "file:///a/My%20b.md"]), false),
            Ok(Mode::File("/a/My b.md".into()))
        );
        for bad in [
            &["--file", "--", "/a", "/b"][..],
            &["--file", "--"],
            &["--file", "/a/b.md"],
            &["--file"],
            &["/a/b.md"],
            &["--url", "--", "devtab://x"],
            &["--file", "--", "-rf"],
            &["--file", "--", "--help"],
            &["--file", "--", "relative.md"],
            &["--file", "--", "/a/x\ny.md"],
            &["-h", "--file"],
        ] {
            assert!(parse(&os(bad), false).is_err(), "{bad:?}");
        }
        let long = format!("/{}", "x".repeat(5000));
        assert!(parse(&os(&["--file", "--", &long]), false).is_err());
        let not_utf8 = vec![
            OsString::from("--file"),
            OsString::from("--"),
            OsString::from_vec(b"/a/caf\xe9.md".to_vec()),
        ];
        assert!(parse(&not_utf8, false).unwrap_err().contains("UTF-8"));
    }

    #[test]
    fn the_apple_event_mode_is_only_for_the_bundle() {
        assert_eq!(parse(&[], true), Ok(Mode::AppleEvents));
        assert_eq!(parse(&os(&["-psn_0_12345"]), true), Ok(Mode::AppleEvents));
        assert!(parse(&[], false).is_err());
        assert!(parse(&os(&["-psn_0_12345"]), false).is_err());
        assert_eq!(parse(&os(&["--help"]), false), Ok(Mode::Help));
        assert!(is_in_bundle(Path::new(
            "/h/Applications/DevTab.Dev/DevTab.Dev Open.app/Contents/MacOS/devtab-open"
        )));
        assert!(!is_in_bundle(Path::new("/repo/target/debug/devtab-open")));
        assert!(!is_in_bundle(Path::new("/x/Contents/MacOS/devtab-open")));
    }
}
