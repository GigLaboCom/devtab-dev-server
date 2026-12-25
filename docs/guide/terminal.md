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
| Open a link in a session's output (below) | no | an address only | yes |
| A notification about a session, in the companion's words | no | yes | yes |
| A notification in the program's own words | no | no | yes |
| Switch the position | yes | yes | yes |

Moving to `watch` stops typing in every open view; moving to `off` ends the shells the page opened and every view.
A page in a sandbox the system cannot tell apart gets none of it, whatever the position (`devtab doctor`).

Limits: at most 20 sessions at once and 8 views of one session; the last 4 MiB of each session's output are kept,
256 KiB of an exited one, for 30 minutes (10 exited sessions at most); a shell is at most 500 columns by 300 rows.
The page sends what you type in pieces of at most 64 KiB and may make 2000 terminal calls a second; neither counts
against the reads of projects. A program that writes faster than the page shows waits, as in any terminal; a page
that stops reading for 10 seconds no longer holds it up. Pausing writes (`devtab pause`) does not touch the terminal.

## Links

While the terminal is allowed, ⌘-click (Ctrl-click on Windows and Linux) on a path or an address in a session's output
opens it (at `watch`, an address only). The page asks the companion only about the text you point at; the companion finds the path itself — a full
path, `~/…` in your home folder, or a path relative to the folder of the program in front of the session (not for a
session you started with `devtab run`) — and tells the page whether it is there, a file or a folder, and which added
project it is in. Never the full path; nothing inside a project's `.git`. A line and column after the path
(`src/main.rs:12:5`, `main.rs(12)`, `main.rs(12, 5)`) take the editor there.

| Clicked | What opens |
|---|---|
| A file of an added project | the page's editor on that project's file |
| Another file | the page's editor, read-only; a secret (`.env`, keys, the browsers' data) or a file that runs by itself (`~/.zshrc`, launch agents, anything in `.git`) does not open — "not found", as for a missing file |
| A folder, or "Show in" a file manager | your file manager: Finder (macOS), File Explorer (Windows), your desktop's file manager through `xdg-open` (Linux: the file's folder) |
| A file with "Open with the default app" (a setting of the page) | the program your system opens that type of file with — your choice in Settings; for a script or a program that can be the file itself. The two refusals above hold here too |
| An `http` or `https` address | a Chrome tab, or — a setting of the page — your system's default browser. No other kind of address opens |
| An image (PNG, JPEG, GIF, WebP, AVIF, BMP, ICO) | a tab of the page that shows it, read-only (below) |

At `watch` only an address opens, as a click on a link does in other terminals; a path does not (the page can copy
it). The companion starts no shell for any of it: a known program with one argument. On Linux it waits for
`xdg-open` to say how it went (up to ten seconds), so a type of file without a program answers so. At most 5 openings
in ten seconds, apart from your own `devtab open`; the page may ask about 20 paths a second. The journal has a line for each opening — the session, what was done, a file or a
folder, whether it is in a project — and for an address only `http` or `https`; never a path or an address. Asking
whether a path is there leaves no line.

### Images

A file whose first bytes are a PNG, JPEG, GIF, WebP, AVIF, BMP or ICO image opens in a tab of the page that shows it,
read-only — whatever its name says; at `watch` it does not open, as no path does. The page reads the image from the
companion, at most 5 MiB, and reads it again when you reload the tab, so a changed image shows its new pixels. The
companion keeps the last 64 images opened until it restarts, each for the extension that opened it; an image it no
longer keeps opens again from the terminal. An SVG opens as text in the editor (it is markup, and may carry a
script). HEIC and TIFF images do not open: Chrome cannot show them. An image larger than 5 MiB does not open either;
"Show in" your file manager still works for both, and so does "Open with the default app". The same refusals hold as
for any file outside your projects: a secret or a file that runs by itself is "not found". Opening an image leaves a
line in the journal (without its path); showing and reloading it leave none.

## Notifications

The page may ask the companion for a system notification about a session — a program waits for you (for a
permission, an answer, a sign-in), a command finished or failed — so that you hear of it in another window. The menu
bar program shows it ([menu-bar.md](menu-bar.md)); without the menu bar program running there is none, and nothing
is kept for later. A click on it brings the browser to the front, and the page shows that session's tab;
`devtab terminal reveal <id>` does the same from a terminal, without the browser.

The words are the companion's own, in English, with the name of the program in front of the session:

| What happened | The notification |
|---|---|
| A program waits | Terminal — A program in zsh is waiting for you. (… for a permission. / … for an answer. / … for you to sign in.) |
| A command finished | Terminal — A command finished in zsh after 83 s. |
| A command failed | Terminal — A command failed in zsh with exit code 2. |
| A program sent a message | Terminal — A program in zsh sent a message. |

Only at `allow` may the page give the program's own title and text instead: control characters and marks of
direction are taken out, every run of white space is one space, and then at most 64 characters of title and 240 of
text are taken. A page may ask for 6 notifications a minute, and one session's are at least 10 seconds apart. The
journal says which session, what kind, whether the program's words came and whether the menu bar was there — never
the words or the numbers.

## Shell integration

