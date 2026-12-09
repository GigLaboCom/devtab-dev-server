<#
Removes a development install on Windows: takes DevTab.Dev out of Explorer's Open With and stops links devtab://
(`devtab integrate off all`), takes the icon out of the notification area (`devtab menubar off`), stops the
companion, removes the browsers' host registration (`devtab install-host --remove`), deletes the supervisor's task
from the Task Scheduler and then the folder \DevTab.Dev when no task is left in it, and removes the binaries, the tray
program among them (asked to quit first, also when it was started by hand, so that its icon goes with it). The
state (projects, the server's local history, the journal and logs) stays unless -Purge.

  powershell -ExecutionPolicy Bypass -File packaging\uninstall-dev.ps1 [-Purge] [-DryRun]
#>
param([switch]$Purge, [switch]$DryRun)
$ErrorActionPreference = 'Continue'

if (-not $env:USERPROFILE) { Write-Error 'uninstall-dev: USERPROFILE is not set'; exit 2 }
$state = Join-Path $env:USERPROFILE 'AppData\Local\DevTab.Dev'
$bin = Join-Path $state 'bin'
$devtab = Join-Path $bin 'devtab.exe'
$task = '\DevTab.Dev\dev.devtab.companion'
$menubarTask = '\DevTab.Dev\dev.devtab.menubar'

function Run([string]$what, [scriptblock]$action) {
  if ($DryRun) { Write-Output "would run: $what" } else { & $action }
}

if (Test-Path $devtab) {
  Run 'devtab integrate off all' { & $devtab integrate off all }
  Run 'devtab menubar off' { & $devtab menubar off }
  Run 'devtab stop' { & $devtab stop }
  Run 'devtab install-host --remove' { & $devtab install-host --remove }
}
# The tray program that still runs (started by hand, or an install without devtab): asked to quit, its icon with it,
# else ended, so that its file can be removed.
$menubar = Join-Path $bin 'devtab-menubar.exe'
$running = @(Get-Process -Name 'devtab-menubar' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $menubar })
if ($running.Count -gt 0) {
  Run 'devtab-menubar --quit' {
    $quit = Start-Process -FilePath $menubar -ArgumentList '--quit' -Wait -PassThru
    if ($quit.ExitCode -ne 0) {
      Get-Process -Name 'devtab-menubar' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $menubar } |
        ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch { } }
    }
  }
}
# Also without devtab: the tray's Run value and its StartupApproved entry (Task Manager's off).
foreach ($k in 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run',
               'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run') {
  if (Get-ItemProperty -Path $k -Name 'dev.devtab.menubar' -ErrorAction SilentlyContinue) {
    Run "remove dev.devtab.menubar from $k" { Remove-ItemProperty -Path $k -Name 'dev.devtab.menubar' -ErrorAction SilentlyContinue }
  }
}
# Also without devtab (an older install, a half-removed one): the tasks, each ended first.
foreach ($t in $task, $menubarTask) {
  & schtasks.exe /query /tn $t *> $null
  if ($LASTEXITCODE -eq 0) {
    Run "schtasks /end and /delete /tn $t" {
      & schtasks.exe /end /tn $t *> $null
      & schtasks.exe /delete /tn $t /f | Out-Null
    }
  }
}
# The tasks' folder, which schtasks cannot delete: through the Task Scheduler's own COM object, and only when no task
# (hidden ones too) and no folder is left in it.
$scheduler = New-Object -ComObject Schedule.Service
$scheduler.Connect()
$folder = $null
try { $folder = $scheduler.GetFolder('\DevTab.Dev') } catch { }
if ($folder -and $DryRun) {
  Write-Output 'would delete the Task Scheduler folder \DevTab.Dev, once no task is left in it'
} elseif ($folder) {
  if ($folder.GetTasks(1).Count -eq 0 -and $folder.GetFolders(0).Count -eq 0) {
    try {
      $scheduler.GetFolder('\').DeleteFolder('DevTab.Dev', 0)
      Write-Output 'deleted the Task Scheduler folder \DevTab.Dev'
    } catch {
      Write-Output "The Task Scheduler folder \DevTab.Dev is empty but could not be deleted: $($_.Exception.Message)"
    }
  } else {
    Write-Output 'The Task Scheduler folder \DevTab.Dev still holds a task: kept.'
  }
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
