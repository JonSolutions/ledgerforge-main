//! Domain repositories and atomic aggregate writes.
//!
//! [`LedgerRepository`] is the single entry point: it owns connection access
//! and readiness, while each submodule contributes the operations for one
//! stored aggregate. Shared concerns live in the `error`, `pagination`,
//! `conversions`, and `rows` modules.

mod account;
mod audit;
mod balance;
mod claim;
mod conversions;
mod currency;
mod error;
mod journal;
mod pagination;
mod period;
mod reconciliation;
mod rows;

pub use claim::{ClaimantId, ClaimantIdError, JournalClaim, MAX_CLAIMANT_ID_LENGTH};
pub use error::RepositoryError;
pub use journal::MAX_POSTINGS_PER_TRANSACTION;
pub use pagination::{
    AccountCursor, AuditEventCursor, CurrencyCursor, JournalHistoryCursor, MAX_PAGE_SIZE, Page,
    PageSize,
};

use rusqlite::Connection;

use crate::ConnectionManager;

/// Repository facade over consistently managed SQLite connections.
#[derive(Clone, Debug)]
pub struct LedgerRepository {
    manager: ConnectionManager,
}

impl LedgerRepository {
    #[must_use]
    pub fn new(manager: ConnectionManager) -> Self {
        Self { manager }
    }

    /// Verifies that the database is reachable and has the current schema.
    ///
    /// The query returns no database content and maps every diagnostic to the
    /// existing sanitized read-failure category.
    pub fn readiness_check(&self) -> Result<(), RepositoryError> {
        let connection = self.read_connection()?;
        let version = connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get::<_, Option<u32>>(0)
            })
            .map_err(|_| RepositoryError::ReadFailed)?;
        if version == Some(crate::CURRENT_SCHEMA_VERSION) {
            Ok(())
        } else {
            Err(RepositoryError::ReadFailed)
        }
    }

    fn read_connection(&self) -> Result<Connection, RepositoryError> {
        self.manager
            .connect()
            .map_err(|_| RepositoryError::ReadFailed)
    }

    fn write_connection(&self) -> Result<Connection, RepositoryError> {
        self.manager
            .connect()
            .map_err(|_| RepositoryError::WriteFailed)
    }
}
