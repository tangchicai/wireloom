# syntax=docker/dockerfile:1.7
# WireLoom Headless Full-Replica Node (RF=2) — Pure Static musl x86-64-v2 Image
# Strictly forbids -march=native / -C target-cpu=native so the container runs cleanly on
# any x86-64-v2+ server, NAS, VPS, or legacy Surface without SIGILL.

ARG WIRELOOM_TIER=v2

FROM rust:alpine AS builder

ARG WIRELOOM_TIER
RUN apk add --no-cache musl-dev gcc cmake make

WORKDIR /src
COPY Cargo.toml ./
COPY proto ./proto
COPY core ./core
COPY cli ./cli

RUN set -eux; \
    if [ "${WIRELOOM_TIER}" = "v3" ]; then \
      export RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static"; \
      export CFLAGS="-march=x86-64-v3 -mtune=generic -O2"; \
    else \
      export RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c,+crt-static"; \
      export CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2"; \
    fi; \
    export CXXFLAGS="${CFLAGS}"; \
    cargo build --release --target x86_64-unknown-linux-musl --no-default-features --features server -p wireloom-daemon; \
    cargo build --release --target x86_64-unknown-linux-musl --no-default-features -p wireloom-cli; \
    mkdir -p /out; \
    cp /src/target/x86_64-unknown-linux-musl/release/wireloomd /out/wireloomd; \
    cp /src/target/x86_64-unknown-linux-musl/release/wireloom-cli /out/wireloom-cli

FROM alpine:3.21 AS runtime

RUN apk add --no-cache ca-certificates \
    && addgroup -S -g 1000 wireloom \
    && adduser -S -u 1000 -G wireloom -h /var/lib/wireloom wireloom \
    && mkdir -p /var/lib/wireloom /run/wireloom \
    && chown -R wireloom:wireloom /var/lib/wireloom /run/wireloom

COPY --from=builder /out/wireloomd /usr/local/bin/wireloomd
COPY --from=builder /out/wireloom-cli /usr/local/bin/wireloom-cli

USER wireloom:wireloom
WORKDIR /var/lib/wireloom

ENV WIRELOOM_ROLE=full \
    WIRELOOM_DATA_DIR=/var/lib/wireloom \
    WIRELOOM_SOCKET=/run/wireloom/wireloomd.sock \
    WIRELOOM_LISTEN_PORT=41900 \
    RUST_LOG=info

VOLUME ["/var/lib/wireloom"]
EXPOSE 41900/udp 41901/udp

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["/usr/local/bin/wireloom-cli", "--socket", "/run/wireloom/wireloomd.sock", "status", "--json"]

ENTRYPOINT ["/usr/local/bin/wireloomd"]
