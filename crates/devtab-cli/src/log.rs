//! `devtab log`: the debug log's setting (`logging.toml`, written here with its comments kept, then the running
//! companion told to read it again) and its files (read directly, so that `tail`, `path` and `status` work while the
//! companion is stopped).

use crate::cli::{
    LevelChoice, LogBrowserArgs, LogClearArgs, LogCommand, LogInitArgs, LogLevelArgs, LogSource,
    LogTailArgs, OnOff,
};
use crate::run::{EXIT_FAILED, EXIT_REFUSED, EXIT_USAGE, Fail, admin};
use devtab_companion_api::admin::{AdminRequest, Check, LogShown};
use devtab_companion_api::layout::Layout;
use devtab_log::config::{self, LogConfig, Read};
use devtab_log::read::{Filter, last_lines, line};
use devtab_log::record::Level;
use devtab_log::size::human;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often `--follow` looks at the file.
const FOLLOW_EVERY: Duration = Duration::from_millis(500);

fn fail(code: u8, message: impl Into<String>) -> Fail {
    Fail(code, message.into())
}

fn config_path(layout: &Layout) -> PathBuf {
    layout.root.join(devtab_log::CONFIG_FILE)
}

pub fn run(layout: &Layout, command: &LogCommand) -> Result<(), Fail> {
    match command {
        LogCommand::Status => status(layout),
        LogCommand::Level(a) => level(layout, a),
        LogCommand::Tail(a) => tail(&layout.logs(), a),
        LogCommand::Browser(a) => browser(layout, a),
        LogCommand::Path => {
            println!("{}", layout.logs().display());
            Ok(())
        }
        LogCommand::Init(a) => init(layout, a),
        LogCommand::Clear(a) => clear(layout, a),
    }
}

/// The setting `logging.toml` gives (the defaults without it), and its problems.
fn from_file(layout: &Layout) -> (LogConfig, &'static str, Vec<String>) {
    match config::read(&config_path(layout)) {
        Read::Missing => (LogConfig::default(), "defaults", Vec::new()),
        Read::Parsed(p) => (p.config, devtab_log::CONFIG_FILE, p.problems),
        Read::Broken(problem) => (LogConfig::default(), "defaults", vec![problem]),
    }
}

/// What a stopped companion would take: the file's setting, shown as the running one shows its own.
fn shown_from_file(layout: &Layout) -> LogShown {
    let (c, source, problems) = from_file(layout);
    LogShown {
        directives: c.directives.clone(),
        source: source.into(),
        file_directives: c.directives,
        format: c.format.as_str().into(),
        time: c.time.as_str().into(),
        rotate_at: c.rotate_at,
        keep: c.keep,
        max_total: c.max_total,
        paths: c.paths.as_str().into(),
        browser_level: if c.browser.accept {
            c.browser.level.clone()
        } else {
            "off".into()
        },
        browser_accept: c.browser.accept,
        browser_written: 0,
        browser_dropped: 0,
        problems,
        failed_writes: 0,
    }
}

fn status(layout: &Layout) -> Result<(), Fail> {
    let (shown, running) = match admin(layout, &AdminRequest::LogStatus) {
        Ok(v) => (
            serde_json::from_value::<LogShown>(v)
                .map_err(|_| fail(EXIT_FAILED, "the companion's answer was not understood"))?,
            true,
        ),
        Err(Fail(code, _)) if code == crate::run::EXIT_NOT_RUNNING => {
            (shown_from_file(layout), false)
        }
        Err(f) => return Err(f),
    };
    for l in status_lines(layout, &shown, running) {
        println!("{l}");
    }
    Ok(())
}

fn status_lines(layout: &Layout, s: &LogShown, running: bool) -> Vec<String> {
    let mut out = vec![format!("levels     {} ({})", s.directives, s.source)];
    if s.source == devtab_log::ENV_VAR {
        out.push(format!(
            "           logging.toml says {}",
            s.file_directives
        ));
    }
    out.push(format!("format     {}, time {}", s.format, s.time));
    let dir = layout.logs();
    let files = files(&dir);
    let total: u64 = files.iter().map(|(_, len, _)| len).sum();
    out.push(format!(
        "files      {}: {} of {}; each log rotates at {}, {} kept",
        layout.display(&dir),
        human(total),
        human(s.max_total),
        human(s.rotate_at),
        s.keep
    ));
    for (name, len, _) in &files {
        out.push(format!("           {name:<24} {}", human(*len)));
    }
    out.push(format!(
        "paths      {}",
        if s.paths == "none" {
            "none: every path is written <path>"
        } else {
            "inside added projects, as p_<id>:<relative>; any other <path>"
        }
    ));
    out.extend(browser_lines(s, running));
    for p in &s.problems {
        out.push(format!("problem    {p}"));
    }
    if s.failed_writes > 0 {
        out.push(format!(
            "problem    {} record(s) could not be written",
            s.failed_writes
        ));
    }
    if !running {
        out.push(
            "(the companion is not running: this is what logging.toml says, taken when it starts)"
                .into(),
        );
    }
    out
}

