# Security of the companion

The companion lets a browser page read local repositories. The page is treated as the least trusted part: it may
be compromised, so everything it asks for is checked by the supervisor `devtabd`, and everything it may do is
written down here. This version **writes nothing to a project**: it reads, and it keeps which projects are
read-only ("view") or writable ("mine") for the versions that will write.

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

- **Projects:** only those that were added. The page can **ask** to add a folder or make a project writable; it
  decides nothing alone (below, "Classes and confirmations").
- **Reading:** the tree (`ignored` files marked, `.git` never shown), files, search (ignored files left out by
  default), git status, diffs, hunks, git identity (name, email, whether commits are signed — nothing else from the
  git configuration), local history.
- **Secrets** (`.env`, `.env.*`, keys, `.npmrc`, `.netrc`, credentials, …) are readable and marked; nothing writes
  them. A compromised page can read them — that is the price of showing them, accepted on purpose.
- **Nothing is written and nothing is run.** The server runs in restricted mode: no language servers, no project
  settings, no hooks; its git runs with options that turn off fsmonitor, hooks, external diff and text conversion.

## Classes and confirmations

A project is **view** (read-only) or **mine** (writable; later versions write only to these). Who decides:

| Request | From the terminal (`devtab`) | From the page |
|---|---|---|
| Add read-only | at once | inside a trusted folder: at once; elsewhere: the companion's window |
| Make writable | in the project's folder: at once; inside a writable trusted folder: at once; elsewhere: the person types the folder's name on the terminal, no terminal — refused | inside a writable trusted folder: at once; elsewhere: the companion's window |
| Trust a folder, make one writable | the folder you are in: at once; another: typed name on the terminal | never — no method exists |
| Make read-only, remove, untrust | at once | read-only and remove: at once |
| Capture the environment (runs the login shell) | at once | the companion's window |

- **The window is the supervisor's.** This version has none yet: every request that would need it answers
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
`LANG`, `LC_CTYPE` and `GNUPGHOME`; everything else is dropped unread into any file. The shell is the supervisor's
own `SHELL` or the account's shell, never one named by a request. Names that change what git runs (`GIT_*`,
`DYLD_*`, `NODE_OPTIONS`, …) are never taken.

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

`~/Library/Application Support/DevTab.Dev/` (0700): `config.toml` (projects and their classes, trusted folders, the
captured environment), `server-home/` (the server's local history, which may hold earlier versions of files, secrets
included), `journal/` (actions: time, method, project id, outcome; for a change of class: before, after, how it was
confirmed; for a trusted folder: its id — no paths, no names, no contents), `logs/` (debug log without paths or
contents; the server's own log may hold paths), `run/` (sockets, lock).

## Named risks

- A compromised extension page can read every added project, secrets included, and could carry what it read away
  by opening a web address.
- A compromised page can add every repository inside a trusted folder, writable, without asking (it can guess
  names; `locations.list` shows the folders). Writes come only in later versions.
- A sandbox that the system cannot recognise, and that lets unix sockets through, can reach the companion; inside the
  project it runs in, it can make that project writable without a confirmation.
- The server parses every file of an added repository with the person's rights; a vulnerability in it is reachable
  by a hostile repository.
- Tests in this repository show gaps of the pinned server (it reads outside a project if asked, it snapshots
  symlink targets); the companion closes them with its own checks.
