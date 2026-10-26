//! Documentation-consistency tests.
//!
//! These guard against documentation drift: a required top-level document
//! going missing or empty, or a command/script a document tells a reader to
//! run silently stopping being real. They deliberately do not duplicate the
//! prose itself, only the facts a reader would otherwise have to verify by
//! hand.

// Failing fast with a clear, dynamic message on a missing/misconfigured doc
// or script is the intended behavior for these assertions, not a bug.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate manifest dir has a workspace-root grandparent")
        .to_path_buf()
}

fn read_required(relative_path: &str) -> String {
    let path = workspace_root().join(relative_path);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read required document {path:?}: {error}"))
}

/// Extract every `scripts/*.sh` reference from a document's prose, in the
/// order they appear, so tests can verify each one is real without hardcoding
/// the list twice.
fn referenced_shell_scripts(contents: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = contents;
    while let Some(start) = rest.find("scripts/") {
        let candidate = &rest[start..];
        let end = candidate
            .find(|c: char| c.is_whitespace() || matches!(c, '`' | ')' | ','))
            .unwrap_or(candidate.len());
        let script = candidate[..end].to_string();
        if script.ends_with(".sh") && !script.contains('*') && !found.contains(&script) {
            found.push(script);
        }
        rest = &candidate[end..];
    }
    found
}

fn assert_executable(relative_path: &str) {
    let path = workspace_root().join(relative_path);
    let metadata = std::fs::metadata(&path).unwrap_or_else(|error| {
        panic!("documented script {relative_path} does not exist: {error}")
    });
    assert!(metadata.is_file(), "{relative_path} must be a regular file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        assert!(mode & 0o111 != 0, "{relative_path} must be executable");
    }
}

#[test]
fn required_top_level_documents_are_present_and_non_empty() {
    for name in [
        "README.md",
        "ARCHITECTURE.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "ROADMAP.md",
        "PROJECT_GOAL.md",
        "CONFIGURATION.md",
        "DATABASE.md",
        "CHANGELOG.md",
    ] {
        let contents = read_required(name);
        assert!(!contents.trim().is_empty(), "{name} must not be empty");
    }
}

#[test]
fn architecture_documents_every_planned_workspace_layer() {
    let contents = read_required("ARCHITECTURE.md");
    assert!(contents.contains("crates/ledgerforge"));
    for layer in [
        "domain",
        "configuration",
        "persistence",
        "core engine",
        "runtime",
        "service",
        "HTTP API",
        "CLI",
    ] {
        assert!(
            contents.contains(layer),
            "ARCHITECTURE.md must document the {layer} layer"
        );
    }
}

#[test]
fn engine_retry_and_cancellation_limits_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for fact in [
        "MAX_ATTEMPTS",
        "MAX_RETRY_DELAY_SECONDS",
        "RetriesExhausted",
        "Cancelled",
        "release",
    ] {
        assert!(architecture.contains(fact), "missing engine fact: {fact}");
        assert!(readme.contains(fact), "README missing engine fact: {fact}");
    }
}

#[test]
fn engine_recovery_expiry_and_idempotency_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let database = read_required("DATABASE.md");
    for fact in [
        "ClaimLease",
        "DEFAULT_CLAIM_LEASE_SECONDS",
        "MAX_CLAIM_LEASE_SECONDS",
        "exact expiry boundary",
        "idempotent",
    ] {
        assert!(architecture.contains(fact), "missing recovery fact: {fact}");
        assert!(
            readme.contains(fact),
            "README missing recovery fact: {fact}"
        );
    }
    for fact in ["acquisition timestamp", "atomic", "never reads a clock"] {
        assert!(
            database.contains(fact),
            "database missing recovery fact: {fact}"
        );
    }
}

