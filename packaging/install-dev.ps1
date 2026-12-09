<#
Development install of the companion on Windows for the current user: builds the release binaries (the server is
inside devtabd, built from its pinned source) and copies them into the companion's state folder. It registers
nothing with the Task Scheduler, the browsers or Explorer: `devtab init` (with the tray icon: `devtab menubar on`)
and `devtab integrate on open-with|url` do that, when you run them. No administrator, nothing under
HKEY_LOCAL_MACHINE.

  powershell -ExecutionPolicy Bypass -File packaging\install-dev.ps1 [-NoBuild] [-NoMenubar] [-DryRun]

A running program cannot be replaced on Windows. A companion that runs is stopped for the copy (`devtab stop` of
this build, so an older install without devtab.exe is stopped too; the supervisor writes run\stopped, so its task
does not start the old one meanwhile) and started again after it (`devtab start`, which takes run\stopped away),
as an installer does with its service. A companion that was stopped before stays stopped. A tray program that runs
is asked to quit before its program is replaced (`devtab-menubar --quit`: its icon goes with it), else the task of an
earlier install is ended; `devtab start` and `devtab menubar on` start the new one (at sign-in its Run value does).

-NoMenubar leaves the tray program out, and takes away the one an earlier install put in bin\: `devtab menubar off`
(its task, its icon, its notifications' name in the registry), then the file.

cargo is taken from PATH, else from $env:CARGO_HOME\bin, else from %USERPROFILE%\.cargo\bin.

Writes (all under %USERPROFILE%):
  AppData\Local\DevTab.Dev\bin\{devtabd,devtab-host,devtab,devtab-open}.exe
  AppData\Local\DevTab.Dev\bin\devtab-menubar.exe (the tray program, started at sign-in by its Run value after `devtab menubar on`),
    unless -NoMenubar
  AppData\Local\DevTab.Dev\bin\devtab-git.exe, a hard link to devtab.exe (its second name: the git of the server
    inside devtabd, `[server] git`, `devtab server git`)
  AppData\Local\DevTab.Dev\bin\helpers.noindex\DevTab.Dev Open and DevTab.Dev Link (the helper's items of "Open With"
    and of links, not registered)
  AppData\Local\DevTab.Dev\bin\licenses\openidea-server\{LICENSE,NOTICE,THIRD_PARTY_LICENSES.md}
Undo: packaging\uninstall-dev.ps1
#>
param([switch]$NoBuild, [switch]$NoMenubar, [switch]$DryRun)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
if (-not $env:USERPROFILE) { [Console]::Error.WriteLine('install-dev: USERPROFILE is not set'); exit 2 }
$state = Join-Path $env:USERPROFILE 'AppData\Local\DevTab.Dev'
$bin = Join-Path $state 'bin'
$release = Join-Path $root 'target\release'
$menubarTask = '\DevTab.Dev\dev.devtab.menubar'
$companionTask = '\DevTab.Dev\dev.devtab.companion'
$devtabd = Join-Path $bin 'devtabd.exe'

function Run([string]$what, [scriptblock]$action) {
  if ($DryRun) { Write-Output "would run: $what" } else { & $action }
}

# Finds cargo in the order of find_cargo in script/lib.sh: on PATH, then in $env:CARGO_HOME\bin, then in
# %USERPROFILE%\.cargo\bin (rustup's default). A window opened before Rust was installed, an install with
# --no-modify-path or a task started with another environment lacks rustup's folder on PATH. The folder found outside
# PATH is put first on this process's PATH, so cargo's subcommands and the toolchain's programs come from the same
# place. Returns cargo's path; without cargo, says what to do on stderr and returns $null.
function Find-Cargo {
  $found = Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($found) { return $found.Source }
  $dirs = @()
  if ($env:CARGO_HOME) { $dirs += Join-Path $env:CARGO_HOME 'bin' }
  $dirs += Join-Path $env:USERPROFILE '.cargo\bin'
  foreach ($dir in $dirs) {
    $cargo = Join-Path $dir 'cargo.exe'
    if (Test-Path -LiteralPath $cargo -PathType Leaf) {
      $env:PATH = "$dir;$env:PATH"
      [Console]::Error.WriteLine("install-dev: cargo is not on PATH; using $cargo")
      return $cargo
    }
  }
  $notIn = if ($env:CARGO_HOME) { "not in $env:CARGO_HOME\bin, " } else { '' }
  [Console]::Error.WriteLine("install-dev: cargo not found: not on PATH, ${notIn}not in %USERPROFILE%\.cargo\bin.")
  [Console]::Error.WriteLine('Install Rust with rustup (https://rustup.rs): the version this repository builds with is in')
  [Console]::Error.WriteLine('rust-toolchain.toml, rustup takes it by itself. If cargo is installed elsewhere, put its folder on PATH or')
  [Console]::Error.WriteLine('set CARGO_HOME to the folder that holds bin\cargo.exe; a window opened before the rustup install does not')
  [Console]::Error.WriteLine('see it on PATH yet: open a new one.')
  return $null
}

if (-not $NoBuild) {
  $cargo = Find-Cargo
  if (-not $cargo) { exit 2 }
  # rustup takes the toolchain from the current folder (rust-toolchain.toml), not from --manifest-path: build from the
  # repository's root, so cargo is the pinned version wherever the script is started from.
  Push-Location $root
  try {
    if ($DryRun) { Write-Output "would use cargo: $cargo ($(& $cargo --version))" }
    Run 'cargo build --locked --release -p devtabd -p devtab-host -p devtab-cli -p devtab-open' {
      & $cargo build --locked --release --manifest-path (Join-Path $root 'Cargo.toml') -p devtabd -p devtab-host -p devtab-cli -p devtab-open
      if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    }
    if (-not $NoMenubar) {
      # A run of its own: GPUI's features must not reach devtabd (Cargo.toml, `default-members`).
      Run 'cargo build --locked --release -p devtab-menubar' {
        & $cargo build --locked --release --manifest-path (Join-Path $root 'Cargo.toml') -p devtab-menubar
        if ($LASTEXITCODE -ne 0) { throw 'cargo build of devtab-menubar failed' }
      }
    }
    Run 'cargo run -p xtask -- assemble-apps --release' {
      & $cargo run --locked --quiet --manifest-path (Join-Path $root 'Cargo.toml') -p xtask -- assemble-apps --release
      if ($LASTEXITCODE -ne 0) { throw 'xtask assemble-apps failed' }
    }
  } finally {
    Pop-Location
  }
}
# Whether the installed companion runs.
function Test-Companion {
  @(Get-Process -Name 'devtabd' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $devtabd }).Count -gt 0
}
# Stops the companion that runs: asked by this build's devtab (the supervisor writes run\stopped, so that its task's
# start of every minute leaves it stopped), else, when it does not stop, its task is ended and then the program.
function Stop-Companion {
  # devtab and schtasks write to stderr when there is nothing to stop: no error of this script's.
  $ErrorActionPreference = 'Continue'
  & (Join-Path $release 'devtab.exe') stop | Out-Null
  Get-Process -Name 'devtabd' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $devtabd } |
    ForEach-Object { $_.WaitForExit(10000) | Out-Null }
  if (-not (Test-Companion)) { return }
  & schtasks.exe /query /tn $companionTask *> $null
  if ($LASTEXITCODE -eq 0) { & schtasks.exe /end /tn $companionTask | Out-Null }
  Get-Process -Name 'devtabd' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $devtabd } |
    ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch { } }
}
# Copies a program into bin\. When the copy fails because the companion now runs (its task started it between the
# look and the copy), the companion is stopped, to be started again at the end, and the copy made once more.
function Copy-Program([string]$name) {
  $to = Join-Path $bin $name
  try {
    Copy-Item -Force (Join-Path $release $name) $to -ErrorAction Stop
  } catch {
    if (-not (Test-Companion)) { throw }
    Stop-Companion
    $script:companionRan = $true
    Copy-Item -Force (Join-Path $release $name) $to
  }
}

