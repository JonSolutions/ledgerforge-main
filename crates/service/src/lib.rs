//! LedgerForge typed application services.
//!
//! `LF-M06-001` implements primary resource services: `LedgerService`
//! composes validated domain construction with [`LedgerRepository`]
//! persistence, giving future adapters (the `M07` HTTP API and `M08` CLI)
//! one place to create and read the primary resources -- `Currency`,
//! `Account`, and `JournalTransaction` -- from raw, unvalidated caller
//! input. Identifiers, codes, names, and dates arrive as plain text or
//! integers and are parsed through the same validated domain constructors
//! Rust callers use, so external payloads can never bypass a domain
//! invariant or configured limit. Every method returns either the
//! persisted, fully validated entity or a typed [`ServiceError`]; nothing
//! here panics on caller input, reads a clock, or leaks SQL, database
//! paths, or other internals.
//!
//! `JournalTransaction`s created through `post_journal_transaction` are
//! already `Posted`: posting is the primary, immediately observable
//! capability `PROJECT_GOAL.md` requires ("Store immutable posted
//! transactions"). `LF-M06-002` adds `AccountingPeriod` and `Reconciliation`
//! persistence and every remaining lifecycle transition:
//! `create_draft_journal_transaction`/`post_draft_journal_transaction`/
//! `void_journal_transaction` on a `JournalTransaction`,
//! `create_accounting_period`/`close_accounting_period`/
//! `reopen_accounting_period` on an `AccountingPeriod`, and
//! `create_reconciliation`/`compare_reconciliation` on a `Reconciliation`.
//! Every transition method loads the current record, applies the same
//! domain transition method Rust callers use (so an illegal transition is
//! rejected before any write), and then persists the change with a
//! repository update conditioned on the status it just observed; if a
//! concurrent caller already transitioned the record, that conditional
//! update affects zero rows and surfaces as a typed
//! [`RepositoryError::Conflict`] rather than silently overwriting it.
//!
//! `LF-M06-003` adds history, event, and operational services.
//! `record_audit_event`/`get_audit_event`/`list_audit_events` and
//! `list_journal_history` expose the persistence layer's bounded keyset
//! pagination (`Page`, `PageSize`, `AuditEventCursor`, `JournalHistoryCursor`,
//! re-exported from `persistence` so callers never need that crate
//! directly); `after` is always an opaque cursor returned by a previous
//! page. `account_balance` and `trial_balance` are the operational read
//! models `PROJECT_GOAL.md` requires ("Calculate account balances and trial
//! balances deterministically"): both sum only `Posted` postings using
//! checked `i64` arithmetic (`Draft` postings are not yet real, and a
//! `Voided` transaction's original postings are excluded rather than
//! automatically reversed), so a trial balance's entries always sum to zero.
//!
//! `LF-M06-004` completes bounded pagination across every primary resource:
//! `list_currencies` and `list_accounts` expose the same keyset pagination
//! contract (`Page`, `PageSize`, `CurrencyCursor`, `AccountCursor`,
//! re-exported from `persistence`) already used for audit events and journal
//! history, ordered ascending by each resource's unique `code`. `ServiceError`
//! was already, since `LF-M06-001`, a single typed enum wrapping every
//! reachable domain validation error plus the persistence layer's
//! already-sanitized [`RepositoryError`] -- no variant here can carry SQL
//! text, a database path, or any other internal detail, and no method in
//! this crate panics on caller input.

mod accounting_periods;
mod accounts;
mod audit;
mod balances;
mod currencies;
mod error;
mod inputs;
mod journal_transactions;
mod reconciliations;

pub use error::ServiceError;
pub use inputs::PostingInput;
pub use persistence::{
    AccountCursor, AuditEventCursor, CurrencyCursor, JournalHistoryCursor, LedgerRepository, Page,
    PageSize, RepositoryError,
};

/// Typed application services for LedgerForge's primary resources.
///
/// See the crate documentation for scope and the validation contract every
/// method follows.
#[derive(Clone, Debug)]
pub struct LedgerService {
    repository: LedgerRepository,
}

impl LedgerService {
    #[must_use]
    pub fn new(repository: LedgerRepository) -> Self {
        Self { repository }
    }

    /// Returns the repository this service persists resources through.
    #[must_use]
    pub fn repository(&self) -> &LedgerRepository {
        &self.repository
    }
}
