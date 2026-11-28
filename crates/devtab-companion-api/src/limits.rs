//! Sizes and rates of the API, as data. The supervisor enforces them; `welcome.limits` tells the extension the
//! ones it needs before it sends anything.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MIB: u64 = 1024 * 1024;

/// Every limit of the API. `Limits::default()` is the documented value of each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Limits {
    /// Largest request frame from the extension, in bytes (`invalid-params` above it).
    pub max_request_bytes: u64,
    /// Largest text of a file, a diff side or a history point, in bytes (`too-large` above it).
    pub max_text_bytes: u64,
    /// Largest frame the supervisor sends; longer messages are cut into `chunk` frames.
    pub max_frame_bytes: u64,
    /// Largest frame Chrome accepts from a native host; the relay refuses to forward more.
    pub relay_max_out_bytes: u64,
    /// Largest frame Chrome sends to a native host.
    pub relay_max_in_bytes: u64,
    /// Bytes sniffed for a NUL to call a file binary.
    pub binary_sniff_bytes: u64,
    /// Longest path, in bytes.
    pub max_path_bytes: u64,
    /// Longest path segment, in bytes.
    pub max_segment_bytes: u64,
    /// Most entries of one `tree.list` answer (`truncated` above it).
    pub max_tree_entries: u64,
    /// Most results of `files.find`.
    pub max_find_results: u64,
    /// Most matches of one `search.start` (`truncated` above it).
    pub max_search_matches: u64,
    /// Most bytes streamed by one `search.start` (`truncated` above it).
    pub max_search_bytes: u64,
    /// Most points on one page of `history.project`.
    pub max_history_page: u64,
    /// Most paths in one `files.changed` event (`more` above it).
    pub max_changed_paths: u64,
    /// Most browser connections open at once, for the whole supervisor.
    pub max_browser_connections: u64,
    /// Read calls per second, for the whole supervisor (`rate-limited` above it).
    pub reads_per_second: u64,
    /// Searches running at once on one connection.
    pub searches_per_connection: u64,
    /// Write calls per second, for the whole supervisor (`rate-limited` above it).
    pub writes_per_second: u64,
    /// Least time between two `file.save` of one file, in milliseconds (`rate-limited` sooner).
    pub min_save_interval_ms: u64,
    /// A file's editing session ends after this many milliseconds without a write to it; a new session starts with
    /// a new "before" copy.
    pub edit_session_ms: u64,
    /// Most files in a folder that is renamed or deleted (`too-many-files` above it).
    pub max_folder_files: u64,
    /// Most bytes of the companion's "before" copies, for all projects together (`disk-low` once reached).
    pub snapshot_budget_bytes: u64,
    /// Least free space on the volume of the companion's state or of the project (`disk-low` below it).
    pub disk_floor_bytes: u64,
    /// Longest a commit with its hooks (and `devtab doctor --commit`) may take, in milliseconds: then git and
    /// everything it started are stopped (`hook-timeout`).
    pub commit_timeout_ms: u64,
    /// Most bytes of a hook's output in an error's `data.output` (the end is kept, the cut marked).
    pub max_hook_output_bytes: u64,
    /// Most bytes of git's and the hooks' output streamed by one `git.commit` (the rest is not streamed).
    pub max_hook_stream_bytes: u64,
    /// Most paths one `git.commit` or `git.rollback` names (`invalid-params` above it).
    pub max_git_paths: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_request_bytes: 8 * MIB,
            max_text_bytes: 5 * MIB,
            max_frame_bytes: 900 * 1024,
            relay_max_out_bytes: MIB,
            relay_max_in_bytes: 64 * MIB,
            binary_sniff_bytes: 8 * 1024,
            max_path_bytes: 4096,
            max_segment_bytes: 255,
            max_tree_entries: 5000,
            max_find_results: 100,
            max_search_matches: 5000,
            max_search_bytes: 20 * MIB,
            max_history_page: 500,
            max_changed_paths: 500,
            max_browser_connections: 4,
            reads_per_second: 50,
            searches_per_connection: 1,
            writes_per_second: 10,
            min_save_interval_ms: 500,
            edit_session_ms: 10 * 60 * 1000,
            max_folder_files: 2000,
            snapshot_budget_bytes: 2048 * MIB,
            disk_floor_bytes: 2048 * MIB,
            commit_timeout_ms: 5 * 60 * 1000,
            max_hook_output_bytes: 64 * 1024,
            max_hook_stream_bytes: MIB,
            max_git_paths: 5000,
        }
    }
}

/// The limits `welcome` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnnouncedLimits {
    pub max_request_bytes: u64,
    pub max_text_bytes: u64,
}

impl Limits {
    pub fn announced(&self) -> AnnouncedLimits {
        AnnouncedLimits {
            max_request_bytes: self.max_request_bytes,
            max_text_bytes: self.max_text_bytes,
        }
    }
}
