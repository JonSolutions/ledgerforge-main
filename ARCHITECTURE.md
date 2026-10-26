# Architecture

LedgerForge is a durable, double-entry accounting ledger built as one server
process backed by one SQLite database. This document describes the workspace
layout, the layers the product is built from, and the invariants that hold
across all of them. See `PROJECT_GOAL.md` for the full product specification
and `ROADMAP.md` for the milestone sequence that builds each layer out.

## Workspace and crate boundaries

`Cargo.toml` is a virtual workspace manifest (`members = ["crates/*"]"`), so
new crates can be added without changing the root manifest. Each architectural
layer below is added as its own crate under `crates/` when its milestone is
implemented, keeping crate boundaries aligned with the layers a caller
actually depends on.

| Crate               | Milestone | Responsibility |
|---------------------|-----------|----------------|
| `crates/ledgerforge` | M00       | Composition-root binary. Currently proves out the workspace bootstrap (`--help`, `--version`, actionable argument errors); wires the other crates together once they exist. |
| `crates/domain`      | M01       | Validated identifiers (`AccountId`, `JournalTransactionId`, `PostingId`, `AccountingPeriodId`, `ReconciliationId`, `AuditEventId`) and the primary entities (`Account`, `JournalTransaction`, `Posting`, `Currency`, `Money`, `AccountingPeriod`/`CalendarDate`, `Reconciliation`, `AuditEvent`). Domain definitions and policy types include the `NormalBalance` accounting policy (`AccountKind::normal_balance`) and lifecycle-status definitions. Cross-entity rules enforce balance by currency, legal lifecycle transitions, accounting-period status/date ranges, and account-hierarchy cycle policy. Every public domain value supports canonical serde serialization, and deserialization re-enters validated parsers and constructors so payloads cannot bypass limits or invariants. No I/O. |
| `crates/configuration` | M02       | Typed configuration model, built-in defaults, bounded TOML loading, environment/CLI precedence, cross-field resource validation, and sensitive-value redaction. |
| `crates/persistence`  | M03       | SQLite connection management, versioned migrations, immutable repositories, atomic journal/posting aggregate writes, audit events, bounded keyset history pagination, deterministic account/trial balance computation, and exclusive journal work claims. |
| `crates/engine` (core engine) | M04 | Deterministic transaction processing: initialization, ordering, retries, cancellation, recovery, and idempotency. |
| `crates/runtime`      | M05       | Bounded runtime contracts, immutable operation catalog, safe built-ins, worker concurrency, cooperative cancellation, deadlines, and graceful shutdown. |
| `crates/service`      | M06       | Typed application services composed over the domain and persistence layers: primary resources, lifecycle transitions, history/event listings, account/trial balance, safe errors, transaction boundaries. |
| `crates/http-api`     | M07       | Versioned Axum API over the service layer: primary resources, lifecycle transitions, balance operations, bounded history, safe public errors, request correlation, operational probes, bounded metrics/concurrency, body limits, and graceful shutdown. |
| CLI                   | M08       | `ledgerforge` command surface over the service layer: human and JSON output, stdin support, exit codes. |

`crates/ledgerforge`, `crates/domain`, `crates/configuration`,
`crates/persistence`, `crates/engine`, `crates/runtime`, `crates/service`, and
`crates/http-api` exist today. Each later crate is added, and this table's "exists" state
updated, in the milestone listed above; do not implement a layer's behavior
ahead of its milestone (see `CLAUDE.md`).

## Dependency direction

Layers depend downward only:

```
HTTP API ─┐
          ├─> service ─> core engine ─> persistence ─> domain
CLI      ─┘                  ^
                          runtime
```

The domain crate has no knowledge of persistence, the engine, or transport.
The persistence crate depends on domain types (to store and load them) but
never on the engine, service, HTTP, or CLI crates. The HTTP API and CLI are
both thin adapters over the same service layer, so both surfaces expose
identical behavior and error semantics.

## Core invariants

These invariants are enforced by types and validation, not by convention, and
hold across every layer once implemented:

- **Posted journal transactions are immutable.** Corrections are modeled as
  new, explicitly linked records, never as mutation of a posted transaction.
- **Every journal transaction balances by currency.** Debit and credit totals
  must be equal per currency before a transaction can post.
- **Money is integer minor units.** No layer represents money as a
  floating-point value.
- **Closed accounting periods reject new postings.** Period state is checked
  before a posting is accepted.
- **Public errors never leak internals.** SQL text, database paths, secrets,
  panics, and backtraces never reach an HTTP response, CLI output, or log at
  a level a client can observe; see `SECURITY.md`.
- **All public identifiers are distinct, validated, strongly typed values.**
  A `PostingId` and an `AccountId` are different types even though both may
  wrap a UUID.

## Domain serialization contract

The domain crate exposes a stable, human-readable serde shape for persistence
and transport adapters: identifiers and currency codes are strings, calendar
dates use `YYYY-MM-DD`, lifecycle and policy enums use snake_case, timestamps
and money minor units remain integers, and entities use named object fields.
Entity objects reject unknown fields. Every deserializer invokes the same
validated parser or constructor used by Rust callers, including account
self-parent checks, currency scale bounds, positive posting amounts, valid
period ranges, and transaction balance-by-currency enforcement.

## Persistence shape

