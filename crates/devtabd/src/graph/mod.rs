//! The graph of a repository's history, kept in memory: a snapshot of every commit of one view of the server's
//! log (`vcs_log` with `summaryOnly`: HEAD, every local and remote branch and every tag, in one order, maybe
//! filtered), numbered by row from 0 at the top. Past the build only numbers are kept: each commit's id once, its
//! parents and children as rows, its flags, time, lane and colour key; the texts of commits (summary, author) are not
//! kept, the rows a page shows bring them.
//!
//! The history is read through the server only (D71): the rows come from `vcs_log`, the refs from the commands
//! `git.refs` reads ([`source`]). [`build`] makes a snapshot, [`store`] keeps a few of them for the whole
//! supervisor, [`layout`] gives each row its lane and colour key.

pub mod build;
pub mod layout;
pub mod read;
pub mod source;
pub mod store;

use crate::api::git_history::Repo;
use devtab_server_client::commands::LogOrder;

/// Most rows of a snapshot: its memory stays bounded; 200 000 commits fit.
pub const MAX_GRAPH_ROWS: usize = 250_000;
/// Most refs a snapshot keeps, all rows together (as `limits.maxGitRefs`).
pub const MAX_GRAPH_REFS: usize = 2000;
/// Most snapshots the companion keeps at once; three of [`MAX_GRAPH_ROWS`] rows are about 40 MB.
pub const MAX_GRAPH_SNAPSHOTS: usize = 3;
/// The longest name of a ref a snapshot keeps; a longer one is counted as hidden.
pub const MAX_REF_NAME_BYTES: usize = 255;
/// Rows of one `vcs_log` while a snapshot is built: 200 000 commits are 40 calls.
pub const SNAPSHOT_CHUNK_ROWS: usize = 5000;
/// Builds of one snapshot when the refs change while it is built.
pub const SNAPSHOT_ATTEMPTS: u32 = 3;
/// A snapshot nobody asked for this long (10 minutes) is dropped.
pub const SNAPSHOT_IDLE_MS: u64 = 600_000;
/// Rows above and below a window's core that `git.graph.rows` gives too: a page draws row r from rows r − 1, r and
/// r + 1, and an edge shorter than `limits.graphLongEdgeRows` (30) reaches no farther; a longer one is told by its
/// lower end's `longChildren`.
pub const GRAPH_MARGIN_ROWS: u32 = 30;
/// Most parents, and most long children, of one row of `git.graph.rows` (`edgesMore` counts the rest).
pub const MAX_ROW_EDGES: usize = 256;
/// The largest answer of `git.graph.rows`, in bytes of JSON: a larger one serves fewer rows.
pub const MAX_GRAPH_ANSWER_BYTES: usize = 2 * 1024 * 1024;
/// The longest summary of a row, in characters (a longer one is cut to one less and `…`).
pub const MAX_SUMMARY_CHARS: usize = 500;
/// The longest author of a row, in characters (a longer one is cut to one less and `…`).
pub const MAX_AUTHOR_CHARS: usize = 200;

/// The order of a snapshot's rows; each one puts a child above its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphOrder {
    /// By commit time.
    Date,
    /// What a merge brought in, right under it (the server's `standard`).
    Grouped,
}

impl GraphOrder {
    /// The order `vcs_log` is asked for.
    pub fn log_order(self) -> LogOrder {
        match self {
            GraphOrder::Date => LogOrder::Date,
            GraphOrder::Grouped => LogOrder::Standard,
        }
    }
}

/// What a snapshot lists: the key of a snapshot within a project.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct GraphQuery {
    pub order: GraphOrder,
    /// Checked by the rules of `git.log`'s filters.
    pub text: Option<String>,
    pub author: Option<String>,
    /// A path of the project (relative, checked); `None`: the whole project.
    pub path: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Head,
    Local,
    Remote,
    Tag,
}

pub struct RowRef {
    pub row: u32,
    pub name: String,
    pub kind: RefKind,
    pub current: bool,
}

/// Lists by row, packed: the items of row i are `items[start[i] .. start[i + 1]]`.
pub struct Csr {
    pub start: Vec<u32>, // start.len() == rows + 1
    pub items: Vec<u32>,
}

/// What a snapshot read of the refs: to tell whether they are still the same.
#[derive(Clone, PartialEq, Eq)]
pub struct RefsSeen {
    pub head_branch: Option<String>,
    pub head_sha: Option<String>,
    /// (kind, name, sha), sorted.
    pub entries: Vec<(RefKind, String, String)>,
}

