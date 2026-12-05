# DevTab.Dev's companion started this zsh with ZDOTDIR here, to mark its prompts without changing the person's files
# (crates/devtabd/src/terminal/shell_marks.rs). The person's ZDOTDIR (or none) comes back first, their .zshenv runs,
# then the marks; zsh then reads the person's other start files from their own ZDOTDIR.
__devtab_dir=$ZDOTDIR
if [[ -n ${DEVTAB_SHELL_ZDOTDIR+set} ]]; then
    ZDOTDIR=$DEVTAB_SHELL_ZDOTDIR
    unset DEVTAB_SHELL_ZDOTDIR
else
    unset ZDOTDIR
fi
if [[ -r ${ZDOTDIR:-$HOME}/.zshenv ]]; then
    builtin source ${ZDOTDIR:-$HOME}/.zshenv
fi
if [[ -r $__devtab_dir/devtab.zsh ]]; then
    builtin source $__devtab_dir/devtab.zsh
fi
unset __devtab_dir
