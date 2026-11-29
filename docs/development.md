# Development

## Layout

| Crate | What |
|---|---|
| `crates/devtab-companion-api` | the browser API's types, framing, chunking, the contract and `docs/api.md` generator (`--bin schema`) |
| `crates/devtab-server-client` | the client of `openidea-server`: JSON-RPC over stdio, the command enum, handshake, pin, starting it |
| `crates/devtabd` | the supervisor: policy, sockets, the API's handlers, the server's process, its own git (`src/git/`), the environment of git (`src/env/`), journal |
| `crates/devtab-host` | the Native Messaging relay |
| `crates/devtab-cli` | `devtab` (help texts in `src/help/`) |
| `crates/devtab-open` | the helper of "Open With" and of links: its command line (`--file -- <path>`, `--url -- <link>`), the request on `open.sock`, and on macOS the application's event loop (`src/cocoa.rs`, AppKit through `objc2`, the helper's one module with `unsafe`) |
| `crates/devtab-probe` | a development tool, not in a release: talks to the companion through the relay exactly as the page does, runs scenarios (built-in ones and `scenarios/*.toml`) and writes reports ([probe.md](probe.md)); `devtab-probe-fake-relay` is a stand-in relay for its own tests |
| `xtask` | `gen-docs`: commands reference, man pages, completions, API reference, contract schemas; `assemble-apps`: the helper's two bundles |

### What depends on the system

The companion is built for macOS today and meant for Linux and Windows later. Everything that depends on the system
sits behind one boundary, with one implementation per system:

- `crates/devtabd/src/sys/` — the supervisor's calls into the system: `mod.rs` names the interface (peer
  credentials, sandbox detection, a process's folder and terminal, the login shell, volumes and free space, reading
  without following a symlink, the system folders that never hold a project, the Trash, where the Chromium browsers
  keep their data folders and executables, starting a browser, telling the person); `macos.rs` implements it and is
  the only place with `unsafe`. Debug builds look for browser executables only in the folders `DEVTAB_APPLICATIONS`
  names (separated by `:`) when it is set — the tests and development passes set it to a temporary folder, so they
  never find or start the machine's own browser. The registration of "Open With" and of links goes through
  `sys::Registrar` (Launch Services in `macos.rs`); a debug build never uses it: it registers nothing unless
  `DEVTAB_REGISTRAR` names a stand-in program (`<program> register|unregister|known <bundle>`; for `known` exit 0
  yes, 1 no; `<program> handlers devtab` prints the bundle identifiers claiming the scheme, one a line), and the tests
  use a scripted one on fake roots (`crate::integration::IntegrationSystem`). The confirmation window of links has no
  implementation yet; a debug build takes a stand-in program from `DEVTAB_CONFIRMER` (`<program> <title>`, the lines
  on its standard input; exit 0 "Open", 1 "Cancel", 2 "not answered"), the tests a scripted confirmer.
- `packaging/app/open/` and `packaging/app/link/` — the helper's two application bundles (`Info.plist.in`: document
  types; the URL scheme `devtab`); `cargo run -p xtask -- assemble-apps [--release]` builds
  `target/<profile>/helpers.noindex/DevTab.Dev Open.app` and `DevTab.Dev Link.app` from a built `devtab-open`, next
  to `devtabd`, where `devtab integrate on open-with|url` looks for them. Assembling registers nothing; the folder's
  `.noindex` keeps Spotlight from finding the bundles there and the system from listing them in Open With or sending
  them links by itself; delete assembled bundles you no longer need. The tests' stand-in bundles declare no document
  types and no URL types for the same reason.
- `crates/devtab-companion-api/src/platform/` — paths and names shared by the three programs: the state folder, the
  launchd agent's folder and `launchctl`, the browsers' profile folders and their Native Messaging hosts folder.
- `pins/openidea-server.toml` — one entry per `<os>-<arch>` (`[targets.macos-aarch64]`); a system without an entry
  runs no server.

A new system is a new file in each of the two folders and an entry in the pin; nothing else should name a system.

Generated, never edited by hand: `docs/commands.md`, `docs/api.md`, `man/`, `completions/`,
`contract/companion-api-v1/` (`cargo run -p xtask -- gen-docs`; the vectors come from `script/golden`).

## Checks

```sh
script/check
```

rustfmt, clippy (pedantic, `-D warnings`), every test, the generated files, `cargo deny`. CI runs the same on macOS.

