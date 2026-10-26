# LedgerForge Project Goal

## Product objective

Build LedgerForge as a durable double-entry accounting ledger with immutable balanced journal transactions, account hierarchies, currencies, accounting periods, audit history, reports, and reconciliation state.

The base implementation targets one server process and one SQLite database,
with one or more local processors where the domain requires them. The project
must be usable through both a versioned HTTP API and the `ledgerforge` command-line
interface.

## Required domain model

- Account
- JournalTransaction
- Posting
- Currency
- AccountingPeriod
- Reconciliation
- AuditEvent

All public identifiers must use distinct strongly typed validated values.
Stored versions and completed historical records are immutable unless the
documented domain explicitly models a correcting or superseding record.

## Required capabilities

- Validate that each journal transaction balances by currency
- Store immutable posted transactions and explicit corrections
- Calculate account balances and trial balances deterministically
- Support accounting periods, reconciliation, and audit history
- Expose ledger resources through a versioned HTTP API and CLI

## Required invariants

- Posted journal transactions are immutable
- Debit and credit totals balance for each currency
- Money uses integer minor units rather than floating point
- Closed accounting periods reject new postings
- Public errors never expose SQL, database paths, or secrets

## Persistence

SQLite persistence must provide:

- Foreign keys enabled
- Versioned migrations
- Parameterized database operations
- Transactional multi-record changes
- Stable event and history ordering
- Bounded deterministic pagination
- Typed and sanitized storage errors
- Isolated temporary databases in tests
- Persistence across a clean application restart

## Configuration

Configuration precedence is:

1. Built-in defaults
2. Optional configuration file
3. Environment variables
4. Command-line overrides

Invalid explicitly supplied values must fail startup. Sensitive values must be
redacted from diagnostics and logs.

## HTTP API and CLI

Expose all primary resources and operations through a versioned HTTP API and a
command-line interface. Public API errors must use stable codes, safe messages,
structured details, and a request identifier.

Public responses and CLI errors must not expose database paths, credentials,
backtraces, panic messages, raw SQL errors, or implementation details.

The CLI must support human-readable output, explicit JSON output, non-zero exit
statuses on failure, standard input where appropriate, and actionable errors.

## Observability, security, and limits

Implement structured tracing, request identifiers, bounded Prometheus metrics,
bounded concurrency, body and payload limits, graceful shutdown, and safe
redaction. Metric labels must remain bounded and must not use unbounded resource
identifiers.

Tests must be deterministic and must not depend on external network services,
the machine timezone, the current date, arbitrary real-time sleeps, or
uncontrolled scheduling.

## Required documentation

Create and maintain:

- README.md
- ARCHITECTURE.md
- CONTRIBUTING.md
- ROADMAP.md
- CHANGELOG.md
- SECURITY.md
- API examples
- CLI examples
- Configuration reference
- Domain state diagrams where applicable
- Database overview
- Known limitations

## Quality requirements

The completed project must pass:

- `cargo fmt --all -- --check`
- `cargo check --workspace --all-targets --all-features`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- `cargo test --workspace --doc`
- `cargo nextest run --workspace --all-features`
- `cargo audit`
- `cargo deny check`
- `cargo llvm-cov`
- `cargo build --release --workspace --all-features`
- `git diff --check`
- Docker image build
- Protected external acceptance tests

Do not add placeholders, empty source files, repetitive generated padding,
meaningless tests, suppressed command failures, artificial commit history, or
arbitrary remote execution.

## Completion authority

Claude may complete individual backlog items and milestones. Only the external
protected verifier may declare the complete project finished.
