//! Each row's lane and colour key.

use super::{Csr, RowRef};

pub struct LayoutInput<'a> {
    pub rows: usize,
    pub parents: &'a Csr,
    pub children: &'a Csr,
    pub commit_time: &'a [i64],
    pub shas: &'a [u8],
    pub hash_len: usize,
    pub refs: &'a [RowRef],
}

pub struct Layout {
    pub lane: Vec<u32>,
    pub color: Vec<u32>,
    pub steps: u64,
}

pub fn layout(input: &LayoutInput<'_>) -> Layout {
    // The lanes come with step 2 of the graph (lane layout).
    Layout {
        lane: vec![1; input.rows],
        color: vec![0; input.rows],
        steps: 0,
    }
}