SQLite is the only supported store. Every connection enables foreign keys;
every migration is versioned and forward-only; every multi-record change
(for example, posting a balanced transaction as a set of postings) runs in a
single database transaction; result ordering for history and event queries is
stable; pagination is bounded and deterministic; storage errors are typed and
sanitized before they leave the persistence crate. Tests use isolated
temporary databases so persistence tests never share state or depend on
machine-specific paths.

[`DATABASE.md`](DATABASE.md) is the database reference. Managed file-backed
connections enable WAL, apply a validated 5-second default busy timeout (with
an inclusive configurable range of 1 through 60,000 milliseconds), and redact
the database path from debug output and typed public failures. Embedded
migrations are contiguous and transactional: schema changes and their
`schema_migrations` record commit together, mismatched or future histories are
rejected, and reopening an up-to-date database applies nothing. Schema version
1 creates strict tables and restrictive foreign keys for every primary domain
entity. The repository facade round-trips currencies, account hierarchies, and
journal aggregates through validated domain constructors. Immutable inserts
return sanitized typed conflict/reference failures; journal headers and their
bounded sets of at most 1,000 postings commit atomically or roll back together.
Immutable audit events are reconstructed through validated domain types.
Audit and journal history use bounded keyset pages with stable timestamp/date
then identifier ordering, eliminating offset drift and deterministic ties.
Version 2 adds durable journal claims, and version 3 adds their caller-supplied
acquisition timestamp. Conditional inserts serialize ownership
across connections, and token-matched conditional deletes prevent stale owners
from releasing a replacement claim. Persistence supplies only this atomic
mechanism and atomic expiry replacement; engine policy supplies the lease.

## Core engine

