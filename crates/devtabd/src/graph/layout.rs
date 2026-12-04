//! The lane of every commit of the graph and the key of its colour, worked out once over the whole graph: the most
//! common line (`origin/main`) is always the leftmost, and a named branch keeps its colour from one snapshot to the
//! next. The page turns lanes into columns and a key into one of the theme's colours (the key modulo 8).
//!
//! The heads (rows without children and rows with a ref) are taken by importance ([`importance`]); from each head
//! not yet laid out a walk goes down, always to the first parent without a lane, and gives each row it reaches the
//! current lane at its first visit. The lane grows only where a chain ends: at a row that, at its first visit, has
//! no parent without a lane. The walk keeps its stack on the heap, so a chain of any depth costs no recursion; each
//! row is pushed once and each edge skipped once, so the whole walk is at most `2 × rows + edges` steps.

use super::{Csr, Layout, LayoutInput, RefKind, RowRef};
use std::cmp::Reverse;

/// The lane and the colour key of every row of `input`, and the steps the walk took.
pub fn layout(input: &LayoutInput<'_>) -> Layout {
    let rows = input.rows;
    let best = best_refs(input);
    let heads = head_order(input, &best);
    let mut lane = vec![0_u32; rows];
    let mut next = vec![0_u32; rows];
    // The head each lane started from; lanes count from 1, so index 0 is never read.
    let mut lane_head: Vec<usize> = vec![0];
    let mut cur: u32 = 1;
    let mut steps: u64 = 0;
    let mut stack: Vec<usize> = Vec::new();
    for h in heads {
        if lane[h] != 0 {
            continue;
        }
        stack.push(h);
        while let Some(&n) = stack.last() {
            steps += 1;
            let first = lane[n] == 0;
            if first {
                lane[n] = cur;
                if lane_head.len() <= cur as usize {
                    lane_head.push(h);
                }
            }
            let parents = list(input.parents, n);
            let mut found = None;
            while let Some(&p) = parents.get(next[n] as usize) {
                let p = p as usize;
                // A parent outside the graph (a broken input) counts as laid out.
                if lane.get(p).is_some_and(|&l| l == 0) {
                    found = Some(p);
                    break;
                }
                next[n] += 1;
                steps += 1;
            }
            if let Some(p) = found {
                stack.push(p);
            } else {
                stack.pop();
                if first {
                    cur += 1;
                }
            }
        }
    }
    if lane.contains(&0) {
        tracing::debug!("graph: rows without a head");
        for (row, l) in lane.iter_mut().enumerate() {
            if *l == 0 {
                *l = cur;
                lane_head.push(row);
                cur += 1;
            }
        }
    }
    // A lane's colour depends on the lane only: its head, and whether the lane is the head's own.
    let lane_color: Vec<u32> = lane_head
        .iter()
        .enumerate()
        .map(|(l, &h)| match best.get(h).copied().flatten() {
            Some(r) if lane.get(h).is_some_and(|&hl| hl as usize == l) => {
                color_key(&format!("ref:{}", r.name))
            }
            _ => color_key(&format!("lane:{l}")),
        })
        .collect();
    let color = lane.iter().map(|&l| lane_color[l as usize]).collect();
    Layout { lane, color, steps }
}

