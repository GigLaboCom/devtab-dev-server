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
to get there is yours again before your files run. sh, dash, ksh, tcsh, csh and cmd have no such way and are left
as they are.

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

## Ending sessions

```sh
devtab terminal end t_k3m9q2x7aa   # one session, by the id devtab terminal status shows
devtab terminal end --page         # every session the page opened
```

The menu bar's "End Page Sessions" is the second; it can be chosen while the page has sessions.

## Where it is kept

In `terminal.json` in the companion's state folder (0600): the position, since when and who set it — nothing else.
It stays across restarts of the companion and the computer. Without the file the terminal is off. A file that cannot
be read keeps it off too, and `devtab status` and `devtab doctor` say:

```
terminal.json could not be read: the terminal stays off until `devtab terminal` sets it
```

The journal (`devtab journal`) has a line for each change, with the position before and after and who asked
(`"via": "terminal"`, `"menu-bar"` or `"page"`); a refused raise is a line with the outcome `terminal-unsafe-peer`.
Looking at the position leaves no line. Each shell the page opens (with whether its prompts are marked), each end of a
view, each end of a session (`terminal-exit` with its code, `terminal-ended` when the companion ended it: `position`,
`stop` or `devtab`), each notification and each click on one (`terminal-reveal`) is a line too, and so is every
refusal — never what was typed or shown, a title, a notification's words, a program or a folder.

## Undo

Set the position you had before; `devtab terminal off` turns the terminal off and ends the sessions the page opened.
