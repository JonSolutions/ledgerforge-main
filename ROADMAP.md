# LedgerForge Roadmap

## M00 - Repository foundation

Create the Cargo workspace, quality gates, CI, Docker packaging, and documentation foundation.

## M01 - Domain model

Implement validated domain identifiers, entities, policies, state transitions, serialization, and domain tests.

## M02 - Configuration

Implement defaults, configuration files, environment variables, command-line overrides, validation, and redaction.

## M03 - SQLite persistence

Implement SQLite migrations, repositories, transactions, history, pagination, and atomic concurrency operations.

## M04 - Core engine

Implement the deterministic core engine, ordering, retries, cancellation, recovery, and idempotency.

## M05 - Runtime processing

Implement runtime contracts, registries, workers or processors, concurrency, timeouts, and graceful shutdown.

## M06 - Service layer

Implement typed application services, deterministic pagination, safe errors, and transaction boundaries.

## M07 - HTTP API

Implement the HTTP server, required resources, health checks, limits, metrics, and integration tests.

## M08 - Command-line interface

Implement the complete CLI, human and JSON output, standard input, actionable errors, and exit-code tests.

## M09 - End-to-end behavior

Verify success, permanent failure, retries, cancellation, concurrency, and persistence across clean restarts.

## M10 - Hardening and release readiness

Complete observability, security limits, documentation, coverage, auditing, release checks, and final verification.
