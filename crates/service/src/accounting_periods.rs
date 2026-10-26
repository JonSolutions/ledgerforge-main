//! Accounting-period creation and lifecycle transitions.

use domain::{AccountingPeriod, AccountingPeriodId, CalendarDate, PeriodStatus};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Validates and persists a new open accounting period.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` or either date fails domain
    /// validation, `start` is later than `end`
    /// ([`AccountingPeriodError::StartAfterEnd`]), or the repository rejects
    /// the write (for example [`RepositoryError::Conflict`] for a duplicate
    /// id).
    #[allow(clippy::too_many_arguments)]
    pub fn create_accounting_period(
        &self,
        id: &str,
        start_year: i32,
        start_month: u8,
        start_day: u8,
        end_year: i32,
        end_month: u8,
        end_day: u8,
    ) -> Result<AccountingPeriod, ServiceError> {
        let id = AccountingPeriodId::parse(id)?;
        let start = CalendarDate::new(start_year, start_month, start_day)?;
        let end = CalendarDate::new(end_year, end_month, end_day)?;
        let period = AccountingPeriod::new(id, start, end, PeriodStatus::Open)?;
        self.repository.insert_accounting_period(&period)?;
        Ok(period)
    }

    /// Loads an accounting period by id.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_accounting_period(&self, id: &str) -> Result<AccountingPeriod, ServiceError> {
        let id = AccountingPeriodId::parse(id)?;
        Ok(self.repository.accounting_period(id)?)
    }

    /// Closes an open accounting period, rejecting future postings dated
    /// within it.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation, the
    /// repository has no matching record ([`RepositoryError::NotFound`]),
    /// the period is not currently open
    /// ([`AccountingPeriodError::IllegalTransition`]), or a concurrent
    /// transition already changed its status ([`RepositoryError::Conflict`]).
    pub fn close_accounting_period(&self, id: &str) -> Result<AccountingPeriod, ServiceError> {
        let id = AccountingPeriodId::parse(id)?;
        let period = self.repository.accounting_period(id)?;
        let closed = period.close()?;
        self.repository.transition_accounting_period_status(
            id,
            PeriodStatus::Open,
            PeriodStatus::Closed,
        )?;
        Ok(closed)
    }

    /// Reopens a closed accounting period.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation, the
    /// repository has no matching record ([`RepositoryError::NotFound`]),
    /// the period is not currently closed
    /// ([`AccountingPeriodError::IllegalTransition`]), or a concurrent
    /// transition already changed its status ([`RepositoryError::Conflict`]).
    pub fn reopen_accounting_period(&self, id: &str) -> Result<AccountingPeriod, ServiceError> {
        let id = AccountingPeriodId::parse(id)?;
        let period = self.repository.accounting_period(id)?;
        let reopened = period.reopen()?;
        self.repository.transition_accounting_period_status(
            id,
            PeriodStatus::Closed,
            PeriodStatus::Open,
        )?;
        Ok(reopened)
    }
}
