# Harness-1.2 - By shree | One-Command Windows Portable Installer
# Usage: irm https://raw.githubusercontent.com/shreedisale456-prog/Harness-1.2-By-Shree/main/install.ps1 | iex

$ErrorActionPreference = "Stop"

$Repo = "shreedisale456-prog/Harness-1.2-By-Shree"
$AssetName = "Harness-1.2-Win10-x64-Portable.zip"
$DownloadUrl = "https://github.com/$Repo/releases/latest/download/$AssetName"
$InstallDir = Join-Path $env:LOCALAPPDATA "Harness-1.2"
$TempZip = Join-Path $env:TEMP $AssetName

Write-Host "==================================================" -ForegroundColor Cyan
Write-Host "  Harness-1.2 - By shree (Windows x64 Portable)   " -ForegroundColor Cyan
Write-Host "==================================================" -ForegroundColor Cyan
Write-Host "[1/3] Downloading latest release from GitHub..." -ForegroundColor Yellow
Invoke-WebRequest -Uri $DownloadUrl -OutFile $TempZip -UseBasicParsing

Write-Host "[2/3] Extracting to $InstallDir ..." -ForegroundColor Yellow
if (Test-Path $InstallDir) {
    Remove-Item -Path $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
}
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Expand-Archive -Path $TempZip -DestinationPath $InstallDir -Force
Remove-Item -Path $TempZip -Force -ErrorAction SilentlyContinue

Write-Host "[3/3] Creating Desktop shortcut..." -ForegroundColor Yellow
$ShortcutScript = Join-Path $InstallDir "Create-Desktop-Shortcut.ps1"
if (Test-Path $ShortcutScript) {
    & powershell -ExecutionPolicy Bypass -File $ShortcutScript | Out-Null
}

$ExePath = Join-Path $InstallDir "hermes-desktop.exe"
Write-Host ""
Write-Host "Installed successfully!" -ForegroundColor Green
Write-Host "Executable: $ExePath" -ForegroundColor White
Write-Host "Launching Harness-1.2..." -ForegroundColor Cyan
Start-Process -FilePath $ExePath
