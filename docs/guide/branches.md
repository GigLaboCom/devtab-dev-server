# Branches

In a writable ("mine") project the Projects page has a menu of branches: the current branch's name above the last
commit opens it, with a search field, New Branch…, Check for new commits, and the recent, local and remote branches.
From it you can switch to a branch, make one, rename and delete a local branch, and compare a branch with the current
one (that is the [git history](git-history.md), a read). In a read-only ("view") project the menu only lists the
branches (`not-mine` for every change).

Everything here runs **your own git**, guarded like every write of the companion: **no hook of the project runs**
(`post-checkout`, `reference-transaction`), no filter, no fsmonitor, no submodule is touched. Nothing goes to a
remote: deleting a remote's branch, merging and rebasing stay in your terminal.

## What the menu shows

For each local branch: whether it is the current one, the branch it tracks (`origin/main`) and how far it is from it
(commits ahead and behind, as of your last fetch — the companion counts them for the 50 most recently changed
branches that track something), and the time of its last commit. "Recent" are the branches you switched to lately,
newest first, read from HEAD's reflog (your switches in a terminal count too). The companion reads all this from the
repository's own files: nothing runs, also in a read-only project.

## Switching to a branch

Switching to a local branch is `git switch <branch>`. Switching to a remote's branch (`origin/feature`) goes through
a local branch: `feature` is made to track `origin/feature` (`git switch --track -c feature
origin/feature`); when a local `feature` already tracks it, the page just switches to it (it is not moved: pulling is
[Pull](fetch-pull.md)); when a local `feature` tracks something else or nothing, the page asks for another name.

Committed secrets (`.env`, keys, test certificates) are switched as any file: git writes what was committed; the
page still never edits a secret. Your uncommitted changes to files the switch does not touch go along to the new
branch, as in your terminal. Nothing
is ever stashed: when a file the switch would write or delete is changed, staged, new, ignored or deleted on disk,
the switch changes nothing and the page names the files (up to 100; files outside the project, when the project is a
folder of a larger repository, are counted). Commit or discard them, then switch again — or switch in your terminal,
or choose, as in IntelliJ:

- **Smart Checkout** — the companion copies those files into the [local history](history.md) (one group, "Before
  switching main → feature"), stashes exactly those files with its own git, switches, and puts the stash back. When
  something cannot come back — a conflict, or a new file the branch has too — the stash stays, the page names the
  files and gives `git status` for your terminal; git's conflict markers are in the files. Resolve them, then `git
  stash drop`.
- **Force Checkout** — the same copies, then the switch with your changes to those files discarded. They stay in the
  local history: restore them from there. When a copy cannot keep a file (a binary file, a file above 5 MiB, a
  secret such as `.env`, which the local history never holds), the stash is kept instead of dropped, so nothing is
  lost.
- **Don't Checkout** — nothing happens.

A file a filter would change, or too many files, are refused either way. Nothing is stashed without your
choice, and your other changes and stashes are never touched.
The switch keeps no copies in the [local history](history.md): it goes only when every file it writes or deletes
is the committed version, which git keeps in the commit you leave.

## Making, renaming and deleting a branch

- **New Branch…** makes a branch at the current commit, or at another branch's commit (New Branch from 'feature'…);
  the new branch tracks nothing. "Checkout branch" switches to it at once, with the same checks as a switch.
- **Rename…** renames a local branch, the current one too; the branch it tracks stays.
- **Delete** deletes a local branch that is not the current one. A branch whose commits are all in the current branch
  goes at once; one with commits of its own is deleted only after you confirm on the page (the page says how many
  commits would be lost). The page can make it again: the deletion answers the commit the branch was on (Restore).

A branch's name follows git's rules (`git check-ref-format --branch`): no spaces, no `~ ^ : ? * [ \`, no `..`, no
leading `-` or `/`, no trailing `/`, `.` or `.lock`, and so on — the page says which rule a name breaks.

## When the page refuses, and what to do

Each refusal changes nothing and names the same thing to run in your terminal (`branch-unavailable`):

| Reason | What it means | What to do |
|---|---|---|
| `local-changes` | a file the switch would write or delete is changed, staged, new, ignored or deleted on disk | commit or discard those files, then switch; or switch in a terminal |
| `exists` | a local branch already has that name (for a remote's branch: one that does not track it) | choose another name |
| `clash` | the name is a folder of existing branches (`feature` with `feature/x`), or the other way round | choose another name |
| `remote-name` | the name is a remote's branch, such as `origin/main` | choose another name |
| `not-merged` | the branch has commits the current branch does not have | confirm the deletion on the page, or keep the branch |
| `current` | the branch checked out cannot be deleted | switch to another branch first |
| `worktree` | the branch is checked out in another working tree (`git worktree`) | work with it there |
| `operation` | a merge, rebase, cherry-pick or revert is in progress | finish it in a terminal |
| `filter` | a file the switch would write goes through a filter of the repository, such as Git LFS, which the companion does not run | switch in a terminal |
| `too-many-files` | more files change than the page handles at once (5000) | switch in a terminal |
| `not-found` | the branch or commit is not there any more | read the branches again |

Also: `rate-limited` (another git operation runs in the project), `index-locked` (another git holds a lock in the
repository), `paused` (writing is paused), `disk-low` (no room for the copies kept before a switch).

The journal records whether a branch was made and how many files a switch changed, or how many commits a deleted
branch had that the current one did not — never a branch's name or a path.