/// One view of the server's log as numbers (see the module's documentation).
// Its flags are what a page is told of the snapshot, each on its own.
#[allow(clippy::struct_excessive_bools)]
pub struct Snapshot {
    /// `g_` and 10 base32 characters, random.
    pub id: String,
    /// The project's id.
    pub project: String,
    pub query: GraphQuery,
    pub refs_seen: RefsSeen,
    /// The repository's `user.email` when the snapshot was built.
    pub user_email: Option<String>,
    /// 20 (SHA-1) or 32 (SHA-256).
    pub hash_len: u8,
    /// The rows' commit ids, `hash_len` bytes each.
    pub shas: Vec<u8>,
    /// The rows sorted by the bytes of their ids.
    pub by_sha: Vec<u32>,
    /// The graph's parents of each row, in the order of the parents.
    pub parents: Csr,
    /// One bit for each item of `parents.items`: the edge is dashed (a filter hid what is between).
    pub dashed: Vec<u64>,
    /// The children of each row, ascending.
    pub children: Csr,
    /// The real parents of each row (65 535 and more as 65 535).
    pub parent_count: Vec<u16>,
    /// (row, parents below the cut) of a truncated snapshot, by row.
    pub outside: Vec<(u32, u16)>,
    /// Bit 0: on HEAD's line; bit 1: at the edge of a shallow clone.
    pub flags: Vec<u8>,
    /// The commit's time, in seconds.
    pub commit_time: Vec<i64>,
    /// From the layout (`layout`).
    pub lane: Vec<u32>,
    pub color: Vec<u32>,
    /// By row; within a row in the order of labels (HEAD, the current branch, `main`, …).
    pub refs: Vec<RowRef>,
    /// (row, refs not kept), by row.
    pub hidden_refs: Vec<(u32, u16)>,
    pub refs_truncated: bool,
    /// The server's view has more than [`MAX_GRAPH_ROWS`] rows.
    pub truncated: bool,
    /// A text, an author or a path is asked, or the project is a folder inside its repository.
    pub filtered: bool,
    pub head_row: Option<u32>,
    pub current: Option<String>,
    pub detached: bool,
    /// Some row is at the edge of a shallow clone.
    pub shallow: bool,
    /// The server's `logTotal` when the snapshot was built.
    pub server_total: u32,
    /// The repository the rows were read from (`None` from a source that names none: the tests' stand-in).
    pub repo: Option<Repo>,
}

/// Bit 0 of [`Snapshot::flags`].
pub const FLAG_ON_HEAD: u8 = 1;
/// Bit 1 of [`Snapshot::flags`].
pub const FLAG_BOUNDARY: u8 = 2;

impl Snapshot {
    pub fn rows(&self) -> usize {
        self.commit_time.len()
    }

    /// The id of row `row`, its `hash_len` bytes.
    pub fn sha_bytes(&self, row: usize) -> &[u8] {
        let len = usize::from(self.hash_len);
        &self.shas[row * len..(row + 1) * len]
    }

    /// The id of row `row` in lowercase hexadecimal.
    pub fn sha_hex(&self, row: usize) -> String {
        use std::fmt::Write as _;
        self.sha_bytes(row).iter().fold(
            String::with_capacity(usize::from(self.hash_len) * 2),
            |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            },
        )
    }

    /// The bytes the snapshot holds on the heap: every list's capacity and the texts it keeps.
    pub fn heap_bytes(&self) -> usize {
        fn vec<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        fn opt(s: Option<&String>) -> usize {
            s.map_or(0, String::capacity)
        }
        let query = opt(self.query.text.as_ref())
            + opt(self.query.author.as_ref())
            + opt(self.query.path.as_ref());
        let seen = vec(&self.refs_seen.entries)
            + self
                .refs_seen
                .entries
                .iter()
                .map(|(_, name, sha)| name.capacity() + sha.capacity())
                .sum::<usize>()
            + opt(self.refs_seen.head_branch.as_ref())
            + opt(self.refs_seen.head_sha.as_ref());
        let refs = vec(&self.refs) + self.refs.iter().map(|r| r.name.capacity()).sum::<usize>();
        let repo = self.repo.as_ref().map_or(0, |r| {
            r.abs.as_path().as_os_str().len() + r.root.as_os_str().len()
        });
        self.id.capacity()
            + repo
            + self.project.capacity()
            + opt(self.user_email.as_ref())
            + opt(self.current.as_ref())
            + query
            + seen
            + refs
            + vec(&self.shas)
            + vec(&self.by_sha)
            + vec(&self.parents.start)
            + vec(&self.parents.items)
            + vec(&self.dashed)
            + vec(&self.children.start)
            + vec(&self.children.items)
            + vec(&self.parent_count)
            + vec(&self.outside)
            + vec(&self.flags)
            + vec(&self.commit_time)
            + vec(&self.lane)
            + vec(&self.color)
            + vec(&self.hidden_refs)
    }
}

pub struct LayoutInput<'a> {
    pub rows: usize,
    /// The graph parents of each row, in parent order.
    pub parents: &'a Csr,
    /// The children of each row, ascending.
    pub children: &'a Csr,
    /// Commit time, seconds.
    pub commit_time: &'a [i64],
    /// `rows × hash_len` bytes.
    pub shas: &'a [u8],
    /// 20 or 32.
    pub hash_len: usize,
    /// Every ref of the snapshot.
    pub refs: &'a [RowRef],
}

pub struct Layout {
    /// By row, at least 1.
    pub lane: Vec<u32>,
    /// The colour key by row.
    pub color: Vec<u32>,
    /// How many steps the walk took (for the tests of cost).
    pub steps: u64,
}
