# Local history

The Projects page shows the earlier versions of a file and of a whole project, lets you compare any of them with the
file, and — in a writable ("mine") project — put one back. This page says where the versions come from, how the
companion watches a project's files, what is kept, where and for how long, what "while I was away" means, how to restore, how to delete the history, and every refusal
you can meet.

## Where the versions come from

The feed of a file (and of the project, page by page) merges three sources:

| Source | Labels | When a version is kept |
|---|---|---|
| The companion's own history (`companion`) | `External change` | while the companion runs, whether or not its server has the project open: each change on disk its own watching sees — by an editor, a script, `git checkout` — keeps the file as it is then; a new file too. At most one point a file every 2 seconds, and the last state is always kept; a binary file or one above 5 MiB gets a point without its content (at most one every 10 minutes). The changes of one batch are one group ("External change · 1800 files") |
| | `Deleted` | a file the companion knew is gone (a rename made outside is a `Deleted` and an `External change`): no content — the last one is in the point before it or in git |
| | `Saved` | after each write from the page that changed the file (a save, a new file, a restore, the text of a rollback): the bytes as they are on disk |
| | `Before save`, `Before edit`, `Before restore`, `Before rename`, `Before delete`, `Before create` | before every write from the page: the bytes that were there (`Before create` has no content) |
| | `Before delete`, `Before rollback` | one group per action: deleting a folder keeps a copy of each of its files, one group named "Before deleting the folder src/legacy"; discarding changes keeps a copy of each file, one group named "Before discarding changes" (below) |
| | `Before checkout` | before Smart or Force Checkout: the files with changes in the switch's way, one group named "Before switching main → feature" (a plain switch keeps no copies: it writes only committed files) |
| | `Uncommitted when added`, `Uncommitted when made writable` | when you add a project, and when you make it writable: every file with uncommitted changes (what git does not hold) |
| | `Changed while away`, `Deleted while away` | when the companion starts again: what changed or went while it was not running (see below) |
| The server's local history (`server`) | `External change`, `Saved`, `Deleted` | its versions from before the companion watched the project itself (`devtab history status <folder>` says from when); its later ones are not shown — the companion records that time itself. With `devtab history watch server`, all of them, as before |
| | | with `devtab history watch server` only, the companion's `External change` keeps what the server's history leaves out: in a batch of more than 400 changed files, the files from the 401st on (the server takes at most 500); files above 2 MiB (up to 5 MiB); files that are not UTF-8 |
| Commits (`commit`) | the commit's subject | the last 100 commits that changed the file |

Why the companion keeps a history of its own: its server records only while it has the project open, nothing beyond
500 files of one batch, no file above 2 MiB or not in UTF-8, keeps secrets git does not ignore, does not notice when
the system lost file events, and — most important — keeps **not what a restore overwrites**. Tried on the pinned
server: a version written a moment before a restore, and a version written while the server was stopped, were lost
for good; the companion's own history keeps them. The server's history stays readable for the versions it kept before
the companion watched the project itself, and ages out by its term.

## Renamed and moved files

When you rename or move a file or a folder on the Projects page, the companion keeps where it went, and the file's
history goes on: its versions from before, under the old name, are listed below the line "Renamed from …", and you can
compare them and restore them into the file as it is named now (the name stays). A folder's files each go on the same
way; a file made in the folder later starts its own history. A rename made outside — in a terminal, in another
program — is not followed: the old name shows as deleted and the new one starts anew. The link lives as long as the
copy taken before the rename; up to 32 renames back are followed (`welcome.limits.maxRenameHops`). A page that does
not ask for it (`renames`) gets each path's own versions, as before.

## Actions of several files, and your git operations

When the Projects page writes several files in one action, the companion keeps a copy of each file as before, and puts
the copies together in one **group**: one name and one time on every copy. The project's feed shows a group as one row
with the number of files — "Before deleting the folder src/legacy · 37 files" — and lists its files when you open it;
each file's copy is compared and restored as any other. A file of a deleted folder is the exception: its copy can be
opened and its text copied, but comparing it with the file or restoring it needs the folder there again (create the
folder first; until then the page is told `not-found`).

| Action on the page | Group | What is in it |
|---|---|---|
| deleting a folder | "Before deleting the folder src/legacy" | a copy of each file of the folder (a binary file, or one above 5 MiB, is noted without its content) |
| Discard changes (the Commit panel) | "Before discarding changes" | a copy of each file, and a note for each path that had no file |
| Smart or Force Checkout | "Before switching main → feature" | the files in the switch's way |

