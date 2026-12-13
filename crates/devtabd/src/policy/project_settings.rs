//! The project's settings layer, checked before every `open_project` (§7.4, S8). In restricted mode the server
//! still reads `<root>/.openidea/settings.toml` when it opens a project, and takes from it how long and how much
//! local history it keeps, what it leaves out, extra content roots — and, the `EditorConfig` probe showed, whether it
//! applies `.editorconfig`, the line ends and encodings of new files. The page may write that file in a writable
//! project, so a project whose layer changes any of these is not opened (and not reopened) until the person removes
//! the keys; the reason is in `companion.state.problems` and `devtab doctor`. `.openidea/workspace.json` (a
//! workspace with other roots) is refused the same way.
//!
//! The line ends of new files are the exception (D60): a project's own `editor.codeStyle.lineSeparator` is stronger
//! than the companion's `[server] line_separator`, as a project's settings are in an editor, so the layer may name
//! any of the companion's values (`lf`, `crlf`, `system` — the server takes `system` as CRLF on Windows only, as the
//! companion does). It touches only files the server creates or finds empty, never the line ends of a file with
//! text. Any other value (`cr`, a typo the server would read as `system`) is refused.

use crate::snapshots::retention::Keep;
use std::path::Path;
use toml::Value;

/// The largest settings layer the companion reads; a larger one is refused unread.
const MAX_LAYER_BYTES: u64 = 1024 * 1024;

/// A watched key and the value the server uses by default (`None`: any value counts as a change).
struct Watched {
    path: &'static [&'static str],
    default: Option<fn(&Value) -> bool>,
}

/// The keys of the layer that change what the server keeps or how it writes files.
const WATCHED: &[Watched] = &[
    Watched {
        path: &["files", "exclude"],
        default: None,
    },
    Watched {
        path: &["files", "ignoredNames"],
        default: None,
    },
    Watched {
        path: &["projectStructure", "excluded"],
        default: Some(empty),
    },
    Watched {
        path: &["projectStructure", "excludeFiles"],
        default: Some(empty),
    },
    Watched {
        path: &["projectStructure", "contentRoots"],
        default: Some(empty),
    },
    Watched {
        path: &["projectStructure", "dependencies"],
        default: Some(empty),
    },
    Watched {
        path: &["editor", "codeStyle", "editorconfig"],
        default: Some(|v| v.as_bool() == Some(false)),
    },
    // Not a default but every value the companion's own setting has: the project's choice is stronger (D60).
    Watched {
        path: &["editor", "codeStyle", "lineSeparator"],
        default: Some(|v| matches!(v.as_str(), Some("lf" | "crlf" | "system"))),
    },
    Watched {
        path: &["editor", "encodings"],
        default: None,
    },
];

fn empty(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.is_empty(),
        Value::String(s) => s.trim().is_empty(),
        Value::Table(t) => t.is_empty(),
        _ => false,
    }
}

/// Why a project is not opened: the keys of its layer, or another reason, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerRefused(pub String);

/// The keys of the history's term and size in the server's settings.
pub const HISTORY_DAYS_KEY: &str = "files.localHistoryDays";
pub const HISTORY_MAX_KEY: &str = "files.localHistoryMaxMb";

/// Checks the settings layer of the project at `root` (canonical), whose history keeps `keep`.
pub fn check(root: &Path, keep: &Keep) -> Result<(), LayerRefused> {
    let dir = root.join(".openidea");
    match std::fs::symlink_metadata(dir.join("workspace.json")) {
        Ok(_) => {
            return Err(LayerRefused(
                "its .openidea/workspace.json makes it a workspace of other folders".into(),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(LayerRefused("its .openidea folder cannot be read".into())),
    }
    let file = dir.join("settings.toml");
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            return Err(LayerRefused(
                "its .openidea/settings.toml cannot be read".into(),
            ));
        }
    };
    if !meta.file_type().is_file() || meta.len() > MAX_LAYER_BYTES {
        return Err(LayerRefused(
            "its .openidea/settings.toml is not a plain file of at most 1 MiB".into(),
        ));
    }
    let text = crate::sys::open_read_nofollow(&file)
        .and_then(|mut f| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut f, &mut s).map(|_| s)
        })
        .map_err(|_| LayerRefused("its .openidea/settings.toml cannot be read".into()))?;
    keys_changed(&text, keep)
}

