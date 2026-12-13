# What the companion reads, and what it never does

In a read-only ("view") project the companion writes nothing. In a writable ("mine") project the page may also save,
create and rename files — see [Writing files](writes.md); everything below holds for both.

## Reads

For each project you added, read-only or writable, the page can read:

- the file tree — files ignored by git are shown and marked; `.git` is never shown;
- files up to 5 MiB, in their encoding (CRLF, a byte order mark and `windows-1252` are recognised); binary files
  are not shown;
- **secret files** — `.env`, `.env.*`, keys (`*.pem`, `*.key`, `id_rsa*`, …), `.npmrc`, `.netrc`, credentials,
  and names you added; not templates such as `.env.example` — marked as secrets and shown read-only
  ([Secret files](secrets.md));
- quick file search and text search (ignored files are left out unless the page asks for them; ignored folders are
  never searched);
- git status, diffs against HEAD, the index or a commit, and the hunks of a file;
- the git history: the log, a commit and its files, two revisions compared, blame and the history of a block of
  lines ([The git history](git-history.md));
- git's user name and email and whether commits are signed;
- the local history: what the server keeps of files changed while the companion runs, the companion's own copies,
  and the commits that changed a file ([Local history](history.md)).

Files a project's hooks or tools run (hook folders, `package.json`, `.envrc`, tool settings) are marked, so that the
page can show it.

## Never

- writes to a read-only project, or writes a secret, anything under `.git`, or through a symlink in any project;
- deletes a file other than through the Trash (and on macOS and Linux this version has no Trash, so it deletes
  nothing);
- runs anything from a read-only project: no hooks, no language servers, no build tools, no project settings, no git
  of its own (besides the server it runs only your login shell, when you capture the environment — in your home
  folder). In a writable project, a commit runs the repository's hooks, as your terminal would ([Committing](committing.md));
  reading never runs anything, in any project;
- reads `.git` or follows a symlink out of the project — not even through the local history (it reads only
  `.git/HEAD`, the hooks' names and the keys of `.git/config` that name programs, to show you in a confirmation);
- opens a network port or contacts any server — except your remote, through your git, when the page pushes or
  checks for new commits ([Pushing](push.md), [Checking for new commits and pulling](fetch-pull.md)), and, in a
  release build, the release service or GitHub, once a day, to ask for a newer version of itself — a request that
  carries nothing of your projects or this computer ([Updates](updates.md));
- writes paths or file contents into its journal.

## The server's git

The companion's server reads some of what the page asks with git (`/usr/bin/git`): a file's log, the git history
(the log, the files of a commit, revisions compared, blame), and the status, a file at a commit or the changed lines
when its own reading of the repository is not enough. That git runs nothing a
repository names. By default the server runs it through `devtab-git`, a second name of `devtab` next to `devtabd`,
which closes every file and socket of the companion's process except the standard streams and then runs git with the
same arguments. `devtab server git --use direct` lets the server run git itself: then a pipe or socket the companion
is making at that very moment may reach git, because macOS keeps a new one out of other programs only a moment after
it is made.

The setting is `[server] git` in `config.toml` (`devtab-git` or `direct`). The companion reads it when it starts, so
a change takes effect after `devtab stop` and `devtab start`; the command says so. If `devtab-git` is missing while
the setting asks for it, the server is not started — the companion does not fall back to git without it: `devtab
status` says why, and `devtab doctor` says how to repair it (install again) or switch. `devtab status --verbose` and
`devtab doctor` show which way the running companion uses.

## Where it keeps things

`~/Library/Application Support/DevTab.Dev/`: the projects list with their classes, the trusted folders, the
environment captured from your login shell (only `PATH`, `LANG`, `LC_CTYPE`, `GNUPGHOME` and names you kept), the
last 20 commit messages of each project, the server's local history (shown for the versions from before the
companion watched a project itself; five working days and 512 MiB a project by default, `devtab history keep` — it may contain earlier versions of files, secrets included), its own
copies of files (`snapshots/`, the same term and size, up to 2 GiB in all, never secrets), the
action journal, logs and sockets. `devtab history purge` deletes a project's history ([Local history](history.md)).
