# Security of the companion

The companion lets a browser page read local repositories and edit files in the ones the person made writable. The
page is treated as the least trusted part: it may be compromised, so everything it asks for is checked by the
supervisor `devtabd`, and everything it may do is written down here. It writes only in writable ("mine") projects:
files, through the write policy below, after keeping a copy; and commits, rollbacks and undone commits with the
person's own git (below, "Committing"); pushes the current branch with the person's git and credentials (below,
"Pushing"), fetches only where a push may go and fast-forwards to what came (below, "Fetching and pulling"), switches,
makes, renames and deletes local branches (below, "Branches") — a push and a fetch are the only times the companion
uses the network for a project. Besides them it asks, once a day, whether a newer version of itself exists, and
downloads and installs it (below, "Updates"). While the terminal's position is `allow`, the page also has the person's
own shell, and with it everything the person can do (below, "The terminal").

## Who may talk to the companion

| Who | How | What is checked |
|---|---|---|
| The extension's page | the browser starts `devtab-host` for `connectNative`; the relay connects to `run/browser.sock` | the browser allows only the extension ids in the host manifest; the relay checks the extension again — in Chromium its origin, one of `host.toml`'s; in Firefox, which passes the path of the manifest it read and the add-on's id, that the id is the extension's and the manifest one `devtab install-host` wrote; the supervisor accepts on `browser.sock` only its own relay (the `devtab-host` next to `devtabd`), only from the same user, never from a sandboxed process |
| The extension's page, for the terminal | the same connection | the relay must be one the system said is not sandboxed (a relay of unknown sandboxing gets no terminal method but `terminal.state`); what a call may do is the terminal's position (below, "The terminal") |
| `devtab` in a terminal | `run/admin.sock` | same user; not sandboxed |
| The menu bar program `devtab-menubar` | `run/admin.sock`, as `devtab` | the same checks; it sends only requests `devtab` has (`menu-bar` — counts and words, never a path or a project's name —, `browser-open`, `pause`, `resume`, `stop`, `add`, `terminal-set`, `terminal-end`, `terminal-reveal`, `update-check`, `update`, `update-set`), and keeps one connection on which the supervisor asks for the system's window to choose a folder (`folder-window`; below, "The window to choose a folder"). It answers no confirmation, so it can do nothing `devtab` cannot ([guide](guide/menu-bar.md)) |
| Finder's Open With | the helper `devtab-open` connects to `run/open.sock` | one request, "open this file"; only the helper (its executable's path in development builds); same user; not sandboxed (below, "Finder's Open With") |
| A link `devtab://file/…` (any web page, message or program) | the system starts the helper in `DevTab.Dev Link.app`, which connects to `run/open.sock` | one request, "open this link"; the same checks of the helper; the link is only a request (below, "Links") |
| Anything else | — | there is no TCP port; the sockets are 0600 in a 0700 folder |

**Sandboxed processes.** A coding agent run inside a sandbox may be allowed to reach unix sockets (several common
sandbox profiles allow them). The companion asks the system, for each connection, whether the peer is sandboxed
(by its audit token) and refuses it. macOS offers this only through a private function; if it is missing,
`devtab doctor` says that sandboxed processes cannot be told apart, and connections are allowed. The terminal goes
further: a connection whose sandboxing the system cannot tell may not use any terminal method but the one that reads
the terminal's state, nor allow the terminal (`devtab doctor` says when this is so).

**The relay check in development builds** compares the connecting process's executable with the relay's path. A
process that is not sandboxed can run the relay itself — that gives it nothing it could not read anyway. In signed
builds the check becomes a code-signature requirement. The same holds for the helper on `open.sock`: a program that
runs `devtab-open` itself gets what `devtab open` gives it, a file it can already read shown on the page.

## What the page can do

- **Projects:** only those that were added, and of them those of the page's browser profile (below, "Browser
  profiles"). The page can **ask** to add a folder or make a project writable, and ask for the system's window in which
  the person chooses a folder; it decides nothing alone (below, "Classes and confirmations").