/// The history's keys the layer of the project at `root` names whose values differ from `keep`, each with the
/// value as written and the companion's: what `devtab history keep` and `devtab history status` warn of. Nothing
/// when the layer is missing, cannot be read or does not parse ([`check`] says so).
pub fn history_differs(root: &Path, keep: &Keep) -> Vec<(&'static str, String, u32)> {
    let file = root.join(".openidea/settings.toml");
    let Ok(meta) = std::fs::symlink_metadata(&file) else {
        return Vec::new();
    };
    if !meta.file_type().is_file() || meta.len() > MAX_LAYER_BYTES {
        return Vec::new();
    }
    let mut text = String::new();
    let read = crate::sys::open_read_nofollow(&file)
        .and_then(|mut f| std::io::Read::read_to_string(&mut f, &mut text));
    match (read, text.parse::<toml::Table>()) {
        (Ok(_), Ok(table)) => history_keys_differ(&Value::Table(table), keep),
        _ => Vec::new(),
    }
}

fn history_keys_differ(root: &Value, keep: &Keep) -> Vec<(&'static str, String, u32)> {
    let max_mib = u32::try_from(keep.max_bytes / (1024 * 1024)).unwrap_or(u32::MAX);
    [(HISTORY_DAYS_KEY, keep.days), (HISTORY_MAX_KEY, max_mib)]
        .into_iter()
        .filter_map(|(key, ours)| {
            let value = key.split('.').try_fold(root, |v, k| v.get(k))?;
            (value.as_integer() != Some(i64::from(ours))).then(|| (key, value.to_string(), ours))
        })
        .collect()
}

/// The line ends of new files the layer of the project at `root` names (`editor.codeStyle.lineSeparator`: `lf`,
/// `crlf` or `system`); `None` when it names none, or the layer is missing or cannot be read — a layer that
/// [`check`] refuses keeps the project from being opened anyway.
pub fn line_separator(root: &Path) -> Option<devtab_companion_api::admin::LineSeparator> {
    use devtab_companion_api::admin::LineSeparator;
    let file = root.join(".openidea/settings.toml");
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_LAYER_BYTES {
        return None;
    }
    let mut text = String::new();
    std::io::Read::read_to_string(&mut crate::sys::open_read_nofollow(&file).ok()?, &mut text)
        .ok()?;
    let table = text.parse::<toml::Table>().ok()?;
    let value = table
        .get("editor")?
        .get("codeStyle")?
        .get("lineSeparator")?
        .as_str()?;
    LineSeparator::ALL.into_iter().find(|l| l.as_str() == value)
}