/// The lines of `status` about the extension's records.
fn browser_lines(s: &LogShown, running: bool) -> Vec<String> {
    if !s.browser_accept {
        return vec![
            "browser    off: records from the extension are not accepted (`devtab log browser on`)"
                .into(),
        ];
    }
    if s.browser_level == "off" {
        return vec![
            "browser    accepted, but every level is off ([browser] level, categories or browser=off)".into(),
        ];
    }
    let mut out = vec![format!(
        "browser    on from {}: untrusted input, written to browser.log only",
        s.browser_level
    )];
    if running {
        out.push(format!(
            "           {} written, {} dropped since the companion started",
            s.browser_written, s.browser_dropped
        ));
    }
    out
}

/// Reads `logging.toml` (empty when there is none).
fn read_config(layout: &Layout) -> Result<String, Fail> {
    match std::fs::read_to_string(config_path(layout)) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(fail(
            EXIT_FAILED,
            format!("logging.toml cannot be read: {e}"),
        )),
    }
}

/// `devtab log browser on|off [--level L]`: `[browser] accept` (and `level`), then the running companion told.
fn browser(layout: &Layout, a: &LogBrowserArgs) -> Result<(), Fail> {
    let text = read_config(layout)?;
    let on = a.state == OnOff::On;
    let new = config::set_browser(
        &text,
        on,
        a.level.map(crate::cli::BrowserLevelChoice::as_str),
    )
    .map_err(|e| fail(EXIT_FAILED, e))?;
    let shown = write_and_reload(layout, &new)?;
    let level = config::parse(&new)
        .map(|p| p.config.browser.level)
        .unwrap_or_default();
    if on {
        println!(
            "records from the extension: on, from {level}; untrusted input, written to {} only",
            layout.display(&layout.logs().join(devtab_log::browser::BROWSER_LOG))
        );
    } else {
        println!("records from the extension: off; every page stops sending at once");
    }
    if let Some(s) = &shown
        && on
        && s.browser_level != level
    {
        println!(
            "the companion takes them from {} (a directive browser=… in [filter] is stricter)",
            s.browser_level
        );
    }
    report_reload(shown.as_ref());
    Ok(())
}

/// Writes `text` as `logging.toml` (0600), then has the running companion read it.
fn write_and_reload(layout: &Layout, text: &str) -> Result<Option<LogShown>, Fail> {
    crate::install::write_file(&config_path(layout), text, 0o600)
        .map_err(|e| fail(EXIT_FAILED, format!("logging.toml cannot be written: {e}")))?;
    match admin(layout, &AdminRequest::LogReload) {
        Ok(v) => Ok(serde_json::from_value(v).ok()),
        Err(Fail(code, _)) if code == crate::run::EXIT_NOT_RUNNING => Ok(None),
        Err(f) => Err(f),
    }
}

fn report_reload(shown: Option<&LogShown>) {
    match shown {
        Some(s) => {
            println!(
                "the companion took it: levels {} ({})",
                s.directives, s.source
            );
            for p in &s.problems {
                println!("problem: {p}");
            }
        }
        None => println!("the companion is not running: it takes the setting when it starts"),
    }
}

fn level(layout: &Layout, a: &LogLevelArgs) -> Result<(), Fail> {
    let text = read_config(layout)?;
    let directives = if a.reset {
        config::DEFAULT_DIRECTIVES.to_owned()
    } else {
        for d in &a.directives {
            devtab_log::directives::check(d).map_err(|e| fail(EXIT_USAGE, e))?;
        }
        let current = if text.trim().is_empty() {
            config::DEFAULT_DIRECTIVES.to_owned()
        } else {
            config::parse(&text)
                .map_err(|e| fail(EXIT_FAILED, e))?
                .config
                .directives
        };
        devtab_log::directives::merge(&current, &a.directives)
    };
    let new = config::set_directives(&text, &directives).map_err(|e| fail(EXIT_FAILED, e))?;
    let shown = write_and_reload(layout, &new)?;
    println!("levels in logging.toml: {directives}");
    if let Some(s) = &shown
        && s.source == devtab_log::ENV_VAR
    {
        println!(
            "DEVTAB_LOG overrides them while this companion runs ({})",
            s.directives
        );
    }
    report_reload(shown.as_ref());
    Ok(())
}

