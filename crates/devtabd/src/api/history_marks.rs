//! A person's labels in a project's history (§4.6): `history.putMark`, `history.renameMark`, `history.deleteMark`
//! for the page, and the same for the terminal (`devtab history label | labels | relabel | unlabel`, through
//! `crate::admin`), which labels any added project at any time, whatever its class and the pause of writing.
//! A label is a mark of kind `user` (`snapshots::marks`): only the companion keeps it, in
//! `snapshots/<id>/marks.jsonl`, under the store's lock — the server is never asked, and the project's own lock of
//! writes is not taken (a label writes nothing in the project). The page labels a writable project only, and not while
//! writing is paused (the dispatcher answers `not-mine` and `paused` first). The edition of the page is not the
//! companion's business: whoever reaches it may label. A change is told to the subscribed pages as `history.changed`;
//! the journal says the kind of the mark, never its name.

use super::history::tell_history_changed;
use super::{Call, internal, invalid_field, params, to_value};
use crate::changes::ChangeError;
use crate::snapshots::marks::{MarkError, StoredMark, mark_of, valid_id};
use crate::state::{Supervisor, lock};
use devtab_companion_api::admin::{HistoryMarked, HistoryMarks};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    Empty, HistoryMarkParams, HistoryPutMarkParams, HistoryRenameMarkParams, Mark,
};
use serde_json::{Value, json};
use std::sync::Arc;

/// The rule of a label's name, as the refusal says it.
fn name_rule(max: u64) -> String {
    format!("a label's name is 1 to {max} characters, with no control or invisible character")
}

/// A label's name as it is kept: trimmed, 1 to `max` characters, no control character (line ends and tabs too) and
/// no invisible or bidirectional one (S13). The same names are allowed.
pub fn check_name(raw: &str, max: u64) -> Result<String, String> {
    let name = raw.trim();
    let chars = name.chars().count() as u64;
    if chars == 0
        || chars > max
        || name
            .chars()
            .any(|c| c.is_control() || crate::policy::fold::is_deceptive(c))
    {
        return Err(name_rule(max));
    }
    Ok(name.to_owned())
}

/// Why a label was not put, renamed or deleted.
#[derive(Debug)]
pub enum LabelError {
    /// The name breaks the rule (the rule, in words).
    Name(String),
    /// The project keeps this many marks already.
    Full(u64),
    /// A system mark cannot be renamed.
    System,
    /// No such mark.
    NotFound,
    /// The store could not be written.
    Io,
}

impl From<MarkError> for LabelError {
    fn from(e: MarkError) -> Self {
        match e {
            MarkError::Full { limit } => LabelError::Full(limit),
            MarkError::System => LabelError::System,
            MarkError::Io(_) => {
                tracing::warn!("history marks: the store could not be written");
                LabelError::Io
            }
        }
    }
}

/// Puts a label in a project's history now.
pub fn put(sup: &Supervisor, project: &str, raw: &str) -> Result<StoredMark, LabelError> {
    let name = check_name(raw, sup.limits.max_mark_name_chars).map_err(LabelError::Name)?;
    let time_ms = sup.clock.now_ms();
    let make = |id| StoredMark {
        id,
        time_ms,
        kind: "user".into(),
        name: name.clone(),
        operation: None,
        sha: None,
        branch: None,
        from: None,
        remote: None,
        commits: None,
    };
    Ok(sup
        .snapshots
        .put_mark(project, &make, sup.limits.max_marks)?)
}

/// Renames a label: the mark before and after.
pub fn rename(
    sup: &Supervisor,
    project: &str,
    id: &str,
    raw: &str,
) -> Result<(StoredMark, StoredMark), LabelError> {
    let name = check_name(raw, sup.limits.max_mark_name_chars).map_err(LabelError::Name)?;
    if !valid_id(id) {
        return Err(LabelError::NotFound);
    }
    sup.snapshots
        .rename_mark(project, id, &name)?
        .ok_or(LabelError::NotFound)
}

