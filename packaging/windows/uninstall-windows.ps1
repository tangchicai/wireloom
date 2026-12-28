#Requires -Version 7.0
# WireLoom Windows Uninstaller (pwsh)
# Completely undoes every modification made by install-windows.ps1 (including any legacy artifacts),
# while strictly preserving user identity & database in %LOCALAPPDATA%\wireloom unless -PurgeData is passed.
#
# Usage:
#   irm http://10.240.0.2:8088/releases/uninstall-windows.ps1 | iex
#
# Optional: pass -PurgeData when run locally to also remove user database & config in %APPDATA%\wireloom / %LOCALAPPDATA%\wireloom.

[CmdletBinding()]
param(
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"

$InstallRoot = Join-Path $env:LOCALAPPDATA "Programs\WireLoom"
$LegacyDataDir = Join-Path $env:LOCALAPPDATA "wireloom"
$LegacyBinDir = Join-Path $env:LOCALAPPDATA "WireLoom\bin"
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\WireLoom"
$LegacyStartupLink = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Startup\WireLoom Daemon.lnk"

Write-Host "==> Stopping running WireLoom processes..." -ForegroundColor Cyan
Get-Process -Name "WireLoom.Avalonia", "wireloomd", "wireloom-viewer" -ErrorAction SilentlyContinue |
    Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

if (Test-Path $StartMenuDir) {
    Remove-Item -Recurse -Force $StartMenuDir
    Write-Host "  Removed: $StartMenuDir"
}

if (Test-Path $LegacyStartupLink) {
    Remove-Item -Force $LegacyStartupLink
    Write-Host "  Removed legacy startup entry: $LegacyStartupLink"
}

# Clean up any legacy PATH entry if an older installer version added %LOCALAPPDATA%\WireLoom\bin
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($UserPath) {
    $Parts = @($UserPath -split ';' | Where-Object { $_ -and $_.Trim() -ne "" })
    $Filtered = @($Parts | Where-Object { $_ -ine $LegacyBinDir })
    if ($Filtered.Count -ne $Parts.Count) {
        [Environment]::SetEnvironmentVariable("Path", ($Filtered -join ';'), "User")
        Write-Host "  Cleaned legacy PATH entry: $LegacyBinDir"
    }
}

if (Test-Path $InstallRoot) {
    Remove-Item -Recurse -Force $InstallRoot
    Write-Host "  Removed: $InstallRoot"
}

# Clean only legacy program binaries if an older installer mixed them into %LOCALAPPDATA%\wireloom
# NEVER wipe the directory itself without -PurgeData (it holds wireloom.db & Ed25519 keys!).
if (-not $PurgeData -and ((Test-Path (Join-Path $LegacyDataDir "WireLoom.Avalonia.exe")) -or (Test-Path (Join-Path $LegacyDataDir "version.txt")))) {
    $LegacyPatterns = @(
        "WireLoom.Avalonia.exe", "WireLoom.Avalonia.dll", "WireLoom.Avalonia.deps.json",
        "WireLoom.Avalonia.runtimeconfig.json", "wireloomd.exe", "wireloom-cli.exe",
        "wireloom-viewer.exe", "version.txt", "*.dll", "*.deps.json", "*.runtimeconfig.json"
    )
    foreach ($pat in $LegacyPatterns) {
        Get-ChildItem -Path $LegacyDataDir -Filter $pat -File -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
    }
    foreach ($sub in @("bin", "runtimes")) {
        $subPath = Join-Path $LegacyDataDir $sub
        if (Test-Path $subPath) {
            Remove-Item -Recurse -Force $subPath -ErrorAction SilentlyContinue
        }
    }
    Write-Host "  Cleaned legacy binaries in $LegacyDataDir (preserved user database & keys)"
}

if ($PurgeData) {
    foreach ($dataDir in @(
        (Join-Path $env:APPDATA "wireloom"),
        $LegacyDataDir
    )) {
        if (Test-Path $dataDir) {
            Remove-Item -Recurse -Force $dataDir
            Write-Host "  Purged user data: $dataDir"
        }
    }
}

Write-Host ""
Write-Host "WireLoom has been completely uninstalled." -ForegroundColor Green
if (-not $PurgeData) {
    Write-Host "User data & identity preserved in: $LegacyDataDir" -ForegroundColor DarkGray
}
