//! The page's requests about classes and projects (§4.6): `locations.list` (read-only), `project.requestAdd`,
//! `project.chooseFolder`, `project.requestMine`, `project.setView`, `project.remove`, `env.requestCapture`. What needs
//! the person goes through the supervisor's confirmer — the page cannot answer it — and waits on the call's own thread,
//! so that a `cancel` frame closes the question. The window to choose a folder (`crate::folder_window`) is answered
//! at once, and how it ended is an event.

use super::conn::Cancel;
use super::{Call, params, to_value};
use crate::changes::{Caller, ChangeError, Ctx};
use crate::profiles::Holder;
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::folder_window::FolderAsked;
use devtab_companion_api::methods::{
    ClassResult, Empty, EnvCaptured, LocationSummary, NoParams, ProjectParams, RequestAddParams,
    RequestAdded,
};
use serde_json::Value;
use std::sync::PoisonError;

fn with_ctx<T>(call: &Call, f: impl FnOnce(&Ctx<'_>) -> T) -> T {
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
    let confirmer = call.sup.browser_confirmer();
    let ctx = Ctx {
        caller: Caller::Browser,
        confirmer: confirmer.as_ref(),
        cancel: &call.cancel,
        profiles: call.sup.targets_of(&call.conn),
    };
    f(&ctx)
}

pub fn locations_list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    // A folder that moved trusts nothing: the page does not see it.
    let list: Vec<LocationSummary> = call
        .sup
        .trust_list()
        .into_iter()
        .filter(|l| !l.lost)
        .map(|l| LocationSummary {
            name: l.name,
            display_path: l.display_path,
            mode: l.mode,
            projects: l.projects,
            created_via: l.created_via,
        })
        .collect();
    to_value(&list)
}

pub fn request_add(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: RequestAddParams = params(raw)?;
    let outcome =
        with_ctx(call, |ctx| call.sup.request_add(&p.path, ctx)).map_err(ChangeError::for_page)?;
    to_value(&RequestAdded {
        id: outcome.id,
        class: outcome.class,
        via: outcome.via,
    })
}

/// `project.chooseFolder`: the window is asked for once the page has its answer, so that `project.folderChosen` never
/// comes before it.
pub fn choose_folder(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let request = call.sup.ask_for_folder(&call.conn)?;
    call.journal_detail(serde_json::json!({ "request": request }));
    let sup = call.sup.clone();
    call.after_reply(move || sup.show_folder_window());
    to_value(&FolderAsked { request })
}

pub fn request_mine(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let id = call.project()?.id.clone();
    let outcome =
        with_ctx(call, |ctx| call.sup.request_mine(&id, ctx)).map_err(ChangeError::for_page)?;
    to_value(&ClassResult {
        class: outcome.class,
    })
}

pub fn set_view(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let id = call.project()?.id.clone();
    let outcome = with_ctx(call, |ctx| call.sup.lower(&id, "project.setView", ctx))
        .map_err(ChangeError::for_page)?;
    to_value(&ClassResult {
        class: outcome.class,
    })
}

/// Out of the page's profile; out of the companion when no other holds it, or when the page has none.
pub fn remove(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let id = call.project()?.id.clone();
    let from = match call.sup.holder(&call.conn) {
        Holder::Of(profile) => Some(profile),
        _ => None,
    };
    with_ctx(call, |ctx| {
        call.sup.remove(&id, from.as_deref(), "project.remove", ctx)
    })
    .map_err(ChangeError::for_page)?;
    to_value(&Empty {})
}

pub fn env_request_capture(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let shown = with_ctx(call, |ctx| call.sup.capture_env(ctx)).map_err(ChangeError::for_page)?;
    to_value(&EnvCaptured {
        captured_at: shown.captured_at.unwrap_or_default(),
        path: shown.path,
    })
}
