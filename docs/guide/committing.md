# Committing, rolling back, undoing a commit

In a writable ("mine") project the Projects page can commit what you checked, roll files back to the last commit,
and undo the last commit. The companion does it with **your own git**, the way your terminal would; the server it
runs for reading stays restricted and commits nothing. In a read-only ("view") project none of this is possible
(`not-mine`), and the companion runs no git of its own there at all.

There is no confirmation before a commit: the commit panel shows the branch, the author, what is checked and which
hooks will run, and **Undo commit** takes a commit back as long as it was not pushed. Pushing: [Pushing](push.md).

## What is committed

Exactly what you checked, counted from the last commit (HEAD):

- **whole files** — a changed file, a new file (it is added and committed in one step), a deleted file (it is
  removed);
- **chosen hunks** of a changed text file — the rest of the file stays uncommitted on disk.

Hunks can be chosen in UTF-8 text files only. A binary file, a file in another encoding, a file in conflict, a
renamed file, a submodule, a new file (not in the last commit yet), or a file whose lines end with a lone carriage
return is committed whole; the page shows why (`git.hunks` gives the reason).

The companion gathers what you checked in an index of its own, in its state folder
(`~/Library/Application Support/DevTab.Dev/run/git/`, readable only by you), and commits from there. **Your own
index — what you staged in a terminal — is not used and not changed**, except for the files the commit itself
took:

- a committed file whose index entry held the last commit's version, or exactly what was committed, now matches the
  new commit;
- a committed file for which you had staged **another** version in a terminal keeps that staged version; the page
  says so ("in the index from the terminal another version stayed");
- every other file you staged stays staged.

The commit message goes through git's `--cleanup=whitespace` (trailing spaces and empty lines at the start and the
end are removed). The page keeps your last 20 messages for this project (`git.messages`); the companion stores them
in its state folder (`messages/`), never in its journal.

## What the hooks see

The repository's hooks run as they do when you commit in a terminal: `pre-commit`, `prepare-commit-msg`,
`commit-msg`, `post-commit`, in the folder `core.hooksPath` names (or `.git/hooks`). So do the clean filters,
`core.fsmonitor` and the signing program of your git configuration while the files are added and the commit is made.

- The hooks see the companion's index in `GIT_INDEX_FILE`: exactly what is being committed. Tools such as
  lint-staged check what will go in.
- Their environment holds only: the `PATH`, `LANG`, `LC_CTYPE` and `GNUPGHOME` captured from your login shell, the
  names you kept (`devtab env keep`), the folders you added (`devtab env path-add`), `HOME`, `USER`, `LOGNAME`,
  `SHELL`, `TMPDIR`, `SSH_AUTH_SOCK`, `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=:`, `GIT_PAGER=cat`,
  `SSH_ASKPASS_REQUIRE=never` — and what git itself adds. Nothing else of the companion's or your shell's
  environment reaches them; `LC_ALL` is not set. See [The environment for git hooks](environment.md).
- Their input is empty: a hook that asks a question gets no answer. They get no open file of the companion's
  (only standard input, output and error).
- They run in the project's folder.
- Their output is shown on the page as it comes.

**"Run Git hooks"** is shown when the project has a `pre-commit` or `commit-msg` hook, and is ticked again for
every commit. Unticked, the commit is made with `--no-verify`: **`pre-commit` and `commit-msg` are skipped,
`prepare-commit-msg` and `post-commit` still run** — that is how git works. The companion's journal records every
commit made with hooks skipped.