#[test]
fn runtime_contracts_catalog_and_limits_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for fact in [
        "OperationName",
        "OperationPayload",
        "OperationFailure::Retryable",
        "OperationFailure::Permanent",
        "OperationCatalog",
        "MAX_OPERATION_NAME_BYTES",
        "MAX_OPERATION_PAYLOAD_BYTES",
        "MAX_OPERATION_ATTEMPTS",
        "MAX_OPERATION_FAILURE_MESSAGE_BYTES",
        "MAX_REGISTERED_OPERATIONS",
        "CatalogError::UnknownOperation",
        "built_in_catalog",
        "runtime.noop",
        "runtime.echo",
        "runtime.require_utf8",
        "BuiltInError",
        "payload-independent",
        "RuntimeCoordinator",
        "WorkerId",
        "MAX_WORKER_ID_BYTES",
        "MAX_REGISTERED_WORKERS",
        "PollConcurrency",
        "MAX_CONCURRENT_POLLS",
        "CoordinatorError::AtCapacity",
        "RegistrationError",
        "PollError",
        "never reads a clock",
        "ExecutionControl",
        "MAX_RUNTIME_TIMEOUT_SECONDS",
        "LifecycleError",
        "RuntimeLifecycle::Running",
        "ShutdownOutcome::Draining",
        "exact deadline",
    ] {
        assert!(architecture.contains(fact), "missing runtime fact: {fact}");
        assert!(readme.contains(fact), "README missing runtime fact: {fact}");
    }
}

#[test]
fn service_primary_resource_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for fact in [
        "LedgerService",
        "ServiceError",
        "create_currency",
        "get_currency",
        "create_account",
        "get_account",
        "post_journal_transaction",
        "get_journal_transaction",
        "PostingInput",
        "RepositoryError::Conflict",
        "AccountError::SelfParent",
        "LF-M06-003",
    ] {
        assert!(architecture.contains(fact), "missing service fact: {fact}");
        assert!(readme.contains(fact), "README missing service fact: {fact}");
    }
}

#[test]
fn service_lifecycle_and_mutation_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let database = read_required("DATABASE.md");
    for fact in [
        "create_draft_journal_transaction",
        "post_draft_journal_transaction",
        "void_journal_transaction",
        "create_accounting_period",
        "close_accounting_period",
        "reopen_accounting_period",
        "create_reconciliation",
        "compare_reconciliation",
        "RepositoryError::Conflict",
    ] {
        assert!(
            architecture.contains(fact),
            "missing lifecycle fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing lifecycle fact: {fact}"
        );
    }
    for fact in [
        "transition_journal_transaction_status",
        "transition_accounting_period_status",
        "transition_reconciliation_status",
        "insert_accounting_period",
        "insert_reconciliation",
    ] {
        assert!(database.contains(fact), "DATABASE.md missing fact: {fact}");
    }
}

#[test]
fn service_history_event_and_operational_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let database = read_required("DATABASE.md");
    for fact in [
        "record_audit_event",
        "get_audit_event",
        "list_audit_events",
        "list_journal_history",
        "account_balance",
        "trial_balance",
        "AuditEventCursor",
        "JournalHistoryCursor",
        "RepositoryError::BalanceOverflow",
        "LF-M06-004",
    ] {
        assert!(
            architecture.contains(fact),
            "missing history/event/operational fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing history/event/operational fact: {fact}"
        );
    }
    for fact in [
        "account_balance",
        "trial_balance",
        "BalanceOverflow",
        "Posted",
    ] {
        assert!(database.contains(fact), "DATABASE.md missing fact: {fact}");
    }
}

#[test]
fn service_typed_errors_and_bounded_pagination_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let database = read_required("DATABASE.md");
    for fact in [
        "list_currencies",
        "list_accounts",
        "CurrencyCursor",
        "AccountCursor",
        "LF-M06-004",
    ] {
        assert!(
            architecture.contains(fact),
            "missing bounded-pagination fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing bounded-pagination fact: {fact}"
        );
    }
    for fact in ["CurrencyCursor", "AccountCursor", "PRIMARY KEY", "UNIQUE"] {
        assert!(database.contains(fact), "DATABASE.md missing fact: {fact}");
    }
}

#[test]
fn http_foundation_error_and_limit_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for fact in [
        "crates/http-api",
        "GET /v1",
        "HttpApi",
        "ErrorEnvelope",
        "HttpError",
        "X-Request-Id",
        "MAX_REQUEST_ID_BYTES",
        "RequestBodyLimit",
        "ServerError::BindFailed",
        "LF-M07-002",
        "LF-M07-004",
    ] {
        assert!(architecture.contains(fact), "missing HTTP fact: {fact}");
        assert!(readme.contains(fact), "README missing HTTP fact: {fact}");
    }
    for fact in ["ErrorEnvelope", "X-Request-Id", "128", "RequestBodyLimit"] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing HTTP fact: {fact}"
        );
    }
}