- **Reading:** the tree (`ignored` files marked, `.git` never shown), files, search (ignored files left out by
  default), git status, diffs, hunks, git identity (name, email, whether commits are signed — nothing else from the
  git configuration), local history (with `history.group`, the copies one action of the page kept together: read
  only, served as the project's history serves them).
- **Secrets** (`.env`, `.env.*`, keys, `.npmrc`, `.netrc`, credentials, …; not templates such as `.env.example`)
  are readable and marked; nothing writes them. A compromised page can read them — that is the price of showing
  them, accepted on purpose. A secret is known by its file name only: the built-in list
  (`crates/devtabd/src/policy/secrets.rs`, with its exceptions for templates) and the person's own patterns and
  exceptions (`[secrets]` in `config.toml`), which only `devtab secrets` in a terminal changes — no method of the API
  reads or changes them, so a page cannot make a secret writable. The person's exceptions win over every pattern and
  apply to names only (the secret places of open files stay secret); `devtab doctor` warns about an exception that
  takes names from a built-in pattern. One list serves every rule that asks — the read and tree marks, the write
  policy, the companion's copies, the places of open files, links — read from the configuration at each use, so a
  change applies at once (an open file becomes read-only when its name becomes a secret; one opened read-only as a
  secret stays so until opened again). A secret inside another file is not found by name; that is the repository's
  hooks' job (below, "Named risks").
- **Completion** in any project, read-only ones too (`completion.names`, `completion.paths`): names of the project
  from the server's index — which the server builds by parsing the files, running nothing — and the entries of a
  folder of the project for a path being typed. The same rules as reading: nothing outside the root or under `.git`,
  no symlink out, no secret (neither a declaration in a secret file nor a secret's name among the entries); the
  folder a typed `../` names is checked like any path from the page, and one above the root is not listed. The
  server's own completion of paths is not used: it follows `..` and `/` out of the project and lists dot files and
  secrets. Completion has its own rate (20 a second), so a person typing never takes the page's reads; a success
  leaves no line in the journal, a refusal does.
- **Navigation by name** in any project, read-only ones too (`symbols.find`, `symbols.outline`, `symbols.status`,
  the event `symbols.changed`): where a name is declared, from the same index as completion, and the declarations
  of one file from its syntax tree — the server is restricted, so no language server runs and nothing of the project
  is executed. The same rules as reading: nothing outside the root or under `.git`, no declaration from a file with a
  secret's name, no outline of such a file; an outline opens the file as `file.read` does (its path rules, binary and
  too large files refused) and closes it at once. Counted against the reads.
- **The git history** in any project, read-only ones too (`git.refs`, `git.log`, `git.show`, `git.changes`,
  `git.diff`, `git.fileAt`, `git.blame`, `git.blockHistory`): reads of the server's restricted git only, through its
  read commands (`vcs_roots`, `vcs_log`, `vcs_branches`, `vcs_log_refs`, `vcs_commit_files`,
  `vcs_diff_revisions`, `vcs_diff_with_worktree`, `vcs_diff_numstat`, `vcs_merge_base`, `vcs_blame`,
  `vcs_block_history`, with `vcs_file_at` and `vcs_revision_children` of the history before); the companion runs no
  git of its own. A revision from the page is `HEAD` or 7–64 hexadecimal characters — a branch or a tag reaches the
  page as its commit — so nothing the page sends is an option, a range or a name git could resolve otherwise. A path
  read from a revision is checked as text (no `..`, no `.git`) and joined to the root: its content comes from git's
  objects, never from the disk; what is read from disk (blame and a block's history of the file now, `to: now`)
  passes the rules of history (a regular file inside the root, not a symlink). Paths the server answers are turned
  into the project's; a file outside the project (a project inside a larger repository), under `.git`, with `..` or
  a control character is counted, never named. Secrets are read and marked, as by `file.read`. The log's view of a
  repository is cached by the server outside the worktree, as its file history already was. Counted against the
  reads; bounded by `maxLogPage`, `maxGitFiles`, `maxGitRefs`, `maxBlameLines`, `maxBlockRevisions` and
  `maxTextBytes`.
- **The git graph** in any project, read-only ones too (`git.graph.open`, `git.graph.rows`, `git.graph.find`,
  `git.graph.containing`, `git.graph.compare`): the page sees the structure of the history, the commits' summaries
  and authors and the names of branches and tags — as `git.log` and `git.refs` show them, without a name that holds a
  control character; no path and no file is in an answer of the graph. It reads through the commands `git.refs` and
  `git.log` send (`vcs_roots`, `vcs_branch_info`, `vcs_branches`, `vcs_log_refs`, `vcs_log`, `vcs_config_get`); the
  page sends no branch name, range, option, server command or absolute path, only an order, the filters of
  `git.log`, a project's path, a snapshot's id the companion gave and rows by number. A snapshot holds only
  numbers and ids, in the supervisor's memory (never on disk), at most `maxGraphSnapshots` of at most `maxGraphRows`
  rows; finding, containing and comparing ask the server nothing. Counted against the reads; every answer is bounded
  (`maxGraphWindow`, `maxGraphRowRefs`, `maxGraphListRuns`, `maxGraphContaining`, `maxGraphCompareRows`, 2 MiB a
  window).
- **Writing files** in a writable project only: save, create, create a folder, rename (below, "Writing files").
- **Committing** in a writable project only: commit what the page checked, roll files back, undo the last commit
  that was not pushed. A commit runs the repository's hooks, as a commit in a terminal does (below, "Committing").
- **Pushing** in a writable project only: the current branch to its upstream, never forced, never skipping
  `pre-push`, never tags; the first push to a remote's address waits for the person (below, "Pushing").
- **Restoring from history** in a writable project only, through the write policy, after a copy of what is there;
  **asking** to delete a project's history, which only the person decides (below, "Local history").
- **Labels** in a project's history (`history.putMark`, `history.renameMark`, `history.deleteMark`) in a writable
  project only, and not while writing is paused: a name for a moment, which the companion keeps beside its copies; it
  writes nothing in the project and asks the server nothing (below, "Local history").
- **Pausing writes:** the page may switch every write off at once (`companion.pause`), as `devtab pause` does; it
  cannot switch writing on again — only `devtab resume` in a terminal. While paused, every write answers `paused`
  before anything else is looked at; reads go on. The pause is kept in `pause.json` across restarts.
- **The terminal:** as far as the terminal's position allows — nothing at `off`, watching at `watch`, the person's
  shell at `allow` — and the page may set the position itself (below, "The terminal").
- **The companion's update:** read its state, ask for a check, and ask for the restart into a version already
  downloaded and checked; never the mode, the channel, the source, an address, a key or a file (below, "Updates").
- **Nothing is run when reading**, in any project. The server runs in restricted mode: no language servers, no hooks;
  its git runs with options that turn off fsmonitor, hooks, external diff and text conversion (tested on a repository
  whose configuration names programs for each, through every allowed `vcs_*` command). A project's own settings layer
  that would change what the server keeps or how it writes keeps the project closed (below). In a read-only project
  the companion runs no git of its own at all. The branch's upstream and how far HEAD is from it (`project.state`),
  which the restricted server cannot see, the supervisor reads itself with gitoxide from the repository's own files —
  its own `config` only (no included file, no global configuration, no environment), its refs and objects — and runs
  nothing (the same test).

## Classes and confirmations

A project is **view** (read-only) or **mine** (writable: the page may write files there). Who decides:

| Request | From the terminal (`devtab`) | From the page |
|---|---|---|
| Add read-only | at once | a folder the page names: inside a trusted folder at once; elsewhere the companion's window. A folder the person chooses in the system's window: at once |
| Make writable | in the project's folder: at once; inside a writable trusted folder: at once; elsewhere: the person types the folder's name on the terminal, no terminal — refused | inside a writable trusted folder: at once; elsewhere: the companion's window |
| Trust a folder, make one writable | the folder you are in: at once; another: typed name on the terminal | never — no method exists |
| Make read-only, remove, untrust | at once | read-only and remove: at once (remove: from the page's browser profile, from the companion when no other has it) |
| Show in a browser profile a project the companion knows | at once | at once: its class and permissions do not change |
| Capture the environment (runs the login shell) | at once | the companion's window |

- **The window of a confirmation is the supervisor's.** This version has none yet: every request that would need it answers
  `confirmation-unavailable` with the command to run in a terminal. When it comes, the page has no way to answer
  it — no method answers a confirmation.
- **"The project's folder" is judged by the system**, not by the request: the supervisor reads the current folder of
  the `devtab` process on the other end of `admin.sock` from the kernel, and whether it has a terminal. Your home
  folder (or a folder above it) as the current folder does not count: it says nothing about which project is
  meant. A program that can run `devtab` in a project's folder can make that project writable — it could write
  there anyway; the companion refuses sandboxed processes on both sockets, and the rule "another folder → typed
  confirmation" is for sandboxes it cannot recognise. A program that fakes a terminal gets past the typed
  confirmation: a named remaining risk, the same as for any terminal command.
- **Exceptions inside trusted folders:** the page's request for a folder inside another added project, or for a
  folder whose `.git` is a file, needs the window even inside a trusted folder: the page could have built such a
  folder itself from plain files. A `.git` file is accepted only when it points to `<repository>/.git/worktrees/<name>`
  with the link back, and its repository must be added (and writable before the worktree can be).
- **No oracle of paths:** every refusal of the page's "add" — no such folder, not a repository, a refused folder — is
  the same `not-found`; outside trusted folders the answer comes before the folder is looked at.
- **Against nagging:** one confirmation at a time; no new request about a folder within 30 seconds after a decline;
  three declines in ten minutes turn the page's requests off until `devtab resume-requests`; a window not answered
  in 120 seconds is a decline. What the person reads: the canonical path with `~`, shortened in the middle when long;
  a path with control, invisible or bidirectional characters is refused, not shown; the trusted folder's name; "inside
  the project …"; the branch and other repository strings with invisible characters escaped; the hooks and the
  config keys that name programs (`core.fsmonitor`, `filter.*`, `credential.helper`, …).

### The window to choose a folder

`project.chooseFolder` asks for the system's own window to choose a folder, which the menu bar program shows
(`crates/devtabd/src/folder_window.rs`). It is not a confirmation of something the page proposed: the page proposes
nothing.

- **The page names no path and does not answer the window.** The method has no parameters; no method carries an answer.
  The page hears how it ended — `project.folderChosen`, on the connection that asked and on no other — with the project's
  id, or the kind of the refusal, never with a path. The kinds (`not-a-repository`, `not-allowed`, …) may be told, where
  `project.requestAdd` says one `not-found`: the person chose the folder, so the page cannot ask about one of its choice.
- **The choice gives what `devtab add` gives:** the project is read-only, or writable where the person's trusted folder
  makes it so, by the same rules of which folder can be one; the page cannot ask for more. A project the companion knows
  keeps its class.
- **The window says what it is for:** its button names the browser profile the folder goes to, when there are several, and
  on macOS a sentence says that a DevTab.Dev page asks; the windows of Linux and Windows have no place for one. A page can make the window appear without a click of the
  person: closing it adds nothing. Against nagging there is one window at a time, none while a confirmation waits, none
  while the page's requests are off, and none after five were closed within ten minutes, until the first of them is ten
  minutes old or `devtab resume-requests`. Closing it does not count among the three declines that turn the page's
  requests off: most often the person opened it themselves. It has no time limit.
- **Who shows it:** a program of the same user on `admin.sock` that sent `folder-window`; such a program may run
  `devtab add` as well, so its answer gives it nothing new. An answer without a page's request is dropped. While no such
  program is connected, the method answers `confirmation-unavailable` with the command for a terminal.
- **The page that asked may close meanwhile:** the window stays, the folder goes to the profile that asked, and the person
  hears of it by a notification, without the folder's name. The journal has the request and how it ended.

## Writing files

The methods `file.save`, `file.create`, `folder.create`, `file.rename` and `file.delete` work only in a writable
project; in a read-only one they answer `not-mine` before anything else is looked at. Each path — both ends of a
rename — goes through the write policy (`crates/devtabd/src/policy/write.rs`), on the canonical path:

1. **`.git` at any depth** (`.GIT`, `sub/.git/config`, a folder holding a `.git`) is refused (`protected-path`): a
   repository of plain files inside the project would run its own configuration (`core.fsmonitor`) when git runs
   there.
2. **Symlinks:** the folders on the way are resolved inside the project (`outside-project` otherwise); the entry
   written, renamed or deleted must not be a symlink (`protected-path`, rule `symlink`), because the server's atomic
   write follows one. **After** each write the supervisor checks again that the written path resolves inside the
   project and is a plain file; if not, the page gets `internal` and the journal a line. A folder turned into a
   symlink between the check and the write — by a local process — is the remaining race; the check after the write
   names it.
3. **Secrets** are never written: saving, creating, renaming to or from, deleting, a folder holding one
   (`secret-file`) — secrets by the list in effect (above, "What the page can do"), applied to the name as given and
   to the name on disk.
4. **New names** without control characters, not ending with a space or a dot (`invalid-path`).
5. **Files that run code** (`policy/protected.toml`: hooks, hook managers' configuration, `package.json`,
   `pyproject.toml`, `.envrc`, tool and toolchain settings, the folder of `core.hooksPath`) are written like any file
   — the person made the project writable (decided) — and marked: the answer names the rule and the journal records
   the write with it.

`file.save` compares `baseHash` with the text on disk; reads the bytes again after the server opened the file and
once more just before the server writes, and writes nothing if they changed (`conflict`). A text the file's encoding
cannot hold is refused (`not-encodable`). The server is told the canonical path only after the checks, and only five
writing commands exist in its enum: `fs_create_file`, `fs_create_dir`, `fs_rename`, `doc_edit` (the whole text),
`doc_save` — and with them `doc_set_line_ending`, the line ends the next save writes, sent only for a document the
supervisor has just created or found empty (D60: the line ends of new files), never to change a file's own.
`fs_delete` is not among them: it deletes for good when the Trash fails. Deleting goes through the
deletion policy (`delete = "trash"`, one value, not changeable) to the Trash or not at all; this version has no
Trash, so every deletion is refused (`trash-unavailable`) and `file.delete` is not announced.

**EditorConfig is off for the server** (its settings file in its state folder, written at every start): with it on,
`.editorconfig` files in the project or in any folder above it would decide the line ends of a save. A project's
`.openidea/settings.toml` that turns it on again — or changes the server's local history (`files.localHistoryDays`,
`files.localHistoryMaxMb` with any value but the one the companion keeps for the project, smaller or larger),
exclusions, content roots or encodings of new files — or a `.openidea/workspace.json`, keeps the project from being
opened or reopened, with the reason in `companion.state.problems` and `devtab doctor`; the page may write that file,
so the check runs before every opening. The term and size the companion keeps reach the server through its own
settings file, written with the project's values right before each opening, under a lock held until the server
answered; when that file cannot be written the project is not opened.
The line ends of new files are the exception (D60): the project's choice (`lf`, `crlf`, `system`) is stronger than the
companion's setting, as are the project's `.editorconfig` and `.gitattributes` before it — they decide only the line
ends of a file the server creates or finds empty, never those of a file with text, so the page that writes them gains
nothing it could not write itself. For them the supervisor reads `.editorconfig` files (the file's folder and the
folders above, the server's own reader) and asks its guarded git `check-attr` (only when a `.gitattributes` lies on
the way to the repository's top; no attributes file of the person or the system); another value of the layer
(`cr`, a typo the server would read as `system`) is still refused.

**A copy before each write** (`snapshots/<project id>/`, 0700/0600, compressed, by SHA-256): one per editing session
of a file — the supervisor's session, ten minutes without a write, whatever the page sends — and one whenever the file
is not what the companion last wrote. All copies together have a hard budget (2 GiB); reaching it, or less than 2 GiB
free on the volume of the state or of the project, refuses the write (`disk-low`) instead of dropping copies.

## Committing

The server stays restricted; the commit is made by the supervisor running the person's own git (the first `git` of
the captured `PATH`) as a program. `git.commit`, `git.rollback` and `git.undoCommit` need a writable project
(`not-mine` before anything else); one runs at a time per project.

- **What is committed** is what the page checked — whole files and chosen hunks, counted from HEAD — gathered in a
  temporary index in the supervisor's own folder (`run/git/`, 0700, the file 0600), never in `.git/`. The person's
  index is left as it was, except that a committed path's entry moves to the new commit when it held HEAD's version
  or exactly the committed one; a version staged in a terminal stays (`indexKept`). Before anything runs, HEAD and
  every checked file must still be what the page showed (`stale-selection`); a file without a text hash (binary,
  above 5 MiB) is compared by the hash of its bytes.
- **No confirmation before a commit** (decided): the panel shows the branch, author, checked files
  and hooks; a commit not yet pushed can be undone. A compromised page can therefore commit — and run the hooks — on
  its own (named risk below). The proposal to ask in the companion's window after the page wrote a file that runs
  code is not built (the person has not accepted it); the error code `confirmation-required` stays reserved.
- **What runs.** Only three runs of git use the person's whole configuration: `add` into the temporary index, the
  commit itself, and `git hook run pre-commit` of `devtab doctor --commit`. There, as in a terminal, the hooks
  (`pre-commit`, `prepare-commit-msg`, `commit-msg`, `post-commit`), clean filters, fsmonitor and the signing program
  run. `runHooks: false` adds `--no-verify` — only then — which skips `pre-commit` and `commit-msg`;
  `prepare-commit-msg` and `post-commit` run all the same; the journal records it. Every other run of the
  companion's git (`read-tree`, `apply --cached`, `write-tree`, `rev-parse`, `ls-tree`, `cat-file`, `diff-tree`,
  `reset`, `branch -r --contains`, `log` with an explicit format, `check-attr`, `checkout` of a file in a rollback)
  is guarded: fsmonitor off, hooks in a folder that cannot exist, every clean, smudge and process filter and every
  config-defined hook the repository names emptied, every signature verifier pointed at a program that cannot exist,
  `log.showSignature` off, no external diff, no automatic gc. Tested on a repository whose configuration names a
  program for each: undo, rollback and the move of the index run none.
- **The environment** of git and the hooks is composed for each run from exactly: the captured `PATH`, `LANG`,
  `LC_CTYPE`, `GNUPGHOME` and names the person kept; folders and variables the person added; and, last, the
  supervisor's own `HOME` (the state's home folder), `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `SSH_AUTH_SOCK`,
  `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=:`, `GIT_PAGER=cat`, `SSH_ASKPASS_REQUIRE=never`. `LC_ALL` is not set. Forbidden
  names — every `GIT_*` (`GIT_CONFIG_COUNT` and friends would run a program on the next `git status`), `DYLD_*`,
  `NODE_OPTIONS`, `BASH_ENV`, `ENV`, `PYTHONSTARTUP`, `PERL5OPT`, `RUBYOPT`, `HOME`, `XDG_CONFIG_HOME`, `SSH_ASKPASS*`
  — are refused by `devtab env keep` and dropped at every step, also from a hand-edited `config.toml`. `PATH` keeps
  only absolute entries; captured entries inside an added project are dropped, and `devtab env path-add` into a
  project needs `--inside-project`. Changing another project's environment than the current folder's needs the
  typed confirmation on the terminal. Tested: a hook that prints its environment sees nothing else.
- **The process.** stdin is `/dev/null`: nothing waits for an answer. git runs in a process group of its own; at the
  time limit (5 minutes, `limits.commitTimeoutMs`) or on the page's `cancel`, the group gets SIGTERM, and SIGKILL
  five seconds later; the run ends only when the whole group is gone. A lock file left by the stopped commit (made
  after it started) is removed; any other lock is someone else's (`index-locked`). Children see only descriptors 0–2
  (tested in a hook): git's child marks every other descriptor close-on-exec between fork and exec, so a pipe or
  socket another thread of the supervisor is making at that moment — macOS has no `pipe2` or `SOCK_CLOEXEC`, so
  each is close-on-exec only a moment after it exists — is not passed on either.
- **What the page is told** of a failure: the hook's name and the end of its output (64 KiB; streamed up to 1 MiB),
  the program it could not find, or the signing program's output. git's text about a missing identity (it carries a
  guessed `account@host` address) is never passed on; the identity is checked before any hook runs.
- **Rollback** goes through the write policy and keeps a "before" copy of each file; a changed text file is written
  by the server's document layer like a save; a deleted, binary or line-ends-only file is written by the guarded git,
  and refused when a filter attribute applies to it (the guard empties filters, so git would write the stored bytes);
  new files go to the Trash only through the deletion policy — refused in this version.
- **Undo** only of the last commit of the current branch, with one parent, that no remote branch contains.
- **The journal** records a commit's id, how many files, whether hooks were skipped and how many index entries were
  kept; for rollback and undo, how many files — never paths, messages, output, identities or environment values.
  Recent commit messages are kept for the page in `messages/` (0600), not in the journal.

## Pushing

- **What goes** is decided by the supervisor: the current branch to its upstream (`branch.<name>.remote` and
  `.merge`, a remote of the repository and a branch), or without one to the branch of the same name on
  `branch.<name>.pushRemote`, `remote.pushDefault`, the only remote or `origin`, setting the upstream. The page names
  nothing but what it saw (`expect`: HEAD, the remote's name, the branch — anything else is `stale-selection`): no
  address, refspec, flag or other branch. The command is `git -c core.askPass= push --porcelain --no-follow-tags
  --recurse-submodules=no [--set-upstream] <remote> refs/heads/<branch>:refs/heads/<target>`; a test checks that no
  `--force*`, `--no-verify`, `--tags`, `--mirror`, `--all`, `--delete`, `--prune` or `+` refspec is ever built.
- **What runs**: the person's whole configuration, as a push in a terminal — the `pre-push` hook, `core.sshCommand`,
  the credential helper — with the composed environment of the commit's hooks, `LC_MESSAGES=C`, stdin from
  `/dev/null`, in a session of its own without a controlling terminal (nothing can wait on `/dev/tty`), within
  `limits.pushTimeoutMs` (5 minutes) and cancellable (SIGTERM to everything it started, SIGKILL after five seconds).
  `git.outgoing` reads what would go with the guarded git, which runs nothing a repository's configuration names.
- **No question reaches the page**: `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS` and `SSH_ASKPASS` unset, `core.askPass`
  emptied, `SSH_ASKPASS_REQUIRE=never`. A push that needs an answer is `push-needs-input` with the command for the
  terminal. A window of the system (the keychain, an agent) may still appear.
- **Credentials never reach the page or the journal**: every address with a user or a password in git's output is
  written `scheme://***@host/…` (also a bare `user:password@host`) before it is streamed or put in an error; the
  stream is redacted in whole words, so an address is never cut in two. The home folder is written `~` there too
  (`file://<HOME>/r.git` → `file://~/r.git`), as in the output of a commit's hooks: no answer carries it. The
  journal records the branch, the remote's name, the number of commits and the outcome — never an address or an
  output.
