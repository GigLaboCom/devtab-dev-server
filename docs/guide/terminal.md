# The terminal's position

The extension's page can have a terminal. One setting guards it, for every project and every page — its
**position**:

| Position | What the page can do |
|---|---|
| `off` | nothing: no terminal. **The default**, until you choose another |
| `watch` (watch only) | show the sessions you start yourself with `devtab run`; it types nothing into them and opens no shell |
| `allow` | open shells on this computer, as you, and type into them — anything you could type in a terminal of your own, in any folder |

There is no position per project: a shell can go anywhere, so the setting is one for the whole companion.

## What the page can do, in detail

A session lives in the companion, not in the tab: closing the tab leaves its program running, and the page shows it
again later. A shell the page opens is your login shell (`SHELL`, else your account's), started in your home folder,
in a folder of an added project or where another session's program is; the page never names a program, its
arguments, a variable or a full path.

| | `off` | `watch` | `allow` |
|---|---|---|---|
| See the position | yes | yes | yes |
| List the sessions | no | yes, yours and the page's | yes |
| Show a session's output (and the last 4 MiB of it) | no | yes | yes |
| Open a shell | no | no | yes |
| Type into a session, resize it, end it | no | no | the page's sessions only; never yours |
| Switch the position | yes | yes | yes |

Moving to `watch` stops typing in every open view; moving to `off` ends the shells the page opened and every view.
A page in a sandbox the system cannot tell apart gets none of it, whatever the position (`devtab doctor`).

Limits: at most 20 sessions at once and 8 views of one session; the last 4 MiB of each session's output are kept,
256 KiB of an exited one, for 30 minutes (10 exited sessions at most); a shell is at most 500 columns by 300 rows.
The page sends what you type in pieces of at most 64 KiB and may make 2000 terminal calls a second; neither counts
against the reads of projects. A program that writes faster than the page shows waits, as in any terminal; a page
that stops reading for 10 seconds no longer holds it up. Pausing writes (`devtab pause`) does not touch the terminal.

## Who switches it

- **You, in a terminal:** `devtab terminal off`, `devtab terminal watch`, `devtab terminal allow`.
- **You, in the menu bar:** the items "Allow the Terminal", "Terminal: Watch Only" and "Turn the Terminal Off" — each
  sends what the command sends ([menu-bar.md](menu-bar.md)).
- **The extension's page** can switch it too; the extension decides when it offers that.

Allowing it — `watch` or `allow` from `off`, `allow` from `watch` — needs a program the system says is not sandboxed.
Where the system cannot tell (`devtab doctor`, the line "terminal"), the companion refuses:

```
devtab: the companion cannot tell whether this process is sandboxed, so it may not allow the terminal; see devtab doctor
```

and the position stays. Turning it down — to `off`, or from `allow` to `watch` — always works, from anywhere: it only
takes rights away.

## What it says

```sh
devtab terminal            # the same as devtab terminal status
```

```
Terminal: off (the default).
Terminal: allowed since 14:05, set here.
Terminal: watch only since 09:12, set from the menu bar.
Terminal: allowed since 2026-12-04 18:30, set by the extension's page.
```

The first line is the position, since when, and who set it last: `here` (`devtab terminal`), `from the menu bar`, or
`by the extension's page`. One line per session follows, with its id, who started it, whether it runs, its title, its
size, when it started and how many pages show it — never a folder, a command or its arguments.

`devtab status` and the menu bar show the same in one line:

```
Terminal: off
Terminal: watch only · 1 session
Terminal: allowed · 2 sessions (1 from the page)
```

## Watching a session

`devtab run` starts a program in the terminal you are in, and the page shows its screen:

```sh
devtab run -- vim notes.md
devtab run --title build -- npm run build
```

The program runs as it would without `devtab run`: you type into it, it has your terminal's size, and `devtab run`
ends with its exit code (128 and the signal's number when a signal ended it, as a shell says). `devtab run` keeps the
program's pseudo terminal itself and sends the companion only a copy of what the program prints; the companion starts
nothing, and the page can never type into it — at `watch` and at `allow` alike. Its title in the page is `--title`,
or the program's name.

The copy never holds the program up: it waits in a queue of 1 MiB, and when the page or the companion cannot keep up,
a part of it is left out and the page starts again from what comes next. Your terminal's size is looked at four times
a second; a new one goes to the program and to the page.

When it is not shown, the program runs all the same and one line on stderr says why:

```
The terminal is off: this session is not shown in the browser (devtab terminal watch shows it).
The companion is not running: this session is not shown in the browser.
```

When the terminal is turned off or the companion stops while it runs, the page stops showing it, the program goes
on, and one line says so:

```
The browser no longer shows this session (the terminal was turned off).
The browser no longer shows this session (the companion stopped).
```

`devtab terminal status` lists it as started by you (`person`); `devtab terminal end` and "End Page Sessions" do not
end it — you end it in your terminal. The journal has a line when it starts (`terminal-mirror`) and when it ends
(`terminal-exit` with its code), never the program, its arguments, its title or what it printed.

## Sessions without a view

A shell the page opened keeps running when no page shows it any more — a closed tab, a closed panel, a browser that
crashed — so that a page can show it again. Such a session is **without a view**. It ends by itself after a time you
choose, counted from the moment the last page stopped showing it (not from its last output):

```sh
devtab terminal lost-after 8h      # 15m, 1h, 8h, 24h (the default), 1w or never
```

```
Sessions without a view now end after 8 hours. Change it with devtab terminal lost-after <15m|1h|8h|24h|1w|never>.
```

It ends whether or not a program still runs in it: a build that runs for a day with nobody looking is the exception,
and the page shows when each such session ends. After a sleep of the computer the page gets five minutes to come back
before any of them ends; the companion looks once a minute. A page that is only hidden, or a tab the browser froze,
still shows its sessions: they are not without a view. Your own sessions (`devtab run`) never end so.

`devtab terminal status` says the setting and, for each session without a view, since when and when it ends:

```
Terminal: allowed since 14:05, set here.
Sessions without a view end after 24 hours.
t_k3m9q2x7aa  page    running  zsh  120×40  started 09:12  0 views  no view since 18:20 · ends tomorrow 18:20
```

When someone set it, the second line says who and when ("Sessions without a view end after 8 hours (set by the
extension's page at 14:02)."); with `never`, "Sessions without a view are kept until you end them." `devtab status`
and the menu bar count them: `Terminal: allowed · 4 sessions (3 from the page) · 2 without a view`.

The menu bar's submenu "End Sessions Without a View After" sets the same, and so may the extension's page; the last
one wins, and the journal says who (`terminal-lost-after`, with `"via": "terminal"`, `"menu-bar"` or `"page"`). The
sessions without a view count against the 20 sessions: when they are full, the page cannot open another until you end
some — the companion never ends one by itself to make room.

## Ending sessions

```sh
devtab terminal end t_k3m9q2x7aa   # one session, by the id devtab terminal status shows
devtab terminal end --page         # every session the page opened
devtab terminal end --without-view # every session the page opened that no page shows
```

The menu bar's "End Page Sessions" is the second, "End Sessions Without a View" the third; each can be chosen while
there are such sessions.

## Where it is kept

In `terminal.json` in the companion's state folder (0600): the position, since when and who set it — nothing else.
The time after which sessions without a view end is in `terminal-lost.json` beside it (0600; without it, 24 hours;
one that cannot be read means 24 hours too, and `devtab status` says "terminal-lost.json could not be read: sessions
without a view end after 24 hours"). Both stay across restarts of the companion and the computer; the sessions
themselves do not. Without the file the terminal is off. A file that cannot
be read keeps it off too, and `devtab status` and `devtab doctor` say:

```
terminal.json could not be read: the terminal stays off until `devtab terminal` sets it
```

The journal (`devtab journal`) has a line for each change, with the position before and after and who asked
(`"via": "terminal"`, `"menu-bar"` or `"page"`); a refused raise is a line with the outcome `terminal-unsafe-peer`.
Looking at the position leaves no line. Each shell the page opens, each end of a view and each end of a session
(`terminal-exit` with its code, `terminal-ended` when the companion ended it: `position`, `stop` or `devtab`;
`terminal-lost-ended` when it was without a view for too long, with the setting and whether a program ran) is a line
too, and so is every refusal — never what was typed or shown, a title, a program or a folder.

## Undo

Set the position you had before; `devtab terminal off` turns the terminal off and ends the sessions the page opened.
`devtab terminal lost-after 24h` puts the time of sessions without a view back to the default.