`crates/engine` builds the `M04` core-engine milestone incrementally.
`Engine::initialize` validates a bounded claimant
identity (reusing persistence's `ClaimantId`) and migrates the ledger
database to `persistence::CURRENT_SCHEMA_VERSION` if it is not already
current, then returns an `Engine` holding its validated claimant identity,
the observed `MigrationReport`, and a `LedgerRepository`. Initialization is
deterministic and idempotent: the same database state and claimant identity
always produce the same observable result, and re-initializing an
up-to-date database applies no further migrations. It is also fail-fast:
the claimant identity is validated before the database is touched, so a
rejected identity never causes a migration attempt. Initialization failures
are typed and sanitized (`EngineError::InvalidClaimantId`,
`EngineError::Storage`), never leaking SQL, database paths, or claim tokens.

`LF-M04-002` adds deterministic dependency, priority, availability, and
ordering policy. `ScheduledJournal` bounds dependency fan-out at
`MAX_DEPENDENCIES_PER_JOURNAL` (64) and `Priority` accepts the inclusive
`MIN_PRIORITY..=MAX_PRIORITY` range (-100 through 100). `Engine::claim_next`
accepts no more than `MAX_SELECTION_CANDIDATES` (1,000), validates the entire
candidate graph before touching claims, and rejects duplicate candidates,
missing dependencies, self-dependencies, repeated edges, and cycles with
typed `SchedulingError` variants. A journal is eligible only when it is not
already complete, its caller-supplied `available_at` has arrived, and all its
dependencies occur in the caller-supplied completed set. Eligible work has a
total order: priority descending, availability ascending, then journal UUID
ascending. The engine atomically claims in that order, skips
`RepositoryError::AlreadyClaimed` as ordinary contention, and returns every
other storage failure as a sanitized `EngineError::Repository`. Supplying the
evaluation timestamp instead of reading a clock keeps tests and decisions
deterministic.

`LF-M04-003` adds attempt completion and cancellation. `RetryPolicy` validates
a non-zero inclusive maximum of `MAX_ATTEMPTS` (100) and a fixed delay no
greater than `MAX_RETRY_DELAY_SECONDS` (86,400 seconds). The caller supplies
the current one-based attempt and evaluation timestamp. Success and permanent
failure complete immediately; retryable failure below the limit returns the
same scheduling metadata with availability advanced by exactly the configured
delay and the next attempt number; retryable failure at the limit becomes
`RetriesExhausted`. Cancellation returns `Cancelled` without retrying. Every
valid outcome releases exclusive ownership before it is returned, and a stale
or unavailable release is a typed sanitized repository failure. Invalid
attempt numbers and unrepresentable retry timestamps are rejected without
releasing ownership, preventing accidental loss of claimed work.

`LF-M04-004` completes deterministic recovery and expiry. Every claim records
the `claim_next` evaluation timestamp; the engine never reads a system clock.
`ClaimLease` accepts 1 through `MAX_CLAIM_LEASE_SECONDS` (86,400), with
`DEFAULT_CLAIM_LEASE_SECONDS` set to 300. Before the lease elapses, ownership
is unchanged; at the exact expiry boundary an eligible contender atomically replaces
the abandoned claim and records a fresh acquisition time. This survives clean
restart. The conditional replacement makes recovery idempotent under replay
and contention: exactly one evaluation returns ownership, while all others
continue selection. Opaque token matching ensures the stale owner cannot
complete, cancel, or release recovered work. Invalid lease values are typed
`RecoveryError` values, and storage failures remain sanitized.

## Runtime contracts and operation catalog

`crates/runtime` defines the boundary between deterministic work selection and
operation implementations. `OperationName` is a stable lowercase ASCII dotted
identifier: each segment begins with a letter, subsequent characters may also
be digits, `_`, or `-`, and the complete name is bounded by
`MAX_OPERATION_NAME_BYTES` (64 UTF-8 bytes). `OperationPayload` treats input
and output as opaque bytes and enforces `MAX_OPERATION_PAYLOAD_BYTES`
(1,048,576 bytes) on both sides. An `OperationInvocation` binds that payload
to a strongly typed journal transaction identifier and an attempt in the
inclusive 1 through `MAX_OPERATION_ATTEMPTS` (100) engine range.

Operations implement the object-safe, thread-safe `Operation` contract and
return either a bounded payload or a classified `OperationFailure::Retryable`
or `OperationFailure::Permanent`. Failure text must be a non-empty sanitized
`FailureMessage` of at most `MAX_OPERATION_FAILURE_MESSAGE_BYTES` (512 bytes).
Implementations must not include SQL, paths, secrets, panics, or backtraces in
that public text.

`OperationCatalog` is constructed atomically from at most
`MAX_REGISTERED_OPERATIONS` (128) operations. Construction rejects the entire
input on duplicate names or excess capacity with a typed `CatalogError`; no
partially registered catalog is observable. The completed catalog is immutable
and shareable, exposes names in lexical order, dispatches only by validated
name, and returns a typed `CatalogError::UnknownOperation` without invoking an
operation when lookup fails. Catalog debug output includes registered names
but never implementation internals, and payload/invocation debug output shows
only payload length plus `[REDACTED]`, never opaque bytes.

`built_in_catalog` constructs the complete fixed built-in set atomically and
propagates `BuiltInError` if a maintained constant ever violates a contract or
catalog invariant. Names are stable: `runtime.noop` ignores its input and
returns an empty payload, `runtime.echo` returns the exact opaque input, and
`runtime.require_utf8` returns valid UTF-8 bytes unchanged. Invalid UTF-8 is a
bounded `OperationFailure::Permanent` with a fixed payload-independent message;
input bytes are never decoded into diagnostics. All three operations are pure,
deterministic, thread-safe, clock-free, and I/O-free. Their output cannot exceed
`MAX_OPERATION_PAYLOAD_BYTES`: no-op emits zero bytes and the other operations
can only preserve an already validated input.

`RuntimeCoordinator` owns the immutable catalog plus synchronized registration
and poll accounting. `WorkerId` is a non-empty safe-ASCII identity bounded by
`MAX_WORKER_ID_BYTES` (64), and registration is atomic with a
`MAX_REGISTERED_WORKERS` (128) cap and typed duplicate, full, unknown, and busy
`RegistrationError` failures. Registry snapshots use stable lexical worker ordering. Registration,
heartbeats, and polls take caller-supplied `Timestamp` values: equal heartbeats
are idempotent, regressions are rejected, and runtime code never reads a clock.

`PollConcurrency` validates an inclusive 1 through `MAX_CONCURRENT_POLLS`
(1,024) limit. Poll slot reservation and per-worker accounting happen atomically
before dispatch. When full, `CoordinatorError::AtCapacity` is returned without
calling an operation. A scoped permit releases both counters after successful
output, classified operation failure, or catalog lookup failure; an active worker
cannot unregister. `PollError` preserves typed registration, coordinator,
catalog, and lifecycle causes.

`OperationInvocation` owns a cloneable `ExecutionControl` with idempotent
cooperative cancellation and an optional caller-defined deadline. Deadlines
must be later than their start and no more than
`MAX_RUNTIME_TIMEOUT_SECONDS` (86,400 seconds) away. `checkpoint` checks
cancellation first and treats the exact deadline as timed out; coordinator
polling performs the same check before reserving or dispatching. These failures
remain typed as `LifecycleError`, and no runtime code reads wall-clock time.

The coordinator lifecycle moves one way from `RuntimeLifecycle::Running` to
`Draining` to `Stopped`. `begin_shutdown` validates its bounded deadline and
atomically stops admission. Existing polls retain their scoped accounting and
may drain normally. Caller-driven `advance_shutdown` reports
`ShutdownOutcome::Draining` before the boundary; if all work finishes it
reports `Complete`, while at the exact deadline it cancels all remaining
execution controls and reports `TimedOut`. Shutdown never restarts, and both a
duplicate start and advancement before start are typed failures.

## End-to-end processing verification

`M04` and `M05` were each built and unit-tested as isolated crates. `LF-M09-001`
adds `crates/runtime/tests/end_to_end.rs`, the first test that actually
combines them into one realistic processing cycle: `Engine::claim_next`
durably claims a real, repository-persisted journal transaction,
`RuntimeCoordinator::poll` dispatches a registered built-in operation against
that exact claimed transaction id, and `Engine::complete_attempt` evaluates the
dispatch result and releases ownership. A successful cycle reaches
`Completion::Succeeded`, and its claim is immediately reclaimable afterward,
proving `complete_attempt` never leaves stale ownership behind; the underlying
`JournalTransaction` this claim protected is unchanged and still `Posted`.

This combined loop is also verified across a clean application restart: after
a full successful cycle, the `Engine` and its `ConnectionManager` are dropped
and a brand new `ConnectionManager` is opened against the same database file
(the same technique `crates/persistence` and `crates/engine` already use for
their own restart tests). Re-initialization is idempotent, the seeded
currency/account/journal data and the released claim state are both intact,
and a full second claim/poll/complete cycle succeeds immediately -- the loop is
not just readable after restart, it is still fully functional. A claim that
was never completed (a simulated crash) is durably protected across that same
restart: it stays exclusively owned until its `ClaimLease` boundary actually
elapses, and only then does a recovering claimant see it. Dispatching an
unregistered operation name is a typed `CatalogError::UnknownOperation` that
never touches engine claim state, and a permanent operation failure (invalid
UTF-8 through `runtime.require_utf8`) still reaches `Completion::PermanentlyFailed`,
releases its claim, and leaves the underlying `JournalTransaction` unchanged,
matching `LF-M04-003`'s terminal-result contract.

`LF-M09-002` closes the same combined-loop gap for retries: `end_to_end.rs`
adds a deterministic test-only `Operation` that fails with
`OperationFailure::Retryable` while the caller-supplied `invocation.attempt()`
is at or below a configured threshold and succeeds afterward, registered in
its own `OperationCatalog` rather than `built_in_catalog` since it is test
scaffolding, not new production surface. A real dispatch that returns
`OperationFailure::Retryable` is evaluated by `Engine::complete_attempt` into
`Completion::RetryScheduled` with the exact fixed `RetryPolicy` delay applied
to the caller-supplied evaluation time; the rescheduled work is unclaimable
one second before that exact availability and claimable at the exact
boundary, and the following dispatch attempt succeeds, reaching
`Completion::Succeeded` without ever mutating the underlying journal
transaction. Repeated real retryable failures that reach the configured
`RetryPolicy` attempt limit reach `Completion::RetriesExhausted` at the exact
attempt boundary and still release the durable claim, leaving the work
inspectable and cancellable rather than owned forever.

`LF-M09-003` verifies cancellation and concurrent processors in the same
combined loop. Cooperative cancellation is a runtime-only concern:
`ExecutionControl::cancel` called before a poll dispatches stops
`RuntimeCoordinator::poll` with a typed `PollError::Lifecycle(LifecycleError::Cancelled)`
before the operation's `execute` ever runs (proven with a deterministic
test-only counting operation) and releases no concurrency permit it never
held; it does not touch the engine's durable claim, so the caller must still
call `Engine::cancel` to reach `Completion::Cancelled` and release ownership,
after which the claim is immediately reclaimable and the underlying journal
transaction is unchanged. Concurrent processors are verified by seeding
several distinct journal transactions and running four real OS threads, each
with its own `Engine` (sharing one `ConnectionManager` clone against the same
database file, the same durable-sharing pattern `crates/engine`'s own
concurrent-recovery test already uses) and its own `RuntimeCoordinator` and
registered worker. Because `Completion::Succeeded` releases a claim the
instant it runs and a released claim is immediately reclaimable, a processor
records a journal as claimed in a shared exclusion set atomically with the
real repository claim -- both under one lock -- before it dispatches or
completes that journal, so no other processor's `claim_next` call can ever
observe a stale exclusion set for work another processor has already won.
Every seeded journal is processed to `Completion::Succeeded` by exactly one
processor with no duplicates and none left unclaimed.

