//! The shell integration of DevTab.Dev's terminal: scripts that mark each prompt and each command (OSC 133 —
//! `A` a prompt starts, `B` it ends, `C` a command starts, `D;<code>` it ended with that exit code), so that the
//! page can tell when a command finished. The text `devtab shell-integration <shell>` prints for the person's own
//! start file, and the marks the companion adds to the shells it starts itself when the page asks
//! (`terminal.open` with `shellMarks`; `devtabd`'s `terminal::shell_marks`). Each does nothing outside DevTab.Dev's
//! terminal (`TERM_PROGRAM`) and nothing a second time in one shell, and none changes a file.

/// A shell the marks are written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkedShell {
    Bash,
    Zsh,
    Fish,
    /// PowerShell: `pwsh` and Windows PowerShell (`powershell`).
    Pwsh,
}

impl MarkedShell {
    /// Every shell with marks, as `devtab shell-integration` names them.
    pub const ALL: [MarkedShell; 4] = [
        MarkedShell::Bash,
        MarkedShell::Zsh,
        MarkedShell::Fish,
        MarkedShell::Pwsh,
    ];

    /// The name `devtab shell-integration` takes.
    pub fn name(self) -> &'static str {
        match self {
            MarkedShell::Bash => "bash",
            MarkedShell::Zsh => "zsh",
            MarkedShell::Fish => "fish",
            MarkedShell::Pwsh => "pwsh",
        }
    }

    /// The shell of a program's name (its file name without a path and `.exe`, in any case), if it has marks.
    pub fn of_program(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "bash" => Some(MarkedShell::Bash),
            "zsh" => Some(MarkedShell::Zsh),
            "fish" => Some(MarkedShell::Fish),
            "pwsh" | "powershell" => Some(MarkedShell::Pwsh),
            _ => None,
        }
    }

    /// The marks: what the person's start file evaluates, and what the companion's own scripts end with.
    pub fn marks(self) -> &'static str {
        match self {
            MarkedShell::Bash => include_str!("shell_marks/marks.bash"),
            MarkedShell::Zsh => include_str!("shell_marks/marks.zsh"),
            MarkedShell::Fish => include_str!("shell_marks/marks.fish"),
            MarkedShell::Pwsh => include_str!("shell_marks/marks.ps1"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shell_s_marks_check_the_terminal_and_say_each_mark_once_installed() {
        for shell in MarkedShell::ALL {
            let text = shell.marks();
            assert!(text.contains("DevTab.Dev"), "{shell:?}: TERM_PROGRAM");
            assert!(text.contains("__devtab_marks"), "{shell:?}: once");
            for mark in ["133;A", "133;B", "133;C", "133;D;"] {
                assert!(text.contains(mark), "{shell:?}: {mark}");
            }
            assert_eq!(MarkedShell::of_program(shell.name()), Some(shell));
        }
        assert_eq!(
            MarkedShell::of_program("PowerShell"),
            Some(MarkedShell::Pwsh)
        );
        for other in ["sh", "dash", "ksh", "tcsh", "csh", "cmd", "nu"] {
            assert_eq!(MarkedShell::of_program(other), None, "{other}");
        }
    }
}
