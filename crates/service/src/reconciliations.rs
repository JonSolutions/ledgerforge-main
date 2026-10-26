//! Reconciliation creation, lookup, and comparison.

use domain::{
    AccountId, CalendarDate, CurrencyCode, Money, Reconciliation, ReconciliationId,
    ReconciliationStatus,
};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Validates and persists a new pending reconciliation.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id`, `account_id`,
    /// `currency_code`, or the statement date fail domain validation, or the
    /// repository rejects the write, including a duplicate id
    /// ([`RepositoryError::Conflict`]) or a missing account/currency
    /// reference ([`RepositoryError::MissingReference`]).
    #[allow(clippy::too_many_arguments)]
    pub fn create_reconciliation(
        &self,
        id: &str,
        account_id: &str,
        currency_code: &str,
        statement_minor_units: i64,
        as_of_year: i32,
        as_of_month: u8,
        as_of_day: u8,
    ) -> Result<Reconciliation, ServiceError> {
        let id = ReconciliationId::parse(id)?;
        let account_id = AccountId::parse(account_id)?;
        let statement_balance =
            Money::new(CurrencyCode::parse(currency_code)?, statement_minor_units);
        let as_of = CalendarDate::new(as_of_year, as_of_month, as_of_day)?;
        let reconciliation = Reconciliation::new(
            id,
            account_id,
            statement_balance,
            as_of,
            ReconciliationStatus::Pending,
        );
        self.repository.insert_reconciliation(&reconciliation)?;
        Ok(reconciliation)
    }

    /// Loads a reconciliation by id.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_reconciliation(&self, id: &str) -> Result<Reconciliation, ServiceError> {
        let id = ReconciliationId::parse(id)?;
        Ok(self.repository.reconciliation(id)?)
    }

    /// Compares a supplied ledger balance against a pending reconciliation's
    /// statement balance, transitioning it to `Matched` or `Discrepancy`.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` or `ledger_currency_code`
    /// fail domain validation, the repository has no matching record
    /// ([`RepositoryError::NotFound`]), the reconciliation is not currently
    /// pending ([`ReconciliationError::AlreadyCompared`]), the supplied
    /// currency does not match the statement's
    /// ([`ReconciliationError::CurrencyMismatch`]), or a concurrent
    /// transition already changed its status ([`RepositoryError::Conflict`]).
    pub fn compare_reconciliation(
        &self,
        id: &str,
        ledger_currency_code: &str,
        ledger_minor_units: i64,
    ) -> Result<Reconciliation, ServiceError> {
        let id = ReconciliationId::parse(id)?;
        let reconciliation = self.repository.reconciliation(id)?;
        let ledger_balance = Money::new(
            CurrencyCode::parse(ledger_currency_code)?,
            ledger_minor_units,
        );
        let compared = reconciliation.compare(ledger_balance)?;
        self.repository.transition_reconciliation_status(
            id,
            ReconciliationStatus::Pending,
            compared.status(),
        )?;
        Ok(compared)
    }
}
