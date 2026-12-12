# Opening one file

`devtab open <file>` shows one file on the Projects page — also a file outside your projects: a note, `~/.zshrc`, a
configuration file somewhere on the disk. The page can read it and, unless one of the rules below makes it read-only,
save it, the way a plain text editor would. Finder's Open With does the same once you turned it on
([Open With and links](open-with.md)).

## Open a file

```sh
devtab open ~/notes/todo.md                 # a note
devtab open src/main.rs --line 42:7         # at line 42, column 7 (counted from 1); --line 42 for the line only
devtab open ~/.zshrc --read-only            # read-only, even where it could be written
```

A relative path is taken from the current folder. If a DevTab.Dev page is connected, the one you focused last shows
the file at once:

```text
$ devtab open ~/notes/todo.md
Opened ~/notes/todo.md on the DevTab.Dev page: editable.
To undo: devtab files forget ~/notes/todo.md
```

If no page is open, the companion starts your browser in the profile that holds the extension, on the extension's
page, which then shows the file ("Started Google Chrome; the DevTab.Dev page opened ~/notes/todo.md: editable.").
Which browser and profile, what happens when that fails, and how to only be told instead: [The browser and its
profile](browser.md). Either way the file waits two minutes for a page; a page you open meanwhile takes it.

No window asks you anything: running the command in your terminal is your consent. A program in a sandbox the
companion recognises cannot reach it (exit code 3).

A file **inside a project you added** is not opened on its own: it opens as that project's file, with the project's
class ("Opened ~/code/app/src/main.rs on the DevTab.Dev page: in the project p_abcdefgh23 (writable)."), and there is
nothing to forget afterwards. A file under a project's `.git` is never opened ("files under .git are never opened").

## How it differs from a project

An open file is one file and nothing around it:

- **no git** — no status, no diff, no commit, no hooks;
- **no tree** — the companion never lists the file's folder, reads no other file there (not even an
  `.editorconfig`) and creates, renames or deletes nothing;
- **no folder settings** — the companion's server is not started on the folder; the companion reads and writes the
  file itself.

A save works as a text editor's: the companion compares the text on disk with the version the page started from (a
change made meanwhile is a `conflict`, never overwritten), keeps a copy of what was there (below), writes the new text
into a temporary file beside it, looks once more that the file is still the same one, and renames the temporary file
over it. The file keeps its permissions, its byte order mark and its line ends; a file that mixes CRLF and LF gets the
line end most of its lines had.

Binary files and files above 5 MiB are not opened.

## When a file opens read-only

| What `devtab open` says | `devtab files list` | When | Why |
|---|---|---|---|
| "read-only (a secret)" | `[read-only: secret]` | a secret's name (`.env`, `.env.*`, keys, `.npmrc`, `.netrc`, credentials, …, and names you added — [Secret files](secrets.md); a file open already becomes read-only when you add its name), or a file in `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube`, `~/.azure`, `~/.config/gh`, `~/.config/gcloud`, `~/.docker/config.json`, the keychains, the browsers' data folders or the companion's own state folder — also when you open it through a symlink, or a symlink with such a name | the page may read secrets, never change them; edit them in your own editor |
| "read-only (not on a local disk)" | `[read-only: remote]` | the file is on a volume that is not local (a network share) | the companion writes open files only on a local volume |
| "read-only (not UTF-8 text)" | `[read-only: not-utf8]` | the file is not UTF-8 | it is shown (as `windows-1252`), never written |
| "read-only (you cannot write it)" | `[read-only: read-only-file]` | the file has no write permission for its owner, or it belongs to someone else | the companion does not change permissions or owners |
| "read-only (as asked)" | `[read-only: requested]` | `devtab open --read-only` | you asked |
| "read-only (it runs by itself; …)" | `[read-only: executes]` | a file that runs by itself, after `devtab files policy --executes read` | see below |
| — | `[read-only: replaced]` | since you opened it, the file was replaced by another file, moved, or turned into a symlink | the page saves only into the file you opened |

**Replaced.** Some editors and tools save by writing a new file and renaming it over the old one. After such a save
the file at the path is another file, and the page can no longer write it until you open it again — `devtab open`
the same path, and it gets the mode the rules give it now. The same holds for any opening: opening a file again
always looks at the rules anew.

## Files that run by themselves

Some files make your machine run something: `~/.zshrc`, `~/.zshenv`, `~/.zprofile`, `~/.zlogin`, `~/.zlogout`,
`~/.bashrc`, `~/.bash_profile`, `~/.bash_login`, `~/.bash_logout`, `~/.profile`, `~/.gitconfig`,
`~/.config/git/config`, the fish configuration (`~/.config/fish/`), launch agents (`~/Library/LaunchAgents/`),
autostart entries, systemd user units, and anything inside a repository's `.git` folder.

