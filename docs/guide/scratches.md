# Scratches on disk

A scratch is a file of no project: you make it on the Projects page, write in it in any language of the page's
editor, and download it. The page can keep its scratches in the browser, or on disk through the companion; this page
is about the second. The page chooses where (its Settings); without the companion it keeps them in the browser and
says so.

## Where they are

```sh
devtab scratch path          # ~/Library/Application Support/DevTab.Dev/scratches
```

One file per scratch, named by its id and its language's extension — `s_k3m9x2a7qp.py` — private to you (0600, in a
folder 0700), never executable. Its name and language as the page shows them are kept beside it, in `.meta/`. You can
open a scratch in your own editor: the page sees that its text changed and does not write over it (it asks for the
new text first).

## From the terminal and the menu bar

```sh
devtab scratch new            # an empty scratch in plain text, and the page on it
devtab scratch new --no-open  # the scratch only
devtab scratch list           # id, language, size, when it last changed, name, file
devtab scratch open s_k3m9x2a7qp
```

`new` names the scratch as the page names a new one — `scratch`, then `scratch_1`, `scratch_2`, … — and starts the
DevTab.Dev page on it, in the browser and profile an opening would start ([browser.md](browser.md)), at the
scratch's address. When the browser cannot be started, the scratch is made all the same and the message says why.
The menu bar's **New Scratch** and its shortcut (⌃⌥⌘N unless you choose another, [menu-bar.md](menu-bar.md)) do the
same. Writing paused (`devtab pause`) stops the page's writes, not yours.

## What the page can do

Through the companion the page lists, reads, makes, writes, renames and deletes scratches — always by the id the
companion gave, never by a path: it can reach nothing outside the folder. A name may not hold control, invisible or
direction-changing characters, nor `/ \ : * ? " < > |`, and is at most 100 characters; a language unknown to the
companion is kept, its file written with `.txt`. A write carries the version of the text it started from: if the
text changed since — in another tab, or in your editor — nothing is written and the page is told.

## Deleting, and taking one back

Deleting a scratch on the page moves its file and record to `scratches/.deleted/`. To take one back, move both back
by hand:

```sh
cd "$(devtab scratch path)"
mv .deleted/s_k3m9x2a7qp.py .
mv .deleted/s_k3m9x2a7qp.meta.json .meta/s_k3m9x2a7qp.json
```

(Without its record a scratch is listed under its id, in its extension's language.) The companion empties
`.deleted/` of what was deleted more than 30 days ago, and keeps at most 200 deleted scratches.

## Limits

At most 200 scratches of at most 1 MiB each; a write needs the free space the companion keeps for every write
(2 GiB by default) and counts against the write rate. `devtab doctor` shows how many scratches there are, their size
and the folder.

## What it does not do

The companion looks for no secrets in scratches — they are your own files — and keeps no copy before a write (the
browser's editor has its own undo). The journal records making, renaming and deleting a scratch, by its id only:
never its name or text.
