//! Process-level administrative CLI tests.

#![allow(clippy::expect_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ledgerforge"))
        .env_clear()
        .args(args)
        .output()
        .expect("failed to execute ledgerforge")
}

fn run_with_stdin(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ledgerforge"))
        .env_clear()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to execute ledgerforge");
    child
        .stdin
        .take()
        .expect("child stdin is piped")
        .write_all(input)
        .expect("test input is writable");
    child.wait_with_output().expect("child output is available")
}

fn test_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ledgerforge-cli-{}-{name}", std::process::id()))
}

#[test]
fn help_and_version_are_successful() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let stdout = String::from_utf8(help.stdout).expect("help is utf-8");
    for command in ["serve", "migrate", "config check"] {
        assert!(stdout.contains(command));
    }

    let version = run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).expect("version is utf-8"),
        format!("ledgerforge {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn config_check_accepts_exact_limits_and_rejects_invalid_values() {
    let success = run(&[
        "config",
        "check",
        "--http-request-body-limit=65536",
        "--max-concurrent-requests=1024",
        "--default-page-size=1000",
        "--shutdown-timeout-ms=300000",
    ]);
    assert!(success.status.success());
    assert_eq!(success.stdout, b"configuration is valid\n");

    let failure = run(&["config", "check", "--default-page-size=0"]);
    assert_eq!(failure.status.code(), Some(1));
    let stderr = String::from_utf8(failure.stderr).expect("error is utf-8");
    assert!(stderr.contains("configuration is invalid"));
    assert!(!stderr.contains("panicked"));
}

