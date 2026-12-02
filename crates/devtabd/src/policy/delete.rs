//! How the browser's deletions happen (§5.4а, decided Р24): a setting with one value. `delete = "trash"` in
//! `config.toml` is the only value this version accepts (any other stops the start, `config.rs`), and no command or
//! method changes it. `Trash` moves the named path — exactly that path — to the person's Trash through the system
//! boundary (`sys::Trash`), or refuses with nothing deleted (`trash-unavailable`, S9). The server's `fs_delete`,
//! which deletes for good when its Trash fails, is not in the command enum.

use crate::sys::{Trash, TrashError};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use std::path::Path;

/// The deletion policy; one variant in this version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletePolicy {
    Trash,
}

pub fn trash_unavailable() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::TrashUnavailable,
        format!(
            "the companion cannot move files to the Trash here, so it deleted nothing; delete the file in {}",
            devtab_companion_api::platform::FILE_MANAGER
        ),
    )
}

impl DeletePolicy {
    /// The policy of a configuration's `delete` value.
    pub fn from_config(value: &str) -> Option<Self> {
        (value == "trash").then_some(Self::Trash)
    }

    /// Deletes `path` the policy's way, or refuses with nothing deleted.
    pub fn delete(self, trash: Option<&dyn Trash>, path: &Path) -> Result<(), ErrorBody> {
        match self {
            DeletePolicy::Trash => {
                let trash = trash.ok_or_else(trash_unavailable)?;
                trash.trash(path).map_err(|e| match e {
                    TrashError::Unavailable | TrashError::Gone => trash_unavailable(),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Broken;
    impl Trash for Broken {
        fn trash(&self, _path: &Path) -> Result<(), TrashError> {
            Err(TrashError::Unavailable)
        }
    }

    #[test]
    fn only_the_trash_and_a_refusal_when_it_fails() {
        assert_eq!(
            DeletePolicy::from_config("trash"),
            Some(DeletePolicy::Trash)
        );
        assert_eq!(DeletePolicy::from_config("permanent"), None);
        let dir = std::env::temp_dir().join(format!("devtabd-delete-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("kept.txt");
        std::fs::write(&file, b"x").unwrap();
        for trash in [None, Some(&Broken as &dyn Trash)] {
            let e = DeletePolicy::Trash.delete(trash, &file).unwrap_err();
            assert_eq!(e.code, ErrorCode::TrashUnavailable);
            assert!(file.exists(), "nothing is deleted when the Trash fails");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
