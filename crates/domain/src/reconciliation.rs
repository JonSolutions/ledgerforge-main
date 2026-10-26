//! Reconciliation of an account's ledger balance against an external
//! statement.

use crate::accounting_period::CalendarDate;
use crate::ids::{AccountId, ReconciliationId};
use crate::money::Money;

/// The status of a [`Reconciliation`] against its statement balance.
///
/// The only legal transition is [`Reconciliation::compare`] (`Pending` ->
/// `Matched` or `Pending` -> `Discrepancy`, depending on whether the
/// supplied ledger balance equals the statement balance). `Matched` and
/// `Discrepancy` are terminal for a given record: a new statement date is
/// modeled as a new `Reconciliation`, not a re-compared one, matching the
/// immutable-history pattern used elsewhere in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationStatus {
    Pending,
    Matched,
    Discrepancy,
}

/// A reconciliation of one account's ledger balance against an external
/// statement balance as of a specific date.
///
/// Every field is already validated by its own type, so construction never
/// fails; only [`Reconciliation::compare`] can fail, since it enforces the
/// legal-transition and same-currency rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    id: ReconciliationId,
    account_id: AccountId,
    statement_balance: Money,
    as_of: CalendarDate,
    status: ReconciliationStatus,
}

/// Error returned when a [`Reconciliation`] cannot be compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReconciliationError {
    #[error("cannot compare a reconciliation that is already {status:?}")]
    AlreadyCompared { status: ReconciliationStatus },
    #[error("cannot compare balances in different currencies")]
    CurrencyMismatch,
}

impl Reconciliation {
    #[must_use]
    pub fn new(
        id: ReconciliationId,
        account_id: AccountId,
        statement_balance: Money,
        as_of: CalendarDate,
        status: ReconciliationStatus,
    ) -> Self {
        Self {
            id,
            account_id,
            statement_balance,
            as_of,
            status,
        }
    }

    #[must_use]
    pub fn id(&self) -> ReconciliationId {
        self.id
    }

    #[must_use]
    pub fn account_id(&self) -> AccountId {
        self.account_id
    }

    #[must_use]
    pub fn statement_balance(&self) -> Money {
        self.statement_balance
    }

    #[must_use]
    pub fn as_of(&self) -> CalendarDate {
        self.as_of
    }

    #[must_use]
    pub fn status(&self) -> ReconciliationStatus {
        self.status
    }

    /// Compare `ledger_balance` against this reconciliation's statement
    /// balance, transitioning to [`ReconciliationStatus::Matched`] if they
    /// are equal or [`ReconciliationStatus::Discrepancy`] otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`ReconciliationError::AlreadyCompared`] unless the current
    /// status is [`ReconciliationStatus::Pending`], or
    /// [`ReconciliationError::CurrencyMismatch`] if `ledger_balance` is in a
    /// different currency than the statement balance.
    pub fn compare(mut self, ledger_balance: Money) -> Result<Self, ReconciliationError> {
        if self.status != ReconciliationStatus::Pending {
            return Err(ReconciliationError::AlreadyCompared {
                status: self.status,
            });
        }
        if ledger_balance.currency() != self.statement_balance.currency() {
            return Err(ReconciliationError::CurrencyMismatch);
        }
        self.status = if ledger_balance == self.statement_balance {
            ReconciliationStatus::Matched
        } else {
            ReconciliationStatus::Discrepancy
        };
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::currency::CurrencyCode;

    #[test]
    fn constructs_a_reconciliation_with_a_positive_balance() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let as_of = CalendarDate::new(2026, 1, 31).unwrap();
        let reconciliation = Reconciliation::new(
            ReconciliationId::generate(),
            AccountId::generate(),
            Money::new(usd, 10_000),
            as_of,
            ReconciliationStatus::Pending,
        );
        assert_eq!(reconciliation.statement_balance().minor_units(), 10_000);
        assert_eq!(reconciliation.as_of(), as_of);
    }

    #[test]
    fn constructs_a_reconciliation_with_a_zero_balance() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let as_of = CalendarDate::new(2026, 1, 31).unwrap();
        let reconciliation = Reconciliation::new(
            ReconciliationId::generate(),
            AccountId::generate(),
            Money::zero(usd),
            as_of,
            ReconciliationStatus::Pending,
        );
        assert!(reconciliation.statement_balance().is_zero());
    }

    #[test]
    fn constructs_a_reconciliation_with_a_negative_balance() {
        // A contra or overdrawn account can legitimately reconcile to a
        // negative statement balance.
        let usd = CurrencyCode::parse("USD").unwrap();
        let as_of = CalendarDate::new(2026, 1, 31).unwrap();
        let reconciliation = Reconciliation::new(
            ReconciliationId::generate(),
            AccountId::generate(),
            Money::new(usd, -500),
            as_of,
            ReconciliationStatus::Pending,
        );
        assert_eq!(reconciliation.statement_balance().minor_units(), -500);
    }

    #[test]
    fn constructs_a_reconciliation_in_each_status() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let as_of = CalendarDate::new(2026, 1, 31).unwrap();
        for status in [
            ReconciliationStatus::Pending,
            ReconciliationStatus::Matched,
            ReconciliationStatus::Discrepancy,
        ] {
            let reconciliation = Reconciliation::new(
                ReconciliationId::generate(),
                AccountId::generate(),
                Money::new(usd, 10_000),
                as_of,
                status,
            );
            assert_eq!(reconciliation.status(), status);
        }
    }

    fn pending_reconciliation(statement_balance: Money) -> Reconciliation {
        Reconciliation::new(
            ReconciliationId::generate(),
            AccountId::generate(),
            statement_balance,
            CalendarDate::new(2026, 1, 31).unwrap(),
            ReconciliationStatus::Pending,
        )
    }

    #[test]
    fn compare_matches_an_equal_ledger_balance() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let reconciliation = pending_reconciliation(Money::new(usd, 10_000));
        let compared = reconciliation.compare(Money::new(usd, 10_000)).unwrap();
        assert_eq!(compared.status(), ReconciliationStatus::Matched);
    }

    #[test]
    fn compare_flags_a_discrepancy_for_a_different_ledger_balance() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let reconciliation = pending_reconciliation(Money::new(usd, 10_000));
        let compared = reconciliation.compare(Money::new(usd, 9_500)).unwrap();
        assert_eq!(compared.status(), ReconciliationStatus::Discrepancy);
    }

    #[test]
    fn compare_rejects_a_different_currency() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let eur = CurrencyCode::parse("EUR").unwrap();
        let reconciliation = pending_reconciliation(Money::new(usd, 10_000));
        assert_eq!(
            reconciliation.compare(Money::new(eur, 10_000)),
            Err(ReconciliationError::CurrencyMismatch)
        );
    }

    #[test]
    fn compare_rejects_a_reconciliation_that_is_already_matched() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let reconciliation = pending_reconciliation(Money::new(usd, 10_000))
            .compare(Money::new(usd, 10_000))
            .unwrap();
        assert_eq!(
            reconciliation.compare(Money::new(usd, 10_000)),
            Err(ReconciliationError::AlreadyCompared {
                status: ReconciliationStatus::Matched
            })
        );
    }

    #[test]
    fn compare_rejects_a_reconciliation_that_is_already_a_discrepancy() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let reconciliation = pending_reconciliation(Money::new(usd, 10_000))
            .compare(Money::new(usd, 9_500))
            .unwrap();
        assert_eq!(
            reconciliation.compare(Money::new(usd, 10_000)),
            Err(ReconciliationError::AlreadyCompared {
                status: ReconciliationStatus::Discrepancy
            })
        );
    }
}
