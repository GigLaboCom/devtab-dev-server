# Browser profiles

You may use the DevTab.Dev extension in several browser profiles — "Work" and "Home", or two browsers. One companion
serves them all, and each profile has **its own projects and scratches**: a folder added in one does not appear in the
other.

It keeps things apart for you; it does not guard them. Every profile is yours, on your machine, and the companion
believes what a page says about itself. What belongs to a folder stays with the folder and is the same in every profile
that has it: read-only or writable, the permission to push, the [trusted folder](trusted-folders.md) it lies in, its
[local history](history.md). The [terminal's position](terminal.md) is one for all.

## How a profile is known

When a page connects it names a number of its own installation, made by the extension, and the browser it runs in
(Chrome, Edge, Firefox and so on). The companion keeps which numbers are which profile, and never looks into the browser
for it: it knows neither the browser's name of the profile nor your account.

- **The first profile** gets everything there is, and nothing is asked.
- **After an update from a version without profiles** every profile the companion had seen keeps everything it showed.
  From then on, what you add in one stays there.
- **A new profile, when there are others:** its page asks whether it is new (it starts empty) or continues as one of
  them (it shows the same, for example after the extension was installed again). Until you answer it lists nothing. An
  extension older than this cannot ask: its profile gets everything, as before.

A profile is named as its browser until you name it, `Chrome`, or `Chrome-3f2a` when there is a `Chrome` already. One
made before the companion knew browsers is `DevTabDev-` and four characters, and keeps that name until you change it, in
the page's settings or in the terminal:

```sh
devtab profile list
devtab profile rename DevTabDev-3f2a Work
```

```text
b_k3m9x2a7qp  Work                  Chrome        3 projects     5 scratches  connected
b_2c5p7r9tvx  Home                  Firefox       1 projects     0 scratches  4 h ago
(a folder added without --profile goes to Work: active last; `devtab profile use` chooses one)
```

The third column is the browser: two when one browser continues as the profile of another, `-` until the page has said
it (an extension that cannot say it yet is known only in Firefox and, from Edge's store, in Edge).

A name given in the terminal reaches an open page at once and a closed one when it connects next; of two names the
later counts. Two profiles may have the same name; a command then needs the id.

## Where a new folder goes

What a page adds goes to its own profile, also when you choose the folder in the window the page asked for
([Projects](projects.md#add-without-a-terminal)). From the terminal, the menu bar and [Open With](open-with.md) it is, in
this order:

1. the profile named with `--profile`, by name or id — `devtab add` takes it more than once;
2. the one chosen with `devtab profile use`;
3. the one whose page was active last.

```sh
cd ~/code/app
devtab add                               # says which profile it went to
devtab add --profile Work --profile Home # in both
devtab scratch new --profile Home
devtab profile use Work                  # from now on to Work; --none undoes it
```

The menu bar's Add Project… uses the same order and shows it: with several profiles it is a submenu of them, the one that
would be used marked, and you may choose another.

An open page of the profile shows the folder at once. A folder another profile has already is not added twice: it joins
with the same id, class and history. The page offers the folders of your other profiles by itself, and takes one
without asking.

`devtab list` and `devtab scratch list` show everything the companion has and name the profiles of each;
`devtab scratch list --profile Work` shows one's.

A file of a project opened with `devtab open` or Open With, and a scratch, go to a page of a profile that has the
project or the scratch. When no such page is open, the companion starts the browser for one of those profiles where it
can tell which it is ([The browser and its profile](browser.md)). A file of no project opens in the page used last, as
before. `--profile` of `devtab browser set` is something else: the folder of a profile in the browser's data, for
starting it.

## Taking something out of a profile

Removing a project on the page, or deleting a scratch there, takes it out of **that profile only** while another
profile has it. When it was the last, the project leaves the companion and the scratch is deleted (kept in `.deleted/`,
as always).

```sh
devtab remove --profile Work   # out of Work; the others keep it
devtab remove                  # out of every profile
```

After an update every profile has everything. To empty one of what the others have as well:

```sh
devtab profile clear Home
```

It removes nothing from the companion. What only this profile has stays in it, and the command names it. Do this also
for a profile you no longer use — one of an extension you removed, say: while it holds a project or a scratch, removing
it in your own profile leaves it in the companion. A scratch taken out of a profile cannot be put back into it yet.

## The terminal

A shell opened on the page is seen by the profile it was opened in; `devtab terminal status` shows them all, and a
program started with `devtab run` is seen by every profile. The limits — how many sessions, how many scratches — are
the companion's, for all profiles together.

## Where it is kept

In `profiles.json` in the companion's state folder (0600): the profiles with their ids, names, installation numbers and
the browser of each, the ids of their projects and scratches and when a page of each was last connected; never a path,
and nothing leaves your machine. Projects and scratches themselves are kept as before, so a version of the companion
without profiles still reads them: after going back to one, everything is shown everywhere again, and nothing is lost.
When you update again, each profile has what it had; what was added meanwhile goes to the profile of `devtab profile
use`, or to every one.

If `profiles.json` cannot be read, or a newer version of the companion wrote it, the pages list nothing and show an
error instead — a short list could be taken for deleted scratches — and the file is left as it is. `devtab doctor` says
so. Put the file right, or move it away, then `devtab stop` and `devtab start`: without the file every profile has
everything again.
