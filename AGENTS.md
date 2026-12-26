# AGENTS.md

Shared rules for coding agents working in this repository. Keep project rules here; `CLAUDE.md` imports this file.
`README.md` says what the repository is; `docs/overview.md` what the companion is made of and what it allows.

## Repositories

The project's code name is `devtab-dev` (domain `devtab.dev`); it is four repositories named after it, and a clone
of this one has only this one:

- **`devtab-dev-extension`** — the Chrome extension: the New Tab page, the developer tools, comparing code.
- **`devtab-dev-web`** — the product site at `devtab.dev`.
- **`devtab-dev-docs`** — the developer documents: decisions, the plan, research and the experiments. Private.
- **This repository — `devtab-dev-server`** — the companion: the supervisor `devtabd`, the Native Messaging relay
  `devtab-host`, the command line `devtab`, the helper of "Open With" and of links `devtab-open` and the menu bar
  program `devtab-menubar` (its icon in the macOS menu bar, the Linux tray, the Windows notification area) (Rust). It reads local projects for the extension's Projects page.

This repository is public: nothing private is ever committed here (see "Commits"). Nothing is copied here from the
developer documents — not the experiments, not their recorded output; what code needs from them is written anew for
this repository. A `spikes` folder or link is refused by `.gitignore` and the pre-commit hook.

## The companion's rules

- **The policy is data; every refusal has a test.** What the browser may call is the table in
  `crates/devtabd/src/policy/allowlist.rs` (method → who may call it → the only server commands it may send). A new
  method is a row, its schema in `contract/`, and a test of each refusal in `crates/devtabd/tests/policy.rs`.