`LF-M09-004` verifies duplicate-operation prevention and recovery invariants
in the same combined loop: `crates/engine`'s recovery mechanics
(`abandoned_claim_is_recovered_only_at_the_exact_expiry_boundary`,
`recovery_survives_restart_and_repeated_evaluation_is_idempotent`,
`concurrent_expiry_recovery_has_exactly_one_winner`) had only ever been proven
in isolation, without a real `RuntimeCoordinator` dispatch. A claim abandoned
by a simulated crash (dropped without completion or cancellation) is recovered
by a second `Engine` at its exact `ClaimLease` expiry boundary, dispatched
through a real `RuntimeCoordinator::poll`, and completed to
`Completion::Succeeded`, releasing the claim and leaving the underlying
journal transaction unchanged -- proving recovery restores the full
processing loop, not just claim ownership. A late completion from the
original, presumed-crashed owner is then rejected: once a recovering
processor has fully claimed, dispatched, and completed that same work, the
original owner's stale `ClaimedJournal` fails `Engine::complete_attempt` with
a typed `EngineError::Repository(RepositoryError::ClaimNotOwned)` rather than
silently double-processing already-finished work. Finally, several real OS
threads race to recover one abandoned claim, each with its own recovering
`Engine` and its own `RuntimeCoordinator` dispatching a shared deterministic
counting operation; exactly one thread wins the claim and reaches
`Completion::Succeeded`, and the operation's `execute` is invoked exactly
once across every racing recoverer, proving concurrent recovery cannot
dispatch the same operation twice.

## Application services

