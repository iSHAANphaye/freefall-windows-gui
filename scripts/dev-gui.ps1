<#
.SYNOPSIS
  Build, install, or run a fast local Dev build of Freefall from this checkout.

.DESCRIPTION
  Builds the debug GUI (`freefall-gui.exe`) and CLI client (`freefall-windows.exe`),
  stages them into %LOCALAPPDATA%\FreefallDev\bin, and creates a "Freefall (Dev)"
  Start Menu shortcut whose WorkingDirectory is this repo so the bundled `.venv`
  editable Python brain (`src/freefall/`) runs live without rebuilding an MSI.

  Use `-Hmr` for instant Vite React/CSS hot-reload (`http://localhost:1420`).
  Use `-Launch` to start the installed dev app immediately.
#>
param(
  [switch] $Hmr,
  [switch] $Launch,
  [switch] $Uninstall
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
$DevDir = Join-Path $env:LOCALAPPDATA "FreefallDev"
$DevBin = Join-Path $DevDir "bin"
$Shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Freefall (Dev).lnk"

if ($Uninstall) {
  Get-Process freefall-gui -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$DevDir*" } | Stop-Process -Force
  if (Test-Path -LiteralPath $Shortcut) { Remove-Item -LiteralPath $Shortcut -Force }
  if (Test-Path -LiteralPath $DevDir) { Remove-Item -LiteralPath $DevDir -Recurse -Force }
  Write-Host "Removed Freefall (Dev) from $DevDir and Start Menu."
  exit 0
}

$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:CARGO_TARGET_DIR = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "C:\ft" }
$env:FREEFALL_PYTHON = Join-Path $Root ".venv\Scripts\python.exe"
if (-not (Test-Path -LiteralPath $env:FREEFALL_PYTHON)) {
  throw "Missing dev venv at $env:FREEFALL_PYTHON"
}

$GuiDir = Join-Path $Root "clients\windows-gui"

if ($Hmr) {
  Push-Location -LiteralPath $GuiDir
  try {
    npm run tauri dev -- -- --no-default-features
    if ($LASTEXITCODE -ne 0) { throw "tauri dev failed" }
  } finally {
    Pop-Location
  }
  exit 0
}

Push-Location -LiteralPath $GuiDir
try {
  npm run build
  if ($LASTEXITCODE -ne 0) { throw "npm run build failed" }
} finally {
  Pop-Location
}

cargo build --locked --manifest-path (Join-Path $Root "clients\Cargo.toml") -p freefall-windows --bin freefall-windows
if ($LASTEXITCODE -ne 0) { throw "cargo build freefall-windows failed" }
cargo build --locked --manifest-path (Join-Path $GuiDir "src-tauri\Cargo.toml") --bin freefall-gui
if ($LASTEXITCODE -ne 0) { throw "cargo build freefall-gui failed" }

# Stop an already-running dev build so binaries can be replaced in place.
Get-Process freefall-gui -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$DevDir*" } | Stop-Process -Force
Start-Sleep -Milliseconds 200

New-Item -ItemType Directory -Force -Path $DevBin | Out-Null
Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR "debug\freefall-windows.exe") -Destination $DevBin -Force
Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR "debug\freefall-gui.exe") -Destination $DevBin -Force

$Shell = New-Object -ComObject WScript.Shell
$Link = $Shell.CreateShortcut($Shortcut)
$Link.TargetPath = Join-Path $DevBin "freefall-gui.exe"
$Link.WorkingDirectory = $Root
$Link.Description = "Freefall (Dev build using editable .venv brain)"
$Link.Save()

Write-Host "Installed Freefall (Dev) to $DevBin"
Write-Host "Start Menu shortcut: $Shortcut (WorkingDirectory -> $Root)"

if ($Launch) {
  Start-Process -FilePath (Join-Path $DevBin "freefall-gui.exe") -WorkingDirectory $Root
}