- **The first push of a project to a remote** waits for the person: the companion's window (none in this version:
  `confirmation-unavailable` naming `devtab push-allow <remote>`, which the person runs in the project's folder; the
  same command when the address has control, invisible or bidirectional characters the window would not show
  plainly, `reason: not-shown` — never a push to run instead — and `devtab push-allow` prints the address with them
  written out). The
  permission is kept for (project id, remote's name, push addresses after `insteadOf` and `pushInsteadOf`) as a hash in
  `config.toml` — never the address — so a changed address asks again (S14). It is forgotten when the project stops
  being writable (made read-only, its trusted folder removed), is removed, or by `devtab push-forget`.
- **Rates**: one git operation per project at a time, one push per project in `limits.minPushIntervalMs` (10 s), the
  write rate; not while writing is paused.

## Fetching and pulling

D65: the page checks for new commits only when the person asks, and pulls only by fast-forwarding.

- **Where a fetch goes** is decided by the supervisor: the remote the page names, else the current branch's
  upstream's remote, else the only remote, else `origin`. A fetch has **no permission of its own**: it goes only to a
  remote the person allowed this project to push to (`devtab push-allow`, the same triple of project, remote's name
  and hash of its push addresses), and only when every fetch address of the remote is one of the push addresses or on
  the host of one (a local path only as itself). So a page cannot make the companion reach a host the person did not
  choose for this project, nor hand its credentials elsewhere: `fetch-unavailable` with `not-allowed` (naming
  `devtab push-allow`) or `address` (naming the fetch for a terminal); there is no window.
- **What runs**: `git <guard> -c core.askPass= fetch --no-recurse-submodules --no-prune <remote>` — the guard of every
  guarded run (the hooks folder one that cannot exist, so no `reference-transaction` or other hook runs; filters and
  hooks of the configuration emptied; signature verifiers pointed at a program that cannot exist) with the person's
  credentials only (the credential helper, `core.sshCommand`, the ssh agent), in a session of its own without a
  terminal, within `limits.fetchTimeoutMs` (2 minutes), cancellable; nothing is deleted, no submodule fetched. No
  question reaches the page (as for a push); failures are `fetch-failed` with a reason and git's output redacted
  (credentials `***`, the home folder `~`). A test checks that no `--prune*`, `--force`, `--upload-pack`,
  `--recurse-submodules`, `--refmap` or `--all` is ever built, and one that a project's hooks do not run. git
  empties `FETCH_HEAD` as a fetch starts; after a failed fetch of the page the companion puts it back, so that
  `project.state.lastFetchMs` still says when the last fetch that worked was.
- **A pull is local**: `git merge --ff-only` of the upstream's remote-tracking commit with the guarded git (no hook:
  `post-merge`, `reference-transaction`; no filter; `merge.verifySignatures`, `merge.autoStash` turned off, `merge.ff`
  only). It changes nothing (`pull-unavailable`, with the pull for a terminal) unless the branch has no commit of its
  own the upstream lacks, no merge, rebase, cherry-pick or revert is in progress, no incoming file has a filter
  attribute (by the attributes of now and of what comes — the guarded git would leave Git LFS pointers), at most `limits.maxGitPaths` files come, and every
  incoming path is HEAD's version on disk and in the index (not changed, staged, new, ignored or deleted). No "before"
  copies: every file it writes is HEAD's version, kept by git. A secret by its name comes in as any file: git
  writes the bytes already committed, the page authors nothing (the page's own writes of secrets stay refused,
  `secret-file`). git runs at the top of the working
  tree, so these checks read the repository's paths; in a project inside a larger repository they cover the files
  outside the project too, the page gets the project's paths and a count of the others (never their names).
- **Told and journaled**: `project.changed` with no data to the subscribed connections after either; the journal has
  the remote's name, `behind` and `received`, or the numbers of commits and files — never an address, a path or an
  output.
- **Rates**: one git operation per project at a time, one fetch per project in `limits.minFetchIntervalMs` (10 s), the
  write rate; neither while writing is paused.

## Branches

D73: the page's menu of branches switches, makes, renames and deletes local branches; nothing goes to a remote.

- **With the guarded git only** (`crates/devtabd/src/git/branch.rs`): `git switch`, `git branch` with the guard of
  every guarded run — no hook (`post-checkout`, `reference-transaction`: the hooks folder is one that cannot exist),
  no filter, fsmonitor off, `--no-recurse-submodules`, `--no-guess` and `checkout.guess=false` (a name never turns
  into a remote's branch by itself). The server's own branch commands (`vcs_checkout`, `vcs_create_branch`,
  `vcs_rename_branch`, `vcs_delete_branch`) are not in the command enum: the server still gets no write but the five
  file writes. A test checks that a project's hooks, real in a terminal, do not run.
- **Names**: every name from the page passes git's rules for a branch's name (`check-ref-format --branch`) in the
  companion before anything runs (`invalid-params` naming the field and the rule), and `git check-ref-format` agrees
  before a branch is made or renamed. Such a name never starts with `-`; every command ends its options with `--`
  where git takes it, or takes the name as the argument of `-c`. A start (`from`) is `HEAD` or a commit's id, never
  a name; a short id that a branch or a tag would answer instead is `not-found`. A remote's branch is named only as
  `refs/remotes/<the branch git.refs listed>`.
- **A switch writes files**, so it is checked as a pull is: no merge, rebase, cherry-pick or revert in progress, at
  most `limits.maxGitPaths` files, none with a filter attribute (a secret by its name is written as any file, as
  for a pull), and every file it writes or deletes HEAD's version on disk and in the index (not changed, staged, new,
  ignored or deleted — git itself would overwrite an ignored file). Changes to other files go along, as in a terminal;
  nothing is stashed, nothing is forced (`--force`, `--discard-changes`, `--merge` are never built). No "before"
  copies: every file it writes or deletes is HEAD's version, kept by git. Only when the person chose Smart or Force
  Checkout on the page (`mode`, D78) are the files in the way moved aside: a "before" copy of each first, then a
  stash of exactly those paths by the guarded git (no hook, no filter: a filter among them is refused as without a
  mode; a secret gets no copy, the local history never holds one), the switch, and the stash put back (`smart`; what
  cannot come back stays in the stash) or dropped (`force`; kept when a copy could not hold a file's content, a
  secret's among them). Nothing else is stashed or discarded. A project that is a folder
  of a larger repository gets its own files named and the others counted.
- **Deleting** only a local branch that is not checked out here or in another working tree; one with commits the
  current branch lacks only with `unmerged` (the person confirmed on the page). The answer gives the commit it was on,
  so that it can be made again. A branch checked out in another working tree is not switched to, renamed or deleted:
  its working tree's HEAD is a file outside the project.
- **Told and journaled**: `project.changed` with no data after each change; the journal has whether a branch was made,
  how many files changed and how many commits a deleted branch had that the current one did not — never a branch's
  name or a path. One git operation per project at a time, the write rate; none while writing is paused.
- **`git.refs`** adds each local branch's upstream, `ahead` and `behind` (read with gitoxide from the repository's own
  configuration and objects, as `project.state` — nothing runs, also in a view project), each branch's commit time
  and the recent branches from HEAD's reflog (the end of the file, at most 1000 entries, only names of branches that
  exist).

## Local history

The feed merges the companion's own history, the server's local history and the commits of a file. With the
companion's own watching (the default) a point of the server is served only when it is older than the moment that
watching of the project began (`snapshots/<project id>/watch.json`, `sinceMs`): one writer for each moment; the later
points of the server are not listed, read, compared or restored (`not-found`). **What can be served** (S6): the server snapshots the *target* of a symlink, so a point — of any source — is listed, read, compared
and restored only while its path is, by `lstat`, a regular file inside the root (a symlink anywhere answers
`not-found`). For a file that is gone, the companion's copies and commits are served (they never hold a symlink's
target); the server's points only when the companion itself saw a regular file at that path — at a baseline, a
reconciliation or a batch of file events — never after it saw a symlink or a special file there, and only up to two
seconds after it last saw a regular file (or with the same content as such a point): a symlink swapped in later and
snapshotted by the server stays out. `history.content` checks that a server point's id is in that path's own history.

**The companion's copies** (`snapshots/<project id>/`, 0700/0600, compressed, by SHA-256) are taken before each write
from the page and after it ("Saved"), of every change on disk its own watching sees (below), of the uncommitted files
when a project is added or made writable, of what changed while the companion did not run, and — only with
`[history] watch = "server"` — of what the server's history leaves out (a batch of more than 400 paths, files above
2 MiB or not UTF-8). A file is read with `O_NOFOLLOW` through the system boundary, only when every folder on its way is the folder
itself and the file opened is the one `lstat` saw. They never hold secrets, `.git`, ignored files, binary files or
files above 5 MiB (a binary or larger file gets a point without content), nor the names the server's history left out
(`node_modules`, `target`, `*.pyc`, `.DS_Store`, … — `snapshots/exclude.rs`), nor what the person excluded (`devtab
history exclude`; a copy before a write is always kept). A path a rule leaves out is decided before its file is
opened: a secret is never read, not even into memory. The uncommitted files come from the server's restricted status:
the companion runs no git of its own for history. The work runs on a thread of its own, never on the thread that reads
the server.

