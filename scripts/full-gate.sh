#!/usr/bin/env bash
set -Eeuo pipefail

cd "$(git rev-parse --show-toplevel)"

./scripts/fast-gate.sh

required=(Cargo.lock deny.toml Dockerfile)
for file in "${required[@]}"; do
  [[ -s "$file" ]] || {
    printf 'ERROR: Required full-gate file missing: %s\n' "$file" >&2
    exit 1
  }
done

printf '%s\n' '==> Nextest'
cargo nextest run --workspace --all-features

printf '%s\n' '==> Dependency audit'
cargo audit

printf '%s\n' '==> Dependency policy'
cargo deny check

printf '%s\n' '==> Coverage'
mkdir -p coverage
cargo llvm-cov --workspace --all-features --lcov --output-path coverage/lcov.info

printf '%s\n' '==> Release build'
cargo build --release --workspace --all-features

printf '%s\n' '==> Shell scripts'
mapfile -t shell_files < <(find scripts -type f -name '*.sh' -print | sort)
if ((${#shell_files[@]} > 0)); then
  shellcheck "${shell_files[@]}"
fi

printf '%s\n' '==> Docker build'
project_name="$(basename "$PWD")"
docker build --tag "$project_name:verification" .

printf '%s\n' '==> Final whitespace check'
git diff --check

printf '%s\n' 'FULL_GATE_PASSED'
