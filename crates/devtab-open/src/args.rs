//! The command line of `devtab-open`: `--file -- <path>`, `--url -- <link>`, `--help`, or nothing at all inside an
//! application bundle (Launch Services starts it so). Anything else is wrong usage; nothing after `--` is an option.

use devtab_companion_api::open::{parse_link, path_from_argument};
use std::ffi::OsString;
use std::path::Path;

pub const USAGE: &str = "\
usage: devtab-open --file -- <path>
       devtab-open --url -- <link>

--file hands one file to the DevTab.Dev companion, the way Finder's \"Open With\" does: the companion opens it on
the DevTab.Dev page (editable unless the place forbids it), or starts the browser on the page. <path> is the file's
absolute path or a file:// address.

--url hands one link of the companion's scheme over, the way the system does when a link is clicked:
devtab://file/<absolute path, percent-encoded>[?line=N[&column=M]]. A link is only a request: the companion opens
a file of an added project or one already open, refuses a secret as if there were no such file, and refuses the rest.

What follows -- is taken as it is, never as an option, and nothing in it is run.

Started by the system inside DevTab.Dev Open.app or DevTab.Dev Link.app, without arguments, it receives the files
Finder hands it, or the links. It shows no window. `devtab integrate on open-with` puts it into Finder's Open With
menu, `devtab integrate on url` lets links in.

Exit codes: 0 opened; 1 the companion is not running or did not answer; 2 wrong usage; 3 refused.";

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Open one file named on the command line (already checked: an absolute path, no control characters).
    File(String),
    /// Hand one link over (already checked: the one form of a link).
    Url(String),
    /// Started by the system inside a bundle: wait for its Apple events.
    AppleEvents,
    Help,
}

/// Which entry a bundle is, by the identifier its `Info.plist` declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleEntry {
    /// `DevTab.Dev Open.app`: files from Finder's Open With.
    OpenWith,
    /// `DevTab.Dev Link.app`: links of the companion's scheme.
    Link,
}

/// The entry of the bundle whose executable is `exe`: the `CFBundleIdentifier` of `Contents/Info.plist` (an XML
/// property list) — `dev.devtab.open` or `dev.devtab.link`; `None` for anything else.
pub fn bundle_entry(exe: &Path) -> Option<BundleEntry> {
    let plist = exe.parent()?.parent()?.join("Info.plist");
    if !std::fs::symlink_metadata(&plist)
        .is_ok_and(|m| m.file_type().is_file() && m.len() < 1 << 20)
    {
        return None;
    }
    let text = std::fs::read_to_string(plist).ok()?;
    let after = text.split("<key>CFBundleIdentifier</key>").nth(1)?;
    let value = after.trim_start().strip_prefix("<string>")?;
    match value.split("</string>").next()?.trim() {
        "dev.devtab.open" => Some(BundleEntry::OpenWith),
        "dev.devtab.link" => Some(BundleEntry::Link),
        _ => None,
    }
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
        [Some("--url"), Some("--"), Some(link)] => parse_link(link)
            .map(|_| Mode::Url((*link).to_owned()))
            .map_err(str::to_owned),
        [Some("--url"), Some("--"), None] => Err(
            "the link is not UTF-8; a link is ASCII, with everything else percent-encoded".into(),
        ),
        [Some("--url"), Some("--")] => Err("name the link after --".into()),
        [Some("--url"), Some("--"), ..] => Err("exactly one link after --".into()),
        [Some("--url"), ..] => Err("put -- before the link: devtab-open --url -- <link>".into()),
        _ => Err("unknown arguments".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::ffi::OsStringExt;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    #[cfg(unix)] // bytes that are not UTF-8 make no Windows file name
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
            &["--url", "--file", "--", "/a/b.md"],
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

    #[test]
    #[cfg(unix)] // bytes that are not UTF-8 make no Windows file name
    fn exactly_one_link_after_the_separator_and_only_the_one_form() {
        assert_eq!(
            parse(&os(&["--url", "--", "devtab://file/a/b.md?line=3"]), false),
            Ok(Mode::Url("devtab://file/a/b.md?line=3".into()))
        );
        for bad in [
            &["--url", "--", "devtab://file/a", "devtab://file/b"][..],
            &["--url", "--"],
            &["--url", "devtab://file/a/b.md"],
            &["--url"],
            &["devtab://file/a/b.md"],
            &["--url", "--", "--help"],
            &["--url", "--", "-rf"],
            &["--url", "--", "/a/b.md"],
            &["--url", "--", "file:///a/b.md"],
            &["--url", "--", "devtab://file/a/b.md?command=x"],
            &["--url", "--", "devtab://file/a/../b.md"],
            &["--url", "--", "devtab://file/a b.md"],
            &["--url", "--", "devtab://file/a/b.md\"; rm -rf ~; \""],
            &["--url", "--", "devtab://file/a/b.md$(touch x)"],
            &["--file", "--", "devtab://file/a/b.md"],
        ] {
            assert!(parse(&os(bad), false).is_err(), "{bad:?}");
        }
        let not_utf8 = vec![
            OsString::from("--url"),
            OsString::from("--"),
            OsString::from_vec(b"devtab://file/caf\xe9.md".to_vec()),
        ];
        assert!(parse(&not_utf8, false).unwrap_err().contains("UTF-8"));
    }

    #[test]
    fn a_bundle_s_entry_is_what_its_identifier_says() {
        let dir = std::env::temp_dir().join(format!("devtab-open-args-{}", std::process::id()));
        for (name, id, entry) in [
            ("Open.app", "dev.devtab.open", Some(BundleEntry::OpenWith)),
            ("Link.app", "dev.devtab.link", Some(BundleEntry::Link)),
            ("Other.app", "com.example.other", None),
        ] {
            let contents = dir.join(name).join("Contents");
            std::fs::create_dir_all(contents.join("MacOS")).unwrap();
            std::fs::write(
                contents.join("Info.plist"),
                format!("<plist><dict>\n\t<key>CFBundleIdentifier</key>\n\t<string>{id}</string>\n</dict></plist>"),
            )
            .unwrap();
            assert_eq!(
                bundle_entry(&contents.join("MacOS/devtab-open")),
                entry,
                "{name}"
            );
        }
        assert_eq!(
            bundle_entry(Path::new("/nonexistent/x.app/Contents/MacOS/devtab-open")),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
