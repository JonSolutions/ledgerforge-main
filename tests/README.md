# LedgerForge test layout

LedgerForge keeps Rust integration tests beside the crates they exercise.
This top-level tests directory is the repository-level test index required by protected final verification.

Primary verification commands:
- ./scripts/fast-gate.sh
- ./scripts/full-gate.sh

Protected external acceptance tests are maintained outside this repository.
