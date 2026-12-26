# WireLoom Arch Linux Dual-Microarchitecture Packages (`x86_64_v3` & `x86_64_v2`)

WireLoom publishes identical split package names across **two isolated GPG-signed Pacman repositories**, never using `-march=native` or `-C target-cpu=native`:

| Repository | Target Microarchitecture | Compile Flags (Rust + Bundled SQLite / aws-lc-sys / Qt6 C++) | Automated Gate |
| :--- | :--- | :--- | :--- |
| `[wireloom-v3]` | Modern desktops (`AVX2`, `FMA`, `BMI2` — Ryzen, Haswell+) | `RUSTFLAGS="-C target-cpu=x86-64-v3"`, `CFLAGS="-march=x86-64-v3 ..."` | `wireloom-cli self-test` (`X25519MLKEM768`) + Zero-X11 `ldd` audit |
| `[wireloom-v2]` | Legacy Surface / Nehalem–Ivy Bridge (**ZERO** AVX/AVX2/FMA/BMI) | `RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c"`, `CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c ..."` | **`qemu-x86_64 -cpu Nehalem`** anti-`SIGILL` gate inside `makepkg check()` + Zero-X11 `ldd` audit |

## Split Packages

- `wireloom-core`: `wireloomd` (native PipeWire + Post-Quantum `X25519MLKEM768` TLS 1.3), `wireloom-cli`, `wireloomd.service` (user), `wireloomd-headless@.service` (system `RF=2` full replica), `sysusers.d`, SVG icon, sample env file, and `/usr/share/wireloom/microarch-tier`.
- `wireloom-viewer`: standalone pure-Wayland `wgpu` 50 Mbps / 60–120 fps screen share viewer (zero X11 linkage) + `.desktop`.
- `wireloom-ui-iced`: cross-platform pure-Rust thin GUI head (`iced 0.14`, pure Wayland) + `.desktop`.
- `wireloom-ui-gtk4`: native GNOME Wayland thin GUI head (`GTK 4 + libadwaita`) + `.desktop`.
- `wireloom-ui-gpui`: `GPUI 0.3` Wayland thin GUI head (Wayland CSD + `EntityInputHandler`) + `.desktop`.
- `wireloom-ui-qt6`: `Qt 6 QML` Wayland thin GUI head + `.desktop`.

## Build, Sign & Serve with System Caddy (or Nginx)

### 1. Build & GPG-Sign Both Tiers into `/srv/wireloom-repo`

```bash
export GNUPGHOME=/var/lib/wireloom-repo/gnupg
./packaging/arch/build-signed-repo.sh \
  --tiers v3,v2 \
  --out /srv/wireloom-repo \
  --gpg-key "<REPO_SIGNING_KEY_FPR>" \
  --wg-host 10.240.0.2:8088
```

### 2. Serve Privately via Systemd Caddy (Recommended) or Nginx

Never bind to `0.0.0.0` or use ad-hoc Python HTTP servers in production. Both system configs bind strictly to the WireGuard IP (`10.240.0.2:8088`), enforce `no-cache` on mutable `.db`/`.files` databases and `immutable` caching on signed `.pkg.tar.zst` archives:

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

Then share `/srv/wireloom-repo/pacman.conf.snippet` (or `http://10.240.0.2:8088/pacman.conf.snippet`) with WireGuard peers.
