# WireLoom Multi-Platform Deployment & Auto-Update Guide (Arch / Windows x64 / macOS M-Series)

All platforms share the same private WireGuard Caddy distribution server at `http://10.240.0.2:8088`, and all Avalonia 12 clients ship strictly as lean **.NET 11 framework-dependent** packages (zero bundled .NET runtime, zero unused cross-OS native libraries).

---

## 1. Arch Linux (`pacman` GPG-Signed Repo)

- **Tier `v3`** (Ryzen / Intel Haswell+): `[wireloom-v3]`
- **Tier `v2`** (Legacy Surface / Nehalem–Ivy Bridge, strict zero-AVX): `[wireloom-v2]`

Install or upgrade everything including the lean framework-dependent Avalonia client:

```bash
sudo pacman -Syu wireloom-core wireloom-viewer wireloom-ui-avalonia
# Optional additional thin GUI heads:
# sudo pacman -S wireloom-ui-iced wireloom-ui-gtk4 wireloom-ui-gpui wireloom-ui-qt6
```

---

## 2. Windows x86-64 Desktop (7800X3D, .NET 11 Runtime Installed)

### First-Time Install (1 PowerShell Command)

```powershell
irm http://10.240.0.2:8088/releases/install-windows.ps1 | iex
```

What this does automatically:
- Verifies `.NET 11` runtime (`Microsoft.NETCore.App 11.x`)
- Downloads the lean `win-x64` framework-dependent bundle (`wireloomd.exe` + `wireloom-cli.exe` + Avalonia 12 UI) and verifies SHA256 against `manifest.json`
- Installs into `%LOCALAPPDATA%\WireLoom\` (user DB/config in `%APPDATA%\wireloom` is never overwritten)
- Creates Start Menu shortcuts (**WireLoom** and **Update WireLoom**) with silent windowless launch (no black console window)
- Registers `wireloomd.exe` for zero-idle logon auto-start and adds `wireloom`, `wireloom-update`, and `wireloom-cli` to User `PATH`

### Future Updates (1 Command or Start Menu Click)

```powershell
wireloom-update
```
Or click **Start Menu → WireLoom → Update WireLoom**.

---

## 3. macOS Apple Silicon (M3 MacBook, .NET 11 Runtime Installed)

### First-Time Install (1 Terminal Command)

```bash
curl -fsSL http://10.240.0.2:8088/releases/install-macos.sh | bash
```

What this does automatically:
- Verifies Apple Silicon (`arm64`) and `.NET 11` runtime (`Microsoft.NETCore.App 11.x`)
- Downloads the lean `osx-arm64` framework-dependent bundle (`runtimes/osx` only) and verifies SHA256 against `manifest.json`
- Wraps it into a native **`~/Applications/WireLoom.app`** (launchable from Spotlight / Launchpad)
- Installs `~/.local/bin/wireloom-update` and `~/.local/bin/wireloom`
- Installs `~/Library/LaunchAgents/org.wireloom.wireloomd.plist` for zero-idle background `wireloomd`

### Building Native macOS `arm64` Core (`wireloomd` + `wireloom-cli`) Once

Because Apple's macOS SDK cannot be cross-compiled legally on Linux without macOS toolchain headers, build `wireloomd` once natively on the M3 MacBook (takes ~45s):

```bash
git clone https://github.com/tangchicai/wireloom.git
cd wireloom
./packaging/macos/build-macos-core.sh
# Optional: upload the arm64 core binaries to the private Caddy host so future `wireloom-update` includes them too:
# ./packaging/macos/build-macos-core.sh --upload root@10.240.0.2
```

### Future Updates (1 Command)

```bash
wireloom-update
```
(`wireloom-update` automatically preserves your locally built `wireloomd` if the remote release is UI-only, or upgrades both UI and daemon seamlessly once uploaded.)
