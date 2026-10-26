# Security Policy

## Supported versions

LedgerForge is a pre-1.0 portfolio project developed in milestone waves (see
`ROADMAP.md`). There is no long-term support branch; security fixes land on
`main` at the current development version. There is no public deployment of
this service - it is not currently intended to process real financial data.

## Reporting a vulnerability

If you find a security issue, please report it privately rather than opening
a public GitHub issue:

- Email: gathurukelvinndungu@gmail.com
- Include: affected version/commit, a description of the issue, and, if
  possible, steps to reproduce.

You should expect an initial response within a few days. Please allow time
to investigate and release a fix before any public disclosure.

## Security posture

These properties are enforced today and are expected to hold as the project
grows (see `ARCHITECTURE.md` for where each layer lives):

- **No `unsafe` code.** `unsafe_code = "forbid"` is set at the workspace
  level in `Cargo.toml`.
- **Dependency policy.** `deny.toml` restricts dependencies to crates.io,
  denies unmatched/unknown licenses, denies duplicate dependency versions and
  wildcard version requirements, and does not pre-ignore any advisory.
  `cargo audit` and `cargo deny check` both run in CI on every push and pull
  request (`.github/workflows/ci.yml`) and in `./scripts/full-gate.sh`.
- **Non-root container.** The `Dockerfile` runtime stage runs as a dedicated,
  non-login `ledgerforge` system user, never root; CI independently verifies
  the running container's UID is non-zero.
- **No secrets or internals in output.** Public HTTP responses, CLI output,
  and logs must never expose database paths, credentials, raw SQL errors,
  panic messages, or backtraces. `crates/ledgerforge/tests/cli.rs` includes a
  regression tests asserting administrative storage failures never leak the
  configured database path, SQL, panic, or backtrace text. Parser errors quote
  only caller-supplied argument tokens; configuration and operational failures
  retain their sanitized typed error categories.
- **Safe HTTP failures and correlation.** `crates/http-api` maps typed service
  and repository failures to a stable JSON `ErrorEnvelope` and never renders
  their internal diagnostic text. Every response carries `X-Request-Id`;
  caller-supplied values are bounded to 128 visible ASCII bytes. Listener and
  serving errors omit socket addresses and operating-system details, and the
  configured `RequestBodyLimit` rejects oversized requests with the same safe
  envelope.
- **Strict resource inputs.** Primary currency, account, and journal endpoints
  reject malformed JSON, unknown fields, invalid query parameters, invalid
  opaque cursors, and domain-invalid values without echoing payload contents.
  Collection `page_size` is required and bounded to 1..=1,000; creates retain
  the configured request-body bound and use caller-supplied validated ids.
- **Strict local CLI inputs.** Primary-resource commands reject missing,
  duplicate, unknown, malformed numeric/date/enum, and malformed repeated
  posting options before storage access. They reuse domain and service
  validation for ids, currencies, account relationships, positive amounts,
  per-currency journal balance, 1..=1,000 pages, and the 1,000-posting aggregate
  limit. LF-M08-003 lifecycle, audit/history, account-balance, and trial-balance
  commands re-enter the same typed boundaries; malformed history cursors are
  rejected without storage diagnostics. Standard-input posting ingestion is
  bounded by `MAX_STANDARD_INPUT_BYTES` (1,048,576), validates UTF-8, rejects
  empty input, and never echoes payload contents. JSON errors expose only a
  stable category and the same safe actionable message. Typed failures never
  include database paths, SQL, or SQLite details.
- **Sensitive configuration is redacted.** Database paths are represented as
  `[REDACTED]` in nested and whole-configuration debug output. Configuration
  loading and validation errors omit sensitive supplied values and
  configuration-file paths, preventing embedded tenant names or credentials
  from reaching diagnostics and logs.
