# Local history

The Projects page shows the earlier versions of a file and of a whole project, lets you compare any of them with the
file, and — in a writable ("mine") project — put one back. This page says where the versions come from, what is kept,
where and for how long, what "while I was away" means, how to restore, how to delete the history, and every refusal
you can meet.

## Where the versions come from

The feed of a file (and of the project, page by page) merges three sources:

| Source | Labels | When a version is kept |
|---|---|---|
| The server's local history (`server`) | `External change`, `Saved`, `Deleted` | while the companion runs and the project is open: a change on disk (the file as it was, if it is UTF-8 text of at most 2 MiB), a save from the page (its text, with LF line ends, without a byte order mark), a deletion |
| The companion's own copies (`companion`) | `Before save`, `Before edit`, `Before restore`, `Before rollback`, `Before rename`, `Before delete`, `Before create` | before every write from the page: the bytes that were there (`Before create` has no content) |
| | `Before checkout` | before Smart or Force Checkout: the files with changes in the switch's way, one group named "Before switching main → feature" (a plain switch keeps no copies: it writes only committed files) |
| | `Uncommitted when added`, `Uncommitted when made writable` | when you add a project, and when you make it writable: every file with uncommitted changes (what git does not hold) |
| | `Changed while away`, `Deleted while away` | when the companion starts again: what changed or went while it was not running (see below) |
| | `External change` | what the server's history leaves out: in a batch of more than 400 changed files, the files from the 401st on (the server takes at most 500); files above 2 MiB (up to 5 MiB); files that are not UTF-8 |
| Commits (`commit`) | the commit's subject | the last 100 commits that changed the file |

Why the companion keeps copies of its own: the server keeps nothing while it is not running, nothing beyond 500 files
of one batch, no file above 2 MiB or not in UTF-8, and — most important — **not what a restore overwrites**. Tried
on the pinned server: a version written a moment before a restore, and a version written while the server was
stopped, were lost for good; only the companion's copies keep them now.

## What the companion's copies leave out

- `.git` (never read), files git ignores, binary files (a NUL byte near the start), files above 5 MiB.
- **Secrets**: `.env`, `.env.*`, keys (`*.pem`, `*.key`, `id_rsa*`, …), `.npmrc`, `.netrc`, credentials and the
  other names the companion treats as secrets, yours included; not templates such as `.env.example`
  ([Secret files](secrets.md)). Their content never goes into the companion's copies. (The server's
  own history does keep them — it cannot be told otherwise; the page may read secrets, never write them.)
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
  contents; a trailing `/` matches folders only. A pattern changes only the automatic copies (baseline, while away,
  top-up): **the copy kept before a write from the page is always kept**, since without it the write could not be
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
  companion last watched the project, the gaps, which paths it saw as regular files).

How long: five **working days** (days on which a version was kept; days without one do not count) and at most
512 MiB per project, for each source; the oldest go first. A copy kept before a write from the page lives at least a
day, even above the project's 512 MiB. All the companion's copies together never take more than 2 GiB: when that is
reached — or when less than 2 GiB is free on the disk of the project or of the companion's state — the page's writes
are refused (`disk-low`) and no new automatic copy is kept; older copies are never thrown away to make room.
`devtab doctor` shows how much the copies take, and the page's problems list says when the budget is reached.

Removing a project (`devtab remove`) keeps its history (only the server's index of it is deleted); adding the same
folder again brings it back with the same id.

## "While I was away"

The companion keeps history only while it runs. When it starts again — also after its server failed and ended it —
and when you add a removed project again, it compares what is on disk with what it last saw:

- every file the server's status names (changed tracked files, files neither tracked nor ignored) and every file the
  companion saw before, **modified since the companion last watched** and with content it does not hold already, gets
  a copy `Changed while away`;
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

## Deleting the history

```sh
cd ~/code/app && devtab history purge          # asks you to type the folder's name
devtab history purge ~/code/app --yes          # without the question (scripts)
devtab history purge p_abcdefgh23 --yes        # by id, also for a removed project
```

The companion closes the project in its server, deletes the server's history folder of that project, the server's
index of it and its own copies (also the copies kept before the page's writes, and the record of gaps), and opens the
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
| `confirmation-unavailable` (`data.command`) | the page asked to delete the history: this version has no window | run the command it shows in your terminal |
| `confirmation-unavailable` — "… run it in your terminal: devtab history purge … --yes" | `devtab history purge` without a terminal to ask on | run it in a terminal, or add `--yes` |
| `confirmation-declined` | you typed another name, or did not answer within 120 seconds | run it again |
| "`<pattern>` is not excluded" (exit code 3) | `devtab history include` with a pattern that was not excluded | the message lists the patterns excluded now |
| "the pattern has an empty, `.`, `..` or `.git` part" and the other pattern messages (exit code 3) | a pattern the companion does not accept | write it as described above |
| "no such project" (exit code 1) | `devtab history …` for a folder or id the companion does not know | `devtab list` shows the projects |

The journal (`devtab journal`) has a line for each restore (how many files, the rule when the file runs code), each
purge (how many server folders) and each change of patterns (how many patterns) — never a path, a pattern or a
content.