fn init(layout: &Layout, a: &LogInitArgs) -> Result<(), Fail> {
    let path = config_path(layout);
    if path.exists() && !a.force {
        return Err(fail(
            EXIT_FAILED,
            format!(
                "{} exists; `devtab log init --force` replaces it",
                layout.display(&path)
            ),
        ));
    }
    let shown = write_and_reload(layout, config::DEFAULT_FILE)?;
    println!(
        "wrote {} (the defaults, each explained)",
        layout.display(&path)
    );
    report_reload(shown.as_ref());
    Ok(())
}

fn clear(layout: &Layout, a: &LogClearArgs) -> Result<(), Fail> {
    let dir = layout.logs();
    let files = files(&dir);
    if files.is_empty() {
        println!("no logs to delete");
        return Ok(());
    }
    let total: u64 = files.iter().map(|(_, len, _)| len).sum();
    if !a.yes {
        if !crate::elevate::has_terminal() {
            return Err(fail(
                EXIT_REFUSED,
                "no terminal to ask on: run it in your terminal, or add --yes",
            ));
        }
        let typed = crate::elevate::read_line(&format!(
            "Delete {} log file(s), {}, in {}? Type yes: ",
            files.len(),
            human(total),
            layout.display(&dir)
        ));
        if typed.as_deref().map(str::trim) != Some("yes") {
            return Err(fail(EXIT_REFUSED, "not confirmed; nothing was deleted"));
        }
    }
    let mut failed = Vec::new();
    for (name, _, _) in &files {
        let path = dir.join(name);
        // launchd keeps the files of stderr open: emptied, not deleted.
        let done = if name == devtab_companion_api::layout::STDERR_LOG
            || name == devtab_companion_api::layout::MENU_BAR_STDERR_LOG
        {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_len(0))
        } else {
            std::fs::remove_file(&path)
        };
        if done.is_err() {
            failed.push(name.clone());
        }
    }
    if failed.is_empty() {
        println!("deleted {} log file(s), {}", files.len(), human(total));
        Ok(())
    } else {
        Err(fail(
            EXIT_FAILED,
            format!("could not delete: {}", failed.join(", ")),
        ))
    }
}

fn level_of(choice: LevelChoice) -> Level {
    match choice {
        LevelChoice::Trace => Level::Trace,
        LevelChoice::Debug => Level::Debug,
        LevelChoice::Info => Level::Info,
        LevelChoice::Warn => Level::Warn,
        LevelChoice::Error => Level::Error,
    }
}

/// A line of the log as `tail` prints it, or `None` when the filter drops it.
fn shown(raw: &str, filter: &Filter, json: bool) -> Option<String> {
    let l = line(raw);
    filter.keeps(&l).then(|| {
        if json {
            devtab_log::record::text_safe(raw)
        } else {
            l.shown
        }
    })
}

/// The logs `--source` names, in the logs folder.
fn sources(dir: &Path, source: LogSource) -> Vec<PathBuf> {
    let companion = dir.join(devtab_log::DEVTABD_LOG);
    let browser = dir.join(devtab_log::browser::BROWSER_LOG);
    match source {
        LogSource::Companion => vec![companion],
        LogSource::Browser => vec![browser],
        LogSource::All => vec![companion, browser],
    }
}

/// The last `n` lines of several logs, in the order of their records' time (a line without one keeps its place
/// after the line before it in its own log).
fn merged(paths: &[PathBuf], n: usize, keep: &dyn Fn(&str) -> bool) -> Result<Vec<String>, String> {
    let mut all: Vec<(String, usize, usize, String)> = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let mut previous = String::new();
        for (j, raw) in last_lines(path, n, keep)?.into_iter().enumerate() {
            if let Some(ts) = line(&raw).ts {
                previous = ts;
            }
            all.push((previous.clone(), i, j, raw));
        }
    }
    all.sort();
    let skip = all.len().saturating_sub(n);
    Ok(all
        .into_iter()
        .skip(skip)
        .map(|(_, _, _, raw)| raw)
        .collect())
}