#[test]
fn http_primary_resource_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for fact in [
        "POST /v1/currencies",
        "GET /v1/currencies/{code}",
        "POST /v1/accounts",
        "GET /v1/accounts/{id}",
        "POST /v1/journal-transactions",
        "GET /v1/journal-transactions/{id}",
        "page_size",
        "next_cursor",
        "201",
        "LF-M07-003",
    ] {
        assert!(
            architecture.contains(fact),
            "missing HTTP resource fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing HTTP resource fact: {fact}"
        );
    }
    for fact in [
        "unknown fields",
        "page_size",
        "1..=1,000",
        "caller-supplied",
    ] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing resource fact: {fact}"
        );
    }
}

#[test]
fn http_lifecycle_operation_and_history_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for fact in [
        "POST /v1/journal-transactions/drafts",
        "POST /v1/journal-transactions/{id}/post",
        "POST /v1/journal-transactions/{id}/void",
        "accounting-period",
        "reconciliation",
        "GET /v1/accounts/{id}/balances",
        "GET /v1/trial-balances/{code}",
        "GET /v1/audit-events",
        "GET /v1/journal-transactions/history",
        "(timestamp, id)",
        "(date, id)",
        "LF-M07-004",
    ] {
        assert!(
            architecture.contains(fact),
            "missing HTTP lifecycle fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing HTTP lifecycle fact: {fact}"
        );
    }
    let security = read_required("SECURITY.md");
    for fact in ["invalid_cursor", "strongly typed UUID", "domain validation"] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing lifecycle fact: {fact}"
        );
    }
}

#[test]
fn http_operational_limits_metrics_and_shutdown_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for fact in [
        "GET /health",
        "GET /ready",
        "GET /metrics",
        "LedgerRepository::readiness_check",
        "ConcurrencyLimit",
        "concurrency_limit_exceeded",
        "status_class",
        "HttpApi::serve_with_shutdown",
        "ShutdownTimeout",
        "ServerError::ShutdownTimedOut",
    ] {
        assert!(architecture.contains(fact), "missing HTTP ops fact: {fact}");
        assert!(
            readme.contains(fact),
            "README missing HTTP ops fact: {fact}"
        );
    }
    for fact in [
        "ConcurrencyLimit",
        "ShutdownTimeout",
        "status_class",
        "not_ready",
    ] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing HTTP ops fact: {fact}"
        );
    }
}

#[test]
fn http_tracing_redaction_and_panic_containment_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for fact in [
        "http_request_completed",
        "request_id",
        "duration_ms",
        "RUST_LOG",
        "init_tracing",
        "catch_panic",
        "request handler panicked",
    ] {
        assert!(
            architecture.contains(fact),
            "ARCHITECTURE.md missing tracing/panic fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README missing tracing/panic fact: {fact}"
        );
    }
    for fact in [
        "http_request_completed",
        "RUST_LOG",
        "request handler panicked",
        "internal_error",
    ] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing tracing/panic fact: {fact}"
        );
    }
}

#[test]
fn architecture_documents_the_immutability_and_balance_invariants() {
    let contents = read_required("ARCHITECTURE.md");
    assert!(contents.contains("immutable"));
    assert!(contents.to_lowercase().contains("balance"));
    assert!(contents.contains("integer minor units"));
}

#[test]
fn contributing_references_both_quality_gate_scripts() {
    let contents = read_required("CONTRIBUTING.md");
    let scripts = referenced_shell_scripts(&contents);
    assert!(
        scripts.iter().any(|s| s == "scripts/fast-gate.sh"),
        "CONTRIBUTING.md must reference scripts/fast-gate.sh"
    );
    assert!(
        scripts.iter().any(|s| s == "scripts/full-gate.sh"),
        "CONTRIBUTING.md must reference scripts/full-gate.sh"
    );
}

#[test]
fn every_script_contributing_tells_a_reader_to_run_actually_exists_and_is_executable() {
    let contents = read_required("CONTRIBUTING.md");
    let scripts = referenced_shell_scripts(&contents);
    assert!(
        scripts.len() >= 2,
        "expected at least the two gate scripts to be referenced, found {scripts:?}"
    );
    for script in scripts {
        assert_executable(&script);
    }
}

#[test]
fn contributing_points_to_the_pinned_toolchain_file() {
    let contents = read_required("CONTRIBUTING.md");
    assert!(contents.contains("rust-toolchain.toml"));
    assert!(workspace_root().join("rust-toolchain.toml").is_file());
}