- **The server is inside `devtabd`** (`crates/devtab-server`: OpenIDEA's crates at the `rev` of `Cargo.toml`, started
  by the companion's own code, spoken to only through its protocol). `devtabd` makes its environment the server's
  once, first thing in `main` (`devtab_server_client::setup::ServerEnv`), and reads its own from `env::inherited`; a
  server that fails ends `devtabd` (`server::EXIT_SERVER_FAILED`). Tests that need the server run it in a process of
  their own (`devtab-server-stdio`), one per test: its library keeps state for the whole process.
- **The server never trusts.** `openidea-server` always runs in its restricted mode; `project_trust_set` and every
  command that grants trust or runs code are not in the command enum, nor any write but the five file writes the
  write policy guards (`fs_create_file`, `fs_create_dir`, `fs_rename`, `doc_edit`, `doc_save`; never `fs_delete`)
  and `doc_set_line_ending`, sent only for a document just created or found empty (the line ends of new files,
  `crates/devtabd/src/line_ends.rs`) (`crates/devtab-server-client/src/commands.rs`), so they cannot be sent. The supervisor checks at start that the
  server's trust list is empty.
- **The companion's own git** (`crates/devtabd/src/git/`) commits, rolls back, undoes, pushes, fetches and
  fast-forwards, and switches, makes, renames and deletes local branches (`git/branch.rs`), in "mine" projects only. Only `add` into the temporary index, the commit itself, `git hook run` and
  the push use the person's whole configuration; a fetch is guarded with the person's credentials only
  (`Git::fetch_run`, no hook), and goes only where a push is allowed; every other run goes through `Git::guarded`
  (nothing a repository's configuration names runs). Its environment is
  `env::compose` and nothing else; a test's git never reads the machine's configuration (`Harness::git_isolated`,
  `common::plain_git`).
- **The companion's own history** (`crates/devtabd/src/snapshots/`, behind the seam `HistorySource`) reads project
  files only through `snapshots::read_for_copy` (`O_NOFOLLOW` through `sys`, every folder on the way checked), never
  copies a secret, `.git`, an ignored or binary file, and is bounded by the hard budget of the store (a copy is
  skipped, never an older one dropped). A history point is served or restored only under S6 (`api/history.rs`). A
  purge removes only the project's folder in `snapshots/`, the server's history folder whose `project-root` names
  the project and the server's index folder of the project (`server_index`, also removed with the project). Its background work runs on its own thread; tests run it with `Supervisor::run_history_jobs`.
- **The companion watches every added project itself** (`crates/devtab-watch`, derived from the server's, and
  `crates/devtabd/src/snapshots/watch.rs`): a path is filtered before its file is opened, nothing is followed through
  a symlink, no event is dropped — a full queue and events the system lost end in a check of the whole project against
  `tree.json` — and what the page itself wrote is told to the watching by the place that wrote it, never guessed by
  time.
- **The terminal is the companion's own** (`crates/devtabd/src/terminal/`): sessions run on `portable-pty` in
  `devtabd` (or in `devtab run`, mirrored); the page never names a program, a variable or an absolute path; what a
  call may do is the position (`terminal.json`, set by the person or the page) and a peer the system said is not
  sandboxed; the companion knows no edition — what an edition offers is the extension's; no `term_*` server command,
  ever. A session of the page with no view is kept and ends after the time in `terminal-lost.json` (the person or the
  page sets it), on the wall clock and the awake clock both (`Clock::awake_ms`; tests move them with `ManualClock`).
- **No pass-through.** The browser never names a server command, a server window or an absolute path; the
  supervisor builds every command from its own types after the policy checked the arguments.
- **Golden answers only on neutral paths** (`<ROOT>`, `<HOME>`), taken again by `script/golden` on the fixture
  (`tests/fixtures/make-repo.sh`), never copied from elsewhere.
- **What depends on the operating system sits behind one boundary.** System calls: `crates/devtabd/src/sys/`
  (`mod.rs` names the interface, `macos.rs` implements it; the registration of "Open With" and of links too, behind
  `sys::Registrar`); the helper's application bundles: `packaging/app/open/`, `packaging/app/link/` and `crates/devtab-open/src/cocoa.rs`; the menu bar program's: `packaging/app/menubar/`, `crates/devtab-menubar/src/cocoa.rs`, `crates/devtab-menubar/src/win32.rs` and the GPUI side's `crates/devtab-menubar/src/app/system/` (one file per system); paths, the launchd agent and the browsers' host
  manifests: `crates/devtab-companion-api/src/platform/`; the sweep of descriptors: `crates/devtab-fds/src/`; the
  person's terminal under `devtab run` (raw mode, its size, the program's end with its signal):
  `crates/devtab-cli/src/tty/` (`unix.rs` through `rustix`, `windows.rs` through the console's API); what an update's
  installation needs of the system (the exchange of two folders, links, the helper started apart, `codesign`):
  `crates/devtab-update/src/install/sys/` (`unix.rs` through `rustix`, no `unsafe`). Nothing outside them names a system's paths or calls. Linux and Windows come later
  as new implementation files (D41).
- **Versions of one major number understand each other, both ways** (0.x counts as one major;
  `docs/development.md`, "Compatibility"). A new version reads everything a former one wrote and loses nothing. A former
  one reads what a newer one wrote: what it does not know it leaves out, names in the log and in `devtab doctor`, and
  **writes back as it was**, so that after going back and updating again everything is in place; one unknown word never
  refuses a whole file. `script/compatibility` proves it with the released programs themselves, in CI and before every
  release; without it nothing is released. What this asks of a change:
  - *State files.* A struct of a state file has no `deny_unknown_fields`; it keeps what it does not know with the pieces
    of `crates/devtab-companion-api/src/later.rs` (`other`, `Word`, `Listed`, `write_keeping`), `config.toml` with
    `crates/devtabd/src/config/later.rs`. A file's `version` number is not raised; a key's name, type, words, bounds and
    meaning stay; a key may be added, never removed or used for something else.
  - *A new restriction closes in a former version.* It goes into the entry of what it restricts: a project's
    `[[projects]]`, a trusted folder's `[[locations]]`, `[secrets]`, `[files]`. An entry with a word this version does
    not know is not opened (a project), not trusted (a folder), or read at its strictest. Anywhere else an unknown word
    is only left out, so a restriction never goes there. A fact that restricts nothing gets a section or a file of its
    own by the project's id: a word in a project's entry closes that project in a former version.
  - *Versions 0.2.0 and 0.3.0 refuse a whole file for one unknown word* (no project is there, and the next change
    writes the file anew without them), and are with people. While `compatibility/releases.toml` has them, the
    companion writes nothing by itself that they do not know: a limit at its default is not written, and a test holds
    `config.toml` to the names in their record. Nothing is added to `host.toml` (no page would connect), `terminal.json`
    or `pause.json`.
  - *A new key of `config.toml`* goes into `compatibility/config/next.toml`; a test fails until it does.
  - *The page's API* only grows: a method, an event, a field of an answer, an error code. What a page sends that an older
    companion does not take, and a new word an older page may meet, has its line in `compatibility/additions.txt`.
    `hello` is read whatever is new in it; the parameters of a method stay strict.
- **An update can be taken back.** The small files the supervisor and the menu bar program rewrite at their start
  (`FILES` of `crates/devtab-update/src/install/state_before.rs`) are kept before an update's swap and put back on a
  rollback; a new such file goes into that list. The large stores — the history's copies, the scratches, the journal, the
  logs, the server's folders, `update-state.json` — and `profiles.json` are not in it: the previous version reads them as
  the new one left them.
- **Which browser profile holds what is only in `profiles.json`** (`crates/devtabd/src/profiles.rs`), never a field of
  `config.toml` or of a scratch's record. One check before every handler (`api::profiles::refused`, the methods of
  `allowlist::of_a_profile`) answers what another profile holds as what does not exist; a new method that names a project,
  a scratch or a session by another field goes through it too, and a new event about one is sent only to the pages that see
  it. A page takes a scratch missing from `scratch.list` for deleted: when a list cannot be known, answer an error, never a
  shorter list. It is a convenience, not a boundary: never lean a permission on it.
- **`unsafe` lives in the supervisor's system files `crates/devtabd/src/sys/macos.rs`, `sys/linux.rs` and
  `sys/windows.rs` (with its modules `sys/windows/registry.rs` and `sys/windows/recycle.rs`; on Windows also the
  supervisor's own console, its stderr and the sign-in a stop names), in the helper's Cocoa module
  `crates/devtab-open/src/cocoa.rs` and its Windows module `crates/devtab-open/src/windows.rs`, in the menu bar
  program's `crates/devtab-menubar/src/cocoa.rs` (macOS) and `crates/devtab-menubar/src/win32.rs` (Windows), in
  the console of `devtab run` on Windows `crates/devtab-cli/src/tty/windows.rs` (its unix side has none: `rustix`) and in
  the sweep of descriptors `crates/devtab-fds/src/{macos,linux,windows}.rs` only** (the sweep is shared by
  `devtabd`'s children and `devtab-git`, so it has one place); every other crate and module forbids it.
- **The menu bar program is no more than `devtab`.** It reaches the supervisor only through `admin.sock`, with
  requests `devtab` has too (`menu-bar` is read-only and not journaled), answers no confirmation, and shows no
  project's name and no path but the scratches' folder in its settings window (`scratch-dir`, as `devtab scratch
  dir`). A new item of its menu is a command of `devtab` first (Open File is `devtab open`, New Scratch… is
  `devtab scratch new --language`, its list `devtab scratch languages`, Add Project… is `devtab add`). One request
  `devtab` does not have, and it grants nothing more: `folder-window`, a connection it keeps, on which the supervisor
  asks for the system's window to choose a folder when a page wants a project added (`project.chooseFolder`,
  `crates/devtabd/src/folder_window.rs`); the folder in its answer is added as `devtab add` adds one, only while a page
  waits for it. Its
  own settings (the shortcuts, the recent languages of New Scratch…) are its file `menubar.toml`, which the supervisor never reads. It has two
  implementations behind a Cargo feature: `gpui` (the default, `src/app/`) and `appkit`, the first one, kept as the
  alternative (`cocoa::run`); a change to the shared menu or requests keeps both building
  (`cargo clippy -p devtab-menubar --no-default-features --features appkit --all-targets`).
- **Scratches are the companion's own folder** (`crates/devtabd/src/scratches.rs`, `scratches/` in the state
  folder, or the folder the person chose, `[scratches] dir`): the page names a scratch only by the id the companion
  gave (`s_` and 10 base32 characters); every path is built from that id and the extension table of
  `devtab_companion_api::scratch`; nothing there follows a symlink, a write is a new temporary file renamed over the
  scratch, a delete moves it to `.deleted/`. No server command. Only the person changes the folder (`devtab scratch
  dir`, the menu bar's settings window), never the page; a chosen folder passes `scratches::check_dir`, whose every
  refusal has a test. Every change is told to the pages as `scratch.changed` (`crates/devtabd/src/scratch_events.rs`):
  by the supervisor after each change it makes, and by a thread watching the folder with the system's file events
  (`notify`, never a poll), whose event only makes it list the folder again — no path from an event is read.
- **The git history reads through the server only** (`crates/devtabd/src/api/git_history.rs`, D71): a revision from
  the page is `HEAD` or a commit's id (`Rev`), never a name or an option — branches and tags reach the page as their
  commits (`git.refs`); a path read from a revision is joined to the root as text, what is read from disk passes the
  rules of history; a path the server answers is the project's or is counted, never named; the graph keeps only the
  structure in memory (`crates/devtabd/src/graph/`), at most `maxGraphSnapshots` snapshots. What the restricted
  server cannot see for `git.refs` (upstreams, how far branches are from them, the recent branches of HEAD's reflog)
  is read with gitoxide from the repository's own files, as `project.state` reads it (`upstream.rs`): nothing runs.
- **Help is part of a command.** Every command and flag has help with examples, what it changes, how to undo it;
  `docs/commands.md`, `docs/api.md`, `man/` and `completions/` are generated (`cargo run -p xtask -- gen-docs`) and
  checked by `script/check`.
- An extension id is not a secret; an extension's signing key is, and lives outside every repository. Documents of
  the project's private planning are not linked from here.

## Checks

`script/check` runs what CI runs: rustfmt, clippy (pedantic, warnings as errors), the tests, the generated files,
`cargo deny`; the tests that need the server always run. Heavy runs (the first build, the full tests) one at a time
on a shared machine.

**Lint and format are always fixed, whoever wrote them.** When rustfmt or clippy (or Prettier on the files it covers)
reports a problem in any file — the change's own or one an earlier commit left — fix it in the same work with the tool
(`cargo fmt`, `cargo clippy --fix`, by hand only what the tool cannot), in a commit of its own that names it. A lint
or format failure is never left standing or reported as someone else's.

**No test depends on the machine's speed.** A test checks what happened (the result, the count, the order), never
that it happened in time: no sleep to let something happen, no time limit as the check, no "fast enough". Time goes
through the supervisor's clock: a `ManualClock` in a supervisor built by a test, the test clock in a file
(`DEVTAB_TEST_CLOCK`, debug builds only) for the real programs; the test moves it. A wait for what must come polls
with a guard only against a hang (`PATIENCE`, 120 s), never a shorter one. Raising a limit to make a slow machine
pass is not a fix. `docs/development.md` ("Tests") says how.

## Dependencies

Only from public registries: crates.io for Rust, the public npm registry (`registry.npmjs.org`) for JavaScript. Never
read or change the global `~/.npmrc` or another registry configuration, and run every install from the project
directory. Exact versions, at least two weeks old. The one exception is the server: OpenIDEA's repository and its
fork of `sqlx`, git sources pinned by commit (`rev`, allowed in `deny.toml`); the server's own dependencies take the
versions of its `Cargo.lock` at that commit (`docs/development.md`). GPUI (`gpui`, `gpui_platform`) and gpui-kit
(`gpui-component`) are taken at their latest, however new: a raise moves them together to the gpui-kit release that
pins that `gpui`. No git hooks manager (husky, lint-staged).

## No Agent Attribution

Commits, pull requests, tags and release notes carry no AI or agent attribution of any kind: no `Co-Authored-By:`
trailer for a model or an agent, no "Generated with …" line. Code and documents of this repository do not mention AI
tools.

## Commits

The hooks are plain git hooks in `.githooks/`, the same as the extension's, no hooks manager:

- **Once per clone:** `scripts/install-hooks.sh` sets `core.hooksPath`, creates
  `<git common dir>/info/privacy-patterns` (one extended regular expression per line, matched without case; never
  committed) and tells whether gitleaks is there. Then set the clone's own identity: `git config user.name …`,
  `git config user.email …`, and `git config commit.gpgsign false`. Never commit under the global identity, never
  use `--author`, never enable signing with another key.
- **pre-commit** refuses local-only files (`spikes`, `.env`, `CLAUDE.local.md`, `.claude/settings*.json`), added
  lines with an absolute home path, the global git address or a private pattern, an author with the global address,
  and secrets (gitleaks with `.gitleaks.toml`; without gitleaks the commit is refused). **commit-msg** refuses agent
  attribution and private patterns. **pre-push** repeats the secret and private-data scan on every commit that leaves
  the machine.
- **Never committed here:** build output (`target/`, `node_modules`, `dist`, `.state/`, logs), `.env`, personal agent
  settings, and private data: a person's name or address, an employer, a machine's name, a path into a home
  directory, the names of the owner's other products, the owner's own words.
- **Messages** are in English. The subject is `area: Sentence` — the area is a folder or part (`repository`,
  `readme`, `agents`, `scripts`, …), the sentence starts with a capital letter and has no full stop. The body, when
  there is one, says why.
- **Language:** code, comments, `AGENTS.md`, `README.md` and commit messages are in English.
