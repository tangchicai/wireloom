#Requires -Version 7.0
# WireLoom Windows Uninstaller (pwsh)
# Completely undoes every modification made by install-windows.ps1 (including any legacy artifacts).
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

$InstallRoot = Join-Path $env:LOCALAPPDATA "WireLoom"
$LegacyBinDir = Join-Path $InstallRoot "bin"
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
    $Filtered = @($Parts | Where-Object { $_ -ne $LegacyBinDir })
    if ($Filtered.Count -ne $Parts.Count) {
        [Environment]::SetEnvironmentVariable("Path", ($Filtered -join ';'), "User")
        Write-Host "  Cleaned legacy PATH entry: $LegacyBinDir"
    }
}

if (Test-Path $InstallRoot) {
    Remove-Item -Recurse -Force $InstallRoot
    Write-Host "  Removed: $InstallRoot"
}

if ($PurgeData) {
    foreach ($dataDir in @(
        (Join-Path $env:APPDATA "wireloom"),
        (Join-Path $env:LOCALAPPDATA "wireloom")
    )) {
        if (Test-Path $dataDir) {
            Remove-Item -Recurse -Force $dataDir
            Write-Host "  Purged user data: $dataDir"
        }
    }
}

Write-Host ""
Write-Host "WireLoom has been completely uninstalled." -ForegroundColor Green
