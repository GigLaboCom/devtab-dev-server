# The environment for git hooks

Later companion versions commit with git, and git runs the repository's hooks (`pre-commit`, `commit-msg`, …).
Hooks need your tools — `node`, `npx`, linters — on `PATH`. A program started in the background does not have the
`PATH` your terminal has, so the companion takes it from your login shell, once, when you say so.

```sh
devtab env capture   # run the login shell now and keep what is needed
devtab env show      # print what was kept
```

`devtab init` captures it too.

## What happens

The companion runs your login shell (`$SHELL`, or your account's shell) as `-ilc`, in your **home folder** — not in
the folder where you typed the command, because version managers read the current folder's settings — with its input
closed. It gives it 10 seconds; a shell that does not finish is stopped together with everything it started.

From what the shell prints, only these are kept:

- `PATH`, without empty or relative entries (hooks run in the project's folder and would otherwise find programs
  among the project's files);
- `LANG`, `LC_CTYPE`, `GNUPGHOME`.

The first `git` on that `PATH` is remembered. Everything else — tokens and keys often live in shell startup files —
is dropped at once: it is never stored and never logged. The values kept are in the companion's `config.toml`;
`devtab env show` and the Projects page (the list of `PATH` folders) show them.

## When to capture again

After you change your shell's startup files, or install a tool the hooks need, run `devtab env capture` again. The
page can ask for the same ("capture again"); that runs your shell on the page's request, so it needs the companion's
window — which this version does not have yet; the page then shows the command.

Version managers that put a fixed folder on `PATH` (Homebrew, rustup, shims of mise, asdf, pyenv, rbenv) work as in
your terminal. nvm without shims gives the default version at the time of the capture.
