//! `logging.toml`: the setting of the logs, next to `config.toml` and apart from it — a person edits it by hand,
//! often while chasing a bug, and a mistake in it must never cost the companion its projects. So it is read
//! leniently: no file is the defaults; an unknown key or a bad value is a problem (said in the log and by `devtab
//! doctor`) and that value's default; a file that is not TOML at all is one problem, and whoever reads it keeps the
//! settings it had. `devtab log` writes it with a person's comments kept ([`set_directives`]).

use crate::{directives, size};
use std::path::Path;

/// The directives when the file names none: the companion's own records from `info`, everything else — the server
/// inside it and the libraries under both — from `warn` (a library may write every database query at `info`).
pub const DEFAULT_DIRECTIVES: &str = "warn,devtabd=info";

/// The file `devtab log init` writes: the defaults, each explained.
pub const DEFAULT_FILE: &str = r#"# DevTab.Dev companion: logging. `devtab log` changes it; edits by hand are picked up within a few seconds.
# A mistake here never stops the companion: `devtab doctor` names it and the default is used instead.
version = 1

[filter]
# Directives as in RUST_LOG: a bare level for everything else, then target=level, comma-separated.
# Levels: trace, debug, info, warn, error, off. A target takes every target it starts:
#   devtabd (and devtabd::api, devtabd::git, devtabd::snapshots, ...)  the supervisor
#   ide                                                                the OpenIDEA server inside it
#   browser                                                            records from the extension (see [browser])
# Careful: "devtab" takes both devtabd and devtab_host.
directives = "warn,devtabd=info"
# DEVTAB_LOG in the environment of `devtabd --foreground` overrides this line.

[output]
format = "json"          # "json" (JSON Lines, one record per line) or "text"; `devtab log tail` shows both
time = "utc"             # "utc" or "local"; always RFC 3339 with milliseconds

[files]
rotate_at = "4 MiB"      # a file is rotated when it reaches this size
keep = 5                 # rotated files kept per log
max_total = "64 MiB"     # the whole logs/ folder; the oldest rotated files go first

[privacy]
home = "tilde"           # the home folder is written ~ (the only value in this version)
paths = "projects"       # "none": no paths at all; "projects": paths inside added projects, as p_<id>:<relative>;
                         # any other path is written <path>
secrets = "mask"         # values that look like tokens or keys are written *** (the only value in this version)

[browser]
# Records from the extension's pages (`log.write`): untrusted input, written to logs/browser.log only, cleaned like
# the companion's own. `devtab log browser on|off` changes accept and level.
accept = false           # records from the extension are written only when this is true
level = "warn"           # the most detail accepted from the page ("debug", "info", "warn", "error" or "off");
                         # a directive browser=<level> in [filter] makes it stricter, never looser
# categories = "projects=info,editor=debug"     # finer levels by the page's category (and the ones under it)
max_record = "2 KiB"     # a longer record is cut, marked
records_per_minute = 600 # for all pages together
max_bytes = "8 MiB"      # browser.log with its rotated files: its own budget, inside max_total
"#;

/// JSON Lines or text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    Json,
    Text,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Text => "text",
        }
    }
}

/// The clock a record's time is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Time {
    #[default]
    Utc,
    Local,
}

impl Time {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Utc => "utc",
            Self::Local => "local",
        }
    }
}

/// Which paths a record may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paths {
    /// None: every path is written `<path>`.
    None,
    /// Paths inside an added project, as `p_<id>:<relative>`; any other `<path>`.
    #[default]
    Projects,
}

impl Paths {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Projects => "projects",
        }
    }
}

/// The section of records from the extension (`log.write`, [`crate::browser`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub accept: bool,
    pub level: String,
    pub categories: Option<String>,
    pub max_record: u64,
    pub records_per_minute: u64,
    pub max_bytes: u64,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            accept: false,
            level: "warn".into(),
            categories: None,
            max_record: 2 * 1024,
            records_per_minute: 600,
            max_bytes: 8 * 1024 * 1024,
        }
    }
}