## The pinned server

Tests that need `openidea-server` 0.1.44 run when `DEVTAB_TEST_SERVER` names the binary (or `.state/test-server`
holds its path), and print `SKIPPED` otherwise. Its SHA-256 must match `pins/openidea-server.toml`. They are: the
golden answers (`crates/devtab-server-client/tests/golden.rs`, the writes of files in `tests/golden/0.1.44-writes/`),
the EditorConfig probe (`crates/devtab-server-client/tests/editorconfig.rs`), F13 on a hostile repository
(`crates/devtabd/tests/git_hostile.rs`), the contract vectors
(`crates/devtabd/tests/contract.rs`), writing files byte for byte (`crates/devtabd/tests/files_write.rs`), the history
(`crates/devtabd/tests/history.rs`) and the end-to-end path through the relay (`crates/devtabd/tests/e2e_browser.rs`).

`script/golden` takes the golden answers and the vectors again; run it when the pin is raised and review the diff.
Raising the pin: a new archive and both hashes in `pins/`, `script/golden`, the contract tests, and a read of what the
new server allows in restricted mode.

## Tests

- `crates/devtabd/tests/policy.rs` — one test per refusal, on a fake server that records every command it gets
  (a refused request must not reach it).
  Its module `classes`: class × method × channel (`terminal-cwd`, `terminal-other`, `browser`), outside and inside
  trusted folders; one `not-found` for every refusal of `project.requestAdd`; nested roots and worktrees.
  Its module `writes`: each rule of the write policy against each write method (both ends of a rename), the copies
  before each write, sessions, conflicts, the race before the write and the check after it, disk and budget, rates,
  the Trash seam on scripted Trashes, the project's settings layer (S8).
  Its module `history`: restore through the write policy and S6 (symlinks, gone files seen or not seen as regular
  files), the copy "Before restore" and undoing a restore, the baseline, the reconciliation after a stop and its gap,
  the top-up beyond 400 paths and the server's other limits, secrets and patterns left out, the budget, purging
  (asked, confirmed, declined, `--yes`, a removed project; only the project's folders removed), exclude and include,
  each point's `content` against what `history.content` and `history.restore` answer (every source of points) and a
  gone file with only `Deleted while away` and commits in `history.project.deleted`.
  Its module `pause`: one row per write method of `PAUSED_WRITES` (`paused`, nothing reaching the server, the disk or
  the copies), reads while paused, making a project read-only and removing it while paused, the page pausing but
  never resuming, `devtab status`/`doctor` and the journal, the pause kept across a restart of the supervisor.
  The history's background work runs when a test says so (`Supervisor::run_history_jobs`); `devtabd` runs it on a
  thread of its own.
- `crates/devtabd/tests/history.rs` — with the pinned server: probe К3 again with the companion stopped in between
  (nothing is lost), a CRLF file restored from an "External change", 700 new files at once all with a point, a purge
  that empties the project's history folders while the server opens the project again, each point's `content`
  against `history.content` and `history.restore` (a commit that deleted a file included).
- `crates/devtabd/tests/files_write.rs` — saving with the pinned server: CRLF, a byte order mark and `windows-1252`
  kept byte for byte, `not-encodable`, `conflict`, `.editorconfig` ignored, create, folders, rename.
- `crates/devtabd/tests/locations.rs` — every rule of the trusted folders' guard, symlinks, names, removing a folder.
- `crates/devtabd/tests/confirm.rs` — confirmations on `ScriptedConfirmer`: answers, limits, cancel, what is shown.
- `crates/devtabd/tests/env.rs` — capturing the environment with a stand-in login shell; `devtab env keep` and
  `path-add` and their refusals.
- `crates/devtabd/tests/git_write.rs` — commit, rollback, undo with the companion's own git on the fixture: what a
  hook sees (environment, descriptors, the temporary index), whole files and hunks with the person's index kept,
  CRLF, no final newline, shifted hunks, hooks that pass, fail, miss a tool or hang, `runHooks: false`, identity,
  signing with a stand-in signing program, locks, stale selections, a repository whose configuration names programs.
  git there never reads the machine's configuration: `Harness::git_isolated` gives the companion's git the test's
  home folder and no system file; `common::plain_git` does the same for the test's own git.
- `crates/devtabd/tests/git_push.rs` — the push, only ever to a bare repository in the test's folder (`file://`):
  the upstream and `--set-upstream`, the rules that choose a remote, several remotes, a detached HEAD, a stale page,
  not a fast-forward, a server hook, a failing `pre-push`, a push that wants to ask (a stand-in `ssh` through
  `core.sshCommand`, no network: what it sees — no askpass, no input, no terminal), credentials redacted in the
  stream, the errors and the journal, the first push and its permission (scripted window, `devtab push-allow`, a new
  address, forgotten on read-only, untrust, remove, `devtab push-forget`), the bounded list of `git.outgoing`, the
  rate, cancel, the time limit. The refusals before any git runs are the module `push` of `tests/policy.rs`.
- `crates/devtabd/tests/git_hostile.rs` — the pinned server's reads of a view project with a hostile repository
  configuration run nothing (F13).
- `crates/devtabd/tests/children.rs` — the server's process sees only descriptors 0–2.
- `crates/devtab-cli/tests/help.rs` — every command and flag has help and examples; `--help` snapshots
  (`DEVTAB_UPDATE_SNAPSHOTS=1` writes them).
- `crates/devtab-cli/tests/cli.rs` — `devtab` against a temporary `HOME`, a stand-in `launchctl` and a stand-in
  login shell.
- `crates/devtabd/tests/open_with.rs` — `open.sock` on a socket pair (the one request and each refusal, the mode by
  place, `via` and the journal, the page told, the browser started), and `devtab integrate on|off|status` of both
  entries on fake roots with a scripted registrar (what is copied, which call is made, `off` undoes exactly `on`, in
  either order).
- `crates/devtabd/tests/links.rs` — links on `open.sock`: one test per row of the table of attacks a link can try
  (a project's file without a window, a secret `not-found` like no file, a file that runs by itself refused, symlinks,
  outside the projects refused or asked in a scripted window and opened read-only, big and binary files, the flow
  limits, one window at a time, three cancels), hostile links, the journal.
- `crates/devtabd/tests/e2e_open.rs` — the built `devtab-open --file --` and `--url --` against a running `devtabd`
  in a temporary `HOME`: a page through the relay claims and saves; with no page, the scripted fake browser is
  started; a sandboxed helper and another program on the socket are refused; a supervisor that is not running is
  started through a stand-in `launchctl`; a link to a project's file opens, the rest is refused. Needs the
  workspace's binaries (`cargo test --workspace`), no server.
- `crates/devtab-open/tests/helper.rs` — the helper's arguments and links (hostile ones refused before anything is
  sent), its sentence when the companion cannot be started, and both bundles' `Info.plist` read with `plutil`
  (document types, rank `Alternate`; only the scheme `devtab`; `LSUIElement`). The Apple-event mode is never started
  by a test: it runs only inside a bundle, started by Launch Services.