#[test]
fn migrate_is_observable_and_idempotent() {
    let database = test_path("migration.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);

    let first = run(&["migrate", "--database-path", &database_text]);
    assert!(first.status.success());
    let first_stdout = String::from_utf8(first.stdout).expect("output is utf-8");
    assert!(first_stdout.contains("from version 0 to 3 (3 applied)"));

    let second = run(&["migrate", "--database-path", &database_text]);
    assert!(second.status.success());
    let second_stdout = String::from_utf8(second.stdout).expect("output is utf-8");
    assert!(second_stdout.contains("from version 3 to 3 (0 applied)"));

    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn unavailable_storage_fails_without_leaking_the_path() {
    let directory = test_path("not-a-database");
    let _ignored = std::fs::remove_dir(&directory);
    std::fs::create_dir(&directory).expect("temporary directory is creatable");
    let secret_path = directory.to_string_lossy().into_owned();

    let output = run(&["migrate", "--database-path", &secret_path]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("error is utf-8");
    assert!(stderr.contains("database administration failed"));
    assert!(!stderr.contains(&secret_path));
    assert!(!stderr.contains("SQL"));
    assert!(!stderr.contains("panicked"));

    std::fs::remove_dir(directory).expect("temporary directory is removable");
}

#[test]
fn serve_reports_a_sanitized_bind_failure() {
    // TEST-NET-1 is never assigned to a local interface, so binding it fails
    // without depending on port availability or opening a network listener.
    let address = "192.0.2.1:49152";
    let database = test_path("serve-bind.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);

    let output = run(&[
        "serve",
        "--database-path",
        &database_text,
        "--http-listen-addr",
        address,
    ]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("error is utf-8");
    assert!(stderr.contains("HTTP administration failed"));
    assert!(stderr.contains("could not bind the HTTP listener"));
    assert!(!stderr.contains(address));
    assert!(!stderr.contains(&database_text));

    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn malformed_invocations_use_the_parser_exit_code_and_guidance() {
    for arguments in [vec![], vec!["unknown"], vec!["serve", "positional"]] {
        let output = run(&arguments);
        assert_eq!(output.status.code(), Some(2));
        let stderr = String::from_utf8(output.stderr).expect("error is utf-8");
        assert!(stderr.contains("--help"));
    }
}

#[test]
fn json_output_is_deterministic_for_success_and_both_failure_classes() {
    let success = run(&["config", "check", "--output", "json"]);
    assert!(success.status.success());
    assert_eq!(success.stdout, b"{\"result\":\"configuration is valid\"}\n");
    assert!(success.stderr.is_empty());

    let parser_failure = run(&["unknown", "--output=json"]);
    assert_eq!(parser_failure.status.code(), Some(2));
    let parser: serde_json::Value =
        serde_json::from_slice(&parser_failure.stderr).expect("parser error is JSON");
    assert_eq!(parser["error"]["code"], "invalid_invocation");
    assert_eq!(parser["error"]["message"], "unknown command 'unknown'");
    assert!(parser_failure.stdout.is_empty());

    let runtime_failure = run(&[
        "config",
        "check",
        "--default-page-size",
        "0",
        "--output=json",
    ]);
    assert_eq!(runtime_failure.status.code(), Some(1));
    let runtime: serde_json::Value =
        serde_json::from_slice(&runtime_failure.stderr).expect("runtime error is JSON");
    assert_eq!(runtime["error"]["code"], "command_failed");
    assert!(
        runtime["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("configuration is invalid"))
    );
}

#[test]
fn standard_input_posts_a_journal_and_rejects_invalid_input_safely() {
    let database = test_path("stdin.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    create_currency_and_accounts(&database_text);
    let input = format!(
        "{DEBIT_ID},{CASH_ID},debit,USD,1250\n\n{CREDIT_ID},{REVENUE_ID},credit,USD,1250\n"
    );
    let success = run_with_stdin(
        &[
            "journal",
            "post",
            "--id",
            JOURNAL_ID,
            "--occurred-at",
            "2026-08-15",
            "--posting",
            "-",
            "--database-path",
            &database_text,
            "--output=json",
        ],
        input.as_bytes(),
    );
    assert!(success.status.success());
    let value: serde_json::Value =
        serde_json::from_slice(&success.stdout).expect("success output is JSON");
    assert!(
        value["result"]
            .as_str()
            .is_some_and(|text| { text.contains(JOURNAL_ID) && text.contains("2 postings") })
    );

    for (input, expected) in [
        (Vec::new(), "at least one non-empty posting"),
        (vec![0xff], "valid UTF-8"),
        (
            vec![b'x'; ledgerforge::MAX_STANDARD_INPUT_BYTES + 1],
            "byte limit",
        ),
    ] {
        let failure = run_with_stdin(
            &[
                "journal",
                "draft",
                "--id",
                "00000000-0000-0000-0000-000000000299",
                "--occurred-at",
                "2026-08-15",
                "--posting=-",
                "--database-path",
                &database_text,
                "--output=json",
            ],
            &input,
        );
        assert_eq!(failure.status.code(), Some(1));
        let error: serde_json::Value =
            serde_json::from_slice(&failure.stderr).expect("stdin failure is JSON");
        assert_eq!(error["error"]["code"], "invalid_stdin");
        assert!(
            error["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(expected))
        );
        assert!(!String::from_utf8_lossy(&failure.stderr).contains(&database_text));
    }
    std::fs::remove_file(database).expect("temporary database is removable");
}

const CASH_ID: &str = "00000000-0000-0000-0000-000000000101";
const REVENUE_ID: &str = "00000000-0000-0000-0000-000000000102";
const JOURNAL_ID: &str = "00000000-0000-0000-0000-000000000201";
const DEBIT_ID: &str = "00000000-0000-0000-0000-000000000301";
const CREDIT_ID: &str = "00000000-0000-0000-0000-000000000302";
const PERIOD_ID: &str = "00000000-0000-0000-0000-000000000401";
const RECONCILIATION_ID: &str = "00000000-0000-0000-0000-000000000501";
const AUDIT_ID_1: &str = "00000000-0000-0000-0000-000000000601";
const AUDIT_ID_2: &str = "00000000-0000-0000-0000-000000000602";

fn resource(database: &str, arguments: &[&str]) -> Output {
    let mut all = arguments.to_vec();
    all.extend(["--database-path", database]);
    run(&all)
}

fn create_currency_and_accounts(database: &str) {
    assert!(
        resource(
            database,
            &[
                "currency",
                "create",
                "--code",
                "USD",
                "--name",
                "US Dollar",
                "--minor-unit-scale",
                "2"
            ]
        )
        .status
        .success()
    );
    for (id, code, kind) in [(CASH_ID, "1000", "asset"), (REVENUE_ID, "4000", "revenue")] {
        assert!(
            resource(
                database,
                &[
                    "account", "create", "--id", id, "--code", code, "--name", code, "--kind", kind
                ]
            )
            .status
            .success()
        );
    }
}

#[test]
fn primary_resources_persist_and_render_deterministically() {
    let database = test_path("primary-resources.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);

    let currency = resource(
        &database_text,
        &[
            "currency",
            "create",
            "--code",
            "USD",
            "--name",
            "US Dollar",
            "--minor-unit-scale",
            "6",
        ],
    );
    assert!(currency.status.success());
    assert_eq!(currency.stdout, b"currency USD | US Dollar | scale 6\n");

    let cash = resource(
        &database_text,
        &[
            "account", "create", "--id", CASH_ID, "--code", "1000", "--name", "Cash", "--kind",
            "asset",
        ],
    );
    assert!(cash.status.success());
    assert_eq!(
        cash.stdout,
        format!("account {CASH_ID} | 1000 | Cash | Asset | parent -\n").as_bytes()
    );
    let revenue = resource(
        &database_text,
        &[
            "account", "create", "--id", REVENUE_ID, "--code", "4000", "--name", "Revenue",
            "--kind", "revenue",
        ],
    );
    assert!(revenue.status.success());

    let debit = format!("{DEBIT_ID},{CASH_ID},debit,USD,1250");
    let credit = format!("{CREDIT_ID},{REVENUE_ID},credit,USD,1250");
    let journal = resource(
        &database_text,
        &[
            "journal",
            "post",
            "--id",
            JOURNAL_ID,
            "--occurred-at",
            "2026-08-15",
            "--posting",
            &debit,
            "--posting",
            &credit,
        ],
    );
    assert!(journal.status.success());
    let journal_text = String::from_utf8(journal.stdout).expect("journal output is utf-8");
    assert!(journal_text.starts_with(&format!(
        "journal {JOURNAL_ID} | Posted | 2026-08-15 | 2 postings\n"
    )));
    assert!(journal_text.contains("Debit | USD 1250"));
    assert!(journal_text.contains("Credit | USD 1250"));

    assert_eq!(
        resource(&database_text, &["currency", "get", "--code", "USD"]).stdout,
        currency.stdout
    );
    assert_eq!(
        resource(&database_text, &["account", "get", "--id", CASH_ID]).stdout,
        cash.stdout
    );
    assert_eq!(
        resource(&database_text, &["journal", "get", "--id", JOURNAL_ID]).stdout,
        journal_text.as_bytes()
    );
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn primary_lists_enforce_boundaries_defaults_and_continuation() {
    let database = test_path("primary-lists.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    for (code, name) in [("EUR", "Euro"), ("USD", "US Dollar")] {
        assert!(
            resource(
                &database_text,
                &[
                    "currency",
                    "create",
                    "--code",
                    code,
                    "--name",
                    name,
                    "--minor-unit-scale",
                    "2"
                ]
            )
            .status
            .success()
        );
    }
    let first = resource(
        &database_text,
        &["currency", "list", "--default-page-size", "1"],
    );
    assert_eq!(
        first.stdout,
        b"currency EUR | Euro | scale 2\nnext_cursor: EUR\n"
    );
    let second = resource(
        &database_text,
        &["currency", "list", "--page-size", "1000", "--after", "EUR"],
    );
    assert_eq!(second.stdout, b"currency USD | US Dollar | scale 2\n");

    for size in ["0", "1001"] {
        let failure = resource(&database_text, &["currency", "list", "--page-size", size]);
        assert_eq!(failure.status.code(), Some(1));
        assert!(
            String::from_utf8(failure.stderr)
                .expect("error is utf-8")
                .contains("page size must be between 1 and 1000")
        );
    }
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn invalid_conflicting_and_missing_resource_input_is_actionable() {
    let database = test_path("primary-failures.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);

    let malformed = resource(
        &database_text,
        &[
            "currency",
            "create",
            "--code",
            "usd",
            "--name",
            "Dollar",
            "--minor-unit-scale",
            "2",
        ],
    );
    assert_eq!(malformed.status.code(), Some(1));
    assert!(
        String::from_utf8(malformed.stderr)
            .expect("error is utf-8")
            .contains("uppercase ASCII")
    );
    assert!(
        resource(
            &database_text,
            &[
                "currency",
                "create",
                "--code",
                "USD",
                "--name",
                "Dollar",
                "--minor-unit-scale",
                "2"
            ]
        )
        .status
        .success()
    );
    let conflict = resource(
        &database_text,
        &[
            "currency",
            "create",
            "--code",
            "USD",
            "--name",
            "Duplicate",
            "--minor-unit-scale",
            "2",
        ],
    );
    assert_eq!(conflict.status.code(), Some(1));
    assert!(
        String::from_utf8(conflict.stderr)
            .expect("error is utf-8")
            .contains("conflicts with existing data")
    );

    let missing_parent = resource(
        &database_text,
        &[
            "account",
            "create",
            "--id",
            CASH_ID,
            "--code",
            "1000",
            "--name",
            "Cash",
            "--kind",
            "asset",
            "--parent-id",
            REVENUE_ID,
        ],
    );
    assert_eq!(missing_parent.status.code(), Some(1));
    assert!(
        String::from_utf8(missing_parent.stderr)
            .expect("error is utf-8")
            .contains("referenced ledger record does not exist")
    );

    let parser = resource(
        &database_text,
        &[
            "account", "create", "--id", CASH_ID, "--code", "1000", "--name", "Cash", "--kind",
            "invalid",
        ],
    );
    assert_eq!(parser.status.code(), Some(2));
    assert!(
        String::from_utf8(parser.stderr)
            .expect("error is utf-8")
            .contains("expected asset")
    );
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn unbalanced_and_unavailable_resource_operations_are_sanitized() {
    let database = test_path("primary-unbalanced.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    assert!(
        resource(
            &database_text,
            &[
                "currency",
                "create",
                "--code",
                "USD",
                "--name",
                "Dollar",
                "--minor-unit-scale",
                "2"
            ]
        )
        .status
        .success()
    );
    for (id, code, kind) in [(CASH_ID, "1000", "asset"), (REVENUE_ID, "4000", "revenue")] {
        assert!(
            resource(
                &database_text,
                &[
                    "account", "create", "--id", id, "--code", code, "--name", code, "--kind", kind
                ]
            )
            .status
            .success()
        );
    }
    let debit = format!("{DEBIT_ID},{CASH_ID},debit,USD,2");
    let credit = format!("{CREDIT_ID},{REVENUE_ID},credit,USD,1");
    let invalid_date = resource(
        &database_text,
        &[
            "journal",
            "post",
            "--id",
            JOURNAL_ID,
            "--occurred-at",
            "2026-02-29",
            "--posting",
            &debit,
            "--posting",
            &credit,
        ],
    );
    assert_eq!(invalid_date.status.code(), Some(1));
    assert!(
        String::from_utf8(invalid_date.stderr)
            .expect("error is utf-8")
            .contains("day 29 is not valid for 2026-02")
    );
    let unbalanced = resource(
        &database_text,
        &[
            "journal",
            "post",
            "--id",
            JOURNAL_ID,
            "--occurred-at",
            "2026-02-28",
            "--posting",
            &debit,
            "--posting",
            &credit,
        ],
    );
    assert_eq!(unbalanced.status.code(), Some(1));
    assert!(
        String::from_utf8(unbalanced.stderr)
            .expect("error is utf-8")
            .contains("do not balance")
    );

    let directory = test_path("primary-not-database");
    let _ignored = std::fs::remove_dir(&directory);
    std::fs::create_dir(&directory).expect("temporary directory is creatable");
    let secret = directory.to_string_lossy().into_owned();
    let unavailable = resource(&secret, &["currency", "get", "--code", "USD"]);
    assert_eq!(unavailable.status.code(), Some(1));
    let error = String::from_utf8(unavailable.stderr).expect("error is utf-8");
    assert!(!error.contains(&secret));
    assert!(!error.contains("SQL"));
    std::fs::remove_dir(directory).expect("temporary directory is removable");
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn lifecycle_and_balance_commands_persist_deterministically() {
    let database = test_path("lifecycle.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    create_currency_and_accounts(&database_text);

    let debit = format!("{DEBIT_ID},{CASH_ID},debit,USD,1250");
    let credit = format!("{CREDIT_ID},{REVENUE_ID},credit,USD,1250");
    let draft = resource(
        &database_text,
        &[
            "journal",
            "draft",
            "--id",
            JOURNAL_ID,
            "--occurred-at",
            "2026-08-15",
            "--posting",
            &debit,
            "--posting",
            &credit,
        ],
    );
    assert!(draft.status.success());
    assert!(String::from_utf8_lossy(&draft.stdout).contains("| Draft |"));
    assert!(
        resource(
            &database_text,
            &["journal", "post-draft", "--id", JOURNAL_ID]
        )
        .status
        .success()
    );
    assert_eq!(
        resource(&database_text, &["balance", "account", "--id", CASH_ID]).stdout,
        format!("balance {CASH_ID} | USD 1250\n").as_bytes()
    );
    let trial = resource(&database_text, &["balance", "trial", "--currency", "USD"]);
    let trial_text = String::from_utf8(trial.stdout).expect("trial output is utf-8");
    assert!(trial_text.contains(&format!("trial-balance {CASH_ID} | USD 1250")));
    assert!(trial_text.contains(&format!("trial-balance {REVENUE_ID} | USD -1250")));
    assert!(
        resource(&database_text, &["journal", "void", "--id", JOURNAL_ID])
            .status
            .success()
    );
    assert_eq!(
        resource(&database_text, &["balance", "account", "--id", CASH_ID]).stdout,
        b""
    );

    assert!(
        resource(
            &database_text,
            &[
                "period",
                "create",
                "--id",
                PERIOD_ID,
                "--start",
                "2026-01-01",
                "--end",
                "2026-12-31"
            ]
        )
        .status
        .success()
    );
    assert!(
        String::from_utf8_lossy(
            &resource(&database_text, &["period", "close", "--id", PERIOD_ID]).stdout
        )
        .contains("| Closed |")
    );
    assert!(
        String::from_utf8_lossy(
            &resource(&database_text, &["period", "reopen", "--id", PERIOD_ID]).stdout
        )
        .contains("| Open |")
    );
    assert!(
        resource(
            &database_text,
            &[
                "reconciliation",
                "create",
                "--id",
                RECONCILIATION_ID,
                "--account-id",
                CASH_ID,
                "--currency",
                "USD",
                "--statement-minor-units",
                "0",
                "--as-of",
                "2026-08-15"
            ]
        )
        .status
        .success()
    );
    let compared = resource(
        &database_text,
        &[
            "reconciliation",
            "compare",
            "--id",
            RECONCILIATION_ID,
            "--currency",
            "USD",
            "--minor-units",
            "0",
        ],
    );
    assert!(String::from_utf8_lossy(&compared.stdout).contains("| Matched |"));
    assert_eq!(
        resource(&database_text, &["period", "get", "--id", PERIOD_ID])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        resource(
            &database_text,
            &["reconciliation", "get", "--id", RECONCILIATION_ID]
        )
        .status
        .code(),
        Some(0)
    );
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn audit_and_journal_history_enforce_limits_and_continuation() {
    let database = test_path("history.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    for (id, timestamp) in [(AUDIT_ID_2, "10"), (AUDIT_ID_1, "10")] {
        assert!(
            resource(
                &database_text,
                &[
                    "audit",
                    "record",
                    "--id",
                    id,
                    "--recorded-at",
                    timestamp,
                    "--actor-id",
                    "tester",
                    "--summary",
                    "changed ledger"
                ]
            )
            .status
            .success()
        );
    }
    let first = resource(
        &database_text,
        &["audit", "list", "--default-page-size", "1"],
    );
    assert_eq!(
        first.stdout,
        format!(
            "audit {AUDIT_ID_1} | 10 | tester | changed ledger\nnext_cursor: 10,{AUDIT_ID_1}\n"
        )
        .as_bytes()
    );
    let cursor = format!("10,{AUDIT_ID_1}");
    assert_eq!(
        resource(
            &database_text,
            &["audit", "list", "--page-size", "1000", "--after", &cursor]
        )
        .stdout,
        format!("audit {AUDIT_ID_2} | 10 | tester | changed ledger\n").as_bytes()
    );
    assert_eq!(
        resource(&database_text, &["audit", "get", "--id", AUDIT_ID_1]).stdout,
        format!("audit {AUDIT_ID_1} | 10 | tester | changed ledger\n").as_bytes()
    );
    for args in [
        vec!["audit", "list", "--page-size", "0"],
        vec!["journal", "history", "--page-size", "1001"],
        vec!["audit", "list", "--after", "bad"],
    ] {
        let failure = resource(&database_text, &args);
        assert_eq!(failure.status.code(), Some(1));
    }
    std::fs::remove_file(database).expect("temporary database is removable");
}

#[test]
fn lifecycle_invalid_transition_reference_and_storage_failures_are_safe() {
    let database = test_path("lifecycle-failures.sqlite3");
    let database_text = database.to_string_lossy().into_owned();
    let _ignored = std::fs::remove_file(&database);
    let invalid_period = resource(
        &database_text,
        &[
            "period",
            "create",
            "--id",
            PERIOD_ID,
            "--start",
            "2026-12-31",
            "--end",
            "2026-01-01",
        ],
    );
    assert_eq!(invalid_period.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid_period.stderr).contains("must not be after"));
    let missing = resource(
        &database_text,
        &["journal", "post-draft", "--id", JOURNAL_ID],
    );
    assert_eq!(missing.status.code(), Some(1));
    create_currency_and_accounts(&database_text);
    assert!(
        resource(
            &database_text,
            &[
                "period",
                "create",
                "--id",
                PERIOD_ID,
                "--start",
                "2026-01-01",
                "--end",
                "2026-12-31"
            ]
        )
        .status
        .success()
    );
    assert!(
        resource(&database_text, &["period", "close", "--id", PERIOD_ID])
            .status
            .success()
    );
    let repeated = resource(&database_text, &["period", "close", "--id", PERIOD_ID]);
    assert_eq!(repeated.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("cannot transition"));

    let directory = test_path("lifecycle-not-database");
    let _ignored = std::fs::remove_dir(&directory);
    std::fs::create_dir(&directory).expect("temporary directory is creatable");
    let secret = directory.to_string_lossy().into_owned();
    let unavailable = resource(&secret, &["audit", "list"]);
    assert_eq!(unavailable.status.code(), Some(1));
    let error = String::from_utf8(unavailable.stderr).expect("error is utf-8");
    assert!(!error.contains(&secret));
    assert!(!error.contains("SQL"));
    std::fs::remove_dir(directory).expect("temporary directory is removable");
    std::fs::remove_file(database).expect("temporary database is removable");
}
