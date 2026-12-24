# Build GetWort on Windows, from nothing, in one command.
#
#   powershell -ExecutionPolicy Bypass -File .\build-windows.ps1
#
# The steps are the ones the CI release job runs (dtolnay/rust-toolchain,
# cargo install tauri-cli, cargo tauri build) with a prerequisite check in
# front of them, because a missing MSVC linker produces an error most people
# cannot act on.
#
# Untested on Windows: it was written where no Windows machine exists.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

function Say($text) { Write-Host "`n$text" -ForegroundColor Cyan }
function Good($text) { Write-Host "  ok    $text" -ForegroundColor Green }
function Bad($text) { Write-Host "  miss  $text" -ForegroundColor Yellow }

function Have($command) {
  return [bool](Get-Command $command -ErrorAction SilentlyContinue)
}

function Winget($id, $extra) {
  if (-not (Have 'winget')) {
    Write-Host "winget is not available. Install $id by hand, then run this again." -ForegroundColor Red
    exit 1
  }
  Write-Host "  installing $id ..." -ForegroundColor DarkGray
  if ($extra) {
    winget install --id $id --accept-package-agreements --accept-source-agreements --override $extra
  } else {
    winget install --id $id --accept-package-agreements --accept-source-agreements
  }
}

# ---------------------------------------------------------------- prerequisites
Say '1/4  checking the toolchain'

if (Have 'node') {
  $nodeVersion = (node --version)
  Good "node $nodeVersion"
} else {
  Bad 'node'
  Winget 'OpenJS.NodeJS.LTS'
  Write-Host '  node was just installed: close this window, open it again, run the script.' -ForegroundColor Yellow
  exit 1
}

# The MSVC linker is what actually fails, and its absence shows up as
# "link.exe not found" three minutes into the build.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasCpp = $false
if (Test-Path $vswhere) {
  $found = & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
  $hasCpp = [bool]$found
}
if ($hasCpp) {
  Good 'Visual Studio C++ build tools'
} else {
  Bad 'Visual Studio C++ build tools (the MSVC linker)'
  Winget 'Microsoft.VisualStudio.2022.BuildTools' '--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
  Write-Host '  build tools were just installed: close this window, open it again, run the script.' -ForegroundColor Yellow
  exit 1
}

if (Have 'cargo') {
  Good "cargo $((cargo --version))"
} else {
  Bad 'rustup / cargo'
  Winget 'Rustlang.Rustup'
  Write-Host '  rust was just installed: close this window, open it again, run the script.' -ForegroundColor Yellow
  exit 1
}

# --------------------------------------------------------------------- the UI
Say '2/4  building the web UI'
npm run build
if ($LASTEXITCODE -ne 0) { throw 'the UI build failed' }
Good 'web/dist is fresh'

# ------------------------------------------------------------------- tauri-cli
Say '3/4  tauri-cli'
if (Have 'cargo-tauri') {
  Good ((cargo tauri --version) -join ' ')
} else {
  cargo install tauri-cli --version '^2' --locked
  if ($LASTEXITCODE -ne 0) { throw 'cargo install tauri-cli failed' }
  Good 'tauri-cli installed'
}

# ------------------------------------------------------------------ the build
Say '4/4  cargo tauri build (this is the slow part: several minutes)'
cargo tauri build
if ($LASTEXITCODE -ne 0) {
  Write-Host "`nThe build failed. Send the FIRST 40 lines of the error, not the last." -ForegroundColor Red
  exit 1
}

Say 'done'
$artifacts = @(
  'target\release\getwort.exe',
  'target\release\bundle\nsis',
  'target\release\bundle\msi'
)
foreach ($item in $artifacts) {
  $path = Join-Path $root $item
  if (Test-Path $path) {
    Get-ChildItem $path -File -Recurse -ErrorAction SilentlyContinue |
      Where-Object { $_.Extension -in '.exe', '.msi' } |
      ForEach-Object { Write-Host ("  {0}  ({1:N1} MB)" -f $_.FullName, ($_.Length / 1MB)) -ForegroundColor Green }
  }
}
Write-Host "`nThe bare target\release\getwort.exe needs no installation. Try it first." -ForegroundColor Cyan
