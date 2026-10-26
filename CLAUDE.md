# LedgerForge Agent Instructions

Read `PROJECT_GOAL.md` before planning or editing.

Build complete, observable, tested behavior. Do not generate scaffolding merely
to increase file counts, line counts, test counts, or commit counts.

## Working rules

- Work on one coherent ready backlog item per cycle.
- Inspect existing code and tests before editing.
- Preserve unrelated changes.
- Add meaningful deterministic tests.
- Run focused tests and then `./scripts/fast-gate.sh`.
- Repair failures instead of weakening checks.
- Prefer typed errors and explicit state transitions.
- Use stable Rust and deny compiler and Clippy warnings.
- Never expose secrets or raw internal errors.

## Prohibited behavior

Do not commit, push, merge, rewrite history, use GitHub CLI, alter protected
files, weaken valid tests, ignore failures, add placeholders, add empty source
files, manufacture history, or claim overall completion.

Only the external controller performs Git writes. Only the protected verifier
declares project completion.
