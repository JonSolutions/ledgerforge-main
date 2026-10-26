# LedgerForge

LedgerForge is a fully working accounting ledger that helps applications record financial activity accurately and keep a reliable history of what happened.

In simple terms, it acts like a digital accounting book. Money movements are recorded as balanced journal transactions, accounts can be organized into hierarchies, accounting periods can be managed, and important changes can be tracked later through audit history.

For example, an application could use LedgerForge to create currencies and accounts, record a transaction that moves value between accounts, check account balances, produce a trial balance, close an accounting period, and compare reconciliation records without changing the original accounting history.

LedgerForge stores its state persistently in SQLite, so ledger data remains available across restarts.

## What LedgerForge can do

- **Manage currencies** used by ledger entries.
- **Create and organize accounts** for assets, liabilities, income, expenses, and other accounting categories.
- **Record balanced double-entry journal transactions** with validated postings.
- **Support journal lifecycles** including draft, posted, and voided states.
- **Manage accounting periods** and their lifecycle.
- **Track reconciliation records** and compare reconciliation state.
- **Record audit events** so important activity can be reviewed later.
- **Provide journal and audit history** using bounded pagination.
- **Calculate account balances and trial balances** deterministically from posted activity.
- **Keep persistent state** in SQLite so data survives process restarts.
- **Process ledger work safely** with bounded scheduling, claims, retries, recovery, cancellation, and concurrency controls.
- **Provide a versioned HTTP API** for application-to-application access.
- **Provide a command-line interface** for administration and direct use.

## How you can use it

LedgerForge can be used in two main ways:

1. **From another application** - software can communicate with LedgerForge through its HTTP API to create and inspect ledger resources and perform supported accounting operations.
2. **From the command line** - a person can use the LedgerForge CLI to configure the program, run migrations, manage ledger resources, inspect history, and operate the service.

The sections below begin with the commands needed to explore LedgerForge and then provide architecture, verification, security, configuration, database, and deployment details for developers who want to go deeper.

## Quick start

See the available commands:

```sh
cargo run --bin ledgerforge -- --help
```

Check the current version:

```sh
cargo run --bin ledgerforge -- --version
```

For configuration details, see [`CONFIGURATION.md`](CONFIGURATION.md). For database behavior and persistence guarantees, see [`DATABASE.md`](DATABASE.md).

## Project status

LedgerForge is a fully functional Rust workspace containing the accounting domain model, configuration system, persistent SQLite storage, scheduling engine, bounded runtime, application services, versioned HTTP API, and command-line interface.

The repository includes automated verification for formatting, compilation, linting, tests, dependency policy, continuous integration, and container packaging.

## Workspace layout

LedgerForge is a Cargo workspace with one crate for each major architectural layer:

| Crate | Responsibility |
| --- | --- |
| `ledgerforge` | CLI entry point and application composition |
| `domain` | Validated accounting entities, identifiers, state transitions, and serialization |
| `configuration` | Defaults, validated settings, and file/environment/CLI precedence |
| `persistence` | SQLite connections, migrations, repositories, pagination, history, and durable claims |
| `engine` | Deterministic scheduling, retries, claims, recovery, and completion behavior |
| `runtime` | Operation contracts, worker coordination, bounded concurrency, and graceful shutdown |
| `service` | Typed accounting services shared by the HTTP API and CLI |
| `http-api` | Versioned HTTP endpoints, request handling, limits, health, readiness, and metrics |

## Documentation

- [`ARCHITECTURE.md`](ARCHITECTURE.md) - workspace boundaries, dependency direction, and cross-layer invariants.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) - local setup, development commands, style, tests, and contribution guidance.
- [`SECURITY.md`](SECURITY.md) - security posture and vulnerability reporting.
- [`CONFIGURATION.md`](CONFIGURATION.md) - settings, source precedence, limits, validation, and redaction.
- [`DATABASE.md`](DATABASE.md) - SQLite behavior, migrations, schema, and persistence guarantees.
- [`CHANGELOG.md`](CHANGELOG.md) - notable project changes.
- [`ROADMAP.md`](ROADMAP.md) - project history and planning.
- [`PROJECT_GOAL.md`](PROJECT_GOAL.md) - the product specification.

## Detailed implementation reference

