# Development

## Layout

| Crate | What |
|---|---|
| `crates/devtab-companion-api` | the browser API's types, framing, chunking, the contract and `docs/api.md` generator (`--bin schema`) |
| `crates/devtab-server-client` | the client of `openidea-server`: JSON-RPC over stdio, the command enum, handshake, pin, starting it |
| `crates/devtabd` | the supervisor: policy, sockets, the API's handlers, the server's process, journal |
| `crates/devtab-host` | the Native Messaging relay |
| `crates/devtab-cli` | `devtab` (help texts in `src/help/`) |
| `xtask` | `gen-docs`: commands reference, man pages, completions, API reference, contract schemas |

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
golden answers (`crates/devtab-server-client/tests/golden.rs`), the contract vectors
(`crates/devtabd/tests/contract.rs`) and the end-to-end path through the relay (`crates/devtabd/tests/e2e_browser.rs`).

`script/golden` takes the golden answers and the vectors again; run it when the pin is raised and review the diff.
Raising the pin: a new archive and both hashes in `pins/`, `script/golden`, the contract tests, and a read of what the
new server allows in restricted mode.

## Tests

- `crates/devtabd/tests/policy.rs` — one test per refusal, on a fake server that records every command it gets
  (a refused request must not reach it).
  Its module `classes`: class × method × channel (`terminal-cwd`, `terminal-other`, `browser`), outside and inside
  trusted folders; one `not-found` for every refusal of `project.requestAdd`; nested roots and worktrees.
- `crates/devtabd/tests/locations.rs` — every rule of the trusted folders' guard, symlinks, names, removing a folder.
- `crates/devtabd/tests/confirm.rs` — confirmations on `ScriptedConfirmer`: answers, limits, cancel, what is shown.
- `crates/devtabd/tests/env.rs` — capturing the environment with a stand-in login shell.
- `crates/devtabd/tests/children.rs` — the server's process sees only descriptors 0–2.
- `crates/devtab-cli/tests/help.rs` — every command and flag has help and examples; `--help` snapshots
  (`DEVTAB_UPDATE_SNAPSHOTS=1` writes them).
- `crates/devtab-cli/tests/cli.rs` — `devtab` against a temporary `HOME`, a stand-in `launchctl` and a stand-in
  login shell.

Throwaway folders go to `.state/test-tmp/` (ignored by git) and are removed by the tests. No test runs the real login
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