`crates/service` is the typed boundary future HTTP and CLI adapters call
instead of touching `persistence` or `domain` directly. `LF-M06-001`
implements primary resource services: `LedgerService` wraps one
`LedgerRepository` and exposes `create_currency`/`get_currency`,
`create_account`/`get_account`, and `post_journal_transaction`/
`get_journal_transaction`. Every method accepts raw, unvalidated input
(identifier and code text, integers, plain enums) and parses it through the
same validated domain constructors Rust callers use, so an external payload
can never bypass a domain invariant or a persistence limit. `ServiceError` is
a single typed enum wrapping every reachable domain validation error
(`IdError`, `CurrencyCodeError`, `CurrencyNameError`, `CurrencyError`,
`AccountCodeError`, `AccountNameError`, `AccountError`, `CalendarDateError`,
`PostingError`, `JournalTransactionError`) plus the persistence layer's
already-sanitized `RepositoryError`, so no SQL text, database path, or other
internal detail can reach a caller through this type.

`post_journal_transaction` constructs every posting from a `PostingInput`
and creates the transaction already `JournalTransactionStatus::Posted`:
posting is the primary, immediately observable capability `PROJECT_GOAL.md`
requires, and the atomic all-or-nothing write is the same
`LedgerRepository::insert_journal_transaction` used elsewhere. Account
creation reuses the repository's persisted-ancestor-chain check, so a
self-parent is rejected by domain construction
(`AccountError::SelfParent`) before storage is touched, while a missing
parent or a hierarchy cycle surfaces as a typed `RepositoryError` from the
write itself. Identifiers for every created resource are supplied by the
caller (not server-generated), so a duplicate id or account code is a typed
`RepositoryError::Conflict`, matching the immutable, non-overwriting
insert contract `DATABASE.md` documents.

`LF-M06-002` adds `AccountingPeriod`/`Reconciliation` persistence
(`create_accounting_period`/`get_accounting_period`,
`create_reconciliation`/`get_reconciliation`) and every remaining lifecycle
transition: `create_draft_journal_transaction`/
`post_draft_journal_transaction`/`void_journal_transaction` on a
`JournalTransaction`, `close_accounting_period`/`reopen_accounting_period`
on an `AccountingPeriod`, and `compare_reconciliation` on a
`Reconciliation`. Every transition method loads the current record, applies
the same domain transition method (`JournalTransaction::post`/`void`,
`AccountingPeriod::close`/`reopen`, `Reconciliation::compare`) Rust callers
use -- so an illegal transition (`JournalTransactionError::IllegalTransition`,
`AccountingPeriodError::IllegalTransition`,
`ReconciliationError::AlreadyCompared`/`CurrencyMismatch`) is rejected before
any write -- and then persists the change with
`LedgerRepository::transition_journal_transaction_status`/
`transition_accounting_period_status`/`transition_reconciliation_status`, an
atomic `UPDATE ... WHERE status = <observed status>`. If a concurrent caller
already transitioned the record, that conditional update affects zero rows
and surfaces as a typed `RepositoryError::Conflict` instead of silently
overwriting it. `ServiceError` now also wraps `AccountingPeriodError` and
`ReconciliationError`.

`LF-M06-003` implements history, event, and operational services.
`record_audit_event`/`get_audit_event`/`list_audit_events` and
`list_journal_history` expose the persistence layer's bounded keyset
pagination: `Page`, `PageSize`, `AuditEventCursor`, and
`JournalHistoryCursor` are re-exported from `persistence` so callers never
need that crate directly, and `after` is always an opaque cursor returned as
a previous page's `next_cursor`. `record_audit_event` parses
`AuditEventId`/`Timestamp`/`ActorId`/`EventSummary` through their validated
constructors before `LedgerRepository::insert_audit_event`; `ServiceError`
now also wraps `TimestampError`, `ActorIdError`, and `EventSummaryError`.

