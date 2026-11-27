# Changes

## Unreleased

- The read-only companion: the supervisor `devtabd`, the Native Messaging relay `devtab-host`, the command line
  `devtab` (`init`, `add`, `remove`, `list`, `status`, `doctor`, `journal`, `install-host`, `start`, `stop`, `about`,
  `completions`), API version 1 with the read methods, pinned `openidea-server` 0.1.44.
- Classes: a project is read-only ("view") or writable ("mine"). New commands: `devtab add --write`,
  `devtab read-only`, `devtab trust [--name] [--read-only | --writable] [--list]`, `devtab untrust`,
  `devtab env capture`, `devtab env show`, `devtab resume-requests`.
- Changed: `devtab add` takes any folder, not only the current one; making a project writable for a folder other than
  the current one asks you to type the folder's name on the terminal and is refused without a terminal.
- Changed: `devtab init` also captures the environment for git hooks from the login shell, offers to trust a folder
  and to add the current repository; `devtab init --yes` asks nothing.
- Changed: `devtab list` shows the class's origin (`terminal`, `dialog`, `location`, `person`) and the trusted folder.
- Changed: `devtab about` names the companion's licence (`FCL-1.0-ALv2`); `--licence` prints it with the server's.
- API (additive, announced in `welcome.methods`): `locations.list`, `project.requestAdd`, `project.requestMine`,
  `project.setView`, `project.remove`, `env.requestCapture`; `project.state.locationName`; `via: person`; event
  `projects.changed`; `project.changed.via`; `confirmation-unavailable.data` (`reason`, `command`). This version has
  no confirmation window: requests that need one answer `confirmation-unavailable` with the command to run instead.
- Changed: `git.status.diskHash` is now the same hash as `file.read.hash` and `git.hunks.diskHash` (SHA-256 of the
  text as `file.read` returns it), not a hash of the file's bytes.
