//! Scratches on disk (`scratch.*`): files of no project that the page makes, edits and deletes, kept by the
//! companion in its own folder (`Layout::scratches`). The page names a scratch only by the id the companion gave
//! it, never by a path; the companion builds every path from that id and its own table of extensions.
//!
//! A scratch is a name (without its extension, as the page shows it), a language of the page's editor and a UTF-8
//! text. The file on disk is `<id>.<extension>`, the extension the language's first one ([`extension_of`]; one
//! this table does not know is `txt`); its name, language and time of creation are kept beside it, in `.meta/`.
//!
//! What the page may send is checked here, the same in the supervisor and in its tests: an id of the companion's
//! shape ([`valid_id`]), a name that can be shown to a person ([`check_name`]: S13 — no control, invisible or
//! bidirectional character, none a file name may not hold), a language that is a short lowercase word
//! ([`valid_language`]).

use crate::open::deceptive;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The name a new scratch starts from, as the page's does: `scratch`, then `scratch_1`, `scratch_2`, …
pub const DEFAULT_NAME: &str = "scratch";

/// The language of a scratch the companion makes (`devtab scratch new`, the menu bar's "New Scratch"): plain text.
pub const DEFAULT_LANGUAGE: &str = "text";

/// Each language of the page's editor and the extension its scratches are written with: the first extension of
/// the language in the page's list (`extension/src/compare/languages.ts`). Data: a language the page learns later is
/// kept with the extension `txt` until this table learns it too.
///
/// **The page is the source of truth** for which languages there are (D34: a scratch's language is any the editor
/// has; D62: the page names them in `hello.languages` when it connects, and the companion keeps the last list,
/// [`ScratchLanguage`]). This table is the fallback until a page has said so, and it names the file extension of a
/// scratch on disk, which must not change under a scratch already written.
pub const EXTENSIONS: &[(&str, &str)] = &[
    ("text", "txt"),
    ("bash", "sh"),
    ("c", "c"),
    ("cpp", "cpp"),
    ("csharp", "cs"),
    ("css", "css"),
    ("go", "go"),
    ("html", "html"),
    ("java", "java"),
    ("javascript", "js"),
    ("json", "json"),
    ("kotlin", "kt"),
    ("markdown", "md"),
    ("php", "php"),
    ("python", "py"),
    ("ruby", "rb"),
    ("rust", "rs"),
    ("sql", "sql"),
    ("swift", "swift"),
    ("toml", "toml"),
    ("tsx", "tsx"),
    ("typescript", "ts"),
    ("yaml", "yaml"),
];

/// The name of each language of [`EXTENSIONS`] as the page shows it (`label` in `extension/src/compare/languages.ts`):
/// the fallback names until a page has named its languages (D62). "Plain text" is the English of the page's word.
pub const LABELS: &[(&str, &str)] = &[
    ("text", "Plain text"),
    ("bash", "Shell"),
    ("c", "C"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("css", "CSS"),
    ("go", "Go"),
    ("html", "HTML"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("json", "JSON"),
    ("kotlin", "Kotlin"),
    ("markdown", "Markdown"),
    ("php", "PHP"),
    ("python", "Python"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("sql", "SQL"),
    ("swift", "Swift"),
    ("toml", "TOML"),
    ("tsx", "TSX / JSX"),
    ("typescript", "TypeScript"),
    ("yaml", "YAML"),
];

/// One language of the page's editor, as the page names it in `hello.languages` (D62): its id (what a scratch
/// keeps), its name as the page shows it, and the file extensions the page gives it, the first being the one a file
/// of it is saved with. The companion keeps the last list a page sent and the menu bar shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchLanguage {
    /// The language's id, as a scratch keeps it (`text`, `python`, …).
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_-]{0,31}$"))]
    pub id: String,
    /// Its name as the page shows it, in the page's language (1 to `limits.maxScratchLanguageLabelChars`
    /// characters, no control, invisible or bidirectional character).
    #[schemars(length(min = 1))]
    pub label: String,
    /// Its file extensions without the dot, lowercase, the first the one a file of it is saved with (at most
    /// `limits.maxScratchLanguageExtensions`; may be empty).
    #[serde(default)]
    #[schemars(inner(regex(pattern = r"^[a-z0-9][a-z0-9_+-]{0,15}$")))]
    pub extensions: Vec<String>,
}

/// The built-in list (D62's fallback): [`EXTENSIONS`] with [`LABELS`], in the page's order.
pub fn builtin_languages() -> Vec<ScratchLanguage> {
    EXTENSIONS
        .iter()
        .map(|(id, ext)| ScratchLanguage {
            id: (*id).to_owned(),
            label: LABELS
                .iter()
                .find(|(l, _)| l == id)
                .map_or(*id, |(_, label)| label)
                .to_owned(),
            extensions: vec![(*ext).to_owned()],
        })
        .collect()
}

/// Whether `ext` is a file extension a page may name: lowercase ASCII letters, digits, `_`, `+`, `-`, 1 to 16,
/// starting with a letter or a digit.
pub fn valid_extension(ext: &str) -> bool {
    let mut bytes = ext.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && ext.len() <= 16
        && bytes.all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'+' || b == b'-'
        })
}

