# Checking for new commits and pulling

In a writable ("mine") project the Projects page can ask your remote for new commits — "Check for new commits" — and
then bring them into your branch — "Pull". The companion never does either on its own: only when you press the
button. In a read-only ("view") project there is neither (`not-mine`).

## Check for new commits (a fetch)

The page asks the remote of your branch's upstream (or the only remote, or `origin`) what it has, with **your own
git** and **your own credentials**, like `git fetch origin` in your terminal. It then shows how far your branch is
behind, and since when it knows ("as of your last fetch, 12:30"; your own fetches in a terminal count too).

**Only where a push may go.** A fetch has no permission of its own: it goes only to a remote you already allowed
this project to push to ([Pushing](push.md), `devtab push-allow`), and only when the remote's fetch address is on the
same host as the push address you allowed (for a remote in a local folder, the same address). Otherwise the page
shows a command instead:

```sh
cd ~/work/shop && devtab push-allow origin     # pushes, and so fetches, to origin are not allowed yet
git -C ~/work/shop fetch origin                # the fetch address is on another host: fetch in a terminal
```

On Windows the commands name the whole path in double quotes (`git -C "C:\Users\you\work\shop" fetch origin`), and
`devtab` goes to the folder with `pushd` instead of `cd`.

**What runs**: git with your credential helper, your ssh agent and `core.sshCommand` — **no hook of the project**
(not even `reference-transaction`), no filter, nothing else a repository's configuration names. Nothing is deleted
(no pruning), no submodule is fetched. As for a push, no question ever reaches the page: a fetch that needs an
answer — a password, a key's passphrase, a host key — stops and names the fetch to run once in your terminal. It may
take at most 2 minutes; Cancel stops it with everything it started. One fetch per project in 10 seconds.

When the project is a folder inside a larger repository, the fetch is that repository's, as `git fetch` in the
project's folder is: how far behind and ahead, the time of the last fetch and the hooks the page shows are read from
the repository's own `.git` above the project.

## Pull (only a fast-forward)

Pull moves your branch to what the last fetch brought — `git merge --ff-only`, without the network. It is offered
only when your branch has no commits of its own that the remote lacks; merging, rebasing and conflicts stay in your
terminal. It runs no hook (`post-merge`, `post-checkout`) and no filter, verifies no signature and makes no stash.
It keeps no copies of the files it writes: Pull goes only when each of them is the committed version, which git
keeps in the commit you were on. Committed secrets (`.env`, keys, test certificates) come in as any file: git writes
what was committed; the page still never edits a secret.

When the project is a folder inside a larger repository, Pull moves the whole working tree, as `git pull` in a
terminal does: the checks below cover every file it writes, also outside the project. The page names only the
project's files and counts the others.

Pull changes nothing, and names the pull to run in your terminal, when:

| Reason | What it means | What to do |
|---|---|---|
| `diverged` | your branch has commits of its own that its upstream does not have | merge or rebase in a terminal (`git pull`) |
| `local-changes` | a file the pull would write is changed, staged, new, ignored or deleted on disk (the page names up to 100 of the project's and counts those outside it) | commit or discard them, then Pull; or pull in a terminal |
| `no-upstream` | the branch has no upstream, or it was never fetched | Check for new commits first, or set the upstream in a terminal |
| `detached` | HEAD is detached | check a branch out |
| `operation` | a merge, rebase, cherry-pick or revert is in progress | finish it in a terminal |
| `filter` | an incoming file goes through a filter of the repository, such as Git LFS, which the companion does not run | pull in a terminal |
| `too-many-files` | more files come than the page handles at once (5000) | pull in a terminal |

Up to date is not an error: Pull says nothing came.

## Errors, and what to do

| Error | What happened | What to do |
|---|---|---|
| `fetch-unavailable` (`not-allowed`) | pushes of this project to this remote are not allowed, and a fetch goes only where a push may | run the command it names (`devtab push-allow …`) in the project's folder |
| `fetch-unavailable` (`address`) | the remote's fetch address is on another host than the push address you allowed | fetch in a terminal |
| `fetch-unavailable` (`no-remote`) | no remote to fetch: none, or several and none is the branch's upstream | `git remote -v`; set the branch's upstream |
| `fetch-failed` (`needs-input`) | git or ssh wanted to ask you something | run the fetch it names once in a terminal |
| `fetch-failed` (`auth`) | the remote did not accept your credentials | fetch once in a terminal to check them |
| `fetch-failed` (`network`) | the remote could not be reached | check the network and the remote's address |
| `fetch-failed` (`timeout`) | the fetch took longer than 2 minutes; it was stopped | fetch from a terminal |
| `fetch-failed` (`other`) | git could not fetch | read its output |
| `pull-unavailable` | see the table above | the command it names |
| `rate-limited` | another git operation runs in the project, or it fetched less than 10 seconds ago | wait a moment |
| `paused` | writing is paused | resume writing |

The journal records the remote's name and how many commits came, or how many commits and files a pull brought —
never an address, a path or git's output.