/// The setting (the behaviour behind the seam `LogConfig`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    pub directives: String,
    pub format: Format,
    pub time: Time,
    pub rotate_at: u64,
    pub keep: usize,
    pub max_total: u64,
    pub paths: Paths,
    pub browser: Browser,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            directives: DEFAULT_DIRECTIVES.into(),
            format: Format::Json,
            time: Time::Utc,
            rotate_at: 4 * 1024 * 1024,
            keep: 5,
            max_total: 64 * 1024 * 1024,
            paths: Paths::Projects,
            browser: Browser::default(),
        }
    }
}

/// The smallest size a file rotates at.
pub const MIN_ROTATE_AT: u64 = 64 * 1024;
/// The most rotated files kept per log.
pub const MAX_KEEP: usize = 50;
/// The levels `[browser] level` takes.
pub const BROWSER_LEVELS: [&str; 5] = ["debug", "info", "warn", "error", "off"];

/// A file read: the setting and what was wrong in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub config: LogConfig,
    /// Each starts `logging.toml:`.
    pub problems: Vec<String>,
}

/// What reading the file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// No file: the defaults.
    Missing,
    Parsed(Parsed),
    /// Not readable, or not TOML: the one problem; the reader keeps what it had.
    Broken(String),
}

/// Reads the file at `path`.
pub fn read(path: &Path) -> Read {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Ok(parsed) => Read::Parsed(parsed),
            Err(problem) => Read::Broken(problem),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
        Err(e) => Read::Broken(format!("logging.toml: cannot be read ({})", e.kind())),
    }
}

struct Reader {
    problems: Vec<String>,
}

impl Reader {
    fn problem(&mut self, text: impl std::fmt::Display) {
        self.problems.push(format!("logging.toml: {text}"));
    }

    fn bad(&mut self, key: &str, why: &str) {
        self.problem(format!("{key}: {why}; the default is used"));
    }

    fn string(&mut self, table: &toml::Table, section: &str, key: &str) -> Option<String> {
        let value = table.get(key)?;
        if let Some(s) = value.as_str() {
            Some(s.to_owned())
        } else {
            self.bad(&format!("[{section}] {key}"), "expected a string");
            None
        }
    }

    fn choice(
        &mut self,
        table: &toml::Table,
        section: &str,
        key: &str,
        values: &[&str],
    ) -> Option<String> {
        let s = self.string(table, section, key)?;
        if values.contains(&s.as_str()) {
            Some(s)
        } else {
            let quoted: Vec<String> = values.iter().map(|v| format!("\"{v}\"")).collect();
            self.bad(
                &format!("[{section}] {key}"),
                &format!("\"{s}\" is not {}", quoted.join(" or ")),
            );
            None
        }
    }

    fn size(&mut self, table: &toml::Table, section: &str, key: &str, min: u64) -> Option<u64> {
        let value = table.get(key)?;
        let parsed = match value {
            toml::Value::Integer(n) => {
                u64::try_from(*n).map_err(|_| "a size is not negative".to_owned())
            }
            toml::Value::String(s) => size::parse(s),
            _ => Err("expected a size such as \"4 MiB\"".to_owned()),
        };
        match parsed {
            Ok(n) if n >= min => Some(n),
            Ok(_) => {
                self.bad(
                    &format!("[{section}] {key}"),
                    &format!("less than {}", size::exact(min)),
                );
                None
            }
            Err(why) => {
                self.bad(&format!("[{section}] {key}"), &why);
                None
            }
        }
    }

    fn integer(
        &mut self,
        table: &toml::Table,
        section: &str,
        key: &str,
        range: (u64, u64),
    ) -> Option<u64> {
        let value = table.get(key)?;
        match value.as_integer().and_then(|n| u64::try_from(n).ok()) {
            Some(n) if (range.0..=range.1).contains(&n) => Some(n),
            _ => {
                self.bad(
                    &format!("[{section}] {key}"),
                    &format!("expected a whole number from {} to {}", range.0, range.1),
                );
                None
            }
        }
    }

    fn boolean(&mut self, table: &toml::Table, section: &str, key: &str) -> Option<bool> {
        let value = table.get(key)?;
        if let Some(b) = value.as_bool() {
            Some(b)
        } else {
            self.bad(&format!("[{section}] {key}"), "expected true or false");
            None
        }
    }