This is a Cargo workspace (`Cargo.toml` is a virtual manifest with
`members = ["crates/*"]`). Each architectural layer described in
`PROJECT_GOAL.md` (domain, configuration, persistence, core engine, runtime,
service, HTTP API, CLI) is added as its own crate under `crates/` when its
milestone is implemented, so the workspace grows without needing to revisit
the root manifest. The `crates/ledgerforge` crate is the composition-root
binary. Its typed CLI provides `serve`, `migrate`, and `config check` alongside
currency `create`/`get`/`list`, account `create`/`get`/`list`, and immediate
journal `post`/`get` primary-resource commands. JSON output, standard input,
and lifecycle/history commands remain in later M08 items.
The completed `crates/domain` milestone provides validated accounting entities,
policy/state transitions, and invariant-preserving serde serialization for
future persistence and transport layers. `crates/configuration` provides the
typed application configuration model, bounded scalar settings, safe typed
construction errors, deterministic built-in defaults, and file/environment/CLI
source precedence. Whole-configuration validation bounds aggregate in-flight
request capacity, and diagnostics redact the database path at every nesting
level. See the dedicated [`CONFIGURATION.md`](CONFIGURATION.md) reference.
`crates/persistence` provides managed SQLite connections with mandatory foreign
keys, bounded lock waits, redacted typed failures, and transactional
forward-only migrations. Its repository facade provides immutable currency and
account records, atomic bounded journal/posting aggregate persistence,
immutable audit events, and deterministic bounded keyset pagination for audit
and journal history. It also provides durable exclusive journal work claims:
concurrent claim attempts have one winner, and opaque ownership tokens prevent
stale releases without mutating journal aggregates.
See [`DATABASE.md`](DATABASE.md). `crates/engine` initializes the core engine
and selects bounded journal candidate graphs deterministically. Scheduling
rejects missing, self, duplicate, and cyclic dependencies; requires every
dependency to be complete and `available_at` to have arrived; and orders
eligible work by priority descending, availability ascending, then journal
identifier ascending. One evaluation accepts at most
`MAX_SELECTION_CANDIDATES` candidates and each journal accepts at most
`MAX_DEPENDENCIES_PER_JOURNAL` dependencies. Selection atomically claims the
first unowned candidate and safely skips ordinary concurrent claim contention.
Claimed attempts use a deterministic completion state machine. `RetryPolicy`
permits 1 through `MAX_ATTEMPTS` (100) attempts with a fixed delay of at most
`MAX_RETRY_DELAY_SECONDS` (86,400). Retryable failures below the limit retain
scheduling metadata and receive an exact caller-time-based next availability;
the final retryable failure becomes `RetriesExhausted`. Success, permanent
failure, exhaustion, and `Cancelled` are terminal results. Every valid result
releases the durable claim, while release failures remain typed and sanitized.
Invalid attempt input and retry timestamp overflow are rejected before claim
mutation. Claims record the caller-supplied acquisition time and use a
`ClaimLease` of `DEFAULT_CLAIM_LEASE_SECONDS` (300) by default, configurable
from 1 through `MAX_CLAIM_LEASE_SECONDS` (86,400). At the exact expiry boundary
`claim_next` atomically replaces abandoned ownership. Concurrent and repeated
recovery evaluations are idempotent with exactly one winner, persist across
restart, and keep stale ownership tokens unable to release the replacement.
`crates/runtime` defines the bounded operation boundary combined with
`crates/engine` into a real claim/dispatch/complete processing loop (see
`LF-M09-001` below). Validated lowercase dotted `OperationName` values are limited by
`MAX_OPERATION_NAME_BYTES` (64), input and output `OperationPayload` values by
`MAX_OPERATION_PAYLOAD_BYTES` (1,048,576), sanitized failure messages by
`MAX_OPERATION_FAILURE_MESSAGE_BYTES` (512), and immutable catalogs by
`MAX_REGISTERED_OPERATIONS` (128). Invocation attempts share the engine's
inclusive `MAX_OPERATION_ATTEMPTS` limit (100). `OperationCatalog` rejects duplicate or
excessive registration atomically, lists names in stable lexical order, and
returns typed `CatalogError::UnknownOperation` failures. Operations classify
execution failures as `OperationFailure::Retryable` or
`OperationFailure::Permanent`. `built_in_catalog` atomically registers the
fixed `runtime.noop`, `runtime.echo`, and `runtime.require_utf8` operations and
returns a typed `BuiltInError` if maintained constants violate a contract.
No-op always returns an empty payload, echo returns the exact bounded opaque
input, and UTF-8 validation returns valid bytes unchanged or a bounded,
payload-independent permanent failure. Built-ins never read clocks, perform
I/O, or render payload contents.

