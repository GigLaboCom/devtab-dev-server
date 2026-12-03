//! Navigation by name (D64, way 1): `symbols.find` — where a name is declared, from the server's index of the
//! project (`find_symbols`, parsed out of the files: nothing of the project runs); `symbols.outline` — the
//! declarations of one file, from its syntax (`doc_outline` on a document opened and closed as `file.read` does;
//! the server is restricted, so no language server answers); `symbols.status` — the state of the index
//! (`index_status`; the event `symbols.changed` comes from the server's `indexState`, `api::events`). All read, in any
//! project, from the budget of the reads. What the page may not read never shows: a declaration outside the root,
//! under `.git` or in a file with a secret's name (`api::index`).

use super::files::{binary, with_disk_doc};
use super::index::{self, SERVER_ASK, clean_label, clean_name, declared_in, is_word, text_range};
use super::{Call, invalid_field, params, to_value};
use crate::policy::paths::{self, not_found};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    OutlineItem, PathParams, ProjectParams, SymbolItem, SymbolKind, SymbolsFindParams,
    SymbolsFound, SymbolsOutline, SymbolsStatus, Visibility,
};
use devtab_server_client::Command;
use devtab_server_client::types::{self, IndexStatus, SymbolMatch};
use serde_json::Value;

/// The items of a `symbols.find` answer when the page names no `limit`.
pub const DEFAULT_LIMIT: u32 = 50;

fn status_of(s: IndexStatus) -> SymbolsStatus {
    SymbolsStatus {
        indexing: s.indexing,
        files: s.files,
        symbols: s.symbols,
    }
}

pub fn find(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: SymbolsFindParams = params(raw)?;
    let limits = &call.sup.limits;
    if p.name.chars().count() as u64 > limits.max_symbol_name_chars || !is_word(&p.name) {
        return Err(invalid_field(
            "name",
            &format!(
                "the name must be 1 to {} letters, digits, _, $ or -, after at most one leading . or #",
                limits.max_symbol_name_chars
            ),
        ));
    }
    if p.kinds.as_ref().is_some_and(Vec::is_empty) {
        return Err(invalid_field("kinds", "kinds must name at least one kind"));
    }
    let limit = index::limit_of(p.limit, DEFAULT_LIMIT, limits.max_symbol_items)?;
    let exact = p.exact.unwrap_or(true);
    let project = call.project()?;
    // The state first: an index that finished between the two answers is still reported as building.
    let status: IndexStatus = call.invoke_as(&Command::IndexStatus)?;
    let found: Vec<SymbolMatch> = call.invoke_as(&Command::FindSymbols {
        query: p.name.clone(),
        limit: SERVER_ASK,
    })?;
    let asked_all = found.len() < SERVER_ASK as usize;
    let secrets = call.sup.secret_names();
    let mut items = Vec::new();
    for m in found {
        if (exact && m.name != p.name) || !clean_name(&m.name) {
            continue;
        }
        let kind = SymbolKind::from_server(&m.kind);
        if p.kinds.as_ref().is_some_and(|k| !k.contains(&kind)) {
            continue;
        }
        let Some(rel) = declared_in(&project.root, &secrets, &m.path) else {
            continue;
        };
        items.push(SymbolItem {
            name: m.name,
            kind,
            container: clean_label(m.container),
            path: rel,
            range: text_range(m.range),
        });
    }
    let complete = !status.indexing && asked_all && items.len() <= limit;
    items.truncate(limit);
    to_value(&SymbolsFound {
        items,
        indexing: status.indexing,
        complete,
    })
}

/// The server's outline as the contract writes it, at most `budget` nodes in all, depth first in order; `false`
/// when something was cut.
fn outline_items(from: Vec<types::OutlineItem>, budget: &mut usize) -> (Vec<OutlineItem>, bool) {
    let mut out = Vec::new();
    let mut whole = true;
    for item in from {
        if !clean_name(&item.name) {
            continue;
        }
        if *budget == 0 {
            return (out, false);
        }
        *budget -= 1;
        let (children, all) = outline_items(item.children, budget);
        whole &= all;
        out.push(OutlineItem {
            name: item.name,
            kind: SymbolKind::from_server(&item.kind),
            detail: clean_label(item.detail),
            range: text_range(item.range),
            selection_range: text_range(item.selection_range),
            visibility: item.visibility.as_deref().and_then(Visibility::from_server),
            children,
        });
    }
    (out, whole)
}

pub fn outline(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let project = call.project()?;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    if rel.is_root() {
        return Err(not_found());
    }
    let resolved = paths::resolve(&project.root, &rel)?;
    // A secret's names never show, whichever name leads to it.
    let secrets = call.sup.secret_names();
    let canonical_leaf = resolved
        .canonical_rel
        .rsplit('/')
        .next()
        .unwrap_or_default();
    if secrets.is_secret(canonical_leaf) || rel.leaf().is_some_and(|l| secrets.is_secret(l)) {
        if !resolved.abs.as_path().is_file() {
            return Err(not_found());
        }
        return to_value(&SymbolsOutline {
            items: Vec::new(),
            complete: true,
        });
    }
    let read = with_disk_doc(call, &resolved.abs, |doc, _| {
        call.invoke_as::<Vec<types::OutlineItem>>(&Command::DocOutline { doc: doc.id })
    })?;
    let found = read.map_err(binary)?;
    let mut budget = usize::try_from(call.sup.limits.max_outline_items).unwrap_or(usize::MAX);
    let (items, complete) = outline_items(found, &mut budget);
    to_value(&SymbolsOutline { items, complete })
}

pub fn status(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    call.project()?;
    let status: IndexStatus = call.invoke_as(&Command::IndexStatus)?;
    to_value(&status_of(status))
}

/// The data of `symbols.changed` from the server's `indexState` notification; `None` when it is not one.
pub fn changed(event: &Value) -> Option<SymbolsStatus> {
    let status: IndexStatus = serde_json::from_value(event.clone()).ok()?;
    Some(status_of(status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(name: &str, children: &[Value]) -> Value {
        let r = json!({"start": {"line": 0, "col": 0}, "end": {"line": 0, "col": 1}});
        json!({"name": name, "kind": "class", "range": r, "selection_range": r, "children": children})
    }

    #[test]
    fn an_outline_is_cut_at_its_budget_depth_first() {
        let tree: Vec<types::OutlineItem> = serde_json::from_value(json!([
            node("A", &[node("a1", &[]), node("a2", &[])]),
            node("B", &[node("b1", &[])]),
        ]))
        .unwrap();
        let mut budget = 10;
        let (all, whole) = outline_items(tree.clone(), &mut budget);
        assert!(whole);
        assert_eq!(budget, 5);
        assert_eq!(all[1].children[0].name, "b1");
        let mut budget = 4;
        let (cut, whole) = outline_items(tree, &mut budget);
        assert!(!whole);
        let names: Vec<_> = cut
            .iter()
            .flat_map(|i| std::iter::once(&i.name).chain(i.children.iter().map(|c| &c.name)))
            .collect();
        assert_eq!(names, ["A", "a1", "a2", "B"]);
    }

    #[test]
    fn the_index_state_becomes_the_event_s_data() {
        assert_eq!(
            changed(&json!({"type": "indexState", "indexing": false, "files": 3, "symbols": 9})),
            Some(SymbolsStatus {
                indexing: false,
                files: 3,
                symbols: 9
            })
        );
        assert_eq!(changed(&json!({"type": "indexState"})), None);
    }
}
