# devtab-probe

A development tool, not part of a release (`publish = false`, not in `packaging/`). It talks to the companion
**exactly as the extension's page does**: it starts the relay `devtab-host` as Chrome starts it (the extension's
origin as the argument; on Windows also `--parent-window=<n>`), sends the page's frames (`hello`, `call`, `cancel`)
and prints what the page would get, chunks joined. It knows nothing beyond the contract: what it can do, the page can
do. On top of that it runs **scenarios** — the owner's probes as commands with a report — so a probe that needed
"open Chrome, click, look, tell" is one command, and one that needs eyes is a list of prepared steps with yes / no
questions.

```sh
cargo build --workspace
target/debug/devtab-probe list                  # the scenarios
target/debug/devtab-probe run --all             # every scenario, report in .state/probe/
target/debug/devtab-probe run commit Д4 tag:git # by id, by the owner's probe, by tag
target/debug/devtab-probe hello                 # welcome and companion.state
target/debug/devtab-probe call locations.list   # one call, every frame of the answer
target/debug/devtab-probe shell                 # a console: "method {json}" per line
```

## Two modes

- **Isolated (the default).** The tool makes a temporary folder (`.state/probe/run-…` of the repository; projects
  under system folders such as the temporary folder are refused by the companion), a home folder inside it with a
  host manifest for its test extension written by `devtab install-host --dev`, starts its own `devtabd` there and
  makes throwaway projects inside. Stand-ins replace `launchctl` (the real launchd is never asked anything), the
  login shell, the companion's confirmation window (it cancels every question) and the applications folder (empty:
  no browser is found or started); the companion's git sees an identity of the tool's, an ssh agent socket of the
  run's and a GPG home of the run's. Links are on with `outside = "confirm"`, written into the configuration as
  `devtab integrate on url --outside confirm` would leave them — registering the scheme is what an isolated run never
  does. Everything is removed afterwards (`--keep` keeps it, to read the journal). The server is inside that
  `devtabd`; it runs git through `devtab-git` next to it, the link to `devtab` the install makes (the tool makes it in
  the programs' folder when missing), or directly with `--server-git direct` (`[server] git`).
- **`--installed`: the companion installed on this machine.** The relay and the extension are those of the
  installed host manifest (`host.toml`; `--relay`, `--origin` to choose). For the owner, on their machine or in a
  virtual machine with a clean user. The tool configures nothing: no `devtab trust`, `devtab integrate` or
  autostart; what a scenario needs a person to do it prints as the exact command, waits for it, and lists the undo at
  the end of the report. It works only in a throwaway folder it creates and names (`~/devtab-probe-<time>`, or under
  `--work-dir`), never in other projects even when `projects.list` shows them, and asks before each scenario that
  changes something (`--yes` for repeated runs). Signing scenarios use throwaway keys only; the person's own keys and
  configuration are never changed.

## Scenarios

`devtab-probe list` prints them with what each needs. A scenario whose method is missing from `welcome` is skipped
with one sentence ("this companion does not offer file.delete yet") and starts working by itself once a companion offers
it.

| Scenario | Probe | How | What it checks |
|---|---|---|---|
| `state` | — | automatic | handshake, `companion.state`, `locations.list`, `projects.list`; a version not shared; hello twice; a first frame that is not hello |
| `contract-params` | — | automatic | for every method offered, params made from the contract's schemas: an unknown field, each required field missing or of the wrong type, refused paths — each refused, never `internal`, never carried out (only what does not hold is recorded) |
| `refusals` | — | automatic | another extension's origin at the relay; folders outside the trusted ones; `..`, absolute paths, symlinks out and into `.git`; unknown project, method, field; a trusted folder adding at once |
| `read-write` | — | automatic | read, save, conflicts, above the text limit, binary, windows-1252, a read-only file, secrets, create, folders, rename |
| `commit` | — | automatic | status, hunks, messages, a commit of a hunk and a new file, stale selection, nothing selected, a refusing hook, `runHooks: false`, undo, rollback, git without an identity |
| `commit-hooks` | Д4 | automatic | real hooks per tool found: gitleaks, pre-commit, Node under nvm / mise / `PATH` (real husky + lint-staged with `--network`); `hook-tool-missing` word for word, then `devtab env path-add` |
| `commit-signed` | Д3 | automatic | `commit.gpgSign` with ssh (a key file, an agent, an agent without the key, no agent) and GPG; throwaway keys |
| `history` | — | automatic | the companion's copies, the server's, commits; content; restore and undo; a file that is gone; a gap while the project was removed |
| `open-file` | O1–O5 | automatic | `devtab open` → `open.requested` → claim → read → save → history → restore → forget; a token twice; secret, not UTF-8, `--read-only`, a file that runs, binary; a project's file |
| `link` | O5 | automatic | `devtab-open --url` to a project's file; outside the projects cancelled three times, then links off; a secret; a hostile link |
| `limits` | — | automatic | chunks within `maxFrameBytes`, a cancelled stream, a request above `maxRequestBytes`, a burst above `readsPerSecond`, `maxBrowserConnections`, `opensPerTenSeconds`, `maxOpenFiles` |
| `push-local` | — | automatic | push to bare repositories in the run's folder (`file://`, no network, no `--remote`): `git.outgoing`, the first push without permission (`confirmation-unavailable` naming `devtab push-allow`) and after it, a page's commit then the push with `--set-upstream` (and `project.state` naming the upstream at once), several remotes without upstream, not a fast-forward, a failing `pre-push`, credentials in the output written `***`, the home folder written `~` in the output (a remote in the run's home folder, isolated runs only), an address with an invisible character (`devtab push-allow` named, never a push; it prints the address written out), a push that wants to ask (a stand-in `ssh` through `core.sshCommand`: no askpass, no terminal), cancel, a detached HEAD |
| `push-https`, `push-ssh`, `push-hook`, `push-asks`, `push-locked-keychain` | Д9–Д13 | automatic (Д13 asks), with `--remote` | the owner's pushes to a real throwaway remote (`--remote <url>`; skipped without it): the page's commit, `devtab push-allow` as the person runs it, `git.outgoing`, `git.push` to a branch of its own (`devtab-probe/<scenario>-<time>`, its deletion listed as the undo); `push-asks` empties the throwaway repository's credential helper and asks ssh to confirm an unknown host key; `push-locked-keychain` asks the person to lock the keychain first |
| `trash` | Д8 | written ahead | when `companion.state.deletePolicy` is `trash` |
| `open-with-menu` | Н1 | asks | DevTab.Dev in Open With for `.txt .md .py .rs .toml`, not the default |
| `focus` | Н2 | asks | the window comes forward with the keyboard: Chrome behind, in another Space, in full screen |
| `link-in-browser` | Н3 | asks | Chrome's question for a `devtab://` link, and whether it offers "always" |
| `browser-launch` | Н4, Н5 | asks | Chrome closed, another profile, the right one: the right tab and profile, the time |
| `browser-detect` | Н6, Н10 | asks | `devtab browser detect` / `show` (the person runs them) for each browser |
| `read-docs` | — | automatic | an example written as a file (`scenarios/read-docs.toml`) |
| `completion` | — | automatic | a read-only project: names from the index for Rust, TypeScript, JavaScript, Python, Go, Java, C, C++ and CSS once it is built; the edited file's own and a secret file's left out; paths inside the project only, no dot name or secret, nothing above the root (`scenarios/completion.toml`) |
| `symbols` | — | automatic | a read-only project: declarations by exact name (both of a name declared twice, a method with its container, the range of its name), `exact: false`, `kinds`; outlines of a Rust and a TypeScript file from their syntax; the index state while and after it is built; a secret file's declarations never found and no outline of it (`scenarios/symbols.toml`) |
| `secret-names` | — | automatic | a template (`.env.example`) read and saved, `.env` read flagged and its save refused (`scenarios/secret-names.toml`) |

Outside the tool (they need programs of their own, listed in every report): the confirmation window (Д1), the
system's notice about the login item (Д7), `launchctl kickstart` of the registered agent (Д14).

## Adding a scenario

Two ways; both get the same context — the connection, every call recorded and checked against the contract,
throwaway projects, `devtab` as the person runs it, questions — and the same report.

**A file** `crates/devtab-probe/scenarios/<id>.toml` (or any folder given with `--scenarios`): no Rust, no rebuild.

```toml
id = "read-a-file"
summary = "a file of a read-only project reads back as written"
kind = "auto"                 # auto | asks | later
methods = ["file.read"]       # a method missing from welcome skips the scenario
needs = ["server"]
tags = ["read"]

[[project]]                   # a throwaway repository, added with `devtab add` (write = true: --write)
name = "app"                  # ${app} is its id, ${app.root} its folder
files = { "src/a.txt" = "one\n" }
commit = true                 # commit the files, then write the changes
changes = { "src/a.txt" = "two\n" }
hooks = { "pre-commit" = "#!/bin/sh\nexit 1\n" }

[[step]]
call = "file.read"
params = { project = "${app}", path = "src/a.txt" }
expect = "result"             # or "error:<code>", or "any"
save = { hash = "/hash" }     # JSON pointers into the result (or the error) → ${hash}
check = [{ at = "/text", equals = "two\n" }, { at = "/encoding", equals = "utf-8" }]

[[step]]
write = "app/src/a.txt"       # change a file on disk between calls
text = "three\n"

[[step]]
remove = "app/src/a.txt"      # remove a file on disk

[[step]]
call = "history.project"
params = { project = "${app}" }
retry = 15                    # repeat for up to 15 s until the expectation and the checks hold
check = [{ at = "/deleted", contains = "src/a.txt" }]

[[step]]
devtab = ["status"]           # cwd = "${app.root}", code = 0, contains = "running"

[[step]]
ask = "Did the page show the file?"
key = "shown"
note = "open the Projects page first"
```

A `check` has `at` (a JSON pointer) and any of `equals`, `contains` (a substring or an item), `exists`, `len`.
A string that is only `${name}` takes the saved value's own type.

**A Rust type** in `crates/devtab-probe/src/scenarios/` implementing `Scenario` (its `Meta`: id, probe, kind,
summary, methods, needs, tags, whether it changes anything; and `run`), and one line in `scenarios/mod.rs` — for
what needs logic: loops over the tools of the system, several connections, timing. The context `Cx` has `ok`
(a call that must succeed), `err` (a call that must fail with a code), `call`, `judge`, `check` (a soft check: the
scenario goes on), `ensure` (a hard one), `repo`, `add`, `expect_for` (what a commit or rollback expects), `person`
(run in the isolated home, printed and waited for with the installed companion), `ask` and `confirm` (a "no" is a
failure), `limit`, `new_port`, `skip`, `fail`, `quiet_judge` (for scenarios of hundreds of calls: recorded only
when something does not hold); `Pacer` keeps to the companion's rates.

## What every call is held to

Whatever a scenario expects, every answer is checked, and a step that breaks one of these fails:

- **the contract**: the result and each `stream` frame match `contract/companion-api-v1/methods/<method>.schema.json`
  (marked `CONTRACT`);
- **no `internal`**: the companion knew what went wrong (marked `INVARIANT`), unless the scenario asked for it;
- **no absolute path of the companion's home folder** in a result or a message: the page sees `~/` (the output of
  git and hooks, `output` and `stream` frames, is the person's own tools' and is not checked).

## The report

`--report <file.md>` (default `.state/probe/report-<time>.md`) and a `.json` beside it with the same data. At the
top: the system, the companion's, server's and tool's versions, the mode, the counts. Then a summary table, the
commands to undo what was asked of the person, the **coverage of the contract** (methods called, methods offered
and never called, methods of the contract not offered, error codes received and never received), the probes
outside the tool, and every scenario's steps: what was sent,
what came (stream frames and events on the way, chunks), how long it took, whether it held. A step whose answer
differs from the contract is a failure marked `CONTRACT`, whatever the scenario expected. Exit code: 0 when nothing
failed (skips are fine), 1 when a scenario failed, 2 when the run could not start.

Never in a report: the contents of files (their length and a hash), opening tokens (their first four characters),
the home folder's path (`~`, `<sandbox>`), credentials inside a remote's address. A report can be forwarded whole.

## What it does not do

- Nothing beyond the page's contract: no socket of its own, no service method, no way around a check. What it
  cannot do, the page cannot either — a finding for the report.
- It does not change the relay, the supervisor or the contract for its own sake.
- It does not start a real browser or read its profiles in automatic scenarios; `devtab browser detect` and
  `devtab integrate` are run by the person, the tool prints them.
- It registers nothing in the system of the machine it runs on; `--installed` only on a virtual machine or by the
  owner on their machine.
- It does not write to the clipboard, and does not use `open` or `osascript`.

## Answers without a person

`--yes-no-from <file>` answers the questions from a TOML file (the tests do this):

```toml
[answers]
"browser-detect/google-chrome" = "yes"
"browser-detect/show" = "no: it named the Beta profile"
"focus/behind-front" = "skip"
```

Without a terminal and without the file, every question is skipped, and a scenario with no answer is skipped.