/// Checks the list of languages a page sent (`hello.languages`): 1 to `max_count` languages, each id a
/// [`valid_language`] and none twice, each name 1 to `max_label` characters with no control, invisible or
/// bidirectional character (S13: the menu bar shows it), at most `max_extensions` extensions, each a
/// [`valid_extension`]. The sentence says what is wrong; a list that fails is not kept at all.
pub fn check_languages(
    list: &[ScratchLanguage],
    max_count: u64,
    max_label: u64,
    max_extensions: u64,
) -> Result<(), String> {
    if list.is_empty() {
        return Err("the list of languages is empty".into());
    }
    if list.len() as u64 > max_count {
        return Err(format!(
            "{} languages, more than limits.maxScratchLanguages ({max_count})",
            list.len()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for l in list {
        if !valid_language(&l.id) {
            return Err(format!("{:?} is not a language id", l.id));
        }
        if !seen.insert(l.id.as_str()) {
            return Err(format!("the language {} is named twice", l.id));
        }
        let chars = l.label.chars().count() as u64;
        if chars == 0 || chars > max_label {
            return Err(format!(
                "the name of {} is not 1 to limits.maxScratchLanguageLabelChars ({max_label}) characters",
                l.id
            ));
        }
        if l.label.chars().any(deceptive) {
            return Err(format!(
                "the name of {} holds a control, invisible or bidirectional character",
                l.id
            ));
        }
        if l.extensions.len() as u64 > max_extensions {
            return Err(format!(
                "{} has more than limits.maxScratchLanguageExtensions ({max_extensions}) extensions",
                l.id
            ));
        }
        if let Some(bad) = l.extensions.iter().find(|e| !valid_extension(e)) {
            return Err(format!("{bad:?} of {} is not a file extension", l.id));
        }
    }
    Ok(())
}

/// Where the languages `scratch-languages` gives come from: the last page that named them, or the built-in table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScratchLanguagesSource {
    Page,
    BuiltIn,
}

/// `scratch-languages` (`devtab scratch languages`, the menu bar's window of New Scratch…): the languages a scratch
/// can be made in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchLanguagesShown {
    pub source: ScratchLanguagesSource,
    /// When a page sent them (ms since the epoch), and the version of its extension: with `source` `page`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    pub languages: Vec<ScratchLanguage>,
}

/// The extension of a language's scratch file: from [`EXTENSIONS`], `txt` for any other language.
pub fn extension_of(language: &str) -> &'static str {
    EXTENSIONS
        .iter()
        .find(|(l, _)| *l == language)
        .map_or("txt", |(_, e)| e)
}

/// The language of an extension (the first of [`EXTENSIONS`] that has it), `text` for any other: for a scratch file
/// whose record beside it is gone.
pub fn language_of(extension: &str) -> &'static str {
    EXTENSIONS
        .iter()
        .find(|(_, e)| *e == extension)
        .map_or(DEFAULT_LANGUAGE, |(l, _)| l)
}

