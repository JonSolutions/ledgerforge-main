#!/usr/bin/env bash
set -Eeuo pipefail

cd "$(git rev-parse --show-toplevel)"

printf '%s\n' '==> Cargo metadata'
cargo metadata --format-version 1 --no-deps >/dev/null

printf '%s\n' '==> Format check'
cargo fmt --all -- --check

printf '%s\n' '==> Workspace check'
cargo check --workspace --all-targets --all-features

printf '%s\n' '==> Clippy'
cargo clippy --workspace --all-targets --all-features -- -D warnings

printf '%s\n' '==> Tests'
cargo test --workspace --all-features

printf '%s\n' '==> Documentation tests'
cargo test --workspace --doc

printf '%s\n' '==> Git whitespace check'
git diff --check

printf '%s\n' 'FAST_GATE_PASSED'
