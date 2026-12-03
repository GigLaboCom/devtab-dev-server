//! Completion (D66, level 2): `completion.names` — names of the project that continue the word being typed, from
//! the server's index (`find_symbols`, parsed out of the files: nothing of the project runs); `completion.paths` —
//! the entries of a folder of the project that continue a path being typed, through the companion's own listing
//! (`fs_read_dir`, the rules of `tree.list`), never the server's `path_completions`, which looks outside the
//! project (`..`, `/`) and lists secrets. Both read, in any project; their token comes from their own budget
//! (`limits.completionsPerSecond`), and a success leaves no line in the journal (a refusal does).

use super::{Call, invalid_field, params, to_value};
use crate::policy::fold::is_git;
use crate::policy::paths::{self, link_stays_inside, not_found};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{
    CompletionNames, CompletionNamesParams, CompletionPaths, CompletionPathsParams, NameItem,
    PathItem, PathItemKind, SymbolKind,
};
use devtab_server_client::Command;
use devtab_server_client::types::{DirEntry, IndexStatus, SymbolMatch};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

/// How many declarations the server is asked for: its search is fuzzy, and one name may be declared in many files,
/// so the companion asks for more than it offers and keeps what continues the prefix, once per name.
pub const SERVER_ASK: u32 = 500;

/// The items of an answer when the page names no `limit`.
pub const DEFAULT_LIMIT: u32 = 50;

/// The characters of a prefix of `completion.names`: those of a word in the languages the index reads (`$` of
/// JavaScript and PHP, `-` of CSS). Never `.`, `:` or `#` inside: the server would read them as "a member of".
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '-')
}

/// A prefix the index can be asked for: word characters, after at most one leading `.` or `#` — the index keeps a
/// CSS class as `.card` and an id as `#top`, and the server reads a leading one as part of the name.
fn is_prefix(prefix: &str) -> bool {
    let word = prefix.strip_prefix(['.', '#']).unwrap_or(prefix);
    !word.is_empty() && word.chars().all(word_char)
}

fn limit_of(limit: Option<u32>, limits: &Limits) -> Result<usize, ErrorBody> {
    let max = limits.max_completion_items;
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || u64::from(limit) > max {
        return Err(invalid_field(
            "limit",
            &format!("limit must be between 1 and {max}"),
        ));
    }
    Ok(usize::try_from(limit).unwrap_or(usize::MAX))
}

pub fn names(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    call.journal_skip();
    let p: CompletionNamesParams = params(raw)?;
    let limits = &call.sup.limits;
    let chars = p.prefix.chars().count();
    if chars as u64 > limits.max_completion_prefix_chars || !is_prefix(&p.prefix) {
        return Err(invalid_field(
            "prefix",
            &format!(
                "the prefix must be 1 to {} letters, digits, _, $ or -, after at most one leading . or #",
                limits.max_completion_prefix_chars
            ),
        ));
    }
    let limit = limit_of(p.limit, limits)?;
    let own = p
        .path
        .as_deref()
        .map(|raw| paths::parse(raw, limits))
        .transpose()?
        .map(|rel| rel.as_api());
    let project = call.project()?;
    // The state first: an index that finished between the two answers is still reported as not complete.
    let status: IndexStatus = call.invoke_as(&Command::IndexStatus)?;
    let found: Vec<SymbolMatch> = call.invoke_as(&Command::FindSymbols {
        query: p.prefix.clone(),
        limit: SERVER_ASK,
    })?;
    let asked_all = found.len() < SERVER_ASK as usize;
    let secrets = call.sup.secret_names();
    let lower = p.prefix.to_lowercase();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for m in found {
        if m.name.chars().count() <= chars
            || !m.name.to_lowercase().starts_with(&lower)
            || m.name.chars().any(paths::is_control)
        {
            continue;
        }
        // Inside the project and not under `.git`, or not at all; never from a secret file.
        let Some(rel) = paths::server_path_to_rel(&project.root, &m.path) else {
            continue;
        };
        if own.as_deref() == Some(rel.as_str())
            || rel
                .rsplit('/')
                .next()
                .is_some_and(|leaf| secrets.is_secret(leaf))
        {
            continue;
        }
        if !seen.insert(m.name.clone()) {
            continue;
        }
        items.push(NameItem {
            name: m.name,
            kind: SymbolKind::from_server(&m.kind),
            container: m
                .container
                .filter(|c| !c.is_empty() && !c.chars().any(paths::is_control)),
            path: rel,
        });
    }
    let complete = !status.indexing && asked_all && items.len() <= limit;
    items.truncate(limit);
    to_value(&CompletionNames { items, complete })
}

/// The folder a typed path names from `base` (segments from the root): `.` and empty segments dropped, `..` going
/// up; `None` when it would go above the root.
fn walk(base: &[String], typed: &str) -> Option<Vec<String>> {
    let mut dir = base.to_vec();
    for seg in typed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                dir.pop()?;
            }
            name => dir.push(name.to_owned()),
        }
    }
    Some(dir)
}

