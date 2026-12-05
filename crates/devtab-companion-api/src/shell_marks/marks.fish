# DevTab.Dev's shell integration for fish: it marks each prompt and each command (OSC 133), so that DevTab.Dev's
# terminal can tell when a command finished and with which exit code. It does nothing outside that terminal
# (TERM_PROGRAM), nothing a second time in one shell, and changes no file.
#   A  a prompt starts    B  it ends, the person types    C  a command starts    D;<code>  it ended with that code
if test "$TERM_PROGRAM" = DevTab.Dev; and not set -q __devtab_marks
    set -g __devtab_marks 1
    function __devtab_prompt_start --on-event fish_prompt
        printf '\e]133;A\a'
        # The prompt's end, after the person's prompt as their files have set it by now.
        if not functions -q __devtab_person_prompt; and functions -q fish_prompt
            functions -c fish_prompt __devtab_person_prompt
            function fish_prompt
                __devtab_person_prompt
                printf '\e]133;B\a'
            end
        end
    end
    function __devtab_preexec --on-event fish_preexec
        printf '\e]133;C\a'
    end
    function __devtab_postexec --on-event fish_postexec
        printf '\e]133;D;%s\a' $status
    end
end
