//! The person's classes in the registry (`HKEY_CURRENT_USER\Software\Classes`, never `HKEY_LOCAL_MACHINE`, never
//! a default: `UserChoice` is the person's own): what `devtab integrate on` writes for "Open With" and for links,
//! and what `off` removes — exactly that.
//!
//! - "Open With": the companion's `ProgID` `DevTab.Dev.Open` (`shell\open\command` = `"…\devtab-open.exe" --file --
//!   "%1"`), the application's own entry `Applications\devtab-open.exe` (its name, the types it opens), and, for
//!   each type the item lists, a value `DevTab.Dev.Open` under `.<type>\OpenWithProgids`;
//! - links: the scheme's key `devtab` (`URL Protocol`, `shell\open\command` = `"…\devtab-open.exe" --url -- "%1"`).
//!
//! The keys a registration had to create (a type nobody had registered yet, `Applications` when no program had an
//! entry there) are written to the item's `devtab-registry.txt`, added to what it held (a registration again — the
//! helper copied again, `on` again — finds those keys there and creates none, and the item copied again keeps the
//! note); `off` removes the companion's own trees and values, then each of those keys left empty — never a key it did
//! not create, never one that holds anything.
//! Then `SHChangeNotify(SHCNE_ASSOCCHANGED)` tells Explorer. Only a release build uses it; no test, and no
//! development pass, writes the real registry.

use super::integration::{
    DESCRIPTION, LINK_ID, OPEN_WITH_ID, REGISTRY_NOTE, described, helper_in, item_id,
};
use super::wide;
use devtab_companion_api::platform::canonicalize;
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_CREATED_NEW_KEY,
    REG_NONE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW,
    RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
    RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

/// The registrar of the person's classes.
pub struct Classes;

const CLASSES: &str = r"Software\Classes";
/// The companion's `ProgID` for "Open With".
pub const PROG_ID: &str = "DevTab.Dev.Open";
/// The folder of the applications' own entries, and the companion's.
const APPLICATIONS: &str = "Applications";
const APPLICATION: &str = r"Applications\devtab-open.exe";
/// The keys a registration created, inside the item.
const CREATED: &str = REGISTRY_NOTE;
/// The name shown for the companion's entries.
const SHOWN: &str = "DevTab.Dev";

/// An open key, closed when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a key this module opened or created, closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(rc: u32) -> io::Result<()> {
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            i32::try_from(rc).unwrap_or(i32::MAX),
        ))
    }
}

/// Opens or creates `path` under the person's hive; whether it was created.
fn create(path: &str) -> io::Result<(Key, bool)> {
    let name = wide(OsStr::new(path));
    let mut key: HKEY = std::ptr::null_mut();
    let mut disposition = 0u32;
    // SAFETY: `name` is NUL-terminated; `key` and `disposition` are writable.
    check(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            name.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            std::ptr::null(),
            &raw mut key,
            &raw mut disposition,
        )
    })?;
    Ok((Key(key), disposition == REG_CREATED_NEW_KEY))
}

fn open(root: HKEY, path: &str) -> Option<Key> {
    let name = wide(OsStr::new(path));
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; `key` is writable.
    (unsafe { RegOpenKeyExW(root, name.as_ptr(), 0, KEY_READ, &raw mut key) } == ERROR_SUCCESS)
        .then_some(Key(key))
}

/// Sets a string value (`None`: the key's default value).
fn set_string(key: &Key, name: Option<&str>, value: &str) -> io::Result<()> {
    let name = name.map(|n| wide(OsStr::new(n)));
    let data = wide(OsStr::new(value));
    let bytes = u32::try_from(data.len() * 2).map_err(|_| io::Error::other("value too long"))?;
    // SAFETY: an open key; `name` (or null) is NUL-terminated; `data` is readable for `bytes` bytes.
    check(unsafe {
        RegSetValueExW(
            key.0,
            name.as_ref().map_or(std::ptr::null(), Vec::as_ptr),
            0,
            REG_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    })
}

/// Sets an empty value of no type (how `OpenWithProgids` lists a `ProgID`).
fn set_none(key: &Key, name: &str) -> io::Result<()> {
    let name = wide(OsStr::new(name));
    // SAFETY: an open key; `name` is NUL-terminated; no data.
    check(unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_NONE, std::ptr::null(), 0) })
}

