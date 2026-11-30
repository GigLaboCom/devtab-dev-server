# Writing files

In a writable ("mine") project the Projects page can save a file you edited, create files and folders, and rename
or move them. In a read-only ("view") project it can do none of this. The companion never runs anything from the
project when it writes: no hooks, no formatters, no language servers.

## How a save works

1. The page sends the new text together with the version it started from (`baseHash`, the hash `file.read` gave).
2. The companion checks the path against its write policy (below).
3. It asks the server to open the file and compares the text on disk with that version. If someone changed the file
   since — you in another editor, a tool, `git checkout` — nothing is written and the page is told `conflict`. The
   page then shows what changed and lets you keep your text, take the one on disk, or compare them.
4. It keeps a copy of the file as it is now (see "Copies before each write").
5. Just before the server writes, it reads the file once more; if it changed in that moment, nothing is written
   (`conflict` again).
6. The server writes the file — through a temporary file and a rename — in the file's own encoding, with its byte
   order mark if it had one and its own line ends.
7. The companion checks that what was written is still a plain file inside the project.

What a save keeps:

- **Line ends.** A CRLF file stays CRLF, an LF file stays LF. A file that mixes both (`file.read` says `mixed`) is
  written with the line end most of its lines had — the copy kept before the save has the original.
- **Encoding.** UTF-8, UTF-8 with a byte order mark, `windows-1252` and the other encodings the server recognises
  stay what they were. A character the encoding cannot hold (a `☃` in a `windows-1252` file) is refused —
  `not-encodable` — and nothing is written; it is never replaced by `?`.
- **`.editorconfig` is not applied.** The companion turns EditorConfig off for its server: otherwise the server
  would read `.editorconfig` files in the project and in every folder above it, and a CRLF file under
  `end_of_line = lf` would be saved with LF. Spaces at the ends of lines and the final newline are left as the page
  sends them.
- **New files** are UTF-8 without a byte order mark, with LF line ends.

Writes go through the server's document layer, so the server's local history gets its usual "Saved" point too.

## What is refused, and why

| What you see | When | Why |
|---|---|---|
| `not-mine` — "the project is read-only (view)" | any write in a read-only project | only a writable project is written to; `devtab add --write` in the project's folder makes it writable |
| `protected-path` (`git-dir`) — "the .git folder is never read or listed" | a path with a `.git` segment at any depth, in any spelling (`.GIT`, `sub/.git/config`) | `.git` holds git's own configuration and hooks; a repository made of plain files inside the project would run its configuration the next time git runs there |
| `protected-path` (`symlink`) — "the companion never writes through a symlink or to one" | the file written, renamed or deleted is a symlink | the server writes through symlinks; the target could be anywhere |
| `outside-project` — "the path leads out of the project" | a folder on the way is a symlink leading out of the project | only files inside the project are written |
| `protected-path` (`read-only-file`) | the file is read-only on disk | the companion does not change file permissions |
| `secret-file` — "secret files are shown read-only and never written from the browser" | saving, creating, renaming to or from, deleting `.env`, `.env.*`, keys (`*.pem`, `*.key`, `id_rsa*`, …), `.npmrc`, `.netrc`, credentials and the names you added — or a folder holding one; templates such as `.env.example` are not secrets ([Secret files](secrets.md)) | the page may read secrets, never change them; edit them in your own editor, or change the list with `devtab secrets` |
| `invalid-path` — "a new name must not end with a space or a dot" | a new name ending with a space or a dot, or with control characters | such names behave differently from one system to another |
| `exists` | creating or renaming over an existing file or folder | nothing is ever overwritten by a create or a rename |
| `conflict` — "the file changed on disk since it was read; nothing was written" | the file changed since the page read it | your edit and the change on disk both stay; the page asks what to keep |
| `not-encodable` | the text has characters the file's encoding cannot hold | a save never loses characters silently |
| `too-large`, `binary` | texts above 5 MiB, binary files | the page edits text files up to 5 MiB |
| `too-many-files` | renaming or deleting a folder with more than 2000 files | large moves are left to you |
| `rate-limited` | more than 10 writes a second, or saving one file twice within half a second | a page gone wrong cannot flood the disk; the page retries with the newest text |
| `disk-low` | less than 2 GiB free on the volume of the project or of the companion's state, or the copies reached their budget | a write needs room for its copy |
| `trash-unavailable` — "the companion cannot move files to the Trash here, so it deleted nothing" | any deletion from the page in this version | deleting goes to the Trash or not at all, and this version cannot use the Trash yet; delete in Finder |

