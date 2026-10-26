#![allow(clippy::unwrap_used)]

use std::time::Duration;

use configuration::DatabasePath;
use persistence::{
    BusyTimeout, CURRENT_SCHEMA_VERSION, ConnectionManager, MAX_BUSY_TIMEOUT, StorageError,
};
use rusqlite::{Connection, params};
use tempfile::TempDir;

fn database() -> (TempDir, DatabasePath, ConnectionManager) {
    let directory = TempDir::new().unwrap();
    let path = DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);
    (directory, path, manager)
}

fn scalar<T: rusqlite::types::FromSql>(connection: &Connection, sql: &str) -> T {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn fresh_database_is_migrated_and_every_connection_enforces_invariants() {
    let (_directory, _path, manager) = database();
    let report = manager.migrate().unwrap();

    assert_eq!(report.previous_version, 0);
    assert_eq!(report.current_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.applied, CURRENT_SCHEMA_VERSION);

    let connection = manager.connect().unwrap();
    assert_eq!(scalar::<i64>(&connection, "PRAGMA foreign_keys"), 1);
    assert_eq!(scalar::<String>(&connection, "PRAGMA journal_mode"), "wal");
    assert_eq!(
        scalar::<u32>(&connection, "SELECT max(version) FROM schema_migrations"),
        CURRENT_SCHEMA_VERSION
    );
    for table in [
        "accounts",
        "accounting_periods",
        "audit_events",
        "currencies",
        "journal_transactions",
        "journal_claims",
        "postings",
        "reconciliations",
        "schema_migrations",
    ] {
        let found: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(found, 1, "missing table {table}");
    }
}

#[test]
fn migration_is_idempotent_across_clean_restarts() {
    let (_directory, path, first_manager) = database();
    first_manager.migrate().unwrap();
    drop(first_manager);

    let restarted = ConnectionManager::new(&path);
    let report = restarted.migrate().unwrap();

    assert_eq!(report.previous_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.current_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.applied, 0);
}

#[test]
fn version_one_database_upgrades_to_add_journal_claims() {
    let (_directory, _path, manager) = database();
    manager.migrate().unwrap();
    let connection = manager.connect().unwrap();
    connection.execute("DROP TABLE journal_claims", []).unwrap();
    connection
        .execute("DELETE FROM schema_migrations WHERE version >= 2", [])
        .unwrap();
    drop(connection);

    let report = manager.migrate().unwrap();
    assert_eq!(report.previous_version, 1);
    assert_eq!(report.current_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(report.applied, 2);
    let connection = manager.connect().unwrap();
    assert_eq!(
        scalar::<i64>(
            &connection,
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'journal_claims'"
        ),
        1
    );
    assert_eq!(
        scalar::<i64>(
            &connection,
            "SELECT count(*) FROM pragma_table_info('journal_claims') WHERE name = 'acquired_at_seconds'"
        ),
        1
    );
}

#[test]
fn busy_timeout_accepts_inclusive_boundaries_and_rejects_invalid_values() {
    assert_eq!(
        BusyTimeout::new(Duration::from_millis(1)).unwrap().get(),
        Duration::from_millis(1)
    );
    assert_eq!(
        BusyTimeout::new(MAX_BUSY_TIMEOUT).unwrap().get(),
        MAX_BUSY_TIMEOUT
    );

    for invalid in [
        Duration::ZERO,
        Duration::from_nanos(999_999),
        MAX_BUSY_TIMEOUT + Duration::from_millis(1),
    ] {
        assert_eq!(
            BusyTimeout::new(invalid),
            Err(StorageError::InvalidBusyTimeout {
                max_milliseconds: 60_000
            })
        );
    }
}

#[test]
fn foreign_key_violations_are_rejected() {
    let (_directory, _path, manager) = database();
    manager.migrate().unwrap();
    let connection = manager.connect().unwrap();

    let result = connection.execute(
        "INSERT INTO postings \
         (id, transaction_id, account_id, direction, currency_code, minor_units) \
         VALUES (?1, ?2, ?3, 'debit', 'USD', 1)",
        params![
            "550e8400-e29b-41d4-a716-446655440001",
            "550e8400-e29b-41d4-a716-446655440002",
            "550e8400-e29b-41d4-a716-446655440003"
        ],
    );

    assert!(result.is_err());
}

#[test]
fn unknown_and_changed_migration_histories_are_rejected() {
    let (_directory, _path, manager) = database();
    manager.migrate().unwrap();
    let connection = manager.connect().unwrap();
    connection
        .execute(
            "UPDATE schema_migrations SET name = 'unexpected' WHERE version = 1",
            [],
        )
        .unwrap();
    drop(connection);

    assert_eq!(manager.migrate(), Err(StorageError::IncompatibleSchema));

    let connection = manager.connect().unwrap();
    connection
        .execute(
            "UPDATE schema_migrations SET name = 'initial_ledger_schema' WHERE version = 1",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO schema_migrations(version, name) VALUES (4, 'future')",
            [],
        )
        .unwrap();
    drop(connection);
    assert_eq!(manager.migrate(), Err(StorageError::IncompatibleSchema));
}

#[test]
fn a_failed_migration_rolls_back_its_partial_schema() {
    let (_directory, _path, manager) = database();
    let connection = manager.connect().unwrap();
    connection
        .execute_batch("CREATE TABLE accounts (conflict INTEGER) STRICT;")
        .unwrap();
    drop(connection);

    assert_eq!(manager.migrate(), Err(StorageError::MigrationFailed));
    let connection = manager.connect().unwrap();
    assert_eq!(
        scalar::<i64>(
            &connection,
            "SELECT count(*) FROM schema_migrations WHERE version = 1"
        ),
        0
    );
    assert_eq!(
        scalar::<i64>(
            &connection,
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'currencies'"
        ),
        0
    );
}

#[test]
fn connection_failures_and_debug_output_do_not_disclose_paths() {
    let directory = TempDir::new().unwrap();
    let secret = "customer-secret-ledger.sqlite3";
    let path = DatabasePath::new(directory.path().join(secret).join("database.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);

    let debug = format!("{manager:?}");
    let error = manager.connect().unwrap_err();
    assert_eq!(error, StorageError::ConnectionFailed);
    for rendered in [debug, error.to_string(), format!("{error:?}")] {
        assert!(!rendered.contains(secret));
        assert!(!rendered.contains(directory.path().to_str().unwrap()));
    }
}
