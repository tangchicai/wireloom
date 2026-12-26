# WireLoom Windows Dual-Microarchitecture Packaging

Build native Windows release bundles (`wireloomd.exe`, `wireloom-cli.exe`, `wireloom-viewer.exe`, `wireloom-ui-iced.exe`) with explicit microarchitecture tiers (zero `-march=native` / `target-cpu=native`):

```powershell
# Modern desktop / Ryzen 7800X3D / Haswell+ (AVX2 / FMA / BMI2)
.\packaging\windows\build-windows-bundle.ps1 -Tier v3

# Legacy Surface / Nehalem–Ivy Bridge (strictly ZERO AVX / AVX2 / FMA / BMI)
.\packaging\windows\build-windows-bundle.ps1 -Tier v2
```

Artifacts are written to `dist\windows\wireloom-<ver>-windows-x86_64-<tier>.zip` plus `.sha256`.

Unzip and run `.\start-wireloom.ps1` (or start `wireloomd.exe` as a scheduled logon task) — WireLoom automatically binds the active WireGuard interface (e.g. `10.240.0.2:14900`, MTU 1408) and excludes `sing-box`/`Clash` ProxyTun and FakeIP (`198.18.0.0/15`).
