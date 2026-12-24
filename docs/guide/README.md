# The companion's guide

1. [Install and set up](install.md) — one command on macOS and Linux, a release by hand, the development install,
   `devtab init`, removing it with `devtab uninstall`.
2. [Projects](projects.md) — adding a project in the terminal, on the page and from the menu bar, read-only and
   writable, when you are asked to confirm, what the page can ask, removing a project.
3. [Trusted folders](trusted-folders.md) — folders whose projects are writable without asking; names, read-only
   folders, removing a folder.
4. [The environment for git hooks](environment.md) — what is taken from your login shell, and when.
5. [What the companion reads, and what it never does](reads.md).
6. [Writing files](writes.md) — how a save works, what is refused and why, deleting, the copies kept before each
   write and the space they may take.
7. [Committing, rolling back, undoing a commit](committing.md) — what is committed, what the hooks see, every error
   you can meet and what to do.
8. [Pushing](push.md) — what goes and where, the first push to a remote (`devtab push-allow`), credentials and why
   nothing asks on the page, the network, every error and what to do.
9. [Checking for new commits and pulling](fetch-pull.md) — "Check for new commits" only where a push may go, no
   hook, what Pull does (only a fast-forward) and when it refuses, every error and what to do.
10. [Local history](history.md) — where the versions come from, what is kept, where and how much, "while I was
   away", restoring a version, deleting the history and excluding paths, every refusal and what to do.
11. [Opening one file](open-files.md) — `devtab open` for a file outside your projects, how it differs from a project,
   when a file opens read-only and why, files that run by themselves, the list of open files and forgetting, the
   copies kept before each write.
12. [The browser and its profile](browser.md) — how the companion finds the browser and the profile with the
    extension, `devtab browser detect|set|show`, the extension in two profiles, what happens when the browser is
    closed.
13. [Open With and links](open-with.md) — DevTab.Dev in Finder's Open With menu and links `devtab://file/…`: what
    turning them on puts into the system and how `off` takes it back, which files are taken, what a link opens.
14. [Secret files](secrets.md) — which files are secrets (by name only), what the page can and cannot do with one,
    templates such as `.env.example`, adding names of your own and excepting a name (`devtab secrets`), what a change
    does and how to undo it, secrets in other files.
15. [The debug log](logs.md) — what it holds and never holds, reading it (`devtab log tail`), its levels and
    `logging.toml`, `DEVTAB_LOG`, its space, undoing.

16. [Scratches on disk](scratches.md) — where the page keeps its scratches, another folder (`devtab scratch dir`),
    `devtab scratch new [--language]|languages|list|open|path`, the menu bar's New Scratch…, editing one in another editor, deleting and taking one back, the limits.

17. [The menu bar](menu-bar.md) — the companion's icon, what its menu shows and does, the notifications, turning it
    on and off (`devtab menubar`), what it can never do.

18. [The git history](git-history.md) — the log, a commit and its files, two revisions compared (and what a branch did
    since it parted from `main`), blame, the history of a block of lines: what is read, what never runs, the limits.

19. [Branches](branches.md) — the menu of branches: switching to a local or a remote's branch, making, renaming and
    deleting one, what goes along and what is refused, no hook, every refusal and what to do.

20. [The terminal's position](terminal.md) — off, watch only or allowed: what the page can do in each, who switches it
    (`devtab terminal`, the menu bar, the page), why allowing it may be refused, where it is kept, who set it last.

21. [Updates](updates.md) — what the companion asks once a day and who sees it, the modes `auto`, `notify` and `off`,
    the quiet moment, `devtab update` and its commands, the two sources and their order, what is checked before
    anything is installed, the health check and taking a version back, what never updates itself, the known limits.

22. [Browser profiles](profiles.md) — each browser profile has its own projects and scratches: how a profile is known
    and named, where a new folder goes (`--profile`, `devtab profile use`), taking something out of one profile, what an
    update and a version taken back do.

Every command: [../commands.md](../commands.md), or `devtab help <command>`.
