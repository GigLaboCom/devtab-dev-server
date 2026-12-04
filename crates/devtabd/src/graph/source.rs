//! Where a snapshot's rows and refs come from: the seam [`GraphSource`], and [`ServerSource`], which asks the
//! server — `vcs_log` for the rows, the commands of `git.refs` for the refs, `vcs_config_get` for `user.email`.

use super::{GraphQuery, RefKind, RefsSeen};
use crate::api::git_history::{self, Repo};
use crate::api::{Call, internal};
use crate::policy::paths::{self, RelPath};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_server_client::commands::{ConfigKey, LogQuery, Rev};
use devtab_server_client::types::LogCommit;
use devtab_server_client::{AbsPath, Command, ServerError};

/// One row of the server's view.
#[derive(Debug, Clone, Default)]
pub struct ServerRow {
    /// Lowercase.
    pub sha: String,
    pub graph_parents: Vec<String>,
    /// As long as `graph_parents` (the missing ones of a shorter list are `false`).
    pub graph_dashed: Vec<bool>,
    /// The server's `parents.len()`.
    pub parent_count: usize,
    /// `commitTimeMs / 1000`, rounded down; 0 for what is not a number or below 0.
    pub commit_time_s: i64,
    /// `onCurrentBranch`; `false` without it.
    pub on_head: bool,
    /// `graphBoundaryParents` is not empty.
    pub boundary: bool,
    pub log_total: Option<u32>,
    // For the rows a page shows; a snapshot does not keep them:
    pub short: String,
    pub summary: String,
    pub author: String,
    pub email: String,
    /// The author's time.
    pub time_ms: f64,
}

pub trait GraphSource {
    /// The refs now (three commands of the server: `vcs_branch_info`, `vcs_branches`, `vcs_log_refs`).
    fn refs(&self) -> Result<RefsSeen, ErrorBody>;
    /// The rows of the view from position `skip`, at most `limit` (one `vcs_log`).
    fn chunk(&self, query: &GraphQuery, skip: u32, limit: u32)
    -> Result<Vec<ServerRow>, ErrorBody>;
    /// The repository's `user.email` (`vcs_config_get`) or `None`.
    fn user_email(&self) -> Option<String>;
    fn cancelled(&self) -> bool;
    /// Whether the project is in a repository at all: no snapshot is built without one.
    fn repository(&self) -> bool {
        true
    }
    /// Whether the project is a folder inside its repository: its snapshot holds only the commits that touched it.
    fn subfolder(&self) -> bool {
        false
    }
    /// The repository the rows come from: a snapshot keeps it, so that its windows are read without finding the
    /// repository again.
    fn repo(&self) -> Option<Repo> {
        None
    }
}

/// The [`ServerRow`] of one commit of the server's answer.
pub fn row_of(c: LogCommit) -> ServerRow {
    let lower =
        |v: Vec<String>| -> Vec<String> { v.into_iter().map(|s| s.to_ascii_lowercase()).collect() };
    let parent_count = c.parents.len();
    // Without `graphParents` (not a `summaryOnly` answer) the view is the repository's: the real parents.
    let graph_parents = lower(c.graph_parents.unwrap_or(c.parents));
    let mut graph_dashed = c.graph_dashed;
    graph_dashed.resize(graph_parents.len(), false);
    #[allow(clippy::cast_possible_truncation)]
    let commit_time_s = if c.commit_time_ms.is_finite() && c.commit_time_ms >= 0.0 {
        (c.commit_time_ms / 1000.0).floor() as i64
    } else {
        0
    };
    ServerRow {
        sha: c.id.to_ascii_lowercase(),
        graph_parents,
        graph_dashed,
        parent_count,
        commit_time_s,
        on_head: c.on_current_branch.unwrap_or(false),
        boundary: !c.graph_boundary_parents.is_empty(),
        log_total: c.log_total,
        short: c.short_id,
        summary: c.summary,
        author: c.author,
        email: c.email,
        time_ms: c.time_ms,
    }
}

/// The `vcs_log` of one chunk of a snapshot: the whole view (HEAD, every branch and tag), only the first line of
/// each message, in the snapshot's order, cancelled with the call's request.
pub fn chunk_query(
    query: &GraphQuery,
    path: Option<AbsPath>,
    follow: bool,
    skip: u32,
    limit: u32,
    request: u64,
) -> LogQuery {
    LogQuery {
        start: None,
        path,
        follow,
        text: query.text.clone(),
        author: query.author.clone(),
        skip,
        limit,
        summary_only: true,
        order: query.order.log_order(),
        request: Some(request),
    }
}

