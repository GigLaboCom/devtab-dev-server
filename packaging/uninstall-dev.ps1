<#
Removes a development install on Windows: takes DevTab.Dev out of Explorer's Open With and stops links devtab://
(`devtab integrate off all`), stops the companion, removes the browsers' host registration (`devtab install-host
--remove`), deletes the supervisor's task from the Task Scheduler, and removes the binaries. The state (projects, the
server's local history, the journal and logs) stays unless -Purge.

  powershell -ExecutionPolicy Bypass -File packaging\uninstall-dev.ps1 [-Purge] [-DryRun]
#>
param([switch]$Purge, [switch]$DryRun)
$ErrorActionPreference = 'Continue'

if (-not $env:USERPROFILE) { Write-Error 'uninstall-dev: USERPROFILE is not set'; exit 2 }
$state = Join-Path $env:USERPROFILE 'AppData\Local\DevTab.Dev'
$bin = Join-Path $state 'bin'
$devtab = Join-Path $bin 'devtab.exe'
$task = '\DevTab.Dev\dev.devtab.companion'

function Run([string]$what, [scriptblock]$action) {
  if ($DryRun) { Write-Output "would run: $what" } else { & $action }
}

if (Test-Path $devtab) {
  Run 'devtab integrate off all' { & $devtab integrate off all }
  Run 'devtab stop' { & $devtab stop }
  Run 'devtab install-host --remove' { & $devtab install-host --remove }
}
# Also without devtab (an older install, a half-removed one): the task.
& schtasks.exe /query /tn $task *> $null
if ($LASTEXITCODE -eq 0) {
  Run "schtasks /delete /tn $task /f" { & schtasks.exe /delete /tn $task /f | Out-Null }
}
$agent = Join-Path $state 'agent'
if (Test-Path $agent) { Run "remove $agent" { Remove-Item -Recurse -Force $agent } }
if (Test-Path $bin) { Run "remove $bin" { Remove-Item -Recurse -Force $bin } }
if ($Purge) {
  Run "remove $state" { Remove-Item -Recurse -Force $state }
  Write-Output 'Removed the companion and its state.'
} else {
  Write-Output "Removed the companion. Its state stays in $state (projects, local history, journal);"
  Write-Output 'delete that folder, or run this script with -Purge, to remove it too.'
}