#[test]
fn security_documents_a_reporting_contact_and_the_dependency_policy() {
    let contents = read_required("SECURITY.md");
    assert!(
        contents.contains('@'),
        "SECURITY.md must document a reporting contact"
    );
    assert!(contents.contains("deny.toml"));
    assert!(workspace_root().join("deny.toml").is_file());
}

#[test]
fn readme_links_to_every_new_top_level_document() {
    let contents = read_required("README.md");
    for link in [
        "ARCHITECTURE.md",
        "CONFIGURATION.md",
        "DATABASE.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "CHANGELOG.md",
    ] {
        assert!(
            contents.contains(link),
            "README.md must link to {link} so it is discoverable"
        );
    }
}

#[test]
fn database_reference_covers_connection_and_migration_invariants() {
    let contents = read_required("DATABASE.md");
    for required in [
        "foreign_keys = ON",
        "journal_mode = WAL",
        "60,000",
        "schema_migrations",
        "initial_ledger_schema",
        "journal_claims",
        "CURRENT_SCHEMA_VERSION",
        "transaction",
        "MAX_POSTINGS_PER_TRANSACTION",
        "MAX_PAGE_SIZE",
        "keyset",
        "(occurred_at_unix_seconds, id)",
        "RepositoryError::InvalidPageSize",
        "RepositoryError::Conflict",
        "rolls the entire aggregate back",
        "MAX_CLAIMANT_ID_LENGTH",
        "RepositoryError::AlreadyClaimed",
        "RepositoryError::ClaimNotOwned",
        "stale",
        "[REDACTED]",
    ] {
        assert!(
            contents.contains(required),
            "DATABASE.md must document {required}"
        );
    }
}

#[test]
fn architecture_documents_engine_scheduling_invariants_and_limits() {
    let contents = read_required("ARCHITECTURE.md");
    for required in [
        "MAX_DEPENDENCIES_PER_JOURNAL",
        "MAX_SELECTION_CANDIDATES",
        "MIN_PRIORITY..=MAX_PRIORITY",
        "priority descending",
        "availability ascending",
        "then journal UUID",
        "SchedulingError",
        "RepositoryError::AlreadyClaimed",
        "caller-supplied completed set",
    ] {
        assert!(
            contents.contains(required),
            "ARCHITECTURE.md must document {required}"
        );
    }
}

#[test]
fn configuration_reference_covers_the_complete_public_surface() {
    let contents = read_required("CONFIGURATION.md");
    for required in [
        "database.path",
        "http.listen_addr",
        "http.request_body_limit",
        "runtime.max_concurrent_requests",
        "runtime.shutdown_timeout_ms",
        "pagination.default_page_size",
        "LEDGERFORGE_DATABASE_PATH",
        "LEDGERFORGE_HTTP_LISTEN_ADDR",
        "LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT",
        "LEDGERFORGE_MAX_CONCURRENT_REQUESTS",
        "LEDGERFORGE_SHUTDOWN_TIMEOUT_MS",
        "LEDGERFORGE_DEFAULT_PAGE_SIZE",
        "--database-path",
        "--http-listen-addr",
        "--http-request-body-limit",
        "--max-concurrent-requests",
        "--shutdown-timeout-ms",
        "--default-page-size",
        "65,536 bytes",
        "67,108,864 bytes",
        "[REDACTED]",
    ] {
        assert!(
            contents.contains(required),
            "CONFIGURATION.md must document {required}"
        );
    }
}

#[test]
fn administrative_cli_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for required in [
        "serve",
        "migrate",
        "config check",
        "--config <PATH>",
        "exit 2",
        "exit 1",
    ] {
        assert!(
            architecture.contains(required),
            "missing CLI fact: {required}"
        );
        assert!(
            readme.contains(required),
            "README missing CLI fact: {required}"
        );
    }
    assert!(architecture.contains("LF-M08-004"));
}

#[test]
fn primary_resource_cli_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for required in [
        "currency `create`/`get`/`list`",
        "account `create`/`get`/`list`",
        "journal `post`/`get`",
        "--posting ID,ACCOUNT_ID,debit|credit,CURRENCY,MINOR_UNITS",
        "pagination.default_page_size",
        "exit 2",
        "exit 1",
    ] {
        assert!(
            architecture.contains(required),
            "missing CLI fact: {required}"
        );
        assert!(
            readme.contains(required),
            "README missing CLI fact: {required}"
        );
    }
    for required in ["1..=1,000", "1,000-posting", "database paths", "SQL"] {
        assert!(
            security.contains(required),
            "SECURITY.md missing CLI safety fact: {required}"
        );
    }
}

