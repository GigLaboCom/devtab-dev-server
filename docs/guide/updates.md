# Updates

A companion installed from a release keeps itself up to date: once a day it asks whether a newer version exists,
downloads it, checks it, and restarts into it when nothing you are doing would be cut off. You can make it only tell
you, or ask nothing at all (`devtab update mode off`). A development install (`packaging/install-dev.sh`) never
updates itself: run the script again.

**The first version with the updater is installed once more, by you.** Versions before it (0.1.0–0.1.2) do not
update themselves; install the next release over them, as the first time: on macOS and Linux with one command,
`curl -fsSL https://devtab.dev/install.sh | sh`, or by hand ([Install and set up](install.md#1-install)). Your
projects, settings and history stay, and from then on it updates itself.

## When it asks, and what goes over the network

- **When:** 5 to 15 minutes after the companion starts (counted while the computer is awake), then once a day: about
  every hour it looks whether a day has passed since a source last answered. A check that fails is tried again about
  an hour later. In the mode `off` it asks nothing unless you do.
- **What a request carries:** nothing about you, your projects or this computer. Every request is a plain `GET` with
  `User-Agent: devtab-companion` — no version, system, channel, install number, cookie or token. The companion
  chooses the version itself. The download's address names the version and the system it is for, as any download
  from a website does.
- **Who sees it:** the release service, or GitHub when the service does not answer (or when you put GitHub first).
  They see your computer's IP address, the time, and that it asks about once a day. That much does leave your
  computer.
- **Who asks:** only the companion (`devtabd`), and `devtab update` when you run it. The extension's page sends
  nothing anywhere for an update; it can only ask the companion (below, [On the page](#on-the-page)).
- Only over https, only to the release service's host and GitHub's (`api.github.com`, `github.com`,
  `objects.githubusercontent.com`, `release-assets.githubusercontent.com`), with the system's trusted certificates.
  `devtab update status` shows which release service this build was given.

## The modes

| Mode | Asks by itself | Downloads and checks | Installs | Tells you |
|---|---|---|---|---|
| `auto` (the default) | once a day | yes | at the quiet moment (below) | once, after it installed; and when a version was taken back |
| `notify` | once a day | yes | when you run `devtab update` or choose "Update to …" in the menu | once per version |
| `off` | never | no, not even when you check | when you run `devtab update` or choose it in the menu | — |

```sh
devtab update mode notify   # only tell me; I install when I choose
devtab update mode off      # ask nothing unless I run devtab update
devtab update mode auto     # back to the default
```

`devtab init` says which mode is in effect and how to change it. The setting is `[update] mode` in `config.toml`;
the companion follows a change within a second. The extension's page cannot change it.

## The quiet moment

In the mode `auto`, a version that is ready waits until all of these hold:

1. no terminal session runs a program (a shell at its prompt does not count; on Windows, a program the shell
   started and that still runs does, also in the background);
2. no git operation the page started runs (a commit, a rollback, a push, a fetch or pull, a change of branches), and
   no confirmation waits for your answer;
3. nothing was typed into the page's terminal sessions, and the page asked to write nothing, for 10 minutes.

Then the companion restarts into the new version. **A restart ends every terminal session**, as any restart of the
companion does: a shell waiting at its prompt is closed. That is why the third condition is there — a shell you type
into between commands is never closed under your fingers by the clock.

While a version waits, `devtab status`, the menu and the page say what it waits for: "waits for 1 busy terminal
session and 10 quiet minutes in the page".

When you ask yourself (`devtab update`, "Restart to Update" in the menu, "Restart to update" on the page), the
10 minutes are not waited for: you are the one asking. A session that runs a program is ended only after you say yes:
`devtab update` asks `[y/N]` (`--yes` answers yes), the page asks in its own window, and the menu's item stays
greyed while something is busy.

## What you see

- **`devtab status`** and **`devtab doctor`**: one line, for example
  `updates    auto · 0.2.1 ready (GitHub), waits for 2 busy terminal sessions`, or `auto · no newer version`,
  `off — run devtab update --check to check`. `doctor` warns when the last check failed, `update-state.json` could not
  be read or a setting was not understood.
- **The menu bar** ([menu-bar.md](menu-bar.md)): "Check for Updates…" (the answer comes as a notification); while a
  newer version is known, "Restart to Update to 0.2.1" (`auto`) or "Update to 0.2.1…" (`notify`, `off`) — greyed with
  the reason while it waits or downloads; the submenu Updates with the three modes and "Prefer GitHub".
- **Notifications:** in `auto`, "DevTab.Dev Companion was updated to 0.2.1." after the restart, and a notice when a
  version was taken back; in `notify`, once per version, that it is ready and how to install it. They come through
  the menu bar program, as the companion's other notifications.
- **The journal** (`devtab journal`): `update-check`, `update-download`, `update-refused`, `update-install`,
  `update-rollback`, `update-setting` — with versions, sizes, sources and reasons, never a path or an address.

### On the page

Settings → Projects & Companion → **Updates** on the DevTab.Dev page: the state in one sentence, **Check now** (at
most once every 5 minutes from the pages), **Restart to update** when a version is ready — the page asks first in
its own window when terminal sessions run programs — and the mode, the channel and the source, read only, each with
the command that changes it. While the companion restarts, the page says "Updating the companion to 0.2.1…" instead
of reconnecting, then "Companion updated to 0.2.1.", or that it was not and which version runs again.

The page can do only that: read the state, ask for a check, and ask for the restart into a version the companion has
already downloaded and checked, once per version. It never chooses a version, an address, a source, a key or a file,
and it cannot change the mode, the channel or the source — a page that could turn updates off could keep the
companion on an old version.

## The commands

```sh
devtab update --check           # ask now; downloads nothing
devtab update --check --json    # the same, for a script
devtab update                   # ask now, download, check and install; asks before ending busy sessions
devtab update --yes             # the same without asking
devtab update status            # mode, channel, source and where each comes from; the last check; what waits
devtab update channel stable    # which versions are offered
devtab update source github     # ask GitHub first
```

| Command | Exit |
|---|---|
| `devtab update --check` | 0 nothing newer, 1 a newer version, 2 the check failed or was refused |
| `devtab update` | 0 installed, or nothing newer; 2 refused, not installed, or taken back |
| `devtab update status` | 0; 4 the companion is not running |
| `devtab update mode`, `channel`, `source` | 0 set; 1 `config.toml` could not be written; 2 not a value it knows; 4 the companion is not running |

`devtab update --check` also works while the companion is stopped: it then asks itself, with the same settings and
the same checks, and writes nothing. `devtab update` waits for the new version to answer (up to three minutes) and
says how it ended. Every command's whole help: [../commands.md](../commands.md#devtab-update).

## The two sources

The same release is served in two places, with the same signed statement for each archive:

- **the release service** — asked first by default;
- **GitHub Releases** of the companion's repository — asked when the service does not answer: no connection, no
  name, a timeout, a server error, too many requests, an answer that is not one, or a version whose signature does not
  verify there.

"Nothing newer" from the first source is an answer: the second is not asked then. `devtab update status` says which
source answered last and why the other was used.

```sh
devtab update source github   # GitHub first, the release service when GitHub does not answer
devtab update source auto     # the default order
```

**`DEVTAB_UPDATE_SOURCE=github`** (or `auto`) takes the place of the setting in the environment the companion runs
with. The companion is started by the system — launchd, `systemd --user` or the Task Scheduler — and does not see the
variables of your shell: an `export` in your shell's profile reaches `devtab update` run in that shell, not the
companion that checks once a day. To make the choice last, use `devtab update source`; `devtab update status` shows
whether the value comes from `env`, `config.toml` or the default.

**A proxy.** The companion does not use the system's proxy settings. If you need a proxy, keep its variable in the
environment the companion captures from your login shell — it is then used for the update too:

```sh
devtab env keep HTTPS_PROXY    # also NO_PROXY, if you set one
devtab env capture
```

`devtab update status` says whether a proxy is used. GitHub is asked without a token: the companion never takes one
from `gh` or your environment. Behind an address many people share, GitHub may answer "too many requests" (it allows
60 an hour without a token); GitHub then counts as not answering.

## What is checked before anything is installed

In this order, the same for both sources:

1. **The signature.** Each archive has a statement — its channel, version, system, format, file name, size and
   sha256 — signed with a key built into the companion. A statement that is not signed by one of those keys is
   refused, from either source. Until the signature checks out, the companion does not even say that a newer version
   exists.
2. **The statement fits:** this system and format; a channel you allow; a version newer than the one running and not
   older than the highest one this installation ever installed itself (so neither source can take you back to an
   older version).
3. **Space:** the disk must hold three times the archive (the archive, its unpacked copy, the old programs).
4. **The download** is held to the statement's size and sha256 as it arrives, in the companion's folder
   (`updates/<version>/`). A file that does not match is fetched from the other source, then refused.
5. **Unpacking** into `versions/<version>/`: only folders, plain files and the one link `bin/devtab-git`; an absolute
   path, `..`, a device or any other link refuses the whole archive.
6. **The programs:** `devtabd --version` and `devtab --version` of the unpacked copy must say the statement's version.
   On macOS every program must also be signed by the same Apple developer team as the one running now.

Only then is the version "ready". A refusal is a line `update-refused` in `devtab journal`, with the reason.

## Installing, the health check, and taking a version back

At the restart the companion hands over to a helper (`devtab update apply`) and stops. The helper:

1. waits until the old companion has ended and checks the archive's sha256 again;
2. keeps a copy of the companion's small settings files (`config.toml`, `terminal.json` and the like), in case the
   new version rewrites them;
3. puts the new programs in the place of the old ones — the old ones are kept as `bin.previous` — and starts the
   companion again through the system's service manager;
4. waits up to **two minutes** for the new version to answer with its server running.

**Healthy:** the menu bar program is restarted on its new file, the helpers of Open With are renewed (as `devtab init`
does), the copies of the settings files and older downloads are removed. `bin.previous` stays until the next update.

**Not healthy:** the old programs and the kept settings files are put back, the old version is started again, and
the new version is **taken back**: it is not installed again by itself. (`profiles.json`, which says what each [browser
profile](profiles.md) shows, stays: a version that does not know it leaves it alone.) `devtab update status` lists it with the
reason (it did not start properly, the system did not restart it, its files could not be put in place, its
installation was interrupted); `devtab update` installs it again only if you ask, and once it runs it is no longer
listed. A later version is offered as usual.

### An older version on a newer one's files

Whichever way an older version comes back — taken back as above, or installed by you — it reads what the newer one
wrote. What it does not know it leaves out, names in `devtab doctor` and leaves in the file, so after the next update
everything is in place. When the unknown word may be a restriction, the older version is the stricter one: a project
with it is listed and not opened, and a trusted folder with it is not trusted, until the companion is updated.

Versions 0.2.0 and 0.3.0 cannot do this yet: they do not use a settings file with a word they do not know. The newer
version writes them none by itself; a setting it added and you changed is one. Set it back before going back to them.

## On each system

| | macOS | Linux | Windows |
|---|---|---|---|
| The companion's folder | `~/Library/Application Support/DevTab.Dev/` | `~/.local/share/devtab/` | `%LOCALAPPDATA%\DevTab.Dev\` |
| How the programs are replaced | the new `bin` folder and the old one exchanged in one step | the same; on a file system that cannot exchange folders, `bin` becomes a link to `versions/<version>/bin`, switched in one step | program by program: each old one renamed aside (`devtab-host.exe.old-0.2.1`), the new one put in its place; the renamed ones are removed once nothing runs them |
| What restarts it | launchd | `systemd --user` (the helper runs in a scope of its own, so the restart does not end it) | the Task Scheduler (the helper leaves the task's job, so ending the task does not end it) |
| Program signatures | each program signed by the same Apple developer team as the running one | none: the statement's signature and the version | none yet: the programs are not code-signed, so the check is the statement's signature and the version |

The browser keeps the old relay (`devtab-host`) running until its connection ends; the page then reconnects and the
browser starts the new one.

## What never updates itself

These installations only tell you what they found (`devtab update --check` still works), once per version, with what
to do. `devtab update status` names the case.

| Case | What it means | What to do |
|---|---|---|
| `development` | a development build (`packaging/install-dev.sh`, `cargo run`) | build and install the new version yourself (run the script again) |
| `not-this-install` | the programs do not run from the companion's own `bin` folder (a package, a copy elsewhere) | install the new version the way you installed this one |
| `not-writable` | the companion's folder or its `bin` cannot be written | make it writable again (`devtab doctor` names it), then `devtab update` |
| `no-service-manager` | the companion was started by hand, not by launchd, `systemd --user` or the Task Scheduler — nothing would start the new one | `devtab init` (it starts the companion as a service), then `devtab update` |
| `not-signed` (macOS) | the running programs are signed by no Apple developer team, so no new program can be held to one | download the new version and install it yourself |

A build may also not check at all: one without update keys, without the update's addresses, with an address that is
not one, or for a system no release is built for. `devtab status` then says "Updates: none in this build" and why.

## Turning it off

```sh
devtab update mode off
```

From then on the companion asks nothing by itself; `devtab update --check` and `devtab update` still work when you
run them. `devtab update mode auto` turns it on again. A companion that stays on an old version keeps the problems
that newer versions fix.

## Known limits

- Versions before the updater (0.1.0–0.1.2) do not update themselves.
- Only the channel `stable` has versions. `devtab update channel beta` is accepted and offers the same versions until
  a beta is published.
- The system's proxy settings are not used, only a proxy kept by `devtab env capture` (above).
- On Windows each program is missing for a moment while it is replaced, and the programs are not code-signed yet:
  the check there is the statement's signature and the version.
- On a Linux file system that cannot exchange folders, `bin` is missing for a moment at the first update, while the
  folder becomes a link.
- A version whose installation was interrupted (the computer turned off, the helper ended) is finished one way or the
  other at the next start, and is not installed again by itself.
- If the helper itself dies and the new version cannot start, nothing takes it back: by hand, move `bin` aside,
  rename `bin.previous` to `bin`, and run `bin/devtab start` from the companion's folder.
- After the health check the companion does not keep watching the new version; a notice about a waiting version is
  not repeated after a week.

## Where it is kept

In the companion's folder: `[update]` in `config.toml` (the mode, channel and source you set — only once you set
one), `update-state.json` (the last check and its source, the version waiting, the highest version installed, the
versions taken back), `updates/<version>/` (the download, until it is installed), `versions/` and `bin.previous` (the
programs of the version before). The journal has a line for each check, download, refusal, installation, rollback
and change of a setting.

## Undo

`devtab update mode off` stops the checks. A version installed stays installed: to go back, run `devtab update mode
off` first, then install the older release yourself: by hand, or, for 0.2.0 and later, with that release's own script
(`…/releases/download/v<version>/install.sh`, [Install and set up](install.md#one-command-macos-linux)). The updater
never installs an older version itself, but would offer the newer one again.

Versions 0.1.x have no updater, and they do not read a `config.toml` with the sections `[update]` or `[history]`: they
start without your projects. To go back to one of them, do not set the mode: run `devtab stop`, delete from
`config.toml` the sections `[update]`, `[history]` and `[history.projects.…]` that are there, each from its name to the
next section, and then install the older release by hand.
