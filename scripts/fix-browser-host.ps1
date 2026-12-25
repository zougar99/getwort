# Repairs the GetWort browser integration on Windows.
#
#   powershell -ExecutionPolicy Bypass -File scripts\fix-browser-host.ps1
#
# It writes the native-messaging manifest and the four registry keys Firefox,
# Chrome, Chromium and Edge look for, with every add-on id this build answers to.
# Nothing is deleted and no key outside those four is touched.
#
# Not run by anyone on a Windows machine before it was committed: the logic is a
# transcription of `engine/src/native.rs::ensure`, and the app does the same thing
# by itself with `getwort-server --fix-native-host`.

param(
  [string]$Server = "",
  [switch]$WhatIf
)

$ErrorActionPreference = "Stop"
$HostName = "com.getwort.host"
$Ids = @("getwort@zougar99.github.io", "getwort@local")

function Find-Server {
  param([string]$Given)
  if ($Given -and (Test-Path $Given)) { return (Resolve-Path $Given).Path }
  $candidates = @(
    "$env:ProgramFiles\GetWort\getwort-server.exe",
    "${env:ProgramFiles(x86)}\GetWort\getwort-server.exe",
    "$env:LOCALAPPDATA\Programs\GetWort\getwort-server.exe",
    "$env:LOCALAPPDATA\GetWort\getwort-server.exe"
  )
  foreach ($candidate in $candidates) {
    if (Test-Path $candidate) { return (Resolve-Path $candidate).Path }
  }
  $command = Get-Command "getwort-server.exe" -ErrorAction SilentlyContinue
  if ($command) { return $command.Source }
  return $null
}

$server = Find-Server -Given $Server
if (-not $server) {
  Write-Host "getwort-server.exe was not found." -ForegroundColor Red
  Write-Host "Pass its path:  -Server `"C:\path\to\getwort-server.exe`""
  exit 1
}

$dataDir = Join-Path $env:APPDATA "GetWort"
$manifest = Join-Path $dataDir "$HostName.json"
$body = [ordered]@{
  name               = $HostName
  description        = "GetWort engine bridge"
  path               = $server
  type               = "stdio"
  allowed_extensions = $Ids
} | ConvertTo-Json -Depth 4

if ($WhatIf) {
  Write-Host "would write $manifest"
  Write-Host $body
  exit 0
}

if (-not (Test-Path $dataDir)) { New-Item -ItemType Directory -Path $dataDir | Out-Null }
Set-Content -Path $manifest -Value $body -Encoding UTF8
Write-Host "wrote $manifest" -ForegroundColor Green

# Firefox reads the registry, not the folder. /reg:64 keeps a 32-bit shell from
# writing Wow6432Node, where a 64-bit Firefox never looks.
$keys = @(
  "HKCU\Software\Mozilla\NativeMessagingHosts\$HostName",
  "HKCU\Software\Google\Chrome\NativeMessagingHosts\$HostName",
  "HKCU\Software\Chromium\NativeMessagingHosts\$HostName",
  "HKCU\Software\Microsoft\Edge\NativeMessagingHosts\$HostName"
)
foreach ($key in $keys) {
  & reg.exe add "$key" /ve /t REG_SZ /d "$manifest" /f /reg:64 | Out-Null
  if ($LASTEXITCODE -eq 0) {
    Write-Host "registry $key" -ForegroundColor Green
  } else {
    Write-Host "registry $key FAILED (exit $LASTEXITCODE)" -ForegroundColor Red
  }
}

Write-Host ""
Write-Host "Now quit Firefox completely (not just the window) and start it again."
Write-Host "Then check: getwort-server.exe --doctor  ->  problems: none"