/// The refs `git.refs` reads, as a snapshot compares them.
fn refs_seen(read: git_history::RefsRead) -> RefsSeen {
    let mut entries: Vec<(RefKind, String, String)> = read
        .branches
        .into_iter()
        .map(|b| {
            let kind = if b.remote {
                RefKind::Remote
            } else {
                RefKind::Local
            };
            (kind, b.name, b.sha)
        })
        .chain(read.tags.into_iter().map(|t| (RefKind::Tag, t.name, t.sha)))
        .collect();
    entries.sort();
    RefsSeen {
        head_branch: read.head.head,
        head_sha: read
            .head
            .head_commit
            .filter(|sha| Rev::commit(sha).is_some())
            .map(|sha| sha.to_ascii_lowercase()),
        entries,
    }
}

fn no_repository() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotFound,
        "the project is not in a git repository",
    )
}

/// The server, for one call: the project's repository found once, the call's request id for `cancel_request`.
pub struct ServerSource<'a> {
    call: &'a Call,
    repo: Option<Repo>,
    request: u64,
}

impl<'a> ServerSource<'a> {
    /// The call's project's repository (`vcs_roots`); without one the source says so ([`GraphSource::repository`]).
    pub fn new(call: &'a Call, request: u64) -> Result<Self, ErrorBody> {
        Ok(Self::with_repo(call, git_history::repo(call)?, request))
    }

    /// The same, with the repository found before (`git.graph.open`) or kept by a snapshot (`git.graph.rows`).
    pub fn with_repo(call: &'a Call, repo: Option<Repo>, request: u64) -> Self {
        Self {
            call,
            repo,
            request,
        }
    }

    fn repo(&self) -> Result<&Repo, ErrorBody> {
        self.repo.as_ref().ok_or_else(no_repository)
    }
}

impl GraphSource for ServerSource<'_> {
    fn refs(&self) -> Result<RefsSeen, ErrorBody> {
        git_history::read_refs(self.call, self.repo()?).map(refs_seen)
    }

    fn chunk(
        &self,
        query: &GraphQuery,
        skip: u32,
        limit: u32,
    ) -> Result<Vec<ServerRow>, ErrorBody> {
        let repo = self.repo()?;
        // `limit: 0` is the whole view to the server.
        if limit == 0 {
            return Ok(Vec::new());
        }
        let rel: Option<RelPath> = match query.path.as_deref() {
            Some(raw) => {
                let rel = paths::parse(raw, &self.call.sup.limits)?;
                (!rel.is_root()).then_some(rel)
            }
            None => None,
        };
        let (path, follow) = git_history::log_path(self.call, repo, rel.as_ref())?;
        let value = self.call.invoke_mapping(
            &Command::VcsLog {
                repo: repo.abs.clone(),
                query: chunk_query(query, path, follow, skip, limit, self.request),
            },
            |_: &ServerError| self.call.cancelled().then(git_history::cancelled),
        )?;
        // A command the server finished while the call was cancelled: its answer is not read.
        if self.call.cancelled() {
            return Err(git_history::cancelled());
        }
        let commits: Vec<LogCommit> = serde_json::from_value(value).map_err(|_| internal())?;
        Ok(commits.into_iter().map(row_of).collect())
    }

    fn user_email(&self) -> Option<String> {
        git_history::config(self.call, self.repo().ok()?, ConfigKey::UserEmail)
    }

    fn cancelled(&self) -> bool {
        self.call.cancelled()
    }

    fn repository(&self) -> bool {
        self.repo.is_some()
    }

    fn subfolder(&self) -> bool {
        match (&self.repo, self.call.project()) {
            (Some(repo), Ok(project)) => project.root != repo.root,
            _ => false,
        }
    }

    fn repo(&self) -> Option<Repo> {
        self.repo.clone()
    }
}