An action keeps its group even for one file. Deleting one file, a save, a rename (of a folder too: its files move with
it, nothing is copied) and a restore keep one copy without a group; a pull and a plain switch keep none (they write
only committed files). A group lives
and goes as a whole: when the project's size runs out, the whole group goes or stays. Two actions never share a group,
even with the same name in the same millisecond.

The companion also marks **your git operations on the Projects page** in the project's feed, after each succeeded:

| Operation | Mark |
|---|---|
| a commit | "Commit 3f9a1c2 to main" ("Commit 3f9a1c2" on a detached HEAD) |
| undoing the last commit | "Undo commit 3f9a1c2" |
| a push | "Push of 2 commits to origin/main" |
| a pull that brought commits | "Pull of 3 commits from origin/main" |
| a switch of branch | "Checkout main → feature" (after Smart or Force Checkout, above the group of its copies) |

Only what is done on the page is marked: what you do with git in a terminal or another program is not, nor a fetch, a
branch renamed or deleted, discarded changes (their group is the record), or an operation that failed, was refused or
changed nothing (a pull with nothing new, a switch to the branch you are on). These marks are labels the companion
puts: `devtab history labels` lists them with the operation as their kind, `devtab history unlabel` deletes one, and
they cannot be renamed. They count against the 1000 marks a project keeps; at the limit the operation goes on and no
mark is put.

## How the companion watches a project

The companion watches the folder of every added project itself, from its start until it stops, whether or not its
server has the project open; `devtab add` starts the watching of a project, `devtab remove` stops it. `devtab pause`
does not: it stops the page's writes, and the history is wanted most then.

| System | How | When the system cannot |
|---|---|---|
| macOS | FSEvents, one watch of the whole folder | the system says it lost events: the companion checks the whole project |
| Linux | inotify, one watch for each folder git does not ignore (the server has its own: two for each folder) | the folder is checked every 2 seconds instead (a poll); `devtab doctor` names the limit — `fs.inotify.max_user_watches` or `fs.inotify.max_user_instances` — and the `sysctl` command that raises it |
| Windows | `ReadDirectoryChangesW`, one watch of the whole folder | the system does not say when it lost events: the companion checks the project after each large batch and every hour |

The companion keeps a list of what it last saw of each file — its size, its time and, once it read the file, the hash
of its content (`tree.json`) — but no copy of the project: when it first watches a project it walks the folder for the
names and sizes only, and keeps copies only of the uncommitted files (`Uncommitted when added`); a file committed and
unchanged is in git. A change is compared with that list: the same content gets no point.

It **checks the whole project** against the list — the walk reads only the files whose size or time changed — when it
starts ("While I was away"), when the system says it lost events or too many changes waited, after a batch of more
than 500 files once the project was quiet for 2 seconds, and every hour (after a sleep of the computer, at once). A
check that found changes no event reported records them (`External change`, `Deleted`) and leaves a gap: the page
says "the history may be incomplete: the system did not report some file changes from … to …" — the last state of
each file is kept, a version written and overwritten meanwhile is not. When the system said it lost events there is a
gap even if the check found nothing.

What the page writes, the place that wrote it tells the watching: a save is one `Saved`, never also an `External
change`; a rename or a delete on the page gives no `Deleted` (the history goes on under the new name, "Renamed and
moved files" above). Your git operations on the page are changes on disk like any other: the files a switch of branch
changed are one group `External change`, next to the mark of the switch.

A project whose folder is not there is not watched (the companion looks every minute whether it came back, then
checks it); a project on a network volume is neither watched nor polled. A project of more than 200,000 files (not
counting what git ignores) is watched all the same, but a check of the whole project looks only at the files it knows.

```text
$ devtab history status ~/code/app
Local history of ~/code/app (p_abcdefgh23)
  term          5 working days (default)
  size          512 MiB per store (default)
  copies        1204 versions, 38.0 MiB in snapshots/p_abcdefgh23/, the oldest from 2026-12-08 (UTC)
  watching      the companion's own since 2026-12-13 09:02 (UTC), by the system's file events; 12,480 files known
  last check    of the whole project 2026-12-13 14:02 (UTC): nothing missed
  today         214 changes kept, 9 unchanged, 31 left out, 3 without a version (2 binary or above 5 MiB, 1 no room)
  server        its own history is shown for versions older than 2026-12-13 09:02 (UTC); 12.4 MiB in server-home/data/history/3f9a1c2b7d4e5f60/
```

`devtab history status` (every project) has a line `watching` and a column `WATCHING` (`events`, `every 2 s`, `not
watched`, `server`); `devtab doctor` a line `history watching` for each thing that keeps a project from being watched
by events — a limit of the system with its command, a folder not there, events lost in the last 24 hours, the reserve
reached.

**Back to the server's history, for one release.** `devtab history watch server` stops the companion's watching and
lets the server's history record the changes made outside the page again, as before this version (with the top-up of
what it leaves out); `devtab history watch own` turns the companion's on again, from that moment. Changes both
recorded meanwhile show twice in a file's history; nothing is lost. The next release removes `server`.

