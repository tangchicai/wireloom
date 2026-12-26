# WireLoom Unified Task Runner

set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

# Run full workspace unit + integration tests
test:
    cargo test --workspace

# Run strict clippy lints across workspace
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Build x86-64-v3 (modern desktop with AVX2/FMA/BMI2)
build-v3:
    RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --workspace --release

# Build x86-64-v2 (legacy Surface compatible, strictly zero AVX/AVX2)
build-v2:
    RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c" \
    CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mtune=generic -O2" \
    CXXFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mtune=generic -O2" \
    cargo build --workspace --release
