//! The page's methods of the companion's update (`update.status`, `update.check`, `update.restart`; the supervisor's
//! side is `crate::update::page`). None of them changes the mode, the channel or the source.

use super::{Call, params, to_value};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::NoParams;
use devtab_companion_api::updates::{UpdateRestartParams, UpdateRestarting};
use serde_json::{Value, json};

/// `update.status`.
pub fn status(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    to_value(&call.sup.update_page_status())
}

/// `update.check`.
pub fn check(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let checked = call.sup.update_page_check()?;
    call.journal_detail(json!({ "verdict": checked.verdict }));
    to_value(&checked)
}

/// `update.restart`: answered, then the supervisor leaves for its helper once every page's frames are written.
pub fn restart(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let UpdateRestartParams { end_busy_sessions } = params(raw)?;
    let (version, code) = call.sup.update_page_restart(end_busy_sessions)?;
    call.journal_detail(json!({ "to": version.to_string(), "endBusySessions": end_busy_sessions }));
    let sup = call.sup.clone();
    call.after_reply(move || sup.update_system().leave(&sup, code));
    to_value(&UpdateRestarting {
        version: version.to_string(),
    })
}