```text
$ devtab history watch
Changes made outside the page are recorded by the companion's own watching (the default).
  p_abcdefgh23  ~/code/app   watched since 2026-12-13 09:02 (UTC), 12,480 files known
  p_k2m4n6p8q0  ~/code/lib   watched since 2026-12-13 09:02 (UTC), checked every 2 seconds: the inotify watch limit is exhausted (fs.inotify.max_user_watches); raise it, e.g. `sudo sysctl -w fs.inotify.max_user_watches=524288`
  p_z9y8x7w6v5  ~/work/mono  not watched: the folder is not there
`devtab history watch server` goes back to the server's own history; that way is kept for one release.
```

## What the companion's copies leave out

- `.git` (never read), files git ignores (every `.gitignore`, the repository's `info/exclude`, your global excludes
  file of git; a nested repository by its own rules — a `.ignore` file is not read), and the names the server's
  history left out: the folders `node_modules` and `target`, `*.pyc`, `*.pyo`, `*.rbc`, `*.yarb`, `*~`, `.DS_Store`,
  `.hg`, `.jj`, `.svn`, `CVS`, `__pycache__`, `_svn`, `vssver.scc`, `vssver2.scc`, `Thumbs.db`, `desktop.ini`, and
  the server's temporary files (`.*.openidea-tmp-*`). None of these is opened.
- The content of binary files (a NUL byte near the start) and of files above 5 MiB: a change of one gets a point that
  says when, "No version kept".
- **Secrets**: `.env`, `.env.*`, keys (`*.pem`, `*.key`, `id_rsa*`, …), `.npmrc`, `.netrc`, credentials and the
  other names the companion treats as secrets, yours included; not templates such as `.env.example`
  ([Secret files](secrets.md)). Their content never goes into the companion's copies. (The server's
  own history keeps them in the versions it kept before the companion watched the project itself — it cannot be told
  otherwise; the page may read secrets, never write them.)
- Anything that is not a regular file inside the project: a file is read without following a symlink, and only when
  every folder on its way is the folder itself.
