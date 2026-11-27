//! The companion's own "before" copies (§7.2 source 4, §7.3): what a file was before the browser wrote to it. The
//! server's history does not keep the bytes of a CRLF, BOM or `windows-1252` file it saves (only a normalised text),
//! nor what a restore overwrote, so the supervisor keeps them itself. Budgets (§7.4, S16): a hard budget for the
//! whole store and a floor of free space; either one refuses the write (`disk-low`), never pushes older copies out.

pub mod blob;
pub mod store;

use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::limits::Limits;
use serde_json::json;
use std::path::Path;

/// Refuses a write when the volume of the state folder or of the project has less free space than the floor, or
/// when the store reached its budget.
pub fn check_room(
    store: &store::Store,
    state_dir: &Path,
    project_root: &Path,
    limits: &Limits,
) -> Result<(), ErrorBody> {
    let free = [state_dir, project_root]
        .iter()
        .filter_map(|p| crate::sys::free_bytes(p).ok())
        .min()
        .unwrap_or(0);
    let used = store.used_bytes();
    if free < limits.disk_floor_bytes || used >= limits.snapshot_budget_bytes {
        return Err(ErrorBody::new(
            ErrorCode::DiskLow,
            "there is not enough free disk space (or room for the companion's copies of files) to write safely",
        )
        .with_data(json!({
            "freeBytes": free,
            "floorBytes": limits.disk_floor_bytes,
            "usedBytes": used,
            "budgetBytes": limits.snapshot_budget_bytes,
        })));
    }
    Ok(())
}