/// Whether `id` has the shape of a scratch's id: `s_` and 10 base32 characters (the page's own scratches have the
/// same shape, so its address `#/projects/scratches/<id>` reads both).
pub fn valid_id(id: &str) -> bool {
    id.len() == 12
        && id.starts_with("s_")
        && id[2..]
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// Whether `language` is a language id the companion keeps: a lowercase ASCII word of at most 32 characters
/// (`[a-z][a-z0-9_-]{0,31}`). It need not be in [`EXTENSIONS`].
pub fn valid_language(language: &str) -> bool {
    let mut bytes = language.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && language.len() <= 32
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The characters a scratch's name may not hold besides the deceptive ones: what a file name may not hold on the
/// systems a scratch is downloaded to (the page turns each into `_`).
const NOT_IN_A_NAME: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// What is wrong with a name the person gives (a scratch's, a profile's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadName {
    Empty,
    TooLong,
    /// A control, invisible or bidirectional character, or one no file name holds.
    Characters,
    /// A space or a dot at an end.
    Ends,
}

/// The rules of a name a person gives: 1 to `max` characters; no control, invisible or bidirectional character (S13:
/// the name is shown in a terminal and on the page), none of `/ \ : * ? " < > |`; no space or dot at either end.
pub fn judge_name(name: &str, max: u64) -> Result<(), BadName> {
    let count = name.chars().count() as u64;
    if count == 0 {
        return Err(BadName::Empty);
    }
    if count > max {
        return Err(BadName::TooLong);
    }
    if name
        .chars()
        .any(|c| deceptive(c) || NOT_IN_A_NAME.contains(&c))
    {
        return Err(BadName::Characters);
    }
    let ends = |c: char| c.is_whitespace() || c == '.';
    if name.starts_with(ends) || name.ends_with(ends) {
        return Err(BadName::Ends);
    }
    Ok(())
}

/// Checks a scratch's name ([`judge_name`]). The sentence says what is wrong.
pub fn check_name(name: &str, max: u64) -> Result<(), &'static str> {
    judge_name(name, max).map_err(|bad| match bad {
        BadName::Empty => "a scratch's name is not empty",
        BadName::TooLong => "a scratch's name is longer than limits.maxScratchNameChars",
        BadName::Characters => {
            "a scratch's name holds no control, invisible or bidirectional character and none of / \\ : * ? \" < > |"
        }
        BadName::Ends => "a scratch's name starts and ends with neither a space nor a dot",
    })
}

/// One scratch, as `scratch.list` gives it (by name, as a tree of files sorts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchSummary {
    /// The companion's id: `s_` and 10 base32 characters.
    pub id: String,
    /// The name, without its extension.
    pub name: String,
    /// The language of the page's editor.
    pub language: String,
    /// The text's size in bytes (UTF-8).
    pub size: u64,
    /// When it was made (ms since the epoch).
    pub created: u64,
    /// When its text last changed, from the page or outside it (ms since the epoch).
    pub modified: u64,
    /// The version of its text: an opaque string, compared only for equality; the next write's `baseVersion`. A
    /// rename keeps it; a change of the text, from the page or outside it, gives a new one.
    pub version: String,
}

/// `scratch.read`: a scratch and its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchText {
    pub id: String,
    pub name: String,
    pub language: String,
    pub size: u64,
    pub created: u64,
    pub modified: u64,
    pub version: String,
    /// The whole text. A file changed outside the page into one that is not UTF-8 is read as `windows-1252`; the
    /// next write makes it UTF-8.
    pub text: String,
}

/// Parameters naming a scratch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchParams {
    #[schemars(regex(pattern = r"^s_[a-z2-7]{10}$"))]
    pub id: String,
}

/// `scratch.write` parameters. Without `id`: a new scratch (`name` and `language` needed, no `baseVersion`). With
/// `id`: that scratch's new text, written only if its text is still the version `baseVersion` names (else
/// `conflict`); a `name` or `language` given changes it too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchWriteParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^s_[a-z2-7]{10}$"))]
    pub id: Option<String>,
    /// The name without its extension (see `limits.maxScratchNameChars` and the rules of names).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_-]{0,31}$"))]
    pub language: Option<String>,
    /// The whole text, kept byte for byte as UTF-8 (at most `limits.maxScratchBytes`).
    pub text: String,
    /// `version` of the text the edit started from; needed with `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// `scratch.rename` parameters: a new name, and a new language when given (its extension on disk follows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchRenameParams {
    #[schemars(regex(pattern = r"^s_[a-z2-7]{10}$"))]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_-]{0,31}$"))]
    pub language: Option<String>,
}

