# devtab-dev-server

The companion of [DevTab.Dev](https://devtab.dev): a program on the developer's Mac that lets the extension's
**Projects** page look at local git repositories — the file tree, files, search, status, diffs and local history.

**Status:** reading, with classes and trusted folders. This version never writes to a project and never runs
anything from one. Projects are read-only ("view") or writable ("mine"); writing files, committing and pushing in
writable projects come in later versions, each behind its own review.

## What it is

Three programs, all installed for one user:

- **`devtabd`, the supervisor.** The only process that decides what is allowed. It keeps the list of projects you
  added with their classes, the folders you trust and the environment captured from your login shell, runs the
  pinned `openidea-server` as its child — always in its restricted mode, trusting nothing — and answers the browser
  through a small API of its own, never by passing commands or paths through.
- **`devtab-host`, the relay.** Chrome starts it for the extension (Native Messaging). It checks the extension's
  origin and forwards frames to the supervisor; it has no policy of its own. If the supervisor is not running, it
  asks launchd to start it — it never starts it itself.
- **`devtab`, the command line.** One-time setup (`devtab init`), adding projects read-only or writable
  (`devtab add [--write]`, `devtab read-only`, `devtab remove`), trusted folders (`devtab trust`, `devtab untrust`),
  the environment for git hooks (`devtab env capture|show`), status, diagnosis.

Everything the companion keeps is in `~/Library/Application Support/DevTab.Dev/`: its configuration, the server's
state (local history), its journal and logs, and the two sockets (`run/browser.sock`, `run/admin.sock`, mode 0600 in
a 0700 folder). It opens no network port and makes no network request.

## What the browser can and cannot do

- It sees only the projects that were added, by id; paths are relative to the project.
- It reads files — secrets such as `.env` included, marked read-only — the tree (`.git` is never shown or read),
  search, git status, diffs and local history.
- It can **ask** to add a project or make one writable: inside a folder you trusted (`devtab trust ~/work`) that is
  done at once; anywhere else only the companion's own window could allow it, and this version has none — the page
  shows the command to run in your terminal instead. It can make a project read-only or remove it at once.
- It can read the list of trusted folders, never change it. It cannot write, commit, push, run hooks, or reach the
  server's commands.
- Every path is resolved and checked on the canonical file system path, with names compared after Unicode
  normalisation and case folding: no `..`, no symlink out of the project, no `.git` in any spelling.
- Only the relay may use the browser socket; sandboxed processes are refused on both sockets.

The details: [docs/security.md](docs/security.md); the API: [docs/api.md](docs/api.md).

## Install (development)

Platform: **macOS** (Apple silicon), Chrome or another Chromium browser.

```sh
packaging/install-dev.sh --server <path to openidea-server 0.1.44>
devtab init --extension-id <the development extension's id, from chrome://extensions>
cd ~/code/your-project && devtab add            # read-only; `devtab add --write` for writable
devtab trust ~/work --name Work                 # optional: projects added in ~/work are writable
```

`devtab init` registers the launchd agent and the browser host, captures the environment for git hooks from your
login shell and offers to trust a folder; `devtab help init` says exactly what it writes.
Remove everything with `packaging/uninstall-dev.sh` (add `--purge` to remove the state too). The guide:
[docs/guide/](docs/guide/README.md); every command: [docs/commands.md](docs/commands.md).

## Build and test

Rust (the version in `rust-toolchain.toml`) and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny).

```sh
script/check                                        # what CI runs
DEVTAB_TEST_SERVER=<openidea-server> script/check   # also the tests against the pinned server
```

More in [docs/development.md](docs/development.md).

## Based on openidea-server

The companion runs `openidea-server`, the server of [OpenIDEA](https://github.com/l0ng-ai/openidea), as a separate,
pinned binary (`pins/openidea-server.toml`: version 0.1.44 and its SHA-256); its code is not linked. It is licensed
under the [Apache License 2.0](https://github.com/l0ng-ai/openidea/blob/main/LICENSE). Its licence and notice are
in [licenses/openidea-server/](licenses/openidea-server/), go with every package that includes the server, and are
printed by `devtab about --licence`.

## Without the companion

The extension works without it: the New Tab page, the developer tools and comparing code need nothing installed on
the machine. Only the Projects page needs the companion.

## Licence

The source is available under the [Fair Core License, Version 1.0, ALv2 Future License](LICENSE.md)
(`FCL-1.0-ALv2`), the same licence as the extension. It is not an open source licence. In short, and the licence
itself is what counts:

- You may read, build, use and change the code for any purpose except a competing one: you may not offer it, or a
  product made from it, to others as a commercial product or service that replaces this one or does substantially
  the same.
- You may not remove, change or get around a licence key check that protects paid features.
- Each version becomes available under the Apache License, Version 2.0 two years after it is published.

`devtab about` names this licence and `devtab about --licence` prints it. The name DevTab.Dev is not licensed. `openidea-server` is not part of this source and keeps its own licence
([above](#based-on-openidea-server)).
