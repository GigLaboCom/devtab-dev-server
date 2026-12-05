//! The terminal side of a confirmation (§3.3, S2). Whether a raise needs the person is decided by the supervisor,
//! not here — `devtab` is a client like any other process. When the supervisor asks, `devtab` prints its question
//! on stderr and sends back the line the person types; the supervisor compares it with the folder's name. Without
//! a terminal, `devtab` says so in its request and the supervisor refuses instead of asking.

use std::io::{BufRead as _, IsTerminal as _, Write as _};

/// Whether `devtab` can ask the person: its input and its error output are terminals.
pub fn has_terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Prints a question on stderr and reads one line (`None` at the end of input).
pub fn read_line(prompt: &str) -> Option<String> {
    let mut err = std::io::stderr();
    let _ = write!(err, "{prompt}");
    let _ = err.flush();
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_owned()),
    }
}

/// The supervisor's question: its lines, then the line typed (empty at the end of input).
pub fn ask(lines: &[String], answer: &str) -> String {
    let mut err = std::io::stderr();
    let _ = writeln!(err);
    let (prompt, body) = lines
        .split_last()
        .map_or((String::new(), lines), |(last, rest)| (last.clone(), rest));
    for line in body {
        let _ = writeln!(err, "{line}");
    }
    let typed = read_line(&format!("{prompt} ")).unwrap_or_default();
    if typed.trim() != answer {
        let _ = writeln!(err, "Not confirmed.");
    }
    typed
}

/// A `displayPath` as a word of a command for a terminal of this system (`~/…` on unix, the whole path on
/// Windows); `<folder>` when it cannot be written for its shells.
pub fn path_word(layout: &devtab_companion_api::layout::Layout, display: &str) -> String {
    devtab_companion_api::command::Form::HERE
        .display_path(&layout.home, display)
        .unwrap_or_else(|| "<folder>".to_owned())
}
