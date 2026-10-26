# syntax=docker/dockerfile:1

# Builder: compiles the release ledgerforge binary against the exact
# workspace-pinned toolchain (see rust-toolchain.toml).
FROM rust:1.97.1-bookworm AS builder
ENV RUSTUP_TOOLCHAIN=1.97.1-x86_64-unknown-linux-gnu
WORKDIR /build

COPY Cargo.toml Cargo.lock ./
COPY rust-toolchain.toml ./
COPY crates ./crates

RUN cargo build --release --workspace --locked \
    && install -Dm755 target/release/ledgerforge /out/ledgerforge

# Runtime: minimal image, no build tooling, dedicated non-root user.
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system ledgerforge \
    && useradd --system --gid ledgerforge --home-dir /nonexistent \
        --no-create-home --shell /usr/sbin/nologin ledgerforge

COPY --from=builder /out/ledgerforge /usr/local/bin/ledgerforge

USER ledgerforge:ledgerforge

ENTRYPOINT ["/usr/local/bin/ledgerforge"]
CMD ["--help"]
