//! Accounting-period storage and guarded status transitions.

use domain::{AccountingPeriod, AccountingPeriodId, PeriodStatus};
use rusqlite::{OptionalExtension, params};

use super::LedgerRepository;
use super::conversions::{format_date, period_status};
use super::error::{RepositoryError, classify_write};
use super::rows::{accounting_period_from_row, accounting_period_row};

impl LedgerRepository {
    /// Inserts a structurally validated accounting period.
    pub fn insert_accounting_period(
        &self,
        period: &AccountingPeriod,
    ) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        connection
            .execute(
                "INSERT INTO accounting_periods(id, start_date, end_date, status) VALUES (?1, ?2, ?3, ?4)",
                params![
                    period.id().to_string(),
                    format_date(period.start()),
                    format_date(period.end()),
                    period_status(period.status())
                ],
            )
            .map(|_| ())
            .map_err(classify_write)
    }

    /// Loads an accounting period by id.
    pub fn accounting_period(
        &self,
        id: AccountingPeriodId,
    ) -> Result<AccountingPeriod, RepositoryError> {
        let connection = self.read_connection()?;
        let row = connection
            .query_row(
                "SELECT id, start_date, end_date, status FROM accounting_periods WHERE id = ?1",
                [id.to_string()],
                accounting_period_row,
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        accounting_period_from_row(row)
    }

    /// Atomically transitions an accounting period's status, only when it
    /// still matches `from`.
    ///
    /// Returns [`RepositoryError::Conflict`] if the stored status no longer
    /// matches `from`.
    pub fn transition_accounting_period_status(
        &self,
        id: AccountingPeriodId,
        from: PeriodStatus,
        to: PeriodStatus,
    ) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        let changed = connection
            .execute(
                "UPDATE accounting_periods SET status = ?1 WHERE id = ?2 AND status = ?3",
                params![period_status(to), id.to_string(), period_status(from)],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::Conflict);
        }
        Ok(())
    }
}
