# Projects

The Projects page shows only the projects you added. Nothing appears by itself — not even repositories inside a
trusted folder. With several browser profiles, each shows its own ([Browser profiles](profiles.md)).

## Read-only and writable

Each project has a class:

| Class | What the page can do |
|---|---|
| **view** (read-only) | read: the tree, files (secrets such as `.env` too, read-only), search, status, diffs, history |
| **mine** (writable) | the same, and save, create and rename files ([Writing files](writes.md)) — never secrets or `.git`, a copy kept before each write — and commit, roll back and undo a commit ([Committing](committing.md)) — a commit runs the repository's hooks — and push the current branch to its remote ([Pushing](push.md)) |

`devtab list` shows each project's class and how it got it:

| `via` | Meaning |
|---|---|
| `terminal` | you ran `devtab add` (read-only) or `devtab add --write` (writable) |
| `dialog` | you chose the folder in the window the page asked for (read-only) |
| `location` | it lies in a [trusted folder](trusted-folders.md): writable, or read-only when the folder is |
| `person` | you made it read-only (`devtab read-only`); a trusted folder does not make it writable again |

## Add

```sh
cd ~/code/app
devtab add            # read-only
devtab add --write    # writable (also makes an added project writable)
```

`devtab add` takes the current folder, or a folder you name (`devtab add packages/ui`, `devtab add ~/code/other`).
Inside a writable [trusted folder](trusted-folders.md) a project is added writable without `--write`. The command says
which browser profile the project went to; `--profile` names one, or several ([Browser profiles](profiles.md)).

The folder must be a git repository — a `.git` folder, or a worktree whose main repository is added (and writable,
before the worktree can be) — on a local volume, and not your home folder, a folder above it, a folder inside
`~/Library`, `~/.ssh`, `~/.gnupg`, `~/.config`, `~/.aws`, `~/.kube`, or a system folder.

## Add without a terminal

- **On the page:** Choose a folder… opens your system's window to choose a folder. Choose the project's folder — the one
  with `.git` in it — and it is on the page at once, read-only (writable inside a writable trusted folder), in the browser
  profile of that page.
- **In the menu bar:** Add Project… opens the same window. With several browser profiles it is a submenu, Add Project To,
  with the profiles' names; the one marked is where `devtab add` would put the folder ([The menu bar](menu-bar.md)).

The rules are those of `devtab add` above. A folder that cannot be a project is refused with the reason and nothing
changes; a folder that is a project already stays as it is, and joins the profile if it was not there. `devtab remove`
undoes it.

The window is shown by the companion's menu bar program, not by the page: the page never names a folder and does not see
the path of the one you choose. One window is open at a time, for as long as you like; if you close the page meanwhile, the
folder still goes to its profile and a notification says so. Closing the window without a folder counts as a "no"
([below](#what-the-page-can-ask)). When the menu bar program is not running (`devtab menubar on` starts it), or the system
has no such window, the page shows the command for a terminal instead.

## When you are asked to confirm

Making a project writable needs nothing more when you run the command **in the project's folder** (or in a folder
above the project but below your home folder), or when the project lies in a writable trusted folder. For any other
folder, `devtab add --write` asks you to type the folder's name:

```text
$ devtab add --write ~/code/other
The command line asks to make a project writable.
  Folder:         ~/code/other
  Name:           other
  ...
Type other to confirm, or press Enter to cancel:
```

Without a terminal (a script, a tool that runs `devtab` for you) it is refused, and the message names the command
to run instead. The reason: another program on your machine can run `devtab` too; typing the name in your own
terminal is what says it is you. Your home folder as the current folder does not count as "the project's folder".

Adding read-only, making read-only and removing never ask.

## What the page can ask

The page cannot add a project or make it writable on its own. It can **ask**:

- **Choose a folder:** the system's window, in which you choose ([above](#add-without-a-terminal)).
- **Add project** (with a folder's path): inside a trusted folder it is added at once (writable, or read-only in a
  read-only folder). Elsewhere it needs a confirmation in the companion's own window — which this version does not have
  yet, so the page shows you the command instead (`cd <folder> && devtab add`). For a folder inside another added project, or
  one whose `.git` is a file, the window is needed even inside a trusted folder.
- **Make writable**: at once inside a writable trusted folder (unless you made the project read-only); otherwise the
  window, or the command (`cd <folder> && devtab add --write`).
- **Make read-only** and **Remove**: at once. Remove takes the project out of the page's own browser profile; it leaves
  the companion when no other profile has it.
- **Add a project another browser profile has**: at once, with the class it has.

Whatever the reason the page's "Add project" with a path is refused — no such folder, not a repository, not allowed — it gets
the same answer, so that it cannot learn which folders exist on your machine.

When the window of a confirmation comes, it is drawn by the companion, not by the page, and the page has no way to answer
it. Cancel is the default; a window not answered in two minutes is a "no". After a "no", the page cannot ask about the
same folder for 30 seconds; after three "no"s in ten minutes, the page's requests are refused until you run
`devtab resume-requests`.

Closing the window to choose a folder is not a "no": you can open it again at once. Only after you closed it five times in
ten minutes does the page have to wait.

## Make read-only, list, remove

```sh
devtab read-only               # in the project's folder, or: devtab read-only p_abcdefgh23
devtab list
devtab remove                  # in the project's folder
devtab remove p_abcdefgh23
devtab remove --profile Work   # out of one browser profile only
```

Removing a project touches nothing in its folder. Its local history stays, and adding the same folder again gives it
its old id back, so the history is found again (the time in between is a gap in it). `devtab history purge` deletes
the history, of a removed project too ([Local history](history.md)). The server's index of the project's names (what
completion and navigation by name read, `server-home/data/index/<key>/`) is deleted with the project, once the
server closed it; adding the folder again builds it anew.

## States

`devtab list` shows each project's state: `open`, `missing` (the folder moved or is gone; add it again from its new
place) or `error` (see `devtab doctor`).