`account_balance` and `trial_balance` are the operational read models
`PROJECT_GOAL.md` requires ("Calculate account balances and trial balances
deterministically"), implemented on `LedgerRepository` and thinly wrapped by
`LedgerService`. Both sum only `Posted` postings: `Draft` postings are not
yet real, and voiding is a status change rather than an automatically
generated reversing entry, so a `Voided` transaction's original postings
must not double-count. Summation uses checked `i64` arithmetic per
currency/account rather than SQL `SUM`, so overflow is a typed
`RepositoryError::BalanceOverflow` instead of an imprecise floating-point
fallback. `account_balance(account_id)` returns `Vec<Money>`, one entry per
currency the account has posted activity in, ascending by currency code
(debit postings minus credit postings), and requires the account to exist
(`RepositoryError::NotFound` otherwise). `trial_balance(currency)` returns
`Vec<(AccountId, Money)>` for every account with posted activity in that
currency, ascending by account id; an unused or unregistered currency
simply yields an empty list. Because every posted transaction already
balances within a currency (`JournalTransactionError::Unbalanced`), a trial
balance's entries always sum to zero -- an invariant the test suite asserts
directly.

`LF-M06-004` completes bounded pagination across every primary resource.
`list_currencies` and `list_accounts` expose the same `Page`/`PageSize`
keyset-pagination contract already used for `list_audit_events`/
`list_journal_history`, through new `CurrencyCursor` and `AccountCursor`
types (re-exported from `persistence`), ordered ascending by each resource's
unique `code` column -- `currencies.code` is the table's primary key and
`accounts.code` is `UNIQUE`, so `code` alone is already a total order and no
second tie-breaking column is needed. `ServiceError` has, since `LF-M06-001`,
been a single typed enum wrapping every reachable domain validation error
plus the persistence layer's already-sanitized `RepositoryError`; no method
in `crates/service` panics on caller input, reads a clock, or can leak SQL
text, a database path, or any other internal detail through a returned
error.

## HTTP API and CLI

Both surfaces are adapters over the same service layer and therefore cannot
diverge in behavior:

- `crates/http-api` owns a reusable `HttpApi` foundation. Its observable
  version root is `GET /v1`; all later routes remain below `/v1`. Every
  response returns `X-Request-Id`: a caller value is accepted only when it is
  1..=`MAX_REQUEST_ID_BYTES` (128) visible ASCII bytes, otherwise the adapter
  returns `invalid_request_id` with a safe generated correlation id.
- Every HTTP failure returns `ErrorEnvelope` with a stable code, a safe
  message, structured `details`, and the same request id as the response
  header. `HttpError` explicitly classifies every `ServiceError` and
  `RepositoryError`; unavailable or corrupt storage becomes only
  `internal_error`, never raw SQL, a database path, or an internal diagnostic.
- `HttpApi` applies the configured `RequestBodyLimit` to the whole router and
  converts rejection into the same envelope as `request_body_too_large`.
  `ServerError::BindFailed` and `ServerError::ServeFailed` similarly omit the
  configured address and operating-system details.
- LF-M07-002 exposes primary resources through `POST /v1/currencies`,
  `GET /v1/currencies/{code}`, `POST /v1/accounts`,
  `GET /v1/accounts/{id}`, `POST /v1/journal-transactions`, and
  `GET /v1/journal-transactions/{id}`. Currency and account collections use
  `GET` with required `page_size` (1..=1,000) and optional opaque `after`;
  responses contain canonical domain JSON plus `next_cursor`. Create routes
  return 201 and persist caller-supplied identifiers; journal creation is the
  primary immediately-`posted` operation and remains balanced by currency.
  Strict request DTOs reject malformed JSON, unknown fields, malformed query
  parameters, invalid cursors, domain-invalid input, duplicates, and missing
  relationships through stable safe error categories.
- LF-M07-003 exposes journal lifecycle through
  `POST /v1/journal-transactions/drafts`,
  `POST /v1/journal-transactions/{id}/post`, and
  `POST /v1/journal-transactions/{id}/void`; accounting-period create/read and
  `/close`/`/reopen`; reconciliation create/read and `/compare`; immutable
  audit-event create/read and history at `GET /v1/audit-events`; journal
  history at `GET /v1/journal-transactions/history`;
  `GET /v1/accounts/{id}/balances`; and
  `GET /v1/trial-balances/{code}`. Audit and journal history collections require
  `page_size` (1..=1,000), accept only a prior `next_cursor`, and retain the
  service's ascending `(timestamp, id)` and `(date, id)` keyset order. Creates
  return 201; transitions and operations return canonical JSON. Cursor syntax
  is deterministic (`unix-seconds,uuid` for audit and `YYYY-MM-DD,uuid` for
  journal history) and every component is revalidated before storage access.
- LF-M07-004 exposes process liveness at `GET /health`, dependency-aware
  readiness at `GET /ready`, and Prometheus text metrics at `GET /metrics`.
  Readiness executes `LedgerRepository::readiness_check`, requiring reachable
  storage at `CURRENT_SCHEMA_VERSION`; failure returns only
  `{"status":"not_ready"}` with 503. Metrics contain aggregate request,
  rejection, in-flight, and response counters. The only label is the fixed
  five-value `status_class`, so request ids, paths, resource ids, and caller
  values can never create metric series.
- Every request competes for one configured `ConcurrencyLimit` permit before
  route execution. Exact-capacity admission succeeds; the next request fails
  immediately with 503 `concurrency_limit_exceeded`, retains request-id
  correlation, and never reaches a handler. `RequestPermit` makes this
  boundary deterministic to verify. `HttpApi::serve_with_shutdown` stops new
  listener admission after its caller-supplied signal, drains in-flight work
  for the configured `ShutdownTimeout`, and returns sanitized
  `ServerError::ShutdownTimedOut` if the bound expires.
- LF-M08-001 replaces the bootstrap parser with typed `serve`, `migrate`, and
  `config check` administrative commands. Each accepts one optional
  `--config <PATH>` plus the existing configuration overrides. `serve`
  validates configuration, migrates storage, and composes `LedgerService` with
  `HttpApi`; `migrate` reports the previous/current schema versions and applied
  count; `config check` is storage-free. Syntax failures exit 2 and actionable
  typed configuration, storage, bind, or serving failures exit 1.
- LF-M10-004: `serve` calls `HttpApi::serve_with_shutdown`, not
  `HttpApi::serve`, wired to a real process signal (`SIGTERM` and `SIGINT` on
  Unix via `tokio::signal::unix`, `ctrl_c` elsewhere) rather than an in-process
  future only. This closes a real release-readiness gap: the Dockerfile uses
  an exec-form `ENTRYPOINT`, so `ledgerforge` runs as container PID 1, where
  an unhandled `SIGTERM` is never applied by the kernel's default disposition
  -- without this wiring, `docker stop`/systemd/Kubernetes would never trigger
  a graceful drain. Black-box process tests
  (`crates/ledgerforge/tests/serve_acceptance.rs`) spawn the compiled binary
  on a real socket and confirm a real `SIGTERM` drains and exits cleanly
  (including at the exact 1ms minimum `ShutdownTimeout` boundary), that the
  listener is closed afterward, that a genuine HTTP round trip across
  currencies, accounts, and a journal transaction persists across that real
  restart boundary, that a malformed body over a real socket returns the
  sanitized `invalid_json` envelope, and that a second real process cannot
  bind an already-occupied real address.
- LF-M08-002 composes the same local `LedgerService` for currency `create`/`get`/`list`,
  account `create`/`get`/`list`, and immediate journal `post`/`get`. Resource
  commands migrate configured storage before access,
  preserve caller-supplied ids, and render deterministic human output. Lists
  use canonical-code keyset ordering, accept validated `--after` cursors and
  `--page-size` in 1..=1,000, and fall back to the configured
  `pagination.default_page_size`. Repeated
  `--posting ID,ACCOUNT_ID,debit|credit,CURRENCY,MINOR_UNITS` values remain
  bounded by `MAX_POSTINGS_PER_TRANSACTION`; service/domain construction
  enforces positive amounts, valid dates and identifiers, existing references,
  and balance by currency before the journal aggregate commits atomically.
  Duplicate options, malformed numeric/date/enum/posting inputs, and unknown
  flags are parser failures (exit 2); typed domain, conflict, reference, and
  sanitized storage failures exit 1.
- LF-M08-003 exposes the remaining local `LedgerService` behavior through
  journal `draft`/`post-draft`/`void`, period
  `create`/`get`/`close`/`reopen`, reconciliation
  `create`/`get`/`compare`, audit `record`/`get`/`list`, `journal history`,
  `balance account`, and `balance trial`. Audit history is ordered by
  `(timestamp, id)` and journal history by `(date, id)`; both use bounded
  1..=1,000 pages, the configured default, and opaque continuation cursors.
  Typed domain transitions enforce lifecycle and balance invariants.
- LF-M08-004 adds the global `--output human|json` selection. Human remains
  the default; JSON success and error output is one deterministic document,
  with stable `invalid_invocation`, `invalid_stdin`, and `command_failed`
  codes aligned with exit 2 versus exit 1. `journal post` and `journal draft`
  accept `--posting -`/`--posting=-` to read newline-delimited posting records
  from standard input. Reading is bounded at the inclusive
  `MAX_STANDARD_INPUT_BYTES` limit (1,048,576 bytes) before UTF-8 validation;
  empty lines are ignored and an empty record set is rejected. Input contents
  are never included in typed errors.
- Neither surface exposes raw SQL errors, database paths, credentials,
  panics, or backtraces (see `SECURITY.md`).

## Observability and limits

The HTTP layer propagates a bounded request identifier end-to-end, exports
bounded Prometheus metrics with one fixed low-cardinality label, enforces
configured request-body and concurrent-request limits, and provides graceful
shutdown that lets in-flight work finish only within its configured bound.
Runtime operation payloads and worker concurrency are independently bounded.

LF-M10-001 adds structured tracing and panic containment on top of that
foundation. The outermost `request_context` middleware times every request
and, after the response status is known, emits exactly one `tracing` event
named `http_request_completed` with fields `request_id`, `method`, `path`,
`status`, and `duration_ms`, at `INFO` for a 2xx/3xx response, `WARN` for
4xx, and `ERROR` for 5xx. Only those five fields are ever recorded: request
bodies, query strings, and headers other than the already-validated request
id are excluded by construction, so an invalid `X-Request-Id` or a
caller-supplied query value can never reach a log line. `ledgerforge::serve`
calls `ledgerforge::init_tracing` once at startup, which reads the standard
`RUST_LOG` environment variable through `tracing_subscriber::EnvFilter` and
falls back to `info` if it is absent or fails to parse; this is an
operational preference outside the `Config` precedence chain, so an invalid
filter never fails startup.

The innermost `catch_panic` middleware runs a handler inside its own spawned
task and converts a panic into the same safe `internal_error` `ErrorEnvelope`
as any other unavailable-storage failure, correlated with the request's own
id. The `tracing::error!` emitted for a caught panic carries only a fixed
`"request handler panicked"` message and the request id -- never the raw
panic payload, which could otherwise carry unsanitized dynamic content -- and
the router keeps serving subsequent requests normally afterward.

## Domain state diagrams

Every domain lifecycle transition lives in `crates/domain` and is enforced at
construction/mutation time before any repository write (see "Core
invariants" above). The diagrams below are the exhaustive state machines
those types implement, not aspirational behavior: any transition not drawn
is rejected with a typed error before mutation.

### JournalTransaction

```mermaid
stateDiagram-v2
    [*] --> Draft: create_draft_journal_transaction
    [*] --> Posted: post_journal_transaction (immediate)
    Draft --> Posted: post()
    Posted --> Voided: void()
    Voided --> [*]
```

`JournalTransaction::post` and `JournalTransaction::void` are the only two
legal transitions; any other call (`Draft -> Voided`, `Posted -> Posted`, or
transitioning a `Voided` transaction at all) returns
`JournalTransactionError::IllegalTransition { from, to }` before storage is
touched. `post_journal_transaction` (LF-M06-001) constructs an
already-`Posted` transaction directly rather than passing through `Draft`.
`Voided` is terminal: voiding is a status change, not an automatically
generated reversing entry (see "Known limitations" in `SECURITY.md`).

### AccountingPeriod

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> Closed: close()
    Closed --> Open: reopen()
```

`Open` and `Closed` are both reversible: `close()` and `reopen()` are the
only legal transitions, and calling either while already in its target
status returns `AccountingPeriodError::IllegalTransition { from, to }`. A
`Closed` period separately rejects new postings dated within its range
(`AccountingPeriodError::PeriodClosed`), independent of the status
transition itself.

### Reconciliation

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Matched: compare() [balances equal]
    Pending --> Discrepancy: compare() [balances differ]
    Matched --> [*]
    Discrepancy --> [*]
```

`compare()` is the only transition and is legal only from `Pending`;
re-comparing a `Matched` or `Discrepancy` record returns
`ReconciliationError::AlreadyCompared { status }`. Comparing balances in two
different currencies is rejected as `ReconciliationError::CurrencyMismatch`
before any status change. `Matched` and `Discrepancy` are terminal for a
given record: a new statement date is modeled as a new `Reconciliation`
rather than a re-compared one, matching the immutable-history pattern used
elsewhere in this crate.

## Configuration precedence

[`CONFIGURATION.md`](CONFIGURATION.md) is the operator-facing source of truth
for all setting names, defaults, limits, source spellings, and failure
behavior. This section records the architectural invariants behind that
interface.

The configuration crate currently defines four sections: SQLite database,
HTTP listener/request limits, runtime concurrency/shutdown, and pagination.
Its built-in defaults bind HTTP to loopback port `8080`, store data in
`ledgerforge.sqlite3`, cap request bodies at 1 MiB, allow 64 concurrent
requests, use a 30-second shutdown timeout, and default pages to 50 records.
Configuration newtypes reject zero, over-limit, empty, NUL-containing, and
overlong values at construction; database-path errors omit the supplied path.

The fixed inclusive limits are 4,096 UTF-8 bytes for a database path, 16 MiB
for an HTTP request body, 1,024 concurrent requests, 1,000 records per page,
and 300 seconds for graceful shutdown. These bounds are part of the public
configuration model and are exported as constants for adapters and tests.
In addition, the product of `http.request_body_limit` and
`runtime.max_concurrent_requests` must not exceed 64 MiB. This cross-field
invariant bounds aggregate request-body capacity; the built-in 1 MiB and
64-request defaults sit exactly on that inclusive boundary. Individually valid
scalar maxima therefore cannot always be combined.

`ConfigLoader` resolves values in this order, lowest to highest priority:

1. Built-in defaults
2. Optional configuration file
3. Environment variables
4. Command-line overrides

The configuration file is optional, but an explicitly supplied path must be
readable and valid UTF-8 TOML. Files are read through a hard 64 KiB bound and
unknown sections or keys are rejected. Its supported shape is:

```toml
[database]
path = "ledgerforge.sqlite3"

[http]
listen_addr = "127.0.0.1:8080"
request_body_limit = 1048576

[runtime]
max_concurrent_requests = 64
shutdown_timeout_ms = 30000

[pagination]
default_page_size = 50
```

Every file setting has one environment and command-line spelling:

| TOML setting | Environment variable | Command-line override |
|---|---|---|
| `database.path` | `LEDGERFORGE_DATABASE_PATH` | `--database-path` |
| `http.listen_addr` | `LEDGERFORGE_HTTP_LISTEN_ADDR` | `--http-listen-addr` |
| `http.request_body_limit` | `LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT` | `--http-request-body-limit` |
| `runtime.max_concurrent_requests` | `LEDGERFORGE_MAX_CONCURRENT_REQUESTS` | `--max-concurrent-requests` |
| `runtime.shutdown_timeout_ms` | `LEDGERFORGE_SHUTDOWN_TIMEOUT_MS` | `--shutdown-timeout-ms` |
| `pagination.default_page_size` | `LEDGERFORGE_DEFAULT_PAGE_SIZE` | `--default-page-size` |

CLI values accept either `--name value` or `--name=value`; positional arguments
are rejected. Unknown and duplicate CLI flags, duplicate injected environment keys, missing flag values,
malformed TOML, unreadable files, and invalid explicit values return typed
`LoadError` variants. Every source is validated before layering, so a later
override never hides invalid input from a lower-priority source. Diagnostics
omit configuration-file and database paths and never echo sensitive rejected
values.
The loader accepts environment pairs explicitly, keeping process environment
access at the future composition-root boundary and tests deterministic.

After precedence is resolved, `ConfigLoader` runs whole-configuration
validation and returns a typed `LoadError::InvalidCombination` when the
aggregate request limit is exceeded. Callers that construct or mutate the
public model directly run the same check with `Config::validate`.

The database path is treated as sensitive because it can disclose deployment,
tenant, or credential information. Its `Debug` representation is always
`[REDACTED]`; consequently debug output for `DatabaseConfig` and the complete
`Config` is safe by composition. Configuration-file paths, sensitive rejected
values, and database paths are absent from both display and debug forms of
loader errors. Non-sensitive listener and numeric limit settings remain visible
for operational diagnosis.

## Quality gates

`./scripts/fast-gate.sh` and `./scripts/full-gate.sh` are the source of truth
for what "passing" means; see `CONTRIBUTING.md` for how to run them and what
each checks.
