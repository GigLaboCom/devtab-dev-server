//! Commands for the person to run in a terminal of this computer, as the programs write them in their answers
//! (`command` of an error, the "To undo" lines of `devtab`). The shells differ, so there is one form per system:
//!
//! - **unix** (bash, zsh, fish, sh): a word that needs it is single-quoted, a quote inside written `'\''`; a path in
//!   the home folder is written `~/…`, `~/` outside the quotes.
//! - **Windows** (cmd, Windows PowerShell 5.1, PowerShell 7): a word that needs it is double-quoted; a path is the
//!   whole path, since neither cmd nor PowerShell turns `~` into the home folder for another program. A word with a
//!   `"` cannot be written safely in both: then there is no command (`None`).
//!
//! git runs in a folder as `git -C <folder> …`, which every one of these shells takes the same way. `devtab` acts on
//! the folder it runs in (a folder of the person's own, so it asks no typed confirmation), so its commands still go
//! there first: `cd <folder> && devtab …`, on Windows `pushd "<folder>" && devtab …` (`pushd` also changes the drive in
//! cmd; Windows PowerShell 5.1 has no `&&` and refuses the line whole, running nothing).

use std::path::Path;

/// How the shells of a system take a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Unix,
    Windows,
}

/// One word of a command: the program's own, written as it is, or a value (a name, a path), quoted when it needs
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg<'a> {
    /// The program's own word (`git`, `--ff-only`, a placeholder such as `URL`): never quoted.
    Word(&'a str),
    /// A value: as it is when nothing in it needs quoting, else quoted.
    Value(&'a str),
}

impl Form {
    /// The form of the system these programs were built for.
    pub const HERE: Form = if cfg!(windows) {
        Form::Windows
    } else {
        Form::Unix
    };

    /// A value as a word of this form's shells; `None` when it cannot be one (a `"` on Windows).
    pub fn word(self, value: &str) -> Option<String> {
        match self {
            Form::Unix => {
                let plain = !value.is_empty()
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_./-+@%:,".contains(c));
                Some(if plain {
                    value.to_owned()
                } else {
                    format!("'{}'", value.replace('\'', "'\\''"))
                })
            }
            Form::Windows => {
                if value.contains('"') {
                    return None;
                }
                let plain = !value.is_empty()
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_./\\-:".contains(c));
                Some(if plain {
                    value.to_owned()
                } else {
                    format!("\"{value}\"")
                })
            }
        }
    }

    /// A folder or a file of this computer as a word: on unix `~/…` when it is in `home`, on Windows the whole path.
    pub fn path(self, home: &Path, path: &Path) -> Option<String> {
        match self {
            Form::Unix => match path.strip_prefix(home) {
                Ok(rest) if rest.as_os_str().is_empty() => Some("~".to_owned()),
                Ok(rest) => {
                    let rest = rest.to_string_lossy();
                    Some(format!("~/{}", self.word(&rest)?))
                }
                Err(_) => self.word(&path.to_string_lossy()),
            },
            Form::Windows => self.word(&path.to_string_lossy()),
        }
    }

    /// [`Form::path`] of a `displayPath` (`~`, `~/…` with `/`, or a whole path), as the programs answer one another.
    pub fn display_path(self, home: &Path, display: &str) -> Option<String> {
        match self {
            Form::Unix => {
                let path = match display.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None if display == "~" => home.to_path_buf(),
                    None => Path::new(display).to_path_buf(),
                };
                self.path(home, &path)
            }
            // Joined as text: the form is also built, and tested, away from Windows.
            Form::Windows => {
                let home = home.to_string_lossy();
                let whole = match display.strip_prefix("~/") {
                    Some(rest) => format!(
                        "{}\\{}",
                        home.trim_end_matches('\\'),
                        rest.replace('/', "\\")
                    ),
                    None if display == "~" => home.into_owned(),
                    None => display.to_owned(),
                };
                self.word(&whole)
            }
        }
    }

    /// The words joined, each value quoted; `None` when one cannot be a word.
    pub fn command(self, args: &[Arg<'_>]) -> Option<String> {
        let mut words = Vec::with_capacity(args.len());
        for arg in args {
            words.push(match arg {
                Arg::Word(w) => (*w).to_owned(),
                Arg::Value(v) => self.word(v)?,
            });
        }
        Some(words.join(" "))
    }
}

/// The commands for one folder of this computer: git's with `git -C`, `devtab`'s after going there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFolder {
    form: Form,
    /// The folder as a word; `None` when it cannot be one.
    folder: Option<String>,
}