**The companion's own watching** (`crates/devtab-watch`, derived from the server's, and
`crates/devtabd/src/snapshots/watch.rs`) watches the folder of every added project while the companion runs: the
system's file events (FSEvents, inotify, `ReadDirectoryChangesW`), or a poll of the folder every 2 seconds when the
system's watch is exhausted. *What it reads:* the names and `lstat` of the project's files, and a file's bytes only
through `read_for_copy` (no symlink followed, every folder on the way checked, a regular file only — never a FIFO or a
device); nothing outside the root, nothing under `.git`, nothing git ignores, no secret, no excluded or built-in name.
To know what git ignores it reads the project's `.gitignore` files, the repository's `info/exclude` and the person's
global excludes file of git (its path from the person's git configuration) — rule files, as the server reads them in
the same process; `.ignore` files are not read. A symlink is never followed by the watch, the walk or a copy. A
project on a network volume is neither watched nor polled. *What it writes:* `snapshots/<project id>/tree.json` (each
file's path relative to the root, size, modification time and, once read, the SHA-256 of its content — as sensitive as
`points.jsonl`) and `watch.json` (when its watching began and when the whole folder was last checked), 0600 in the
project's 0700 folder; points in `points.jsonl` as any copy. Neither file is signed or encrypted: only the person
writes the state folder, and a damaged index costs at most a point too many or one checked again. *What the page can
do:* nothing — no method, no parameter turns the watching on or off or names a path to it; only the person chooses
`[history] watch` (`devtab history watch`), the patterns and a purge, from the terminal. *What a hostile repository
can do:* a huge tree is bounded by the index (200,000 files, then only known files are checked); a storm of events by
the queue of the watcher (100,000 events) and the paths waiting (100,000), each of which, when full, ends in a check
of the whole folder against the index instead of a silent loss; a file written without end by one point every
2 seconds (without content: one every 10 minutes), an early retention of the project after 64 MiB more, and a reserve:
automatic copies stop 256 MiB below the hard budget, so they never bring the page's writes to `disk-low`. No event
is dropped silently: a full queue, a full set of paths and events the system said it lost end in a check of the whole
project and a gap with the cause `lost-events` (`history.gap`). The debug log has counts and project ids only — never
a path, a file's name, a pattern or a content, in the lines of the derived code too; the journal has one line for a
change of `[history] watch` (its value), no path; `devtab history report --json` has ids and numbers. `devtab pause`
stops the page's writes, not the watching. No network.

**Budgets** (S16): the copies of all projects share the hard budget of 2 GiB, and less than 2 GiB free on the volume
of the state or of the project stops them: an automatic copy is skipped (the problems list says so) and a write from
the page refused (`disk-low`) — older copies are never dropped to make room. These two are not settings. Retention
keeps by default five working days and 512 MiB per project in each store; only the person changes them, with
`devtab history keep` (or by editing `config.toml` while the companion is stopped) — the page has no method for it,
and a project's settings layer cannot change them for the server (S8 above). A shorter term removes versions, so the
command asks on the terminal (the folder's name, or `all`) or needs `--yes`, as a purge does. A copy taken before a
write from the page lives at least a day whatever the term, never above the hard budget. Retention judges a record
of the index only by its time, label, content and group, and writes every record it keeps back as it was; the copies
of one action (a group) are kept or removed together.

**Restore** (`history.restore`) needs a writable project and goes through the write policy of a save (secrets,
`.git`, symlinks, read-only files, the check after the write); the file must still be the version the page showed
(`conflict`); a copy "Before restore" of what is there is kept first, always. It writes through the server's document
layer like `file.save` (and `file.create` for a file that is gone); the server's `history_restore` is not in the
command enum — it would not keep what it overwrites.

**Labels** (`snapshots/<project id>/marks.jsonl`, 0600 in the project's 0700 folder) name moments of a project's
history; a label holds no file. The page puts, renames and deletes them in a writable project only and not while
writing is paused, at most `limits.writesPerSecond` writes a second and `limits.maxMarks` labels a project; it cannot
choose a label's time or kind, nor rename one the companion put. A name is at most `limits.maxMarkNameChars`
characters without control, invisible or bidirectional characters, and the page shows it as text. The person may put
labels from the terminal (`devtab history label`) in any added project, read-only ones too: the companion knows no
edition of the page. Whatever a name says — a path, a password — stays on this machine: the journal records only the
method, the project, the outcome and the kind of the mark, never its name, and `history.changed` carries nothing.
Labels go with the versions of their day and with a purge; a previous version of the companion never opens the file.

**Groups and the marks of git operations.** The copies the companion keeps for one action of the page that writes
several files — a folder deleted (`file.delete`), changes discarded (`git.rollback`), Smart or Force Checkout — carry
one group: a name the companion writes (`Before deleting the folder <path>`, `Before discarding changes`, `Before
switching <from> → <to>`) and one time, the project's own for that group. The page cannot name a group or choose its
time; `history.group` only reads a group's points, by the same rules (S6) as the project's feed, and asks the server
nothing. A group copies nothing the single copies did not: a folder holding a secret is not deleted and a secret is
not rolled back, before any copy; Smart and Force Checkout keep no copy of a secret. After a commit, an undone commit,
a push, a pull that brought commits and a switch of branch made from the page — never what is done in a terminal —
the companion puts a mark of kind `system` in that project's history: the operation, the commit, the branch, the branch
it came from, the remote and the number of commits. The page has no method that puts one. Group names hold a folder's
path and marks hold branch and remote names: both stay in the project's 0700 folder on this machine; the journal adds
nothing for them (the operation's own line is as before, without names), a mark that could not be written is logged
without names, and `history.changed` carries nothing. A mark beyond the project's limit (`limits.maxMarks`) is not
written, and the operation goes on.

**Renames from the page** (`snapshots/<project id>/renames.jsonl`, 0600 in the project's 0700 folder) link an old
path to a new one: one line each, written only by `file.rename` after the rename happened and checked inside the
project — never from the server's events, git or a guess about a rename made elsewhere — with the regular files of a
renamed folder. A file's history across them (`renames: true`) serves each point of an earlier path by S6 of that
point's own path; the link stands for the companion having seen a regular file at the old path when it renamed it (it
checked that itself, without following a symlink), and the symlinks of a renamed folder are noted as symlinks, whose
server points are never served. `diff.sides` and `history.restore` take such a point only for the file it belongs to
and inside its stretch of time, and a restore writes into the path asked for, through the write policy; nothing is
restored to the old path. The answers asked without `renames` are as before but for one hint (`renamedFrom`). The
companion knows no edition: what a page asks for is the page's. A link goes with its copy "Before rename" and with a
purge, and the journal never names it.

**Purge** removes exactly three folders: the server's history folder of the project (`server-home/data/history/<16 hex
characters>/`, a folder, not a symlink, whose `project-root` file holds exactly the project's canonical root), the
server's index of the project (below) and `snapshots/<project id>/`. The page can only ask
(`history.requestPurge`): the person confirms in the companion's window — none in this version, so the page gets
`confirmation-unavailable` with the command — or runs `devtab history purge` (typing the folder's name on the
terminal, or `--yes`). The journal records restores, purges and changes of patterns with counts only.

**The server's index** of a project (`server-home/data/index/<16 hex characters>/index.redb`: names, kinds and places
of declarations, for completion and navigation by name; built by parsing, it may hold names from secret files, which
the companion filters out of its answers) is deleted when the project is removed (`devtab remove`, `project.remove`)
and by a purge, always after the server closed the project. The folder's name is computed from the project's
canonical root as the pinned server computes it (FNV-1a, `crates/devtabd/src/server_index.rs`, held to the server by
a test); only that folder is removed, and only when it and `data/index/` are folders, not symlinks. The server builds
the index anew when the project is opened again. The project is removed even when its index cannot be deleted (a
warning in the debug log); `devtab history purge` deletes it later.

## Open files

A person can give the page one file outside the projects: `devtab open <file>` in a terminal (the command is the
consent; a sandboxed caller never reaches `admin.sock`), or Open With → DevTab.Dev in Finder (below, "Finder's Open
With"). The page never names a path: the opening waits two minutes
as a one-time token of 128 random bits, sent as `open.requested` only to the page with the latest focus, and bound to
the extension's origin, which the relay names to the supervisor as its own first frame; a page of another extension,
or a connection without a named origin, cannot claim it. Rights are kept by the supervisor per file id: at most 20
files, each dropped after 30 days without a person opening it, or at once with `devtab files forget` or
`openFile.forget`.

The rules are applied to the canonical path, and also to the path as given (a symlink named `.env` is a secret too).
Secret places — secrets' names, `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube`, `~/.azure`, `~/.config/gh`,
`~/.config/gcloud`, `~/.docker/config.json`, the keychains, the browsers' data folders, the companion's own state —
open read-only. Files that run by themselves (the shells' start-up files, `~/.gitconfig`, the fish configuration,
launch agents, autostart entries, systemd user units, anything inside a repository's `.git`) are writable, marked
`executes`, journaled and copied before each write, unless `[files] executes = "read"`. Not UTF-8, another volume, a
file the person cannot write, or `--read-only`: read-only. Binary files and files above 5 MiB are not opened. A link
of the URL scheme is refused for secret places and for files that run by themselves, and never gives writing
(below, "Links"; the rule is in `policy/places.rs`).

For an open file the supervisor reads and writes the file itself: no server command, no git, no hook, no listing of
the folder, no other file read (no `.editorconfig`), nothing created, renamed or deleted but the temporary file of a
write. A write compares the page's hash with the text on disk, keeps a "before" copy in `snapshots/<file id>/`, writes
a temporary file beside the file (created never over anything and never through a symlink, with the file's
permissions), looks once more that the file is still the regular file of the same volume and inode with the same
bytes, and renames it over the file. A file replaced by another inode, moved, or turned into a symlink falls to
read-only until a person opens it again.

## Scratches

The page keeps its scratches — files of no project — on disk in the companion's own folder `scratches/` (0700), one
file each (0600, written new at every save, so never executable), with its name and language in `.meta/`. The page
names a scratch only by the id the companion gave it (`s_` and 10 base32 characters); every path is built from that id
and the companion's own table of extensions, so no request reaches outside the folder, and no answer carries a path.
Inside the folder nothing follows a symlink: a name of a scratch's shape that is not a regular file is not a
scratch; files are opened with `O_NOFOLLOW` and written as a new temporary file (`O_EXCL`) renamed over the scratch.
A name the page gives is refused with control, invisible or bidirectional characters and with what a file name may
not hold (it is printed by `devtab scratch list`). No server command, no git, no hook. A write needs the version it
started from (`conflict` otherwise, also when the person edited the file in another editor). The writes stop while
writing is paused; at most 200 scratches of 1 MiB, the general write rate, nothing below the disk floor. Deleting
moves the scratch to `scratches/.deleted/` (30 days, at most 200), never deletes it for good at once. Scratches are
the person's own files: the companion does not look for secrets in them. The journal names a scratch by its id only.

Every change is told to every connected page that sees the scratch (`scratch.changed`: the id, the version, the name and
the language — what `scratch.list` already gives it). A thread watches the folder and its `.meta/` with the system's file
events (not their subfolders, never a poll); an event only makes it list the folder again through the same code as
`scratch.list` — no path an event names is opened or trusted. A scratch made or opened from the terminal or the menu
bar goes to a connected page only as an opening of its own (a one-time token, five seconds, the page's extension, a
page that said it claims scratches); the page learns the scratch's summary, never its path.

The folder is the default `scratches/` or one the person chose (`[scratches] dir`): only `devtab scratch dir` and
the menu bar's settings window (the same request on `admin.sock`) change it; the page has no method for it and never
learns the path. A chosen folder is refused unless it is absolute without `..`, its parent exists (only the last
folder is made, 0700), it is not a symlink, a file or another user's folder, not the root, the home folder or a
folder holding it, and not inside the state folder or an added project; it is kept with its parent's symlinks
resolved, and checked again (a folder, not a symlink, this user's) at every use. Its mode is the person's; the
files in it are 0600. A change moves each scratch, record and deleted scratch one file at a time — a rename on one
volume, else a copy into a new temporary file (`O_EXCL`, `O_NOFOLLOW`), flushed and renamed into place before the
original is removed — never over a file already there; what cannot move stays and is named. The journal records the
change (where the folder comes from, how many moved), never the folder. A folder macOS guards from a program in the
background (Desktop, Documents, Downloads, iCloud Drive, cloud storage, other volumes) is accepted with a warning:
the supervisor may be refused there until the person allows it, and the page then keeps its scratches in the browser.

## Browser profiles

One companion may serve pages of several browser profiles. `profiles.json` says which projects and scratches each holds;
a page gets only those: its lists, every call that names a project, a scratch or a terminal session (another profile's is
answered as one that does not exist, by one check before the method runs: `crates/devtabd/src/api/profiles.rs`), its
subscriptions, its events and its openings.

**This is a convenience, not a boundary.** A page says itself which profile it is, by its install number
(`hello.install`); the companion does not verify it, and a page that names none sees everything, as pages did before.
`profiles.list` tells every page the names of the profiles and the names and folders of their projects, so that the
person can take one over, and `profile.addProject` does it without a window: the person added the folder before, and its
class, its permissions to push and its trusted folder do not change. The menu bar's submenu "Add Project To" shows the
names of the profiles too, when there are several: the person gave them. So nothing here may be relied on to keep a page from
a project; what a page may do to a project is decided by the project's class alone.

A file that cannot be read gives errors, never a shorter list, and is not written over. The names are cleaned like a
scratch's (no control, invisible or bidirectional characters); the journal names a profile by its id only.

## Finder's Open With

"Open With → DevTab.Dev" on a file is the person's own act, like `devtab open`: the file opens editable unless the
place forbids it (the rules above), without a window to confirm. The way in:

- **The helper.** `DevTab.Dev Open.app` (`packaging/app/open/Info.plist.in`, executable `devtab-open`) declares
  document types for text and source files (`public.plain-text`, `public.source-code`, `public.script`, JSON, XML,
  YAML, Markdown, CSV) with the role Editor and the rank **Alternate**: Finder lists it, the system's default
  applications never change, and the companion never asks to become one. `LSUIElement`: no Dock icon; it draws no
  window. It declares no URL scheme. It never reads the file and never talks to the browser: it sends the path to
  `run/open.sock` and, once the supervisor accepted the opening, yields its activation to the browser the supervisor
  names (`yieldActivationToApplicationWithBundleIdentifier:`, macOS 14 and later), so that the page can bring its
  window forward. A file opened while it runs is another Apple event, handled the same way; it quits after two idle
  seconds. On the command line, `devtab-open --file -- <path>` takes exactly one argument after `--` as data — a path
  or a `file://` address of this computer — and executes nothing; a relative path, a control or direction-changing
  character, a path above 1024 bytes, another host, a query or a fragment are refused before anything is sent.
- **`open.sock`** (0600, in `run/`) understands one request per connection, `{entry: "file", raw: <path>}` and
  nothing else that could steer the supervisor: an unknown field, another entry, a second request already sent, or a
  frame above 4 KiB is refused and opens nothing. It accepts only the helper — in a development build by the
  executable's path (the `devtab-open` next to `devtabd`, the one in the assembled bundle there, the one `devtab
  integrate on` placed), in a signed build by a code-signature requirement — from the same user, never a sandboxed
  process. The path is checked again and canonicalized; a file whose name's extension is not in
  `[integration.open_with] types` is refused in a sentence. A name without an extension — `.zshrc`, `.gitconfig`,
  `LICENSE`, `id_rsa` — is accepted (`no_extension = true`, the default, so that the owner's decision D42 holds: a file
  that runs by itself opens editable with the mark, a secret read-only); `devtab integrate on open-with
  --no-extension refuse` refuses such names, and `types = ["*"]` takes any file. Then the opening is the one
  `devtab open` makes: `via: open-with`, the policy of places, the limits of openings (shared with the terminal), the
  journal line (channel `open-with`, `entry` and `confirmed` `open-with`, no path), the page told or the browser
  started.
- **Turning it on** is only the person's command outside the browser: `devtab integrate on open-with` copies the
  assembled helper (`helpers.noindex/` next to `devtabd`: Spotlight does not index it, so the system does not find
  it there by itself) to `~/Applications/DevTab.Dev/DevTab.Dev Open.app` — folders and regular files
  only, nothing over something that is not the companion's helper — and registers it with Launch Services
  (`LSRegisterURL`); `integration.json` (0600) records the copy, the folders made for it and the registration, and
  `devtab integrate off open-with` undoes exactly that (`lsregister -u`, then the copy and the folders it made, when
  empty). The page has no method that registers anything. Off by default. A debug build registers nothing unless
  `DEVTAB_REGISTRAR` names a stand-in program: the tests and development passes never tell the machine's Launch
  Services anything.

## Links

A link of the companion's scheme can come from anywhere — a terminal (`open 'devtab://…'`), a build's message, a
document, a chat, any web page (the browser asks "Open DevTab.Dev?" once; with "always allow" for a site it no longer
asks) — so a link is **only a request**: its power is bounded by the supervisor, not by the browser's question.

- **One form, read as untrusted data** (`devtab_companion_api::open::parse_link`):
  `devtab://file/<absolute path, percent-encoded as in a file:// address>[?line=N[&column=M]]`, `N` and `M` counted
  from 1. It says only "show this file at this place": no command, no installation, no clone, no profile, no mode.
  Refused before anything is looked at: another host, a fragment, another or a repeated parameter, a column without a
  line, a number that is not 1–999 999 999 in plain digits, a character a URL does not hold (a space, a quote, a
  backslash, anything not ASCII), more than 3200 bytes; once decoded, an encoded NUL, bytes that are not UTF-8,
  control, invisible or bidirectional characters, `.`, `..` or empty segments, a path above 1024 bytes. The helper
  checks the link before sending it; the supervisor checks it again.
- **The helper.** `DevTab.Dev Link.app` (`packaging/app/link/Info.plist.in`) is the same `devtab-open` declaring only
  the URL scheme `devtab` (`CFBundleURLTypes`, role Viewer) and no document types; `LSUIElement`, no window. Which
  bundle it runs in it reads from the bundle's own `Info.plist`: in the bundle of links it hands over only links of
  the scheme, in the bundle of "Open With" only files. On the command line, `devtab-open --url -- <link>` takes
  exactly one argument after `--` as data and executes nothing (the lesson of CVE-2018-1000006: a registered command
  on Windows will be `"…\devtab-open.exe" --url -- "%1"`). It waits up to 150 seconds for the answer (the window's two
  minutes and the browser).
- **What a link opens** (`crates/devtabd/src/links.rs`), in this order:
  1. links are off (`[integration.url] on = false`, the default) or stopped after three cancels: refused (`off`);
  2. at most 5 links in any ten seconds (counted apart from a person's openings, so that a page sending links in a
     loop does not hold up `devtab open` or Open With) and 8 openings waiting for a page: `rate-limited`;
  3. a secret place or a file that runs by itself, judged first on the path as given — before the file system is
     asked anything — then on the canonical path (a symlink is judged by its target and by its name): `not-found`
     with the sentence "no such file", the same answer as a file that does not exist, and no window — also inside an
     added project (a link does not show a project's `.env` on the screen);
  4. a file of an added project: opened as that project's file, with the project's class, without a window — the page
     can open it anyway;
  5. a file already among the open files: offered as it is there (its mode, which a person gave), without a window —
     the page has it anyway; a link neither raises nor lowers its mode and does not renew its 30 days;
  6. any other file: with `[integration.url] outside = "refuse"` (the default while the companion has no window of its
     own) refused in one sentence (`outside-projects`); with `outside = "confirm"`, a binary file or one above 5 MiB is
     refused first, then the companion's window asks — one at a time for the whole supervisor (`confirmation-busy`),
     "Cancel" by default, two minutes, never on a terminal — showing the canonical path with `~` and saying it comes
     from a link; confirmed, the file is checked again (the same canonical path, the same volume and inode; otherwise
     nothing opens) and becomes an open file in mode **read**, `via: link`. Only a person makes it writable: `devtab
     open` or Open With of the same file. This version has no window: `confirm` is refused as
     `confirmation-unavailable` (a debug build can name a stand-in program, `DEVTAB_CONFIRMER`, for passes from the
     terminal);
  7. three cancels in a row (a window not answered in time counts; a confirmed link starts the count again) within ten
     minutes turn links off until `devtab integrate on url`; this is recorded in `integration.json`, so a restart
     keeps them off.
- **Nothing in a link runs anything**: it names a file and a place in it. A link still runs nothing; a click in the
  terminal at `allow` may, by the person's setting (below, "The terminal": `terminal.openPath` with `system`).
- **The journal** has one line per link, channel `link`: for an opening, the target (`project` or `file`), the mode and
  what decided (`confirmed`: `project`, `files-list` or `window`); for a refusal, the code and `why` (`off`, `stopped`,
  `invalid`, `flow`, `missing`, `place`, `outside`, `content`, `unavailable`, `busy`, `declined`, `changed`) — never
  a path or a name.
- **Turning it on** is only the person's command outside the browser: `devtab integrate on url [--outside
  confirm|refuse]` copies the assembled `DevTab.Dev Link.app` to `~/Applications/DevTab.Dev/` and registers it, as for
  Open With; `devtab integrate off url` undoes exactly that (a folder both helpers share is removed by whichever is
  turned off last). `devtab doctor` says whether the helper of links is there and known to the system, whether links
  are stopped, and whether another application claims the scheme (`LSCopyAllHandlersForURLScheme`; which application
  opens a link when two claim it is the system's choice). The companion never makes itself the default for the scheme
  through an API; registering the only bundle that claims it is enough.

## Starting the browser

When an opening finds no connected page of the extension the settings name (`[browser] extension`: the stores', and
in a development build the development ids `devtab install-host --dev` allowed; when no id is known, any page the
relay named, as before), the supervisor starts the browser on the extension's page, unless `[integration] when_closed
= "notify"` (then it only tells the person). Neither the browser nor the profile can be chosen by a page: they are the
companion's settings (`devtab browser set`) or what it finds itself. Firefox differs in the points of "Firefox" below.

- **The command line** is the browser's own executable — the one set, or the one at its usual place in `/Applications`
  or `~/Applications` — and exactly two arguments: `--profile-directory=<folder>` and
  `chrome-extension://<id>/src/app/index.html#/projects/open/<token>`. Nothing from a request, a path or an address
  reaches it; the folder is one path segment without `/`, `\`, NUL or control characters, and goes in the same
  argument as the switch, so a name with spaces, quotes or a leading dash stays a name. No shell runs; the browser runs
  in a process group of its own, without the supervisor's stdin, stdout or stderr. When no profile could be chosen
  (on macOS: none found by name, or several and none remembered) the address is the only argument and the browser
  opens the profile it used last.
- **Launch Services for a browser that is not running (macOS, D68).** It is started with `/usr/bin/open -a <its
  application bundle> --args <the same arguments>` — the bundle is the one around the executable found or set, never
  a name from a request — so that macOS takes it for an application started on its own: the privacy questions of its
  whole session (camera, microphone, `~/Downloads`) are the browser's, not charged to `devtabd`, which as a bare
  executable would be refused them without a question. A running browser (its executable among the processes,
  `proc_listallpids`/`proc_pidpath`), or an executable outside an application bundle, is started directly: the
  started process hands the command line to the running browser and ends. A debug build never asks Launch Services
  (no test registers a fake application): it starts the executable unless `DEVTAB_OPENER` names a stand-in.
- **The profile folder is checked before every start** — it exists and holds `Extensions/<id>` or
  `Local Extension Settings/<id>` — because a browser given a missing `--profile-directory` silently creates an empty
  profile; `--ignore-profile-directory-if-not-exists` is never used (it would take the last profile, maybe another).
- **The token** in the address is the opening's one-time token (128 bits, two minutes, claimed once); it is bound to
  the extension whose page was started, so another extension's page cannot claim it. In the browser's history it is
  useless after the claim or two minutes.
- **One repeat.** Not claimed within five seconds, a page of that extension that connected meanwhile is told, else the
  same command line runs once more; not claimed five seconds later, the person is told (what `devtab open` prints, a
  journal line, and a notification, which the menu bar program posts: on macOS only an application bundle may, so the
  supervisor keeps the message until the menu bar program takes it with `menu-bar`, two minutes at most).
- **"Open DevTab.Dev"** (`devtab browser open`, the menu bar) starts the same browser and profile with the same two
  arguments, the second the page's own address without an opening (`chrome-extension://<id>/src/app/index.html`);
  nothing of a request reaches the command line, and a failure is answered, not notified.

- **Firefox.** The extension's pages have another address in every Firefox profile, so the page names its own in
  `hello.address`, and this one value of a page does reach a command line. It is taken only on a connection whose relay
  checked the extension's id in Firefox, only as exactly `moz-extension://<uuid>/` (32 lowercase hexadecimal digits in
  five groups), kept in `firefox.json`, checked again when that file is read and when the command line is made, and the
  companion adds the page and the route itself: the result is one argument, which can be no option of Firefox's, no file
  and no web address. A compromised page could name another number, and an opening would then start Firefox on a page
  that does not exist, or on another add-on's: its token is bound to the extension's id and is of no use there. No
  profile is named (Firefox chooses it), Firefox's folder is only looked for, never listed or read, and nothing is
  claimed of its profiles. Firefox is started only after a page of it connected once.

**What the companion reads of the browsers' data folders** (secret places for open files; read here only for this).
**On macOS nothing is listed or read** (D68): since macOS 27 a protected browser's data folder (Chrome, Edge, Brave
and others, by Apple's list) refuses other programs both, and the companion asks no one for that access, so it treats
every browser alike — only `lstat` of `Default` and `Profile 1` to `Profile 100` and, in each, of `Preferences`,
`Extensions/<id>` and `Local Extension Settings/<id>`; no label, no install number. `devtab doctor` and `devtab
browser detect` alone try the data folder's listing, to say whether macOS keeps it closed; nothing of a listing is
used. **On Linux and Windows:** the listing of a browser's data folder and `lstat` of each profile's `Preferences`,
`Extensions/<id>` and `Local Extension Settings/<id>`; with more than one profile holding the extension, the regular
files of the extension's **own** settings folder (`Local Extension Settings/<id>/`, at most 64 files and 32 MiB,
without following symlinks), compared as plain bytes with the install numbers pages named in `hello` — nothing of
them is kept. Only `devtab browser detect` reads `Local State`, and of it only each profile's `name`, cleaned of
control and bidirectional characters and cut to 60 characters, to label the choices on the terminal: never kept,
journaled or sent to the page; the sign-in address and every other field are skipped unread into anything.
`browser.json` (0600) keeps the install numbers pages named (at most 16) and the profile folder each was found in, and
for each extension and browser the profile a page claimed an opening in after the companion started it there (at
most 16). The journal names the browser, the attempt and how the profile was found — never a path, a profile folder
or a label.

## The terminal

The page can have terminals: sessions of the companion's own (`crates/devtabd/src/terminal/`), never a command of the
server. A session of the page is the person's shell (their login shell; on Windows PowerShell, else `cmd`) in a
pseudo-terminal of `devtabd`; a session of the person is a program they started in a terminal of their own with
`devtab run`, which the page may watch and never type into. The page never names a program, an argument, a variable or
an absolute path: the shell is the person's by the companion's rule, its environment is the one the companion was
started with, and its folder is the home folder, a folder of an added project (by the path rules below; a project of
either class) or where another session's program is. No answer carries a path; session ids are `t_` and attachment ids
`a_`, each with 10 base32 characters.

One setting guards it, for the whole companion: the terminal's **position**.

| Position | What the page can do |
|---|---|
| `off` (the default) | nothing but read the position: no session is listed, opened or watched; turning it off ends the page's sessions and every view |
| `watch` | list and watch the sessions of both origins — their output, the last 4 MiB of it too — and type into none; no shell is opened |
| `allow` | open shells, type into the page's sessions, resize and end them; watch the person's sessions, never type into them |

The person sets it (`devtab terminal off|watch|allow`, the menu bar), and so does the extension's page
(`terminal.setPosition`): the extension's page can switch the terminal on, so for a compromised page the position is
no barrier; the companion builds no extra protection. The companion knows no edition of the extension: when the page
offers to switch it is the extension's business. Every change is a line in the journal with who made it (`via`:
`terminal`, `menu-bar` or `page`) and the sessions it ended. A caller whose sandboxing the system cannot tell
(`devtab doctor`) never reaches the terminal: every method but `terminal.state` answers `terminal-unsafe-peer`, the
state lists no session, and a raise from `admin.sock` is refused too. The dispatcher checks the peer and the position
before any handler, from the policy's table (scopes `terminal-watch`, `terminal-input`, `terminal-switch`); every
refusal is journaled.

devtab run keeps the program's PTY itself; the page can never type into it. The mirror on `admin.sock`
(`terminal-mirror`) carries the program's output to the companion and nothing back but one `closed` frame; it needs
the position `watch` or `allow` and a caller the system says is not sandboxed, and a frame that is not the mirror's
ends it. Its copy waits in a queue of 1 MiB in `devtab run`; what does not fit is left out, so the person's terminal
never waits for the browser.

**Links in the output.** At `allow` the page may ask whether a path exists and open a file read-only, show a folder,
or hand a file to the system's default program (the system decides what runs for that file type; the person chose
this in Settings) — no more than its shell can; never at `watch` (`terminal.resolvePath`, `terminal.openPath`, scope
`terminal-input`). An http(s) address opens in the system's default browser at `watch` too, as a click on a link
does in other terminals (`terminal.openAddress`, scope `terminal-watch`): the browser shows it, nothing runs on the
computer. The page sends
the text it read on the screen; the companion takes it apart itself (`crates/devtabd/src/terminal/paths.rs`: an
absolute path, `~/…` in the sessions' home folder, or a path relative to the folder of the session's program in
front, then a line and column), finds the path and answers only whether it is there, a file or a folder, the line and
column, and the added project and the path inside it — never an absolute path, and nothing for a path inside `.git`.
A file outside the added projects opens read-only, `via: terminal-page`, by the rules of links: a secret place or a
file that runs by itself answers `not-found`, the answer of a file that is not there; a file already open opens as it
is. The opening waits only for a page of the extension that asked (the relay named its origin): no `open.requested`,
no browser started. Handing a file to the system's default program has the same two refusals, in a project as
outside, and no list of its own of dangerous types. What starts is a known program with one argument, never a shell:
on macOS `/usr/bin/open` (`-R` to show a file or a package in Finder), on Linux `xdg-open` from `/usr/bin` or
`/usr/local/bin` with the session's `DISPLAY` or `WAYLAND_DISPLAY` (a file is shown by its folder; waited for, as
`open` is, up to ten seconds: its exit 3 is no program for the type, any other failure is failed), on Windows
`explorer.exe` to show and `ShellExecuteW` with `open` for an address or a file. An address is `http` or `https` with a
host, at most 2048 characters, no control character or space; no other scheme opens. Openings of all three kinds count
together against 5 in ten seconds (apart from the person's and the links'); `terminal.resolvePath` has 20 a second of
its own on top of the terminal's budget. The journal has a line for each opening (the session, what was done, a file
or a folder, whether it is in a project, and the project's id) and for an address its scheme only — never a path, an
address or a host; a successful `terminal.resolvePath` leaves no line.