pub fn paths(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    call.journal_skip();
    let p: CompletionPathsParams = params(raw)?;
    let limits = &call.sup.limits;
    if p.prefix.len() as u64 > limits.max_path_bytes
        || p.prefix.chars().any(paths::is_control)
        || p.prefix.contains('\\')
    {
        return Err(invalid_field(
            "prefix",
            "the prefix must be a path with / as separator, without control characters, not too long",
        ));
    }
    let limit = limit_of(p.limit, limits)?;
    let project = call.project()?;
    let from = paths::parse(&p.from, limits)?;
    let Some((_, folder)) = from.segments().split_last() else {
        return Err(invalid_field(
            "from",
            "from must name a file of the project",
        ));
    };
    let folder = folder.to_vec();
    // The folder of `from` must be a folder of the project (the file itself may be new).
    let from_dir = paths::resolve(&project.root, &paths::parse(&folder.join("/"), limits)?)?;
    if !from_dir.abs.as_path().is_dir() {
        return Err(not_found());
    }
    let (typed_dir, last) = p.prefix.rsplit_once('/').unwrap_or(("", p.prefix.as_str()));
    let mut bases: Vec<Vec<String>> = Vec::new();
    if p.prefix.starts_with('/') {
        bases.push(Vec::new());
    } else {
        bases.push(folder);
        // `img/a.png` may be served from the root; never `./` or `../`.
        if !p.prefix.starts_with('.') {
            bases.push(Vec::new());
        }
    }
    let dots = last.starts_with('.');
    let wanted = last.to_lowercase();
    let secrets = call.sup.secret_names();
    let mut listed = HashSet::new();
    let mut seen = HashSet::new();
    let mut items: Vec<PathItem> = Vec::new();
    for base in bases {
        // Every folder passes the rules of every path from the page: inside the root after canonicalisation, no
        // `.git` segment, no name the system cannot hold. One that does not is simply not listed.
        let Some(dir) = walk(&base, typed_dir) else {
            continue;
        };
        let Ok(rel) = paths::parse(&dir.join("/"), limits) else {
            continue;
        };
        let Ok(resolved) = paths::resolve(&project.root, &rel) else {
            continue;
        };
        if !resolved.abs.as_path().is_dir() || !listed.insert(resolved.canonical_rel.clone()) {
            continue;
        }
        let entries: Vec<DirEntry> = call.invoke_as(&Command::FsReadDir {
            path: resolved.abs.clone(),
        })?;
        for e in entries {
            let Some(item) = entry(&project.root, resolved.abs.as_path(), &e, dots, &secrets)
            else {
                continue;
            };
            if item.name.to_lowercase().starts_with(&wanted) && seen.insert(item.name.clone()) {
                items.push(item);
            }
        }
    }
    items.sort_by(|a, b| {
        (b.kind == PathItemKind::Dir)
            .cmp(&(a.kind == PathItemKind::Dir))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    let complete = items.len() <= limit;
    items.truncate(limit);
    to_value(&CompletionPaths { items, complete })
}

/// One entry of a listed folder as `completion.paths` offers it, or `None`: `.git` in any spelling, a name no path
/// can carry, an entry the server reports outside the folder, a dot name unless asked for, a symlink out of the
/// project (or into `.git`), a secret (a symlink's target too).
fn entry(
    root: &Path,
    dir: &Path,
    e: &DirEntry,
    dots: bool,
    secrets: &crate::policy::secrets::SecretNames,
) -> Option<PathItem> {
    if is_git(&e.name)
        || e.name.is_empty()
        || e.name.contains('/')
        || e.name
            .chars()
            .any(|c| paths::is_control(c) || c == '\u{FFFD}')
    {
        return None;
    }
    let full = dir.join(&e.name);
    if Path::new(&e.path) != full {
        return None;
    }
    if (e.name.starts_with('.') || e.hidden) && !dots {
        return None;
    }
    let kind = match e.kind.as_str() {
        "file" => PathItemKind::File,
        "dir" => PathItemKind::Dir,
        "symlink" => {
            if !link_stays_inside(root, &full) {
                return None;
            }
            let target = devtab_companion_api::platform::canonicalize(&full).ok()?;
            if target.is_dir() {
                PathItemKind::Dir
            } else {
                let leaf = target.file_name()?.to_str()?;
                if secrets.is_secret(leaf) {
                    return None;
                }
                PathItemKind::File
            }
        }
        _ => return None,
    };
    if kind == PathItemKind::File && secrets.is_secret(&e.name) {
        return None;
    }
    Some(PathItem {
        name: e.name.clone(),
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_path_walks_from_its_base_and_never_above_the_root() {
        let base = vec!["web".to_owned(), "pages".to_owned()];
        assert_eq!(walk(&base, ""), Some(base.clone()));
        assert_eq!(
            walk(&base, "./css"),
            Some(vec!["web".into(), "pages".into(), "css".into()])
        );
        assert_eq!(
            walk(&base, "../img"),
            Some(vec!["web".into(), "img".into()])
        );
        assert_eq!(walk(&base, "..//./.."), Some(vec![]));
        assert_eq!(walk(&base, "../../.."), None);
        assert_eq!(walk(&[], "/src"), Some(vec!["src".into()]));
        assert_eq!(walk(&[], ".."), None);
    }

    #[test]
    fn a_prefix_is_a_word_never_a_member_or_a_path() {
        for ok in [
            "a", "save_all", "$scope", "--gap", "Größe", "x1", ".card", "#top", ".-x",
        ] {
            assert!(is_prefix(ok), "{ok}");
        }
        for bad in [
            "", ".", "#", "a.b", "A::b", "..x", ".#x", "#.x", "x#", "a b", "a/b", "a\u{1}", "::x",
        ] {
            assert!(!is_prefix(bad), "{bad}");
        }
    }
}