`devtab doctor --commit .` (in the project's folder) shows the environment the hooks get, which hooks there are, and
runs the `pre-commit` hook the way a commit would — really: whatever the hook does, it does — and, if it cannot find a
program, says which and how to add its folder.

## Time limit and Cancel

A commit may take five minutes with its hooks (`commitTimeoutMs` under `[limits]` in `config.toml` changes that).
When the time is up, or you press Cancel, git and everything it started — the hooks and what they started — are
stopped (first asked to stop, then, five seconds later, ended). Nothing is committed, and no lock file of that commit
is left behind.

## Every error you can meet

| What you see | When | What to do |
|---|---|---|
| `not-mine` — "the project is read-only (view); this needs a writable one" | any commit, rollback or undo in a read-only project | `devtab add --write` in the project's folder makes it writable |
| `nothing-selected` — "nothing is checked" / "what is checked holds no change against HEAD" | nothing checked, or the checked files equal the last commit | check what you want to commit |
| `stale-selection` — "the repository or a file changed since the page showed it; nothing was done" | a checked file changed on disk after the page showed it, or the last commit changed (`paths` is empty then) | let the page read the status again, look, and commit again |
| `hunks-unsupported` — "hunks cannot be chosen in this file; commit it whole" | hunks chosen in a file that can only be committed whole (binary, another encoding, renamed, in conflict, submodule, lone carriage returns, a new file in part) | commit the file whole, or commit the hunks in a terminal |
| `identity-missing` — "git has no user name or email for this repository" | your git has no `user.name` / `user.email`; checked before any hook runs | in a terminal: `git config --global user.name "Your Name"` and `git config --global user.email you@example.com` |
| `hook-failed` — "the pre-commit hook stopped the commit; nothing was committed" | a hook exited with an error: a linter found something, a secret scanner refused | read the hook's output on the page, fix what it says, commit again; or untick "Run Git hooks" if you mean to skip `pre-commit` and `commit-msg` |
| `hook-tool-missing` — "the pre-commit hook could not find `npx`" | a hook calls a program that is not on the companion's `PATH` | `command -v npx` in your terminal shows its folder; `devtab env path-add --project . <folder>` adds it for this project, or `devtab env capture` takes your shell's `PATH` again; `devtab doctor --commit .` checks |
| `hook-timeout` — "the commit ran out of time" | the commit with its hooks took longer than the limit | find what hangs with `devtab doctor --commit .` or a commit in a terminal; a hook that waits for input never gets any |
| `cancelled` — "the commit was cancelled; nothing was committed" | you pressed Cancel | — |
| `signing-failed` — "signing the commit failed; nothing was committed" | your git signs commits (`commit.gpgSign`) and the signing program failed: no agent, a locked key, no `pinentry` window | commit once in a terminal to see what the signing program needs; the companion uses the same `SSH_AUTH_SOCK` and `GNUPGHOME` |
| `index-locked` — "another git process holds a lock in this repository" | a lock file of another git (`.git/index.lock`, a branch's lock) is there | wait for that git to finish; if none runs, remove the lock file in a terminal |
| `operation-in-progress` — "a merge is in progress in this repository" | a merge, rebase, cherry-pick or revert is not finished | finish it in a terminal |
| `rate-limited` — "another commit, rollback or undo is running in this project" | one git operation at a time per project | wait for it to finish |
| `undo-unavailable` (`moved`, `pushed`, `merge`, `root`, `detached`) | see "Undo commit" | the message says what to do instead |
| `trash-unavailable` | a rollback with "Delete local copies of added files" | delete the new files in Finder (this version cannot use the Trash) |
| `secret-file`, `protected-path` | a rollback of a secret, of anything under `.git`, of a symlink, a submodule, or of a file whose restoring would run a filter of the repository (`git-filter`) | roll such files back in a terminal |
| `internal` — "git could not …; try the same in a terminal" | git failed in a way the companion does not recognise | do the same in a terminal to see git's own message; `devtab doctor` |

## Undo commit

**Undo commit** takes back the last commit of the current branch — whoever made it — when:

- it is still the commit the page shows (otherwise `moved`),
- no remote branch contains it, that is, it was not pushed (otherwise `pushed`: undoing it would need a force push,
  which this version does not do; the message gives the command for a terminal),
- it is not a merge (`merge`) and not the repository's first commit (`root`), and HEAD is on a branch (`detached`).

The page knows this before you ask: the companion makes the same check whenever the page reads the project's changes,
so Undo commit is offered only when it would work.

Its changes become uncommitted again — on disk they stay as they are — and its message comes back into the message
field. What you staged in a terminal for other files stays staged.

## Rollback

**Rollback** brings checked files back to the last commit, whole ("all changes since the last commit are
discarded"):

- a changed text file gets the last commit's text, written like a save from the page — its encoding and line ends
  kept — after a copy of what was there ("Before rollback");
- a deleted file, a binary file, or a file changed only in its line ends is brought back by your git;
- the file's index entry goes back to the last commit;
- a new file leaves the index and **stays on disk**, unless you tick "Delete local copies of added files": then it
  would go to the Trash — this version cannot use the Trash, so such a rollback is refused (`trash-unavailable`)
  before anything changes.

Every path goes through the same write policy as a save: secrets, anything under `.git`, symlinks are refused. The
copies kept before a rollback are in the companion's state folder, as for every write ([Writing files](writes.md)).

## What the companion's git never runs

Outside adding files, the commit itself and `devtab doctor --commit`, every git the companion runs — reading HEAD,
the undo, the rollback, moving your index entries after a commit — runs with options that keep a repository's
configuration from running anything: no fsmonitor, no hooks, the repository's filters and config-defined hooks
emptied, every signature verifier pointed at a program that does not exist, no external diff. A folder you got as an
archive or a copy carries someone else's `.git/config`; only a commit you make runs what it names, as it would in
your terminal.

## What is not checked yet

Signing under the background agent (GPG with its `pinentry` window, an SSH agent, 1Password's signing program) and
real hook managers (husky with lint-staged under nvm or mise, pre-commit, gitleaks) have not been tried on a real
machine setup yet; the tests use simple hooks and a stand-in signing program.
