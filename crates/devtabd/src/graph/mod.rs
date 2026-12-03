//! The commit graph of a project's git log for the page: rows in the server's order (0 at the top, a parent always
//! below its children), their parents and children, their refs, and the lanes and colour keys the page draws them
//! with (`layout`).

pub mod layout;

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

/// Lists by row, packed: the items of row i are `items[start[i] .. start[i + 1]]`; `start.len() == rows + 1`.
pub struct Csr {
    pub start: Vec<u32>,
    pub items: Vec<u32>,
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