**Paths with spaces in the output.** At `allow` the page may also ask where a path with spaces under the pointer
ends (`terminal.findPath`, scope `terminal-input`, never at `watch`): it sends the text, where a path may start in it
and up to four folders a bare name may be in. To answer, **the companion may read the names in a folder to match a
path the page read on screen; names never leave the companion** — read-only, never a write, never a file's content
(but the first bytes of an image it may open, as for `terminal.resolvePath`). The answer is offsets into the text the
page sent, a file or a folder, the line and column, the added project and the path inside it, which base it was found
in and how the text was read — never a name read in a folder and never an absolute path. The walk
(`crates/devtabd/src/terminal/find_path.rs`) reads a folder only where a space comes before the next `/`, at most 16
folders and 4 096 names in each per call; a bigger folder, or one on a network or removable volume (or one whose
volume the system cannot tell), is not read: the text up to each end after the pointer is looked up instead, at most
64 lookups. It runs on one thread per session (`terminal/path_worker.rs`) and the call waits for it at most 30 ms:
past 25 ms of its own, or while the session's thread is still on its previous question, the answer is `too-slow` at
once, never queued. A thread that a disk holds past its time (a mapped drive whose server is gone) is left to itself,
what it answers goes nowhere, and the next question has a new thread; on Windows at most two threads at a time are on
one network drive, elsewhere at most 32 are left behind in all. Each call takes one unit of the terminal's budget and one
of the 20 a second it shares with `terminal.resolvePath`. Beyond `terminal.resolvePath`, a name may match without
case on a volume without case and with any kind of space (U+202F, U+00A0): less than `ls` in the session's shell. An
answer leaves no line in the journal; `too-slow` leaves one with the session, why, the numbers of starts and bases,
the folders read, the lookups and the time — never the text, a base or a path.

