# WireLoom Unified Task Runner
# Strictly explicit microarchitecture tiers (x86-64-v3 vs x86-64-v2) — NEVER -march=native / target-cpu=native.

set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

# Run full workspace unit + integration tests (M1~M5 + P0 voice coexistence)
test:
    cargo test --workspace

# Run strict clippy lints across workspace and primary Wayland heads
lint:
    cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy --manifest-path clients/viewer/Cargo.toml --all-targets -- -D warnings
    cargo clippy --manifest-path clients/iced/Cargo.toml --all-targets -- -D warnings
    cargo clippy --manifest-path clients/gtk4-wayland/Cargo.toml --all-targets -- -D warnings

# Build x86-64-v3 (modern desktop with AVX2/FMA/BMI2)
build-v3:
    RUSTFLAGS="-C target-cpu=x86-64-v3" \
    CFLAGS="-march=x86-64-v3 -mtune=generic -O2" \
    CXXFLAGS="-march=x86-64-v3 -mtune=generic -O2" \
    cargo build --workspace --release

# Build x86-64-v2 (legacy Surface compatible, strictly zero AVX/AVX2/FMA/BMI)
build-v2:
    RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c" \
    CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2" \
    CXXFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2" \
    cargo build --workspace --release

# Run automated QEMU -cpu Nehalem anti-SIGILL + zero-X11 verification gate (GNU + static musl + v3 trap check)
sigill-gate:
    ./scripts/verify-x86-64-v2-sigill-gate.sh --with-musl --verify-v3-traps

# Build pure static Linux x86_64-unknown-linux-musl headless RF=2 replica (x86-64-v2)
build-musl-v2:
    ./packaging/linux/build-musl-headless.sh --tier v2 --verify-nehalem

# Build Arch Linux dual-microarchitecture (v3 + v2) split packages and local Pacman repos
arch-repo:
    ./packaging/arch/build-signed-repo.sh --tiers v3,v2
