# Scratches on disk

A scratch is a file of no project: you make it on the Projects page, write in it in any language of the page's
editor, and download it. The page can keep its scratches in the browser, or on disk through the companion; this page
is about the second. The page chooses where (its Settings); without the companion it keeps them in the browser and
says so.

## Where they are

```sh
devtab scratch path          # ~/Library/Application Support/DevTab.Dev/scratches
```

That is the default folder, in the companion's own state folder (where desktop IDEs keep their scratches too: in
their folder of `~/Library/Application Support`). You can choose another ([below](#another-folder)); `devtab scratch
path` prints the folder in effect, and on stderr where it comes from.

One file per scratch, named by its id and its language's extension — `s_k3m9x2a7qp.py` — private to you (0600, in a
folder 0700), never executable. Its name and language as the page shows them are kept beside it, in `.meta/`. You can
open a scratch in your own editor: the page sees that its text changed and does not write over it (it asks for the
new text first).

## Another folder

```sh
devtab scratch dir ~/scratches   # keep them in ~/scratches from now on; the scratches move there
devtab scratch dir               # the folder in effect, and where it comes from
devtab scratch dir --default     # back to the default folder; they move back
```

The menu bar's Settings window does the same: its **Scratches folder** shows the folder, **Choose…** opens the
system's window to choose (or make) one, **Use the default** goes back ([menu-bar.md](menu-bar.md#settings)). Only
you change it: the page never chooses the folder and never sees it, and the setting is `[scratches] dir` in
`config.toml`.

What a folder must be, or it is refused (exit code 3) with what to do:

- an absolute path (`devtab scratch dir` takes a relative one from the current folder) whose parent exists: only the
  last folder is made, 0700 — so a folder on a disk that is not connected is never made on the startup disk instead;
- not a symlink (choose the folder it points to), not a file, not another user's folder;
- not the root, your home folder or a folder holding it;
- not inside the companion's own folder (but its default folder), and not inside an added project: scratches are
  files of no project.

An existing folder keeps its mode; the scratches in it are 0600 all the same, and a warning says when others can
look into the folder.

**The scratches move with the setting.** Each scratch, its record and each deleted one in `.deleted/` move to the new
folder one file at a time: a rename when both folders are on the same disk (the file stays the same, so the page's
next save goes on), a copy to another disk written in full and flushed under a temporary name, renamed into place,
and only then the original removed. A scratch that cannot move — one with the same id already in the new folder, a
file that cannot be read — stays where it was, untouched: the message names it and the folder it stayed in, so you
can move it by hand or set the folder back. The folder before is left in place.

**Documents, Desktop, Downloads, iCloud Drive.** macOS guards these folders, cloud storage folders
(`~/Library/CloudStorage`) and other disks (`/Volumes`) from programs that run in the background, and the companion
is one (a launchd agent). Choosing such a folder works, with a warning: the system may ask whether DevTab.Dev may
use it, or refuse until you allow it in System Settings → Privacy & Security → Files and Folders (or Full Disk
Access). Until then the page keeps its scratches in the browser, and `devtab doctor` says the folder cannot be used.
A folder elsewhere in your home, such as `~/scratches`, needs nothing.

## From the terminal and the menu bar

```sh
devtab scratch new                     # an empty scratch in plain text, and the page on it
devtab scratch new --language python   # an empty Python scratch (scratch.py), and the page on it
devtab scratch new --no-open           # the scratch only
devtab scratch languages               # the languages a scratch can be made in, as the page named them
devtab scratch list                    # id, language, size, when it last changed, name, file
devtab scratch open s_k3m9x2a7qp
```

A scratch belongs to a browser profile, and only pages of that profile show it: the one named with `--profile`, else the
one of `devtab profile use`, else the one whose page was active last ([Browser profiles](profiles.md)). All of them lie in
one folder.

`new` names the scratch as the page names a new one — `scratch`, then `scratch_1`, `scratch_2`, … — and starts the
DevTab.Dev page on it, in the browser and profile an opening would start ([browser.md](browser.md)), at the
scratch's address. When the browser cannot be started, the scratch is made all the same and the message says why.
`--language` takes a language id of the page's editor (`devtab scratch languages` lists them: the page names them when
it connects, and the companion keeps the last list; until a page has connected, its own); another lowercase word is
kept too, its file written with `.txt`. The menu bar's **New Scratch…** and its shortcut (⌃⌥⌘N unless you choose
another, [menu-bar.md](menu-bar.md#a-new-scratch-from-anywhere)) first show a window to choose the language, the
recent ones first, then do the same. Writing paused (`devtab pause`) stops the page's writes, not yours.

## What the page can do

Through the companion the page lists, reads, makes, writes, renames and deletes scratches — always by the id the
companion gave, never by a path: it can reach nothing outside the folder. A name may not hold control, invisible or
direction-changing characters, nor `/ \ : * ? " < > |`, and is at most 100 characters; a language unknown to the
companion is kept, its file written with `.txt`. A write carries the version of the text it started from: if the
text changed since — in another tab, or in your editor — nothing is written and the page is told.

## Deleting, and taking one back

Deleting a scratch on the page moves its file and record to `.deleted/` in the scratches' folder — unless another
[browser profile](profiles.md) has it too: then it only leaves this profile. To take one back, move both back by hand:

```sh
cd "$(devtab scratch path)"
mv .deleted/s_k3m9x2a7qp.py .
mv .deleted/s_k3m9x2a7qp.meta.json .meta/s_k3m9x2a7qp.json
```

(Without its record a scratch is listed under its id, in its extension's language. One taken back belongs to the browser
profile of `devtab profile use`, or to every one.) The companion empties
`.deleted/` of what was deleted more than 30 days ago, and keeps at most 200 deleted scratches.

## Limits

At most 200 scratches of at most 1 MiB each; a write needs the free space the companion keeps for every write
(2 GiB by default) and counts against the write rate. `devtab doctor` shows the folder and where it comes from (the
default, or `config.toml`), its mode, what to know about it (a folder macOS guards, a project added around it since),
how many scratches there are and their size.

## What it does not do

The companion looks for no secrets in scratches — they are your own files — and keeps no copy before a write (the
browser's editor has its own undo). The journal records making, renaming and deleting a scratch, by its id only:
never its name or text.
