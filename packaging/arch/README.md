# WireLoom Arch Linux Dual-Microarchitecture Packages (`x86_64_v3` & `x86_64_v2`)

WireLoom publishes identical split package names across **two isolated GPG-signed Pacman repositories**, never using `-march=native` or `-C target-cpu=native`:

| Repository | Target Microarchitecture | Compile Flags (Rust + Bundled SQLite / aws-lc-sys / Qt6 C++) | Automated Gate |
| :--- | :--- | :--- | :--- |
| `[wireloom-v3]` | Modern desktops (`AVX2`, `FMA`, `BMI2` — Ryzen, Haswell+) | `RUSTFLAGS="-C target-cpu=x86-64-v3"`, `CFLAGS="-march=x86-64-v3 ..."` | `wireloom-cli self-test` (`X25519MLKEM768`) + Zero-X11 `ldd` audit |
| `[wireloom-v2]` | Legacy Surface / Nehalem–Ivy Bridge (**ZERO** AVX/AVX2/FMA/BMI) | `RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c"`, `CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c ..."` | **`qemu-x86_64 -cpu Nehalem`** anti-`SIGILL` gate inside `makepkg check()` + Zero-X11 `ldd` audit |

## Packages

- `wireloom-keyring` (`arch=('any')`): canonical Arch keyring package (`packaging/arch/keyring/`, modeled on `archlinux-keyring` & `alhp-keyring`). Installs `/usr/share/pacman/keyrings/wireloom.{gpg,-trusted,-revoked}`, runs `pacman-key --populate wireloom` on install/upgrade, and automatically cleans up all WireLoom keys via `pre_remove` if uninstalled.
- `wireloom-firewalld` (`arch=('any')`): optional `firewalld` service definition (`/usr/lib/firewalld/services/wireloom.xml`) opening WireLoom UDP `14900` (QUIC) and UDP `14901` (low-latency voice/video media). Enable via `sudo firewall-cmd --permanent --add-service=wireloom && sudo firewall-cmd --reload`.
- `wireloom-core`: `wireloomd` (native PipeWire + Post-Quantum `X25519MLKEM768` TLS 1.3), `wireloom-cli`, `wireloomd.service` (user), `wireloomd-headless@.service` (system `RF=2` full replica), `sysusers.d`, SVG icon, sample env file, and `/usr/share/wireloom/microarch-tier`.
- `wireloom-viewer`: standalone pure-Wayland `wgpu` 50 Mbps / 60–120 fps screen share viewer (zero X11 linkage) + `.desktop`.
- `wireloom-ui-iced`: cross-platform pure-Rust thin GUI head (`iced 0.14`, pure Wayland) + `.desktop`.
- `wireloom-ui-gtk4`: native GNOME Wayland thin GUI head (`GTK 4 + libadwaita`) + `.desktop`.
- `wireloom-ui-gpui`: `GPUI 0.3` Wayland thin GUI head (Wayland CSD + `EntityInputHandler`) + `.desktop`.
- `wireloom-ui-qt6`: `Qt 6 QML` Wayland thin GUI head + `.desktop`.

## Canonical Key Distribution & Rotation (`wireloom-keyring`)

Never instruct clients to run manual `pacman-key --add` / `pacman-key --lsign-key` commands — manually imported keys are easily forgotten during key rotation or repo removal.

### Client Onboarding (First-Time Bootstrap)

- **Method A (Recommended — AUR-style auditable `PKGBUILD`, zero binary trust)**:
  Build and install `wireloom-keyring` directly from plain-text `packaging/arch/keyring/` (in Git or via `http://10.240.0.2:8088/bootstrap/wireloom-keyring-src.tar.gz` + `.sha256`) using `makepkg -si`.
- **Method B (Fast prebuilt package)**:
  Download `http://10.240.0.2:8088/bootstrap/wireloom-keyring-any.pkg.tar.zst`, verify its SHA256 digest, and run `sudo pacman -U ./wireloom-keyring-any.pkg.tar.zst`.