/// A scratch as `devtab scratch list` shows it: the page's summary and where its file is (the person's own
/// terminal; the page never gets a path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchListed {
    pub scratch: ScratchSummary,
    /// The file, `~/…`.
    pub display_path: String,
    /// The names of the browser profiles that hold it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
}

/// What `devtab scratch new` and `devtab scratch open` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchOpened {
    pub scratch: ScratchListed,
    /// The page shows the scratch: a connected page claimed it, or the browser was started on it (`false`: not
    /// asked, or it could not be: `problem` says why).
    pub opened: bool,
    /// A connected page claimed it (`openFile.claim`, `kind: scratch`): no browser was started.
    #[serde(default)]
    pub claimed: bool,
    /// Why the page was not started, when it was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Where the scratches' folder comes from: the companion's default (`scratches/` in its state folder, as desktop IDEs
/// keep theirs in their own folder of `~/Library/Application Support`) or the person's setting (`[scratches] dir`
/// in `config.toml`, set only by `devtab scratch dir` or the menu bar's settings window).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScratchDirSource {
    Default,
    Setting,
}

impl ScratchDirSource {
    /// How `devtab scratch path`, `devtab scratch dir` and `devtab doctor` name it.
    pub fn words(self) -> &'static str {
        match self {
            ScratchDirSource::Default => "the default",
            ScratchDirSource::Setting => "set in config.toml, [scratches] dir",
        }
    }
}

/// A scratch a change of folder left where it was, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchLeft {
    pub id: String,
    /// `deleted`: one of `.deleted/`.
    #[serde(default)]
    pub deleted: bool,
    pub reason: String,
}

/// `scratch-dir` (`devtab scratch dir`, the menu bar's settings window): the folder in effect and, after a change,
/// what moved there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScratchDirShown {
    /// The folder, absolute.
    pub path: String,
    /// The folder, `~/…`.
    pub display_path: String,
    pub source: ScratchDirSource,
    /// The default folder, `~/…`.
    pub default_display_path: String,
    /// The setting changed now.
    #[serde(default)]
    pub changed: bool,
    /// Scratches moved from the folder before, and deleted ones (`.deleted/`).
    #[serde(default)]
    pub moved: u64,
    #[serde(default)]
    pub moved_deleted: u64,
    /// What stayed in the folder before, and that folder (`~/…`) when anything did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<ScratchLeft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_in: Option<String>,
    /// What the person should know about this folder: the system's own guard of the folders of documents
    /// (`platform::SYSTEM_GUARDED_IN_HOME`), others able to read it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The scratches' folder `config.toml` names, read without the companion (`devtab scratch path`): `[scratches]