fn tail(dir: &Path, a: &LogTailArgs) -> Result<(), Fail> {
    let filter = Filter {
        level: a.level.map(level_of),
        conn: a.conn,
    };
    let paths = sources(dir, a.source);
    let keep = |raw: &str| filter.keeps(&line(raw));
    for raw in merged(&paths, a.lines, &keep).map_err(|e| fail(EXIT_FAILED, e))? {
        if let Some(s) = shown(&raw, &filter, a.json) {
            println!("{s}");
        }
    }
    if a.follow {
        follow(&paths, &filter, a.json);
    }
    Ok(())
}

/// A file followed: where it was read to, and a line not ended yet.
struct Followed {
    path: PathBuf,
    at: u64,
    partial: String,
}

impl Followed {
    /// The lines appended since the last look; a file that became shorter (rotated, cleared) is read again from its
    /// start.
    fn new_lines(&mut self) -> Vec<String> {
        let Ok(len) = std::fs::metadata(&self.path).map(|m| m.len()) else {
            return Vec::new();
        };
        if len < self.at {
            self.at = 0;
            self.partial.clear();
        }
        if len == self.at {
            return Vec::new();
        }
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let mut bytes = Vec::new();
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        self.at += bytes.len() as u64;
        self.partial.push_str(&String::from_utf8_lossy(&bytes));
        let mut out = Vec::new();
        while let Some(end) = self.partial.find('\n') {
            let raw: String = self.partial.drain(..=end).collect();
            out.push(raw.trim_end_matches(['\n', '\r']).to_owned());
        }
        out
    }
}

/// Prints what is appended to each of `paths`, from their current ends.
fn follow(paths: &[PathBuf], filter: &Filter, json: bool) -> ! {
    let mut files: Vec<Followed> = paths
        .iter()
        .map(|p| Followed {
            path: p.clone(),
            at: std::fs::metadata(p).map_or(0, |m| m.len()),
            partial: String::new(),
        })
        .collect();
    loop {
        std::thread::sleep(FOLLOW_EVERY);
        for f in &mut files {
            for raw in f.new_lines() {
                if let Some(s) = shown(&raw, filter, json) {
                    println!("{s}");
                }
            }
        }
    }
}

/// Each regular file in the logs folder, with its size and permission bits, by name.
pub fn files(dir: &Path) -> Vec<(String, u64, u32)> {
    let mut out: Vec<(String, u64, u32)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    meta.len(),
                    devtab_companion_api::platform::mode_bits(&meta),
                )
            })
        })
        .collect();
    out.sort();
    out
}