    /// The section `name` as a table, its keys outside `known` named as problems.
    fn section<'t>(
        &mut self,
        root: &'t toml::Table,
        name: &str,
        known: &[&str],
    ) -> Option<&'t toml::Table> {
        let value = root.get(name)?;
        let Some(table) = value.as_table() else {
            self.problem(format!("[{name}] is not a section; ignored"));
            return None;
        };
        for key in table.keys() {
            if !known.contains(&key.as_str()) {
                self.problem(format!("unknown key [{name}] {key}; ignored"));
            }
        }
        Some(table)
    }
}

/// Reads the text of the file: `Err` only when it is not TOML.
pub fn parse(text: &str) -> Result<Parsed, String> {
    let root: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        let first = e.message().lines().next().unwrap_or_default().to_owned();
        format!("logging.toml: not read, it is not valid TOML ({first}); the settings before it are kept")
    })?;
    let mut r = Reader {
        problems: Vec::new(),
    };
    let mut c = LogConfig::default();
    for key in root.keys() {
        if !["version", "filter", "output", "files", "privacy", "browser"].contains(&key.as_str()) {
            r.problem(format!("unknown key {key}; ignored"));
        }
    }
    if let Some(v) = root.get("version")
        && v.as_integer() != Some(1)
    {
        r.problem(format!(
            "version {v} is not known to this companion; read as version 1"
        ));
    }
    if let Some(t) = r.section(&root, "filter", &["directives"])
        && let Some(d) = r.string(t, "filter", "directives")
    {
        match directives::check(&d) {
            Ok(()) => c.directives = d,
            Err(why) => r.bad("[filter] directives", &why),
        }
    }
    if let Some(t) = r.section(&root, "output", &["format", "time"]) {
        if let Some(f) = r.choice(t, "output", "format", &["json", "text"]) {
            c.format = if f == "text" {
                Format::Text
            } else {
                Format::Json
            };
        }
        if let Some(f) = r.choice(t, "output", "time", &["utc", "local"]) {
            c.time = if f == "local" { Time::Local } else { Time::Utc };
        }
    }
    if let Some(t) = r.section(&root, "files", &["rotate_at", "keep", "max_total"]) {
        if let Some(n) = r.size(t, "files", "rotate_at", MIN_ROTATE_AT) {
            c.rotate_at = n;
        }
        if let Some(n) = r.integer(t, "files", "keep", (1, MAX_KEEP as u64)) {
            c.keep = usize::try_from(n).unwrap_or(MAX_KEEP);
        }
        if let Some(n) = r.size(t, "files", "max_total", MIN_ROTATE_AT) {
            c.max_total = n;
        }
        if c.max_total < c.rotate_at {
            r.bad("[files] max_total", "less than rotate_at");
            c.max_total = LogConfig::default().max_total.max(c.rotate_at);
        }
    }
    if let Some(t) = r.section(&root, "privacy", &["home", "paths", "secrets"]) {
        r.choice(t, "privacy", "home", &["tilde"]);
        r.choice(t, "privacy", "secrets", &["mask"]);
        if let Some(p) = r.choice(t, "privacy", "paths", &["projects", "none"]) {
            c.paths = if p == "none" {
                Paths::None
            } else {
                Paths::Projects
            };
        }
    }
    browser(&mut r, &root, &mut c);
    Ok(Parsed {
        config: c,
        problems: r.problems,
    })
}

/// The section `[browser]`.
fn browser(r: &mut Reader, root: &toml::Table, c: &mut LogConfig) {
    let browser_keys = [
        "accept",
        "level",
        "categories",
        "max_record",
        "records_per_minute",
        "max_bytes",
    ];
    if let Some(t) = r.section(root, "browser", &browser_keys) {
        let b = &mut c.browser;
        if let Some(v) = r.boolean(t, "browser", "accept") {
            b.accept = v;
        }
        if let Some(v) = r.choice(t, "browser", "level", &BROWSER_LEVELS) {
            b.level = v;
        }
        if let Some(v) = r.string(t, "browser", "categories") {
            match crate::browser::categories(&v) {
                Ok(_) => b.categories = Some(v),
                Err(why) => r.bad("[browser] categories", &why),
            }
        }
        if let Some(v) = r.size(t, "browser", "max_record", 256) {
            b.max_record = v;
        }
        if let Some(v) = r.integer(t, "browser", "records_per_minute", (1, 100_000)) {
            b.records_per_minute = v;
        }
        if let Some(v) = r.size(t, "browser", "max_bytes", MIN_ROTATE_AT) {
            b.max_bytes = v;
        }
    }
    if c.browser.max_bytes > c.max_total {
        r.bad("[browser] max_bytes", "more than [files] max_total");
        c.browser.max_bytes = Browser::default().max_bytes.min(c.max_total);
    }
}

