<#
Development install of the companion on Windows for the current user: builds the release binaries (the server is
inside devtabd, built from its pinned source) and copies them into the companion's state folder. It registers
nothing with the Task Scheduler, the browsers or Explorer: `devtab init` and `devtab integrate on open-with|url` do
that, when you run them. No administrator, nothing under HKEY_LOCAL_MACHINE.

  powershell -ExecutionPolicy Bypass -File packaging\install-dev.ps1 [-NoBuild] [-DryRun]

cargo is taken from PATH, else from $env:CARGO_HOME\bin, else from %USERPROFILE%\.cargo\bin.

Writes (all under %USERPROFILE%):
  AppData\Local\DevTab.Dev\bin\{devtabd,devtab-host,devtab,devtab-open}.exe
  AppData\Local\DevTab.Dev\bin\devtab-git.exe, a hard link to devtab.exe (its second name: the git of the server
    inside devtabd, `[server] git`, `devtab server git`)
  AppData\Local\DevTab.Dev\bin\helpers.noindex\DevTab.Dev Open and DevTab.Dev Link (the helper's items of "Open With"
    and of links, not registered)
  AppData\Local\DevTab.Dev\bin\licenses\openidea-server\{LICENSE,NOTICE,THIRD_PARTY_LICENSES.md}
Undo: packaging\uninstall-dev.ps1
#>
param([switch]$NoBuild, [switch]$DryRun)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
if (-not $env:USERPROFILE) { [Console]::Error.WriteLine('install-dev: USERPROFILE is not set'); exit 2 }
$state = Join-Path $env:USERPROFILE 'AppData\Local\DevTab.Dev'
$bin = Join-Path $state 'bin'
$release = Join-Path $root 'target\release'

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
    Run 'cargo run -p xtask -- assemble-apps --release' {
      & $cargo run --locked --quiet --manifest-path (Join-Path $root 'Cargo.toml') -p xtask -- assemble-apps --release
      if ($LASTEXITCODE -ne 0) { throw 'xtask assemble-apps failed' }
    }
  } finally {
    Pop-Location
  }
}
Run "mkdir $bin" { New-Item -ItemType Directory -Force -Path $bin | Out-Null }
foreach ($name in 'devtabd', 'devtab-host', 'devtab', 'devtab-open') {
  Run "copy $name.exe" { Copy-Item -Force (Join-Path $release "$name.exe") (Join-Path $bin "$name.exe") }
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

Write-Output ''
Write-Output "Installed into $bin."
Write-Output "Next, once: $bin\devtab.exe init --extension-id <id of the development extension, from chrome://extensions>"
Write-Output "(Add $bin to your PATH to type devtab instead.)"
Write-Output "Explorer's Open With, when you want it: devtab integrate on open-with"
Write-Output "Links devtab://file/..., when you want them: devtab integrate on url"
