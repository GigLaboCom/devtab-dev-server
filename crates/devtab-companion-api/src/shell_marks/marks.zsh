# DevTab.Dev's shell integration for zsh: it marks each prompt and each command (OSC 133), so that DevTab.Dev's
# terminal can tell when a command finished and with which exit code. It does nothing outside that terminal
# (TERM_PROGRAM), nothing a second time in one shell, and changes no file.
#   A  a prompt starts    B  it ends, the person types    C  a command starts    D;<code>  it ended with that code
if [[ ${TERM_PROGRAM-} == DevTab.Dev && -z ${__devtab_marks-} ]]; then
    typeset -g __devtab_marks=1 __devtab_running=
    # The end of the command that ran (every hook sees the status it left), the prompt's start, and its end at the
    # end of the prompt as it is by now.
    __devtab_precmd() {
        local code=$?
        # Last again, after a hook added since, so that the next prompt ends with the mark too. (On the first
        # prompt a hook of the person's that runs after ours and sets PS1 anew drops the mark of that prompt.)
        [[ ${precmd_functions[-1]} == __devtab_precmd ]] ||
            precmd_functions=(${precmd_functions:#__devtab_precmd} __devtab_precmd)
        if [[ -n $__devtab_running ]]; then
            builtin printf '\e]133;D;%s\a' $code
            __devtab_running=
        fi
        builtin printf '\e]133;A\a'
        [[ $PS1 == *'133;B'* ]] || PS1+=$'%{\e]133;B\a%}'
        return $code
    }
    __devtab_preexec() {
        __devtab_running=1
        builtin printf '\e]133;C\a'
    }
    # At the first prompt, once the person's files have put their own hooks in place: ours last, so that a prompt
    # built by theirs still ends with the mark.
    __devtab_install() {
        precmd_functions=(${precmd_functions:#__devtab_install} __devtab_precmd)
        __devtab_precmd
    }
    typeset -ga precmd_functions preexec_functions
    precmd_functions+=(__devtab_install)
    preexec_functions+=(__devtab_preexec)
fi
