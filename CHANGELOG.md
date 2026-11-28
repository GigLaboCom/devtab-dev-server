# Changes

## Unreleased

- The read-only companion: the supervisor `devtabd`, the Native Messaging relay `devtab-host`, the command line
  `devtab` (`init`, `add`, `remove`, `list`, `status`, `doctor`, `journal`, `install-host`, `start`, `stop`, `about`,
  `completions`), API version 1 with the read methods, pinned `openidea-server` 0.1.44.
- Classes: a project is read-only ("view") or writable ("mine"). New commands: `devtab add --write`,
  `devtab read-only`, `devtab trust [--name] [--read-only | --writable] [--list]`, `devtab untrust`,
  `devtab env capture`, `devtab env show`, `devtab resume-requests`.
- Changed: `devtab add` takes any folder, not only the current one; making a project writable for a folder other than
  the current one asks you to type the folder's name on the terminal and is refused without a terminal.
- Changed: `devtab init` also captures the environment for git hooks from the login shell, offers to trust a folder
  and to add the current repository; `devtab init --yes` asks nothing.
- Changed: `devtab list` shows the class's origin (`terminal`, `dialog`, `location`, `person`) and the trusted folder.
- Changed: `devtab about` names the companion's licence (`FCL-1.0-ALv2`); `--licence` prints it with the server's.
- API (additive, announced in `welcome.methods`): `locations.list`, `project.requestAdd`, `project.requestMine`,
  `project.setView`, `project.remove`, `env.requestCapture`; `project.state.locationName`; `via: person`; event
  `projects.changed`; `project.changed.via`; `confirmation-unavailable.data` (`reason`, `command`). This version has
  no confirmation window: requests that need one answer `confirmation-unavailable` with the command to run instead.
- Changed: `git.status.diskHash` is now the same hash as `file.read.hash` and `git.hunks.diskHash` (SHA-256 of the
  text as `file.read` returns it), not a hash of the file's bytes.
- Writing files in writable projects. New API methods (additive, announced in `welcome.methods`): `file.save`
  (compared with `baseHash` on the decoded text; `conflict` when the file changed, also when it changes just before
  the write), `file.create`, `folder.create`, `file.rename`. A save keeps the file's encoding, byte order mark and line
  ends; a character the encoding cannot hold is refused (new error `not-encodable`). New files are UTF-8, no byte order
  mark, LF.
- The write policy (`crates/devtabd/src/policy/write.rs`): `.git` at any depth, symlinks (and a check after every
  write), secrets and names ending with a space or a dot are refused; files that run code (`policy/protected.toml`,
  the folder of `core.hooksPath`) are written and marked — the answer's `protected` names the rule, the journal
  records it.
- A copy before every write, in `snapshots/<project id>/` (compressed, by SHA-256, 0700/0600): one per editing session
  of a file (the companion's session: ten minutes without a write), and one whenever the file changed outside. A hard
  budget of 2 GiB and a floor of 2 GiB free space refuse writes with `disk-low`.
- `file.delete` and the deletion policy (`delete = "trash"`): to the Trash or nothing. This version has no Trash: the
  method answers `trash-unavailable` and is not announced. The server's `fs_delete` is not in the command enum.
- New limits: `writesPerSecond` (10), `minSaveIntervalMs` (500), `editSessionMs` (10 minutes), `maxFolderFiles` (2000),
  `snapshotBudgetBytes` and `diskFloorBytes` (2 GiB each). Error codes now sent: `secret-file`, `conflict`, `exists`,
  `too-many-files`, `trash-unavailable`, `disk-low` (`data` adds `usedBytes`, `budgetBytes`), `not-encodable`;
  `protected-path` has the rules `symlink` and `read-only-file` besides `git-dir`.
- Changed: the companion writes the server's settings file before every start, with EditorConfig off — the pinned
  server otherwise applies `.editorconfig` files from the project and every folder above it to the line ends of a save.
- Changed: a project whose `.openidea/settings.toml` changes the server's local history, exclusions, content roots,
  EditorConfig, line ends or encodings of new files (or that has `.openidea/workspace.json`) is not opened or reopened
  until the keys are removed; the reason is in `companion.state.problems` and `devtab doctor`.
- Fixed: `file.read.lineEnding` is counted in the file's bytes; it said the majority (never `mixed`) and could follow
  an `.editorconfig`.
- Changed: `devtab doctor` shows the server's settings, the deletion policy, the space the copies take and the free
  space.
- Changed: what depends on the operating system is behind one boundary (`crates/devtabd/src/sys/`,
  `crates/devtab-companion-api/src/platform/`), and the server pin is a table by system and architecture.
- Committing in writable projects, with the person's own git (the server stays restricted). New API methods
  (additive, announced in `welcome.methods`): `git.commit` (the checked files and hunks, counted from HEAD, in a
  temporary index of the companion's own; the person's index keeps what was staged in a terminal — `indexKept`;
  `runHooks: false` is `--no-verify`; the output of git and the hooks is streamed; cancellable; a time limit),
  `git.rollback` (whole files back to HEAD through the write policy, with a copy first), `git.undoCommit` (the last
  commit of the branch when not pushed), `git.messages` (the last 20 commit messages of a project).
- Error codes now sent: `stale-selection`, `hunks-unsupported` (`data.path` added), `nothing-selected`,
  `identity-missing`, `hook-failed`, `hook-tool-missing`, `hook-timeout`, `index-locked`, `signing-failed`,
  `undo-unavailable` (reason `detached` added); new `operation-in-progress`; `protected-path` has the rules
  `git-filter` and `submodule`. `confirmation-required` stays reserved.
- `git.status.files[].diskBytesHash`: SHA-256 of the bytes of a file without a text hash (binary, above the text
  limit), so that a commit or rollback can tell it changed. `git.hunks.reason` adds `submodule` and `line-ends`.
- The environment of git and its hooks is composed from exactly the captured variables, what the person added and
  the supervisor's own (`HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `SSH_AUTH_SOCK`, `GIT_TERMINAL_PROMPT=0`,
  `GIT_EDITOR=:`, `GIT_PAGER=cat`, `SSH_ASKPASS_REQUIRE=never`). New commands: `devtab env path-add [--project]
  [--inside-project] [--remove]`, `devtab env keep [--project] [--remove] NAME[=VALUE]` (forbidden names refused),
  `devtab doctor --commit <PATH|ID>` (runs the project's `pre-commit` hook as a commit would and names a missing
  program). `devtab env show` shows what was added.
- Every git the companion runs outside `add`, the commit itself and `git hook run` is guarded: fsmonitor, hooks,
  filters, config-defined hooks, signature verifiers and the external diff of a repository never run.
- New limits: `commitTimeoutMs` (5 minutes), `maxHookOutputBytes` (64 KiB), `maxHookStreamBytes` (1 MiB),
  `maxGitPaths` (5000). New folders in the state: `messages/`, `run/git/`.
- Changed: `project.state.hooks` looks in the folder `core.hooksPath` names in the repository's config.
- Changed: the confirmation for making a project writable says that the page can commit there and that a commit runs
  the repository's hooks.
