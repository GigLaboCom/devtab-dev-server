# Security of the companion

The companion lets a browser page read local repositories. The page is treated as the least trusted part: it may
be compromised, so everything it asks for is checked by the supervisor `devtabd`, and everything it may do is
written down here. This version **only reads**.

## Who may talk to the companion

| Who | How | What is checked |
|---|---|---|
| The extension's page | Chrome starts `devtab-host` for `connectNative`; the relay connects to `run/browser.sock` | Chrome allows only the extension ids in the host manifest; the relay checks the origin again; the supervisor accepts on `browser.sock` only its own relay (the `devtab-host` next to `devtabd`), only from the same user, never from a sandboxed process |
| `devtab` in a terminal | `run/admin.sock` | same user; not sandboxed |
| Anything else | — | there is no TCP port; the sockets are 0600 in a 0700 folder |

**Sandboxed processes.** A coding agent run inside a sandbox may be allowed to reach unix sockets (several common
sandbox profiles allow them). The companion asks the system, for each connection, whether the peer is sandboxed
(by its audit token) and refuses it. macOS offers this only through a private function; if it is missing,
`devtab doctor` says that sandboxed processes cannot be told apart, and connections are allowed.

**The relay check in development builds** compares the connecting process's executable with the relay's path. A
process that is not sandboxed can run the relay itself — that gives it nothing it could not read anyway. In signed
builds the check becomes a code-signature requirement.

## What the page can do

- **Projects:** only those added by a person with `devtab add`, run inside the project's folder. The page cannot add
  one.
- **Reading:** the tree (`ignored` files marked, `.git` never shown), files, search (ignored files left out by
  default), git status, diffs, hunks, git identity (name, email, whether commits are signed — nothing else from the
  git configuration), local history.
- **Secrets** (`.env`, `.env.*`, keys, `.npmrc`, `.netrc`, credentials, …) are readable and marked; nothing writes
  them. A compromised page can read them — that is the price of showing them, accepted on purpose.
- **Nothing is written and nothing is run.** The server runs in restricted mode: no language servers, no project
  settings, no hooks; its git runs with options that turn off fsmonitor, hooks, external diff and text conversion.

## How paths are checked

1. The text: relative, no `.`/`..`/empty segments, no `\`, NUL or control characters, at most 4096 bytes and 255 per
   segment.
2. Any segment that folds to `.git` — after Unicode NFC, case folding and removal of ignorable characters: `.GIT`,
   `.Git`, `.git` with a zero-width character inside — is refused, at any depth.
3. The path is resolved (`realpath`) against the canonical project root; a result outside the root (a symlink
   leading out) is refused; the rules of step 2 apply again to the resolved path (a symlink into `.git` is `.git`).
4. Names are compared folded on every volume, case-sensitive or not: `.ENV` is a secret.
5. **History** is served only for a path that is, by `lstat`, a regular file inside the root, and a point is served
   only if it is in that file's own history: the server snapshots the *target* of a symlink, so a symlink to a file
   outside the project would otherwise expose that file through history.
6. Paths the server reports (search results, file lists, events) are made relative; anything outside the root or
   under `.git` is dropped.

## Limits

At most 4 browser connections; 50 reads per second for the whole supervisor; one search per connection; texts up to
5 MiB; requests up to 8 MiB; answers longer than 900 KiB are cut into chunks (Chrome's limit is 1 MiB). See
[api.md](api.md).

## The server

`openidea-server` is an external binary pinned by version and SHA-256 (`pins/openidea-server.toml`); a binary with
another hash is not run, and a server reporting another version, lacking a command, or trusting anything is not
used. It runs with an explicit environment (nothing inherited, no login shell), its own state folder, `umask 077`,
and sees only file descriptors 0–2 of the supervisor. It is sent only the commands of a fixed enum.

## What the companion keeps

`~/Library/Application Support/DevTab.Dev/` (0700): `config.toml` (projects), `server-home/` (the server's local
history, which may hold earlier versions of files, secrets included), `journal/` (actions: time, method, project
id, outcome — no paths, no contents), `logs/` (debug log without paths or contents; the server's own log may hold
paths), `run/` (sockets, lock).

## Named risks

- A compromised extension page can read every added project, secrets included, and could carry what it read away
  by opening a web address.
- A sandbox that the system cannot recognise, and that lets unix sockets through, can reach the companion.
- The server parses every file of an added repository with the person's rights; a vulnerability in it is reachable
  by a hostile repository.
- Tests in this repository show gaps of the pinned server (it reads outside a project if asked, it snapshots
  symlink targets); the companion closes them with its own checks.
