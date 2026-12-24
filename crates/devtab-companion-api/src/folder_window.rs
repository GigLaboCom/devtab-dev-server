//! The window to choose a folder: the page asks for it (`project.chooseFolder`), the menu bar program shows it, the
//! person chooses. The page names no path and does not answer the window: it hears how it ended with
//! `project.folderChosen`. The supervisor cannot call the menu bar program, so the program keeps one connection on
//! `admin.sock` (`folder-window`) as long as it can show the window; that connection is how the supervisor knows there
//! is one, and how it notices that the program is gone.

use crate::methods::{ProjectClass, ProjectId, Via};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `companion.state.folderWindow`, and the data of `companion.folderWindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderWindowState {
    /// The menu bar program is running and can show the system's window to choose a folder: `project.chooseFolder`
    /// works. Otherwise a folder is added by its path (`project.requestAdd`) or in a terminal (`devtab add`).
    pub available: bool,
}

/// The answer of `project.chooseFolder`: the window was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderAsked {
    /// Which `project.folderChosen` answers it: `w_` and 10 base32 characters.
    #[schemars(regex(pattern = r"^w_[a-z2-7]{10}$"))]
    pub request: String,
}

/// `project.folderChosen`: how the window of a `project.chooseFolder` ended. Treat an `outcome` or a `reason` you do
/// not know as a refusal: the lists may grow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "kebab-case", deny_unknown_fields)]
pub enum FolderChosen {
    /// The person chose a folder, and it is in the profile of the page that asked: `projects.list` has it.
    Added {
        /// The answer of `project.chooseFolder`.
        request: String,
        id: ProjectId,
        class: ProjectClass,
        via: Via,
    },
    /// The person closed the window without choosing a folder.
    Cancelled {
        /// The answer of `project.chooseFolder`.
        request: String,
    },
    /// The folder the person chose cannot be a project; nothing changed.
    Refused {
        /// The answer of `project.chooseFolder`.
        request: String,
        reason: FolderRefusal,
    },
    /// The window was not shown, or its program ended while it was open.
    Unavailable {
        /// The answer of `project.chooseFolder`.
        request: String,
        reason: NoFolderWindow,
        /// What the person can run in the folder in a terminal instead.
        command: Option<String>,
    },
}

/// Why a folder the person chose is not a project now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FolderRefusal {
    /// No `.git` in the folder: not a repository, or a folder inside one.
    NotARepository,
    /// The home folder or one above it, a private or system folder, or the companion's own state.
    NotAllowed,
    /// `.git` is a file that names no main repository added before: a worktree of another repository, a submodule, or
    /// a broken link.
    Worktree,
    /// The folder is on a network volume.
    NetworkVolume,
    /// The folder is no more.
    NotFound,
    /// The companion could not check or keep it.
    Failed,
}

/// Why there is no window to choose a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NoFolderWindow {
    /// The menu bar program is not running, or the system has no window to choose a folder.
    NoWindow,
    /// The menu bar program shows another window to choose a file or a folder.
    Busy,
}

/// The supervisor to the menu bar program, on the connection of `folder-window` after its `ok`: show the window. One
/// at a time; the program answers each with a [`FolderAnswer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAsk {
    /// The name of the browser profile the folder goes to, when the companion knows several: the window says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// The menu bar program's answer to a [`FolderAsk`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case", deny_unknown_fields)]
pub enum FolderAnswer {
    /// The person chose this folder (absolute).
    Chosen { path: String },
    /// The person closed the window.
    Cancelled,
    /// The system showed no window.
    NoWindow,
    /// The program shows another window of its own.
    Busy,
}

/// The largest frame on the connection of `folder-window`: a path.
pub const FOLDER_FRAME_BYTES: usize = 64 << 10;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answers_read_as_documented_and_take_nothing_more() {
        let chosen = FolderAnswer::Chosen {
            path: "/w/app".into(),
        };
        assert_eq!(
            serde_json::to_string(&chosen).unwrap(),
            r#"{"outcome":"chosen","path":"/w/app"}"#
        );
        assert_eq!(
            serde_json::from_str::<FolderAnswer>(r#"{"outcome":"no-window"}"#).unwrap(),
            FolderAnswer::NoWindow
        );
        assert!(
            serde_json::from_str::<FolderAnswer>(
                r#"{"outcome":"chosen","path":"/w","write":true}"#
            )
            .is_err()
        );
        // A later supervisor may say more to this program than it knows.
        assert_eq!(
            serde_json::from_str::<FolderAsk>(r#"{"later":1}"#).unwrap(),
            FolderAsk { profile: None }
        );
    }
}