/// Deletes a mark of either kind: the mark deleted.
pub fn delete(sup: &Supervisor, project: &str, id: &str) -> Result<StoredMark, LabelError> {
    if !valid_id(id) {
        return Err(LabelError::NotFound);
    }
    sup.snapshots
        .delete_mark(project, id)?
        .ok_or(LabelError::NotFound)
}

// -----------------------------------------------------------------------------------------------------------------
// The page

fn for_page(e: &LabelError, max_name: u64) -> ErrorBody {
    match e {
        LabelError::Name(_) => invalid_field("name", &name_rule(max_name)),
        LabelError::Full(limit) => ErrorBody::new(
            ErrorCode::TooManyMarks,
            format!("this project keeps {limit} marks already; nothing was put"),
        )
        .with_data(json!({ "limit": limit })),
        LabelError::System => invalid_field("mark", "only a label a person put can be renamed"),
        LabelError::NotFound => ErrorBody::new(ErrorCode::NotFound, "no such label"),
        LabelError::Io => internal(),
    }
}

fn check_id(id: &str) -> Result<(), ErrorBody> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(invalid_field(
            "mark",
            "a label's id is m_ and 10 base32 characters",
        ))
    }
}

/// The contract's mark of one the store just wrote (always one of this version's).
fn answer(m: &StoredMark) -> Result<Value, ErrorBody> {
    to_value(&mark_of(m).ok_or_else(internal)?)
}

/// After the answer, the pages subscribed to the project hear that its marks changed.
fn tell_after_reply(call: &Call, project: &str) {
    let sup = call.sup.clone();
    let id = project.to_owned();
    call.after_reply(move || tell_history_changed(&sup, &id));
}

/// `history.putMark`: a label now, named by the person.
pub fn put_mark(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryPutMarkParams = params(raw)?;
    let sup = &call.sup;
    let max_name = sup.limits.max_mark_name_chars;
    check_name(&p.name, max_name).map_err(|_| invalid_field("name", &name_rule(max_name)))?;
    sup.writes.take()?;
    let project = call.project()?.id.clone();
    let mark = put(sup, &project, &p.name).map_err(|e| for_page(&e, max_name))?;
    call.journal_detail(json!({ "kind": mark.kind }));
    tell_after_reply(call, &project);
    answer(&mark)
}

/// `history.renameMark`: a label a person put gets another name; its time and id stay.
pub fn rename_mark(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryRenameMarkParams = params(raw)?;
    let sup = &call.sup;
    let max_name = sup.limits.max_mark_name_chars;
    check_name(&p.name, max_name).map_err(|_| invalid_field("name", &name_rule(max_name)))?;
    check_id(&p.mark)?;
    sup.writes.take()?;
    let project = call.project()?.id.clone();
    let (_, mark) = rename(sup, &project, &p.mark, &p.name).map_err(|e| for_page(&e, max_name))?;
    call.journal_detail(json!({ "kind": mark.kind }));
    tell_after_reply(call, &project);
    answer(&mark)
}

/// `history.deleteMark`: a mark of either kind goes; no version of a file goes with it.
pub fn delete_mark(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: HistoryMarkParams = params(raw)?;
    check_id(&p.mark)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?.id.clone();
    let mark =
        delete(sup, &project, &p.mark).map_err(|e| for_page(&e, sup.limits.max_mark_name_chars))?;
    call.journal_detail(json!({ "kind": mark.kind }));
    tell_after_reply(call, &project);
    to_value(&Empty {})
}

// -----------------------------------------------------------------------------------------------------------------
// The terminal

fn for_terminal(e: &LabelError, max_name: u64) -> ChangeError {
    match e {
        LabelError::Name(_) => ChangeError::Refused(name_rule(max_name)),
        LabelError::Full(limit) => ChangeError::Refused(format!(
            "this project keeps {limit} labels already; delete some (devtab history unlabel) to put another"
        )),
        LabelError::System => ChangeError::Refused(
            "only a label a person put can be renamed; this one is the companion's".into(),
        ),
        LabelError::NotFound => ChangeError::Api(ErrorBody::new(
            ErrorCode::NotFound,
            "no such label in this project (devtab history labels lists them)",
        )),
        LabelError::Io => ChangeError::Failed("the label could not be written".into()),
    }
}

