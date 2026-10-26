//! Reconciliation storage and guarded status transitions.

use domain::{Reconciliation, ReconciliationId, ReconciliationStatus};
use rusqlite::{OptionalExtension, params};

use super::LedgerRepository;
use super::conversions::{format_date, reconciliation_status};
use super::error::{RepositoryError, classify_write};
use super::rows::{reconciliation_from_row, reconciliation_row};

impl LedgerRepository {
    /// Inserts a reconciliation record.
    pub fn insert_reconciliation(
        &self,
        reconciliation: &Reconciliation,
    ) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        connection
            .execute(
                "INSERT INTO reconciliations(id, account_id, currency_code, statement_minor_units, statement_date, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    reconciliation.id().to_string(),
                    reconciliation.account_id().to_string(),
                    reconciliation.statement_balance().currency().as_str(),
                    reconciliation.statement_balance().minor_units(),
                    format_date(reconciliation.as_of()),
                    reconciliation_status(reconciliation.status())
                ],
            )
            .map(|_| ())
            .map_err(classify_write)
    }

    /// Loads a reconciliation by id.
    pub fn reconciliation(&self, id: ReconciliationId) -> Result<Reconciliation, RepositoryError> {
        let connection = self.read_connection()?;
        let row = connection
            .query_row(
                "SELECT id, account_id, currency_code, statement_minor_units, statement_date, status FROM reconciliations WHERE id = ?1",
                [id.to_string()],
                reconciliation_row,
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        reconciliation_from_row(row)
    }

    /// Atomically transitions a reconciliation's status, only when it still
    /// matches `from`.
    ///
    /// Returns [`RepositoryError::Conflict`] if the stored status no longer
    /// matches `from`.
    pub fn transition_reconciliation_status(
        &self,
        id: ReconciliationId,
        from: ReconciliationStatus,
        to: ReconciliationStatus,
    ) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        let changed = connection
            .execute(
                "UPDATE reconciliations SET status = ?1 WHERE id = ?2 AND status = ?3",
                params![
                    reconciliation_status(to),
                    id.to_string(),
                    reconciliation_status(from)
                ],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::Conflict);
        }
        Ok(())
    }
}