Files that run code — git hooks in the project (`.husky/`, `.githooks/`, the folder `core.hooksPath` names), hook
managers' configuration (`.pre-commit-config.yaml`, `lefthook.yml`, `lint-staged` settings), `package.json`,
`pyproject.toml`, `.envrc`, tool settings (`.vscode/settings.json`, `.idea/`, `.openidea/`), toolchain files — are
**not** refused: in a project you made writable, the page may change them like any file. They are marked: the answer
of the write names the rule, the page can show that the file runs code — already when it opens or lists the file,
by the same rules — and the journal records each such write with the rule's name. The list is in `crates/devtabd/src/policy/protected.toml`; it narrows the risk, it does not close
it — what a hook runs is up to the hook.

One more rule protects the server's own settings: if a project's `.openidea/settings.toml` changes how much local
history the server keeps, what it leaves out, extra folders, EditorConfig, line ends or encodings of new files — or
there is a `.openidea/workspace.json` — the companion does not open (or reopen) the project, and `devtab doctor` and
the page's problems list say which keys. Remove them and the project opens again within a minute.

## Deleting

Deleting from the page is a setting with one value: `delete = "trash"` in `config.toml`. It cannot be changed in this
version — another value stops the companion at start with "only trash is supported". The companion moves exactly the
named file or folder to your Trash, or refuses and deletes nothing. This version has no Trash yet (whether the
companion, as a background agent, may use the Trash is still to be tried), so every deletion from the page is
refused with `trash-unavailable`, and the page does not offer it: `file.delete` is not in the list of methods the
companion announces. `devtab doctor` shows the setting.

## Copies before each write

Before every write the companion keeps a copy of what was there, in its own state folder:

`~/Library/Application Support/DevTab.Dev/snapshots/<project id>/` — `points.jsonl` lists when, which file and why
("Before edit", "Before save", "Before create", "Before rename", "Before delete", "Before rollback", "Before
restore"), and `blobs/` holds the contents,
compressed (Zstandard) and named by their SHA-256, so the same content is kept once. The folders are readable only by
you (0700, files 0600).

- **One copy per editing session.** While you type, the page saves by itself; the companion keeps one copy when you
  start editing a file, not one per save. A session ends after 10 minutes without a save of that file, whatever the
  page says. A new copy is also kept whenever the file on disk is no longer what the companion last wrote — so a
  change made outside is never overwritten without a copy.
- **Secrets are never copied** (they are never written). Binary files and files above 5 MiB are not copied when
  renamed or deleted; renaming moves them unchanged.
- **Space.** All copies together may take up to 2 GiB; when that is reached, or when less than 2 GiB is free on the
  volume, writes from the page are refused (`disk-low`) rather than older copies thrown away. `devtab doctor` shows
  how much the copies take. Copies older than five working days, or above 512 MiB per project, go (a copy kept
  before a write lives at least a day).
- **They are history.** The copies appear in the file's history on the page next to the server's versions and the
  commits; any of them can be compared with the file and, in a writable project, restored — after a copy "Before
  restore" of what is there. `devtab history purge` deletes a project's history. See [Local history](history.md).

The companion's journal (`devtab journal`) has one line per write: when, which method, which project, the outcome,
how many files, and the rule when a file runs code — never a path or a file's content. Automatic saves within one
editing session are counted in one line when the session ends.
