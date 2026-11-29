# The companion's guide

1. [Install and set up](install.md) — the development install, `devtab init`, removing it.
2. [Projects](projects.md) — adding a project, read-only and writable, when you are asked to confirm, what the page
   can ask, removing a project.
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
9. [Local history](history.md) — where the versions come from, what is kept, where and how much, "while I was
   away", restoring a version, deleting the history and excluding paths, every refusal and what to do.

Every command: [../commands.md](../commands.md), or `devtab help <command>`.