- What you exclude:

  ```sh
  cd ~/code/app
  devtab history exclude '*.log'              # a name anywhere
  devtab history exclude 'fixtures/large/'    # a folder, from the project's root
  devtab history include '*.log'              # take a pattern back
  ```

  `*` stands for any run of characters in a name, `?` for one character, `**` for any number of folders; a pattern
  without `/` matches a name anywhere, one with `/` matches from the project's root, and either matches a folder's
  contents; a trailing `/` matches folders only. A pattern changes only the automatic copies (the points of the
  companion's own watching, baseline, while away, top-up) from the next change on: **the copy kept before a write from the page is always kept**, since without it the write could not be
  undone. Copies already kept stay until they age out or you purge. The defaults above cannot be taken back.

## Where it is kept, and how much space it takes

Everything is in `~/Library/Application Support/DevTab.Dev/`, readable only by you (folders 0700, files 0600):

- `server-home/data/history/<key>/` — the server's history of one project (`<key>` is derived from the project's
  folder; the folder's path is written in its `project-root` file);
- `server-home/data/index/<key>/` — not history: the server's index of the project's names (`index.redb`, for
  completion and navigation by name; another `<key>`, also derived from the folder). It is deleted when the project
  is removed and by a purge, and built anew when the project is opened again;
- `snapshots/<project id>/` — the companion's copies: `points.jsonl` (when, which file, which label),
  `blobs/` (the contents, compressed, named by their SHA-256: the same content is kept once), `known.json` (when the
  companion last watched the project, the gaps, which paths it saw as regular files), `renames.jsonl` (where the
  page renamed or moved a file or a folder to, one line each; no content), `tree.json` (what the companion last saw
  of each file: its path, size, time and, once read, the hash of its content — no content) and `watch.json` (when the
  companion's own watching of the project began, and when it last checked the whole folder);
- `history-report.json` — not history: the counts of `devtab history report` (below), by project id and day, no
  path.

How long: by default five **working days** (days, in UTC, on which a version was kept; days without one do not
count) and at most 512 MiB per project, **in each of the two stores** — the server's history and the companion's
copies — the oldest going first. Both are a setting (`devtab history keep`, below): a project's own value comes
first, then the one for all projects, then the default, each value on its own. Each store counts its own working
days (the server keeps a version when its watcher sees a change, the companion at its own moments), so the oldest
version of one store may be older than the other's. A copy kept before a write from the page lives at least 24 hours,
whatever the term and even above the project's size. All the companion's copies together never take more than 2 GiB:
when that is reached — or when less than 2 GiB is free on the disk of the project or of the companion's state — the
page's writes are refused (`disk-low`) and no new automatic copy is kept; older copies are never thrown away to make
room. Automatic copies — the points of the companion's own watching, the baseline, the copies while away — stop
already 256 MiB below the 2 GiB: that room is the page's, so that its writes and their copies go on; a change met then
gets a point without its content ("No version kept"), and the next change once there is room gets a whole one. A
project whose watching added 64 MiB since its last retention is retained at once, so that a noisy project gives up its
own old copies, not the room of the others. These two limits protect the disk and are not settings. `devtab history status` and `devtab doctor` show how
much the copies take, and the page's problems list says when the budget is reached.

### Changing how long

```sh
cd ~/code/app && devtab history keep --days 30     # this project: 30 working days
devtab history keep --all --days 10                # every project without its own (and open files)
devtab history keep --project p_abcdefgh23 --size 1GiB
devtab history keep --all --reset                  # back to 5 working days and 512 MiB
devtab history status                              # the values, where they come from, the room taken
devtab history status ~/code/app                   # one project in more detail
```

The term is 1 to 365 working days; the size 64 MiB to 2 GiB per store, written with its unit (`512 MiB`, `1 GiB`).
There is no term without end: the budgets remain, so old versions would go by size anyway. The values are kept in
`config.toml` (`[history]` and `[history.projects.<id>]`); only you change them — the page shows them in its
settings and cannot change them.

**A shorter term or a smaller size removes versions at once.** The command lists, store by store, how many versions
of the companion's copies go and how much room they free, and which open projects it opens again in its server — the
server prunes its own history by the new value as it opens them — and asks you to type the project's folder name
(`all` for `--all`); `--yes` skips the question. A longer term removes nothing, and does not bring back versions
removed before. A removed project keeps its own value while its id is remembered; a purge forgets both.

```text
$ devtab history keep --all --days 2
The command line asks to keep less local history.
Every project without a term of its own will keep 2 working days and 512 MiB per store. Removed now from the companion's copies:
  ~/code/app  (p_abcdefgh23)    812 versions   96.4 MiB
  open files                      0 versions
and, as the companion reopens them in its server, the server's versions older than 2 working days of ~/code/app. This cannot be undone.

Type all to confirm, or press Enter to cancel:
```

You can also edit `config.toml` while the companion is stopped (`devtab stop`, edit, `devtab start`); it then
applies the values without asking: its copies at the first retention after the start, the server's history as the
projects open. A running companion writes the whole file at its next change, so an edit made meanwhile is lost. A
value out of its bounds makes the whole file unused: the companion starts without projects and says why in `devtab
doctor` — nothing is deleted then, and before the file is written again it is kept beside as `config.toml.not-read`. A
name the companion does not know is left out, stays in the file and is named by `devtab doctor`.

A project's `.openidea/settings.toml` may name `files.localHistoryDays` or `files.localHistoryMaxMb` only with the
values the companion keeps for it: with any other value the companion does not open the project again (see
"Refusals" below). `devtab history keep` says so when it applies to the project.

**Before installing 0.1.0, 0.1.1 or 0.1.2 over this version**, run `devtab history keep --all --reset` and `devtab
history keep --project <id> --reset` for each project with its own term: those do not read a `config.toml` that has
`[history]`, and start without projects.

Removing a project (`devtab remove`) keeps its history (only the server's index of it is deleted); adding the same
folder again brings it back with the same id.

## "While I was away"

The companion keeps history only while it runs. When it starts again — also after its server failed and ended it —
and when you add a removed project again, it compares what is on disk with what it last saw:

- every file whose size or time differs from what the companion last saw of it (`tree.json`), and every new file,
  is read; one with content it does not hold already gets a copy `Changed while away` — all of them one group. (The
  first start of this version has no such list yet: it looks, as before, at every file the server's status names and
  every file it saw before, **modified since the companion last watched**; so does `devtab history watch server`.);
- a file it saw before that is gone gets a point `Deleted while away` (its last content is in earlier points or in
  its commits); the file is in the project's list of deleted files, also when that point is its only one, and is
  restored from an earlier point or a commit;
- the stretch from when it last watched to now becomes a **gap**: the page is told (`history.gap`) and shows "the
  history is incomplete: the companion did not run from … to …".

What a gap means: only the **last** version of each file changed meanwhile is kept. A version written and overwritten
again while the companion was not running is not anywhere — commit or keep the companion running (autostart) to keep
those. A file changed and committed meanwhile is in git, and its commit is in the feed.

"When it last watched" is noted every minute and when the companion stops (`devtab stop`); after a crash, the minute
before it may show up as "Changed while away" too.

## How complete the history is: `devtab history report`

The companion counts, on this machine, how often its history had a hole — how many working sessions, the gaps by
their cause, the file events the system lost, the changes kept without their version — so that how complete the
history is can be seen in numbers. `devtab history report` prints the counts; it judges nothing.

- A **working session** is a project's day (UTC) on which the server reported a change to its files, or the
  companion kept a version of one. Work across midnight UTC counts as two. It is not the working day of the
  history's term (a day on which something was kept, `devtab history keep`): one says how long to keep, the other
  whether something could be lost.
- A **hole** is one of three things, counted on the day the companion noticed it: a gap that found changed files
  ("While I was away"); file events the system lost while the companion was running (it checked the whole project
  then — "How the companion watches a project"); a change kept without its version for lack of room, or whose point
  could not be written. A gap without changed files (nothing could be lost) and the gap of a project you removed and
  added again are counted, not holes.
- A gap's **cause**: the companion's last run ended with `devtab stop` or the menu bar's Quit; it ended because its
  server failed; it ended without `devtab stop` (the system's shutdown or log out, a crash, a kill — also
  `systemctl --user stop` and the Task Scheduler stopping it, which send no word the companion hears); before
  counting began; the project could not be opened and opened later (with the companion's own watching this does not
  happen any more: it watches a project its server did not open); it was added again after its removal; or file
  events were lost while the companion ran.

A second number says how many of the sessions with a hole had it **while the companion was running** (lost events,
a change without its version, a project opened late).

```text
$ devtab history report
History report, 2026-12-20 – 2027-01-25 (UTC). Counting began 2026-12-20; the last 90 days are kept.

Sessions with a hole: 3 of 37 (while the companion was running: 2)
  A working session is a project's day (UTC) with a change to its files or a version kept.
  A hole: a gap with changed files, file events the system lost, or a change kept without its version for lack of room.
…
```

Below come the gaps by cause (how many, how many with changes, their length together and the longest, the versions
kept and the changed files that could not be kept), the line "file events were lost (the companion checked the whole
project)", the changes recorded and those kept without a version for lack of room or not written, the starts of the
companion, and each project. With `devtab history watch server` also the batches of the server's file events above
400 and 500 files, with the files left without a version of the server and without any, and the batches not looked
at — counted, but no holes any more. `--project` shows one project (also a removed one); `--json` prints one JSON
object with project ids and numbers only, to attach to a discussion; `--reset` starts counting again for every
project — the history itself is not touched. `devtab doctor` sums the report up in one line: "history report: 37
working sessions since 2026-12-20, 3 with a hole".

**Not measurable**, and not counted: how many versions of a file were written and overwritten while nothing watched
(a check sees only the last); writes to one file closer than 2 seconds, which the companion keeps as one point; files
git ignores.

Nothing leaves this machine. The counts live in `history-report.json` in the state folder — project ids, days and
numbers, never a path or a file's content — for the last 90 days (UTC), written every minute and when the companion
stops. A project whose id the companion forgot leaves it. A purge of a project's history does not clear its counts:
that there were holes stays true.

## Restoring a version

In a writable project, open a version on the page and choose to restore it. The page shows the difference between the
file and that version first, and says that the current version is kept.

1. The companion checks that the file is still what the page showed (`conflict` otherwise — nothing is written).
2. It keeps a copy `Before restore` of the file as it is, always.
3. It writes the version over the whole file, through the same write policy as a save: the file keeps its encoding,
   byte order mark and line ends (a CRLF file stays CRLF). A file that is gone is created again with its folders
   (UTF-8, LF).

A point that keeps no version — `Before create`, `Deleted while away`, a `Before …` of a binary file or of one above
the text limit, the commit that deleted the file — is in the feed to say when something happened; it cannot be opened,
compared or restored (the page knows it from the point's `content`).

**To undo a restore**, restore its `Before restore` copy the same way — that is a restore too, and can be undone
again. To take back only a part of a version, open it in "Compare code" next to the file, move the parts you want, and
save.

## Labels

A label names a moment in the history of the whole project — "before refactoring", "tests pass", "before the demo".
It copies nothing and changes nothing in the project: it is a name for a time. Later you can see what changed since,
and compare a file with how it was at that moment, or put that version back.

Put one on the page (the History panel's "Put label…", in a writable project) or in a terminal, in any added project,
read-only ones too, and while writing is paused:

```sh
cd ~/code/app && devtab history label "before refactoring"     # a label now
devtab history labels --project ~/code/app                      # the labels, newest first
devtab history relabel --project p_abcdefgh23 m_k3j5h7g9a2 "before the parser rewrite"
devtab history unlabel --project p_abcdefgh23 m_k3j5h7g9a2      # delete one
```

A name is 1 to 100 characters after the spaces around it are trimmed, without a line end, a tab or an invisible or
bidirectional character; two labels may have the same name (their times and ids tell them apart). A project keeps at
most 1000 labels, the marks of your git operations among them. Only the companion keeps them, in
`snapshots/<id>/marks.jsonl` next to its copies, readable only by you; the server's history has none.

**Where they show.** In the project's feed, among the versions, by their time. "Changes since" on a label shows only
what changed after it. In a file's feed a label shows once the file has a version from before it, with the file as it
was at the label:

- a version of the feed holds it — compare it with the file now, open it in "Compare code", or restore it;
- "Unchanged since this label" — no change of the file is known after the label;
- "The file did not exist at this label";
- "No version of this file at this label is kept" — the history has a hole there (for example a binary file, or a
  change while the companion was not running).

The companion works the state out from what each version means: the server's versions and the companion's copies of
a reconciliation hold the file as it was after a change; the companion's "Before …" copies hold it as it was before a
write. A version taken in the same millisecond as the label counts as before it when it is the file after a change,
and as after it when it is a copy taken before a write.

**How long.** A label lives as long as the versions around it: retention counts a day with only a label as a working
day, and a label goes with the versions of its day. `devtab history purge` deletes the labels with the copies;
`devtab remove` keeps them, and they come back when the folder is added again. Renaming keeps a label's time; deleting
one cannot be undone — put it again, and it gets the time of now.

## Deleting the history

```sh
cd ~/code/app && devtab history purge          # asks you to type the folder's name
devtab history purge ~/code/app --yes          # without the question (scripts)
devtab history purge p_abcdefgh23 --yes        # by id, also for a removed project
```

The companion closes the project in its server, deletes the server's history folder of that project, the server's
index of it and its own copies (also the copies kept before the page's writes, the record of gaps and the labels), and opens the
project again; history starts anew, and the server builds the index anew. The project's files and its git history are not touched, nor is any other folder. It cannot be undone.
A removed project can be purged too; its id is then forgotten (adding the folder again gives a new id).

The page can ask for the same ("Delete history"). That needs the companion's own window, which this version does not
have: the page shows the command above to run in your terminal.

## Refusals, and what to do

| What you see | When | What to do |
|---|---|---|
| `not-mine` — "the project is read-only (view); this needs a writable one" | restoring in a read-only project | `devtab add --write` in the project's folder, if you want the page to write there |
| `conflict` — "the file changed on disk since it was read; nothing was written" | the file changed since the page showed it (`currentHash`), or the page thinks a file is gone that exists | read the file again on the page and choose again |
| `not-found` — "the point is not one of this file's" | the version belongs to another file | pick a version from this file's feed |
| `not-found` — "no such file or folder in the project" | the path is a symlink (to anywhere), a folder, outside the project, or the version is not served: a server version of a file that is gone and that the companion never saw as a regular file, or after it saw a symlink there; a copy that was removed by retention or a purge | the history of a symlink is never shown or restored — the server would have kept what the link pointed to |
| `secret-file` | restoring a secret (`.env`, keys, …) | secrets are read-only from the page; restore them in your own editor (`history.content` shows the text) |
| `protected-path` (`git-dir`, `symlink`, `read-only-file`) | a path under `.git`, a symlink, a file that is read-only on disk | as for a save; the companion does not change these |
| `outside-project` | a folder on the way leads out of the project | as for a save |
| `not-encodable` | the text of the version has characters the file's encoding cannot hold, or a copy that is not UTF-8 would go into a file that is not `windows-1252` (or into a new file) | restore another version, or change the file's encoding in your editor |
| `too-large`, `binary` | the version or the file is above 5 MiB, or the file on disk is binary | restore large and binary files with git or Time Machine |
| `disk-low` | less than 2 GiB free, or the companion's copies reached 2 GiB | free space; `devtab history purge` in a project's folder frees its copies |
| `rate-limited` | more than 10 writes a second for the whole companion | the page retries |
| `not-mine` — "the project is read-only (view); this needs a writable one" | putting, renaming or deleting a label on the page in a read-only project | put it in a terminal: `devtab history label --project <id> "<name>"` |
| `too-many-marks` (`data.limit`) | a new label while the project keeps 1000 | delete some (`devtab history labels`, `devtab history unlabel`) |
| `invalid-params` (`field: name`) — "a label's name is 1 to 100 characters, with no control or invisible character"; in a terminal the same words, exit code 3 | an empty name, one above 100 characters, or one with a line end, a tab or an invisible character | choose another name |
| `invalid-params` (`field: mark`) — "only a label a person put can be renamed"; in a terminal exit code 3 | renaming a mark the companion put | delete it instead, or leave it |
| `not-found` — "no such label"; in a terminal "no such label in this project", exit code 1 | the label was deleted meanwhile (by another page or the terminal), or went with its day | `devtab history labels` lists the labels kept |
| `confirmation-unavailable` (`data.command`) | the page asked to delete the history: this version has no window | run the command it shows in your terminal |
| `confirmation-unavailable` — "… run it in your terminal: devtab history purge … --yes" | `devtab history purge` without a terminal to ask on | run it in a terminal, or add `--yes` |
| `confirmation-declined` | you typed another name, or did not answer within 120 seconds | run it again |
| "`<pattern>` is not excluded" (exit code 3) | `devtab history include` with a pattern that was not excluded | the message lists the patterns excluded now |
| "the pattern has an empty, `.`, `..` or `.git` part" and the other pattern messages (exit code 3) | a pattern the companion does not accept | write it as described above |
| "no such project" (exit code 1) | `devtab history …` for a folder or id the companion does not know | `devtab list` shows the projects |
| "--days N: a whole number of working days from 1 to 365", "--size …: a whole number of MiB from 64 MiB to 2 GiB" (exit code 1) | `devtab history keep` with a value out of its bounds | choose a value within them |
| "say --days, --size or --reset", "--project and --all cannot go together", "--reset takes no --days or --size" (exit code 2) | `devtab history keep` without a value, or with options that do not go together | `devtab help history keep` |
| `confirmation-unavailable` — "removing versions needs your answer on a terminal; … --yes" (exit code 3) | `devtab history keep` with a shorter term without a terminal to ask on | run it in a terminal, or add `--yes` |
| "project … is not opened: its .openidea/settings.toml sets files.localHistoryDays = …, but the companion keeps … for this project" | the project's settings layer names another term or size than the companion keeps for it | remove the key, or set the same value (`devtab history status <folder>` shows it) |
| "project … is not opened: the server's settings could not be written before opening it …" | the companion cannot write the server's settings file (`server-home/config/`) | free disk space or fix the folder's permissions; the companion tries again every minute |

The journal (`devtab journal`) has a line for each restore (how many files, the rule when the file runs code), each
purge (how many server folders), each change of patterns (how many patterns), each change of the term
(`history.keep`: the values, how many versions and bytes went, how many projects were opened again, how it was
confirmed) and each label put, renamed or deleted (its kind) — never a path, a pattern, a label's name or a
content. A group of copies and a mark of a git operation add no line of their own: the action's line is there already.