/// The watched keys a layer's text changes, and the history's keys it names with other values than `keep`; refused
/// when the text does not parse (the server might read it).
pub fn keys_changed(text: &str, keep: &Keep) -> Result<(), LayerRefused> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Err(LayerRefused(
            "its .openidea/settings.toml does not parse, so the companion cannot tell what it changes".into(),
        ));
    };
    let root = Value::Table(table);
    let changed: Vec<String> = WATCHED
        .iter()
        .filter(|w| {
            let found = w.path.iter().try_fold(&root, |v, key| v.get(key));
            found.is_some_and(|v| !w.default.is_some_and(|is_default| is_default(v)))
        })
        .map(|w| w.path.join("."))
        .collect();
    let mut reasons = Vec::new();
    if !changed.is_empty() {
        reasons.push(format!(
            "its .openidea/settings.toml sets {}, which changes what the server keeps in local history or how it \
             writes files",
            changed.join(", ")
        ));
    }
    for (key, value, ours) in history_keys_differ(&root, keep) {
        reasons.push(format!(
            "its .openidea/settings.toml sets {key} = {value}, but the companion keeps {ours} for this project: \
             remove the key or set the same value (`devtab history status <folder>`)"
        ));
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(LayerRefused(reasons.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: Keep = Keep {
        days: 5,
        max_bytes: 512 * 1024 * 1024,
    };

    fn keys_changed(text: &str) -> Result<(), LayerRefused> {
        super::keys_changed(text, &DEFAULT)
    }

    #[test]
    fn a_layer_naming_the_term_in_effect_is_allowed_any_other_is_refused() {
        let ours = Keep {
            days: 30,
            max_bytes: 1024 * 1024 * 1024,
        };
        let check = |text: &str| super::keys_changed(text, &ours);
        // Equal, or not named: allowed.
        assert!(check("").is_ok());
        assert!(check("[files]\nlocalHistoryDays = 30\nlocalHistoryMaxMb = 1024\n").is_ok());
        assert!(check("files.localHistoryDays = 30\n").is_ok());
        // Smaller or larger: refused, naming the key, the layer's value and the companion's.
        for (text, says) in [
            (
                "[files]\nlocalHistoryDays = 5\n",
                "files.localHistoryDays = 5, but the companion keeps 30",
            ),
            (
                "[files]\nlocalHistoryDays = 31\n",
                "files.localHistoryDays = 31, but the companion keeps 30",
            ),
            (
                "[files]\nlocalHistoryMaxMb = 512\n",
                "files.localHistoryMaxMb = 512, but the companion keeps 1024",
            ),
            (
                "[files]\nlocalHistoryMaxMb = 4096\n",
                "files.localHistoryMaxMb = 4096, but the companion keeps 1024",
            ),
            (
                "[files]\nlocalHistoryDays = \"30\"\n",
                "files.localHistoryDays = \"30\", but the companion keeps 30",
            ),
        ] {
            let LayerRefused(why) = check(text).unwrap_err();
            assert!(why.contains(says), "{text:?}: {why}");
            assert!(
                why.contains("remove the key or set the same value"),
                "{why}"
            );
        }
        // The defaults are not special any more: a layer naming them is refused once the term is another.
        assert!(check("[files]\nlocalHistoryDays = 5\nlocalHistoryMaxMb = 512\n").is_err());
        assert!(keys_changed("[files]\nlocalHistoryDays = 5\nlocalHistoryMaxMb = 512\n").is_ok());
        // What the command warns of: the keys that differ, read from the project's layer.
        let root = std::env::temp_dir().join(format!("devtabd-layer-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".openidea")).unwrap();
        assert!(history_differs(&root, &ours).is_empty());
        std::fs::write(
            root.join(".openidea/settings.toml"),
            "[files]\nlocalHistoryDays = 5\nlocalHistoryMaxMb = 1024\n",
        )
        .unwrap();
        assert_eq!(
            history_differs(&root, &ours),
            [(HISTORY_DAYS_KEY, "5".to_owned(), 30)]
        );
        assert_eq!(history_differs(&root, &DEFAULT).len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn layers_that_change_history_or_writing_are_refused() {
        assert!(keys_changed("").is_ok());
        assert!(keys_changed("[editor]\nfontSize = 14\n").is_ok());
        assert!(keys_changed("[files]\nlocalHistoryDays = 5\nlocalHistoryMaxMb = 512\n").is_ok());
        assert!(
            keys_changed("[editor.codeStyle]\neditorconfig = false\nlineSeparator = \"lf\"\n")
                .is_ok()
        );
        // The line ends of new files: the project's choice among the companion's values is stronger (D60).
        for value in ["lf", "crlf", "system"] {
            assert!(
                keys_changed(&format!(
                    "[editor.codeStyle]\nlineSeparator = \"{value}\"\n"
                ))
                .is_ok(),
                "{value}"
            );
        }
        for (text, key) in [
            (
                "[files]\nlocalHistoryMaxMb = 1\n",
                "files.localHistoryMaxMb",
            ),
            ("files.localHistoryDays = 1\n", "files.localHistoryDays"),
            ("[files]\nexclude = []\n", "files.exclude"),
            (
                "[projectStructure]\ncontentRoots = [\"/x\"]\n",
                "projectStructure.contentRoots",
            ),
            (
                "[editor.codeStyle]\neditorconfig = true\n",
                "editor.codeStyle.editorconfig",
            ),
            (
                "[editor.codeStyle]\nlineSeparator = \"cr\"\n",
                "editor.codeStyle.lineSeparator",
            ),
            (
                "[editor.codeStyle]\nlineSeparator = \"CRLF\"\n",
                "editor.codeStyle.lineSeparator",
            ),
            (
                "editor.codeStyle.lineSeparator = true\n",
                "editor.codeStyle.lineSeparator",
            ),
            (
                "[editor.encodings]\nproject = \"windows-1252\"\n",
                "editor.encodings",
            ),
        ] {
            let LayerRefused(why) = keys_changed(text).unwrap_err();
            assert!(why.contains(key), "{text:?}: {why}");
        }
        assert!(keys_changed("not toml [").is_err());
    }

    #[test]
    fn the_layer_s_line_ends_are_read_when_it_names_one_of_the_companion_s() {
        use devtab_companion_api::admin::LineSeparator;
        let root = std::env::temp_dir().join(format!("devtabd-layer-eol-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".openidea")).unwrap();
        assert_eq!(line_separator(&root), None);
        for (text, want) in [
            (
                "[editor.codeStyle]\nlineSeparator = \"crlf\"\n",
                Some(LineSeparator::Crlf),
            ),
            (
                "editor.codeStyle.lineSeparator = \"system\"\n",
                Some(LineSeparator::System),
            ),
            (
                "[editor.codeStyle]\nlineSeparator = \"lf\"\n",
                Some(LineSeparator::Lf),
            ),
            ("[editor.codeStyle]\nlineSeparator = \"cr\"\n", None),
            ("[editor.codeStyle]\neditorconfig = false\n", None),
            ("not toml [", None),
        ] {
            std::fs::write(root.join(".openidea/settings.toml"), text).unwrap();
            assert_eq!(line_separator(&root), want, "{text}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