/// The default value of `path` as text, when it is a string.
fn default_of(root: HKEY, path: &str) -> Option<String> {
    let key = open(root, path)?;
    let mut buf = vec![0u16; 4096];
    let mut bytes = u32::try_from(buf.len() * 2).ok()?;
    let mut kind = 0u32;
    // SAFETY: an open key; `buf` is writable for `bytes` bytes; the call writes the size back.
    let rc = unsafe {
        RegQueryValueExW(
            key.0,
            std::ptr::null(),
            std::ptr::null(),
            &raw mut kind,
            buf.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    if rc != ERROR_SUCCESS || kind != REG_SZ {
        return None;
    }
    buf.truncate((bytes as usize / 2).min(buf.len()));
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Some(String::from_utf16_lossy(&buf))
}

/// Whether the key `path` has neither subkeys nor values.
fn is_empty(path: &str) -> bool {
    let Some(key) = open(HKEY_CURRENT_USER, path) else {
        return false;
    };
    let (mut subkeys, mut values) = (0u32, 0u32);
    // SAFETY: an open key; only the two counts are asked for.
    let rc = unsafe {
        RegQueryInfoKeyW(
            key.0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            &raw mut subkeys,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut values,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    rc == ERROR_SUCCESS && subkeys == 0 && values == 0
}

fn delete_tree(path: &str) -> io::Result<()> {
    let name = wide(OsStr::new(path));
    // SAFETY: `name` is NUL-terminated.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, name.as_ptr()) } {
        2 => Ok(()), // ERROR_FILE_NOT_FOUND: nothing there.
        rc => check(rc),
    }
}

fn delete_key(path: &str) {
    let name = wide(OsStr::new(path));
    // SAFETY: `name` is NUL-terminated; fails (and does nothing) when the key has subkeys.
    unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, name.as_ptr()) };
}

fn delete_value(path: &str, value: &str) {
    if let Some(key) = open_writable(path) {
        let name = wide(OsStr::new(value));
        // SAFETY: an open key; `name` is NUL-terminated.
        unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    }
}

fn open_writable(path: &str) -> Option<Key> {
    let name = wide(OsStr::new(path));
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; `key` is writable.
    (unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            name.as_ptr(),
            0,
            KEY_READ | KEY_WRITE,
            &raw mut key,
        )
    } == ERROR_SUCCESS)
        .then_some(Key(key))
}

/// Tells Explorer that associations changed.
fn tell_explorer() {
    // SAFETY: an event without items.
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED.cast_signed(),
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    };
}

/// The types an item lists: extensions with their dot, letters, digits, `_`, `+`, `-` only.
fn types_of(item: &Path) -> io::Result<Vec<String>> {
    let types: Vec<String> = described(item, "types")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let valid = |t: &String| {
        t.len() > 1
            && t.len() <= 32
            && t.starts_with('.')
            && t[1..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
    };
    if types.iter().all(valid) {
        Ok(types)
    } else {
        Err(io::Error::other(format!(
            "{DESCRIPTION} lists a type that is not an extension"
        )))
    }
}

/// `"…\devtab-open.exe" <flag> -- "%1"`: the helper takes exactly one argument after `--`.
fn command_line(exe: &Path, flag: &str) -> io::Result<String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| io::Error::other("the helper's path is not text"))?;
    if exe.contains('"') {
        return Err(io::Error::other("the helper's path holds a quote"));
    }
    Ok(format!("\"{exe}\" {flag} -- \"%1\""))
}

/// The program a command line of the registry starts: its first argument, in quotes or up to the first space.
fn program_of(command: &str) -> Option<&str> {
    let command = command.trim_start();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => command.split([' ', '\t']).next()?,
    };
    (!program.is_empty()).then_some(program)
}

/// Whether the program path `program` names the file `exe`, as Windows compares paths: without regard to case, `/`
/// as `\`; when the text differs and both exist, by their canonical form (`..`, a short 8.3 name).
fn same_program(program: &str, exe: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    if plain(Path::new(program)) == plain(exe) {
        return true;
    }
    match (canonicalize(program), canonicalize(exe)) {
        (Ok(a), Ok(b)) => plain(&a) == plain(&b),
        _ => false,
    }
}

/// Whether a command line of the registry starts the helper `exe`.
fn names(command: Option<&str>, exe: &Path) -> bool {
    command
        .and_then(program_of)
        .is_some_and(|program| same_program(program, exe))
}

fn scheme_key() -> String {
    format!(r"{CLASSES}\{}", devtab_companion_api::open::LINK_SCHEME)
}

