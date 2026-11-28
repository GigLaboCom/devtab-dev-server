//! `tree.list` (§4.6): one folder's entries through `fs_read_dir`. `.git` in any spelling is left out; a symlink
//! is a leaf marked `inside` or `outside` (out of the project, into `.git`, or nowhere) and never followed here;
//! secrets and files that run code are marked.

use super::{Call, internal, params, to_value};
use crate::policy::fold::is_git;
use crate::policy::paths::{self, link_stays_inside, not_found};
use crate::policy::secrets::is_secret;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{EntryKind, LinkKind, PathParams, TreeEntry, TreeList};
use devtab_server_client::types::DirEntry;
use devtab_server_client::{AbsPath, Command};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let project = call.project()?;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    let resolved = paths::resolve(&project.root, &rel)?;
    if !resolved.abs.as_path().is_dir() {
        return Err(not_found());
    }
    let entries: Vec<DirEntry> = call.invoke_as(&Command::FsReadDir {
        path: resolved.abs.clone(),
    })?;
    let max = usize::try_from(call.sup.limits.max_tree_entries).unwrap_or(5000);
    // Files that run code: the write policy's own classification (rule 6), `core.hooksPath` included.
    let rules = super::files_write::rules(call, project);
    let mut out = Vec::new();
    let mut skipped = 0u32;
    let mut truncated = false;
    for e in entries {
        if is_git(&e.name) {
            continue;
        }
        if e.name.is_empty()
            || e.name.contains('/')
            || e.name
                .chars()
                .any(|c| paths::is_control(c) || c == '\u{FFFD}')
        {
            skipped += 1;
            continue;
        }
        // The server's path must be the folder's own entry; anything else is not shown.
        let full = resolved.abs.as_path().join(&e.name);
        if Path::new(&e.path) != full {
            skipped += 1;
            continue;
        }
        let (kind, link) = match e.kind.as_str() {
            "file" => (EntryKind::File, None),
            "dir" => (EntryKind::Dir, None),
            "symlink" => {
                let inside = link_stays_inside(&project.root, &full);
                (
                    EntryKind::Symlink,
                    Some(if inside {
                        LinkKind::Inside
                    } else {
                        LinkKind::Outside
                    }),
                )
            }
            _ => continue,
        };
        if out.len() >= max {
            truncated = true;
            break;
        }
        let canonical_child = if resolved.canonical_rel.is_empty() {
            e.name.clone()
        } else {
            format!("{}/{}", resolved.canonical_rel, e.name)
        };
        out.push(TreeEntry {
            path: rel.join(&e.name),
            kind,
            size: e.size,
            mtime_ms: e.mtime_ms,
            ignored: e.ignored,
            hidden: e.hidden,
            link,
            protected: rules.marked(&canonical_child).is_some(),
            secret: kind != EntryKind::Dir && is_secret(&e.name),
            name: e.name,
        });
    }
    to_value(&TreeList {
        entries: out,
        truncated,
        skipped_names: skipped,
    })
}

/// Whether files are ignored by git, answered from `fs_read_dir` of their folders (cached per call).
pub struct IgnoredLookup<'a> {
    call: &'a Call,
    root: PathBuf,
    folders: HashMap<String, HashMap<String, bool>>,
}

impl<'a> IgnoredLookup<'a> {
    pub fn new(call: &'a Call) -> Result<Self, ErrorBody> {
        Ok(Self {
            call,
            root: call.project()?.root.clone(),
            folders: HashMap::new(),
        })
    }

    /// Whether the project-relative file `rel` is ignored (a folder that cannot be listed counts as not ignored).
    pub fn ignored(&mut self, rel: &str) -> bool {
        let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
        if !self.folders.contains_key(folder) {
            let listing = self.list(folder).unwrap_or_default();
            self.folders.insert(folder.to_owned(), listing);
        }
        self.folders
            .get(folder)
            .and_then(|m| m.get(name))
            .copied()
            .unwrap_or(false)
    }

    fn list(&self, folder: &str) -> Result<HashMap<String, bool>, ErrorBody> {
        let path = if folder.is_empty() {
            self.root.clone()
        } else {
            self.root.join(folder)
        };
        let abs = AbsPath::new(path).ok_or_else(internal)?;
        let entries: Vec<DirEntry> = self.call.invoke_as(&Command::FsReadDir { path: abs })?;
        Ok(entries.into_iter().map(|e| (e.name, e.ignored)).collect())
    }
}
