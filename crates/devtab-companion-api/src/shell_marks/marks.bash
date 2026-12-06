# DevTab.Dev's shell integration for bash (3.2 and later): it marks each prompt and each command (OSC 133), so that
# DevTab.Dev's terminal can tell when a command finished and with which exit code. It does nothing outside that
# terminal (TERM_PROGRAM), nothing a second time in one shell, and changes no file.
#   A  a prompt starts    B  it ends, the person types    C  a command starts    D;<code>  it ended with that code
if [ "${TERM_PROGRAM-}" = "DevTab.Dev" ] && [ -z "${__devtab_marks-}" ] && [ -n "${BASH_VERSION-}" ]; then
    __devtab_marks=1
    __devtab_running=
    __devtab_in_prompt=
    # First in PROMPT_COMMAND: the end of the command that ran, with the status it left, and the prompt's start.
    __devtab_prompt_start() {
        local code=$?
        __devtab_in_prompt=1
        if [ -n "$__devtab_running" ]; then
            builtin printf '\033]133;D;%s\007' "$code"
            __devtab_running=
        fi
        builtin printf '\033]133;A\007'
        return "$code"
    }
    # Last: the prompt's end, after whatever built the prompt meanwhile.
    __devtab_prompt_end() {
        local code=$?
        case "$PS1" in
            *'133;B'*) ;;
            *) PS1="$PS1"'\[\033]133;B\007\]' ;;
        esac
        __devtab_in_prompt=
        return "$code"
    }
    if [ "${#PROMPT_COMMAND[@]}" -gt 1 ]; then
        # bash 5.1 and later run every element of an array.
        PROMPT_COMMAND=(__devtab_prompt_start "${PROMPT_COMMAND[@]}" __devtab_prompt_end)
    else
        PROMPT_COMMAND="__devtab_prompt_start${PROMPT_COMMAND:+
$PROMPT_COMMAND}
__devtab_prompt_end"
    fi
    if [ "${BASH_VERSINFO[0]}" -gt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -ge 4 ]; }; then
        # bash 4.4 and later show PS0 once a command is read, before it runs. The subscript of the array that is
        # never set notes that a command runs, and adds nothing to what is shown.
        PS0="${PS0-}"'\033]133;C\007${__devtab_ps0[__devtab_running=1]-}'
    else
        # Older bash: the DEBUG trap, before each command, but not the prompt's own. A trap set before stays, and
        # then commands are not marked.
        __devtab_preexec() {
            [ -n "$__devtab_in_prompt" ] && return
            [ -n "$__devtab_running" ] && return
            [ -n "${COMP_LINE-}" ] && return
            case "$BASH_COMMAND" in __devtab_prompt_start*) return ;; esac
            __devtab_running=1
            builtin printf '\033]133;C\007'
        }
        if [ -z "$(trap -p DEBUG)" ]; then
            trap '__devtab_preexec' DEBUG
        fi
    fi
fi
