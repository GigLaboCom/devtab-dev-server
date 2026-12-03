# Open With and links

Two entries of the system lead to the companion, each off until you turn it on:

- **Open With** — DevTab.Dev in Finder's Open With menu for text and source files. Choosing it is like
  `devtab open` on that file ([Opening one file](open-files.md)).
- **Links** — links of the companion's own scheme, `devtab://file/<path>`, from a terminal, a build's message, a
  document or a web page. A link asks to show a file; it is only a request, so it opens much less than Open With.

Both are on macOS. Neither changes the system's default applications: double-clicking a file opens it where it
opened before.

```text
$ devtab integrate status
Open With   off (`devtab integrate on open-with` turns it on)
  helper      ~/Applications/DevTab.Dev/DevTab.Dev Open.app (not there)
  file types  the default list: txt, text, md, markdown, rst, adoc, log, csv, … (90 in all)
  no extension accepted (.zshrc, LICENSE: the rules of places decide how they open)
  assembled   ~/Library/Application Support/DevTab.Dev/bin/helpers.noindex/DevTab.Dev Open.app
Links       off (`devtab integrate on url` turns them on)
  helper      ~/Applications/DevTab.Dev/DevTab.Dev Link.app (not there)
  outside     a link to a file outside the added projects is refused (outside = refuse)
  others      no other application claims devtab:// links
  assembled   ~/Library/Application Support/DevTab.Dev/bin/helpers.noindex/DevTab.Dev Link.app
No page     start the browser on the page (when_closed = start)
```

