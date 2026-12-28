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
# - Installs strictly into %LOCALAPPDATA%\Programs\WireLoom\ and Start Menu\Programs\WireLoom.
#   (Strictly isolated from wireloomd's user data & Ed25519 identity in %LOCALAPPDATA%\wireloom\!)
# - Does NOT modify PATH, registry, shell profiles, or Startup items.
# - Does NOT install wrapper scripts or auto-spawn wireloomd (user starts wireloomd.exe directly, matching Linux).

[CmdletBinding()]
param(
    [string]$RepoBase = "http://10.240.0.2:8088/releases",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$ProgramsRoot = Join-Path $env:LOCALAPPDATA "Programs"
$InstallRoot = Join-Path $ProgramsRoot "WireLoom"
$LegacyMixedDir = Join-Path $env:LOCALAPPDATA "wireloom"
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
    Write-Host "==> WireLoom $TargetVersion is already up to date in $InstallRoot." -ForegroundColor Green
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

    # Stop running WireLoom binaries cleanly before replacing program files (user DB & identity in %LOCALAPPDATA%\wireloom untouched)
    Get-Process -Name "WireLoom.Avalonia", "wireloom-ui-iced", "wireloom-ui-gpui", "wireloom-ui-qt6", "wireloomd", "wireloom-viewer" -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300

    New-Item -ItemType Directory -Force -Path $ProgramsRoot | Out-Null
    if (Test-Path $InstallRoot) {
        Remove-Item -Recurse -Force $InstallRoot
    }
    Move-Item -Path $ExtractDir -Destination $InstallRoot
    Set-Content -Path $VersionFile -Value $TargetVersion -NoNewline

    # One-time safe cleanup of legacy program binaries if an older installer placed them inside %LOCALAPPDATA%\wireloom
    # STRICTLY preserves wireloom.db*, chunks/, ui-state.json, and all user data!
    if ((Test-Path (Join-Path $LegacyMixedDir "WireLoom.Avalonia.exe")) -or (Test-Path (Join-Path $LegacyMixedDir "version.txt"))) {
        Write-Host "==> Migrating away from legacy %LOCALAPPDATA%\WireLoom (preserving all user data & keys)..." -ForegroundColor Cyan
        $LegacyPatterns = @(
            "WireLoom.Avalonia.exe", "WireLoom.Avalonia.dll", "WireLoom.Avalonia.deps.json",
            "WireLoom.Avalonia.runtimeconfig.json", "wireloomd.exe", "wireloom-cli.exe",
            "wireloom-viewer.exe", "version.txt", "*.dll", "*.deps.json", "*.runtimeconfig.json"
        )
        foreach ($pat in $LegacyPatterns) {
            Get-ChildItem -Path $LegacyMixedDir -Filter $pat -File -ErrorAction SilentlyContinue |
                Remove-Item -Force -ErrorAction SilentlyContinue
        }
        foreach ($sub in @("bin", "runtimes")) {
            $subPath = Join-Path $LegacyMixedDir $sub
            if (Test-Path $subPath) {
                Remove-Item -Recurse -Force $subPath -ErrorAction SilentlyContinue
            }
        }
    }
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

$ExtraGuis = @(
    @{ Exe = "wireloom-ui-iced.exe"; Name = "WireLoom (Iced).lnk"; Desc = "WireLoom Iced 0.14 GUI" },
    @{ Exe = "wireloom-ui-gpui.exe"; Name = "WireLoom (GPUI).lnk"; Desc = "WireLoom GPUI 0.3 GUI" },
    @{ Exe = "wireloom-ui-qt6.exe";  Name = "WireLoom (Qt6).lnk";  Desc = "WireLoom Qt 6 QML GUI" }
)
foreach ($g in $ExtraGuis) {
    $exePath = Join-Path $InstallRoot $g.Exe
    if (Test-Path $exePath) {
        $sc = $WshShell.CreateShortcut((Join-Path $StartMenuDir $g.Name))
        $sc.TargetPath = $exePath
        $sc.WorkingDirectory = $InstallRoot
        $sc.Description = $g.Desc
        $sc.Save()
    }
}

$UpdShortcut = $WshShell.CreateShortcut((Join-Path $StartMenuDir "Update WireLoom.lnk"))
$UpdShortcut.TargetPath = "pwsh.exe"
$UpdShortcut.Arguments = "-NoExit -NoProfile -Command `"irm '$RepoBase/install-windows.ps1' | iex`""
$UpdShortcut.WorkingDirectory = $InstallRoot
$UpdShortcut.Description = "Update WireLoom over WireGuard"
$UpdShortcut.Save()

Write-Host ""
Write-Host "WireLoom $TargetVersion installed to $InstallRoot" -ForegroundColor Green
Write-Host "  Data   : $LegacyMixedDir (preserved across all updates)"
Write-Host "  GUI    : $InstallRoot\WireLoom.Avalonia.exe (or Start Menu -> WireLoom)"
Write-Host "  Daemon : $InstallRoot\wireloomd.exe (start manually when needed)"
Write-Host "  Update : irm $RepoBase/install-windows.ps1 | iex"
Write-Host "  Remove : irm $RepoBase/uninstall-windows.ps1 | iex"
