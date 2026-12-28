#Requires -Version 7.0
# WireLoom Windows x64 (.NET 11 Framework-Dependent) Installer & Updater (pwsh)
#
# Install or update (pwsh):
#   irm http://10.240.0.2:8088/releases/install-windows.ps1 | iex
#
# Uninstall cleanly:
#   irm http://10.240.0.2:8088/releases/uninstall-windows.ps1 | iex
#
# Non-invasive design:
# - Installs strictly into %LOCALAPPDATA%\WireLoom\ and Start Menu\Programs\WireLoom.
# - Does NOT modify PATH, registry, shell profiles, or Startup items.
# - Does NOT install wrapper scripts or auto-spawn wireloomd (user starts wireloomd.exe directly, matching Linux).

[CmdletBinding()]
param(
    [string]$RepoBase = "http://10.240.0.2:8088/releases",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$InstallRoot = Join-Path $env:LOCALAPPDATA "WireLoom"
$VersionFile = Join-Path $InstallRoot "version.txt"
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\WireLoom"
$ManifestUrl = "$RepoBase/win-x64/manifest.json"

Write-Host "==> Checking $ManifestUrl ..." -ForegroundColor Cyan
$Manifest = Invoke-RestMethod -Uri $ManifestUrl -TimeoutSec 20
$TargetVersion = [string]$Manifest.version
$ArchiveName = [string]$Manifest.archive
$ExpectedSha = ([string]$Manifest.sha256).ToLowerInvariant()
$ArchiveUrl = "$RepoBase/win-x64/$ArchiveName"

$CurrentVersion = if (Test-Path $VersionFile) { (Get-Content $VersionFile -Raw).Trim() } else { "" }
if (-not $Force -and $CurrentVersion -eq $TargetVersion -and (Test-Path (Join-Path $InstallRoot "WireLoom.Avalonia.exe"))) {
    Write-Host "==> WireLoom $TargetVersion is already up to date." -ForegroundColor Green
    return
}

Write-Host "==> Installing/Updating WireLoom: '$($CurrentVersion ? $CurrentVersion : 'none')' -> '$TargetVersion'" -ForegroundColor Yellow

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("wireloom-install-" + [Guid]::NewGuid().ToString("N"))
$ZipPath = Join-Path $TmpDir $ArchiveName
$ExtractDir = Join-Path $TmpDir "extracted"
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    Invoke-WebRequest -Uri $ArchiveUrl -OutFile $ZipPath -TimeoutSec 120
    $ActualSha = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualSha -ne $ExpectedSha) {
        throw "SHA256 mismatch for $ArchiveName! Expected=$ExpectedSha Actual=$ActualSha"
    }
    Write-Host "==> SHA256 verified: $ActualSha" -ForegroundColor Green

    Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force

    # Stop running WireLoom binaries cleanly before replacing files (user DB/config untouched)
    Get-Process -Name "WireLoom.Avalonia", "wireloomd", "wireloom-viewer" -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300

    if (Test-Path $InstallRoot) {
        Remove-Item -Recurse -Force $InstallRoot
    }
    Move-Item -Path $ExtractDir -Destination $InstallRoot
    Set-Content -Path $VersionFile -Value $TargetVersion -NoNewline
} finally {
    if (Test-Path $TmpDir) {
        Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
    }
}

# Create clean Start Menu shortcuts pointing directly to native executables & pwsh (no wrapper scripts, no Startup items)
New-Item -ItemType Directory -Force -Path $StartMenuDir | Out-Null
$WshShell = New-Object -ComObject WScript.Shell

$AppShortcut = $WshShell.CreateShortcut((Join-Path $StartMenuDir "WireLoom.lnk"))
$AppShortcut.TargetPath = Join-Path $InstallRoot "WireLoom.Avalonia.exe"
$AppShortcut.WorkingDirectory = $InstallRoot
$AppShortcut.Description = "WireLoom Avalonia 12 (.NET 11 Framework-Dependent)"
$AppShortcut.Save()

$UpdShortcut = $WshShell.CreateShortcut((Join-Path $StartMenuDir "Update WireLoom.lnk"))
$UpdShortcut.TargetPath = "pwsh.exe"
$UpdShortcut.Arguments = "-NoExit -NoProfile -Command `"irm '$RepoBase/install-windows.ps1' | iex`""
$UpdShortcut.WorkingDirectory = $InstallRoot
$UpdShortcut.Description = "Update WireLoom over WireGuard"
$UpdShortcut.Save()

Write-Host ""
Write-Host "WireLoom $TargetVersion installed to $InstallRoot" -ForegroundColor Green
Write-Host "  GUI    : $InstallRoot\WireLoom.Avalonia.exe (or Start Menu -> WireLoom)"
Write-Host "  Daemon : $InstallRoot\wireloomd.exe (start manually when needed)"
Write-Host "  Update : irm $RepoBase/install-windows.ps1 | iex"
Write-Host "  Remove : irm $RepoBase/uninstall-windows.ps1 | iex"
