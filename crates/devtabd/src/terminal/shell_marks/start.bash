# DevTab.Dev's companion started this bash in POSIX mode with ENV naming this file, to mark its prompts without
# changing the person's files (crates/devtabd/src/terminal/shell_marks.rs). First what the person had comes back:
# ENV, POSIX mode off, HISTFILE no longer exported; then the person's files are read as bash reads them; then the
# marks. macOS's own bash (3.2) reads no ENV: it was started with this file as its --rcfile instead, as no login
# shell, and DEVTAB_SHELL_LOGIN says that a login shell was asked for.
if [ -n "${DEVTAB_SHELL_BASH-}" ]; then
    __devtab_login=${DEVTAB_SHELL_LOGIN-}
    builtin unset ENV DEVTAB_SHELL_BASH DEVTAB_SHELL_LOGIN
    if [ -n "${DEVTAB_SHELL_ENV+set}" ]; then
        builtin export ENV="$DEVTAB_SHELL_ENV"
        builtin unset DEVTAB_SHELL_ENV
    fi
    builtin set +o posix
    # POSIX mode turned this on (bash 4.4 and later), and turning the mode off leaves it.
    builtin shopt -u inherit_errexit 2>/dev/null
    if [ -n "${DEVTAB_SHELL_HISTFILE-}" ]; then
        builtin export -n HISTFILE
        builtin unset DEVTAB_SHELL_HISTFILE
    fi
    if [ -n "$__devtab_login" ] || builtin shopt -q login_shell; then
        if [ -r /etc/profile ]; then
            builtin . /etc/profile
        fi
        for __devtab_file in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
            if [ -r "$__devtab_file" ]; then
                builtin . "$__devtab_file"
                break
            fi
        done
    else
        # Where the system's bashrc is depends on how bash was built.
        for __devtab_file in /etc/bash.bashrc /etc/bash/bashrc /etc/bashrc; do
            if [ -r "$__devtab_file" ]; then
                builtin . "$__devtab_file"
                break
            fi
        done
        if [ -r "$HOME/.bashrc" ]; then
            builtin . "$HOME/.bashrc"
        fi
    fi
    builtin unset __devtab_file __devtab_login
fi
