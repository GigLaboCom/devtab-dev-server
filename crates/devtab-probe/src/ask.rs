//! Questions to a person: what only eyes can tell (a window came to the front, an entry is in a menu). The tool
//! prepares the step, says where to look and records the answer — "yes", "no" or "skip", and a line of note — in
//! the report. Without a person (tests, CI) the answers come from a file (`--yes-no-from`), or every question is
//! skipped.

use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{BufRead as _, Write as _};
use std::path::Path;

/// A person's verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Yes,
    No,
    Skip,
}

/// An answer with its note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    pub verdict: Verdict,
    pub note: String,
    /// Where it came from: `person`, `file`, `none`.
    pub from: &'static str,
}

impl Answer {
    fn parse(text: &str, from: &'static str) -> Option<Self> {
        let text = text.trim();
        let (word, note) = match text.split_once([':', ' ']) {
            Some((w, n)) => (w, n.trim()),
            None => (text, ""),
        };
        let verdict = match word.to_ascii_lowercase().as_str() {
            "y" | "yes" | "да" | "д" => Verdict::Yes,
            "n" | "no" | "нет" | "н" => Verdict::No,
            "s" | "skip" | "-" | "пропустить" | "п" => Verdict::Skip,
            _ => return None,
        };
        Some(Self {
            verdict,
            note: note.to_owned(),
            from,
        })
    }

    fn skipped(from: &'static str, note: &str) -> Self {
        Self {
            verdict: Verdict::Skip,
            note: note.to_owned(),
            from,
        }
    }
}

/// Who answers.
pub trait Ask {
    /// A yes / no / skip question; `key` names it stably (`<scenario>/<question>`) for answer files.
    fn ask(&mut self, key: &str, question: &str) -> Answer;
    /// Whether a person is there to answer.
    fn interactive(&self) -> bool;
}

/// A person at the terminal.
pub struct Terminal;

impl Ask for Terminal {
    fn ask(&mut self, _key: &str, question: &str) -> Answer {
        let stdin = std::io::stdin();
        loop {
            print!("  ? {question}\n    [y]es / [n]o / [s]kip, then a note if you like: ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            match stdin.lock().read_line(&mut line) {
                Ok(0) | Err(_) => return Answer::skipped("person", "no answer (end of input)"),
                Ok(_) => {
                    if let Some(a) = Answer::parse(&line, "person") {
                        return a;
                    }
                    println!("    please answer y, n or s");
                }
            }
        }
    }

    fn interactive(&self) -> bool {
        true
    }
}

/// Answers from a file: a TOML table `[answers]` of `"<scenario>/<question>" = "yes: a note"`. A question the file
/// does not name is skipped.
pub struct FromFile {
    answers: BTreeMap<String, String>,
    /// The keys asked, in order (the tests check them).
    pub asked: Vec<String>,
}

#[derive(serde::Deserialize)]
struct AnswerFile {
    #[serde(default)]
    answers: BTreeMap<String, String>,
}

impl FromFile {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let file: AnswerFile = toml::from_str(text).map_err(|e| e.to_string())?;
        for (k, v) in &file.answers {
            if Answer::parse(v, "file").is_none() {
                return Err(format!("the answer to {k} is not yes, no or skip: {v}"));
            }
        }
        Ok(Self {
            answers: file.answers,
            asked: Vec::new(),
        })
    }
}

impl Ask for FromFile {
    fn ask(&mut self, key: &str, question: &str) -> Answer {
        self.asked.push(key.to_owned());
        println!("  ? {question} [{key}]");
        let a = self
            .answers
            .get(key)
            .and_then(|v| Answer::parse(v, "file"))
            .unwrap_or_else(|| {
                Answer::skipped("file", "the answer file does not name this question")
            });
        println!(
            "    {:?} (from the file){}",
            a.verdict,
            if a.note.is_empty() {
                String::new()
            } else {
                format!(": {}", a.note)
            }
        );
        a
    }

    fn interactive(&self) -> bool {
        false
    }
}

/// Nobody: every question is skipped.
pub struct Nobody;

impl Ask for Nobody {
    fn ask(&mut self, key: &str, _question: &str) -> Answer {
        Answer::skipped(
            "none",
            &format!("no person to ask ({key}); run in a terminal or give --yes-no-from"),
        )
    }

    fn interactive(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_parse_with_notes() {
        assert_eq!(Answer::parse("y", "person").unwrap().verdict, Verdict::Yes);
        let a = Answer::parse("no: the window stayed behind", "file").unwrap();
        assert_eq!(
            (a.verdict, a.note.as_str()),
            (Verdict::No, "the window stayed behind")
        );
        assert_eq!(
            Answer::parse("skip", "file").unwrap().verdict,
            Verdict::Skip
        );
        assert!(Answer::parse("maybe", "file").is_none());
    }

    #[test]
    fn a_file_answers_what_it_names_and_skips_the_rest() {
        let mut f = FromFile::parse("[answers]\n\"focus/front\" = \"yes: at once\"\n").unwrap();
        assert_eq!(f.ask("focus/front", "q").verdict, Verdict::Yes);
        assert_eq!(f.ask("focus/keys", "q").verdict, Verdict::Skip);
        assert_eq!(f.asked, ["focus/front", "focus/keys"]);
        assert!(FromFile::parse("[answers]\nx = \"perhaps\"\n").is_err());
    }
}
