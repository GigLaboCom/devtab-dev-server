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
- **New files** are UTF-8 without a byte order mark, with the line ends of "Line ends of new files" below — LF
  unless you or the project chose otherwise.

## Line ends of new files

The page sends text with LF line ends. A file that exists keeps its own line ends through every save; a file the
companion creates — `file.create`, a file restored from history after it was deleted — or an empty file the page
writes text into gets the line ends that the first of these decides:

1. **`.editorconfig`** — `end_of_line` (`lf`, `crlf`, `cr`) of the sections that match the file, in its folder and the
   folders above it up to one that says `root = true`, as editors read it. Only for new files: a save of a file that
   exists still ignores `.editorconfig` (see above).
2. **`.gitattributes`** — what git says for the file's path (`git check-attr eol text`): `eol=crlf` or `eol=lf`;
   `text` or `text=auto` without `eol` means the system's line ends (git's default, `core.eol=native`); `-text` or
   `binary` says nothing. The companion asks git only when a `.gitattributes` file lies on the way from the file's
   folder to the repository's top, with its guarded git (nothing the repository names runs); your own attributes file
   (`core.attributesFile`) and the system's are not read.
3. **The project's settings layer** — `editor.codeStyle.lineSeparator` in the project's `.openidea/settings.toml`:
   `lf`, `crlf` or `system`.
4. **The companion's setting** — `[server] line_separator` in `config.toml`: `lf` (the default), `crlf`, or `system`
   (LF on macOS and Linux, CRLF on Windows). `devtab server line-separator` shows and changes it, `devtab doctor`
   shows it. It is written into the server's settings when the companion starts the server, so a change takes effect
   after `devtab stop` and `devtab start`; the project's files (1–3) are read again for every new file.

Different line ends by kind of file — `*.bat` and `*.cmd` with CRLF, `*.sh` with LF — come only from `.editorconfig`
or `.gitattributes`, which match paths: the project's layer and the companion's setting are one value for a whole
project or for every project.

**Your git's `core.autocrlf` and `core.eol` are not read.** They tell git how to convert line ends when you commit or
check out; they do not decide the file the page makes, and the companion does not look at them. A repository that
wants CRLF in the working tree says so in `.gitattributes` (`* text eol=crlf`), which the companion follows.

Writes go through the server's document layer; afterwards the companion keeps a point "Saved" of the bytes on disk in
its own history (the server's own "Saved" is not shown: the companion records changes itself since it began watching
the project — [Local history](history.md)).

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
history the server keeps, what it leaves out, extra folders, EditorConfig or the encodings of new files — or names
line ends of new files other than `lf`, `crlf` or `system` — or
there is a `.openidea/workspace.json` — the companion does not open (or reopen) the project, and `devtab doctor` and
the page's problems list say which keys. Remove them and the project opens again within a minute.

## Deleting

Deleting from the page is a setting with one value: `delete = "trash"` in `config.toml`. It cannot be changed in this
version — another value stops the companion at start with "only trash is supported". The companion moves exactly the
named file or folder to your Trash, or refuses and deletes nothing. On Windows that is the Recycle Bin, as when
you delete in Explorer; what the Recycle Bin cannot take — an item on a network share or a removable drive, one
larger than the bin, anything on a drive whose bin is turned off — is refused with `trash-unavailable`, because
Windows would delete it for good. On macOS and Linux this version has no Trash yet (whether the companion, as a
background agent, may use the Trash is still to be tried), so every deletion from the page is refused with
`trash-unavailable`, and the page does not offer it: `file.delete` is not in the list of methods the companion
announces. `devtab doctor` shows the setting.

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
  how much the copies take. Copies older than five working days, or above 512 MiB per project, go by default (`devtab history keep`) (a copy kept
  before a write lives at least a day).
- **They are history.** The copies appear in the file's history on the page next to the server's versions and the
  commits; any of them can be compared with the file and, in a writable project, restored — after a copy "Before
  restore" of what is there. `devtab history purge` deletes a project's history. See [Local history](history.md).

The companion's journal (`devtab journal`) has one line per write: when, which method, which project, the outcome,
how many files, and the rule when a file runs code — never a path or a file's content. Automatic saves within one
editing session are counted in one line when the session ends.