Run "mkdir $bin" { New-Item -ItemType Directory -Force -Path $bin | Out-Null }
# The companion that runs is stopped for the copy and started again after it, also when a copy fails; one that was
# stopped before (devtab stop, the tray's Quit: run\stopped) stays stopped.
$companionRan = Test-Companion
if ($companionRan) {
  Run 'devtab stop (the companion runs; it is started again after the copy)' {
    Stop-Companion
    Write-Output 'The companion runs: stopped for the copy, to be started again after it.'
  }
}
try {
  foreach ($name in 'devtabd', 'devtab-host', 'devtab', 'devtab-open') {
    Run "copy $name.exe" { Copy-Program "$name.exe" }
  }
  if ($NoMenubar -and (Test-Path -LiteralPath (Join-Path $bin 'devtab-menubar.exe'))) {
    # The tray program an earlier install put here goes: off through this build's devtab (its task, its icon, its
    # notifications' name in the registry), ended when it was started by hand, then removed.
    $oldMenubar = Join-Path $bin 'devtab-menubar.exe'
    Run 'devtab menubar off; remove devtab-menubar.exe (-NoMenubar over an install with the tray program)' {
      $ErrorActionPreference = 'Continue'
      & (Join-Path $bin 'devtab.exe') menubar off
      Get-Process -Name 'devtab-menubar' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $oldMenubar } |
        ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch { } }
      Remove-Item -Force -LiteralPath $oldMenubar -ErrorAction Stop
    }
  }
  if (-not $NoMenubar) {
    $menubar = Join-Path $bin 'devtab-menubar.exe'
    # The tray program that runs keeps its file in use. Asked to quit, it takes its icon away (the new build finds the
    # program's window; an older build has none: its task is ended, or the program itself when started by hand, and its
    # icon stays until the pointer passes over it).
    function Stop-Tray {
      # schtasks writes to stderr when the task is not there: no error of this script's.
      $ErrorActionPreference = 'Continue'
      $running = @(Get-Process -Name 'devtab-menubar' -ErrorAction SilentlyContinue |
          Where-Object { $_.Path -eq $menubar })
      if ($running.Count -eq 0) { return }
      $quit = Start-Process -FilePath (Join-Path $release 'devtab-menubar.exe') -ArgumentList '--quit' -Wait -PassThru
      if ($quit.ExitCode -eq 0) { return }
      & schtasks.exe /query /tn $menubarTask *> $null
      if ($LASTEXITCODE -eq 0) { & schtasks.exe /end /tn $menubarTask | Out-Null }
      Get-Process -Name 'devtab-menubar' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $menubar } |
        ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch { } }
    }
    Run 'devtab-menubar --quit, if the tray program runs (its icon goes with it); copy devtab-menubar.exe' {
      Stop-Tray
      try {
        Copy-Item -Force (Join-Path $release 'devtab-menubar.exe') $menubar -ErrorAction Stop
      } catch {
        # The task's start of every minute came in between and started the old one again: once more.
        Stop-Tray
        Copy-Item -Force (Join-Path $release 'devtab-menubar.exe') $menubar
      }
    }
  }
  # The server's git goes through devtab, started by this name: a hard link (a symlink needs a right a person does not
  # have by default).
  Run 'hard link devtab-git.exe -> devtab.exe' {
    $git = Join-Path $bin 'devtab-git.exe'
    if (Test-Path $git) { Remove-Item -Force $git }
    New-Item -ItemType HardLink -Path $git -Target (Join-Path $bin 'devtab.exe') | Out-Null
  }
  Run 'copy helpers.noindex' {
    $helpers = Join-Path $bin 'helpers.noindex'
    if (Test-Path $helpers) { Remove-Item -Recurse -Force $helpers }
    New-Item -ItemType Directory -Force -Path $helpers | Out-Null
    foreach ($item in 'DevTab.Dev Open', 'DevTab.Dev Link') {
      Copy-Item -Recurse -Force (Join-Path $release "helpers.noindex\$item") $helpers
    }
  }
  Run 'copy licenses' {
    $licenses = Join-Path $bin 'licenses\openidea-server'
    New-Item -ItemType Directory -Force -Path $licenses | Out-Null
    foreach ($name in 'LICENSE', 'NOTICE', 'THIRD_PARTY_LICENSES.md') {
      Copy-Item -Force (Join-Path $root "licenses\openidea-server\$name") $licenses
    }
  }
} finally {
  if ($companionRan) {
    Run 'devtab start (the companion ran before the copy)' {
      $ErrorActionPreference = 'Continue'
      & (Join-Path $bin 'devtab.exe') start
      if ($LASTEXITCODE -ne 0) {
        [Console]::Error.WriteLine('install-dev: the companion did not start again: devtab doctor says why')
      }
    }
  }
}

Write-Output ''
Write-Output "Installed into $bin."
Write-Output "Next, once: $bin\devtab.exe init --extension-id <id of the development extension, from chrome://extensions>"
Write-Output "(Add $bin to your PATH to type devtab instead.)"
Write-Output "Explorer's Open With, when you want it: devtab integrate on open-with"
Write-Output "Links devtab://file/..., when you want them: devtab integrate on url"
if (-not $NoMenubar) {
  Write-Output 'The tray icon is a step of devtab init. After an update devtab menubar on starts the new one'
  Write-Output '(at the next sign-in its Run value does).'
}
