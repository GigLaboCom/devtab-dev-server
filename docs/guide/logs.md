# The debug log

The companion keeps two records of what it does, for two different readers:

- **the action journal** (`devtab journal`, `journal/actions.jsonl`) — what was done, by whom and with what outcome:
  one line per action, never a path or a content. It is not configurable;
- **the debug log** (`devtab log`, `logs/devtabd.log`) — what `devtabd` and the OpenIDEA server inside it did and
  what went wrong, for you and for a bug report. This page is about it.

Both live in `~/Library/Application Support/DevTab.Dev/` (folders 0700, files 0600) and never leave the machine.

## What is in it

One record per line, JSON Lines by default:

```json
{"ts":"2026-12-01T18:15:27.117Z","level":"info","target":"devtabd::server","msg":"server 0.1.44 ready inside devtabd","pid":50367}
{"ts":"2026-12-01T18:15:30.412Z","level":"debug","target":"devtabd::api","msg":"call finished","pid":50367,"conn":7,"call":42,"method":"file.save","project":"p_abcdefgh23","outcome":"ok","ms":12}
```

The fields mean what they mean in the OpenTelemetry log model: `ts` the time the companion wrote it (UTC, or local
with `time = "local"`), `level`, `target` the part that wrote it, `msg` the message, then the record's own fields.
`conn` is the number of the page's connection and `call` the number of the page's call, so that every line of one
tab can be found together (`devtab log tail --conn 7`).

Targets: `devtabd` and its parts (`devtabd::api` the page's calls, `devtabd::git` the companion's git,
`devtabd::snapshots` its history, `devtabd::server` the server's start and stop, …), and the server's crates (`ide_host`,
`ide_lsp`, …). A record from the extension (`browser`) is not accepted in this version.

What a record never holds, whatever the level: the contents of files, values that look like tokens or keys (`***`),
the value of a field named like a secret (`token`, `password`, `authorization`, `cookie`, … → `***`), credentials in
addresses (`https://***@host/…`). A path inside an added project is written relative to it with the project's id
(`p_abcdefgh23:src/a.rs`); any other path is written `<path>` (with `paths = "none"`, every path); the home folder
`~`. A character that could hide or forge text — a line break inside a message, an escape sequence, a bidirectional or
invisible character — is escaped, in the file and again when `devtab log tail` prints it.

## Reading it

```sh
devtab log tail                        # the last 50 lines, as text
devtab log tail -f                     # and every new line, until Ctrl-C
devtab log tail --level warn           # warnings and errors only
devtab log tail --conn 7               # one connection of the page
devtab log tail --json | jq .msg       # the lines as they are in the file
devtab log path                        # the folder; open it in Finder: open "$(devtab log path)"
devtab log status                      # the levels in effect, the files and their sizes
```

These read the files directly: they work while the companion is stopped.

## Setting it: `logging.toml`

Without a file the defaults hold. `devtab log init` writes
`~/Library/Application Support/DevTab.Dev/logging.toml` with every setting and what it does:

```toml
version = 1

[filter]
directives = "warn,devtabd=info"   # a level for everything else, then target=level

[output]
format = "json"                    # or "text"
time = "utc"                       # or "local"

[files]
rotate_at = "4 MiB"                # a file rotates at this size
keep = 5                           # rotated files kept
max_total = "64 MiB"               # the whole folder; the oldest rotated files go first

[privacy]
home = "tilde"
paths = "projects"                 # or "none"
secrets = "mask"

[browser]                          # records from the extension: only a place in this version
accept = false
```

**Levels** are directives as in `RUST_LOG`: `trace`, `debug`, `info`, `warn`, `error`, `off`, for everything or
for a target. A target takes every target it starts: `devtabd` takes `devtabd::git` too; `ide` takes every crate of
the server; careful, `devtab` would take both `devtabd` and `devtab_host`. The default writes the companion's own
records from `info` and everything else — the server and the libraries under both — from `warn`.

```sh
devtab log level devtabd=debug               # every call of the page, the companion's details
devtab log level devtabd::git=debug ide=info # one part in detail, the server's informational lines
devtab log level --reset                     # back to warn,devtabd=info
```

`devtab log level` writes `[filter] directives` and keeps the rest of the file and your comments. You can edit the
file by hand too: the companion looks at it every few seconds, and at once when a `devtab log` command changed it —
no restart.

A mistake in the file never stops the companion. An unknown key or a bad value is named and that value's default is
used; a file that is not TOML at all is named and the setting before it stays. `devtab log status`, `devtab doctor`
and the log itself say what is wrong:

```
ok    log levels: warn,devtabd=debug (logging.toml), json
warn  logging.toml: [files] keep: expected a whole number from 1 to 50; the default is used
ok    browser records: off: the companion accepts none from the extension
ok    logs: logs/ (3.1 MiB of 64.0 MiB, 4 files); `devtab log tail` prints the debug log
```

**In a terminal**, `DEVTAB_LOG` overrides the directives of the file for that run, as `RUST_LOG` does elsewhere:

```sh
devtab stop
DEVTAB_LOG=debug devtabd --foreground        # every record also printed on the terminal, as text
```

`devtab doctor` says when the variable overrides the file.

## Space

Each log rotates at `rotate_at` and keeps `keep` rotated files; after a rotation, while the folder holds more than
`max_total`, the oldest rotated file of any log there is deleted. `devtabd.stderr.log` holds what `devtabd` wrote to
its stderr under launchd before its log started (a panic at start): it is emptied when `devtabd` starts once it
holds more than 1 MiB. At `debug`, the server may write a lot: the budget keeps the folder bounded either way.

```sh
devtab log clear           # deletes the logs (asks first; --yes for scripts); the journal stays
```

## Undo

- `devtab log level --reset` puts back the default levels;
- deleting `logging.toml` puts back every default;
- `devtab log clear` deletes the logs; nothing brings them back.

Earlier versions wrote the server's warnings to `logs/server.log`; that file is no longer written, and `devtab log
clear` deletes it.
