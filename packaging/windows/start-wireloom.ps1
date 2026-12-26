# WireLoom Windows Quick Launcher
# Starts wireloomd in background (if not already listening) and opens wireloom-ui-iced.

param(
    [string]$NodeName = $env:COMPUTERNAME,
    [ValidateSet("full", "light")]
    [string]$Role = "full",
    [int]$ListenPort = 14900,
    [string]$BindIp = ""
)

$ErrorActionPreference = "Stop"
$Here = $PSScriptRoot
$DaemonExe = Join-Path $Here "wireloomd.exe"
$UiExe = Join-Path $Here "wireloom-ui-iced.exe"

$existing = Get-Process -Name "wireloomd" -ErrorAction SilentlyContinue
if (-not $existing) {
    $daemonArgs = @("--name", $NodeName, "--role", $Role, "--listen-port", "$ListenPort")
    if (-not [string]::IsNullOrWhiteSpace($BindIp)) {
        $daemonArgs += @("--bind-ip", $BindIp)
    }
    Write-Host "Starting wireloomd ($NodeName, role=$Role, port=$ListenPort)..."
    Start-Process -FilePath $DaemonExe -ArgumentList $daemonArgs -WindowStyle Minimized
    Start-Sleep -Milliseconds 600
}

Write-Host "Launching WireLoom Desktop UI (iced 0.14)..."
Start-Process -FilePath $UiExe
