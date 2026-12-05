//! A test's clock in a file, for the debug builds of `devtabd`, `devtab-host` and `devtab` (`devtab run`'s waits after
//! the program's end) when `DEVTAB_TEST_CLOCK` names one (an absolute path): the tests that run the real programs move
//! their time themselves instead of waiting for it.
//! The file holds one line:
//!
//! - `<ms>` — the time is that, milliseconds since the Unix epoch, and stays there until the file says otherwise;
//! - `+<ms>` — the system clock, that many milliseconds ahead;
//! - nothing, or no file — the system clock.
//!
//! The test writes the file whole ([`write`]: a new file renamed over it) and never moves the time back. A release
//! build never reads it.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The variable that names the file.
pub const VAR: &str = "DEVTAB_TEST_CLOCK";

/// The system clock, in milliseconds since the Unix epoch.
pub fn system_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The time a clock's file holding `text` gives, `system_ms` being the system clock's.
pub fn time_in(text: &str, system_ms: u64) -> u64 {
    let text = text.trim();
    if let Some(ahead) = text.strip_prefix('+') {
        return ahead
            .parse::<u64>()
            .map_or(system_ms, |a| system_ms.saturating_add(a));
    }
    text.parse().unwrap_or(system_ms)
}

/// The time the clock's file at `path` gives now.
pub fn read(path: &Path) -> u64 {
    time_in(
        &std::fs::read_to_string(path).unwrap_or_default(),
        system_ms(),
    )
}

/// The file a debug build was given in `value` (the variable's value): only an absolute path counts.
pub fn file_of(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Writes the clock's file whole: `text` into a file next to it, renamed over it.
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let mut next = path.as_os_str().to_owned();
    next.push(".next");
    std::fs::write(&next, text)?;
    std::fs::rename(&next, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_gives_a_still_time_or_the_system_s_ahead() {
        assert_eq!(time_in("1700000000000\n", 5), 1_700_000_000_000);
        assert_eq!(time_in("+2500", 1000), 3500);
        assert_eq!(time_in("", 1000), 1000);
        assert_eq!(time_in("not a time", 1000), 1000);
        assert_eq!(time_in("+not", 1000), 1000);
    }
}