`devtab integrate` without anything prints the same. The last line is what happens when no DevTab.Dev page is open:
[The browser and its profile](browser.md#when-the-browser-is-closed).

## Open With

### Turn it on

```text
$ devtab integrate on open-with
Copied the helper ~/Applications/DevTab.Dev/DevTab.Dev Open.app.
Registered it with the system: Finder's Open With lists DevTab.Dev for text and source files; the system's default applications do not change.

Open With   on: Finder's Open With lists DevTab.Dev
  helper      ~/Applications/DevTab.Dev/DevTab.Dev Open.app (there, known to the system)
  ...
To undo: devtab integrate off open-with
```

What is put into the system, and nothing else:

- **A small helper application**, `DevTab.Dev Open.app`, copied from the one that comes with the companion (next to
  `devtabd`, in `helpers.noindex/`) to `~/Applications/DevTab.Dev/`. The folders on the way that did not exist are
  made for it. It shows no window and no Dock icon; it never reads the file — it hands the file's path to the
  companion and lets the browser come forward. If the companion is not running, it asks launchd to start it.
- **Its registration** with the system's list of applications (Launch Services). The helper declares text and source
  files — plain text, source code, scripts, JSON, XML, YAML, Markdown, CSV — as an *alternate* application: Finder
  lists it under Open With, and it never becomes the default for any type.
- **Settings**: `[integration.open_with]` in `config.toml`, and `integration.json` in the state folder, which records
  what was copied, which folders were made and that the helper was registered — so that `off` removes exactly that.

Running `devtab integrate on open-with` again copies the helper anew ("Replaced the helper …"), for example after an
update. On macOS and Windows `devtab init` does that by itself for each helper that is on and is not the build
installed next to `devtabd` ("Copied the helper … again and registered it: it was another build's."); it never places
one that is off. If something that is not the companion's helper is at that place, nothing is touched and the command stops:
"… is not the companion's helper; move it away first" (exit code 3).

### Open a file with it

In Finder: right-click a file → Open With → DevTab.Dev. The file opens as with `devtab open`: on the DevTab.Dev page
you focused last, or the companion starts your browser on the page. It is **editable**, unless the rules of places
make it read-only — a secret, a file that is not UTF-8, on a network volume, or one you cannot write; a file that runs
by itself (`~/.zshrc`, a launch agent) is editable and marked, or read-only after `devtab files policy --executes
read` ([the rules](open-files.md#when-a-file-opens-read-only)). It joins your open files with `open-with` as how it
came (`devtab files list`), and `devtab files forget` takes it back. A file inside a project you added opens as that
project's file.

### Which files it takes

Finder lists DevTab.Dev for every text file. The companion then takes a file only when its type is one you allow:

```sh
devtab integrate on open-with --types md,txt          # only Markdown and plain text
devtab integrate on open-with --types '*'             # any file
devtab integrate on open-with --types default         # the default list again
devtab integrate on open-with --no-extension refuse   # refuse names without an extension
```

- `--types` — file name extensions separated by commas (`md,txt,py`; `.md` and `MD` are read as `md`), `*` for any
  file, or `default`: about ninety text and source extensions (`txt`, `md`, `json`, `yaml`, `toml`, `sh`, `py`, `js`,
  `ts`, `rs`, `go`, `c`, `html`, `css`, `sql`, `diff`, …; `devtab integrate status` names them).
- `--no-extension accept` (the default) or `refuse` — a name without an extension: `.zshrc`, `.gitconfig`, `LICENSE`,
  `Makefile`, `id_rsa` (the leading dot of `.zshrc` does not start an extension). Accepted, such a file opens by the
  rules of places like any other: `id_rsa` read-only as a secret, `.zshrc` editable with its mark.

A binary file and a file above 5 MiB are not opened, whatever its type. The types are kept when you turn Open With
off, for the next `on`.

### Turn it off

```text
$ devtab integrate off open-with
Unregistered the helper ~/Applications/DevTab.Dev/DevTab.Dev Open.app: Finder's Open With no longer lists DevTab.Dev.
Removed ~/Applications/DevTab.Dev/DevTab.Dev Open.app.
Removed the folder ~/Applications/DevTab.Dev (made when it was turned on).
...
To undo: devtab integrate on open-with
```

`off` removes exactly what `on` put there: the registration, the helper, and the folders `on` made, when they are
empty. Something that is not the companion's helper is left in place ("Left … in place: it is not the companion's
helper."). Files already open stay open. When it was off already: "Open With was off: nothing of the companion was in
the system."

## Links

### What a link looks like

A link has one form, and asks only to show a file, at a line and a column counted from 1:

```text
devtab://file/<absolute path, percent-encoded>[?line=N[&column=M]]

devtab://file/Volumes/work/shop/src/main.rs
devtab://file/Volumes/work/shop/src/main.rs?line=42&column=7
devtab://file/opt/notes/My%20Notes.md?line=3
```

A space and other characters a web address cannot hold are percent-encoded, as in a `file://` address. Nothing else
is a link of the companion: no other parameter, no `#`, no `.` or `..` in the path, no column without a line.

### Turn them on

```text
$ devtab integrate on url
Copied the helper ~/Applications/DevTab.Dev/DevTab.Dev Link.app.
Registered it with the system: links devtab://file/… come to the companion, which opens only what the rules of links allow; the system's default applications do not change.
A link opens only files of the added projects; a link to any other file is refused (`--outside confirm` asks you first).
...
To undo: devtab integrate off url
```

This copies and registers a second helper, `DevTab.Dev Link.app` — the same small program, declaring only the
scheme `devtab` and no file types — in the same folder, and records it the same way (`[integration.url]` in
`config.toml`, `integration.json`). `devtab integrate on all` turns on both entries.

Then, for example:

```sh
open 'devtab://file/Volumes/work/shop/src/main.rs?line=42&column=7'
```

From a web page your browser asks first whether to open the link with DevTab.Dev.

### What a link opens

Any web page, message or program can make a link, so a link never opens more than this:

| The link names | What happens |
|---|---|
| a file of a project you added | it opens as that project's file, with the project's class — no question asked, since the page can open it anyway |
| a file already among your open files | it opens as it is there: the mode you gave it stays; the link does not renew its 30 days |
| a secret (`.env`, keys, `~/.ssh`, …) or a file that runs by itself (`~/.zshrc`, launch agents) — also inside a project | nothing opens; the answer is "no such file", the same as for a file that does not exist |
| any other file | refused: "links open only files of the added projects, and … is outside them; `devtab open` or Finder's Open With opens it" |

A link never makes a file writable and runs nothing. At most five links are taken in any ten seconds, counted apart
from your own openings.

**Files outside the projects.** `devtab integrate on url --outside confirm` asks for a link to any other file to be
confirmed in the companion's own window ("Cancel" by default, two minutes), and a confirmed file would open
read-only. This version has no such window, so such a link is refused either way: "the companion has no window to
ask you in, so a link to a file outside the added projects is refused; `devtab open` or Finder's Open With opens it".
Once there is a window, three cancels within ten minutes turn links off until you run `devtab integrate on url`
again. `--outside` is kept when links are turned off.

**Another application.** If another application also claims `devtab://` links, `devtab integrate status` and
`devtab doctor` name it; which one opens a link is then the system's choice.

### Turn them off

```sh
devtab integrate off url     # links no longer come to the companion
devtab integrate off all     # both entries
```

As for Open With: the registration and the helper go, and the folder both helpers share is removed by whichever is
turned off last. A link then opens nothing — your browser or the system says that no application opens it. Files
already open stay open.

## When nothing seems to happen

Open With and links have no terminal to print into. When the browser could not be started, or no page took the file,
the menu bar program shows a notification ([the menu bar](menu-bar.md)). When a file is refused — a type you did not
allow, links turned off, a link to a file outside the projects — nothing appears on the screen. Then:

- `devtab journal` has a line for each opening and each refusal, with its reason (channel `open-with` or `link`; never
  a path or a name);
- `devtab doctor` says whether each helper is there and known to the system, whether links are on, and whether the
  browser, the profile and the extension are found;
- `devtab integrate status` shows the file types and the settings.

| What you see | When | What to do |
|---|---|---|
| "devtab: the assembled helper helpers.noindex/DevTab.Dev Open.app is not next to devtabd …" (exit code 1) | `on` without the helper that comes with the companion | install again (`packaging/install-dev.sh`) |
| "devtab: … is not the companion's helper; move it away first" (3) | something else is at the helper's place | move it away, then `on` again |
| "devtab: the system did not register the helper: …" (1) | Launch Services refused | nothing was left behind; `devtab doctor`, then try again |
| "devtab: --types and --no-extension are settings of open-with, not of url" (1), and the same for `--outside` | a setting given to the other entry | — |
| "devtab: "…" is not a file type: a file name extension (md, txt, py) or *" (1) | `--types` with something that is not an extension | — |
| "devtab: `default` stands alone: it is the default list" (1) | `--types default,md` | — |
| `open with` "on, but the helper is gone from …" in `devtab doctor` | the helper was deleted by hand | `devtab integrate on open-with` puts it back |
| `links` "stopped after three cancels within ten minutes" in `devtab doctor` | three cancels in the companion's window | `devtab integrate on url` |

`packaging/uninstall-dev.sh` runs `devtab integrate off all` before it removes the companion.

More: [docs/security.md](../security.md#finders-open-with) and [Links](../security.md#links); every option:
`devtab help integrate on`, `devtab help integrate off`.
