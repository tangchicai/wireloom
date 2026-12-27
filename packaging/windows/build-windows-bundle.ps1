# WireLoom Windows Dual-Microarchitecture (x86-64-v3 / x86-64-v2) Release Bundle Builder
#
# Builds:
#   - wireloomd.exe        (Rust Core local daemon, AF_UNIX IPC, WireGuard direct QUIC/UDP)
#   - wireloom-cli.exe     (Headless CLI + offline self-test)
#   - wireloom-viewer.exe  (Standalone native DX12/Vulkan 50Mbps screen share viewer)
#   - wireloom-ui-iced.exe (Cross-platform pure-Rust thin GUI head)
#
# Usage (PowerShell on Windows):
#   .\packaging\windows\build-windows-bundle.ps1 -Tier v3   # Modern Ryzen/Core (AVX2/FMA/BMI2)
#   .\packaging\windows\build-windows-bundle.ps1 -Tier v2   # Legacy Surface (strictly ZERO AVX)

[CmdletBinding()]
param(
    [ValidateSet("v3", "v2")]
    [string]$Tier = "v3",

    [string]$OutDir = "",

    [switch]$SkipSelfTest
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "dist\windows"
} else {
    $OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
}

$CargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
if ($CargoToml -match 'version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    $Version = "0.1.0"
}

$HostTriple = (& rustc -vV | Select-String '^host:').ToString().Split(':')[1].Trim()
$IsMsvc = $HostTriple -like "*msvc*"

# Strictly explicit microarchitecture flags — NEVER target-cpu=native or -march=native!
if ($Tier -eq "v3") {
    $env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
    if ($IsMsvc) {
        $env:CFLAGS = "/arch:AVX2 /O2"
        $env:CXXFLAGS = "/arch:AVX2 /O2"
    } else {
        $env:CFLAGS = "-march=x86-64-v3 -mtune=generic -O2"
        $env:CXXFLAGS = $env:CFLAGS
    }
} else {
    $env:RUSTFLAGS = "-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c"
    if ($IsMsvc) {
        # MSVC x64 default uses SSE2/x64 baseline without AVX/AVX2
        $env:CFLAGS = "/O2"
        $env:CXXFLAGS = "/O2"
    } else {
        $env:CFLAGS = "-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2"
        $env:CXXFLAGS = $env:CFLAGS
    }
}

$TargetDir = Join-Path $RepoRoot "target\windows-$Tier"
$env:CARGO_TARGET_DIR = $TargetDir

Write-Host "==> Building WireLoom $Version for Windows ($HostTriple, tier=x86-64-$Tier)..."
Write-Host "    RUSTFLAGS = $env:RUSTFLAGS"
Write-Host "    CFLAGS    = $env:CFLAGS"

Push-Location $RepoRoot
try {
    & cargo build --release -p wireloom-daemon -p wireloom-cli
    if ($LASTEXITCODE -ne 0) { throw "Core build failed" }

    & cargo build --release --manifest-path clients\viewer\Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw "Viewer build failed" }

    & cargo build --release --manifest-path clients\iced\Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw "iced GUI build failed" }
} finally {
    Pop-Location
}

$RelDir = Join-Path $TargetDir "release"
$BundleName = "wireloom-$Version-windows-x86_64-$Tier"
$StageDir = Join-Path $OutDir $BundleName

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

$Bins = @(
    "wireloomd.exe",
    "wireloom-cli.exe",
    "wireloom-viewer.exe",
    "wireloom-ui-iced.exe"
)
foreach ($b in $Bins) {
    $src = Join-Path $RelDir $b
    if (-not (Test-Path $src)) { throw "Missing expected binary: $src" }
    Copy-Item $src -Destination (Join-Path $StageDir $b)
}

Copy-Item (Join-Path $PSScriptRoot "start-wireloom.ps1") -Destination (Join-Path $StageDir "start-wireloom.ps1")
Copy-Item (Join-Path $RepoRoot "packaging\linux\systemd\wireloomd.env.example") -Destination (Join-Path $StageDir "wireloomd.env.example")
"x86-64-$Tier`n" | Set-Content -NoNewline (Join-Path $StageDir "microarch-tier.txt")

if (-not $SkipSelfTest) {
    Write-Host "==> Running wireloom-cli.exe self-test --json ..."
    & (Join-Path $StageDir "wireloom-cli.exe") self-test --json
    if ($LASTEXITCODE -ne 0) { throw "wireloom-cli self-test failed" }

    Write-Host "==> Running wireloom-viewer.exe --check ..."
    & (Join-Path $StageDir "wireloom-viewer.exe") --check
    if ($LASTEXITCODE -ne 0) { throw "wireloom-viewer --check failed" }
}

$ZipPath = Join-Path $OutDir "$BundleName.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal

$ZipFullPath = (Resolve-Path $ZipPath).Path
$Sha256 = [System.Security.Cryptography.SHA256]::Create()
$Stream = [System.IO.File]::OpenRead($ZipFullPath)
try {
    $HashBytes = $Sha256.ComputeHash($Stream)
} finally {
    $Stream.Dispose()
    $Sha256.Dispose()
}
$Hash = ([System.BitConverter]::ToString($HashBytes) -replace '-', '').ToLowerInvariant()
"$Hash  $(Split-Path -Leaf $ZipPath)" | Set-Content (Join-Path $OutDir "$BundleName.zip.sha256")

Write-Host ""
Write-Host "Windows bundle ready: $ZipPath"
Write-Host "SHA256: $Hash"