/// An added project by its root (absolute) or id, and how the terminal names it.
fn terminal_project(sup: &Supervisor, key: &str) -> Result<(String, String), ChangeError> {
    let id = sup.find_project(key)?;
    let root = lock(&sup.config)
        .project(&id)
        .map(|p| p.root.clone())
        .ok_or_else(|| ChangeError::Failed("the project went away meanwhile".into()))?;
    Ok((id, sup.display(&root)))
}

fn marked(
    id: String,
    display_path: String,
    m: &StoredMark,
    previous_name: Option<String>,
) -> Result<HistoryMarked, ChangeError> {
    Ok(HistoryMarked {
        id,
        display_path,
        mark: mark_of(m)
            .ok_or_else(|| ChangeError::Failed("the label could not be read back".into()))?,
        previous_name,
    })
}

/// `devtab history label`: a label now, in any added project, whatever its class and the pause.
pub fn terminal_label(
    sup: &Arc<Supervisor>,
    key: &str,
    name: &str,
) -> Result<HistoryMarked, ChangeError> {
    let (id, display_path) = terminal_project(sup, key)?;
    let max_name = sup.limits.max_mark_name_chars;
    let mark = put(sup, &id, name).map_err(|e| for_terminal(&e, max_name))?;
    tell_history_changed(sup, &id);
    marked(id, display_path, &mark, None)
}

/// `devtab history labels`: the marks of both kinds, newest first.
pub fn terminal_labels(sup: &Supervisor, key: &str) -> Result<HistoryMarks, ChangeError> {
    let (id, display_path) = terminal_project(sup, key)?;
    let mut marks: Vec<Mark> = sup
        .snapshots
        .marks(&id)
        .iter()
        .filter_map(mark_of)
        .collect();
    marks.sort_by(|a, b| b.time_ms.cmp(&a.time_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(HistoryMarks {
        id,
        display_path,
        marks,
    })
}

/// `devtab history relabel`: a label a person put gets another name.
pub fn terminal_relabel(
    sup: &Arc<Supervisor>,
    key: &str,
    mark: &str,
    name: &str,
) -> Result<HistoryMarked, ChangeError> {
    let (id, display_path) = terminal_project(sup, key)?;
    let max_name = sup.limits.max_mark_name_chars;
    let (before, after) = rename(sup, &id, mark, name).map_err(|e| for_terminal(&e, max_name))?;
    tell_history_changed(sup, &id);
    marked(id, display_path, &after, Some(before.name))
}

/// `devtab history unlabel`: a mark of either kind goes.
pub fn terminal_unlabel(
    sup: &Arc<Supervisor>,
    key: &str,
    mark: &str,
) -> Result<HistoryMarked, ChangeError> {
    let (id, display_path) = terminal_project(sup, key)?;
    let max_name = sup.limits.max_mark_name_chars;
    let gone = delete(sup, &id, mark).map_err(|e| for_terminal(&e, max_name))?;
    tell_history_changed(sup, &id);
    marked(id, display_path, &gone, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_s_name_is_trimmed_bounded_and_printable() {
        let check = |raw: &str| check_name(raw, 100);
        assert_eq!(
            check("  before refactoring \n").unwrap(),
            "before refactoring"
        );
        for bad in [
            "",
            "   ",
            "a\nb",
            "a\tb",
            "a\u{202E}b",
            "a\u{200B}b",
            "\u{FEFF}a",
            "a\u{7}",
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
        let hundred = "é".repeat(100);
        assert_eq!(check(&hundred).unwrap(), hundred);
        assert!(check(&"é".repeat(101)).is_err());
        // Counted after trimming.
        assert!(check(&format!("  {hundred}  ")).is_ok());
        assert_eq!(check("tests pass 🎉").unwrap(), "tests pass 🎉");
        // The same name twice is allowed: nothing here remembers names.
        assert_eq!(check("tests pass").unwrap(), check("tests pass").unwrap());
        assert_eq!(
            check("").unwrap_err(),
            "a label's name is 1 to 100 characters, with no control or invisible character"
        );
    }
}
