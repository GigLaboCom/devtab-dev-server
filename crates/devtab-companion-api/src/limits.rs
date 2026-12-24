//! Sizes and rates of the API, as data. The supervisor enforces them; `welcome.limits` tells the extension every
//! one of them, with the values this companion uses, before it sends anything.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MIB: u64 = 1024 * 1024;

/// Every limit of the API, as `welcome.limits` announces them: the values this companion enforces (the defaults
/// are in `docs/api.md`).
// `Limits::default()` is the documented value of each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
#[schemars(rename = "AnnouncedLimits", transform = every_limit_is_announced)]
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
    /// Most marks of one project's history, of both kinds (a new label above it is `too-many-marks`). A companion
    /// that announces it serves `marks` in the history's feeds.
    pub max_marks: u64,
    /// Longest name of a label, in characters after the spaces around it are trimmed (`invalid-params` above it).
    pub max_mark_name_chars: u64,
    /// Most renames and moves the page made that a file's history is followed back across (`history.file` with
    /// `renames: true`; older ones are not served). A companion that announces it serves `renames` in the history's
    /// feeds.
    pub max_rename_hops: u64,
    /// Most paths in one `files.changed` event (`more` above it).
    pub max_changed_paths: u64,
    /// Most browser connections open at once, for the whole supervisor.
    pub max_browser_connections: u64,
    /// Read calls per second, for the whole supervisor (`rate-limited` above it).
    pub reads_per_second: u64,
    /// Calls of `completion.names` and `completion.paths` per second, for the whole supervisor (`rate-limited` above
    /// it). Counted apart from `readsPerSecond`: the editor asks while the person types, and neither budget eats
    /// the other.
    pub completions_per_second: u64,
    /// Most items of one `completion.names` or `completion.paths` answer (and the largest `limit` either takes).
    pub max_completion_items: u64,
    /// Longest prefix of `completion.names`, in characters.
    pub max_completion_prefix_chars: u64,
    /// Most items of one `symbols.find` answer (and the largest `limit` it takes).
    pub max_symbol_items: u64,
    /// Longest `name` of `symbols.find`, in characters.
    pub max_symbol_name_chars: u64,
    /// Most nodes of one `symbols.outline` answer, all levels together (`complete: false` above it).
    pub max_outline_items: u64,
    /// The largest `limit` of `git.log` (one page of the log).
    pub max_log_page: u64,
    /// Most files of one `git.show` or `git.changes` answer (`truncated` above it).
    pub max_git_files: u64,
    /// Most branches and tags together in `git.refs` (`truncated` above it).
    pub max_git_refs: u64,
    /// Most lines `git.blame` annotates (`too-large` above it).
    pub max_blame_lines: u64,
    /// Most commits of one `git.blockHistory` answer (`truncated` above it).
    pub max_block_revisions: u64,
    /// The length in rows from which an edge of the git graph is long: a row of `git.graph.rows` names the children
    /// at least this far above it in `longChildren` (a page draws a shorter edge from the rows around it).
    pub graph_long_edge_rows: u64,
    /// Most rows of a graph snapshot (`git.graph.open`; `truncated` above it).
    pub max_graph_rows: u64,
    /// Most rows one `git.graph.rows` asks: its `count`, or the numbers of its `list`.
    pub max_graph_window: u64,
    /// Most graph snapshots the companion keeps at once, for the whole supervisor; one more drops the one used
    /// longest ago (`stale-snapshot`).
    pub max_graph_snapshots: u64,
    /// Most refs of one row of `git.graph.rows` (`refsMore` counts the rest).
    pub max_graph_row_refs: u64,
    /// Most rows of each side of one `git.graph.compare` answer (`totalA` and `totalB` count them all).
    pub max_graph_compare_rows: u64,
    /// Most branches of one `git.graph.containing` answer (`total` counts them all).
    pub max_graph_containing: u64,
    /// Most runs of consecutive rows in the `list` of one `git.graph.rows` (`invalid-params` above it).
    pub max_graph_list_runs: u64,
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
    /// Most bytes of a hook's output in an error's `data.output` (the end is kept, the cut marked); also of git's
    /// output in the errors of `git.push`.
    pub max_hook_output_bytes: u64,
    /// Most bytes of git's and the hooks' output streamed by one `git.commit` or `git.push` (the rest is not
    /// streamed).
    pub max_hook_stream_bytes: u64,
    /// Longest a push with its `pre-push` hook, ssh and the credential helper may take, in milliseconds: then git
    /// and everything it started are stopped (`push-timeout`).
    pub push_timeout_ms: u64,
    /// Least time between the start of two pushes of one project, in milliseconds (`rate-limited` sooner).
    pub min_push_interval_ms: u64,
    /// Longest a fetch with ssh and the credential helper may take, in milliseconds: then git and everything it
    /// started are stopped (`fetch-failed`, `reason: timeout`).
    pub fetch_timeout_ms: u64,
    /// Least time between the start of two fetches of one project, in milliseconds (`rate-limited` sooner).
    pub min_fetch_interval_ms: u64,
    /// Least time between two `update.check` of the pages, in milliseconds (`rate-limited` sooner): a page never makes
    /// the companion ask the update's sources more often.
    pub min_update_check_interval_ms: u64,
    /// Most paths one `git.commit` or `git.rollback` names (`invalid-params` above it).
    pub max_git_paths: u64,
    /// Most local branches with an upstream whose `ahead` and `behind` one `git.refs` counts (the most recently
    /// changed first; null for the rest).
    pub max_branch_counts: u64,
    /// Most open files the companion keeps (`openFile.list`); opening one more drops the one opened longest ago,
    /// and with it the page's right to it.
    pub max_open_files: u64,
    /// An open file not opened again by a person for this many milliseconds is dropped from the list.
    pub open_file_idle_ms: u64,
    /// How long a token of `open.requested` and `openFile.pending` can be claimed, in milliseconds.
    pub open_token_ms: u64,
    /// Most openings waiting for a page at once (`devtab open` is refused above it).
    pub max_pending_opens: u64,
    /// Most openings in any ten seconds, for the whole companion (`devtab open` is refused above it).
    pub opens_per_ten_seconds: u64,
    /// Most scratches the companion keeps on disk (`too-many-scratches` for one more).
    pub max_scratches: u64,
    /// Largest text of a scratch, in bytes of UTF-8 (`too-large` above it).
    pub max_scratch_bytes: u64,
    /// Longest name of a scratch, without its extension, in characters (`invalid-params` above it).
    pub max_scratch_name_chars: u64,
    /// Longest name of a browser profile, in characters (`invalid-params` above it in `profile.setName`; a longer one
    /// in `hello.profile` is not kept). A companion that announces it takes `hello.profile`.
    pub max_profile_name_chars: u64,
    /// Most languages in `hello.languages` (a longer list is not kept).
    pub max_scratch_languages: u64,
    /// Longest name of a language in `hello.languages`, in characters (a list with a longer one is not kept).
    pub max_scratch_language_label_chars: u64,
    /// Most file extensions of one language in `hello.languages` (a list with more is not kept).
    pub max_scratch_language_extensions: u64,
    /// Most terminal sessions running at once, the page's and the person's together (`too-many-sessions` above it).
    pub max_terminal_sessions: u64,
    /// The output a terminal session keeps for an attachment, in bytes: the last ones (`terminal.attach` from an
    /// older offset starts at the oldest kept, `truncated`).
    pub terminal_ring_bytes: u64,
    /// Most bytes of output in one `output` frame of `terminal.attach`, before base64.
    pub terminal_frame_bytes: u64,
    /// How far an attachment is sent ahead of what it acknowledged with `terminal.ack`, in bytes.
    pub terminal_credit_bytes: u64,
    /// Most bytes of one `terminal.input`, after base64 is decoded (`invalid-params` above it).
    pub max_terminal_input_bytes: u64,
    /// Most columns of a terminal session (`invalid-params` above it).
    pub max_terminal_columns: u64,
    /// Most rows of a terminal session (`invalid-params` above it).
    pub max_terminal_rows: u64,
    /// Most attachments of one terminal session at once (`too-many-sessions` above it).
    pub max_terminal_viewers: u64,
    /// Calls of `terminal.*` per second, for the whole supervisor (`rate-limited` above it). Counted apart from
    /// `readsPerSecond`: acknowledgements and typing never eat the reads of projects.
    pub terminal_calls_per_second: u64,
    /// Longest text of `terminal.resolvePath`, `terminal.findPath` and `terminal.openPath` (and of each base), in characters (`invalid-params` above it): a
    /// longer text in a terminal's output is not a link.
    pub max_terminal_path_chars: u64,
    /// Calls of `terminal.resolvePath` and `terminal.findPath` per second, for the whole supervisor (`rate-limited` above it). Counted on top
    /// of `terminalCallsPerSecond`: the page asks only when the pointer rests on a path with the gesture's key held.
    pub terminal_resolves_per_second: u64,
    /// Most starts of one `terminal.findPath` (`invalid-params` above it).
    pub max_terminal_path_starts: u64,
    /// Most bases of one `terminal.findPath` (`invalid-params` above it).
    pub max_terminal_path_bases: u64,
    /// Folders `terminal.findPath` reads at most in one call, to compare their names with the text; past them a
    /// branch of the walk is given up.
    pub terminal_path_readdirs: u64,
    /// Names `terminal.findPath` reads at most in one folder: a bigger folder is not read, the text up to each end
    /// after the pointer is looked up in it instead.
    pub terminal_path_dir_entries: u64,
    /// Lookups of a path `terminal.findPath` makes at most in one call.
    pub terminal_path_stats: u64,
    /// Milliseconds one `terminal.findPath` may take: past them it answers `too-slow`.
    pub terminal_path_ms: u64,
    /// Longest address of `terminal.openAddress`, in characters (`invalid-params` above it).
    pub max_terminal_address_chars: u64,
    /// Largest image `terminal.openPath` opens for the page and `terminal.readImage` reads, in bytes (`too-large`
    /// above it): as many as the text of a file, the answer split into `chunk` frames of `maxFrameBytes`.
    pub max_terminal_image_bytes: u64,
    /// Longest title of a system notification a page asks for with `terminal.notify` (`text.title`), in characters
    /// after the companion cleaned it (`invalid-params` above it).
    pub max_terminal_notice_title_chars: u64,
    /// Longest text of such a notification (`text.body`), in characters after cleaning (`invalid-params` above it).
    pub max_terminal_notice_body_chars: u64,
    /// System notifications one connection may ask for with `terminal.notify` in any minute (`rate-limited` above
    /// it); one session's are at least ten seconds apart besides.
    pub terminal_notices_per_minute: u64,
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
            max_marks: 1000,
            max_mark_name_chars: 100,
            max_rename_hops: 32,
            max_changed_paths: 500,
            max_browser_connections: 4,
            reads_per_second: 50,
            completions_per_second: 20,
            max_completion_items: 100,
            max_completion_prefix_chars: 64,
            max_symbol_items: 200,
            max_symbol_name_chars: 256,
            max_outline_items: 5000,
            max_log_page: 200,
            max_git_files: 3000,
            max_git_refs: 2000,
            max_blame_lines: 100_000,
            max_block_revisions: 200,
            graph_long_edge_rows: 30,
            max_graph_rows: 250_000,
            max_graph_window: 200,
            max_graph_snapshots: 3,
            max_graph_row_refs: 50,
            max_graph_compare_rows: 1000,
            max_graph_containing: 100,
            max_graph_list_runs: 16,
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
            push_timeout_ms: 5 * 60 * 1000,
            min_push_interval_ms: 10_000,
            fetch_timeout_ms: 2 * 60 * 1000,
            min_fetch_interval_ms: 10_000,
            min_update_check_interval_ms: 5 * 60 * 1000,
            max_git_paths: 5000,
            max_branch_counts: 50,
            max_open_files: 20,
            open_file_idle_ms: 30 * 24 * 3600 * 1000,
            open_token_ms: 2 * 60 * 1000,
            max_pending_opens: 8,
            opens_per_ten_seconds: 5,
            max_scratches: 200,
            max_scratch_bytes: MIB,
            max_scratch_name_chars: 100,
            max_profile_name_chars: 100,
            max_scratch_languages: 200,
            max_scratch_language_label_chars: 64,
            max_scratch_language_extensions: 16,
            max_terminal_sessions: 20,
            terminal_ring_bytes: 4 * MIB,
            terminal_frame_bytes: 64 * 1024,
            terminal_credit_bytes: 256 * 1024,
            max_terminal_input_bytes: 64 * 1024,
            max_terminal_columns: 500,
            max_terminal_rows: 300,
            max_terminal_viewers: 8,
            terminal_calls_per_second: 2000,
            max_terminal_path_chars: 1024,
            terminal_resolves_per_second: 20,
            max_terminal_path_starts: 8,
            max_terminal_path_bases: 4,
            terminal_path_readdirs: 16,
            terminal_path_dir_entries: 4096,
            terminal_path_stats: 64,
            terminal_path_ms: 25,
            max_terminal_address_chars: 2048,
            max_terminal_image_bytes: 5 * MIB,
            max_terminal_notice_title_chars: 64,
            max_terminal_notice_body_chars: 240,
            terminal_notices_per_minute: 6,
        }
    }
}

