# Database

LedgerForge uses one SQLite database. The `persistence` crate owns connection
setup and schema migration; callers must obtain connections from
`ConnectionManager` rather than opening SQLite directly.

## Connection invariants

Every managed connection enables `PRAGMA foreign_keys = ON`. File-backed
databases use write-ahead logging (`journal_mode = WAL`) so readers do not
block the single SQLite writer. Lock contention waits for 5 seconds by
default. An explicit `BusyTimeout` may be from 1 millisecond through 60,000
milliseconds, inclusive; zero, sub-millisecond, and larger values are rejected
before a connection is opened.

Database paths are sensitive. `ConnectionManager` debug output redacts its
path as `[REDACTED]`, and public `StorageError` display/debug output contains neither paths,
raw SQLite errors, nor SQL text. Open, connection-configuration, incompatible
schema, and migration failures have distinct stable variants.

## Migration contract

Migrations are embedded in the application, numbered from 1 without gaps,
forward-only, and applied in ascending order. `schema_migrations` records the
version and immutable migration name. Startup rejects a database with a newer,
missing, renamed, or otherwise inconsistent history rather than guessing how
to repair it.

Each pending migration and its history record commit in one immediate SQLite
transaction. If any statement fails, that migration leaves neither partial
schema objects nor a version record. Re-running migration on a current database
is a no-op, including after a clean process restart. Version 1 is named
`initial_ledger_schema`. Version 2 is named `journal_claims` and adds durable,
exclusive work ownership without changing historical journal rows; the public
`CURRENT_SCHEMA_VERSION` is `2`.

## Version 1 schema

The initial strict schema contains:

- `currencies`
- hierarchical `accounts`
- `accounting_periods`
- `journal_transactions` and their `postings`
- `reconciliations`
- deterministically ordered `audit_events`
- `schema_migrations`

Foreign keys use restrictive deletion. Scalar checks mirror durable domain
shapes: integer minor units, known snake-case states and kinds, bounded text,
positive posting amounts, and valid period ordering.

## Repository contract

`LedgerRepository` stores and loads validated currencies, hierarchical
accounts, and journal transaction aggregates. Inserts are immutable: an
existing identifier or account code returns `RepositoryError::Conflict` and
does not replace stored data. Missing records and missing foreign-key targets
have distinct `NotFound` and `MissingReference` variants. Account insertion
walks the complete persisted parent chain and rejects a missing parent or a
cycle before writing.

A journal header and every posting commit in one SQLite transaction. A
duplicate posting, missing account/currency, lock failure, or any other child
write failure rolls the entire aggregate back, including its header. One
journal transaction may contain at most 1,000 postings, inclusive
(`MAX_POSTINGS_PER_TRANSACTION`); oversized aggregates fail before opening a
write transaction. Loaded postings use stable identifier order. The domain
constructor is reapplied after loading, so invalid or unbalanced stored data
returns `InvalidStoredData` rather than entering the application.

`AuditEvent` records are immutable and round-trip through validated
`AuditEventId`, `Timestamp`, `ActorId`, and `EventSummary` values. Duplicate
event identifiers return `RepositoryError::Conflict`; malformed persisted
rows return `InvalidStoredData`. Both individual events and complete journal
aggregates remain available after a clean application restart.

Audit history uses ascending `(occurred_at_unix_seconds, id)` order. Journal
history uses ascending `(occurred_at, id)` order and returns complete
transaction/posting aggregates. Both APIs use keyset cursors rather than
offsets, so equal timestamps or dates are resolved by the strongly typed
identifier and pages neither overlap nor skip existing rows. Callers cannot
inspect or construct cursor fields. A `Page` includes a continuation cursor
only when another row exists.

Every requested `PageSize` is validated before database access. Values from 1
through the inclusive `MAX_PAGE_SIZE` of 1,000 are accepted; zero and larger
requests return `RepositoryError::InvalidPageSize`. The cap matches the
configuration layer's pagination maximum. Repository errors intentionally
contain no raw SQL, SQLite diagnostics, or database paths; opening unavailable
storage is classified as `ReadFailed` or `WriteFailed` according to the
attempted operation.

Tests always use a unique temporary directory and database, so they neither
share state nor depend on a machine-specific path.

## Accounting periods, reconciliations, and status transitions

