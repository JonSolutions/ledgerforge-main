# Contributing

LedgerForge is developed through manually authorized, agent-driven milestone
waves (see `README.md` and `CLAUDE.md`). This document describes how to set
up a local environment, the commands every change is expected to pass, and
the conventions changes should follow, whether they come from the autonomous
agent or a human contributor.

## Prerequisites

- The exact Rust toolchain pinned in `rust-toolchain.toml` (`rustup` installs
  it automatically the first time you run `cargo` in this repository).
- `cargo-nextest`, `cargo-audit`, `cargo-deny`, and `cargo-llvm-cov` for the
  full gate (`cargo install cargo-nextest cargo-audit cargo-deny
  cargo-llvm-cov`).
- `shellcheck` for linting `scripts/*.sh`.
- Docker, for building and running the image described in `Dockerfile`.

## Development commands

Run these from the repository root.

| Command | Purpose |
|---|---|
| `cargo fmt --all -- --check` | Verify formatting matches `rustfmt.toml`. |
| `cargo check --workspace --all-targets --all-features` | Type-check every crate, target, and feature. |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | Lint with warnings denied. |
| `cargo test --workspace --all-features` | Run unit and integration tests. |
| `cargo test --workspace --doc` | Run documentation tests (see `crates/ledgerforge/src/lib.rs` for examples). |
| `cargo nextest run --workspace --all-features` | Run the same tests under `nextest`. |
| `cargo audit` | Check dependencies against the RustSec advisory database. |
| `cargo deny check` | Enforce `deny.toml` (advisories, bans, licenses, sources). |
| `cargo llvm-cov --workspace --all-features --lcov --output-path coverage/lcov.info` | Generate a coverage report. |
| `cargo build --release --workspace --all-features` | Build the release binary. |
| `git diff --check` | Reject trailing whitespace / conflict markers. |
| `docker build --tag ledgerforge .` | Build the runtime image. |
| `docker run --rm ledgerforge --help` | Run the image and confirm it starts. |

You rarely need to run these individually. Two scripts wrap them:

```sh
./scripts/fast-gate.sh   # format, check, clippy, tests, doc tests, whitespace check
./scripts/full-gate.sh   # fast gate, plus nextest, audit, deny, coverage,
                         # release build, shellcheck, and the Docker build
```

Run `./scripts/fast-gate.sh` while iterating on a change. Run
`./scripts/full-gate.sh` before treating a backlog item or milestone as
complete; it is required to pass before any item is marked `complete` in
`.agent/backlog.json`.

## Code style and lints

- Stable Rust only; the toolchain is pinned, do not add a nightly-only
  feature.
- `unsafe_code = "forbid"` at the workspace level; do not add `unsafe`.
- Clippy warnings are denied (`-D warnings`) in CI and in the fast gate; do
  not silence a lint with an `allow` unless the surrounding code comments
  explain a genuine, narrow reason (see `crates/ledgerforge/tests/cli.rs` for
  an example of a justified, scoped `#![allow(...)]`).
- Prefer typed errors and explicit state transitions over stringly-typed
  errors or implicit defaults.
- Do not add placeholder implementations, empty source files, or tests that
  do not assert real behavior.

## Tests

Every change that adds observable behavior adds deterministic tests for the
normal case, boundary conditions, invalid input, and failure modes. Tests
must not depend on network access, the machine's timezone, the current date,
real-time sleeps, or non-deterministic scheduling.

## Commit and review conventions

- Commit subjects are a single imperative sentence describing what the
  commit does (for example, "Add non-root Docker image").
- Keep each commit scoped to one coherent backlog item; do not bundle
  unrelated changes.
- Preserve unrelated in-flight work rather than discarding it.
- In this repository, only the external controller performs Git writes
  (commits, pushes, merges); see `CLAUDE.md` for the agent's authority
  limits. A human contributor working outside that automation follows normal
  pull-request review before merging to `main`.

## Reporting a security issue

See `SECURITY.md`. Do not open a public issue for a suspected vulnerability.
