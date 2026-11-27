# Trusted folders

A trusted folder is a folder of your projects — `~/work`, `~/self` — in which you do not want to be asked project by
project. A project you add inside it is **writable** at once, from the terminal and from the page's "Add project",
without a window.

```sh
devtab trust ~/work --name Work
devtab trust ~/self --name Self
devtab trust --list
devtab untrust ~/work
```

## What it does, and what it does not

- **Nothing appears by itself.** The companion does not look for repositories in the folder. A project shows on the
  page only after it is added (`devtab add` in its folder, or "Add project" on the page).
- **Any depth.** `~/work/shop`, `~/work/client/a/shop` and a repository inside another one all count as inside.
- **Real folders only.** A project is inside when its real folder (symlinks resolved) lies inside the trusted
  folder's real folder. A symlink in `~/work` that leads to a repository elsewhere does not make that repository
  writable. If the trusted folder itself is moved or replaced by a symlink, it trusts nothing until you run
  `devtab trust` on it again (`devtab trust --list` marks it `LOST`).
- **The rules of a project stay.** Every project inside must still be a git repository on a local volume, outside
  your sensitive folders.
- **The server trusts nothing.** A trusted folder is the companion's own notion; `openidea-server` still runs every
  project in its restricted mode.
- **The page only reads the list.** It shows the folders and their names; it cannot create, change or remove one.

## Names

Each folder has a name the page groups projects by — "Work", "Self". Without `--name`, the name is the folder's own
(`work`). A name has 1 to 40 characters, no control or invisible characters, and two folders cannot share one
(`Work` and `work` are the same name). The name is only a label: which projects are inside is decided by the
folders' paths. Rename with `devtab trust ~/work --name Work`.

## Read-only folders

```sh
devtab trust ~/clients --read-only
```

Projects added inside are added without a window, but read-only. Making a writable folder read-only makes the
projects that were writable only through it read-only at once. `devtab trust ~/clients --writable` makes it writable
again.

A single project can be made read-only too (`devtab read-only`): it then stays read-only even inside a writable
trusted folder, until you run `devtab add --write` in it.

## Removing a folder

`devtab untrust ~/work` (or `devtab untrust Work`) removes the folder. Projects that were writable **only** through
it become read-only; projects you made writable on their own (`devtab add --write`) stay writable. Nothing is
removed from the projects list and nothing in the folder is touched.

## Which folders cannot be trusted

Refused as too broad: `/`, your home folder and every folder above it, `/Users`, `/Volumes` and volume roots, system
folders (`/System`, `/usr`, `/etc`, `/private`, `/Library`, `/Applications`, …), `~/Library`, `~/Desktop`,
`~/Documents`, `~/Downloads`, the companion's state folder, `~/.ssh`, `~/.gnupg`, `~/.config`, `~/.aws`, `~/.kube`.
Name a folder of projects inside them instead (`~/Documents/code` is fine). A folder with more than 50 repositories,
or on a network volume, is trusted with a warning.

## Being asked

Trusting the folder you are in (`cd ~/work && devtab trust .`) asks nothing. Trusting another folder writable asks
you to type its name in your terminal; without a terminal it is refused. `--read-only`, `--name` and `untrust` never
ask.

## The price

A repository you clone into a trusted folder later is writable as soon as it is added — by you or by the page. When
companion versions that commit arrive, a commit runs that repository's hooks, as a commit in your terminal does. Trust
folders of projects you work on, not folders where you collect code to look at.

## What is recorded

The companion's journal (`devtab journal`) records each folder created, changed and removed, each project that
became writable through a folder, and each project that became read-only when a folder was removed — by ids, never
paths or names.
