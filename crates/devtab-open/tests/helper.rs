//! The helper from the outside: its command line (hostile arguments and links refused before anything is sent,
//! never started as an application outside its bundle), what it says when the supervisor cannot be reached (launchd
//! asked through a stand-in `launchctl`), and the bundles' `Info.plist` read as data (`plutil`): the document types
//! and their rank, the scheme of links, no window and no Dock icon. The Apple-event mode is never started here.

// Unix only for now: its stand-in supervisor and browser are shell scripts; Windows runs its own tests of the same code paths elsewhere.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "macos")]
const PLIST: &str = include_str!("../../../packaging/app/open/Info.plist.in");
#[cfg(target_os = "macos")]
const LINK_PLIST: &str = include_str!("../../../packaging/app/link/Info.plist.in");

/// A folder under the repository's ignored `.state/test-tmp/`, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.state/test-tmp")
            .join(format!("{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the helper with a temporary HOME (no companion there) and a stand-in `launchctl` that records its
/// arguments and starts nothing.
fn run(dir: &TempDir, args: &[&std::ffi::OsStr]) -> (i32, String, String) {
    let home = dir.0.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let log = dir.0.join("launchctl.log");
    let stand_in = dir.0.join("launchctl");
    std::fs::write(
        &stand_in,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 0\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_devtab-open"))
        .args(args)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("DEVTAB_LAUNCHCTL", &stand_in)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn os(s: &str) -> &std::ffi::OsStr {
    std::ffi::OsStr::new(s)
}

#[test]
fn hostile_arguments_are_refused_before_anything_is_sent() {
    let dir = TempDir::new("open-args");
    let long = format!("/{}", "a".repeat(5000));
    let cases: Vec<(Vec<&std::ffi::OsStr>, &str)> = vec![
        (vec![], "name the file"),
        (vec![os("--file"), os("--"), os("-rf")], "not absolute"),
        (vec![os("--file"), os("--"), os("--help")], "not absolute"),
        (
            vec![os("--file"), os("--"), os("notes/todo.md")],
            "not absolute",
        ),
        (
            vec![os("--file"), os("--"), os("/a/x\n--rm.md")],
            "control character",
        ),
        (
            vec![os("--file"), os("--"), os("/a/b.md"), os("/c.md")],
            "exactly one path",
        ),
        (vec![os("--file"), os("/a/b.md")], "put -- before the path"),
        (
            vec![os("--file"), os("--"), os(&long)],
            "longer than the system allows",
        ),
        (
            vec![os("--file"), os("--"), os("file://server/share/a.md")],
            "another computer",
        ),
        (
            vec![os("--file"), os("--"), os("file:///a/b.md?x=1")],
            "query",
        ),
        (
            vec![
                os("--file"),
                os("--"),
                std::ffi::OsStr::from_bytes(b"/a/caf\xe9.md"),
            ],
            "not UTF-8",
        ),
        (
            vec![os("--url"), os("--"), os("devtab://open")],
            "only devtab://file/<absolute path>",
        ),
        (
            vec![os("--url"), os("--"), os("devtab://file/a/b.md?command=rm")],
            "a link takes only ?line=N",
        ),
        (
            vec![os("--url"), os("--"), os("devtab://file/a/b.md"), os("x")],
            "exactly one link",
        ),
        (
            vec![os("--url"), os("devtab://file/a/b.md")],
            "put -- before the link",
        ),
        (
            vec![os("--url"), os("--"), os("devtab://file/a/../.ssh/id_rsa")],
            "segment",
        ),
        (
            vec![
                os("--url"),
                os("--"),
                os("devtab://file/a/\"$(touch pwned)\".md"),
            ],
            "percent-encode",
        ),
        (vec![os("/a/b.md")], "unknown arguments"),
    ];
    for (args, says) in cases {
        let (code, out, err) = run(&dir, &args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(out.is_empty(), "{args:?}: {out}");
        assert!(
            err.contains(says) && err.contains("usage: devtab-open --file -- <path>"),
            "{args:?}: {err}"
        );
    }
    // Nothing reached for the companion: launchd was never asked, nothing ran.
    assert!(!dir.0.join("launchctl.log").exists());
    assert!(!dir.0.join("home/pwned").exists() && !Path::new("pwned").exists());
    let (code, out, _) = run(&dir, &[os("--help")]);
    assert_eq!(code, 0);
    assert!(out.contains("Exit codes: 0 opened"), "{out}");
}

#[test]
fn a_companion_that_is_not_running_is_asked_to_start_as_the_relay_does_then_named() {
    let dir = TempDir::new("open-down");
    let (code, out, err) = run(&dir, &[os("--file"), os("--"), os("file:///tmp/todo.md")]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        err.contains(
            "the DevTab.Dev companion is not running and could not be started; run `devtab doctor`"
        ),
        "{err}"
    );
    let asked = std::fs::read_to_string(dir.0.join("launchctl.log")).unwrap();
    let start = devtab_companion_api::platform::service_commands(
        devtab_companion_api::platform::ServiceAction::Start,
        "dev.devtab.companion",
        0,
        "",
    );
    // The user id is the home folder's owner: compare what does not depend on it.
    let want = start[0].join(" ");
    let (head, tail) = want.split_once("gui/0/").unwrap_or((want.as_str(), ""));
    assert!(
        asked.starts_with(head) && asked.trim_end().ends_with(tail),
        "{asked}"
    );
}

#[test]
fn a_link_is_handed_over_like_a_file_and_named_when_the_companion_is_down() {
    let dir = TempDir::new("open-link-down");
    let (code, out, err) = run(
        &dir,
        &[
            os("--url"),
            os("--"),
            os("devtab://file/tmp/todo.md?line=3"),
        ],
    );
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        err.contains("the DevTab.Dev companion is not running"),
        "{err}"
    );
    assert!(dir.0.join("launchctl.log").exists());
}

/// The bundle's `Info.plist` as `plutil` reads it.
#[cfg(target_os = "macos")]
fn plist(dir: &TempDir, text: &str) -> serde_json::Value {
    let file = dir.0.join("Info.plist");
    std::fs::write(&file, text.replace("@VERSION@", env!("CARGO_PKG_VERSION"))).unwrap();
    let out = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[cfg(target_os = "macos")]
#[test]
fn the_bundle_of_links_declares_only_the_scheme_and_no_dock_icon() {
    assert!(
        !LINK_PLIST.replace("@VERSION@", "").contains('@'),
        "one placeholder only"
    );
    let dir = TempDir::new("link-plist");
    let p = plist(&dir, LINK_PLIST);
    assert_eq!(p["CFBundleIdentifier"], "dev.devtab.link");
    assert_eq!(p["CFBundleExecutable"], "devtab-open");
    assert_eq!(p["CFBundlePackageType"], "APPL");
    assert_eq!(p["CFBundleShortVersionString"], env!("CARGO_PKG_VERSION"));
    assert_eq!(p["LSUIElement"], true);
    assert!(p.get("LSBackgroundOnly").is_none());
    // The scheme only: no document types, so it is never in Finder's Open With.
    assert!(p.get("CFBundleDocumentTypes").is_none());
    let types = p["CFBundleURLTypes"].as_array().unwrap();
    assert_eq!(types.len(), 1);
    assert_eq!(types[0]["CFBundleURLName"], "dev.devtab.link");
    assert_eq!(types[0]["CFBundleTypeRole"], "Viewer");
    assert_eq!(
        types[0]["CFBundleURLSchemes"],
        serde_json::json!(["devtab"])
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_bundle_declares_text_and_source_files_with_the_rank_alternate_and_no_dock_icon() {
    assert!(
        !PLIST.replace("@VERSION@", "").contains('@'),
        "one placeholder only"
    );
    let dir = TempDir::new("open-plist");
    let p = plist(&dir, PLIST);
    assert_eq!(p["CFBundleIdentifier"], "dev.devtab.open");
    assert_eq!(p["CFBundleExecutable"], "devtab-open");
    assert_eq!(p["CFBundlePackageType"], "APPL");
    assert_eq!(p["CFBundleShortVersionString"], env!("CARGO_PKG_VERSION"));
    assert_eq!(p["LSUIElement"], true);
    assert!(p.get("LSBackgroundOnly").is_none());
    // Documents only: no URL scheme in this bundle (links are a bundle of their own).
    assert!(p.get("CFBundleURLTypes").is_none());
    let types = p["CFBundleDocumentTypes"].as_array().unwrap();
    assert_eq!(types.len(), 1);
    let t = &types[0];
    assert_eq!(t["CFBundleTypeRole"], "Editor");
    assert_eq!(t["LSHandlerRank"], "Alternate");
    let utis: Vec<&str> = t["LSItemContentTypes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap())
        .collect();
    for want in [
        "public.plain-text",
        "public.source-code",
        "public.script",
        "public.json",
        "public.xml",
        "public.yaml",
        "net.daringfireball.markdown",
        "public.comma-separated-values-text",
    ] {
        assert!(utis.contains(&want), "{want}");
    }
    // Never everything: not the broad types that would list it for any file, or for rich text and HTML.
    for broad in [
        "public.data",
        "public.item",
        "public.content",
        "public.text",
    ] {
        assert!(!utis.contains(&broad), "{broad}");
    }
}

/// Linux: the keys of a desktop entry's group `[Desktop Entry]`.
#[cfg(target_os = "linux")]
fn entry(text: &str) -> std::collections::BTreeMap<String, String> {
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("[Desktop Entry]"));
    lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (k, v) = l.split_once('=').unwrap();
            (k.to_owned(), v.to_owned())
        })
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn the_entry_of_links_declares_only_the_scheme_and_shows_in_no_menu() {
    let e = entry(include_str!("../../../packaging/desktop/link.desktop.in"));
    assert_eq!(e["X-DevTab-Id"], "dev.devtab.link");
    assert_eq!(e["Type"], "Application");
    // One URL, one argument, after `--`.
    assert_eq!(e["Exec"], "devtab-open --url -- %u");
    // The scheme only: no file type, so it is never in the file manager's Open With.
    assert_eq!(e["MimeType"], "x-scheme-handler/devtab;");
    assert_eq!(e["NoDisplay"], "true");
    assert_eq!(e["Terminal"], "false");
}

#[cfg(target_os = "linux")]
#[test]
fn the_entry_of_open_with_declares_text_and_source_files_and_no_scheme() {
    let e = entry(include_str!("../../../packaging/desktop/open.desktop.in"));
    assert_eq!(e["X-DevTab-Id"], "dev.devtab.open");
    // One file, one argument, after `--`.
    assert_eq!(e["Exec"], "devtab-open --file -- %f");
    let types: Vec<&str> = e["MimeType"].split(';').filter(|t| !t.is_empty()).collect();
    for t in [
        "text/plain",
        "text/markdown",
        "application/json",
        "text/x-rust",
        "text/x-python",
    ] {
        assert!(types.contains(&t), "{t}");
    }
    // Documents only: no scheme here (links are an entry of their own), and nothing that is not text or source.
    assert!(
        types.iter().all(|t| !t.starts_with("x-scheme-handler/")),
        "{types:?}"
    );
    assert!(
        types
            .iter()
            .all(|t| t.starts_with("text/") || t.starts_with("application/"))
    );
    assert_eq!(e["NoDisplay"], "true");
}