**Images in the output.** At `allow` the page may also read the bytes of an image it opened from the terminal, up to
5 MiB, read-only — no more than `cat` in its shell; never at `watch` (`terminal.readImage`, scope `terminal-input`).
An image is a file whose first 64 bytes are PNG, JPEG, GIF, WebP, AVIF, BMP or ICO
(`crates/devtabd/src/terminal/image.rs`) — never its name; an SVG is markup and opens as text, HEIC and TIFF are
refused by name (`unsupported-image`). An `editor` click on one keeps it open for the extension of the connection
that clicked (`terminal/images.rs`: in memory, the last 64, until the companion restarts; the id is `i_` and 10
random base32 characters) under the rules of an editor opening — outside the projects never a secret place or a file
that runs by itself, and the companion does not read even the first bytes of such a file — and counted with the
terminal's other openings. Every `terminal.readImage` reads the file again: the id of another extension, a forgotten
one and one never given answer the same `not-found`; the path must still be canonical (no folder on its way has
become a symlink), its last name is opened without following a symlink, its place is judged again, and it must still
be a regular file of at most 5 MiB whose first bytes are an image the page shows. The answer has the file's last
name, never its folders; nothing is written, and a successful read leaves no journal line (opening one is journaled
as `kind: image`, without a path).

What a compromised page can do: at `allow`, everything the person can do in a shell, at any time, while the position
is allow; an update of the extension with harmful code is code run on every computer with the companion allowing the
terminal. At `watch`, read the output of every session and its last 4 MiB — what the person's `devtab run` prints,
secrets included — and open http(s) addresses in the system's browser. At `off`, nothing (and it can set `allow`
itself, above).

