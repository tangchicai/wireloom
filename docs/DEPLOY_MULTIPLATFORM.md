# WireLoom Multi-Platform Deployment & Update Guide (Arch / Windows x64 / macOS M-Series)

All platforms share the private WireGuard Caddy server (`http://10.240.0.2:8088`), ship strictly as **.NET 11 framework-dependent** RID-specific builds (`-r linux-x64` / `-r win-x64` / `-r osx-arm64`, `--no-self-contained`, `-p:DebugType=None -p:DebugSymbols=false -p:UseAppHost=true`), and follow the exact same non-invasive model:
- No launcher/wrapper scripts
- No auto-start entries (`Startup` / `LaunchAgents`) or shell profile (`~/.zshrc` / `PATH`) mutations
- `wireloomd` is started by the user directly on every platform
- Every installer has a matching uninstaller that completely reverses all installation changes

---

## 1. Arch Linux (`pacman` GPG-Signed Repo)

`wireloom-ui-avalonia` publishes natively with `-r linux-x64 --no-self-contained -p:DebugType=None -p:DebugSymbols=false` and symlinks `/usr/bin/wireloom-ui-avalonia -> /usr/lib/wireloom-avalonia/WireLoom.Avalonia`.

```bash
sudo pacman -Syu wireloom-core wireloom-viewer wireloom-ui-avalonia
```

---

## 2. Windows x86-64 Desktop (7800X3D, `pwsh` + `.NET 11` Runtime)

- **Install or Update (`pwsh`)**:
  ```powershell
  irm http://10.240.0.2:8088/releases/install-windows.ps1 | iex
  ```
- **Uninstall (completely reverses installation)**:
  ```powershell
  irm http://10.240.0.2:8088/releases/uninstall-windows.ps1 | iex
  ```
- Installs into `%LOCALAPPDATA%\Programs\WireLoom\` (`WireLoom.Avalonia.exe`, `wireloomd.exe`, `wireloom-cli.exe`, `wireloom-viewer.exe`) and Start Menu `WireLoom` shortcuts (GUI + `pwsh` updater), strictly isolated from user data & Ed25519 keys in `%LOCALAPPDATA%\wireloom\`. No `PATH` edits, no Startup items, no wrapper scripts.

---

## 3. macOS Apple Silicon (M3 MacBook, `.NET 11` Runtime)

- **Install or Update**:
  ```bash
  curl -fsSL http://10.240.0.2:8088/releases/install-macos.sh | bash
  ```
- **Uninstall (completely reverses installation)**:
  ```bash
  curl -fsSL http://10.240.0.2:8088/releases/uninstall-macos.sh | bash
  ```
- Installs strictly as one self-contained `~/Applications/WireLoom.app` using the native `arm64` apphost executable (`Contents/MacOS/WireLoom.Avalonia`). Does not modify `~/.zshrc`, `PATH`, or `LaunchAgents`.
- Build native `arm64` `wireloomd` + `wireloom-cli` once on Apple Silicon:
  ```bash
  ./packaging/macos/build-macos-core.sh
  # Optional upload to private Caddy host so future updates bundle wireloomd too:
  # ./packaging/macos/build-macos-core.sh --upload root@10.240.0.2
  ```
