# WireLoom Arch Linux Dual-Microarchitecture Packages (`x86_64_v3` & `x86_64_v2`)

WireLoom publishes identical split package names across **two isolated Pacman repositories**, never using `-march=native` or `-C target-cpu=native`:

| Repository | Target Microarchitecture | Compile Flags (Rust + Bundled SQLite C) | Automated Gate |
| :--- | :--- | :--- | :--- |
| `[wireloom-v3]` | Modern desktops (`AVX2`, `FMA`, `BMI2` — Ryzen, Haswell+) | `RUSTFLAGS="-C target-cpu=x86-64-v3"`, `CFLAGS="-march=x86-64-v3 ..."` | `wireloom-cli self-test` + Zero-X11 `ldd` audit |
| `[wireloom-v2]` | Legacy Surface / Nehalem–Ivy Bridge (**ZERO** AVX/AVX2/FMA/BMI) | `RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c"`, `CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c ..."` | **`qemu-x86_64 -cpu Nehalem`** anti-`SIGILL` gate inside `makepkg check()` + Zero-X11 `ldd` audit |

## Split Packages

- `wireloom-core`: `wireloomd`, `wireloom-cli`, `wireloomd.service` (user), `wireloomd-headless@.service` (system `RF=2` full replica), `sysusers.d`, SVG icon, sample env file, and `/usr/share/wireloom/microarch-tier`.
- `wireloom-viewer`: standalone pure-Wayland `wgpu` 50 Mbps / 60–120 fps screen share viewer (zero X11 linkage) + `.desktop`.
- `wireloom-ui-iced`: cross-platform pure-Rust thin GUI head (`iced 0.14`, pure Wayland) + `.desktop`.
- `wireloom-ui-gtk4`: native GNOME Wayland thin GUI head (`GTK 4 + libadwaita`) + `.desktop`.

## Build & Sign Locally Over WireGuard

```bash
# Build both v3 and v2 tiers, run QEMU Nehalem SIGILL gate on v2, sign packages & DBs
./packaging/arch/build-signed-repo.sh \
  --tiers v3,v2 \
  --gpg-key "<YOUR_GPG_KEY_ID>" \
  --wg-host 10.240.0.2:8088

# Serve privately ONLY on the WireGuard interface (never expose on public 0.0.0.0)
python3 -m http.server --bind 10.240.0.2 8088 --directory dist/arch-repo
```

Then follow the generated `dist/arch-repo/pacman.conf.snippet` on each Arch node.
