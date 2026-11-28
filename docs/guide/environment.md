# The environment for git hooks

When the Projects page commits in a writable project, the companion runs your git, and git runs the repository's
hooks (`pre-commit`, `commit-msg`, …; see [Committing](committing.md)). Hooks need your tools — `node`, `npx`, linters — on `PATH`. A program started in the background does not have the
`PATH` your terminal has, so the companion takes it from your login shell, once, when you say so.

```sh
devtab env capture   # run the login shell now and keep what is needed
devtab env show      # print what was kept and added
devtab env path-add --project . ~/.nvm/versions/node/v22.12.0/bin   # a folder in front of PATH, this project
devtab env keep --project . NODE_ENV=development                    # a variable, this project
devtab env keep JAVA_HOME                                           # a name taken from your shell, every project
devtab doctor --commit .                                            # run this project's pre-commit hook as a commit would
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

## What git and the hooks get

Exactly this, and nothing else of the companion's environment or of your shell's:

- the captured `PATH` — with the folders you added in front of it (this project's first, then those for every
  project); captured folders that lie inside an added project are dropped;
- the captured `LANG`, `LC_CTYPE`, `GNUPGHOME`, and the names you kept;
- for this project, the variables you set with `devtab env keep --project`;
- set by the companion itself, last, so that nothing above can change them: `HOME`, `USER`, `LOGNAME`, `SHELL`,
  `TMPDIR`, `SSH_AUTH_SOCK` (from the companion's own environment), `GIT_TERMINAL_PROMPT=0`, `GIT_EDITOR=:`,
  `GIT_PAGER=cat`, `SSH_ASKPASS_REQUIRE=never`.

`LC_ALL` is not set. Without a capture, `PATH` is `/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`
and git is `/usr/bin/git`.

## Adding folders and variables

For what your login shell does not give — nvm with an `.nvmrc`, mise without shims, direnv's `.envrc` (the companion
never loads it) — add it yourself:

- `devtab env path-add [--project <PATH|ID>] <folder>` puts a folder in front of `PATH`. A folder inside an added
  project is refused unless you add `--inside-project`: hooks run in the project's folder, and a `PATH` into it runs
  programs from the project's own files.
- `devtab env keep NAME` takes `NAME` from your login shell at every capture (run `devtab env capture` after it);
  `devtab env keep --project <PATH|ID> NAME=VALUE` sets a variable for one project. Values are kept in `config.toml`
  and shown by `devtab env show`: do not keep secrets this way.

Refused, because they change what git runs, where git looks or what a program loads: every `GIT_*` name
(`GIT_CONFIG_COUNT`, `GIT_DIR`, `GIT_SSH_COMMAND`, …), `DYLD_*`, `NODE_OPTIONS`, `BASH_ENV`, `ENV`, `PYTHONSTARTUP`,
`PERL5OPT`, `RUBYOPT`, `XDG_CONFIG_HOME`, `SSH_ASKPASS*`; and the names the companion sets itself (`HOME`, `USER`,
…). `PATH` is changed only with `path-add`.

For a project other than the one of your current folder, you type the project's folder name on the terminal to
confirm; without a terminal the command is refused (another program could run `devtab` too). `--remove` takes a
folder or a name away again.
