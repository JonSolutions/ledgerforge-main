# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
This project intends to follow [Semantic Versioning](https://semver.org/)
once it reaches a tagged release; LedgerForge has not made one yet, so every
entry below belongs to the `[Unreleased]` `0.1.0` development line. Entries
are grouped by the roadmap milestone (`ROADMAP.md`) that delivered them,
oldest first, rather than by date; see `.agent/backlog.json` for the exact
backlog item behind each summary.

## [Unreleased]

### M01 - Domain model

- Added validated, strongly typed identifiers and the seven core entities:
  `Account`, `JournalTransaction`, `Posting`, `Currency`, `AccountingPeriod`,
  `Reconciliation`, and `AuditEvent`.
- Added domain policies and the only legal state transitions for each
  lifecycle: `JournalTransaction::post`/`void`,
  `AccountingPeriod::close`/`reopen`, and `Reconciliation::compare` (see
  "Domain state diagrams" in `ARCHITECTURE.md`).
- Added invariant-preserving serde serialization and domain invariant tests
  (balanced postings, integer minor units, immutable posted transactions).

### M02 - Configuration

- Added the typed `Config` model (database, HTTP, runtime, pagination
  sections) with deterministic built-in defaults for every setting.
- Added optional-file, environment, and command-line precedence, with every
  source validated before it overlays a lower-priority one.
- Added the cross-field in-flight request capacity invariant
  (`request_body_limit * max_concurrent_requests <= 64 MiB`) and database-path
  redaction at every debug-output nesting level. See `CONFIGURATION.md`.

### M03 - SQLite persistence

- Added versioned forward-only migrations, a redacting `ConnectionManager`
  with mandatory foreign keys and file-backed WAL, and a `LedgerRepository`
  facade covering every domain entity.
- Added atomic all-or-nothing journal/posting aggregate writes (bounded to
  `MAX_POSTINGS_PER_TRANSACTION`), immutable audit-event and journal-history
  storage with deterministic keyset pagination, and durable exclusive journal
  work claims with opaque ownership tokens. See `DATABASE.md`.

### M04 - Core engine

- Added deterministic `Engine` initialization and bounded candidate-graph
  scheduling: dependency, priority, and availability ordering with duplicate,
  missing-dependency, and cycle rejection before any claim mutation.
- Added `RetryPolicy`-driven completion evaluation (success, permanent
  failure, fixed-delay retry, exhaustion), explicit cancellation, and
  exact-boundary claim recovery that is idempotent under concurrent and
  repeated evaluation.

### M05 - Runtime processing

- Added the bounded `Operation` contract and an immutable `OperationCatalog`,
  plus the safe built-in operations `runtime.noop`, `runtime.echo`, and
  `runtime.require_utf8`.
- Added `RuntimeCoordinator` worker registration, bounded concurrent polling
  with caller-timed heartbeats, cooperative cancellation with caller-supplied
  deadlines, and explicit `Running`/`Draining`/`Stopped` graceful shutdown.

### M06 - Service layer

- Added `LedgerService`: primary-resource, lifecycle/mutation, history/event,
  and operational methods (`account_balance`, `trial_balance`) over one
  typed `ServiceError` that never leaks SQL text or a database path.
- Added deterministic bounded keyset pagination for every listable resource
  (currencies, accounts, audit events, journal history).

### M07 - HTTP API

- Added the versioned Axum HTTP API: primary-resource, lifecycle, operation,
  and history routes under `/v1`, backed by the same `LedgerService` and
  `ErrorEnvelope` used by the CLI.
- Added `/health`, `/ready`, and Prometheus `/metrics`; bounded request-body
  limits; fail-fast concurrency limiting with a correlated `503`; and
  signal-driven graceful shutdown bounded by a configured timeout.

### M08 - Command-line interface

- Added the complete `ledgerforge` CLI: administrative commands
  (`serve`/`migrate`/`config check`) and every primary, lifecycle, and
  operational resource command over the same `LedgerService`.
- Added `--output human|json`, bounded standard-input posting ingestion
  (`--posting -`), and stable exit codes (2 for parser/usage errors, 1 for
  typed runtime failures).

### M09 - End-to-end behavior

- Verified the combined `crates/engine`/`crates/runtime` processing loop
  end to end: successful claim/dispatch/complete cycles and persistence
  across a clean restart; real retry-then-success and permanent-failure
  dispatch; cooperative cancellation and concurrent processors racing over
  shared work; and crash recovery with rejected duplicate/late completion.

### M10 - Hardening and release readiness

- LF-M10-001: Added structured per-request `tracing`, bounded low-cardinality
  Prometheus metrics, panic containment (`catch_panic` middleware) that never
  leaks a raw panic payload, and a security review across the HTTP and CLI
  surfaces confirming no path, SQL, database path, or secret is ever exposed.
- LF-M10-002: Completed documentation for release: domain state diagrams for
  every lifecycle in `ARCHITECTURE.md`, worked CLI and HTTP API examples
  covering every resource and lifecycle transition in `README.md`, and this
  changelog.
- LF-M10-003: `.github/workflows/ci.yml` now runs `cargo-nextest`, coverage
  (`cargo llvm-cov`, uploaded as a build artifact), the release build, and
  `shellcheck` as independent required jobs on every push and pull request,
  closing the gap where those checks only ran when `scripts/full-gate.sh` was
  run locally. Added a CI-configuration-drift test so a required job or
  command cannot be silently removed.
- LF-M10-004: `serve` now wires a real `SIGTERM`/`SIGINT` process signal into
  `HttpApi::serve_with_shutdown` instead of calling the plain
  `HttpApi::serve`, closing a real release-readiness gap: the Dockerfile's
  exec-form `ENTRYPOINT` runs `ledgerforge` as container PID 1, where an
  unhandled `SIGTERM` is never applied by the kernel's default disposition,
  so `docker stop`/systemd/Kubernetes could never previously trigger a
  graceful drain. Added black-box process-level acceptance tests
  (`crates/ledgerforge/tests/serve_acceptance.rs`) that spawn the compiled
  binary on a real socket and verify a real HTTP round trip, a real graceful
  `SIGTERM` shutdown (including at the exact 1ms minimum `ShutdownTimeout`
  boundary) with persistence across that restart boundary, a sanitized
  response to a malformed body over a real socket, and a sanitized failure
  when a second real process cannot bind an already-occupied real address.
