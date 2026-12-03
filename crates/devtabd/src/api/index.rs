//! What the server's index of a project answers, through the companion's rules — shared by completion
//! (`completion.names`, D66) and navigation (`symbols.*`, D64): which words the index may be asked for, and which
//! declarations may reach the page (inside the root, not under `.git`, not in a file with a secret's name, never an
//! absolute path).

use super::invalid_field;
use crate::policy::paths;
use crate::policy::secrets::SecretNames;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{TextPos, TextRange};
use devtab_server_client::types;
use std::path::Path;

/// How many declarations the server is asked for: its search is fuzzy, and one name may be declared in many files,
/// so the companion asks for more than it gives and keeps what its own rules let through.
pub const SERVER_ASK: u32 = 500;

/// The `limit` of a call: `default` when absent, refused (`invalid-params {field:"limit"}`) outside 1 to `max`.
pub fn limit_of(limit: Option<u32>, default: u32, max: u64) -> Result<usize, ErrorBody> {
    let limit = limit.unwrap_or(default);
    if limit == 0 || u64::from(limit) > max {
        return Err(invalid_field(
            "limit",
            &format!("limit must be between 1 and {max}"),
        ));
    }
    Ok(usize::try_from(limit).unwrap_or(usize::MAX))
}

/// The characters of a word in the languages the index reads (`$` of JavaScript and PHP, `-` of CSS). Never `.`,
/// `:` or `#` inside: the server would read them as "a member of".
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '-')
}

/// A word the index can be asked for: word characters, after at most one leading `.` or `#` — the index keeps a CSS
/// class as `.card` and an id as `#top`, and the server reads a leading one as part of the name.
pub fn is_word(word: &str) -> bool {
    let rest = word.strip_prefix(['.', '#']).unwrap_or(word);
    !rest.is_empty() && rest.chars().all(word_char)
}

/// The file of a declaration as the page may see it: relative to the root, or `None` when it lies outside the root,
/// under `.git`, or has a secret's name.
pub fn declared_in(root: &Path, secrets: &SecretNames, server_path: &str) -> Option<String> {
    let rel = paths::server_path_to_rel(root, server_path)?;
    let secret = rel
        .rsplit('/')
        .next()
        .is_some_and(|leaf| secrets.is_secret(leaf));
    (!secret).then_some(rel)
}

/// A name the server gives that the page may show: no control characters.
pub fn clean_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(paths::is_control)
}

/// A container (or detail) the page may show: not empty, no control characters.
pub fn clean_label(label: Option<String>) -> Option<String> {
    label.filter(|c| !c.is_empty() && !c.chars().any(paths::is_control))
}

/// A range of the server as the contract writes it.
pub fn text_range(r: types::Range) -> TextRange {
    let pos = |p: types::Pos| TextPos {
        line: p.line,
        col: p.col,
    };
    TextRange {
        start: pos(r.start),
        end: pos(r.end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_never_a_member_or_a_path() {
        for ok in [
            "a", "save_all", "$scope", "--gap", "Größe", "x1", ".card", "#top", ".-x",
        ] {
            assert!(is_word(ok), "{ok}");
        }
        for bad in [
            "", ".", "#", "a.b", "A::b", "..x", ".#x", "#.x", "x#", "a b", "a/b", "a\u{1}", "::x",
        ] {
            assert!(!is_word(bad), "{bad}");
        }
    }
}
