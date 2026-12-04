//! The git graph: `git.graph.open`, `git.graph.rows`, `git.graph.find`, `git.graph.containing`,
//! `git.graph.compare` — reads only, in any project. A snapshot of the history's structure is built from the server's
//! `vcs_log` as the git history reads it (D71: through the server's restricted git, no git of the companion's) and
//! kept by the supervisor (`crate::graph`); the page reads it in windows of rows, each with the rows around it, and
//! asks questions of it the server is not asked again for.
//!
//! What the page sends is checked before anything is asked: the order is one of two words, the filters follow the
//! rules of `git.log`, a path the rules of paths; a snapshot is named by the id the companion gave, rows by number.
//! No answer carries a path; a ref's name with a control character never reaches the page.

use super::git_history::{self, cancellable, filter};
use super::{Call, invalid_field, params, to_value};
use crate::graph::read::{self, Ask};
use crate::graph::source::ServerSource;
use crate::graph::store::Held;
use crate::graph::{GraphOrder, GraphQuery};
use crate::policy::paths;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::limits::Limits;
use devtab_companion_api::methods::{
    GitGraphCompareParams, GitGraphContainingParams, GitGraphFind, GitGraphFindParams,
    GitGraphOpenParams, GitGraphRowsParams,
};
use serde_json::Value;

/// The snapshot `id` of the call's project, or `stale-snapshot` (`unknown`).
fn held(call: &Call, id: &str) -> Result<Held, ErrorBody> {
    let project = &call.project()?.id;
    call.sup
        .graphs
        .get(project, id, call.sup.clock.now_ms())
        .ok_or_else(|| read::stale("unknown"))
}

pub fn open(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitGraphOpenParams = params(raw)?;
    let order = match p.order.as_str() {
        "date" => GraphOrder::Date,
        "grouped" => GraphOrder::Grouped,
        _ => return Err(invalid_field("order", "the order is date or grouped")),
    };
    let text = filter("text", p.text)?;
    let author = filter("author", p.author)?;
    let path = match p.path.as_deref() {
        Some(raw) => {
            let rel = paths::parse(raw, &call.sup.limits)?;
            (!rel.is_root()).then(|| rel.as_api())
        }
        None => None,
    };
    let Some(repo) = git_history::repo(call)? else {
        return to_value(&read::no_repository(order));
    };
    let request = cancellable(call)?;
    let source = ServerSource::with_repo(call, Some(repo), request);
    let query = GraphQuery {
        order,
        text,
        author,
        path,
    };
    let project = &call.project()?.id;
    match call
        .sup
        .graphs
        .open(project, &query, &source, call.sup.clock.now_ms())
    {
        Ok(Some((snap, reused))) => to_value(&read::opened(&snap, reused)),
        Ok(None) => to_value(&read::no_repository(order)),
        Err(e) => Err(read::build_error(e)),
    }
}

/// The window or the list of `git.graph.rows`, checked against the limits.
fn ask(p: GitGraphRowsParams, limits: &Limits) -> Result<Ask, ErrorBody> {
    let max = usize::try_from(limits.max_graph_window).unwrap_or(usize::MAX);
    let one_form = || {
        invalid_field(
            "list",
            "rows are a window (start and count) or a list, one of them",
        )
    };
    match (p.start, p.count, p.list) {
        (Some(start), Some(count), None) => {
            if count == 0 || count as usize > max {
                return Err(invalid_field(
                    "count",
                    "count is between 1 and limits.maxGraphWindow",
                ));
            }
            Ok(Ask::Window { start, count })
        }
        (None, None, Some(mut list)) => {
            let given = list.len();
            list.sort_unstable();
            list.dedup();
            if given == 0 || given > max || list.len() != given {
                return Err(invalid_field(
                    "list",
                    "the list holds 1 to limits.maxGraphWindow different rows",
                ));
            }
            Ok(Ask::List(list))
        }
        _ => Err(one_form()),
    }
}

pub fn rows(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitGraphRowsParams = params(raw)?;
    let id = p.snapshot.clone();
    let ask = ask(p, &call.sup.limits)?;
    let held = held(call, &id)?;
    // The repository the snapshot was read from: a window finds it without asking the server.
    let source = ServerSource::with_repo(call, held.snap.repo.clone(), call.sup.request_id());
    let served = read::rows(
        &call.sup.graphs,
        &call.project()?.id,
        &held,
        &ask,
        &source,
        &call.sup.limits,
    )?;
    to_value(&served.answer)
}

pub fn find(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitGraphFindParams = params(raw)?;
    if !(7..=64).contains(&p.sha.len()) || !p.sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid_field(
            "sha",
            "a commit's id or its beginning is 7 to 64 hexadecimal characters",
        ));
    }
    let held = held(call, &p.snapshot)?;
    let (row, _) = read::find(&held.snap, &p.sha);
    to_value(&GitGraphFind { row })
}

/// The snapshot of `containing` and `compare`: without a filter, which could hide what a branch reaches.
fn unfiltered(call: &Call, id: &str) -> Result<Held, ErrorBody> {
    let held = held(call, id)?;
    if held.snap.filtered {
        return Err(invalid_field(
            "snapshot",
            "the snapshot is filtered (a text, an author, a path, or a folder inside its repository): open one without a filter",
        ));
    }
    Ok(held)
}

fn row_of(field: &str, row: u32, rows: usize) -> Result<u32, ErrorBody> {
    if (row as usize) < rows {
        Ok(row)
    } else {
        Err(invalid_field(field, "not a row of the snapshot"))
    }
}

pub fn containing(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitGraphContainingParams = params(raw)?;
    let held = unfiltered(call, &p.snapshot)?;
    let row = row_of("row", p.row, held.snap.rows())?;
    let (answer, _) = read::containing(&held.snap, row, &call.sup.limits);
    to_value(&answer)
}

pub fn compare(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: GitGraphCompareParams = params(raw)?;
    let held = unfiltered(call, &p.snapshot)?;
    let a = row_of("a", p.a, held.snap.rows())?;
    let b = row_of("b", p.b, held.snap.rows())?;
    let (answer, _) = read::compare(&held.snap, a, b, &call.sup.limits);
    to_value(&answer)
}
