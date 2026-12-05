# DevTab.Dev's shell integration for PowerShell: it marks each prompt and each command (OSC 133), so that DevTab.Dev's
# terminal can tell when a command finished and with which exit code. It does nothing outside that terminal
# (TERM_PROGRAM), nothing a second time in one session, and changes no file.
#   A  a prompt starts    B  it ends, the person types    C  a command starts (with PSReadLine)    D;<code>  it ended
if ($env:TERM_PROGRAM -eq 'DevTab.Dev' -and -not (Test-Path variable:global:__devtab_marks)) {
    $global:__devtab_marks = $true
    $global:__devtab_running = $false
    $global:__devtab_first = $true
    $global:__devtab_enter = $false
    $global:__devtab_person_prompt = $function:prompt
    function global:prompt {
        $ok = $?
        $code = $global:LASTEXITCODE
        $esc = [char]27
        $bel = [char]7
        $marks = ''
        # With PSReadLine, after a command that ran; without it, after every prompt but the first.
        if ($global:__devtab_running -or (-not $global:__devtab_enter -and -not $global:__devtab_first)) {
            $exit = if ($ok) { 0 } elseif ($code -is [int] -and $code -ne 0) { $code } else { 1 }
            $marks += "$esc]133;D;$exit$bel"
        }
        $global:__devtab_running = $false
        $global:__devtab_first = $false
        $marks += "$esc]133;A$bel"
        $shown = if ($global:__devtab_person_prompt) { & $global:__devtab_person_prompt } else { "PS $($executionContext.SessionState.Path.CurrentLocation)> " }
        $global:LASTEXITCODE = $code
        return "$marks$shown$esc]133;B$bel"
    }
    if (Get-Module PSReadLine) {
        Set-PSReadLineKeyHandler -Chord Enter -ScriptBlock {
            [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
            $global:__devtab_running = $true
            [Console]::Write("$([char]27)]133;C$([char]7)")
        }
        $global:__devtab_enter = $true
    }
}
