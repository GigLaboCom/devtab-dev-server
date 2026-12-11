# Pushing

In a writable ("mine") project the Projects page can push the current branch to its remote — "Commit and Push…",
or Push after a commit. The companion does it with **your own git** and **your own credentials**, the way your
terminal would. In a read-only ("view") project there is no push (`not-mine`).

Pushing is the one thing that takes something off your computer, under your name. With "Check for new commits"
([Checking for new commits and pulling](fetch-pull.md)) it is **the only time the companion uses the network for a
project**: only when the page asks, only to your remote, and only through your git. Nothing is fetched before a push;
the extension itself still sends nothing anywhere. The companion's other use of the network is its own update, which
carries nothing of your projects ([Updates](updates.md)).

## What goes, and where

- **The current branch, to its upstream** — the remote and branch your git tracks for it (`origin/main`).
- **A branch without an upstream** goes to the branch of the same name, and its upstream is set (`--set-upstream`),
  on the remote `branch.<name>.pushRemote` names, else `remote.pushDefault`, else the only remote, else `origin`.
  When none of these chooses a remote, the page tells you (`push-remote-ambiguous`) with a command for the
  terminal; choosing a remote on the page comes in a later version.
- **Never**: a force push in any form, skipping the `pre-push` hook (`--no-verify`), tags, submodules, another
  branch. A detached HEAD has no branch to push (`push-detached`).

Before the push, the page shows what would go: the branch and where it goes, the outgoing commits (at most 100),
whether the upstream will be set. If HEAD, the branch or the remote changed since, nothing is pushed
(`stale-selection`): look again.

## The first push to a remote needs you

The first push of a project to a remote waits for you: the companion's window shows the project, the remote's name,
the host and path of its address, the branch and the number of commits, and the page cannot answer it. **This
version has no window yet**, so the page shows a command instead:

```sh
cd ~/work/shop && devtab push-allow origin
```

Run it, then push again. The page shows the same command when the remote's address has control, invisible or
bidirectional characters, which a window would not show plainly: look at the address first (`git remote -v`); the
command prints it with those characters written out (`\u{202e}`), so that you see what you allowed.

After that the page pushes this project to this remote without asking — until:

- the remote's push address changes (you change it, a file your git configuration includes changes it, or
  `url.<base>.insteadOf` / `pushInsteadOf` sends it elsewhere): a new address asks again;
- the project is made read-only (`devtab read-only`, the page's "read-only", or the trusted folder that made it
  writable is removed with `devtab untrust`), or removed;
- you run `devtab push-forget` in the project's folder (`devtab push-forget origin` for one remote).

The same permission lets the page check for new commits on that remote ([Checking for new commits and
pulling](fetch-pull.md)); forgetting it stops both.

The companion keeps the remote's name and a hash of its address in its configuration — never the address itself,
which may carry a token.

## Credentials, and why nothing ever asks on the page

The push uses your git's credentials and nothing else: its credential helper for `https://` remotes (on macOS
usually the keychain, `osxkeychain`), your ssh agent and `~/.ssh/config` for ssh remotes (agents named by
`IdentityAgent`, such as a password manager's, included). A window of the system — the keychain asking, an agent's
Touch ID — may appear: it is your system's, not the page's.

**No question ever reaches the page**: git is told not to prompt (`GIT_TERMINAL_PROMPT=0`), no askpass program is
used, git gets no input and no terminal. A push that needs an answer — a user name, a password, a key's passphrase,
a host key to confirm — stops with `push-needs-input` and the command to run once in your terminal; after that
(the host key known, the password in the keychain) the page's pushes work.

The page never sees credentials: an address with a user or a password (`https://user:token@host/…`) is shown as
`https://***@host/…` in the output, in every error, and the journal holds no address at all. Your home folder is
shown as `~` there: a remote in a folder of yours, `file://<HOME>/remotes/app.git`, as `file://~/remotes/app.git`.

## What runs

As in your terminal: the `pre-push` hook (with the environment captured from your login shell, like the commit's
hooks — [The environment for git hooks](environment.md)), `core.sshCommand`, the credential helper. The push may take
at most 5 minutes; Cancel stops it with everything it started. The page shows the output as it comes.

## Errors, and what to do

| Error | What happened | What to do |
|---|---|---|
| `confirmation-unavailable` | the first push to this remote needs your permission | run the command it names (`devtab push-allow …`) in the project's folder |
| `confirmation-declined` | you said no in the companion's window (or did not answer in 2 minutes) | push again if you meant to |
| `push-rejected` | the remote branch has commits you do not have | check for new commits and Pull on the page when your branch has no commits of its own; else pull in a terminal (`git pull`); then push again |
| `push-remote-rejected` | the remote refused (a hook of the server, a protected branch), or git failed for another reason | read the output; push from a terminal to see more |
| `push-auth-failed` | the remote did not accept your credentials | push once in a terminal to check them |
| `push-needs-input` | git or ssh wanted to ask you something | run the command it names once in a terminal |
| `push-network` | the remote could not be reached | check the network and the remote's address |
| `push-timeout` | the push took longer than 5 minutes; it was stopped | push from a terminal |
| `push-remote-ambiguous` | no remote can be chosen for a branch without upstream | the command it names: `git push --set-upstream <remote> <branch>` once |
| `push-detached` | HEAD is detached | check a branch out |
| `hook-failed`, `hook-tool-missing` (`pre-push`) | your `pre-push` hook stopped the push | read its output; for a missing tool see [The environment for git hooks](environment.md) |
| `rate-limited` | another git operation runs in the project, or it pushed less than 10 seconds ago | wait a moment |
| `paused` | writing is paused | resume writing |

The companion never undoes a push.