impl InFolder {
    pub fn new(form: Form, home: &Path, folder: &Path) -> Self {
        Self {
            form,
            folder: form.path(home, folder),
        }
    }

    /// The folder in this system's form.
    pub fn here(home: &Path, folder: &Path) -> Self {
        Self::new(Form::HERE, home, folder)
    }

    pub fn form(&self) -> Form {
        self.form
    }

    /// `git -C <folder> <args>`.
    pub fn git(&self, args: &[Arg<'_>]) -> Option<String> {
        let folder = self.folder.as_deref()?;
        let rest = self.form.command(args)?;
        Some(format!("git -C {folder} {rest}"))
    }

    /// `devtab <args>` run in the folder: `cd <folder> && devtab …`; on Windows `pushd "<folder>" && devtab …`.
    pub fn devtab(&self, args: &[Arg<'_>]) -> Option<String> {
        let folder = self.folder.as_deref()?;
        let rest = self.form.command(args)?;
        let go = match self.form {
            Form::Unix => "cd",
            Form::Windows => "pushd",
        };
        Some(format!("{go} {folder} && devtab {rest}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Arg::{Value, Word};

    #[test]
    fn unix_words_are_single_quoted_with_a_quote_written_out() {
        let u = Form::Unix;
        assert_eq!(u.word("main").as_deref(), Some("main"));
        assert_eq!(u.word("feature/nav-2").as_deref(), Some("feature/nav-2"));
        assert_eq!(u.word("a b").as_deref(), Some("'a b'"));
        assert_eq!(u.word("it's").as_deref(), Some("'it'\\''s'"));
        assert_eq!(u.word("say \"hi\"").as_deref(), Some("'say \"hi\"'"));
        assert_eq!(u.word("$HOME").as_deref(), Some("'$HOME'"));
        assert_eq!(u.word("*.env").as_deref(), Some("'*.env'"));
        // A value is never a path to expand: a name starting with `~/` is quoted whole.
        assert_eq!(u.word("~/x").as_deref(), Some("'~/x'"));
        assert_eq!(u.word("").as_deref(), Some("''"));
    }

    #[test]
    fn windows_words_are_double_quoted_and_a_double_quote_gives_none() {
        let w = Form::Windows;
        assert_eq!(w.word("main").as_deref(), Some("main"));
        assert_eq!(w.word(r"D:\work\app").as_deref(), Some(r"D:\work\app"));
        assert_eq!(
            w.word(r"C:\Users\Anna Lee\my app").as_deref(),
            Some(r#""C:\Users\Anna Lee\my app""#)
        );
        assert_eq!(w.word("it's").as_deref(), Some("\"it's\""));
        assert_eq!(w.word("a,b").as_deref(), Some("\"a,b\""));
        assert_eq!(w.word("@x").as_deref(), Some("\"@x\""));
        assert_eq!(w.word("say \"hi\""), None);
        assert_eq!(w.word("\""), None);
        assert_eq!(w.word("").as_deref(), Some("\"\""));
    }

    #[test]
    fn unix_paths_in_the_home_folder_keep_the_tilde_outside_the_quotes() {
        let u = Form::Unix;
        let home = Path::new("/h");
        assert_eq!(u.path(home, home).as_deref(), Some("~"));
        assert_eq!(
            u.path(home, Path::new("/h/work/app")).as_deref(),
            Some("~/work/app")
        );
        assert_eq!(
            u.path(home, Path::new("/h/my work/app")).as_deref(),
            Some("~/'my work/app'")
        );
        assert_eq!(
            u.path(home, Path::new("/opt/it's")).as_deref(),
            Some("'/opt/it'\\''s'")
        );
        assert_eq!(u.path(home, Path::new("/hx")).as_deref(), Some("/hx"));
        assert_eq!(
            u.display_path(home, "~/my work").as_deref(),
            Some("~/'my work'")
        );
        assert_eq!(u.display_path(home, "~").as_deref(), Some("~"));
        assert_eq!(u.display_path(home, "/srv/x").as_deref(), Some("/srv/x"));
    }

    #[test]
    fn windows_paths_are_whole_and_double_quoted() {
        let w = Form::Windows;
        // Built on any system: the home folder and the path as Windows would give them.
        let home = Path::new(r"C:\Users\Anna");
        assert_eq!(
            w.path(home, Path::new(r"C:\Users\Anna\work\app"))
                .as_deref(),
            Some(r"C:\Users\Anna\work\app")
        );
        assert_eq!(
            w.path(home, Path::new(r"D:\my work\app")).as_deref(),
            Some(r#""D:\my work\app""#)
        );
        assert_eq!(w.path(home, Path::new("D:\\a\"b")), None);
        assert_eq!(
            w.display_path(home, "~/work/my app").as_deref(),
            w.word(&format!(r"{}\work\my app", home.display()))
                .as_deref()
        );
        assert_eq!(w.display_path(home, r"D:\x").as_deref(), Some(r"D:\x"));
    }

    #[test]
    fn git_runs_with_dash_c_and_devtab_goes_to_the_folder_first() {
        let home = Path::new("/h");
        let unix = InFolder::new(Form::Unix, home, Path::new("/h/my repo/docs"));
        assert_eq!(
            unix.git(&[Word("pull"), Word("--ff-only")]).as_deref(),
            Some("git -C ~/'my repo/docs' pull --ff-only")
        );
        assert_eq!(
            unix.git(&[Word("switch"), Value("it's")]).as_deref(),
            Some("git -C ~/'my repo/docs' switch 'it'\\''s'")
        );
        assert_eq!(
            unix.devtab(&[Word("push-allow"), Value("origin")])
                .as_deref(),
            Some("cd ~/'my repo/docs' && devtab push-allow origin")
        );

        let home = Path::new(r"C:\Users\Anna");
        let windows = InFolder::new(Form::Windows, home, Path::new(r"D:\my repo\docs"));
        assert_eq!(
            windows.git(&[Word("pull"), Word("--ff-only")]).as_deref(),
            Some(r#"git -C "D:\my repo\docs" pull --ff-only"#)
        );
        assert_eq!(
            windows.git(&[Word("switch"), Value("it's")]).as_deref(),
            Some(r#"git -C "D:\my repo\docs" switch "it's""#)
        );
        assert_eq!(
            windows.git(&[Word("switch"), Value("a\"b")]),
            None,
            "a value that cannot be quoted: no command"
        );
        assert_eq!(
            windows
                .devtab(&[Word("push-allow"), Value("origin")])
                .as_deref(),
            Some(r#"pushd "D:\my repo\docs" && devtab push-allow origin"#)
        );
        let quoted_folder = InFolder::new(Form::Windows, home, Path::new("D:\\a\"b"));
        assert_eq!(quoted_folder.git(&[Word("status")]), None);
        assert_eq!(quoted_folder.devtab(&[Word("add")]), None);
    }

    #[test]
    fn a_command_without_a_folder_joins_its_words() {
        assert_eq!(
            Form::Unix
                .command(&[Word("devtab"), Word("secrets"), Value("*.pem")])
                .as_deref(),
            Some("devtab secrets '*.pem'")
        );
        assert_eq!(
            Form::Windows
                .command(&[Word("devtab"), Word("secrets"), Value("*.pem")])
                .as_deref(),
            Some("devtab secrets \"*.pem\"")
        );
        assert_eq!(Form::Windows.command(&[Value("\"")]), None);
    }

    #[test]
    fn here_is_the_system_s_form() {
        assert_eq!(
            Form::HERE,
            if cfg!(windows) {
                Form::Windows
            } else {
                Form::Unix
            }
        );
    }
}