- `crates/devtab-probe/tests/isolated.rs` — the tool against a real `devtabd` in a temporary home: `hello` and
  `call`, and with the pinned server the automatic scenarios (`state`, `refusals`, `read-write`, `commit`,
  `history`, `open-file`, `link`, `limits`, `push-local`, `read-docs`): each passes but for the checks listed there as known
  findings about the companion; the report holds no file content, no whole token, no home path.
  `crates/devtab-probe/tests/fake.rs` — against `devtab-probe-fake-relay`: a method missing from `welcome` skips a
  scenario, scenarios that ask run with answers from a file, the report's two files.

Throwaway folders go to `.state/test-tmp/` (ignored by git) and are removed by the tests. git in the tests runs only
in repositories made there, never with the machine's configuration, identity, hooks, helpers or keys. No test uses
the real Trash: `file.delete` is tested on scripted Trashes (`Supervisor::set_trash`). No test runs the real login
shell: every `devtabd` a test starts gets `SHELL` pointing to a stand-in script, and a supervisor built inside a test
runs no shell unless given one.

## Running it by hand

```sh
cargo build
HOME=$PWD/.state/try/home target/debug/devtabd --foreground     # a temporary HOME
HOME=$PWD/.state/try/home target/debug/devtab status
```

With a temporary `HOME`, put `[server] binary = "<path>"` into its `Library/Application Support/DevTab.Dev/config.toml`
and the allowed origin into `host.toml` (`devtab install-host --dev --extension-id <id> --browser-dir <folder>`
writes it). Start `devtabd` with `SHELL` set to a stand-in script if you try `devtab env capture` or `devtab init`
there, so that your own shell's startup files are not run.