/// The text of the file with `[filter] directives` set, everything else (comments too) as it was; an empty text
/// gets the defaults' file first.
pub fn set_directives(text: &str, value: &str) -> Result<String, String> {
    directives::check(value)?;
    set_values(
        text,
        "filter",
        &[("directives", toml_edit::Value::from(value))],
    )
}

/// The text of the file with `[browser] accept` set, and `[browser] level` when given; everything else as it was.
pub fn set_browser(text: &str, accept: bool, level: Option<&str>) -> Result<String, String> {
    let mut values = vec![("accept", toml_edit::Value::from(accept))];
    if let Some(level) = level {
        if !BROWSER_LEVELS.contains(&level) {
            return Err(format!(
                "`{level}` is not a level of the browser ({})",
                BROWSER_LEVELS.join(", ")
            ));
        }
        values.push(("level", toml_edit::Value::from(level)));
    }
    set_values(text, "browser", &values)
}

/// The text of the file with these keys of `[section]` set, each keeping its comment; an empty text gets the
/// defaults' file first.
fn set_values(
    text: &str,
    section: &str,
    values: &[(&str, toml_edit::Value)],
) -> Result<String, String> {
    let base = if text.trim().is_empty() {
        DEFAULT_FILE
    } else {
        text
    };
    let mut doc: toml_edit::DocumentMut = base
        .parse()
        .map_err(|_| "logging.toml is not valid TOML: fix it or move it away first".to_owned())?;
    if !doc.contains_key(section) {
        doc[section] = toml_edit::table();
    }
    let Some(table) = doc[section].as_table_mut() else {
        return Err(format!(
            "[{section}] in logging.toml is not a section: fix it first"
        ));
    };
    for (key, value) in values {
        match table.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
            Some(existing) => {
                let decor = existing.decor().clone();
                *existing = value.clone();
                *existing.decor_mut() = decor;
            }
            None => {
                table.insert(key, toml_edit::Item::Value(value.clone()));
            }
        }
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_file_reads_as_the_defaults() {
        let parsed = parse(DEFAULT_FILE).unwrap();
        assert_eq!(parsed.problems, Vec::<String>::new());
        assert_eq!(parsed.config, LogConfig::default());
        assert_eq!(parse("").unwrap().config, LogConfig::default());
    }

    #[test]
    fn values_are_read() {
        let parsed = parse(
            r#"
            version = 1
            [filter]
            directives = "info,devtabd::git=debug"
            [output]
            format = "text"
            time = "local"
            [files]
            rotate_at = "1 MiB"
            keep = 3
            max_total = 10485760
            [privacy]
            paths = "none"
            [browser]
            accept = true
            level = "error"
            categories = "projects=info"
            "#,
        )
        .unwrap();
        assert_eq!(parsed.problems, Vec::<String>::new());
        let c = parsed.config;
        assert_eq!(c.directives, "info,devtabd::git=debug");
        assert_eq!((c.format, c.time), (Format::Text, Time::Local));
        assert_eq!((c.rotate_at, c.keep, c.max_total), (1 << 20, 3, 10 << 20));
        assert_eq!(c.paths, Paths::None);
        assert!(c.browser.accept);
        assert_eq!(c.browser.level, "error");
        assert_eq!(c.browser.categories.as_deref(), Some("projects=info"));
    }

    #[test]
    fn a_wrong_value_or_an_unknown_key_is_a_problem_and_the_default() {
        let parsed = parse(
            r#"
            version = 2
            colour = "blue"
            [filter]
            directives = "devtabd=loud"
            [output]
            format = "yaml"
            [files]
            rotate = "1 MiB"
            rotate_at = "1 KiB"
            keep = 0
            max_total = "lots"
            [privacy]
            home = "full"
            "#,
        )
        .unwrap();
        assert_eq!(parsed.config, LogConfig::default());
        let all = parsed.problems.join("\n");
        for part in [
            "logging.toml: unknown key colour; ignored",
            "version 2 is not known",
            "[filter] directives: `devtabd=loud`",
            "[output] format: \"yaml\" is not \"json\" or \"text\"; the default is used",
            "unknown key [files] rotate; ignored",
            "[files] rotate_at: less than 64 KiB",
            "[files] keep: expected a whole number from 1 to 50",
            "[files] max_total: `lots` is not a size",
            "[privacy] home: \"full\" is not \"tilde\"",
        ] {
            assert!(all.contains(part), "{part}\n---\n{all}");
        }
        assert!(
            parsed
                .problems
                .iter()
                .all(|p| p.starts_with("logging.toml: "))
        );
    }

    #[test]
    fn a_file_that_is_not_toml_is_one_problem() {
        let e = parse("[filter\ndirectives = ").unwrap_err();
        assert!(
            e.starts_with("logging.toml: not read, it is not valid TOML ("),
            "{e}"
        );
        assert!(e.ends_with("the settings before it are kept"), "{e}");
    }

    #[test]
    fn reading_a_missing_or_broken_file() {
        let dir = std::env::temp_dir().join(format!("devtab-log-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(crate::CONFIG_FILE);
        assert_eq!(read(&path), Read::Missing);
        std::fs::write(&path, "[[[").unwrap();
        assert!(matches!(read(&path), Read::Broken(_)));
        std::fs::write(&path, "[output]\nformat = \"text\"\n").unwrap();
        assert!(matches!(read(&path), Read::Parsed(p) if p.config.format == Format::Text));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn setting_the_browser_keeps_the_comments() {
        let text = set_browser(DEFAULT_FILE, true, Some("info")).unwrap();
        assert!(text.contains("accept = true           # records"), "{text}");
        assert!(
            text.contains("level = \"info\"           # the most detail"),
            "{text}"
        );
        let c = parse(&text).unwrap().config;
        assert!(c.browser.accept);
        assert_eq!(c.browser.level, "info");
        let off = set_browser(&text, false, None).unwrap();
        let c = parse(&off).unwrap().config;
        assert!(!c.browser.accept);
        assert_eq!(c.browser.level, "info");
        let bare = set_browser("version = 1\n", true, None).unwrap();
        assert!(parse(&bare).unwrap().config.browser.accept);
        assert!(set_browser(DEFAULT_FILE, true, Some("loud")).is_err());
        assert!(set_browser("browser = 1\n", true, None).is_err());
    }

    #[test]
    fn categories_and_the_browser_budget_are_checked() {
        let parsed = parse(
            "[files]\nrotate_at = \"256 KiB\"\nmax_total = \"1 MiB\"\n[browser]\ncategories = \"projects=loud\"\nmax_bytes = \"2 MiB\"\n",
        )
        .unwrap();
        let all = parsed.problems.join("\n");
        assert!(all.contains("[browser] categories: "), "{all}");
        assert!(
            all.contains("[browser] max_bytes: more than [files] max_total"),
            "{all}"
        );
        assert_eq!(parsed.config.browser.categories, None);
        assert_eq!(parsed.config.browser.max_bytes, 1 << 20);
    }

    #[test]
    fn setting_the_directives_keeps_the_comments() {
        let text = set_directives(DEFAULT_FILE, "debug,ide=info").unwrap();
        assert!(text.contains("directives = \"debug,ide=info\"\n"), "{text}");
        assert!(text.contains("# Careful: \"devtab\" takes both devtabd and devtab_host."));
        assert!(text.contains("format = \"json\"          # \"json\" (JSON Lines"));
        assert_eq!(parse(&text).unwrap().config.directives, "debug,ide=info");
        let empty = set_directives("", "info").unwrap();
        assert!(empty.starts_with("# DevTab.Dev companion: logging."));
        let bare = set_directives("version = 1\n", "info").unwrap();
        assert_eq!(parse(&bare).unwrap().config.directives, "info");
        assert!(set_directives(DEFAULT_FILE, "devtabd=loud").is_err());
        assert!(set_directives("[[[", "info").is_err());
    }
}
