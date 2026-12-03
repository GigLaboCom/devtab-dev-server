# The debug log

The companion keeps two records of what it does, for two different readers (and, when you turn it on, a third
file with what the extension's pages logged — see [Records from the extension](#records-from-the-extension)):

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
`ide_lsp`, …). Records from the extension (target `browser`) never go here: they have a file of their own.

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

`tail` prints the companion's log and the extension's records together, in the order of their time
(`--source companion` or `--source browser` prints one). These read the files directly: they work while the
companion is stopped.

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

[browser]                          # records from the extension, below
accept = false
level = "warn"
max_record = "2 KiB"
records_per_minute = 600
max_bytes = "8 MiB"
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
ok    browser records: off (`devtab log browser on` to accept them)
ok    logs: logs/ (3.1 MiB of 64.0 MiB, 4 files); `devtab log tail` prints the debug log
```

**In a terminal**, `DEVTAB_LOG` overrides the directives of the file for that run, as `RUST_LOG` does elsewhere:

```sh
devtab stop
DEVTAB_LOG=debug devtabd --foreground        # every record also printed on the terminal, as text
```

`devtab doctor` says when the variable overrides the file.

## Records from the extension

The extension's Projects page can hand its own log to the companion (`log.write`): a save retried, a call that
failed, an error nobody caught — next to the companion's lines of the same connection, so that one bug report has
both sides. It is **off** until you turn it on, and the page cannot turn it on:

```sh
devtab log browser on                 # from warn (the default)
devtab log browser on --level debug   # everything the page sends
devtab log tail --conn 7              # the page's calls and what that page logged, by time
devtab log browser off                # every page stops at once
```

The page sends only while the companion accepts its records and its own setting allows it (Settings → Projects &
Companion). A page connected before you turned it on sees it in its state and sends once it connects again.

A record of the page is untrusted input — a page with a bug, or with someone else's script in it, writes what it
wants — so it is kept apart and bounded:

- it goes to `logs/browser.log` only — never to `devtabd.log`, never to the journal — with the target `browser`,
  `src: "browser"`, the companion's own time (the page's is kept as `pageTs`), and the number of the connection it
  came on (`conn`; a record cannot name one). Its own fields stay inside `fields`; as text the line reads
  `… WARN  browser: save retried … fields.attempt=2`;

  ```json
  {"ts":"2026-12-01T18:15:27.410Z","level":"warn","target":"browser","msg":"save retried","pid":50367,"src":"browser","cat":"projects.autosave","conn":7,"call":42,"visit":"v8Kq2Lr0","ctx":"page","pageTs":"2026-12-01T18:15:27.402Z","fields":{"attempt":2,"code":"rate-limited"}}
  ```

- it is cleaned as the companion's own records are; a path in its message is always `<path>`, a path in a field
  follows `paths`. A message or a field above 200 characters is cut, and a record above `max_record` loses fields
  until it fits; both are marked `cut: true`. A record not of the method's shape is dropped;
- `level` is the most detail taken; a directive `browser=<level>` in `[filter]` makes it stricter, never looser (the
  bare level of the directives is the companion's). `categories = "projects=info,editor=off"` sets finer levels by the
  page's category and the ones under it. The page is told the level in every answer and sends nothing below it;
- at most `records_per_minute` for all pages together — more tabs buy nothing; a batch over it is refused or cut, and
  the page waits as told;
- nothing is written while the volume has less than 2 GiB free (`diskFloorBytes`);
- `browser.log` rotates by itself — a quarter of `max_bytes` per file, three rotated files kept — and never deletes
  another log's files, so the page cannot push the companion's own log out;
- what is dropped (shape, level, rate, free space) is said in `devtabd.log` once a minute, not record by record;
  `devtab log status` and `devtab doctor` count what was written and dropped since the companion started.

## Space

Each log rotates at `rotate_at` and keeps `keep` rotated files (`browser.log` by its own budget, above); after a rotation, while the folder holds more than
`max_total`, the oldest rotated file of any log there is deleted. `devtabd.stderr.log` holds what `devtabd` wrote to
its stderr under launchd (systemd on Linux, the Task Scheduler on Windows) before its log started (a panic at start):
it is emptied when `devtabd` starts once it holds more than 1 MiB. `devtab-menubar.stderr.log` holds what the menu
bar program wrote to its stderr (a notification it could not post, for one); `devtab menubar on` creates it 0600.
`devtab log clear` empties both files instead of deleting them, as launchd keeps them open. At `debug`, the server may write a lot: the budget keeps the folder bounded either way.

```sh
devtab log clear           # deletes the logs (asks first; --yes for scripts); the journal stays
```

## Undo

- `devtab log level --reset` puts back the default levels;
- deleting `logging.toml` puts back every default;
- `devtab log browser off` stops the extension's records;
- `devtab log clear` deletes the logs, `browser.log` too; nothing brings them back.

Earlier versions wrote the server's warnings to `logs/server.log`; that file is no longer written, and `devtab log
clear` deletes it.
