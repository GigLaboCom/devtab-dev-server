//! `devtab log`: the debug log's setting (`logging.toml`, written here with its comments kept, then the running
//! companion told to read it again) and its files (read directly, so that `tail`, `path` and `status` work while the
//! companion is stopped).

use crate::cli::{LevelChoice, LogClearArgs, LogCommand, LogInitArgs, LogLevelArgs, LogTailArgs};
use crate::run::{EXIT_FAILED, EXIT_REFUSED, EXIT_USAGE, Fail, admin};
use devtab_companion_api::admin::{AdminRequest, Check, LogShown};
use devtab_companion_api::layout::Layout;
use devtab_log::config::{self, LogConfig, Read};
use devtab_log::read::{Filter, last_lines, line};
use devtab_log::record::Level;
use devtab_log::size::human;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::PermissionsExt as _;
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
        LogCommand::Tail(a) => tail(&layout.logs().join(devtab_log::DEVTABD_LOG), a),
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
    out.push(if s.browser_accept {
        "browser    [browser] accept = true, but this version accepts no records from the browser yet".into()
    } else {
        "browser    off: records from the extension are not accepted".into()
    });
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
    let path = config_path(layout);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(fail(
                EXIT_FAILED,
                format!("logging.toml cannot be read: {e}"),
            ));
        }
    };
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
        let done = if name == devtab_companion_api::layout::STDERR_LOG {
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

fn tail(path: &Path, a: &LogTailArgs) -> Result<(), Fail> {
    let filter = Filter {
        level: a.level.map(level_of),
        conn: a.conn,
    };
    let keep = |raw: &str| filter.keeps(&line(raw));
    for raw in last_lines(path, a.lines, &keep).map_err(|e| fail(EXIT_FAILED, e))? {
        if let Some(s) = shown(&raw, &filter, a.json) {
            println!("{s}");
        }
    }
    if a.follow {
        follow(path, &filter, a.json);
    }
    Ok(())
}

/// Prints what is appended to `path`, from its current end; a file that became shorter (rotated, cleared) is read
/// again from its start.
fn follow(path: &Path, filter: &Filter, json: bool) -> ! {
    let mut at = std::fs::metadata(path).map_or(0, |m| m.len());
    let mut partial = String::new();
    loop {
        std::thread::sleep(FOLLOW_EVERY);
        let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else {
            continue;
        };
        if len < at {
            at = 0;
            partial.clear();
        }
        if len == at {
            continue;
        }
        let Ok(mut f) = std::fs::File::open(path) else {
            continue;
        };
        let mut bytes = Vec::new();
        if f.seek(SeekFrom::Start(at)).is_err() || f.read_to_end(&mut bytes).is_err() {
            continue;
        }
        at += bytes.len() as u64;
        partial.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(end) = partial.find('\n') {
            let raw: String = partial.drain(..=end).collect();
            if let Some(s) = shown(raw.trim_end_matches(['\n', '\r']), filter, json) {
                println!("{s}");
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
                    meta.permissions().mode() & 0o777,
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
    fn doctor_names_a_log_that_is_not_private() {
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
