# Projects

The Projects page shows only the projects you added. Nothing appears by itself.

## Add

```sh
cd ~/code/app
devtab add
```

A project is added from inside it: `devtab add` takes the current folder, or a folder inside it
(`devtab add packages/ui`). It must be a git repository — a `.git` folder, or a worktree whose main repository is
added — on a local volume, and not your home folder, a folder above it, a folder inside `~/Library`, `~/.ssh`,
`~/.gnupg`, `~/.config`, `~/.aws`, `~/.kube`, or a system folder.

The project is added as **view**: the page can read it and nothing else. Writing comes in a later version, with its
own command.

## List, remove

```sh
devtab list
devtab remove            # in the project's folder
devtab remove p_abcdefgh23
```

Removing a project touches nothing in its folder. Its local history stays, and adding the same folder again gives it
its old id back, so the history is found again.

## States

`devtab list` shows each project's state: `open`, `missing` (the folder moved or is gone; add it again from its new
place) or `error` (see `devtab doctor`).