/// The limits `welcome` reports: all of them (`maxRequestBytes` and `maxTextBytes` were the only ones before).
pub type AnnouncedLimits = Limits;

impl Limits {
    /// What `welcome.limits` carries: every limit.
    pub fn announced(&self) -> Box<AnnouncedLimits> {
        Box::new(self.clone())
    }
}

/// The schema of `welcome.limits`: every limit is always there (required), and the documented value is not a
/// schema default — the companion sends the value it enforces.
fn every_limit_is_announced(schema: &mut schemars::Schema) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    object.remove("default");
    let mut names = Vec::new();
    if let Some(Value::Object(properties)) = object.get_mut("properties") {
        for (name, property) in properties.iter_mut() {
            names.push(Value::String(name.clone()));
            if let Value::Object(p) = property {
                p.remove("default");
            }
        }
    }
    object.insert("required".into(), Value::Array(names));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_announces_every_limit_as_required() {
        let announced = serde_json::to_value(Limits::default().announced()).unwrap();
        let all = serde_json::to_value(Limits::default()).unwrap();
        assert_eq!(announced, all);
        let schema = serde_json::to_value(schemars::schema_for!(AnnouncedLimits)).unwrap();
        let mut required: Vec<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        required.sort_unstable();
        let mut names: Vec<&str> = all
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        assert_eq!(required, names);
        assert!(!schema.to_string().contains("\"default\""), "{schema}");
    }

    #[test]
    fn welcome_announces_the_marks_a_project_keeps_and_the_length_of_a_label() {
        // A page knows that a companion understands `marks` by `maxMarks` in `welcome.limits`.
        let announced = serde_json::to_value(Limits::default().announced()).unwrap();
        assert_eq!(announced["maxMarks"], 1000);
        assert_eq!(announced["maxMarkNameChars"], 100);
    }

    #[test]
    fn welcome_announces_how_many_renames_a_file_s_history_follows() {
        // A page knows that a companion understands `renames` by `maxRenameHops` in `welcome.limits`.
        let announced = serde_json::to_value(Limits::default().announced()).unwrap();
        assert_eq!(announced["maxRenameHops"], 32);
        // `history.file` and `history.project` take it; an unknown field is still refused.
        let file: crate::methods::HistoryFileParams = serde_json::from_value(
            serde_json::json!({"project": "p_abcdefgh23", "path": "lib/new.txt", "renames": true}),
        )
        .unwrap();
        assert_eq!(file.renames, Some(true));
        let project: crate::methods::HistoryProjectParams = serde_json::from_value(
            serde_json::json!({"project": "p_abcdefgh23", "renames": false}),
        )
        .unwrap();
        assert_eq!(project.renames, Some(false));
        assert!(
            serde_json::from_value::<crate::methods::HistoryFileParams>(
                serde_json::json!({"project": "p_abcdefgh23", "path": "a", "follow": true})
            )
            .is_err()
        );
    }
}