Once `wireloom-keyring` is installed, add `[wireloom-v3]` (or `[wireloom-v2]`) with `SigLevel = Required DatabaseRequired` to `/etc/pacman.conf`. Because `wireloom-keyring` is also published and GPG-signed inside both tier repositories, all future key updates happen automatically during `sudo pacman -Syu`.

### Zero-Downtime Key Rotation & Revocation SOP

1. **Pre-deploy new key (Transition Release)**:
   - Export the new ASCII-armored **public** key to `packaging/arch/keyring/<NEW_FPR>.pub` and add it to `source=()` in `packaging/arch/keyring/PKGBUILD`.
   - Append `<NEW_FPR>:4:` to `packaging/arch/keyring/wireloom-trusted` (temporarily keeping `<OLD_FPR>:4:` active).
   - Bump `pkgver` (`YYYYMMDD`), refresh `sha256sums` (`updpkgsums`), and publish with the **old** key:
     ```bash
     export GNUPGHOME=/var/lib/wireloom-repo/gnupg
     ./packaging/arch/build-signed-repo.sh --keyring-only --out /srv/wireloom-repo --gpg-key "<OLD_FPR>"
     ```
   - Existing clients run `sudo pacman -Syu` and automatically trust `<NEW_FPR>`.
2. **Switch signing & revoke old key**:
   - Remove `<OLD_FPR>:4:` from `packaging/arch/keyring/wireloom-trusted`.
   - Append bare `<OLD_FPR>` (40-char uppercase hex, no comments/blank lines) to `packaging/arch/keyring/wireloom-revoked`, keeping `<OLD_FPR>.pub` in `source=()` so `pacman-key` recognizes and disables it.
   - Bump `pkgver`/`pkgrel`, refresh `sha256sums`, and republish signed with `<NEW_FPR>` (full repo re-sign or `--keyring-only` after re-signing packages).
   - Clients run `sudo pacman -Syu` -> `pacman-key --populate wireloom` automatically disables `<OLD_FPR>` with zero manual cleanup.

## Build, Sign & Serve with System Caddy (or Nginx)

### 1. Build & GPG-Sign Both Tiers (Including `wireloom-keyring`) into `/srv/wireloom-repo`

```bash
export GNUPGHOME=/var/lib/wireloom-repo/gnupg
./packaging/arch/build-signed-repo.sh \
  --tiers v3,v2 \
  --out /srv/wireloom-repo \
  --gpg-key "<REPO_SIGNING_KEY_FPR>" \
  --wg-host 10.240.0.2:8088
```

For a fast key-only update (without rebuilding Rust/C++ packages):

```bash
export GNUPGHOME=/var/lib/wireloom-repo/gnupg
./packaging/arch/build-signed-repo.sh \
  --keyring-only \
  --tiers v3,v2 \
  --out /srv/wireloom-repo \
  --gpg-key "<REPO_SIGNING_KEY_FPR>" \
  --wg-host 10.240.0.2:8088
```

### 2. Serve Privately via Systemd Caddy (Recommended) or Nginx

Never bind to `0.0.0.0` or use ad-hoc Python HTTP servers in production. Both system configs bind strictly to the WireGuard IP (`10.240.0.2:8088`), enforce `no-cache` on mutable `.db`/`.files` databases and `/bootstrap/*`, and `immutable` caching on versioned signed `.pkg.tar.zst` archives:

**Caddy (`caddy.service`):**
```bash
sudo pacman -S --needed caddy
sudo install -Dm644 packaging/arch/web/Caddyfile /etc/caddy/Caddyfile
sudo caddy validate --config /etc/caddy/Caddyfile
sudo systemctl enable --now caddy.service
```

**Nginx (`nginx.service`):**
```bash
sudo pacman -S --needed nginx
sudo install -Dm644 packaging/arch/web/nginx-wireloom-repo.conf /etc/nginx/conf.d/wireloom-repo.conf
sudo nginx -t && sudo systemctl enable --now nginx.service
```

Then share `http://10.240.0.2:8088/pacman.conf.snippet` with WireGuard peers.