/// FNV-1a, 32 bits, over the UTF-8 bytes of `key`.
pub fn color_key(key: &str) -> u32 {
    key.bytes().fold(2_166_136_261_u32, |x, b| {
        (x ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

/// The rank of a ref for the layout (smaller is further left) and its name: `origin/main` or `origin/master`, the
/// other remote branches, local `main` or `master`, the other local branches (the current one too), tags, `HEAD`.
pub fn importance(r: &RowRef) -> (u8, &[u8]) {
    let name = r.name.as_bytes();
    let rank = match r.kind {
        RefKind::Remote if matches!(name, b"origin/main" | b"origin/master") => 0,
        RefKind::Remote => 1,
        RefKind::Local if matches!(name, b"main" | b"master") => 2,
        RefKind::Local => 3,
        RefKind::Tag => 4,
        RefKind::Head => 5,
    };
    (rank, name)
}

/// The items of row `i`; none for a row the list does not have.
fn list(csr: &Csr, i: usize) -> &[u32] {
    let (Some(&from), Some(&to)) = (csr.start.get(i), csr.start.get(i + 1)) else {
        return &[];
    };
    csr.items
        .get(from as usize..to as usize)
        .unwrap_or_default()
}

/// The best ref of each row: the one with the smallest rank and name.
fn best_refs<'a>(input: &LayoutInput<'a>) -> Vec<Option<&'a RowRef>> {
    let mut best: Vec<Option<&RowRef>> = vec![None; input.rows];
    for r in input.refs {
        let Some(slot) = best.get_mut(r.row as usize) else {
            continue;
        };
        if slot.is_none_or(|b| importance(r) < importance(b)) {
            *slot = Some(r);
        }
    }
    best
}

/// The heads in the order the layout takes them: those with a ref by their best ref, then by row; then those
/// without, newest first, then by sha, so that the lanes do not depend on the order of the rows.
fn head_order(input: &LayoutInput<'_>, best: &[Option<&RowRef>]) -> Vec<usize> {
    let mut named: Vec<(usize, &RowRef)> = Vec::new();
    let mut unnamed: Vec<usize> = Vec::new();
    for (row, b) in best.iter().enumerate() {
        match b {
            Some(r) => named.push((row, r)),
            None if list(input.children, row).is_empty() => unnamed.push(row),
            None => {}
        }
    }
    named
        .sort_by(|(a_row, a), (b_row, b)| importance(a).cmp(&importance(b)).then(a_row.cmp(b_row)));
    let sha = |row: usize| {
        input
            .shas
            .get(row * input.hash_len..(row + 1) * input.hash_len)
            .unwrap_or_default()
    };
    let time = |row: usize| input.commit_time.get(row).copied().unwrap_or_default();
    unnamed.sort_by_key(|&row| (Reverse(time(row)), sha(row), row));
    named
        .into_iter()
        .map(|(row, _)| row)
        .chain(unnamed)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    type Ref = (RefKind, String, bool);

    fn head() -> Ref {
        (RefKind::Head, "HEAD".to_owned(), false)
    }

    fn local(name: &str) -> Ref {
        (RefKind::Local, name.to_owned(), false)
    }

    fn current(name: &str) -> Ref {
        (RefKind::Local, name.to_owned(), true)
    }

    fn remote(name: &str) -> Ref {
        (RefKind::Remote, name.to_owned(), false)
    }

    fn tag(name: &str) -> Ref {
        (RefKind::Tag, name.to_owned(), false)
    }

    /// One commit of a hand-made graph: its name, its parents' names, its refs.
    #[derive(Clone)]
    struct Spec {
        name: String,
        parents: Vec<String>,
        refs: Vec<Ref>,
    }

    fn spec(name: &str, parents: &[&str], refs: &[Ref]) -> Spec {
        Spec {
            name: name.to_owned(),
            parents: parents.iter().map(|p| (*p).to_owned()).collect(),
            refs: refs.to_vec(),
        }
    }

    struct Graph {
        names: Vec<String>,
        parents: Csr,
        children: Csr,
        time: Vec<i64>,
        shas: Vec<u8>,
        refs: Vec<RowRef>,
    }

    const HASH_LEN: usize = 20;

    fn csr(lists: &[Vec<u32>]) -> Csr {
        let mut start = vec![0];
        let mut items = Vec::new();
        for l in lists {
            items.extend_from_slice(l);
            start.push(u32::try_from(items.len()).unwrap());
        }
        Csr { start, items }
    }

    /// A sha made from `seed`, the same whatever row the commit takes.
    fn sha_of(seed: &str) -> Vec<u8> {
        color_key(seed).to_be_bytes().repeat(HASH_LEN / 4)
    }

    impl Graph {
        /// A graph of rows given by their parents' rows; every commit at time 0.
        fn from_parents(parents: &[Vec<u32>]) -> Self {
            let rows = parents.len();
            let mut children = vec![Vec::new(); rows];
            for (row, ps) in parents.iter().enumerate() {
                for &p in ps {
                    children[p as usize].push(u32::try_from(row).unwrap());
                }
            }
            Graph {
                names: Vec::new(),
                parents: csr(parents),
                children: csr(&children),
                time: vec![0; rows],
                shas: (0..rows).flat_map(|r| sha_of(&r.to_string())).collect(),
                refs: Vec::new(),
            }
        }

        /// A graph of rows in the order given; a sha comes from the commit's name.
        fn new(specs: &[Spec]) -> Self {
            let row: HashMap<&str, u32> = specs
                .iter()
                .enumerate()
                .map(|(i, s)| (s.name.as_str(), u32::try_from(i).unwrap()))
                .collect();
            let parents: Vec<Vec<u32>> = specs
                .iter()
                .map(|s| s.parents.iter().map(|p| row[p.as_str()]).collect())
                .collect();
            let mut g = Self::from_parents(&parents);
            g.names = specs.iter().map(|s| s.name.clone()).collect();
            g.shas = specs.iter().flat_map(|s| sha_of(&s.name)).collect();
            g.refs = specs
                .iter()
                .flat_map(|s| {
                    s.refs.iter().map(|(kind, name, current)| RowRef {
                        row: row[s.name.as_str()],
                        name: name.clone(),
                        kind: *kind,
                        current: *current,
                    })
                })
                .collect();
            g
        }

        fn input(&self) -> LayoutInput<'_> {
            LayoutInput {
                rows: self.parents.start.len() - 1,
                parents: &self.parents,
                children: &self.children,
                commit_time: &self.time,
                shas: &self.shas,
                hash_len: HASH_LEN,
                refs: &self.refs,
            }
        }

        fn row(&self, name: &str) -> usize {
            self.names.iter().position(|n| n == name).unwrap()
        }

        fn edges(&self) -> u64 {
            self.parents.items.len() as u64
        }

        fn heads(&self) -> Vec<&str> {
            let input = self.input();
            head_order(&input, &best_refs(&input))
                .into_iter()
                .map(|row| self.names[row].as_str())
                .collect()
        }

        /// The lane and colour key of each named commit.
        fn by_name(&self, layout: &Layout) -> HashMap<String, (u32, u32)> {
            self.names
                .iter()
                .enumerate()
                .map(|(row, n)| (n.clone(), (layout.lane[row], layout.color[row])))
                .collect()
        }
    }

    /// Lays `g` out and checks the lane and the key of every commit, and the steps.
    fn check(g: &Graph, expected: &[(&str, u32, &str)], steps: u64) {
        let layout = layout(&g.input());
        assert_eq!(expected.len(), g.names.len(), "every commit is expected");
        for &(name, lane, key) in expected {
            let row = g.row(name);
            assert_eq!(layout.lane[row], lane, "the lane of {name}");
            assert_eq!(
                layout.color[row],
                color_key(key),
                "the key of {name}: {key}"
            );
        }
        assert_eq!(layout.steps, steps, "steps");
    }

    #[test]
    fn g1_merge() {
        let g = Graph::new(&[
            spec("M", &["C", "F2"], &[head(), current("main")]),
            spec("F2", &["F1"], &[local("feature")]),
            spec("C", &["B"], &[]),
            spec("F1", &["B"], &[]),
            spec("B", &["A"], &[]),
            spec("A", &[], &[tag("v1.0")]),
        ]);
        assert_eq!(g.heads(), ["M", "F2", "A"]);
        check(
            &g,
            &[
                ("M", 1, "ref:main"),
                ("F2", 2, "lane:2"),
                ("C", 1, "ref:main"),
                ("F1", 2, "lane:2"),
                ("B", 1, "ref:main"),
                ("A", 1, "ref:main"),
            ],
            17,
        );
    }

    #[test]
    fn g2_criss_cross() {
        let g = Graph::new(&[
            spec("X", &["P", "Q"], &[local("main")]),
            spec("Y", &["Q", "P"], &[local("other")]),
            spec("P", &["R"], &[]),
            spec("Q", &["R"], &[]),
            spec("R", &[], &[]),
        ]);
        assert_eq!(g.heads(), ["X", "Y"]);
        check(
            &g,
            &[
                ("X", 1, "ref:main"),
                ("Y", 3, "ref:other"),
                ("P", 1, "ref:main"),
                ("Q", 2, "lane:2"),
                ("R", 1, "ref:main"),
            ],
            14,
        );
    }

    #[test]
    fn g3_octopus() {
        let g = Graph::new(&[
            spec("O", &["A1", "B1", "C1"], &[head(), local("main")]),
            spec("C1", &["R"], &[local("c")]),
            spec("B1", &["R"], &[local("b")]),
            spec("A1", &["R"], &[local("a")]),
            spec("R", &[], &[]),
        ]);
        assert_eq!(g.heads(), ["O", "A1", "B1", "C1"]);
        check(
            &g,
            &[
                ("O", 1, "ref:main"),
                ("C1", 3, "lane:3"),
                ("B1", 2, "lane:2"),
                ("A1", 1, "ref:main"),
                ("R", 1, "ref:main"),
            ],
            15,
        );
    }

    #[test]
    fn g4_two_unconnected_pieces() {
        let g = Graph::new(&[
            spec("P2", &["P1"], &[local("gh-pages")]),
            spec("M1", &["M0"], &[head(), local("main")]),
            spec("P1", &[], &[]),
            spec("M0", &[], &[]),
        ]);
        assert_eq!(g.heads(), ["M1", "P2"]);
        check(
            &g,
            &[
                ("P2", 2, "ref:gh-pages"),
                ("M1", 1, "ref:main"),
                ("P1", 2, "ref:gh-pages"),
                ("M0", 1, "ref:main"),
            ],
            8,
        );
    }

    #[test]
    fn g4b_two_roots_of_one_merge() {
        let g = Graph::new(&[
            spec("J", &["K", "L"], &[local("main")]),
            spec("K", &[], &[]),
            spec("L", &[], &[]),
        ]);
        check(
            &g,
            &[
                ("J", 1, "ref:main"),
                ("K", 1, "ref:main"),
                ("L", 2, "lane:2"),
            ],
            7,
        );
    }

    #[test]
    fn g5_long_edge() {
        let mut specs = vec![spec("M", &["m1", "f1"], &[head(), local("main")])];
        for i in 1..=32 {
            let parent = if i == 32 {
                "B".to_owned()
            } else {
                format!("m{}", i + 1)
            };
            specs.push(spec(&format!("m{i}"), &[&parent], &[]));
        }
        specs.push(spec("f1", &["B"], &[local("feature")]));
        specs.push(spec("B", &[], &[]));
        let g = Graph::new(&specs);
        let names: Vec<String> = g.names.clone();
        let expected: Vec<(&str, u32, &str)> = names
            .iter()
            .map(|n| {
                if n == "f1" {
                    (n.as_str(), 2, "lane:2")
                } else {
                    (n.as_str(), 1, "ref:main")
                }
            })
            .collect();
        check(&g, &expected, 104);
    }

    #[test]
    fn g6_origin_main_on_the_left() {
        let g = Graph::new(&[
            spec("W", &["V"], &[remote("origin/main")]),
            spec("M", &["V", "T"], &[head(), local("main")]),
            spec("T", &["V"], &[local("topic")]),
            spec("V", &[], &[]),
        ]);
        assert_eq!(g.heads(), ["W", "M", "T"]);
        check(
            &g,
            &[
                ("W", 1, "ref:origin/main"),
                ("M", 2, "ref:main"),
                ("T", 2, "ref:main"),
                ("V", 1, "ref:origin/main"),
            ],
            10,
        );
    }

    /// The 49 commits of the fixture repository, every commit by its name, in no particular order.
    fn real_specs() -> Vec<Spec> {
        let mut specs = vec![
            spec("M2", &["O", "L1"], &[head(), current("main"), tag("v1.0")]),
            spec("O", &["c37", "a1", "b1", "c1"], &[remote("origin/main")]),
            spec("a1", &["c37"], &[local("a")]),
            spec("b1", &["c37"], &[local("b")]),
            spec("c1", &["c37"], &[local("c")]),
            spec("c06", &["M1"], &[]),
            spec("L1", &["M1"], &[local("long")]),
            spec("M1", &["c05", "f2"], &[]),
            spec("c05", &["c04"], &[]),
            spec("f2", &["f1"], &[local("topic")]),
            spec("c04", &["c03"], &[]),
            spec("f1", &["c03"], &[]),
            spec("c03", &["c02"], &[]),
            spec("c02", &["c01"], &[]),
            spec("c01", &["c00"], &[]),
            spec("p2", &["p1"], &[local("gh-pages")]),
            spec("p1", &[], &[]),
            spec("c00", &[], &[tag("v0.1")]),
        ];
        for i in 7..=37 {
            specs.push(spec(&format!("c{i:02}"), &[&format!("c{:02}", i - 1)], &[]));
        }
        specs
    }

    fn chain_names() -> Vec<String> {
        (6..=37).rev().map(|i| format!("c{i:02}")).collect()
    }

    /// The fixture's commits in the order `names` gives.
    fn real_graph(names: &[String]) -> Graph {
        let specs = real_specs();
        let by_name: HashMap<&str, &Spec> = specs.iter().map(|s| (s.name.as_str(), s)).collect();
        assert_eq!(names.len(), specs.len());
        Graph::new(
            &names
                .iter()
                .map(|n| by_name[n.as_str()].clone())
                .collect::<Vec<_>>(),
        )
    }

    fn names_of(head: &[&str], middle: &[String], tail: &[&str]) -> Vec<String> {
        head.iter()
            .map(|n| (*n).to_owned())
            .chain(middle.iter().cloned())
            .chain(tail.iter().map(|n| (*n).to_owned()))
            .collect()
    }

    fn date_order() -> Vec<String> {
        names_of(
            &["M2", "O", "c1", "b1", "a1"],
            &chain_names(),
            &[
                "L1", "M1", "c05", "f2", "c04", "f1", "p2", "c03", "p1", "c02", "c01", "c00",
            ],
        )
    }

    #[test]
    fn g_real_fixture_repository() {
        let g = real_graph(&date_order());
        assert_eq!(g.names.len(), 49);
        assert_eq!(
            g.heads(),
            ["O", "M2", "a1", "b1", "c1", "p2", "L1", "f2", "c00"]
        );
        let mut expected: Vec<(String, u32, &str)> = Vec::new();
        for n in chain_names()
            .into_iter()
            .chain(["O", "M1", "c05", "c04", "c03", "c02", "c01", "c00"].map(str::to_owned))
        {
            expected.push((n, 1, "ref:origin/main"));
        }
        for (n, lane, key) in [
            ("f2", 2, "lane:2"),
            ("f1", 2, "lane:2"),
            ("a1", 3, "lane:3"),
            ("b1", 4, "lane:4"),
            ("c1", 5, "lane:5"),
            ("M2", 6, "ref:main"),
            ("L1", 6, "ref:main"),
            ("p2", 7, "ref:gh-pages"),
            ("p1", 7, "ref:gh-pages"),
        ] {
            expected.push((n.to_owned(), lane, key));
        }
        let expected: Vec<(&str, u32, &str)> = expected
            .iter()
            .map(|(n, lane, key)| (n.as_str(), *lane, *key))
            .collect();
        check(&g, &expected, 147);
    }

    #[test]
    fn lanes_do_not_depend_on_row_order() {
        let date = real_graph(&date_order());
        let other = real_graph(&names_of(
            &["M2", "L1", "O", "c1", "b1", "a1"],
            &chain_names(),
            &[
                "M1", "f2", "f1", "c05", "c04", "c03", "p2", "p1", "c02", "c01", "c00",
            ],
        ));
        assert_ne!(date.names, other.names);
        let a = date.by_name(&layout(&date.input()));
        let b = other.by_name(&layout(&other.input()));
        assert_eq!(a, b);
    }

    #[test]
    fn empty_graph() {
        let g = Graph::from_parents(&[]);
        let layout = layout(&g.input());
        assert!(layout.lane.is_empty());
        assert!(layout.color.is_empty());
        assert_eq!(layout.steps, 0);
    }

    #[test]
    fn single_commit_without_refs() {
        let g = Graph::new(&[spec("A", &[], &[])]);
        let layout = layout(&g.input());
        assert_eq!(layout.lane, [1]);
        assert_eq!(layout.color, [color_key("lane:1")]);
        assert_eq!(layout.color, [3_656_731_802]);
    }

    #[test]
    fn single_commit_with_main() {
        let g = Graph::new(&[spec("A", &[], &[local("main")])]);
        check(&g, &[("A", 1, "ref:main")], 1);
    }

    #[test]
    fn heads_without_refs_newest_first() {
        let mut g = Graph::new(&[spec("X", &[], &[]), spec("Y", &[], &[])]);
        g.time = vec![100, 200];
        assert_eq!(g.heads(), ["Y", "X"]);
        check(&g, &[("Y", 1, "lane:1"), ("X", 2, "lane:2")], 2);
    }

    #[test]
    fn heads_without_refs_same_time_by_sha() {
        // Y is the first row, X has the smaller sha.
        let mut g = Graph::new(&[spec("Y", &[], &[]), spec("X", &[], &[])]);
        g.time = vec![100, 100];
        g.shas = [[0xbb_u8; HASH_LEN], [0xaa_u8; HASH_LEN]].concat();
        assert_eq!(g.heads(), ["X", "Y"]);
        check(&g, &[("X", 1, "lane:1"), ("Y", 2, "lane:2")], 2);
    }

    #[test]
    fn detached_head_ranks_last() {
        let g = Graph::new(&[spec("D", &[], &[head()]), spec("T", &[], &[tag("v2.0")])]);
        assert_eq!(g.heads(), ["T", "D"]);
        check(&g, &[("T", 1, "ref:v2.0"), ("D", 2, "ref:HEAD")], 2);
    }

    #[test]
    fn two_heads_on_one_commit_are_one_head() {
        let g = Graph::new(&[
            spec(
                "A",
                &["B"],
                &[head(), local("topic"), remote("origin/topic")],
            ),
            spec("B", &[], &[]),
        ]);
        assert_eq!(g.heads(), ["A"]);
        check(
            &g,
            &[("A", 1, "ref:origin/topic"), ("B", 1, "ref:origin/topic")],
            4,
        );
    }

    #[test]
    fn forty_refs_on_a_commit() {
        let mut refs: Vec<Ref> = (0..39)
            .rev()
            .map(|i| local(&format!("topic-{i:02}")))
            .collect();
        refs.push(tag("v3.0"));
        assert_eq!(refs.len(), 40);
        let g = Graph::new(&[spec("A", &[], &refs), spec("Z", &[], &[tag("v0.9")])]);
        assert_eq!(g.heads(), ["A", "Z"]);
        check(&g, &[("A", 1, "ref:topic-00"), ("Z", 2, "ref:v0.9")], 2);
    }

    #[test]
    fn importance_ranks() {
        let r = |kind, name: &str| RowRef {
            row: 0,
            name: name.to_owned(),
            kind,
            current: false,
        };
        let cases = [
            (r(RefKind::Remote, "origin/main"), 0),
            (r(RefKind::Remote, "origin/master"), 0),
            (r(RefKind::Remote, "upstream/main"), 1),
            (r(RefKind::Local, "main"), 2),
            (r(RefKind::Local, "master"), 2),
            (r(RefKind::Local, "origin/main"), 3),
            (r(RefKind::Tag, "main"), 4),
            (r(RefKind::Head, "HEAD"), 5),
        ];
        for (rr, rank) in &cases {
            assert_eq!(importance(rr), (*rank, rr.name.as_bytes()), "{}", rr.name);
        }
        let mut cur = r(RefKind::Local, "topic");
        cur.current = true;
        assert_eq!(importance(&cur).0, 3);
    }

    #[test]
    fn color_key_vectors() {
        for (key, value) in [
            ("", 2_166_136_261),
            ("a", 3_826_002_220),
            ("ref:main", 3_786_608_869),
            ("ref:origin/main", 585_482_318),
            ("lane:2", 3_639_954_183),
            ("lane:3", 3_623_176_564),
        ] {
            assert_eq!(color_key(key), value, "{key:?}");
        }
    }

    const BIG: u32 = 200_000;

    fn chain(rows: u32) -> Graph {
        Graph::from_parents(
            &(0..rows)
                .map(|i| if i + 1 < rows { vec![i + 1] } else { vec![] })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn no_recursion_on_deep_chain() {
        let g = chain(BIG);
        let layout = layout(&g.input());
        assert_eq!(layout.lane.len(), BIG as usize);
        assert!(layout.lane.iter().all(|&l| l == 1));
    }

    /// The steps of a graph that one walk lays out are within `2 × rows + edges`: each row is a step when pushed and
    /// again when its last parent returns (the head only once), and each edge is skipped once. Exactly
    /// `2 × rows − 1 + edges`.
    fn assert_linear(g: &Graph, layout: &Layout) {
        let rows = layout.lane.len() as u64;
        let bound = 2 * rows + g.edges();
        assert!(layout.steps <= bound, "steps {} > {bound}", layout.steps);
        assert_eq!(layout.steps, 2 * rows - 1 + g.edges());
    }

    #[test]
    fn steps_are_linear_on_chain() {
        let g = chain(BIG);
        let layout = layout(&g.input());
        // A chain is visited down and back up, and each edge is skipped on the way up: 3 × rows − 2 steps, over the
        // `2 × rows` the walk's numbered steps cannot meet; the bound of every graph holds.
        assert_eq!(layout.steps, 3 * u64::from(BIG) - 2);
        assert_linear(&g, &layout);
    }

    #[test]
    fn steps_are_linear_on_branchy_graph() {
        let parents: Vec<Vec<u32>> = (0..BIG)
            .map(|i| {
                let mut ps = Vec::new();
                if i + 1 < BIG {
                    ps.push(i + 1);
                }
                if i % 10 == 0 && i < BIG - 10 {
                    ps.push(i + 7);
                }
                if i % 1000 == 0 && i + 13 < BIG {
                    ps.extend([i + 11, i + 13]);
                }
                ps
            })
            .collect();
        let g = Graph::from_parents(&parents);
        let layout = layout(&g.input());
        assert!(layout.lane.iter().all(|&l| l >= 1));
        assert_eq!(g.edges(), 199_999 + 19_999 + 2 * 200);
        assert_linear(&g, &layout);
    }

    #[test]
    fn wide_octopus_is_linear() {
        let width: u32 = 500;
        let root = width + 1;
        let mut parents: Vec<Vec<u32>> = vec![(1..=width).collect()];
        parents.extend((1..=width).map(|_| vec![root]));
        parents.push(vec![]);
        let g = Graph::from_parents(&parents);
        let layout = layout(&g.input());
        let expected: Vec<u32> = [1, 1].into_iter().chain(2..=width).chain([1]).collect();
        assert_eq!(layout.lane, expected);
        assert_linear(&g, &layout);
    }

    #[test]
    fn rows_without_a_head_get_lanes_after_the_rest() {
        // Two rows that are each other's parent: no head reaches them (a broken input).
        let g = Graph::from_parents(&[vec![], vec![2], vec![1]]);
        let layout = layout(&g.input());
        assert_eq!(layout.lane, [1, 2, 3]);
        assert_eq!(
            layout.color,
            [
                color_key("lane:1"),
                color_key("lane:2"),
                color_key("lane:3")
            ]
        );
    }
}
