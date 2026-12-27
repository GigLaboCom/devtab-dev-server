//! Browser profiles for the page: `profiles.list`, `profile.choose`, `profile.setName`, `profile.setBrowser`,
//! `profile.addProject`, and the one check every other call goes through before its handler ([`refused`]): what another
//! profile holds is answered as what the companion does not know. The rules are `crate::profiles`.

use super::{Call, invalid_field, params, to_value};

use crate::policy::allowlist::{self, MethodRule};
use crate::profiles::{Holder, Thing, not_chosen};
use crate::state::Supervisor;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{Empty, NoParams, ProjectParams, RequestAdded};
use devtab_companion_api::profile::{
    ProfileChooseParams, ProfileSetBrowserParams, ProfileSetNameParams, check_name, valid_id,
};
use serde_json::Value;

/// The error of a project the companion does not know: also of one the page's profile does not hold.
pub fn no_project() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such project")
}

/// Whether the call is about something the page's profile does not hold: refused as if it were not there. Before the
/// person has chosen the profile, every method about a profile's things is refused (`profile-not-chosen`), and every
/// one while `profiles.json` cannot be read. The names looked at: `project`, a scratch's `id`, a terminal's `session`,
/// and the same two inside `terminal.open.start`.
pub fn refused(
    sup: &Supervisor,
    holder: &Holder,
    rule: &MethodRule,
    params: &Value,
) -> Result<(), ErrorBody> {
    if !allowlist::of_a_profile(rule) || *holder == Holder::Everyone {
        return Ok(());
    }
    match holder {
        Holder::NotChosen => return Err(not_chosen()),
        Holder::Unread => return Err(sup.unread_error()),
        Holder::Everyone | Holder::Of(_) => {}
    }
    // The one method whose project is another profile's.
    if rule.name == "profile.addProject" {
        return Ok(());
    }
    let named = |field: &str| {
        let of = |v: &Value| v.get(field).and_then(Value::as_str).map(str::to_owned);
        [of(params), params.get("start").and_then(of)]
            .into_iter()
            .flatten()
    };
    if named("project").any(|id| !sup.sees(holder, Thing::Project, &id)) {
        return Err(no_project());
    }
    if allowlist::of_scratches(rule.name)
        && named("id").any(|id| !sup.sees(holder, Thing::Scratch, &id))
    {
        return Err(super::scratch::not_found());
    }
    for session in named("session") {
        // One that is not there is the handler's to say, in the same words.
        if let Some(line) = sup.terminals.line_of(&session)
            && !Supervisor::sees_session(holder, line.owner.as_deref())
        {
            return Err(super::terminal::term_error(
                crate::terminal::TermError::SessionGone(session),
            ));
        }
    }
    Ok(())
}

pub fn list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    to_value(&call.sup.profiles_list(&call.conn)?)
}

/// `profile.choose`: the person's answer, asked in the page.
pub fn choose(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ProfileChooseParams = params(raw)?;
    if p.profile.as_deref().is_some_and(|id| !valid_id(id)) {
        return Err(ErrorBody::new(
            ErrorCode::NotFound,
            "no such browser profile",
        ));
    }
    let own = call.sup.profile_choose(&call.conn, p.profile.as_deref())?;
    call.journal_detail(serde_json::json!({ "profile": own.id, "new": p.profile.is_none() }));
    let answer = to_value(&own)?;
    let sup = call.sup.clone();
    call.after_reply(move || {
        sup.tell_profiles();
        // Another page of the same number sees its projects from now on.
        sup.tell_projects(std::slice::from_ref(&own.id));
    });
    Ok(answer)
}

/// `profile.setName`: the name the person typed in the page's settings.
pub fn set_name(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ProfileSetNameParams = params(raw)?;
    check_name(&p.name, call.sup.limits.max_profile_name_chars)
        .map_err(|why| invalid_field("name", why))?;
    let own = call.sup.profile_set_name(&call.conn, &p.name)?;
    // The journal names the profile by its id, never its name.
    call.journal_detail(serde_json::json!({ "profile": own.id }));
    let sup = call.sup.clone();
    call.after_reply(move || sup.tell_profiles());
    to_value(&own)
}

/// `profile.setBrowser`: the page says it on every connection, so the journal has a line only when something changed.
pub fn set_browser(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ProfileSetBrowserParams = params(raw)?;
    let learned = call.sup.profile_set_browser(&call.conn, p.browser)?;
    if !learned.changed {
        call.journal_skip();
    }
    if learned.renamed {
        let sup = call.sup.clone();
        call.after_reply(move || sup.tell_profiles());
    }
    to_value(&Empty {})
}

/// `profile.addProject`: a project the companion knows, by its id, into the page's profile. Nothing is asked: the
/// folder was added by the person before, and its class, permissions and history stay as they are.
pub fn add_project(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ProjectParams = params(raw)?;
    let own = call.sup.own_id(&call.conn)?;
    let outcome = call
        .sup
        .project_outcome(&p.project, false, false)
        .ok_or_else(no_project)?;
    call.sup
        .join_profiles(std::slice::from_ref(&own), &outcome.id);
    call.journal_detail(serde_json::json!({ "profile": own, "project": outcome.id }));
    to_value(&RequestAdded {
        id: outcome.id,
        class: outcome.class,
        via: outcome.via,
    })
}
