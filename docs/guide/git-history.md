# The git history

The page can show the history of a project's repository: the log of the project, a folder or a file, one commit with
the files it changed, any two revisions compared — also what a branch did since it parted from `main` — who wrote
each line of a file (blame), and the commits that changed a block of lines. It works in every project, read-only ones
too, and while writing is paused: it only reads.

## What it reads, and how

Everything comes from the companion's server, through its restricted git: nothing a repository's configuration names
runs — no hooks, no fsmonitor, no filters (Git LFS included), no external diff or text conversion, no program that
checks signatures. The companion runs no git of its own for the history, in any project. The same reading rules as
everywhere else hold:

- a file read from a commit may be gone from disk; its path still follows the rules of paths (nothing outside the
  project, nothing under `.git`), and its text comes from git's own objects, not from the disk;
- what is read from disk — the files as they are now, blame of the file now — is a regular file inside the project,
  never a symlink;
- secret files are listed and shown marked as secrets, as everywhere ([Secret files](secrets.md));
- when the project is a folder inside a larger repository, the page sees only the project's files: a commit that also
  changed files elsewhere says how many, never which, and the project's log is the commits that touched its folder.

The page names a branch or a tag by its commit, which the companion gives it: nothing the page sends can be read by git
as an option or as another name. With the branches the companion also gives what the restricted git cannot see: the branch
each local branch tracks, how far it is from it, and the branches you switched to lately (HEAD's reflog) — read from
the repository's own files, running nothing ([Branches](branches.md)).

## The graph

The page can also draw the history as a graph: every commit of HEAD, of every local and remote branch and of every
tag, by date or grouped by merge (what a merge brought in, right under it), each on its lane, with the branches'
names. When the page opens the graph, the companion reads the structure of the whole log once — each commit's id,
its parents and children, its lane and colour — into a snapshot it keeps in memory, never on disk; the page then asks
for the rows it shows, a screen at a time, and the companion reads their summaries and authors from the server's log
as it needs them. A snapshot holds at most 250 000 commits (the oldest are left out beyond); the companion keeps
three at most, for all pages and projects together, and drops one nobody looked at for 10 minutes, those of a project
you remove, and all of them when it stops. After a commit, a fetch or a pull the next screen notices that the
branches moved, and the page opens the graph again.

Finding a commit, the branches that hold a commit, and two branches against each other (what each has that the
other has not, and where they parted) are answered from the snapshot alone.

The graph without a text or a path to filter by starts no program: the server reads the repository's objects itself
(an author is matched there too). With a text or a path — and for a project that is a folder inside a larger
repository — the server reads the commits as for the log with the same filters, through its restricted git, which
runs nothing a repository's configuration names; the edges across the commits a filter left out are drawn dashed.

## You

A commit is shown as yours when its author's address is your `user.email` of the repository — the same rule as the
last commit in the commit window. Blame has no addresses, so there it is your `user.name`.

## Limits

One page of the log holds at most 200 commits; a commit or a comparison lists at most 3000 files, the branches and tags
at most 2000 together, and the history of a block at most 200 commits — the page says when there are more. Blame of a
file of more than 100 000 lines, and a file above 5 MiB in a comparison, are refused. The log's next page is counted
by position: commits made in between can repeat one already shown, and the page leaves the repeat out. The graph
gives at most 200 rows of a screen at a time (with 30 rows above and below), 50 branches and tags on a row, 100
branches that hold a commit and 1000 commits a side when two branches are compared — the page says how many more.

Every value is in `welcome.limits` ([API reference](../api.md), Git history and Git graph).