`LedgerRepository` also stores and loads `AccountingPeriod` and
`Reconciliation` records: `insert_accounting_period`/`accounting_period` and
`insert_reconciliation`/`reconciliation` follow the same immutable-insert,
typed-`NotFound`/`Conflict`/`MissingReference` contract as every other
resource. `Reconciliation` inserts enforce the `accounts(id)` and
`currencies(code)` foreign keys, so a missing account or currency is a typed
`MissingReference` rather than an orphaned row.

`JournalTransaction`, `AccountingPeriod`, and `Reconciliation` status changes
(`transition_journal_transaction_status`, `transition_accounting_period_status`,
`transition_reconciliation_status`) never trust an in-memory value: each is a
single `UPDATE ... WHERE id = ?1 AND status = ?2` conditioned on the exact
status the caller last observed. Zero affected rows -- whether the record
never existed or a concurrent caller already transitioned it -- is
`RepositoryError::Conflict`; `LedgerService` callers already rule out the
"never existed" case with a prior read, so a `Conflict` here means a
concurrent transition raced ahead. This keeps every lifecycle change atomic
without holding a long-lived database lock across the domain validation step.

## Account balance and trial balance

`LedgerRepository::account_balance(account_id)` and `trial_balance(currency)`
compute `PROJECT_GOAL.md`'s required "account balances and trial balances
deterministically" capability directly from stored postings; nothing caches
or denormalizes a running balance. Both sum only `Posted` journal
transactions' postings: a `Draft` transaction has not happened yet, and
voiding (`transition_journal_transaction_status` to `Voided`) is a status
change, not an automatically generated reversing entry, so a voided
transaction's original postings must never be counted. Summation is done in
Rust with checked `i64` arithmetic per currency/account, not SQL `SUM`
(which can silently fall back to an imprecise floating-point result on
overflow); overflow is the typed `RepositoryError::BalanceOverflow`.

`account_balance` returns one `Money` per currency the account has posted
activity in, ascending by currency code, each the net of debit postings
minus credit postings. It requires the account to exist
(`RepositoryError::NotFound` otherwise); an existing account with no posted
activity returns an empty list rather than a zero balance in an arbitrary
currency. `trial_balance` returns `(AccountId, Money)` for every account
with posted activity in the requested currency, ascending by account id; an
unused or unregistered currency simply returns an empty list. Because every
posted transaction already balances debits and credits within a currency,
a trial balance's entries always sum to zero.

## Currency and account listing

`LedgerRepository::currencies` and `accounts` complete bounded, deterministic
pagination across every primary resource. Both use the same `Page`/`PageSize`
keyset contract as `audit_events`/`journal_history`, but with a single-column
cursor: `currencies.code` is the table's `PRIMARY KEY` and `accounts.code` is
`UNIQUE`, so ascending `code` order alone is already a total order and no
second tie-breaking column is required. `CurrencyCursor` and `AccountCursor`
are opaque -- callers cannot inspect or construct their fields -- and, like
every other keyset page, `Page.next_cursor` is present only when another row
exists. `PageSize` validation (1 through the inclusive `MAX_PAGE_SIZE` of
1,000) and sanitized `ReadFailed` classification on unavailable storage are
identical to every other bounded listing.

## Atomic journal claims

`LedgerRepository::claim_journal_transaction` atomically inserts one exclusive
claim for an existing journal transaction. SQLite's unique transaction key and
conditional insert guarantee that concurrent managed connections produce
exactly one owner; every loser receives `RepositoryError::AlreadyClaimed`.
Claims persist across clean application restarts and do not mutate the
immutable journal aggregate. Schema version 3 records a bounded Unix-seconds
acquisition timestamp. `recover_expired_journal_claim` conditionally replaces
the claimant, opaque token, and acquisition time only when the stored claim is
at or before the caller-supplied expiry boundary. The update is atomic, so
replayed and concurrent recovery attempts have one winner.

Claimant identifiers are trimmed, non-empty text with an inclusive
`MAX_CLAIMANT_ID_LENGTH` of 128 Unicode characters. Empty and oversized values
are rejected by `ClaimantId::parse` before database access. Each acquired
`JournalClaim` also carries a private random ownership token. Release matches
the transaction, claimant, and token in one conditional delete, so a stale
handle cannot release a later claim even when the same claimant reacquires it;
that failure is `RepositoryError::ClaimNotOwned`. The token is inaccessible and
redacted from debug output. The engine supplies all acquisition and expiry
times and the validated lease policy; persistence never reads a clock.
