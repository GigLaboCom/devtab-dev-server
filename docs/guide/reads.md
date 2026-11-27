# What the companion reads, and what it never does

## Reads

For each project you added, the page can read:

- the file tree — files ignored by git are shown and marked; `.git` is never shown;
- files up to 5 MiB, in their encoding (CRLF, a byte order mark and `windows-1252` are recognised); binary files
  are not shown;
- **secret files** — `.env`, `.env.*`, keys (`*.pem`, `*.key`, `id_rsa*`, …), `.npmrc`, `.netrc`, credentials —
  marked as secrets and shown read-only;
- quick file search and text search (ignored files are left out unless the page asks for them; ignored folders are
  never searched);
- git status, diffs against HEAD, the index or a commit, and the hunks of a file;
- git's user name and email and whether commits are signed;
- the local history the server keeps of files changed while the companion runs, and the commits that changed a file.

Files a project's hooks or tools run (hook folders, `package.json`, `.envrc`, tool settings) are marked, so that the
page can show it.

## Never

- writes, creates, renames or deletes a file;
- runs anything from a project: no hooks, no language servers, no build tools, no project settings;
- reads `.git` or follows a symlink out of the project — not even through the local history;
- opens a network port or contacts any server;
- writes paths or file contents into its journal.

## Where it keeps things

`~/Library/Application Support/DevTab.Dev/`: the projects list, the server's local history (five working days,
up to 512 MB a project — it may contain earlier versions of files, secrets included), the action journal, logs and
sockets. A command that deletes a project's history comes in a later version.
