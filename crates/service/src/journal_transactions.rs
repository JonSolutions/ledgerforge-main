//! Journal construction, persistence, and lifecycle transitions.

use domain::{
    AccountId, CalendarDate, CurrencyCode, JournalTransaction, JournalTransactionId,
    JournalTransactionStatus, Money, Posting, PostingId,
};

use crate::{LedgerService, PostingInput, ServiceError};

impl LedgerService {
    /// Validates a balanced set of postings and persists the transaction as
    /// immediately posted.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id`, the occurred-at date, or
    /// any posting field fails domain validation, the postings do not
    /// balance by currency ([`JournalTransactionError::Unbalanced`]), fewer
    /// than two postings are supplied
    /// ([`JournalTransactionError::InsufficientPostings`]), or the
    /// repository rejects the atomic write, including a duplicate id
    /// ([`RepositoryError::Conflict`]) or a missing account/currency
    /// reference ([`RepositoryError::MissingReference`]).
    pub fn post_journal_transaction(
        &self,
        id: &str,
        postings: Vec<PostingInput>,
        occurred_at_year: i32,
        occurred_at_month: u8,
        occurred_at_day: u8,
    ) -> Result<JournalTransaction, ServiceError> {
        self.build_and_insert_journal_transaction(
            id,
            postings,
            occurred_at_year,
            occurred_at_month,
            occurred_at_day,
            JournalTransactionStatus::Posted,
        )
    }

    /// Validates a balanced set of postings and persists the transaction as
    /// an editable draft.
    ///
    /// # Errors
    ///
    /// Same validation and repository failures as
    /// [`LedgerService::post_journal_transaction`].
    pub fn create_draft_journal_transaction(
        &self,
        id: &str,
        postings: Vec<PostingInput>,
        occurred_at_year: i32,
        occurred_at_month: u8,
        occurred_at_day: u8,
    ) -> Result<JournalTransaction, ServiceError> {
        self.build_and_insert_journal_transaction(
            id,
            postings,
            occurred_at_year,
            occurred_at_month,
            occurred_at_day,
            JournalTransactionStatus::Draft,
        )
    }

    fn build_and_insert_journal_transaction(
        &self,
        id: &str,
        postings: Vec<PostingInput>,
        occurred_at_year: i32,
        occurred_at_month: u8,
        occurred_at_day: u8,
        status: JournalTransactionStatus,
    ) -> Result<JournalTransaction, ServiceError> {
        let id = JournalTransactionId::parse(id)?;
        let occurred_at = CalendarDate::new(occurred_at_year, occurred_at_month, occurred_at_day)?;
        let mut built_postings = Vec::with_capacity(postings.len());
        for input in postings {
            built_postings.push(Posting::new(
                PostingId::parse(&input.id)?,
                AccountId::parse(&input.account_id)?,
                input.direction,
                Money::new(
                    CurrencyCode::parse(&input.currency_code)?,
                    input.minor_units,
                ),
            )?);
        }
        let journal = JournalTransaction::new(id, built_postings, status, occurred_at)?;
        self.repository.insert_journal_transaction(&journal)?;
        Ok(journal)
    }

    /// Loads a complete transaction and its postings by id.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_journal_transaction(&self, id: &str) -> Result<JournalTransaction, ServiceError> {
        let id = JournalTransactionId::parse(id)?;
        Ok(self.repository.journal_transaction(id)?)
    }

    /// Posts an existing draft transaction, making it immutable.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation, the
    /// repository has no matching record ([`RepositoryError::NotFound`]),
    /// the transaction is not currently a draft
    /// ([`JournalTransactionError::IllegalTransition`]), or a concurrent
    /// transition already changed its status ([`RepositoryError::Conflict`]).
    pub fn post_draft_journal_transaction(
        &self,
        id: &str,
    ) -> Result<JournalTransaction, ServiceError> {
        let id = JournalTransactionId::parse(id)?;
        let journal = self.repository.journal_transaction(id)?;
        let posted = journal.post()?;
        self.repository.transition_journal_transaction_status(
            id,
            JournalTransactionStatus::Draft,
            JournalTransactionStatus::Posted,
        )?;
        Ok(posted)
    }

    /// Voids an existing posted transaction, reversing it.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation, the
    /// repository has no matching record ([`RepositoryError::NotFound`]),
    /// the transaction is not currently posted
    /// ([`JournalTransactionError::IllegalTransition`]), or a concurrent
    /// transition already changed its status ([`RepositoryError::Conflict`]).
    pub fn void_journal_transaction(&self, id: &str) -> Result<JournalTransaction, ServiceError> {
        let id = JournalTransactionId::parse(id)?;
        let journal = self.repository.journal_transaction(id)?;
        let voided = journal.void()?;
        self.repository.transition_journal_transaction_status(
            id,
            JournalTransactionStatus::Posted,
            JournalTransactionStatus::Voided,
        )?;
        Ok(voided)
    }
}