By default such a file is writable when you open it, and marked:

```text
$ devtab open ~/.zshrc
Opened ~/.zshrc on the DevTab.Dev page: editable, marked as a file that runs by itself.
To undo: devtab files forget ~/.zshrc
```

The page is told that the file runs by itself, so it can show it; each save has its own line in the journal, marked
`executes`, and a copy of the file is kept before the page changes it. To make all such files read-only:

```text
$ devtab files policy --executes read
Open files that run by themselves (~/.zshrc, ~/.gitconfig, launch agents, …) are now read-only (executes = read).
To undo: devtab files policy --executes edit
```

The setting applies at once to the files already open, too. `devtab files policy` without `--executes` prints it; it
is `[files] executes` in `config.toml`.

## The list of open files

```text
$ devtab files list
f_k3m7q2w5xa  edit  open-with  just now    ~/notes/todo.md
f_p4r5s6t7u2  edit  terminal   3 min ago   ~/.zshrc  [executes]
f_b2c3d4e5f6  read  terminal   2 h ago     ~/.ssh/config  [read-only: secret]
```

Each line: the file's id, its mode (`edit` or `read`, with the reason), how it came (`terminal`, `open-with`, or
`link` — [Open With and links](open-with.md)), when you last opened it, and its path. The most recently opened come
first.

The list holds **at most 20 files**: opening a 21st forgets the one opened longest ago. A file you have not opened for
**30 days** is forgotten. A link to a file does not count as opening it.

To take the page's right back at once:

```text
$ devtab files forget ~/notes/todo.md
Forgot ~/notes/todo.md: the page can no longer open it, and the companion's copies of it are deleted.
```

Name the file by its path or by its id (`devtab files forget f_k3m7q2w5xa`); `devtab files forget --all` forgets every
open file. An opening of it still waiting for a page is dropped too. The file itself is not touched. To have it back,
`devtab open` it again — its earlier copies stay deleted.

The list is kept in `~/Library/Application Support/DevTab.Dev/open-files.json` (readable only by you) and survives a
restart of the companion.

## Copies before each write

Before the page changes an open file, the companion keeps a copy of what was there, as it does for project files
([Writing files](writes.md#copies-before-each-write)): in `~/Library/Application Support/DevTab.Dev/snapshots/<file
id>/`, compressed, readable only by you.

- **One copy per editing session.** While you type, the page saves by itself; the companion keeps one copy ("Before
  save") when you start editing, not one per save. A session ends after 10 minutes without a save of that file. A new
  copy is also kept whenever the file on disk is no longer what the companion last wrote — so a change you made in
  another editor is never overwritten without a copy.
- **Restoring.** The page can list the copies, show one and put it back; a restore always keeps a copy "Before
  restore" first, so it can be undone the same way.
- **Secrets are never copied** — they are never written.
- **When they go.** Copies older than five working days by default (`devtab history keep`) go, as for projects; all the companion's copies together
  never take more than 2 GiB (above that, or with less than 2 GiB free on the disk, the page's saves are refused with
  `disk-low` rather than older copies thrown away). And all copies of a file are deleted when the file leaves the
  list: `devtab files forget`, a 21st file, or 30 days without opening it.

## Refusals, and what to do

| What you see | When | What to do |
|---|---|---|
| "devtab: no such file" (exit code 1) | the file does not exist, or the path cannot be resolved | check the path |
| "devtab: only a regular file can be opened (not a folder or a device)" (1) | a folder, a device | open a file in it; add a git repository with `devtab add` |
| "devtab: the file is binary; the page opens text files only" (1) | a binary file | — |
| "devtab: the file is larger than the page opens (5 MiB of text)" (1) | above 5 MiB | open it in your editor |
| "devtab: files under .git are never opened" (3) | a path under the `.git` of a project you added | — |
| "devtab: too many files were opened in the last ten seconds; try again in a moment" (3) | more than five openings within ten seconds | wait a moment |
| "devtab: too many openings already wait for the DevTab.Dev page; open the page, or wait two minutes" (3) | eight openings are waiting for a page | open the page |
| "devtab: --line takes N or N:M, counted from 1 (for example --line 42:7)" (2) | a line or column that is not a number from 1 | — |
| "devtab: no such open file; `devtab files list` shows the open files" (1) | `devtab files forget` of a file that is not in the list | `devtab files list` |
| "devtab: the companion is not running: …" (4) | the companion is stopped | `devtab start` |

On the page, a save of a read-only open file is refused with `not-editable` and the reason from the table above. The
journal (`devtab journal`) has a line for each opening (how it came, the mode), each write and each forgetting —
never a path or a file's content.

More: [docs/security.md](../security.md#open-files); every option: `devtab help open`, `devtab help files`.
