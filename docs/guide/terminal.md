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
Looking at the position leaves no line. Each shell the page opens, each end of a view and each end of a session
(`terminal-exit` with its code, `terminal-ended` when the companion ended it: `position`, `stop` or `devtab`) is a
line too, and so is every refusal — never what was typed or shown, a title, a program or a folder.

## Undo

Set the position you had before; `devtab terminal off` turns the terminal off and ends the sessions the page opened.