/// A stand-in for the server in the tests of the graph: rows and refs given by the test, every call counted.
#[cfg(test)]
pub(crate) mod fake {
    use super::{GraphQuery, GraphSource, RefKind, RefsSeen, ServerRow};
    use devtab_companion_api::errors::ErrorBody;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Condvar, Mutex, PoisonError};

    /// A commit id of 40 hexadecimal characters for row `n`, not in the order of `n`.
    pub fn sha(n: usize) -> String {
        let n = u64::try_from(n).unwrap();
        format!(
            "{:08x}{n:032x}",
            (n.wrapping_mul(2_654_435_761)) & 0xffff_ffff
        )
    }

    /// Row `n` with the graph's parents `parents` (rows), none dashed, on HEAD's line.
    pub fn row(n: usize, parents: &[usize]) -> ServerRow {
        ServerRow {
            sha: sha(n),
            graph_parents: parents.iter().map(|p| sha(*p)).collect(),
            graph_dashed: vec![false; parents.len()],
            parent_count: parents.len(),
            commit_time_s: 1_000_000 - i64::try_from(n).unwrap(),
            on_head: true,
            ..ServerRow::default()
        }
    }

    /// The commits of the repository of `tests/fixtures/make-graph-repo.sh` (G-REAL) in the order `date`, by name:
    /// (name, parents, seconds after the start). Row n's id is [`sha`]`(n)`.
    pub const G_REAL: &[(&str, &[&str], u16)] = &[
        ("M2", &["O", "L1"], 2760),
        ("O", &["c37", "a1", "b1", "c1"], 2700),
        ("c1", &["c37"], 2640),
        ("b1", &["c37"], 2580),
        ("a1", &["c37"], 2520),
        ("c37", &["c36"], 2460),
        ("c36", &["c35"], 2400),
        ("c35", &["c34"], 2340),
        ("c34", &["c33"], 2280),
        ("c33", &["c32"], 2220),
        ("c32", &["c31"], 2160),
        ("c31", &["c30"], 2100),
        ("c30", &["c29"], 2040),
        ("c29", &["c28"], 1980),
        ("c28", &["c27"], 1920),
        ("c27", &["c26"], 1860),
        ("c26", &["c25"], 1800),
        ("c25", &["c24"], 1740),
        ("c24", &["c23"], 1680),
        ("c23", &["c22"], 1620),
        ("c22", &["c21"], 1560),
        ("c21", &["c20"], 1500),
        ("c20", &["c19"], 1440),
        ("c19", &["c18"], 1380),
        ("c18", &["c17"], 1320),
        ("c17", &["c16"], 1260),
        ("c16", &["c15"], 1200),
        ("c15", &["c14"], 1140),
        ("c14", &["c13"], 1080),
        ("c13", &["c12"], 1020),
        ("c12", &["c11"], 960),
        ("c11", &["c10"], 900),
        ("c10", &["c09"], 840),
        ("c09", &["c08"], 780),
        ("c08", &["c07"], 720),
        ("c07", &["c06"], 660),
        ("c06", &["M1"], 600),
        ("L1", &["M1"], 540),
        ("M1", &["c05", "f2"], 480),
        ("c05", &["c04"], 420),
        ("f2", &["f1"], 360),
        ("c04", &["c03"], 300),
        ("f1", &["c03"], 240),
        ("p2", &["p1"], 180),
        ("c03", &["c02"], 150),
        ("p1", &[], 120),
        ("c02", &["c01"], 90),
        ("c01", &["c00"], 60),
        ("c00", &[], 0),
    ];

    /// The row of a commit of [`G_REAL`] by its name.
    pub fn g_real_row(name: &str) -> usize {
        G_REAL.iter().position(|(n, _, _)| *n == name).unwrap()
    }

    /// G-REAL as the server would list it, with its refs: HEAD and `main` on `M2` (tagged `v1.0`), `origin/main` on
    /// `O`, `a`, `b`, `c` on `a1`, `b1`, `c1`, `long` on `L1`, `topic` on `f2`, `gh-pages` on `p2`, `v0.1` on `c00`.
    pub fn g_real() -> FakeSource {
        let rows = G_REAL
            .iter()
            .enumerate()
            .map(|(n, (name, parents, seconds))| {
                let parents: Vec<usize> = parents.iter().map(|p| g_real_row(p)).collect();
                ServerRow {
                    commit_time_s: 1_767_225_600 + i64::from(*seconds),
                    on_head: !name.starts_with('p'),
                    short: sha(n)[..8].to_owned(),
                    summary: format!("Commit {name}"),
                    author: "Fixture".to_owned(),
                    email: "fixture@example.invalid".to_owned(),
                    time_ms: (1_767_225_600.0 + f64::from(*seconds)) * 1000.0,
                    ..row(n, &parents)
                }
            })
            .collect();
        let at = g_real_row;
        FakeSource::new(
            rows,
            refs(
                Some("main"),
                Some(at("M2")),
                &[
                    (RefKind::Local, "main", at("M2")),
                    (RefKind::Tag, "v1.0", at("M2")),
                    (RefKind::Remote, "origin/main", at("O")),
                    (RefKind::Local, "a", at("a1")),
                    (RefKind::Local, "b", at("b1")),
                    (RefKind::Local, "c", at("c1")),
                    (RefKind::Local, "long", at("L1")),
                    (RefKind::Local, "topic", at("f2")),
                    (RefKind::Local, "gh-pages", at("p2")),
                    (RefKind::Tag, "v0.1", at("c00")),
                ],
            ),
        )
    }

    /// A line of `rows` commits: each row's parent is the next one.
    pub fn line(rows: usize) -> Vec<ServerRow> {
        (0..rows)
            .map(|i| {
                if i + 1 < rows {
                    row(i, &[i + 1])
                } else {
                    row(i, &[])
                }
            })
            .collect()
    }

    /// Refs on rows: HEAD on `head` (a row) with `branch`, and `(kind, name, row)`.
    pub fn refs(
        branch: Option<&str>,
        head: Option<usize>,
        on: &[(RefKind, &str, usize)],
    ) -> RefsSeen {
        let mut entries: Vec<(RefKind, String, String)> = on
            .iter()
            .map(|(kind, name, row)| (*kind, (*name).to_owned(), sha(*row)))
            .collect();
        entries.sort();
        RefsSeen {
            head_branch: branch.map(str::to_owned),
            head_sha: head.map(sha),
            entries,
        }
    }

    /// Holds the first chunk until the test opens it, after telling the test it is held.
    pub struct Gate {
        pub entered: Mutex<Option<Sender<()>>>,
        pub open: Mutex<bool>,
        pub opened: Condvar,
    }

    impl Gate {
        pub fn new(entered: Sender<()>) -> Self {
            Self {
                entered: Mutex::new(Some(entered)),
                open: Mutex::new(false),
                opened: Condvar::new(),
            }
        }

        pub fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.opened.notify_all();
        }

        fn pass(&self) {
            if let Some(entered) = self.entered.lock().unwrap().take() {
                entered.send(()).unwrap();
            }
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.opened.wait(open).unwrap();
            }
        }
    }

    pub struct FakeSource {
        pub rows: Vec<ServerRow>,
        /// The `log_total` of every row; `None`: rows without one.
        pub total: Option<u32>,
        /// The `log_total` of the rows of the first chunks, one by call, before `total`.
        pub chunk_totals: Mutex<VecDeque<u32>>,
        /// What `refs()` answers, one by call; the last one stays.
        pub refs: Mutex<VecDeque<RefsSeen>>,
        pub email: Option<String>,
        /// `cancelled()` once this many chunks were asked.
        pub cancel_after_chunks: Option<usize>,
        pub gate: Option<Gate>,
        pub repository: bool,
        pub refs_calls: AtomicUsize,
        pub chunk_calls: AtomicUsize,
        pub email_calls: AtomicUsize,
    }

    impl FakeSource {
        pub fn new(rows: Vec<ServerRow>, refs: RefsSeen) -> Self {
            Self {
                total: Some(u32::try_from(rows.len()).unwrap()),
                rows,
                chunk_totals: Mutex::new(VecDeque::new()),
                refs: Mutex::new(VecDeque::from([refs])),
                email: Some("me@example.invalid".to_owned()),
                cancel_after_chunks: None,
                gate: None,
                repository: true,
                refs_calls: AtomicUsize::new(0),
                chunk_calls: AtomicUsize::new(0),
                email_calls: AtomicUsize::new(0),
            }
        }

        /// `refs()` answers these in turn, the last one from then on.
        pub fn refs_in_turn(self, refs: Vec<RefsSeen>) -> Self {
            *self.refs.lock().unwrap() = refs.into();
            self
        }

        pub fn set_refs(&self, refs: RefsSeen) {
            *self.refs.lock().unwrap() = VecDeque::from([refs]);
        }

        pub fn chunks(&self) -> usize {
            self.chunk_calls.load(Ordering::SeqCst)
        }

        pub fn refs_reads(&self) -> usize {
            self.refs_calls.load(Ordering::SeqCst)
        }

        pub fn email_reads(&self) -> usize {
            self.email_calls.load(Ordering::SeqCst)
        }
    }

    impl GraphSource for FakeSource {
        fn refs(&self) -> Result<RefsSeen, ErrorBody> {
            self.refs_calls.fetch_add(1, Ordering::SeqCst);
            let mut refs = self.refs.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(if refs.len() > 1 {
                refs.pop_front().unwrap()
            } else {
                refs.front().unwrap().clone()
            })
        }

        fn chunk(
            &self,
            _query: &GraphQuery,
            skip: u32,
            limit: u32,
        ) -> Result<Vec<ServerRow>, ErrorBody> {
            let call = self.chunk_calls.fetch_add(1, Ordering::SeqCst);
            if call == 0
                && let Some(gate) = &self.gate
            {
                gate.pass();
            }
            let start = usize::try_from(skip).unwrap().min(self.rows.len());
            let end = (start + usize::try_from(limit).unwrap()).min(self.rows.len());
            let total = self.chunk_totals.lock().unwrap().pop_front().or(self.total);
            Ok(self.rows[start..end]
                .iter()
                .map(|r| ServerRow {
                    log_total: total,
                    ..r.clone()
                })
                .collect())
        }

        fn user_email(&self) -> Option<String> {
            self.email_calls.fetch_add(1, Ordering::SeqCst);
            self.email.clone()
        }

        fn cancelled(&self) -> bool {
            self.cancel_after_chunks
                .is_some_and(|n| self.chunk_calls.load(Ordering::SeqCst) >= n)
        }

        fn repository(&self) -> bool {
            self.repository
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::GraphOrder;
    use serde_json::json;

    fn query(order: GraphOrder) -> GraphQuery {
        GraphQuery {
            order,
            text: None,
            author: None,
            path: None,
        }
    }

    #[test]
    fn a_chunk_asks_the_whole_view_in_the_snapshot_s_order() {
        let repo = AbsPath::new(std::env::temp_dir().join("r")).unwrap();
        for (order, name) in [
            (GraphOrder::Date, "date"),
            (GraphOrder::Grouped, "standard"),
        ] {
            let args = Command::VcsLog {
                repo: repo.clone(),
                query: chunk_query(&query(order), None, false, 0, 5000, 7),
            }
            .args(None);
            assert_eq!(
                args["query"],
                json!({
                    "branch": null, "path": null, "author": null, "text": null, "skip": 0, "limit": 5000,
                    "summaryOnly": true, "request": 7, "order": name,
                })
            );
        }
    }

    #[test]
    fn a_server_row_keeps_the_graph_s_fields() {
        let c: LogCommit = serde_json::from_value(json!({
            "id": "ABCDEF0123456789ABCDEF0123456789ABCDEF01", "shortId": "abcdef0",
            "parents": ["1111111111111111111111111111111111111111", "2222222222222222222222222222222222222222"],
            "graphParents": ["1111111111111111111111111111111111111111", "3333333333333333333333333333333333333333"],
            "graphDashed": [false],
            "author": "A", "email": "a@example.invalid", "timeMs": 5.0, "summary": "s",
            "commitTimeMs": 12_999.0, "onCurrentBranch": true, "logPosition": 4, "logTotal": 9,
        }))
        .unwrap();
        let row = row_of(c);
        assert_eq!(row.sha, "abcdef0123456789abcdef0123456789abcdef01");
        assert_eq!(row.graph_dashed, [false, false]);
        assert_eq!(row.parent_count, 2);
        assert_eq!(row.commit_time_s, 12);
        assert!(row.on_head && !row.boundary);
        assert_eq!(row.log_total, Some(9));
        let shallow: LogCommit = serde_json::from_value(json!({
            "id": "abcdef0123456789abcdef0123456789abcdef01", "shortId": "abcdef0",
            "parents": ["1111111111111111111111111111111111111111"], "graphParents": [],
            "graphBoundaryParents": ["1111111111111111111111111111111111111111"],
            "author": "A", "timeMs": 5.0, "summary": "s", "commitTimeMs": -3.0,
        }))
        .unwrap();
        let row = row_of(shallow);
        assert!(row.graph_parents.is_empty() && row.boundary && !row.on_head);
        assert_eq!((row.commit_time_s, row.log_total), (0, None));
    }
}