#[test]
fn cli_lifecycle_operation_and_history_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for required in [
        "post-draft",
        "balance account",
        "balance trial",
        "journal history",
        "Audit history",
        "1..=1,000",
    ] {
        assert!(
            architecture.contains(required),
            "missing CLI fact: {required}"
        );
        assert!(
            readme.contains(required),
            "README missing CLI fact: {required}"
        );
    }
    for required in ["lifecycle", "history cursors", "LF-M08-003"] {
        assert!(
            security.contains(required),
            "SECURITY missing CLI fact: {required}"
        );
    }
}

#[test]
fn cli_output_stdin_error_and_exit_contract_is_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for required in [
        "--output human|json",
        "--posting -",
        "MAX_STANDARD_INPUT_BYTES",
        "1,048,576",
        "invalid_invocation",
        "invalid_stdin",
        "command_failed",
        "exit 2",
        "exit 1",
    ] {
        assert!(
            architecture.contains(required),
            "missing CLI output fact: {required}"
        );
        assert!(
            readme.contains(required),
            "README missing CLI output fact: {required}"
        );
    }
    for required in [
        "MAX_STANDARD_INPUT_BYTES",
        "UTF-8",
        "payload contents",
        "JSON errors",
    ] {
        assert!(
            security.contains(required),
            "SECURITY missing CLI input fact: {required}"
        );
    }
}

#[test]
fn engine_runtime_end_to_end_facts_are_documented() {
    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    for required in [
        "LF-M09-001",
        "end_to_end.rs",
        "Engine::claim_next",
        "RuntimeCoordinator::poll",
        "Engine::complete_attempt",
        "Completion::Succeeded",
        "ClaimLease",
        "CatalogError::UnknownOperation",
        "Completion::PermanentlyFailed",
        "LF-M09-002",
        "Completion::RetryScheduled",
        "Completion::RetriesExhausted",
        "OperationFailure::Retryable",
        "LF-M09-003",
        "ExecutionControl::cancel",
        "PollError::Lifecycle(LifecycleError::Cancelled)",
        "Completion::Cancelled",
        "LF-M09-004",
        "RepositoryError::ClaimNotOwned",
    ] {
        assert!(
            architecture.contains(required),
            "ARCHITECTURE.md missing end-to-end fact: {required}"
        );
        assert!(
            readme.contains(required),
            "README missing end-to-end fact: {required}"
        );
    }
}

#[test]
fn changelog_records_every_milestone() {
    let contents = read_required("CHANGELOG.md");
    assert!(
        contents.contains("[Unreleased]"),
        "CHANGELOG.md must have an [Unreleased] section (no tagged release exists yet)"
    );
    for milestone in [
        "M01", "M02", "M03", "M04", "M05", "M06", "M07", "M08", "M09", "M10",
    ] {
        assert!(
            contents.contains(milestone),
            "CHANGELOG.md missing an entry for milestone {milestone}"
        );
    }
    for item in ["LF-M10-001", "LF-M10-002"] {
        assert!(
            contents.contains(item),
            "CHANGELOG.md missing the {item} entry"
        );
    }
}

#[test]
fn architecture_documents_domain_state_diagrams() {
    let contents = read_required("ARCHITECTURE.md");
    assert!(
        contents.matches("```mermaid").count() >= 3,
        "ARCHITECTURE.md must contain a state diagram for each of \
         JournalTransaction, AccountingPeriod, and Reconciliation"
    );
    for required in [
        "stateDiagram-v2",
        "JournalTransactionError::IllegalTransition",
        "AccountingPeriodError::IllegalTransition",
        "AccountingPeriodError::PeriodClosed",
        "ReconciliationError::AlreadyCompared",
        "ReconciliationError::CurrencyMismatch",
        "Draft --> Posted",
        "Posted --> Voided",
        "Open --> Closed",
        "Closed --> Open",
        "Pending --> Matched",
        "Pending --> Discrepancy",
    ] {
        assert!(
            contents.contains(required),
            "ARCHITECTURE.md missing domain state diagram fact: {required}"
        );
    }
}

