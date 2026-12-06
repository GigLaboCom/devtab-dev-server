# DevTab.Dev's companion started this fish with its folder first in XDG_DATA_DIRS, to mark its prompts without
# changing the person's files (crates/devtabd/src/terminal/shell_marks.rs). The person's XDG_DATA_DIRS (or none)
# comes back first, then the marks.
if set -q DEVTAB_SHELL_FISH
    set -e DEVTAB_SHELL_FISH
    if set -q DEVTAB_SHELL_XDG_DATA_DIRS
        set -gx XDG_DATA_DIRS $DEVTAB_SHELL_XDG_DATA_DIRS
        set -e DEVTAB_SHELL_XDG_DATA_DIRS
    else
        set -e XDG_DATA_DIRS
    end
end