- **Bounded resource usage.** HTTP request bodies and runtime payloads are
  bounded. HTTP concurrency uses fail-fast permits at the exact configured
  `ConcurrencyLimit`; rejected requests receive a safe correlated 503 without
  entering a handler. Graceful draining is bounded by `ShutdownTimeout` and is
  triggered by a real `SIGTERM`/`SIGINT` process signal (`tokio::signal::unix`
  on Unix, `ctrl_c` elsewhere) that `serve` wires into
  `HttpApi::serve_with_shutdown`, so `docker stop`, systemd, and Kubernetes
  can drain the shipped binary -- which runs as container PID 1 under the
  Dockerfile's exec-form `ENTRYPOINT` -- rather than killing it outright.
  Prometheus output has only a fixed five-value `status_class` label: request
  ids, paths, resource identifiers, and caller values are never labels.
- **Safe operational probes.** `/health` reports only process liveness and
  `/ready` verifies reachable current-schema storage. An unavailable database
  produces only `{"status":"not_ready"}` and never exposes SQL or a path.
- **Redacted structured tracing.** Every request emits one `tracing` event
  (`http_request_completed`) with only `request_id`, `method`, `path`,
  `status`, and `duration_ms`, at `INFO`/`WARN`/`ERROR` chosen from the
  response status class. Request bodies, query strings, and headers other
  than the already-validated request id are never logged, so a rejected
  invalid `X-Request-Id` or a caller-supplied query value cannot reach a log
  line. `serve` enables this once via `ledgerforge::init_tracing`, controlled
  by the standard `RUST_LOG` environment variable with a safe `info`
  fallback.
- **Contained handler panics.** A panicking handler is caught by the
  innermost `catch_panic` middleware before it can crash a connection or
  leak its payload to a caller: the response is the same safe
  `internal_error` envelope as any other unavailable-storage failure, and
  the correlated internal `tracing::error!` log records only a fixed
  `"request handler panicked"` message and the request id, never the raw
  panic payload.

## Known limitations

This is an active, milestone-by-milestone build; check `ROADMAP.md` and
`.agent/backlog.json` for current status before relying on it beyond local
development and review. The limitations below split what remains outstanding
in the roadmap from constraints that are permanent by design, per
`PROJECT_GOAL.md`'s stated scope:

- **No authentication or authorization.** Neither the HTTP API nor the CLI
  authenticates or authorizes a caller; anyone who can reach the configured
  listener or the SQLite database file has full read/write access. This is
  out of `PROJECT_GOAL.md`'s scope entirely, not a pending milestone -- run
  LedgerForge only behind a trusted network boundary (for example a reverse
  proxy that authenticates callers) if that matters for a given deployment.
- **No rate limiting beyond the configured concurrency limit.** The HTTP API
  enforces a fixed aggregate `ConcurrencyLimit` (see `CONFIGURATION.md`), not
  a per-caller quota; there is no throttling by client identity or IP.
- **Single server process, single SQLite database.** Per `PROJECT_GOAL.md`,
  the base implementation targets one server process and one SQLite database
  with no built-in high availability, replication, sharding, or
  multi-tenancy.
- **Voiding does not reverse.** `JournalTransaction::void` is a status
  change, not an automatically generated reversing entry; a correction
  requires a new balancing transaction (see "Domain state diagrams" in
  `ARCHITECTURE.md`).
- **Reconciliation does not convert currency.** `Reconciliation::compare`
  requires the ledger and statement balances to share a currency and returns
  `ReconciliationError::CurrencyMismatch` otherwise; there is no automatic
  foreign-exchange conversion.

Every roadmap item through M10 is implemented; only the external protected
verifier may declare the whole project complete.

History continuation cursors are bounded by the request URI and parsed into
validated timestamp/date and strongly typed UUID components before any storage
query. Invalid cursor text returns the stable `invalid_cursor` envelope and is
never interpolated into SQL. Lifecycle and operational routes reuse the typed
service boundary, so invalid transitions, identifiers, currencies, and
relationships cannot bypass domain validation.
