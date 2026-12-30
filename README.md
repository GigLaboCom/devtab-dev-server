<p align="center">
  <a href="https://devtab.dev"><img src="packaging/icons/mark-128.svg" width="96" height="96" alt="DevTab.Dev logo"></a>
</p>

<h1 align="center">DevTab.Dev Companion</h1>

<p align="center">
  <b>Your local repositories and a terminal, in the DevTab.Dev extension.</b><br>
  A small, free program for macOS and Linux (Windows as a preview) that runs on your computer, as you.
</p>

<p align="center">
  <a href="https://devtab.dev/docs/companion/install/"><b>Install</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/GigLaboCom/devtab-dev-server/releases/latest">Download</a>
  &nbsp;·&nbsp;
  <a href="https://devtab.dev/docs/companion/">Docs</a>
  &nbsp;·&nbsp;
  Add DevTab.Dev to <a href="https://chromewebstore.google.com/detail/devtabdev/mnfcfkpleneokhfpkimoogljdhighhfn">Chrome</a>, <a href="https://microsoftedge.microsoft.com/addons/detail/lkegjfaeaokdejijbkjlmmmifkmopcll">Edge</a> or <a href="https://addons.mozilla.org/firefox/addon/devtab-dev/">Firefox</a>
  &nbsp;·&nbsp;
  <a href="https://devtab.dev">Website</a>
</p>

<p align="center">
  <img src=".github/readme/projects.webp" width="820" alt="The Projects page: a project's files, a side-by-side diff of a change and its git log">
</p>

## What it gives you

[DevTab.Dev](https://devtab.dev) is an extension for Chrome, Edge and Firefox with 40+ offline developer tools
in every new tab. The companion gives it what a browser cannot reach on its own:

- **Review before you commit.** The [Projects](https://devtab.dev/docs/projects/) page shows your git repositories:
  the files in a real editor, what changed, side-by-side diffs, commits, branches, the git log, blame and a local
  history of every file, with labels you put on its moments. Commit, push, pull and switch branches from the browser.
- **A terminal in a browser tab.** Your login shell, next to your tools and projects.
  [More](https://devtab.dev/docs/terminal/).
- **Safe by design.** It opens no network port, and only the extension can reach it. It sees only the projects you
  add, reads them until you make them writable, never touches `.git` or writes secrets, and keeps a copy of every
  file before changing it. Its only network traffic is your own git's push and fetch, and the daily check for its
  own update ([updates](docs/guide/updates.md)).

## Install

On macOS and Linux, one command installs the latest release and runs `devtab init`:

```sh
curl -fsSL https://devtab.dev/install.sh | sh
```

By hand, on any system:
Download the archive for your system from the [latest release](https://github.com/GigLaboCom/devtab-dev-server/releases/latest)
— macOS (Apple silicon, Intel; signed and notarized), Linux (x86_64, arm64) or the Windows preview (x86_64, not
signed yet) — check it against `SHA256SUMS`, put its programs in place and run:

```sh
devtab init                                # once: starts it at login and lets the extension reach it
cd ~/code/your-project && devtab add       # read-only; devtab add --write for a writable project
devtab doctor                              # if something does not work: what is wrong and how to fix it
devtab uninstall                           # removes it again (macOS, Linux; --purge: your projects list and history too)
```

Every step, for each system: [Install the companion](https://devtab.dev/docs/companion/install/). On Linux, use a
browser from a deb or rpm package, or Firefox from the Snap: the companion is not registered in another Snap browser
or one from Flatpak.

## How the pieces fit

| Repository                                                                 | What it is                                                                                    |
| -------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| [devtab-dev-extension](https://github.com/GigLaboCom/devtab-dev-extension) | The extension: the start page, the tools, Compare code, Projects and Terminal                 |
| **devtab-dev-server** (this one)                                           | The companion: `devtabd` and the `devtab` command, the browser's relay and the menu bar icon |
| [devtab-dev-web](https://github.com/GigLaboCom/devtab-dev-web)             | The website, [devtab.dev](https://devtab.dev), and its backend for accounts, licences and plans |

The extension works without the companion: the tools and Compare code need nothing installed. Only Projects and
Terminal need it.

## Development

Rust (the version in `rust-toolchain.toml`) and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny). The first
build fetches the server's source and takes minutes.

```sh
packaging/install-dev.sh                   # build and install for your user
devtab init --extension-id <id>            # the id of your unpacked extension, from chrome://extensions
script/check                               # what CI runs
```

What the programs are and what the browser can and cannot ask of them: [docs/overview.md](docs/overview.md). Also
[docs/development.md](docs/development.md), [docs/security.md](docs/security.md), [docs/api.md](docs/api.md),
[every command](docs/commands.md) and [the guide](docs/guide/README.md).

The companion runs `openidea-server`, the server of [OpenIDEA](https://github.com/l0ng-ai/openidea) (Apache License
2.0), built from one pinned commit; its licence and notices are in [licenses/openidea-server/](licenses/openidea-server/).
The companion's own watching of project files (crates/devtab-watch) is derived from OpenIDEA's, with changes; the
same licence and notices apply to those files.

## Licence, privacy, support

- **Source available** under the [Fair Core License 1.0, ALv2 Future License](LICENSE.md) (`FCL-1.0-ALv2`), the same
  as the extension: read, build, use and change the code for anything but a competing product; each version becomes
  Apache 2.0 two years after it is published. It is not an open source licence. The name DevTab.Dev is not licensed.
- **Privacy:** what the extension, the companion and the site collect — [devtab.dev/privacy](https://devtab.dev/privacy/).
- **Help:** run `devtab doctor`, see [Troubleshooting](https://devtab.dev/docs/troubleshooting/), and report a problem
  in [Issues](https://github.com/GigLaboCom/devtab-dev-server/issues) — [Support](https://devtab.dev/support/) says
  what to include.