#[test]
fn readme_documents_a_complete_resource_walkthrough() {
    let contents = read_required("README.md");
    for cli_command in [
        "account create",
        "journal draft",
        "journal post-draft",
        "journal void",
        "period close",
        "period reopen",
        "reconciliation create",
        "reconciliation compare",
        "balance account",
        "audit record",
    ] {
        assert!(
            contents.contains(cli_command),
            "README.md CLI walkthrough missing: {cli_command}"
        );
    }
    for api_route in [
        "/v1/accounts",
        "/v1/journal-transactions/drafts",
        "/v1/journal-transactions/",
        "/accounting-periods",
        "/close",
        "/reopen",
        "/v1/reconciliations",
        "/compare",
        "/v1/audit-events",
        "/balances",
        "/v1/trial-balances/",
    ] {
        assert!(
            contents.contains(api_route),
            "README.md API walkthrough missing route: {api_route}"
        );
    }
}

/// Guards against CI drift: every command `PROJECT_GOAL.md`'s "Quality
/// requirements" section lists (plus the non-root Docker check and the
/// shell-lint pass `scripts/full-gate.sh` already performs locally) must run
/// as its own independent, non-suppressed job in `.github/workflows/ci.yml`,
/// not just in the locally run gate scripts.
#[test]
fn ci_workflow_declares_every_required_job_and_command() {
    let contents = read_required(".github/workflows/ci.yml");
    for required_job in [
        "quality:",
        "nextest:",
        "coverage:",
        "release:",
        "shellcheck:",
        "audit:",
        "policy:",
        "docker:",
    ] {
        assert!(
            contents.contains(required_job),
            ".github/workflows/ci.yml is missing required job: {required_job}"
        );
    }
    for required_command in [
        "cargo fmt --all -- --check",
        "cargo check --workspace --all-targets --all-features",
        "cargo clippy --workspace --all-targets --all-features -- -D warnings",
        "cargo test --workspace --all-features",
        "cargo test --workspace --doc",
        "git diff --check",
        "cargo nextest run --workspace --all-features",
        "cargo llvm-cov --workspace --all-features --lcov --output-path coverage/lcov.info",
        "cargo build --release --workspace --all-features --locked",
        "cargo audit",
        "shellcheck",
        "docker build",
    ] {
        assert!(
            contents.contains(required_command),
            ".github/workflows/ci.yml is missing required command: {required_command}"
        );
    }
    assert!(
        contents.contains("\"$uid\" -eq 0"),
        ".github/workflows/ci.yml must still assert the container does not run as root"
    );
    assert!(
        !contents.contains("continue-on-error"),
        "no CI job may suppress a failure with continue-on-error"
    );
}

#[test]
fn ci_declares_the_llvm_tools_component_cargo_llvm_cov_requires() {
    let contents = read_required("rust-toolchain.toml");
    assert!(
        contents.contains("llvm-tools-preview"),
        "rust-toolchain.toml must declare llvm-tools-preview for cargo-llvm-cov"
    );
}

/// LF-M10-004: `serve` must drive `HttpApi::serve_with_shutdown` from a real
/// process signal (not just call the plain `HttpApi::serve`), since the
/// Dockerfile's exec-form `ENTRYPOINT` runs `ledgerforge` as container PID 1,
/// where an unhandled `SIGTERM` is never applied by the kernel's default
/// disposition.
#[test]
fn serve_wires_a_real_shutdown_signal_and_is_documented() {
    let main_source = read_required("crates/ledgerforge/src/main.rs");
    assert!(
        main_source.contains("serve_with_shutdown"),
        "main.rs must call HttpApi::serve_with_shutdown, not HttpApi::serve"
    );
    for fact in ["SignalKind::terminate", "SignalKind::interrupt", "ctrl_c"] {
        assert!(
            main_source.contains(fact),
            "main.rs is missing real signal wiring fact: {fact}"
        );
    }

    let architecture = read_required("ARCHITECTURE.md");
    let readme = read_required("README.md");
    let security = read_required("SECURITY.md");
    for fact in [
        "serve_with_shutdown",
        "SIGTERM",
        "SIGINT",
        "PID 1",
        "serve_acceptance.rs",
    ] {
        assert!(
            architecture.contains(fact),
            "ARCHITECTURE.md missing shutdown-signal fact: {fact}"
        );
        assert!(
            readme.contains(fact),
            "README.md missing shutdown-signal fact: {fact}"
        );
    }
    for fact in ["SIGTERM", "SIGINT", "PID 1"] {
        assert!(
            security.contains(fact),
            "SECURITY.md missing shutdown-signal fact: {fact}"
        );
    }
    assert!(
        !security.contains("still outstanding"),
        "SECURITY.md must not describe a roadmap item as still outstanding once implemented"
    );
}
