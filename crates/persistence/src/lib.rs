//! Versioned SQLite schema and safe connection management for LedgerForge.

mod repositories;

pub use repositories::{
    AccountCursor, AuditEventCursor, ClaimantId, ClaimantIdError, CurrencyCursor, JournalClaim,
    JournalHistoryCursor, LedgerRepository, MAX_CLAIMANT_ID_LENGTH, MAX_PAGE_SIZE,
    MAX_POSTINGS_PER_TRANSACTION, Page, PageSize, RepositoryError,
};

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use configuration::DatabasePath;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use thiserror::Error;

/// Current schema version understood by this build.
pub const CURRENT_SCHEMA_VERSION: u32 = 3;
/// Default time SQLite waits for a locked database.
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Inclusive upper bound for the configured SQLite busy timeout.
pub const MAX_BUSY_TIMEOUT: Duration = Duration::from_secs(60);

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial_ledger_schema",
        sql: include_str!("migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "journal_claims",
        sql: include_str!("migrations/0002_journal_claims.sql"),
    },
    Migration {
        version: 3,
        name: "claim_acquisition_time",
        sql: include_str!("migrations/0003_claim_acquisition_time.sql"),
    },
];

#[derive(Clone, Copy)]
struct Migration {
    version: u32,
    name: &'static str,
    sql: &'static str,
}

/// A validated non-zero SQLite lock wait bounded by [`MAX_BUSY_TIMEOUT`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BusyTimeout(Duration);

impl BusyTimeout {
    /// Validates a lock wait with millisecond precision.
    pub fn new(value: Duration) -> Result<Self, StorageError> {
        if value < Duration::from_millis(1) || value > MAX_BUSY_TIMEOUT {
            return Err(StorageError::InvalidBusyTimeout {
                max_milliseconds: MAX_BUSY_TIMEOUT.as_millis() as u64,
            });
        }
        Ok(Self(value))
    }

    /// Returns the validated duration.
    #[must_use]
    pub const fn get(self) -> Duration {
        self.0
    }
}

impl Default for BusyTimeout {
    fn default() -> Self {
        Self(DEFAULT_BUSY_TIMEOUT)
    }
}

/// Opens consistently configured connections to one SQLite database.
#[derive(Clone)]
pub struct ConnectionManager {
    path: PathBuf,
    busy_timeout: BusyTimeout,
}

impl fmt::Debug for ConnectionManager {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectionManager")
            .field("path", &"[REDACTED]")
            .field("busy_timeout", &self.busy_timeout)
            .finish()
    }
}

impl ConnectionManager {
    /// Creates a manager using the default bounded busy timeout.
    #[must_use]
    pub fn new(path: &DatabasePath) -> Self {
        Self {
            path: path.as_path().to_path_buf(),
            busy_timeout: BusyTimeout::default(),
        }
    }

    /// Creates a manager with an explicitly validated busy timeout.
    #[must_use]
    pub fn with_busy_timeout(path: &DatabasePath, busy_timeout: BusyTimeout) -> Self {
        Self {
            path: path.as_path().to_path_buf(),
            busy_timeout,
        }
    }

    /// Opens a read/write connection and enforces all connection invariants.
    pub fn connect(&self) -> Result<Connection, StorageError> {
        let connection = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| StorageError::ConnectionFailed)?;

        connection
            .busy_timeout(self.busy_timeout.get())
            .and_then(|()| connection.pragma_update(None, "foreign_keys", true))
            .map_err(|_| StorageError::ConfigurationFailed)?;

        if !is_memory_path(&self.path) {
            connection
                .pragma_update(None, "journal_mode", "WAL")
                .map_err(|_| StorageError::ConfigurationFailed)?;
        }
        Ok(connection)
    }

    /// Opens the database and atomically applies every pending migration.
    pub fn migrate(&self) -> Result<MigrationReport, StorageError> {
        let mut connection = self.connect()?;
        migrate_connection(&mut connection)
    }
}

fn is_memory_path(path: &std::path::Path) -> bool {
    path.as_os_str() == ":memory:"
}

/// Observable result of bringing a database schema up to date.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MigrationReport {
    /// Version found before migrations ran.
    pub previous_version: u32,
    /// Version after successful migration.
    pub current_version: u32,
    /// Number of migrations applied by this call.
    pub applied: u32,
}

/// Sanitized persistence initialization failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum StorageError {
    /// The configured busy timeout is zero, sub-millisecond, or over the cap.
    #[error("SQLite busy timeout must be between 1 and {max_milliseconds} milliseconds")]
    InvalidBusyTimeout { max_milliseconds: u64 },
    /// SQLite could not open the configured database. The path is intentionally omitted.
    #[error("could not open the ledger database")]
    ConnectionFailed,
    /// Required connection invariants could not be enabled.
    #[error("could not configure the ledger database connection")]
    ConfigurationFailed,
    /// Migration metadata is newer than or inconsistent with this build.
    #[error("ledger database schema is incompatible with this application version")]
    IncompatibleSchema,
    /// A migration failed and its transaction was rolled back.
    #[error("could not migrate the ledger database")]
    MigrationFailed,
}

fn migrate_connection(connection: &mut Connection) -> Result<MigrationReport, StorageError> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (\
             version INTEGER PRIMARY KEY CHECK (version > 0), \
             name TEXT NOT NULL UNIQUE CHECK (length(name) > 0)\
             ) STRICT;",
        )
        .map_err(|_| StorageError::MigrationFailed)?;

    let applied = read_applied_migrations(connection)?;
    validate_history(&applied)?;
    let previous_version = applied.len() as u32;
    let mut count = 0_u32;

    for migration in MIGRATIONS.iter().skip(applied.len()) {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| StorageError::MigrationFailed)?;
        transaction
            .execute_batch(migration.sql)
            .and_then(|()| {
                transaction.execute(
                    "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
                    params![migration.version, migration.name],
                )?;
                Ok(())
            })
            .and_then(|()| transaction.commit())
            .map_err(|_| StorageError::MigrationFailed)?;
        count += 1;
    }

    Ok(MigrationReport {
        previous_version,
        current_version: CURRENT_SCHEMA_VERSION,
        applied: count,
    })
}

fn read_applied_migrations(connection: &Connection) -> Result<Vec<(u32, String)>, StorageError> {
    let mut statement = connection
        .prepare("SELECT version, name FROM schema_migrations ORDER BY version")
        .map_err(|_| StorageError::MigrationFailed)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| StorageError::MigrationFailed)?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|_| StorageError::MigrationFailed)
}

fn validate_history(applied: &[(u32, String)]) -> Result<(), StorageError> {
    if applied.len() > MIGRATIONS.len()
        || applied
            .iter()
            .zip(MIGRATIONS)
            .any(|((version, name), expected)| {
                *version != expected.version || name != expected.name
            })
    {
        return Err(StorageError::IncompatibleSchema);
    }
    Ok(())
}
