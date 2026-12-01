//! `devtab log`: where the companion's logs are and what the debug log says. The files are read directly, so this
//! works while the companion is stopped; nothing is sent to it.

use crate::cli::{LogCommand, LogTailArgs};
use devtab_companion_api::admin::Check;
use devtab_companion_api::layout::Layout;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The supervisor's debug log inside `logs/`.
pub const DEBUG_LOG: &str = "devtabd.log";
/// The most rotated files read for a tail (`devtabd.log.1` … `.N`).
const MAX_ROTATED: usize = 64;
/// How often `--follow` looks at the file.
const FOLLOW_EVERY: Duration = Duration::from_millis(500);

pub fn run(layout: &Layout, command: &LogCommand) -> Result<(), String> {
    match command {
        LogCommand::Path => {
            println!("{}", layout.logs().display());
            Ok(())
        }
        LogCommand::Tail(a) => tail(&layout.logs().join(DEBUG_LOG), a),
    }
}

/// `path`, then `path.1`, `path.2`, … that exist: newest first.
pub fn chain(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    for i in 1..=MAX_ROTATED {
        let p = PathBuf::from(format!("{}.{i}", path.display()));
        if !p.is_file() {
            break;
        }
        out.push(p);
    }
    out
}

/// The last `n` lines of a log and its rotated files, oldest first.
pub fn last_lines(path: &Path, n: usize) -> Result<Vec<String>, String> {
    let mut lines: Vec<String> = Vec::new();
    for file in chain(path) {
        if lines.len() >= n {
            break;
        }
        let text = match std::fs::read(&file) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{} cannot be read: {e}", file.display())),
        };
        let mut older: Vec<String> = text.lines().map(str::to_owned).collect();
        let keep = n - lines.len();
        older.drain(..older.len().saturating_sub(keep));
        older.append(&mut lines);
        lines = older;
    }
    Ok(lines)
}

fn tail(path: &Path, a: &LogTailArgs) -> Result<(), String> {
    for line in last_lines(path, a.lines)? {
        println!("{line}");
    }
    if a.follow {
        follow(path);
    }
    Ok(())
}

/// Prints what is appended to `path`, from its current end; a file that became shorter (rotated, cleared) is read
/// again from its start.
fn follow(path: &Path) -> ! {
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
            let line: String = partial.drain(..=end).collect();
            println!("{}", line.trim_end_matches(['\n', '\r']));
        }
    }
}

/// A size as people read it: `512 B`, `3.1 KiB`, `64.0 MiB`.
#[allow(clippy::cast_precision_loss)] // shown with one decimal
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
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

/// What `devtab doctor` says of the logs: where they are and how much they hold, and every file that is not 0600.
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
    let files = files(&dir);
    let total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let mut out = vec![check(
        "ok",
        format!(
            "{shown} ({}, {} files); `devtab log tail` prints the debug log",
            human_size(total),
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

    #[test]
    fn the_last_lines_come_from_the_rotated_files_too_oldest_first() {
        let dir = std::env::temp_dir().join(format!("devtab-log-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join(DEBUG_LOG);
        std::fs::write(dir.join("devtabd.log.2"), "a\nb\n").unwrap();
        std::fs::write(dir.join("devtabd.log.1"), "c\nd\n").unwrap();
        std::fs::write(&log, "e\n").unwrap();
        assert_eq!(last_lines(&log, 2).unwrap(), ["d", "e"]);
        assert_eq!(last_lines(&log, 4).unwrap(), ["b", "c", "d", "e"]);
        assert_eq!(last_lines(&log, 99).unwrap(), ["a", "b", "c", "d", "e"]);
        std::fs::remove_file(&log).unwrap();
        assert_eq!(last_lines(&log, 1).unwrap(), ["d"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(last_lines(&log, 5).unwrap().is_empty());
    }

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(64 * 1024 * 1024), "64.0 MiB");
    }

    #[test]
    fn doctor_names_a_log_that_is_not_private() {
        let home = std::env::temp_dir().join(format!("devtab-log-doctor-{}", std::process::id()));
        let layout = Layout::for_home(&home);
        assert_eq!(doctor_checks(&layout, false)[0].level, "warn");
        std::fs::create_dir_all(layout.logs()).unwrap();
        std::fs::write(layout.logs().join(DEBUG_LOG), "x\n").unwrap();
        std::fs::write(layout.stderr_log(), "").unwrap();
        std::fs::set_permissions(
            layout.logs().join(DEBUG_LOG),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        std::fs::set_permissions(layout.stderr_log(), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let checks = doctor_checks(&layout, false);
        assert_eq!(checks[0].level, "ok");
        assert!(
            checks[0].detail.starts_with("logs/ (2 B, 2 files)"),
            "{}",
            checks[0].detail
        );
        assert_eq!(checks.len(), 2);
        assert!(
            checks[1].detail.starts_with("devtabd.stderr.log has 644"),
            "{}",
            checks[1].detail
        );
        std::fs::remove_dir_all(&home).unwrap();
    }
}
