//! Typed, sanitized service failures.

use domain::{
    AccountCodeError, AccountError, AccountNameError, AccountingPeriodError, ActorIdError,
    CalendarDateError, CurrencyCodeError, CurrencyError, CurrencyNameError, EventSummaryError,
    IdError, JournalTransactionError, PostingError, ReconciliationError, TimestampError,
};
use persistence::RepositoryError;
use thiserror::Error;

/// Typed, sanitized failures for every primary resource service operation.
///
/// Every variant wraps an already-typed domain validation error or the
/// persistence layer's already-sanitized [`RepositoryError`], so no SQL
/// text, database paths, or other internals can reach a caller through this
/// type.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ServiceError {
    /// An identifier is malformed or the nil UUID.
    #[error(transparent)]
    InvalidId(#[from] IdError),
    /// A currency code is not 3 uppercase ASCII letters.
    #[error(transparent)]
    InvalidCurrencyCode(#[from] CurrencyCodeError),
    /// A currency name is empty or over the length limit.
    #[error(transparent)]
    InvalidCurrencyName(#[from] CurrencyNameError),
    /// A currency's minor-unit scale exceeds the domain limit.
    #[error(transparent)]
    InvalidCurrency(#[from] CurrencyError),
    /// An account code is empty or over the length limit.
    #[error(transparent)]
    InvalidAccountCode(#[from] AccountCodeError),
    /// An account name is empty or over the length limit.
    #[error(transparent)]
    InvalidAccountName(#[from] AccountNameError),
    /// An account would be its own parent.
    #[error(transparent)]
    InvalidAccount(#[from] AccountError),
    /// A calendar date is outside the valid range or shape.
    #[error(transparent)]
    InvalidCalendarDate(#[from] CalendarDateError),
    /// A posting amount is zero or negative.
    #[error(transparent)]
    InvalidPosting(#[from] PostingError),
    /// A journal transaction is structurally invalid, unbalanced, or its
    /// requested transition is illegal.
    #[error(transparent)]
    InvalidJournalTransaction(#[from] JournalTransactionError),
    /// An accounting period is structurally invalid or its requested
    /// transition is illegal.
    #[error(transparent)]
    InvalidAccountingPeriod(#[from] AccountingPeriodError),
    /// A reconciliation cannot be compared.
    #[error(transparent)]
    InvalidReconciliation(#[from] ReconciliationError),
    /// An audit event timestamp exceeds the domain's maximum representable
    /// value.
    #[error(transparent)]
    InvalidTimestamp(#[from] TimestampError),
    /// An audit event actor id is empty or over the length limit.
    #[error(transparent)]
    InvalidActorId(#[from] ActorIdError),
    /// An audit event summary is empty or over the length limit.
    #[error(transparent)]
    InvalidEventSummary(#[from] EventSummaryError),
    /// The repository rejected the read or write.
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}