/// The note of created keys after a registration: those it held, then those this one created that it did not hold, in
/// the order they were created (`off` removes them in the reverse order, a key before the one it is in).
fn noted(before: &str, created: &[String]) -> String {
    let mut all: Vec<&str> = before.lines().filter(|l| !l.is_empty()).collect();
    for path in created {
        if !all.contains(&path.as_str()) {
            all.push(path);
        }
    }
    all.join("\n")
}

impl crate::sys::Registrar for Classes {
    fn register(&self, item: &Path) -> io::Result<()> {
        let exe = helper_in(item);
        if !exe.is_absolute() || !std::fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file()) {
            return Err(io::Error::other("the item holds no helper"));
        }
        let mut created: Vec<String> = Vec::new();
        let mut make = |path: String| -> io::Result<Key> {
            let (key, new) = create(&path)?;
            if new {
                created.push(path);
            }
            Ok(key)
        };
        match item_id(item).as_deref() {
            Some(LINK_ID) => {
                let base = scheme_key();
                let key = make(base.clone())?;
                set_string(&key, None, &format!("URL:{SHOWN} link"))?;
                set_string(&key, Some("URL Protocol"), "")?;
                set_string(
                    &make(format!(r"{base}\DefaultIcon"))?,
                    None,
                    &format!("\"{}\",0", exe.display()),
                )?;
                make(format!(r"{base}\shell"))?;
                make(format!(r"{base}\shell\open"))?;
                set_string(
                    &make(format!(r"{base}\shell\open\command"))?,
                    None,
                    &command_line(&exe, "--url")?,
                )?;
            }
            Some(OPEN_WITH_ID) => {
                let types = types_of(item)?;
                let command = command_line(&exe, "--file")?;
                let prog = format!(r"{CLASSES}\{PROG_ID}");
                set_string(&make(prog.clone())?, None, SHOWN)?;
                set_string(
                    &make(format!(r"{prog}\DefaultIcon"))?,
                    None,
                    &format!("\"{}\",0", exe.display()),
                )?;
                make(format!(r"{prog}\shell"))?;
                make(format!(r"{prog}\shell\open"))?;
                set_string(
                    &make(format!(r"{prog}\shell\open\command"))?,
                    None,
                    &command,
                )?;
                let app = format!(r"{CLASSES}\{APPLICATION}");
                // Made on the way when no program had an entry there yet: then `off` removes it once empty.
                make(format!(r"{CLASSES}\{APPLICATIONS}"))?;
                set_string(&make(app.clone())?, Some("FriendlyAppName"), SHOWN)?;
                make(format!(r"{app}\shell"))?;
                make(format!(r"{app}\shell\open"))?;
                set_string(&make(format!(r"{app}\shell\open\command"))?, None, &command)?;
                let supported = make(format!(r"{app}\SupportedTypes"))?;
                for t in &types {
                    set_string(&supported, Some(t), "")?;
                    make(format!(r"{CLASSES}\{t}"))?;
                    set_none(&make(format!(r"{CLASSES}\{t}\OpenWithProgids"))?, PROG_ID)?;
                }
            }
            _ => return Err(io::Error::other("the item is not one of the companion's")),
        }
        let note = item.join(CREATED);
        let before = std::fs::read_to_string(&note).unwrap_or_default();
        std::fs::write(&note, noted(&before, &created))?;
        tell_explorer();
        Ok(())
    }

    fn unregister(&self, item: &Path) -> io::Result<()> {
        let exe = helper_in(item);
        match item_id(item).as_deref() {
            Some(LINK_ID) => {
                let base = scheme_key();
                if names(
                    default_of(HKEY_CURRENT_USER, &format!(r"{base}\shell\open\command"))
                        .as_deref(),
                    &exe,
                ) {
                    delete_tree(&base)?;
                }
            }
            Some(OPEN_WITH_ID) => {
                let prog = format!(r"{CLASSES}\{PROG_ID}");
                if names(
                    default_of(HKEY_CURRENT_USER, &format!(r"{prog}\shell\open\command"))
                        .as_deref(),
                    &exe,
                ) {
                    delete_tree(&prog)?;
                }
                let app = format!(r"{CLASSES}\{APPLICATION}");
                if names(
                    default_of(HKEY_CURRENT_USER, &format!(r"{app}\shell\open\command")).as_deref(),
                    &exe,
                ) {
                    delete_tree(&app)?;
                }
                for t in types_of(item)? {
                    delete_value(&format!(r"{CLASSES}\{t}\OpenWithProgids"), PROG_ID);
                }
            }
            _ => return Err(io::Error::other("the item is not one of the companion's")),
        }
        let created = std::fs::read_to_string(item.join(CREATED)).unwrap_or_default();
        for path in created.lines().rev().filter(|l| l.starts_with(CLASSES)) {
            if is_empty(path) {
                delete_key(path);
            }
        }
        let _ = std::fs::remove_file(item.join(CREATED));
        tell_explorer();
        Ok(())
    }

    fn known(&self, item: &Path) -> Option<bool> {
        let exe = helper_in(item);
        let command = match item_id(item).as_deref()? {
            LINK_ID => format!(r"{}\shell\open\command", scheme_key()),
            OPEN_WITH_ID => format!(r"{CLASSES}\{PROG_ID}\shell\open\command"),
            _ => return None,
        };
        Some(names(
            default_of(HKEY_CURRENT_USER, &command).as_deref(),
            &exe,
        ))
    }

    /// A handler is a command line: the companion's own when it starts the helper of `item` (the item `devtab
    /// integrate on url` placed), whatever the case of its path or its separators.
    fn is_own_handler(&self, handler: &str, item: &Path, _id: &str) -> bool {
        names(Some(handler), &helper_in(item))
    }

    /// The command lines that claim the scheme, the person's and the machine's (Windows keeps one each).
    fn scheme_handlers(&self, scheme: &str) -> Option<Vec<String>> {
        if !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        {
            return None;
        }
        let path = format!(r"{CLASSES}\{scheme}\shell\open\command");
        Some(
            [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
                .into_iter()
                .filter_map(|root| default_of(root, &path))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_lines_take_exactly_one_argument_after_the_double_dash() {
        let exe = Path::new(
            r"C:\h\a b\AppData\Local\Programs\DevTab.Dev\DevTab.Dev Open\devtab-open.exe",
        );
        let line = command_line(exe, "--file").unwrap();
        assert_eq!(
            line,
            r#""C:\h\a b\AppData\Local\Programs\DevTab.Dev\DevTab.Dev Open\devtab-open.exe" --file -- "%1""#
        );
        assert!(names(Some(&line.to_uppercase()), exe));
        assert!(!names(
            Some(r#""C:\other\devtab-open.exe" --file -- "%1""#),
            exe
        ));
        assert!(command_line(Path::new(r#"C:\a"b\devtab-open.exe"#), "--url").is_err());
    }

    #[test]
    fn a_registration_again_keeps_the_keys_the_first_one_created_in_its_note() {
        let first = [r"Software\Classes\Applications", r"Software\Classes\.a"].map(String::from);
        let note = noted("", &first);
        assert_eq!(
            note,
            "Software\\Classes\\Applications\nSoftware\\Classes\\.a"
        );
        // Again: the keys are there, none created; a type added since: its keys after the others.
        assert_eq!(noted(&note, &[]), note);
        let more = [
            r"Software\Classes\.b",
            r"Software\Classes\.b\OpenWithProgids",
        ]
        .map(String::from);
        assert_eq!(
            noted(&note, &more).lines().collect::<Vec<_>>(),
            [
                r"Software\Classes\Applications",
                r"Software\Classes\.a",
                r"Software\Classes\.b",
                r"Software\Classes\.b\OpenWithProgids"
            ]
        );
        assert_eq!(noted(&note, &first), note);
    }

    #[test]
    fn the_companion_s_own_link_registration_is_known_by_the_helper_its_command_starts() {
        use crate::sys::Registrar as _;
        let item = Path::new(r"C:\Users\a b\AppData\Local\Programs\DevTab.Dev\DevTab.Dev Link");
        let ours = command_line(&helper_in(item), "--url").unwrap();
        let classes = Classes;
        assert!(classes.is_own_handler(&ours, item, LINK_ID));
        // Windows compares paths without regard to case and takes `/` for `\`.
        assert!(classes.is_own_handler(&ours.to_uppercase(), item, LINK_ID));
        assert!(classes.is_own_handler(
            r#""C:/Users/a b/AppData/Local/Programs/DevTab.Dev/DevTab.Dev Link/devtab-open.exe" "%1""#,
            item,
            LINK_ID
        ));
        // Another program, another copy of the helper, a longer name, the bundle identifier of macOS: not ours.
        for other in [
            r#""C:\Program Files\Other\other.exe" "%1""#,
            r#""C:\Users\a b\Downloads\DevTab.Dev Link\devtab-open.exe" --url -- "%1""#,
            r#""C:\Users\a b\AppData\Local\Programs\DevTab.Dev\DevTab.Dev Link\devtab-open.exe.old" "%1""#,
            "dev.devtab.link",
            r#""C:\Users\a b\AppData\Local\Programs\DevTab.Dev\DevTab.Dev Link\devtab-open.exe"#,
            "",
        ] {
            assert!(!classes.is_own_handler(other, item, LINK_ID), "{other}");
        }
        // Without quotes: the first argument, up to a space.
        assert_eq!(program_of(r"C:\bin\open.exe %1"), Some(r"C:\bin\open.exe"));
        assert_eq!(
            program_of(r#"  "C:\a b\o.exe" "%1""#),
            Some(r"C:\a b\o.exe")
        );
        assert_eq!(program_of(r#""" "%1""#), None);
    }

    #[test]
    fn a_path_that_differs_in_text_names_the_helper_when_both_are_the_same_file() {
        let dir = std::env::temp_dir().join(format!("devtab-registry-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("item")).unwrap();
        let exe = dir.join("item").join("devtab-open.exe");
        std::fs::write(&exe, "").unwrap();
        let roundabout = dir
            .join("item")
            .join("..")
            .join("item")
            .join("devtab-open.exe");
        assert!(names(
            Some(&format!("\"{}\" --url -- \"%1\"", roundabout.display())),
            &exe
        ));
        // A file that is not there is never the helper.
        let missing = dir
            .join("other")
            .join("..")
            .join("item")
            .join("missing.exe");
        assert!(!names(Some(&format!("\"{}\"", missing.display())), &exe));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The person's classes, exported by the system's `reg.exe` (the whole branch, as text).
    fn exported() -> Vec<u8> {
        let file = std::env::temp_dir().join(format!("devtab-classes-{}.reg", std::process::id()));
        let status = std::process::Command::new("reg.exe")
            .args(["export", r"HKCU\Software\Classes"])
            .arg(&file)
            .arg("/y")
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        bytes
    }

    /// A probe, run by hand on a machine whose registry may be written (`cargo test -p devtabd --lib -- --ignored
    /// registry`): registers both items for real, checks what Explorer would read, unregisters them and compares
    /// the whole of `HKCU\Software\Classes` with what it was before.
    #[test]
    #[ignore = "writes the person's registry: a probe, run by hand"]
    fn on_then_off_leaves_the_person_s_classes_as_they_were() {
        use crate::sys::Registrar as _;
        let dir =
            std::env::temp_dir().join(format!("devtab-registry-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let open = dir.join(super::super::integration::OPEN_WITH_ITEM);
        let link = dir.join(super::super::integration::LINK_ITEM);
        for (item, description) in [
            (
                &open,
                "id=dev.devtab.open\ntypes=.devtabprobea .devtabprobeb\n",
            ),
            (&link, "id=dev.devtab.link\nscheme=devtab\n"),
        ] {
            std::fs::create_dir_all(item).unwrap();
            std::fs::write(item.join(DESCRIPTION), description).unwrap();
            std::fs::copy(std::env::current_exe().unwrap(), helper_in(item)).unwrap();
        }
        let before = exported();
        let classes = Classes;
        assert_eq!(classes.known(&open), Some(false));
        classes.register(&open).unwrap();
        classes.register(&link).unwrap();
        assert_eq!(classes.known(&open), Some(true));
        assert_eq!(classes.known(&link), Some(true));
        let command = default_of(
            HKEY_CURRENT_USER,
            &format!(r"{CLASSES}\{PROG_ID}\shell\open\command"),
        )
        .unwrap();
        assert!(
            command.ends_with(r#"devtab-open.exe" --file -- "%1""#),
            "{command}"
        );
        assert!(open_writable(&format!(r"{CLASSES}\.devtabprobea\OpenWithProgids")).is_some());
        let handlers = classes.scheme_handlers("devtab").unwrap();
        assert!(
            handlers.iter().any(|h| h.contains("--url -- \"%1\"")),
            "{handlers:?}"
        );
        classes.unregister(&open).unwrap();
        classes.unregister(&link).unwrap();
        assert_eq!(classes.known(&open), Some(false));
        assert!(exported() == before, "HKCU\\Software\\Classes changed");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