The journal records each opening (the session, where it started: `home`, `project` with the project's id, `like`),
each end of a view (the reason and how many bytes were sent), each end of a session (its exit code, or why the
companion ended it: `position`, `stop`, `devtab`), each change of the position and every refusal — never a byte of
input or output, a title, a program or a folder. A successful `terminal.state`, `terminal.ack`, `terminal.input` or
`terminal.resize` leaves no line. The pause of writing does not touch the terminal (it is about files and git). The
names of the environment the companion's own git never takes (`GIT_*`, `DYLD_*`, `NODE_OPTIONS`) do reach the shell:
they are the person's, as in any terminal of theirs. Limits: 20 sessions, 8 views of one session, 2000 terminal
calls a second apart from the reads, 64 KiB of input at a time, an output frame of 64 KiB and at most 256 KiB sent
ahead of what a view acknowledged ([guide](guide/terminal.md)).

A session of the page with no view left — no open stream of `terminal.attach` — is kept, to be attached to again,
and ends by itself after a time the companion keeps in `terminal-lost.json` (24 hours by default, 15 minutes to a
week, or never), counted from its last view's end on the wall clock and only once the companion was also awake five
minutes since then; whether a program runs in it does not matter. A session with a view, and a session of the person,
never end so. The person sets the time (`devtab terminal lost-after`, the menu bar) and so does the page
(`terminal.setLostAfter`, in any position, from a caller the system says is not sandboxed); the companion knows no
edition, and the time guards nothing: a page that may keep a shell may keep a view open as well (D80). Where the
extension cannot tell a closed page by its stream, its background part sends `terminal.lease` once a minute with the
attachments its open pages hold: one older than a minute that it leaves out is detached, and a connection that leased
once and then sent none for three minutes of the awake clock loses every attachment — only its own; an id of another
connection is passed over. The sessions without a view count against the 20 sessions: `terminal.open` is refused with
`withoutView` in its data, and nothing is ended to make room. The journal has a line for each change of the time
(`terminal-lost-after` with who made it) and each end by it (`terminal-lost-ended`: the session, the time, whether a
program ran — no title); a successful lease leaves none.

**Notifications.** At `watch` and `allow` the page may ask for a system notification about a session
(`terminal.notify`), which the menu bar program shows. By default the words are the companion's own, built from a
kind, a need, two numbers and the session's title, which the companion reads itself — a page cannot make it say
anything else. At `allow` the page may give a title and a text of its own, as it could type anything in a shell:
control characters and marks of direction (which could make a notification read otherwise than it is) are taken out,
white space joined, and the lengths bounded (`limits.maxTerminalNoticeTitleChars`,
`limits.maxTerminalNoticeBodyChars`); a notification is plain text, never markup. What a compromised page can do with
it: show a notification under DevTab.Dev's name that says what it wants, at `allow` — at most
`limits.terminalNoticesPerMinute` a minute per connection and one per session every ten seconds. Nothing is kept for
a menu bar program that is not running. A click comes back only to the connection that asked (`terminal.reveal`); the
id is random and the companion forgets it after 64 more or a restart. The journal records the session, the kind,
whether the page's words came and whether the menu bar program was there; the menu bar program's log does not record
a terminal notification's words.

**Shell marks.** With `shellMarks` the companion starts zsh, bash, fish or PowerShell so that they read scripts of its
own (`shell/` in the state folder, 0700 and 0600, written again whenever they differ from this companion's) before
the person's start files; the person's files are never written, and what was changed to get there (`ZDOTDIR`, `ENV`,
POSIX mode, `HISTFILE`, `XDG_DATA_DIRS`) is the person's again before their files run. macOS's own bash, which reads
no `ENV`, is started with `--rcfile` naming the script instead and stays no login shell; the script reads the login
files. The page chooses no part of it: the shell is still the person's, the scripts are the companion's. The scripts
print only the marks (OSC 133) and the exit code of each command.

## Updates

A companion installed from a release asks for newer versions of itself and installs them ([guide](guide/updates.md)).
What it installs rests on one thing: a key compiled into the program.

- **Who uses the network for it:** only the supervisor `devtabd` — its clock, once a day, and a check the person, the
  menu bar or the page asks for — and `devtab update` when the person runs it (`devtab update --check` asks itself
  while the companion is stopped, and writes nothing). The helper that installs (`devtab update apply`) asks nothing:
  it works from the archive already downloaded and checks its sha256 again. The page, the relay and the menu bar
  program send no request of their own. With `[update] mode = "off"` nothing is asked without the person.
- **Where:** https only, with the system's trusted roots (rustls with `rustls-platform-verifier`), to the hosts of one
  list: the release service's host — the address the build was given (`DEVTAB_UPDATE_SERVICE_URL`; `devtab update
  status` shows it) — and, for the repository the build was given (`DEVTAB_UPDATE_GITHUB_REPO`), `api.github.com`,
  `github.com`, `objects.githubusercontent.com` and `release-assets.githubusercontent.com`. The release service may
  redirect nowhere; GitHub at most twice, each time to a host of the list. A build given neither address asks
  nothing, one given one has that source alone. A debug build may be pointed at a loopback server instead
  (`DEVTAB_UPDATE_BASE`); a release build never reads that variable.
- **What a request carries:** a bare `GET` with `User-Agent: devtab-companion` and `Accept` — no version, system,
  channel, install number, licence, cookie or token. GitHub is asked without a token, and none is ever taken from
  `gh` or the environment. A download's path names the version and the system. The sources see the machine's
  address, the time and the daily rhythm. What is read is bounded: 256 KiB of a manifest or a `.update` file, 1 MiB of
  GitHub's list (its 10 newest releases), an archive's size as its statement says; 10 seconds to connect, 30 for an
  answer.
- **The proxy:** only one the environment kept by `devtab env capture` names (`HTTPS_PROXY` or `ALL_PROXY`, and
  `NO_PROXY`, after `devtab env keep`). The process's own proxy variables and the system's proxy settings are never
  read.
- **Trust:** only the Ed25519 keys compiled into the program (`dtc1`; `crates/devtab-update/keys/`, a working and a
  backup key). Both sources are untrusted mirrors of one signed statement per archive — channel, version, platform,
  format, file name, size and sha256. The service's manifest is never taken as a statement: the statement is rebuilt
  from its fields and must verify; a `.update` file from GitHub must name its archive and that archive's version. A
  source whose newer version does not verify counts as failed, and the other is asked with the same code. A build
  without a key asks nothing. On macOS every unpacked file that can run must also be signed by the running program's own
  Developer ID team, with the hardened runtime, before any of it runs; on Linux and Windows the statement's signature is the only one (the
  Windows programs are not code-signed yet).
- **Before anything is installed:** the statement's platform, format and channel are this installation's; the version
  is above the running one and not below the highest this installation installed itself (`update-state.json`), so
  neither source can take an installation back to an older version, and `devtab update` does not get round it; the
  volume holds three times the archive; the download is held to the statement's size and sha256 as it streams; the
  archive is unpacked into `versions/<version>/` with only folders, regular files and the one link `bin/devtab-git →
  devtab` — an absolute path, `..`, a device, a FIFO, a hard link, any other link or a second entry for one file
  refuses the whole archive, and no set-uid bit is kept; `devtabd --version` and `devtab --version` of the copy say the
  statement's version. Until the signature verifies, the companion does not say that a newer version exists.
- **Installing:** only a release build (`DEVTAB_RELEASE=1`) that runs from the companion's own `bin`, in a folder it
  can write, started by the service manager — and on macOS signed by a team — installs; any other only says what it
  found. The supervisor installs at the quiet moment (no session running a program, no git operation, no confirmation
  waiting, ten minutes without input or writes from the page) or when the person asks; it hands over to the helper and
  leaves. The helper waits for it to end, keeps copies of the small state files, swaps `bin` (two folders exchanged; a
  link where the file system cannot; program by program on Windows), restarts the service, and waits up to 120 seconds
  for the new version to answer with its server running. Otherwise the old `bin` and the kept files go back, the old
  version is started, and the new one is refused from then on (`refused_versions`). A start after a helper that died
  finishes what it left one way or the other.
- **What the page may do** (`update.status`, `update.check`, `update.restart`, in the column of the companion's own
  methods): read the state — the versions, the mode, channel and source and where each comes from, what a ready
  version waits for; no path, address or file name —; ask for a check, the same code as the person's, at most once per
  `limits.minUpdateCheckIntervalMs` (5 minutes) for all pages together; and ask for the restart into the version
  already downloaded, unpacked and checked — naming nothing, once per version (kept in `update-state.json`), refused
  while sessions run programs, git runs or a confirmation waits unless it sends `endBusySessions`, which the extension
  sends only after the person's yes in its own window. Each refusal is `update-unavailable` with its reason. No method
  sets the mode, the channel, the source, an address, a key or a file (a test holds every `update.*` method to it): a
  page that could turn updates off could keep a vulnerable version. Before the supervisor leaves for an update, every
  page hears `companion.restarting`.
- **The journal:** a line for each check, download, refusal, installation, rollback and change of a setting, with
  versions, sources and reasons — never a path, an address or a file name.
- **What this does not prove:** that the version offered is the newest — whoever holds a source can withhold a
  release; the companion says when a source last answered, never "the newest there is". That the machine that built
  and signed a release (the release workflow's runner) was honest. That the signing key has not leaked: until a
  release replaces it with the backup key, whoever holds it can sign a version every installation takes.

## Trusted folders

The person names them in a terminal (`devtab trust`). A project is inside when its canonical root lies in the
folder's canonical path; a symlink inside that leads out does not count; a folder that moved or became a symlink
trusts nothing until it is named again. Refused as too broad: `/`, the home folder and above, `/Users`, `/Volumes`
and volume roots, system folders, `~/Library`, `~/Desktop`, `~/Documents`, `~/Downloads`, the companion's state,
`~/.ssh` and the like. Removing a folder lowers exactly the projects writable only through it. The server is never
told: its trust list stays empty (`devtab doctor` checks it). The named price: a repository cloned into a trusted
folder later is writable as soon as it is added, by the person or by the page.

## The environment

`devtab init` and `devtab env capture` run the person's login shell once (`-ilc`, in the home folder, stdin closed,
10 seconds, its whole process group killed afterwards) and keep only `PATH` (empty and relative entries dropped),
`LANG`, `LC_CTYPE`, `GNUPGHOME` and the names the person kept (`devtab env keep NAME`); everything else is dropped
unread into any file. The shell is the supervisor's own `SHELL` or the account's shell, never one named by a
request. Names that change what git runs (`GIT_*`, `DYLD_*`, `NODE_OPTIONS`, …) are never taken. How the
environment of git is composed from it: "Committing" above.

## How paths are checked

1. The text: relative, no `.`/`..`/empty segments, no `\`, NUL or control characters, at most 4096 bytes and 255 per
   segment.
2. Any segment that folds to `.git` — after Unicode NFC, case folding and removal of ignorable characters: `.GIT`,
   `.Git`, `.git` with a zero-width character inside — is refused, at any depth.
3. The path is resolved (`realpath`) against the canonical project root; a result outside the root (a symlink
   leading out) is refused; the rules of step 2 apply again to the resolved path (a symlink into `.git` is `.git`).
4. Names are compared folded on every volume, case-sensitive or not: `.ENV` is a secret.
5. **History** is served only for a path that is, by `lstat`, a regular file inside the root (or gone, under the
   rules of "Local history" above), and a point is served only if it is in that file's own history: the server
   snapshots the *target* of a symlink, so a symlink to a file outside the project would otherwise expose that file
   through history.
6. Paths the server reports (search results, file lists, events) are made relative; anything outside the root or
   under `.git` is dropped.

## Limits

At most 4 browser connections; 50 reads, 20 completions, 10 writes and 2000 calls of the terminal per second for the whole supervisor; one save of a file per
half second; one search per connection; texts up to 5 MiB; requests up to 8 MiB; folders renamed or deleted up to
2000 files; `symbols.find` gives at most 200 declarations, `symbols.outline` 5000 nodes; answers longer than 900 KiB are cut into chunks (Chrome's limit is 1 MiB); at most 20 open files, 5
openings in any ten seconds (and, counted apart, 5 links) and 8 waiting for a page, each token two minutes; at most
200 scratches of 1 MiB each, names of 100 characters; one
confirmation window at a time; three cancels of links within ten minutes turn links off. See [api.md](api.md).

## The server

`openidea-server` runs inside `devtabd`: it is built from OpenIDEA's source at one commit (the `rev` of its crates in
`Cargo.toml`, recorded with every dependency in `Cargo.lock`) and started by the companion's own code on a thread and
a runtime of its own; the supervisor talks to it only through its protocol, over an in-memory channel, and sends
only the commands of a fixed enum. A server reporting another version, lacking a command, or trusting anything is
not used. The start-up skips what upstream's own program does for a process of its own: it reads no login shell,
extends no `PATH`, trusts no folder named in the environment, applies no project's `devcontainer.json`, and never
ends the process. Its environment is the process's, set once at the start of `devtabd` (before any thread) to an
explicit set — the fixed `PATH`, `HOME`, `TMPDIR`, `LANG`, its state folder, three settings of its own and, by
default, `OPENIDEA_GIT` (below) — so git and the language servers it starts see that set and nothing of launchd's
or the terminal's environment; the supervisor keeps its own environment apart for its own git and the programs it
starts. The server has its own state folder and `umask 077`; the programs it starts get none of the supervisor's
descriptors (everything is close-on-exec, and the supervisor's own children are swept before exec). The server
starts its programs with its own code, where no sweep can be put, so a pipe or socket another thread is making at that
very moment — not yet close-on-exec on macOS — could pass to them. In the restricted mode the server starts only git,
from two places of its git reads (`ide_vcs::cli`), and both take the program from `OPENIDEA_GIT` when it names a
file. So the server's git is a setting (`[server] git`, `devtab server git`, D52), read once when `devtabd` starts:

- **`devtab-git`, the default.** `OPENIDEA_GIT` names `devtab-git` next to `devtabd`, the second name of `devtab` (a
  link the install makes). Started by that name, `devtab` marks every descriptor above 2 close-on-exec — the same
  sweep as for the supervisor's children (`crates/devtab-fds`) — and execs the git the server would have run itself
  (the first `git` on the server's fixed `PATH`, `/usr/bin/git`), with the same arguments, environment and standard
  streams. A descriptor that slipped into it ends there. `OPENIDEA_GIT` is the ninth variable of the server's
  environment, so every program the server starts sees it too. When the setting asks for `devtab-git` and it is
  missing or not executable, the server is not started (`refused`, the reason in `devtab status` and `devtab
  doctor`), never run with git directly.
- **`direct`.** No `OPENIDEA_GIT`: the server runs `/usr/bin/git` itself, and the window above stays — a known limit,
  accepted for this way only: that git runs nothing a repository names (F13), so a descriptor that slipped through
  ends in git and reaches no code of the repository — the same window any desktop editor has on macOS. `devtab
  doctor` warns while it is chosen.

Tested both ways: a pipe held without close-on-exec reaches the server's git directly and not through `devtab-git`
(`crates/devtabd/tests/server_git.rs`), and the server's golden answers are the same byte for byte
(`crates/devtab-server/tests/golden.rs`). Where the server starts programs is read again at every raise of its pinned
commit (`docs/development.md`), with how it finds its git; a server that starts more, or runs code of the repository,
closes it first. Its settings file (in its own state folder) is written by the supervisor before it starts:
EditorConfig off.

The policy does not depend on where the server runs: the page talks only to the supervisor, and what it may do is
the supervisor's table of methods and commands. What one process changes is the failure: a panic of the server's
thread, its loop ending, or a server that stops answering ends `devtabd` (exit code 70, the reason in the journal
and the debug log), and launchd or the relay starts it again — the server's library keeps state for the whole
process, so only a new process has a clean server. A server that fails again and again is started after a growing
pause (1, 2, 4 … 60 seconds). A single command that takes longer than 30 seconds is refused
as before.

## What the companion keeps

`~/Library/Application Support/DevTab.Dev/` (0700): `config.toml` (projects and their classes, trusted folders, the
captured environment and what the person added to it, the permissions to push — a remote's name and a hash of its
address, the local history's term and size for every project and per project, the browser settings, whether Open With is on and its file
types, whether links are on and what they do outside the projects, the scratches' folder when the person chose
one, the update's mode, channel and source when the person set them), `profiles.json` (the browser profiles: ids, names, the install numbers of their pages, the ids of their projects and
scratches, when each was last connected, the one of `devtab profile use`; no path), `integration.json` (what `devtab integrate on`
put into the system: each helper's copy, the folders made for it, whether it was registered; whether three cancels
stopped links), `pause.json` (only while writing is paused: since when, and whether the terminal or the page paused),
`terminal.json` (the terminal's position, since when and who set it; the sessions themselves live only in memory),
`terminal-lost.json` (after how long a session of the page without a view ends, since when and who set it),
`server-failures.json` (only once the server failed: how many times in a row, and when last),
`history-report.json` (the counts of `devtab history report` by project id and day — batches, versions kept, gaps
by cause, large and dropped batches — and when the companion last started and how it ended: no paths, no names, no
contents; never sent anywhere),
`open-files.json` (the open files:
canonical path, volume and inode, mode, when opened), `scratches/` (the page's scratches: their texts, names and
languages, and deleted ones for 30 days; in the folder the person chose instead, when there is one), `browser.json` (install numbers pages named, and the browser
profile folder each was found in; the profile a page opened in after the companion started the browser there),
`firefox.json` (the addresses of the extension's pages in Firefox, at most 16, with the install number of each; whether
Firefox is the browser the person set, and its executable), `server-home/` (the server's local history, which may hold earlier versions of files, secrets
included, and its index of each added project's names, deleted with the project), `snapshots/` (the companion's copies — its own watching's points, before and after each write, baseline, while
away, top-up — never secrets, `known.json`: when the companion last watched a project, the gaps, the paths it saw as
regular files or as symlinks, `tree.json`: each file's path, size, time and content hash as the companion last saw
it, and `watch.json`: when its own watching began and last checked the whole folder), `journal/` (actions: time, method,
project id, outcome; for a change of class: before, after, how it was confirmed; for a trusted folder: its id; for a
write: how many files and the rule that marks a file as running code; for a push: the branch, the remote's name and
how many commits — no paths, no addresses, no names, no contents), `logging.toml` (the debug log's setting, edited by the person; a mistake in it is named and never stops the
companion), `logs/` (the debug log of `devtabd` and the server inside it, files 0600, rotated, the folder within a
budget, 64 MiB by default: never contents; every value cleaned when written — tokens and values of fields named like
secrets `***`, credentials in addresses `***`, a path inside an added project relative to it, any other path
`<path>`, the home folder `~`, characters that could forge a line or hide text escaped; the page never writes to
it; `browser.log` beside it holds the extension's own records only while the person turned them on with `devtab log
browser on` — cleaned the same way, a path in a message always `<path>`, with the companion's time and connection
number, at most 600 records a minute for all pages together, nothing below the disk floor, within its own budget of
8 MiB that never removes the companion's files; never in the journal), `messages/` (the last 20 commit messages of each project, for the
page), `update-state.json` (the update's last check and its source, the version waiting, the highest version
installed, the versions taken back, the version a page asked to restart into — no address, no path), `updates/` (a
version's download, the helper's job and, during an installation, the kept state files), `versions/` (unpacked
versions) and `bin.previous` (the programs before the last update), `run/` (sockets, lock, `git/` with the temporary
index of a commit in progress). Outside it, only when Open
With or links are on: `~/Applications/DevTab.Dev/DevTab.Dev Open.app` and `DevTab.Dev Link.app` and their
registrations with Launch Services.

## Named risks

- Once the person allowed pushes of a project to a remote, a compromised page can commit there (see below) and push
  without anyone at the keyboard — also a secret it read from any project, written into a file first. The person's
  `pre-push` hook still runs; the push is journaled. Outgoing lines are not checked for the values of secret files
  before a push (D53): knowing secrets only by their names, such a check would miss secrets kept in other files and
  stop on templates; secrets in what is committed and pushed are the job of the repository's hooks (`pre-commit`,
  `pre-push` with gitleaks or similar), which the companion runs as a terminal does. In a repository without such
  hooks this risk is accepted.

- A compromised extension page can read every added project, secrets included, and could carry what it read away
  by opening a web address.
- The terminal: a compromised page can switch it to `allow` itself (`terminal.setPosition`) and then do everything
  the person can do in a shell, at any time, while the position is allow; an update of the extension with harmful
  code is code run on every computer with the companion allowing the terminal. At `watch` it reads the output of
  every session and its last 4 MiB, and opens http(s) addresses in the system's browser (below). The companion builds
  no protection beyond the position, the check of the peer and the journal: the position is the permission, and the
  page may set it.
- At `allow`, a compromised page can learn whether any path exists (`terminal.resolvePath` and `terminal.findPath`,
  20 a second together; `terminal.findPath` tells which of the pieces of one text it sent is there, matched in names
  the companion read), open any
  file that is not a secret place or a file that runs by itself read-only, show any folder in the file manager, hand
  any such file — a script with its executable bit, a program — to the system's default program for its type, which
  may run it, and read the bytes of any such file whose first bytes are an image, up to 5 MiB. All of it is less than the shell it has at `allow`; nothing of it is possible at `watch` or `off`.
- At `watch` and `allow`, a compromised page can open any http(s) address in the system's browser (5 in ten seconds
  with the terminal's other openings), which can carry what the page read away — at `watch` the output of every
  session. The page can send what it reads anywhere itself; a click on a link opens it in other terminals too.
- A compromised page can add every repository inside a trusted folder, writable, without asking (it can guess
  names; `locations.list` shows the folders), and then write files there.
- A compromised page can change, in a writable project, files that run code — a hook, `.envrc`, a `lint-staged`
  command in `package.json` — and then call `git.commit` itself: the hooks run as the person, without anyone at the
  keyboard (also with "Run Git hooks" unticked: `prepare-commit-msg` and `post-commit` run), and `git.undoCommit` can
  take the commit back. The write is marked, journaled and kept as a copy before it; the commit is journaled with
  whether hooks were skipped. Neither is refused (the person's decisions: writable projects may edit such files, a
  commit needs no confirmation). The proposal to ask before such a commit is not built.
- A commit runs the person's hooks, filters and signing program with the person's rights; a project copied from
  someone else (an archive, a shared folder) brings its own `.git/config` — only a commit runs what it names, as a
  commit in a terminal would.
- Between the supervisor's last check of a file and the server's write (milliseconds), a change on disk is
  overwritten; a folder that turns into a symlink in that moment sends the write out of the project — caught by the
  check after the write, not prevented.
- A sandbox that the system cannot recognise, and that lets unix sockets through, can reach the companion; inside the
  project it runs in, it can make that project writable without a confirmation — and `devtab open` can give the page
  any file it can name; where the system cannot tell whether a peer is sandboxed, it never reaches the terminal (a
  sandbox the system answers for as no sandbox is not told apart from the person's own programs).
- A compromised page can write an open file that runs by itself (`~/.zshrc`, a launch agent) while it is open in mode
  `edit`: marked, journaled and copied first, not refused (with `[files] executes = "read"` such files are read-only).
  Between the last look and the rename (milliseconds), a change of the open file on disk is overwritten.
- A compromised page can read, change and delete every scratch on disk (they are the page's own); a deletion is
  kept in `scratches/.deleted/` for 30 days, but a page that makes and deletes 200 more scratches pushes it out
  sooner (at the write rate, in under a minute). Scratches are not copied before a write.
- The browser the supervisor starts is its child process: on macOS a permission the browser asks for afterwards may be
  attributed to the supervisor (not checked). Anyone who can run `devtab open` — the person's own programs outside a
  recognised sandbox — can make the browser start on the extension's page; nothing else is in the command line (in
  Firefox the page's address is the one the page named, in its exact form: "Starting the browser").
- Any program of the person outside a recognised sandbox can start the helper (`open -a "DevTab.Dev Open" <file>`,
  or `devtab-open --file -- <file>`) and so open a file it can already read on the page, editable unless the place
  forbids it — what `devtab open` already allows. A sandboxed agent that can make Launch Services start the helper
  bypasses the socket's sandbox check (the helper itself is not sandboxed); it still cannot read the page.
- Until signed builds exist, `open.sock` recognises the helper by its executable's path: a program that can replace
  the file at one of those paths (the person's own programs can) is the helper.
- With links on, any web page can make the browser ask "Open DevTab.Dev?"; a person who allows it (or ticks "always
  allow" for a site) lets that page show, on the DevTab.Dev page, any file of an added project or any file already
  open — not write it, not a secret, not a file that runs by itself — and start the browser on the extension's page
  up to 5 times in ten seconds, with at most 8 openings waiting. Whether such a file exists can be guessed from whether
  the page comes up. With `outside = "confirm"` (once a window exists) a page can also ask the person, one window at a
  time, until three cancels turn links off.
- A link that arrives through the helper of links runs the helper unsandboxed, like Open With; a program that can
  run `open 'devtab://…'` could as well run `devtab-open --file`, which is stronger.
- What the browser shows for a link, what happens when two applications claim `devtab`, and whether macOS asks before
  a program changes the default for a scheme are not checked (the owner's probe Н3).
- How Finder shows an `LSUIElement` bundle in Open With, whether its registration survives a restart and a rebuild of
  the Launch Services database, and whether the browser's window comes forward after the helper yields its activation
  are not checked (the owner's probes Н1, Н2).
- The install number is found by comparing the bytes of the extension's settings files, whose format is the browser's
  own (LevelDB); a number compressed or split by the browser is not found, and the person then chooses the profile.
- The server parses every file of an added repository with the person's rights; a vulnerability in it is reachable
  by a hostile repository. Inside `devtabd`, such a vulnerability runs in the supervisor's process: memory that only
  the supervisor held (its sockets, its configuration) is within its reach, which a separate server process did not
  have.
- The update: whoever holds the signing key — or controls the workflow that holds it — can make every installation in
  the mode `auto` install a program of their choice at its next quiet moment, without anyone at the keyboard. The
  sources cannot: a statement must verify, and an older version is never installed. On Linux and Windows nothing but
  the statement's signature and the program's version is checked (no code signature of the programs).
- If the helper dies after the swap and the new version cannot start, nothing takes it back: the person puts
  `bin.previous` back by hand ([guide](guide/updates.md#known-limits)).
- Tests in this repository show gaps of the pinned server (it reads outside a project if asked, it snapshots
  symlink targets); the companion closes them with its own checks.