`RuntimeCoordinator` provides clock-free worker registration, operation polling,
bounded concurrency, and explicit caller-timed heartbeats. `WorkerId` values use
safe ASCII and `MAX_WORKER_ID_BYTES` (64); each coordinator accepts at most
`MAX_REGISTERED_WORKERS` (128). `PollConcurrency` enforces an inclusive 1 through
`MAX_CONCURRENT_POLLS` (1,024) range. Slot reservation is atomic: a poll at the
configured limit returns typed `CoordinatorError::AtCapacity` without dispatch,
and every success or failure releases its slot. Registration rejects duplicates
atomically, busy workers cannot unregister, worker snapshots are identity-sorted,
and heartbeat timestamps may remain equal but never regress. Unknown workers,
unknown operations, invalid limits, and invalid heartbeat transitions remain typed
through `RegistrationError`, `CatalogError`, and `PollError`.

Every `OperationInvocation` carries an `ExecutionControl`. Callers may attach a
deadline with `with_deadline`; intervals are inclusive from 1 through
`MAX_RUNTIME_TIMEOUT_SECONDS` (86,400), and the exact deadline is timed out.
Cancellation is idempotent and cooperative: operations can call `checkpoint`
using caller-supplied time, while cancelled or expired work is rejected before
dispatch with a typed `LifecycleError`. The coordinator never reads a clock or
renders operation payloads.

Graceful shutdown has explicit `RuntimeLifecycle::Running`, `Draining`, and
`Stopped` states. `begin_shutdown` atomically rejects new polls, lets reserved
polls drain, and validates the same bounded interval. `advance_shutdown` uses a
caller-supplied timestamp; before the deadline it reports
`ShutdownOutcome::Draining`, completed work reaches `Complete`, and the exact
deadline returns `TimedOut` after cancelling every remaining invocation.
Repeated start attempts and advancing before start are typed failures.

`LF-M09-001` verifies `crates/engine` and `crates/runtime` together for the
first time: `crates/runtime/tests/end_to_end.rs` seeds a real currency,
accounts, and a balanced posted journal transaction, then drives a genuine
`Engine::claim_next` -> `RuntimeCoordinator::poll` (dispatching a built-in
operation against the claimed transaction id) -> `Engine::complete_attempt`
cycle to `Completion::Succeeded`. The released claim is immediately
reclaimable and the underlying journal transaction is unchanged. The same
loop is verified across a clean restart -- a fresh `ConnectionManager` against
the same database file re-initializes idempotently, the seeded data and
released claim state are intact, and a full second cycle succeeds
immediately -- while a claim left in flight by a simulated crash stays
exclusively owned until its `ClaimLease` boundary actually elapses. An
unregistered operation name is a typed `CatalogError::UnknownOperation` that
never touches claim state, and a permanent operation failure still reaches
`Completion::PermanentlyFailed`, releases its claim, and leaves the
underlying journal transaction unchanged.

`LF-M09-002` verifies retry-then-success and exhaustion the same way, with a
deterministic test-only operation that fails with `OperationFailure::Retryable`
through a configured attempt threshold and succeeds afterward: a real
retryable dispatch failure reaches `Completion::RetryScheduled` with the exact
fixed `RetryPolicy` delay, the rescheduled work is unclaimable one second
before that exact availability and claimable at the exact boundary, and the
next dispatch attempt succeeds without mutating the underlying journal
transaction. Repeated real retryable failures that reach the attempt limit
reach `Completion::RetriesExhausted` at the exact boundary and still release
the durable claim.

`LF-M09-003` verifies cancellation and concurrent processors together.
Cooperative cancellation (`ExecutionControl::cancel` before a poll dispatches)
stops `RuntimeCoordinator::poll` with a typed `PollError::Lifecycle(LifecycleError::Cancelled)`
before the operation ever executes, but never touches the engine's durable
claim -- the caller must still call `Engine::cancel` to reach
`Completion::Cancelled`, release ownership, and leave the claim immediately
reclaimable with the underlying journal unchanged. Concurrent processors are
verified with four real OS threads, each running its own `Engine` and
`RuntimeCoordinator` against one shared database, racing real
`claim_next`/`poll`/`complete_attempt` cycles over several seeded journals:
every journal is processed to `Completion::Succeeded` by exactly one
processor, with no duplicates and none left unclaimed.

