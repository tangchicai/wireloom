# WireLoom Windows x64 (.NET 11 Framework-Dependent) One-Command Installer & Auto-Updater
#
# First-time install (PowerShell):
#   irm http://10.240.0.2:8088/releases/install-windows.ps1 | iex
#
# Future updates (PowerShell or Start Menu -> "Update WireLoom"):
#   wireloom-update
#
# Optional parameters when invoked as a script file:
#   -RepoBase "http://10.240.0.2:8088/releases" -Force -NoAutoStart

[CmdletBinding()]
param(
    [string]$RepoBase = "http://10.240.0.2:8088/releases",
    [switch]$Force,
    [switch]$NoAutoStart
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

Write-Host "==> WireLoom Windows x64 Installer / Updater (.NET 11 Framework-Dependent)" -ForegroundColor Cyan

# 1. Verify .NET 11 runtime is installed
$dotnetCmd = Get-Command dotnet -ErrorAction SilentlyContinue
if (-not $dotnetCmd) {
    throw "ERROR: 'dotnet' not found in PATH. Please install .NET 11 Desktop Runtime first."
}
$runtimes = (& dotnet --list-runtimes) -join "`n"
if ($runtimes -notmatch "Microsoft\.NETCore\.App 11\.") {
    Write-Warning "Detected runtimes:`n$runtimes"
    throw "ERROR: .NET 11 runtime (Microsoft.NETCore.App 11.x) is required for framework-dependent WireLoom."
}

$InstallRoot = Join-Path $env:LOCALAPPDATA "WireLoom"
$AppDir = Join-Path $InstallRoot "app"
$BinDir = Join-Path $InstallRoot "bin"
$VersionFile = Join-Path $InstallRoot "version.txt"
$ManifestUrl = "$RepoBase/win-x64/manifest.json"

New-Item -ItemType Directory -Force -Path $InstallRoot, $BinDir | Out-Null

# 2. Fetch release manifest
Write-Host "==> Checking $ManifestUrl ..."
$Manifest = Invoke-RestMethod -Uri $ManifestUrl -UseBasicParsing -TimeoutSec 20
$TargetVersion = [string]$Manifest.version
$ArchiveName = [string]$Manifest.archive
$ExpectedSha = ([string]$Manifest.sha256).ToLowerInvariant()
$ArchiveUrl = "$RepoBase/win-x64/$ArchiveName"

$CurrentVersion = if (Test-Path $VersionFile) { (Get-Content $VersionFile -Raw).Trim() } else { "" }
if ((-not $Force) -and ($CurrentVersion -eq $TargetVersion) -and (Test-Path (Join-Path $AppDir "WireLoom.Avalonia.dll"))) {
    Write-Host "==> WireLoom $TargetVersion is already up to date!" -ForegroundColor Green
    exit 0
}

Write-Host "==> Updating WireLoom: '$CurrentVersion' -> '$TargetVersion' ($ArchiveName)" -ForegroundColor Yellow

# 3. Download and verify SHA256
$TmpDir = Join-Path $env:TEMP ("wireloom-update-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null
$ZipPath = Join-Path $TmpDir $ArchiveName
$ExtractDir = Join-Path $TmpDir "extracted"

try {
    Invoke-WebRequest -Uri $ArchiveUrl -OutFile $ZipPath -UseBasicParsing -TimeoutSec 120
    $ActualSha = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualSha -ne $ExpectedSha) {
        throw "SHA256 mismatch for $ArchiveName! Expected=$ExpectedSha Actual=$ActualSha"
    }
    Write-Host "==> SHA256 verified: $ActualSha" -ForegroundColor Green

    Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force

    # 4. Stop running WireLoom processes before swapping binaries (never touches user data/SQLite)
    Get-Process -Name "wireloomd", "wireloom-viewer" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Get-CimInstance Win32_Process -Filter "Name = 'dotnet.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*WireLoom.Avalonia.dll*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 350

    if (Test-Path $AppDir) {
        Remove-Item -Recurse -Force $AppDir
    }
    Move-Item -Path $ExtractDir -Destination $AppDir
    Set-Content -Path $VersionFile -Value $TargetVersion -NoNewline
} finally {
    if (Test-Path $TmpDir) {
        Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
    }
}

# 5. Install hidden launcher (no console window flash!) + CLI shims + self-updater
$VbsLauncher = Join-Path $BinDir "launch-wireloom.vbs"
@'
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
binDir = fso.GetParentFolderName(WScript.ScriptFullName)
appDir = fso.GetParentFolderName(binDir) & "\app"
daemonExe = appDir & "\wireloomd.exe"
If fso.FileExists(daemonExe) Then
    shell.Run """" & daemonExe & """", 0, False
    WScript.Sleep 250
End If
shell.CurrentDirectory = appDir
shell.Run "dotnet """ & appDir & "\WireLoom.Avalonia.dll""", 0, False
'@ | Set-Content -Path $VbsLauncher -Encoding ASCII

$DaemonVbs = Join-Path $BinDir "start-wireloomd.vbs"
@'
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
binDir = fso.GetParentFolderName(WScript.ScriptFullName)
appDir = fso.GetParentFolderName(binDir) & "\app"
daemonExe = appDir & "\wireloomd.exe"
If fso.FileExists(daemonExe) Then
    shell.Run """" & daemonExe & """", 0, False
End If
'@ | Set-Content -Path $DaemonVbs -Encoding ASCII

@"
@echo off
wscript.exe //nologo "$VbsLauncher"
"@ | Set-Content -Path (Join-Path $BinDir "wireloom.cmd") -Encoding ASCII

@"
@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "irm '$RepoBase/install-windows.ps1' | iex"
"@ | Set-Content -Path (Join-Path $BinDir "wireloom-update.cmd") -Encoding ASCII

if (Test-Path (Join-Path $AppDir "wireloom-cli.exe")) {
    @"
@echo off
"$AppDir\wireloom-cli.exe" %*
"@ | Set-Content -Path (Join-Path $BinDir "wireloom-cli.cmd") -Encoding ASCII
}

if (Test-Path (Join-Path $AppDir "wireloom-viewer.exe")) {
    @"
@echo off
"$AppDir\wireloom-viewer.exe" %*
"@ | Set-Content -Path (Join-Path $BinDir "wireloom-viewer.cmd") -Encoding ASCII
}

# 6. Add %LOCALAPPDATA%\WireLoom\bin to User PATH (idempotent)
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$PathParts = @($UserPath -split ';' | Where-Object { $_ -and $_.Trim() -ne "" })
if ($PathParts -notcontains $BinDir) {
    $NewPath = ($PathParts + $BinDir) -join ';'
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    $env:Path = "$BinDir;$env:Path"
}

# 7. Create Start Menu shortcuts + optional logon auto-start for wireloomd
$WshShell = New-Object -ComObject WScript.Shell
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\WireLoom"
New-Item -ItemType Directory -Force -Path $StartMenuDir | Out-Null

$AppShortcut = $WshShell.CreateShortcut((Join-Path $StartMenuDir "WireLoom.lnk"))
$AppShortcut.TargetPath = "wscript.exe"
$AppShortcut.Arguments = "//nologo `"$VbsLauncher`""
$AppShortcut.WorkingDirectory = $AppDir
$AppShortcut.Description = "WireLoom Private Mesh IM & Telemetry"
$AppShortcut.Save()

$UpdShortcut = $WshShell.CreateShortcut((Join-Path $StartMenuDir "Update WireLoom.lnk"))
$UpdShortcut.TargetPath = "powershell.exe"
$UpdShortcut.Arguments = "-NoExit -NoProfile -ExecutionPolicy Bypass -Command `"irm '$RepoBase/install-windows.ps1' | iex`""
$UpdShortcut.WorkingDirectory = $InstallRoot
$UpdShortcut.Description = "Check and install latest WireLoom update over WireGuard"
$UpdShortcut.Save()

if (-not $NoAutoStart -and (Test-Path (Join-Path $AppDir "wireloomd.exe"))) {
    $StartupDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Startup"
    $DaemonShortcut = $WshShell.CreateShortcut((Join-Path $StartupDir "WireLoom Daemon.lnk"))
    $DaemonShortcut.TargetPath = "wscript.exe"
    $DaemonShortcut.Arguments = "//nologo `"$DaemonVbs`""
    $DaemonShortcut.WorkingDirectory = $AppDir
    $DaemonShortcut.Description = "WireLoom Background Daemon (0% idle CPU)"
    $DaemonShortcut.Save()
    Start-Process -FilePath (Join-Path $AppDir "wireloomd.exe") -WindowStyle Hidden
}

Write-Host ""
Write-Host "WireLoom $TargetVersion installed successfully!" -ForegroundColor Green
Write-Host "  Launch : Start Menu -> WireLoom   (or run 'wireloom')"
Write-Host "  Update : Start Menu -> Update WireLoom   (or run 'wireloom-update')"
if (-not (Test-Path (Join-Path $AppDir "wireloomd.exe"))) {
    Write-Warning "Note: This bundle contains the Avalonia UI only; build/copy wireloomd.exe into $AppDir if needed."
}
