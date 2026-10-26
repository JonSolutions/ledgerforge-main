//! LedgerForge domain crate.
//!
//! Validated identifiers and the primary domain entities (`Account`,
//! `JournalTransaction`, `Posting`, `Currency`, `AccountingPeriod`,
//! `Reconciliation`, `AuditEvent`) described in `PROJECT_GOAL.md`. This
//! crate performs no I/O: every value is either valid by construction or
//! rejected with a typed error, and nothing here reads the system clock,
//! the filesystem, or the network.
//!
//! Domain definitions and policy types (`LF-M01-002`) are implemented:
//! lifecycle-status definitions (`JournalTransactionStatus`,
//! `ReconciliationStatus`) and the `NormalBalance` accounting policy.
//! Cross-entity validation rules and legal state transitions
//! (`LF-M01-003`) are also implemented: balance-by-currency enforcement
//! (`JournalTransaction::new`), the legal `post`/`void`,
//! `close`/`reopen`, and `compare` transitions on `JournalTransaction`,
//! `AccountingPeriod`, and `Reconciliation`, accounting-period-closed and
//! date-range enforcement (`AccountingPeriod::validate_posting_date`), and
//! account-hierarchy cycle-detection policy (`Account::would_create_cycle`).
//! Canonical serde serialization (`LF-M01-004`) is implemented for every
//! public domain value and entity. Identifiers and currency codes serialize
//! as strings, calendar dates as `YYYY-MM-DD`, enum variants as snake_case,
//! and entities as named-field objects. Deserialization rejects unknown
//! entity fields and always re-enters the validated parsers and constructors,
//! so external payloads cannot bypass domain invariants or configured limits.

pub mod account;
pub mod accounting_period;
pub mod audit_event;
pub mod currency;
pub mod ids;
pub mod journal_transaction;
pub mod money;
pub mod posting;
pub mod reconciliation;
mod serialization;

pub use account::{
    Account, AccountCode, AccountCodeError, AccountError, AccountKind, AccountName,
    AccountNameError, NormalBalance,
};
pub use accounting_period::{
    AccountingPeriod, AccountingPeriodError, CalendarDate, CalendarDateError, PeriodStatus,
};
pub use audit_event::{
    ActorId, ActorIdError, AuditEvent, EventSummary, EventSummaryError, Timestamp, TimestampError,
};
pub use currency::{
    Currency, CurrencyCode, CurrencyCodeError, CurrencyError, CurrencyName, CurrencyNameError,
};
pub use ids::{
    AccountId, AccountingPeriodId, AuditEventId, IdError, JournalTransactionId, PostingId,
    ReconciliationId,
};
pub use journal_transaction::{
    JournalTransaction, JournalTransactionError, JournalTransactionStatus,
};
pub use money::{Money, MoneyError};
pub use posting::{DebitOrCredit, Posting, PostingError};
pub use reconciliation::{Reconciliation, ReconciliationError, ReconciliationStatus};