`LF-M09-004` verifies duplicate-operation prevention and recovery invariants
in the same combined loop. A claim abandoned by a simulated crash is
recovered by a second `Engine` at its exact `ClaimLease` expiry boundary,
dispatched through a real `RuntimeCoordinator::poll`, and completed to
`Completion::Succeeded`, releasing the claim -- proving recovery restores the
full processing loop, not just claim ownership. A late completion from the
original, presumed-crashed owner is then rejected with a typed
`EngineError::Repository(RepositoryError::ClaimNotOwned)` once a recovering
processor has already finished that same work, preventing a duplicate
completion of already-processed work. Several real OS threads racing to
recover one abandoned claim, each with its own recovering `Engine` and
`RuntimeCoordinator` dispatching a shared counting operation, show exactly
one thread wins the claim and reaches `Completion::Succeeded`, with the
operation's `execute` invoked exactly once across every racer.

`crates/service` is the typed boundary the future HTTP API and CLI call
instead of touching persistence or domain directly. `LedgerService` wraps one
`LedgerRepository` and implements primary resource services:
`create_currency`/`get_currency`, `create_account`/`get_account`, and
`post_journal_transaction`/`get_journal_transaction`. Every method takes raw
caller input (identifier and code text, integers, plain enums) and parses it
through the same validated domain constructors Rust callers use, so external
payloads can never bypass a domain invariant or persistence limit. A single
typed `ServiceError` wraps every reachable domain validation error plus the
persistence layer's already-sanitized `RepositoryError`, so no SQL text,
database path, or other internal detail can reach a caller through this
type. `post_journal_transaction` builds every posting from a `PostingInput`
and creates the transaction already `Posted`, matching the atomic
all-or-nothing write `LedgerRepository::insert_journal_transaction` already
provides. Every created resource's identifier is caller-supplied, so a
duplicate id or account code is a typed `RepositoryError::Conflict`, and a
self-parenting account is rejected by domain construction
(`AccountError::SelfParent`) before storage is touched.

`LF-M06-002` adds `AccountingPeriod`/`Reconciliation` persistence
(`create_accounting_period`/`get_accounting_period`,
`create_reconciliation`/`get_reconciliation`) and every remaining lifecycle
transition: `create_draft_journal_transaction`/
`post_draft_journal_transaction`/`void_journal_transaction`,
`close_accounting_period`/`reopen_accounting_period`, and
`compare_reconciliation`. Each transition loads the current record, applies
the matching domain transition method so an illegal transition is rejected
before any write, then persists it through an atomic
`transition_*_status` repository update conditioned on the status just
observed; a concurrent transition that races ahead surfaces as a typed
`RepositoryError::Conflict` instead of being silently overwritten.