The page knows when a command finished only when the shell marks its prompts and commands (the escape sequences
OSC 133). When the page asks, the companion starts zsh, bash, fish and PowerShell so that they mark them, without
changing your files: it writes scripts of its own into `shell/` in its state folder, and the shell reads them before
your start files, which it then reads as always (zsh: `ZDOTDIR` points there for a moment; bash: started in POSIX
mode with `ENV` naming the companion's script, which reads your profile, or your `.bashrc`, as bash would; fish: the
companion's folder first in `XDG_DATA_DIRS`; PowerShell: a command after your profile). What the companion changed
to get there is yours again before your files run. macOS's own bash (`/bin/bash`, version 3.2) reads no `ENV`: the
companion starts it with `--rcfile` naming its script, which then reads your profile itself, so that bash is not a
login shell (`logout` asks for `exit`, and `~/.bash_logout` is not read); a newer bash, such as Homebrew's, is
started as a login shell. sh, dash, ksh, tcsh, csh and cmd have no such way and are left as they are.

If your prompt is built in a way the marks miss, or you start shells yourself (`devtab run`), add the marks to your
own start file instead:

```sh
eval "$(devtab shell-integration zsh)"     # at the end of ~/.zshrc (bash: ~/.bashrc)
devtab shell-integration fish | source      # in ~/.config/fish/config.fish
devtab shell-integration pwsh | Out-String | Invoke-Expression   # in $PROFILE
```

They do nothing outside DevTab.Dev's terminal and nothing a second time in one shell.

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

When the input of `devtab run` is not a terminal (a pipe, a file, `< /dev/null`), the program gets that input and then
its end, as from Ctrl+D on macOS and Linux (where its terminal does not echo it) and Ctrl+Z and Enter on Windows (where
the console shows it as typed, each line ended with Enter): `printf 'x' | devtab run -- cat` prints `x` and ends.
Without a terminal on both its input and its output, `devtab run` answers a program's question where the cursor is
itself, as the companion does for a session no page that can type shows (Windows's pseudo console asks it first and
starts nothing until it is told).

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

## Browser profiles

A page shows the sessions opened in its own [browser profile](profiles.md), and those of `devtab run`. `devtab terminal
status` and the menu bar count them all, and the limit on their number is one for all profiles.

## Ending sessions

```sh
devtab terminal end t_k3m9q2x7aa   # one session, by the id devtab terminal status shows
devtab terminal end --page         # every session the page opened
devtab terminal end --without-view # every session the page opened that no page shows
```

The menu bar's "End Page Sessions" is the second, "End Sessions Without a View" the third; each can be chosen while
there are such sessions.

A restart of the companion ends every session, and so does an update it installs. In the mode `auto` it waits for a
quiet moment — no session running a program, and nothing typed into the page's sessions for 10 minutes — so a shell
you are using is not closed by the clock; when you ask for the update yourself, sessions that run programs end only
after you say yes ([Updates](updates.md#the-quiet-moment)).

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
Looking at the position leaves no line. Each shell the page opens (with whether its prompts are marked), each end of a
view, each end of a session (`terminal-exit` with its code, `terminal-ended` when the companion ended it: `position`,
`stop` or `devtab`; `terminal-lost-ended` when it was without a view for too long, with the setting and whether a
program ran), each notification and each click on one (`terminal-reveal`) is a line too, and so is every refusal —
never what was typed or shown, a title, a notification's words, a program or a folder.

## On Linux and Windows

The same position, sessions and limits on every system; what differs:

| | macOS and Linux | Windows |
|---|---|---|
| The shell | your login shell: `SHELL` of the environment the companion was started with, else your account's, else `/bin/sh`; `zsh`, `bash`, `sh`, `fish`, `ksh`, `dash`, `tcsh` and `csh` start as login shells (`-l`) | PowerShell 7 (`pwsh`) when it is on `PATH`, else Windows PowerShell, else `cmd` (`COMSPEC`), without arguments. Git Bash and WSL are not started: there is no choice of shell yet |
| Its environment | the one the companion was started with — on Linux the one `systemd --user` has when the session opens, with the display of the desktop, which the login shell completes from `/etc/profile` and `~/.profile` | the one the companion was started with; the home folder is its `USERPROFILE`, and PowerShell 7 gets `POWERSHELL_UPDATECHECK=Off` unless you set it |
| The title | the program in front (`vim`, `make`) | the shell's name: Windows has no program in front |
| Busy | a program other than the shell is in front | the shell started a program that still runs — one left running in the background counts too |
| What the page shows | what the programs wrote | what the pseudo console (ConPTY, Windows 10 1809 and later) painted: Windows draws the programs' output again itself, so a full-screen program arrives repainted, not byte for byte. The companion sets no variable for any program to make up for it. The pseudo console first asks where the cursor is and shows nothing until it is told: the page's terminal answers, and while no page that can type shows the session the companion does |
| A new session where another one is | the folder of the other session's program in front | the folder of the other session's shell: `cd` in `cmd` moves it, PowerShell's `cd` (`Set-Location`) does not |
| An exit code | 0 to 255 | the process's exit code as Windows gives it, up to 4294967295 (`0xC000013A`, a console's Ctrl+C, is 3221225786) |
| Ending a session | a hang-up (SIGHUP) to its programs; those still running 1.5 s later are killed | its pseudo console closes, which ends every program in it; a shell still running 1.5 s later is terminated |
| When the companion stops | it hangs up every session, then kills what is left | the same; and when its process ends without stopping (a crash), Windows closes its pseudo consoles, which ends their programs |
| `devtab run` | raw mode and the size through the terminal's settings; a program a signal ended gives 128 and the signal's number; input that is not a terminal ends with the terminal's end-of-input character, and its terminal does not echo it | raw mode and the size through the console's modes and window; no signals: `devtab run` ends with the program's whole code, as the page gets it (`%ERRORLEVEL%` and `$LASTEXITCODE` show it, `0xC000013A` as -1073741510); input that is not a console is typed into it, each line ended with Enter (a pipe's `\n` or `\r\n`), and ends with Ctrl+Z and Enter; the console shows it as typed |

## Undo

Set the position you had before; `devtab terminal off` turns the terminal off and ends the sessions the page opened.
`devtab terminal lost-after 24h` puts the time of sessions without a view back to the default.