/// dir` when it is there and absolute, else the default ([`Layout::scratches`](crate::layout::Layout::scratches)).
/// A file that cannot be read or understood gives the default: the companion refuses to start with it anyway.
pub fn configured_dir(layout: &crate::layout::Layout) -> (std::path::PathBuf, ScratchDirSource) {
    let set = std::fs::read_to_string(layout.config())
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|t| {
            t.get("scratches")?
                .get("dir")?
                .as_str()
                .map(std::path::PathBuf::from)
        })
        .filter(|p| p.is_absolute());
    match set {
        Some(dir) => (dir, ScratchDirSource::Setting),
        None => (layout.scratches(), ScratchDirSource::Default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_s_and_ten_base32_characters() {
        assert!(valid_id("s_abcdefgh23"));
        for bad in [
            "s_abcdefgh2",
            "s_abcdefgh234",
            "f_abcdefgh23",
            "s_ABCDEFGH23",
            "s_abcdefgh18",
            "s_abc/efgh23",
            "s_abcdéfgh2",
            "../etc/pass",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn every_language_has_one_extension_and_any_other_is_text() {
        for (language, extension) in EXTENSIONS {
            assert!(valid_language(language), "{language}");
            assert_eq!(extension_of(language), *extension);
            assert!(
                extension
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                "{extension}"
            );
            assert_eq!(language_of(extension), *language);
        }
        assert_eq!(extension_of("zig"), "txt");
        assert_eq!(language_of("zig"), "text");
        for bad in [
            "",
            "Python",
            "c++",
            "a b",
            "x".repeat(33).as_str(),
            "1c",
            "py/../x",
        ] {
            assert!(!valid_language(bad), "{bad}");
        }
        assert!(valid_language("objective-c"));
    }

    #[test]
    fn the_built_in_list_names_every_language_of_the_table_in_its_order() {
        let list = builtin_languages();
        assert_eq!(list.len(), EXTENSIONS.len());
        assert_eq!(LABELS.len(), EXTENSIONS.len());
        for ((l, (id, ext)), (label_id, _)) in list.iter().zip(EXTENSIONS).zip(LABELS) {
            assert_eq!(l.id, *id);
            assert_eq!(label_id, id);
            assert_eq!(l.extensions, [*ext]);
            assert_ne!(l.label, l.id, "{id} has a name");
        }
        assert_eq!(list[0].label, "Plain text");
        assert!(check_languages(&list, 200, 64, 16).is_ok());
    }

    fn language(id: &str, label: &str, extensions: &[&str]) -> ScratchLanguage {
        ScratchLanguage {
            id: id.into(),
            label: label.into(),
            extensions: extensions.iter().map(|e| (*e).to_owned()).collect(),
        }
    }

    #[test]
    fn a_page_s_list_of_languages_is_kept_whole_or_refused_with_its_reason() {
        let good = vec![
            language("text", "Texte brut", &["txt", "log"]),
            language("cpp", "C++", &["cpp", "c++", "h"]),
            language("zig", "Zig", &[]),
        ];
        assert!(check_languages(&good, 200, 64, 16).is_ok());
        let refused = |list: &[ScratchLanguage], why: &str| {
            let e = check_languages(list, 3, 10, 2).unwrap_err();
            assert!(e.contains(why), "{e}");
        };
        refused(&[], "empty");
        refused(
            &[
                language("a", "A", &[]),
                language("b", "B", &[]),
                language("c", "C", &[]),
                language("d", "D", &[]),
            ],
            "maxScratchLanguages",
        );
        refused(&[language("Python", "Python", &[])], "not a language id");
        refused(
            &[language("go", "Go", &[]), language("go", "Golang", &[])],
            "twice",
        );
        refused(&[language("go", "", &[])], "maxScratchLanguageLabelChars");
        refused(
            &[language("go", "x".repeat(11).as_str(), &[])],
            "maxScratchLanguageLabelChars",
        );
        refused(&[language("go", "Go\u{202E}", &[])], "bidirectional");
        refused(
            &[language("go", "Go", &["go", "g", "gg"])],
            "maxScratchLanguageExtensions",
        );
        refused(&[language("go", "Go", &[".go"])], "not a file extension");
        for bad in ["", "GO", "a/b", "x".repeat(17).as_str(), "-x"] {
            assert!(!valid_extension(bad), "{bad}");
        }
        assert!(valid_extension("c++"));
    }

    #[test]
    fn a_name_is_shown_as_it_is_or_refused() {
        for good in [
            "scratch",
            "scratch_1",
            "notes.old",
            "Заметки",
            "a b",
            "x".repeat(100).as_str(),
        ] {
            assert!(check_name(good, 100).is_ok(), "{good}");
        }
        for bad in [
            "",
            " a",
            "a ",
            ".hidden",
            "a.",
            "a/b",
            "a\\b",
            "a:b",
            "a\nb",
            "a\u{202E}txt.exe",
            "a\u{200B}b",
            "a\u{2028}b",
            "x".repeat(101).as_str(),
        ] {
            assert!(check_name(bad, 100).is_err(), "{bad:?}");
        }
    }
}