`LF-M06-003` adds history, event, and operational services.
`record_audit_event`/`get_audit_event`/`list_audit_events` and
`list_journal_history` expose the persistence layer's bounded keyset
pagination through `Page`/`PageSize`/`AuditEventCursor`/
`JournalHistoryCursor` (re-exported from `persistence` so callers never need
that crate directly); `after` is always an opaque cursor returned by a
previous page. `account_balance` and `trial_balance` are the operational
read models `PROJECT_GOAL.md` requires ("Calculate account balances and
trial balances deterministically"): `account_balance` returns one `Money`
per currency an account has `Posted` activity in (debit postings minus
credit postings, ascending by currency code), and `trial_balance` returns
the net balance of every account with `Posted` activity in a given
currency, ascending by account id -- its entries always sum to zero because
every posted transaction balances within a currency. Both sum with checked
`i64` arithmetic (typed `RepositoryError::BalanceOverflow` on overflow
instead of an imprecise floating-point fallback); `Draft` postings are not
yet real and a `Voided` transaction's original postings are excluded rather
than automatically reversed, so only `Posted` transactions contribute.
`LF-M06-004` completes bounded pagination across every primary resource:
`list_currencies` and `list_accounts` expose the same `Page`/`PageSize`
keyset-pagination contract through `CurrencyCursor` and `AccountCursor`
(re-exported from `persistence`), ordered ascending by each resource's
unique `code` column -- the same total-order guarantee `journal_history` and
`audit_events` already rely on for `(date, id)`/`(timestamp, id)` ordering.
`ServiceError` has, since `LF-M06-001`, been a single typed enum wrapping
every reachable domain validation error plus the persistence layer's
already-sanitized `RepositoryError`; no method in `crates/service` panics on
caller input, reads a clock, or can leak SQL text, a database path, or any
other internal detail through a returned error.

`crates/http-api` provides the M07 HTTP API. `HttpApi` composes a validated
configuration with `LedgerService` and exposes the
version root at `GET /v1`, binds the configured listener with sanitized
`ServerError::BindFailed`/`ServerError::ServeFailed` diagnostics, and applies
the configured `RequestBodyLimit` to every route. Every response includes
`X-Request-Id`; supplied ids must contain 1..=`MAX_REQUEST_ID_BYTES` (128)
visible ASCII bytes, while missing or invalid ids receive deterministic safe
correlation ids. Every failure is an `ErrorEnvelope` containing a stable code,
safe message, structured details, and that same request id. `HttpError` maps
all `ServiceError`/`RepositoryError` categories without exposing SQL, database
paths, or internal diagnostics. LF-M07-002 implements primary routes:
`POST /v1/currencies`,
`GET /v1/currencies/{code}`, `POST /v1/accounts`, `GET /v1/accounts/{id}`,
`POST /v1/journal-transactions`, and `GET /v1/journal-transactions/{id}`.
`GET /v1/currencies` and `GET /v1/accounts` require a bounded `page_size`
(1..=1,000), accept the previous page's optional `after` cursor, and return
ascending canonical `items` plus `next_cursor`. Creates return HTTP 201;
journal creation immediately persists a balanced `posted` transaction.
Payloads are strict JSON: malformed JSON, unknown fields, invalid domain data,
duplicates, missing relationships, invalid query values, and unavailable
storage all use stable safe envelope categories. LF-M07-003 adds journal routes
`POST /v1/journal-transactions/drafts`,
`POST /v1/journal-transactions/{id}/post`, and
`POST /v1/journal-transactions/{id}/void`; accounting-period create/read and `/close`/`/reopen`;
reconciliation create/read and `/compare`; audit-event create/read; account
balances at `GET /v1/accounts/{id}/balances`; and trial balances at
`GET /v1/trial-balances/{code}`. `GET /v1/audit-events` and
`GET /v1/journal-transactions/history` require `page_size` (1..=1,000) and
return stable `(timestamp, id)`/`(date, id)` keyset `next_cursor` values.
Creates return 201, all cursor fields are validated before storage access, and
illegal lifecycle transitions use the safe typed error envelope. LF-M07-004
adds `GET /health`, `GET /ready` backed by
`LedgerRepository::readiness_check`, and Prometheus `GET /metrics`.
Metrics expose aggregate requests, rejected requests, in-flight requests, and
responses labeled only by the fixed `status_class`; request ids, paths, and
resource ids never become labels. The configured `ConcurrencyLimit` admits
exactly that many requests and fails the next immediately with a correlated
503 `concurrency_limit_exceeded`. `HttpApi::serve_with_shutdown` drains
in-flight work after a shutdown signal only through the configured
`ShutdownTimeout`, returning sanitized `ServerError::ShutdownTimedOut` on
expiry.

LF-M10-001 completes observability and safety around the same request path.
Every request emits exactly one structured `tracing` event named
`http_request_completed` carrying `request_id`, `method`, `path`, `status`,
and `duration_ms`; a 2xx/3xx response logs at `INFO`, 4xx at `WARN`, and 5xx
at `ERROR`. Request bodies, query strings, and headers other than the
validated request id are never included, so a rejected caller-supplied
`X-Request-Id` (or any secret embedded in a query string) never reaches a log
line. `serve` initializes this subscriber once via `ledgerforge::init_tracing`;
verbosity follows the standard `RUST_LOG` environment variable and falls back
to `info` if it is absent or invalid, since log verbosity is an operational
preference rather than a validated `Config` value. A handler panic is caught
by the innermost `catch_panic` middleware before it can crash a connection or
leak its payload: the caller receives the same safe `internal_error` envelope
as any other unavailable-storage failure, while the operator-only `tracing`
log records only a fixed `"request handler panicked"` message and the
correlated request id, never the raw panic payload.

The administrative CLI uses the same validated configuration and persistence
types as the server. `serve` resolves configuration, applies pending
forward-only migrations, and starts the versioned HTTP API; `migrate` applies
migrations without serving and reports previous/current schema versions plus
the applied count; `config check` validates scalar and aggregate limits without
opening storage. Each accepts one optional `--config <PATH>` and the overrides
in [`CONFIGURATION.md`](CONFIGURATION.md). Parser failures exit 2; typed
configuration, storage, bind, and serving failures exit 1.

`serve` calls `HttpApi::serve_with_shutdown`, wired to a real `SIGTERM`/`SIGINT`
signal (`tokio::signal::unix` on Unix, `ctrl_c` elsewhere) rather than the
plain `HttpApi::serve` future. Because the Dockerfile's `ENTRYPOINT` runs
`ledgerforge` as container PID 1, an unhandled `SIGTERM` is never applied by
the kernel's default disposition -- without this wiring, `docker
stop`/systemd/Kubernetes could never trigger a graceful drain. Black-box
process tests in `crates/ledgerforge/tests/serve_acceptance.rs` spawn the
compiled binary on a real socket and confirm a real `SIGTERM` drains and
exits cleanly, including at the exact 1ms minimum `ShutdownTimeout` boundary,
that a full HTTP round trip persists across that real restart boundary, that
a malformed body over a real socket is sanitized, and that a second real
process cannot bind an already-occupied real address.

Primary-resource commands use the same `LedgerService` and SQLite repository
as the HTTP API. Lists are ordered by canonical code, accept `--page-size`
(1..=1,000) and an opaque `--after` value, and otherwise use the configured
`pagination.default_page_size`. Journal postings repeat the bounded
`--posting ID,ACCOUNT_ID,debit|credit,CURRENCY,MINOR_UNITS` option; a post is
atomic, immediately immutable, and must balance per currency. Human output is
stable, and parser failures exit 2 while typed domain, conflict, reference,
configuration, and sanitized storage failures exit 1.

Lifecycle commands add balanced journal drafts plus `post-draft` and `void`,
accounting-period `create`/`get`/`close`/`reopen`, and reconciliation
`create`/`get`/`compare`. Operational reads are `balance account` and
`balance trial`. Immutable audit events support `record`/`get`/`list`, while
`journal history` returns complete aggregates. Audit history and journal
history use the configured default page size unless `--page-size` is supplied,
enforce 1..=1,000, and accept only the exact opaque `next_cursor` emitted by a
previous page.

Every runnable command accepts `--output human|json`; human is the default.
JSON mode writes one deterministic JSON document to stdout on success and one
safe error document to stderr on failure. Its stable error codes distinguish
`invalid_invocation` (exit 2), `invalid_stdin` (exit 1), and `command_failed`
(exit 1). For `journal post` and `journal draft`, `--posting -` (or
`--posting=-`) reads newline-delimited posting records from standard input,
ignores empty lines, requires UTF-8 and at least one record, and enforces the
inclusive `MAX_STANDARD_INPUT_BYTES` limit of 1,048,576 bytes before parsing.

A complete CLI walkthrough -- currency, a two-account hierarchy, an immediate
post, a draft taken through post-draft and void, a period taken through
close and reopen, a reconciliation taken through compare, both read models,
an audit event, and JSON/stdin output -- looks like this:

```console
ledgerforge config check --config ledgerforge.toml
ledgerforge migrate --database-path ledgerforge.sqlite3
ledgerforge serve --http-listen-addr 127.0.0.1:8080
ledgerforge currency create --database-path ledgerforge.sqlite3 --code USD --name 'US Dollar' --minor-unit-scale 2
ledgerforge account create --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000101 --code 1000 --name Cash --kind asset
ledgerforge account create --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000102 --code 4000 --name Revenue --kind revenue
ledgerforge account list --database-path ledgerforge.sqlite3 --page-size 100
ledgerforge journal post --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000201 --occurred-at 2026-08-15 \
  --posting 00000000-0000-0000-0000-000000000301,00000000-0000-0000-0000-000000000101,debit,USD,10000 \
  --posting 00000000-0000-0000-0000-000000000302,00000000-0000-0000-0000-000000000102,credit,USD,10000
ledgerforge journal get --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000201
ledgerforge journal draft --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000202 --occurred-at 2026-08-16 \
  --posting 00000000-0000-0000-0000-000000000303,00000000-0000-0000-0000-000000000101,debit,USD,2500 \
  --posting 00000000-0000-0000-0000-000000000304,00000000-0000-0000-0000-000000000102,credit,USD,2500
ledgerforge journal post-draft --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000202
ledgerforge journal void --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000202
ledgerforge journal history --database-path ledgerforge.sqlite3 --page-size 100
ledgerforge period create --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000401 --start 2026-01-01 --end 2026-12-31
ledgerforge period close --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000401
ledgerforge period reopen --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000401
ledgerforge reconciliation create --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000501 --account-id 00000000-0000-0000-0000-000000000101 --currency USD --statement-minor-units 12500 --as-of 2026-08-16
ledgerforge reconciliation compare --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000501 --currency USD --minor-units 12500
ledgerforge balance account --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000101
ledgerforge balance trial --database-path ledgerforge.sqlite3 --currency USD
ledgerforge audit record --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000601 --recorded-at 1755302400 --actor-id ops-1 --summary 'reconciled cash against August statement'
ledgerforge audit list --database-path ledgerforge.sqlite3 --page-size 100
printf '%s\n' "$DEBIT_POSTING" "$CREDIT_POSTING" | ledgerforge journal post --database-path ledgerforge.sqlite3 --id 00000000-0000-0000-0000-000000000203 --occurred-at 2026-08-17 --posting - --output json
```

The equivalent HTTP API walkthrough (all caller-supplied UUIDs must be
non-nil) exercises every route the CLI above does:

```console
curl -i -X POST http://127.0.0.1:8080/v1/currencies \
  -H 'Content-Type: application/json' -H 'X-Request-Id: setup-1' \
  -d '{"code":"USD","name":"US Dollar","minor_unit_scale":2}'
curl -i -X POST http://127.0.0.1:8080/v1/accounts \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000111","code":"1000","name":"Cash","kind":"asset"}'
curl -i -X POST http://127.0.0.1:8080/v1/accounts \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000112","code":"4000","name":"Revenue","kind":"revenue"}'
curl 'http://127.0.0.1:8080/v1/accounts?page_size=100'
curl -i -X POST http://127.0.0.1:8080/v1/journal-transactions \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000211","occurred_at":{"year":2026,"month":8,"day":15},"postings":[{"id":"00000000-0000-0000-0000-000000000311","account_id":"00000000-0000-0000-0000-000000000111","direction":"debit","currency_code":"USD","minor_units":10000},{"id":"00000000-0000-0000-0000-000000000312","account_id":"00000000-0000-0000-0000-000000000112","direction":"credit","currency_code":"USD","minor_units":10000}]}'
curl 'http://127.0.0.1:8080/v1/journal-transactions/00000000-0000-0000-0000-000000000211'
curl -i -X POST http://127.0.0.1:8080/v1/journal-transactions/drafts \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000212","occurred_at":{"year":2026,"month":8,"day":16},"postings":[{"id":"00000000-0000-0000-0000-000000000313","account_id":"00000000-0000-0000-0000-000000000111","direction":"debit","currency_code":"USD","minor_units":2500},{"id":"00000000-0000-0000-0000-000000000314","account_id":"00000000-0000-0000-0000-000000000112","direction":"credit","currency_code":"USD","minor_units":2500}]}'
curl -i -X POST http://127.0.0.1:8080/v1/journal-transactions/00000000-0000-0000-0000-000000000212/post
curl -i -X POST http://127.0.0.1:8080/v1/journal-transactions/00000000-0000-0000-0000-000000000212/void
curl 'http://127.0.0.1:8080/v1/journal-transactions/history?page_size=100'
curl -i -X POST http://127.0.0.1:8080/v1/accounting-periods \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000411","start":{"year":2026,"month":1,"day":1},"end":{"year":2026,"month":12,"day":31}}'
curl -i -X POST http://127.0.0.1:8080/v1/accounting-periods/00000000-0000-0000-0000-000000000411/close
curl -i -X POST http://127.0.0.1:8080/v1/accounting-periods/00000000-0000-0000-0000-000000000411/reopen
curl -i -X POST http://127.0.0.1:8080/v1/reconciliations \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000511","account_id":"00000000-0000-0000-0000-000000000111","currency_code":"USD","statement_minor_units":12500,"as_of":{"year":2026,"month":8,"day":16}}'
curl -i -X POST http://127.0.0.1:8080/v1/reconciliations/00000000-0000-0000-0000-000000000511/compare \
  -H 'Content-Type: application/json' \
  -d '{"currency_code":"USD","minor_units":12500}'
curl 'http://127.0.0.1:8080/v1/accounts/00000000-0000-0000-0000-000000000111/balances'
curl 'http://127.0.0.1:8080/v1/trial-balances/USD'
curl -i -X POST http://127.0.0.1:8080/v1/audit-events \
  -H 'Content-Type: application/json' \
  -d '{"id":"00000000-0000-0000-0000-000000000611","recorded_at_unix_seconds":1755302400,"actor_id":"ops-1","summary":"reconciled cash against August statement"}'
curl 'http://127.0.0.1:8080/v1/audit-events?page_size=100'
curl 'http://127.0.0.1:8080/v1/currencies?page_size=100'
curl 'http://127.0.0.1:8080/health'
curl 'http://127.0.0.1:8080/ready'
curl 'http://127.0.0.1:8080/metrics'
```

## Repository quality policy

- `rustfmt.toml` pins formatting to the workspace's Rust 2024 edition style so
  `cargo fmt --all -- --check` is deterministic across machines.
- `deny.toml` is a strict, explicit [`cargo-deny`](https://embarkstudios.github.io/cargo-deny/)
  policy: only crates.io-sourced dependencies are trusted (git and unknown
  registries are denied), only a pre-approved set of permissive licenses is
  allowed, duplicate dependency versions and wildcard version requirements are
  denied, and no security advisory is pre-ignored.
- `Cargo.lock` is committed so builds and the dependency policy are checked
  against exact, reproducible dependency versions.

## Continuous integration

`.github/workflows/ci.yml` runs on every push to `main` and on every pull
request, as eight independent required jobs, none of which use
`continue-on-error` or otherwise suppress failures:

- **quality** - format check, workspace check, Clippy (`-D warnings`), unit
  and integration tests, doc tests, and the Git whitespace check.
- **nextest** - the same test suite run under `cargo-nextest`.
- **coverage** - `cargo llvm-cov` generates `coverage/lcov.info` and uploads
  it as a build artifact for review.
- **release** - `cargo build --release --workspace --all-features --locked`.
- **shellcheck** - lints every `scripts/*.sh` file.
- **audit** - `cargo audit` against the RustSec advisory database.
- **policy** - `cargo-deny check` (advisories, bans, licenses, sources).
- **docker** - builds the `Dockerfile` image and asserts the container's
  entrypoint runs as a non-root user.

A `crates/ledgerforge/tests/docs.rs` test
(`ci_workflow_declares_every_required_job_and_command`) fails if any of these
jobs or their required command is ever silently removed from the workflow
file.

## Docker image

`Dockerfile` is a two-stage build: a `rust:1.97.1-bookworm` builder compiles
the release `ledgerforge` binary with the workspace-pinned toolchain, and a
`debian:bookworm-slim` runtime image copies in only that binary and runs it
as a dedicated, non-login `ledgerforge` system user (never root). Build and
run it locally with:

```sh
docker build --tag ledgerforge .
docker run --rm ledgerforge --help
```

`.dockerignore` excludes `target/`, `.git/`, `coverage/`, and agent runtime
directories from the build context.

## Local verification

Run the fast gate during development (format, check, Clippy, tests, doc
tests, whitespace):

```sh
./scripts/fast-gate.sh
```

Run the complete gate before a milestone or release review (fast gate plus
nextest, `cargo audit`, `cargo deny check`, coverage, the release build,
shellcheck, and the Docker image build):

```sh
./scripts/full-gate.sh
```

## Engineering principles

- Implement real observable behavior.
- Keep tests deterministic.
- Use typed errors and bounded inputs.
- Never weaken checks to obtain a passing build.
- Do not manufacture project history.