/// What `devtab doctor` says of the logs: where they are and how much they hold against their budget, and every file
/// that is not 0600.
pub fn doctor_checks(layout: &Layout, verbose: bool) -> Vec<Check> {
    let dir = layout.logs();
    let check = |level: &str, detail: String| Check {
        level: level.into(),
        name: "logs".into(),
        detail,
    };
    if !dir.is_dir() {
        return vec![check(
            "warn",
            "no logs folder yet: devtabd creates it when it starts".into(),
        )];
    }
    let shown = if verbose {
        layout.display(&dir)
    } else {
        "logs/".to_owned()
    };
    let (config, _, _) = from_file(layout);
    let files = files(&dir);
    let total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let mut out = vec![check(
        "ok",
        format!(
            "{shown} ({} of {}, {} files); `devtab log tail` prints the debug log",
            human(total),
            human(config.max_total),
            files.len()
        ),
    )];
    for (name, _, mode) in &files {
        if *mode != 0o600 {
            out.push(check(
                "warn",
                format!(
                    "{name} has {mode:o}, expected 600 (`chmod 600` it, or restart the companion)"
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_layout(name: &str) -> Layout {
        let home = std::env::temp_dir().join(format!("devtab-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        Layout::for_home(&home)
    }

    #[test]
    #[cfg(unix)]
    fn doctor_names_a_log_that_is_not_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let layout = temp_layout("doctor");
        assert_eq!(doctor_checks(&layout, false)[0].level, "warn");
        std::fs::create_dir_all(layout.logs()).unwrap();
        let log = layout.logs().join(devtab_log::DEVTABD_LOG);
        std::fs::write(&log, "x\n").unwrap();
        std::fs::write(layout.stderr_log(), "").unwrap();
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(layout.stderr_log(), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let checks = doctor_checks(&layout, false);
        assert_eq!(checks[0].level, "ok");
        assert!(
            checks[0]
                .detail
                .starts_with("logs/ (2 B of 64.0 MiB, 2 files)"),
            "{}",
            checks[0].detail
        );
        assert_eq!(checks.len(), 2);
        assert!(
            checks[1].detail.starts_with("devtabd.stderr.log has 644"),
            "{}",
            checks[1].detail
        );
        std::fs::remove_dir_all(&layout.home).unwrap();
    }

    #[test]
    fn the_status_of_a_stopped_companion_is_the_file_and_its_problems() {
        let layout = temp_layout("status");
        std::fs::create_dir_all(&layout.root).unwrap();
        let s = shown_from_file(&layout);
        assert_eq!(
            (s.directives.as_str(), s.source.as_str()),
            (config::DEFAULT_DIRECTIVES, "defaults")
        );
        std::fs::write(
            config_path(&layout),
            "[filter]\ndirectives = \"debug\"\n[files]\nkeep = 0\n",
        )
        .unwrap();
        let s = shown_from_file(&layout);
        assert_eq!(
            (s.directives.as_str(), s.source.as_str()),
            ("debug", "logging.toml")
        );
        let lines = status_lines(&layout, &s, false).join("\n");
        assert!(lines.contains("levels     debug (logging.toml)"), "{lines}");
        assert!(
            lines.contains("problem    logging.toml: [files] keep:"),
            "{lines}"
        );
        assert!(lines.contains("browser    off"), "{lines}");
        assert!(lines.ends_with("taken when it starts)"), "{lines}");
        std::fs::remove_dir_all(&layout.home).unwrap();
    }

    #[test]
    fn tail_merges_the_companion_and_the_browser_by_time() {
        let layout = temp_layout("merge");
        let dir = layout.logs();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(devtab_log::DEVTABD_LOG),
            concat!(
                r#"{"ts":"2026-12-01T10:00:01.000Z","level":"debug","target":"devtabd::api","msg":"call finished","pid":1,"conn":7,"call":42}"#,
                "\n",
                "a panic line without a time\n",
                r#"{"ts":"2026-12-01T10:00:03.000Z","level":"info","target":"devtabd","msg":"later","pid":1}"#,
                "\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join(devtab_log::browser::BROWSER_LOG),
            concat!(
                r#"{"ts":"2026-12-01T10:00:02.000Z","level":"warn","target":"browser","msg":"save retried","pid":1,"src":"browser","conn":7,"call":42,"fields":{"attempt":2}}"#,
                "\n"
            ),
        )
        .unwrap();
        let all = |source| {
            merged(&sources(&dir, source), 50, &|_: &str| true)
                .unwrap()
                .iter()
                .map(|raw| line(raw).shown)
                .collect::<Vec<_>>()
        };
        let both = all(LogSource::All);
        assert_eq!(both.len(), 4, "{both:?}");
        assert!(
            both[0].ends_with("call finished call=42 conn=7"),
            "{both:?}"
        );
        assert_eq!(both[1], "a panic line without a time");
        assert!(
            both[2].ends_with(
                " WARN  browser: save retried call=42 conn=7 fields.attempt=2 src=browser"
            ),
            "{both:?}"
        );
        assert!(both[3].ends_with("later"), "{both:?}");
        assert_eq!(all(LogSource::Browser).len(), 1);
        assert_eq!(all(LogSource::Companion).len(), 3);
        let last_two = merged(&sources(&dir, LogSource::All), 2, &|_: &str| true).unwrap();
        assert!(last_two[0].contains("save retried"), "{last_two:?}");
        std::fs::remove_dir_all(&layout.home).unwrap();
    }

    #[test]
    fn tail_prints_records_as_text_and_filters_them() {
        let warn = r#"{"ts":"t","level":"warn","target":"devtabd","msg":"a","pid":1}"#;
        let debug = r#"{"ts":"t","level":"debug","target":"devtabd::api","msg":"call finished","pid":1,"conn":7}"#;
        let all = Filter::default();
        assert_eq!(shown(warn, &all, false).unwrap(), "t WARN  devtabd a");
        assert_eq!(shown(warn, &all, true).unwrap(), warn);
        let at_warn = Filter {
            level: Some(Level::Warn),
            conn: None,
        };
        assert!(shown(debug, &at_warn, false).is_none());
        let conn = Filter {
            level: None,
            conn: Some(7),
        };
        assert!(
            shown(debug, &conn, false)
                .unwrap()
                .ends_with("call finished conn=7")
        );
        assert!(shown(warn, &conn, false).is_none());
    }
}
