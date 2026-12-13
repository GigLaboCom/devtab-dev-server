# devtab-watch

The companion's own watching of a project's folder: the system's file events, filtered by the rules of git and the
excludes it is given, coalesced into batches of paths for the supervisor's history. It knows nothing of the history.

`src/watch.rs` and `src/rules.rs` are derived from the file watching of the [OpenIDEA](https://github.com/l0ng-ai/openidea)
server (`crates/ide-vfs/src/`, Apache License 2.0), with changes; each file's header names the commit it was taken
from and what changed. The server's licence and notices, which apply to those files: [licenses/openidea-server/](../../licenses/openidea-server/).
Carrying over upstream's later fixes: "Raising the pinned commit" in [docs/development.md](../../docs/development.md).
