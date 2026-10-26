//! Audit events and journal history queries.

use domain::{ActorId, AuditEvent, AuditEventId, EventSummary, JournalTransaction, Timestamp};
use persistence::{AuditEventCursor, JournalHistoryCursor, Page, PageSize};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Validates and persists a new immutable audit event.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id`, `recorded_at_unix_seconds`,
    /// `actor_id`, or `summary` fail domain validation, or the repository
    /// rejects the write (for example [`RepositoryError::Conflict`] for a
    /// duplicate id).
    pub fn record_audit_event(
        &self,
        id: &str,
        recorded_at_unix_seconds: u64,
        actor_id: &str,
        summary: &str,
    ) -> Result<AuditEvent, ServiceError> {
        let id = AuditEventId::parse(id)?;
        let recorded_at = Timestamp::from_unix_seconds(recorded_at_unix_seconds)?;
        let actor = ActorId::parse(actor_id)?;
        let summary = EventSummary::parse(summary)?;
        let event = AuditEvent::new(id, recorded_at, actor, summary);
        self.repository.insert_audit_event(&event)?;
        Ok(event)
    }

    /// Loads one immutable audit event by id.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_audit_event(&self, id: &str) -> Result<AuditEvent, ServiceError> {
        let id = AuditEventId::parse(id)?;
        Ok(self.repository.audit_event(id)?)
    }

    /// Lists audit history in ascending `(timestamp, id)` keyset order.
    ///
    /// `after` is an opaque cursor returned as a previous page's
    /// `next_cursor`; passing `None` starts from the beginning.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `page_size` is zero or exceeds
    /// [`persistence::MAX_PAGE_SIZE`], or the repository read fails.
    pub fn list_audit_events(
        &self,
        page_size: usize,
        after: Option<AuditEventCursor>,
    ) -> Result<Page<AuditEvent, AuditEventCursor>, ServiceError> {
        let page_size = PageSize::new(page_size)?;
        Ok(self.repository.audit_events(page_size, after)?)
    }

    /// Lists complete journal aggregates in ascending `(date, id)` keyset
    /// order.
    ///
    /// `after` is an opaque cursor returned as a previous page's
    /// `next_cursor`; passing `None` starts from the beginning.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `page_size` is zero or exceeds
    /// [`persistence::MAX_PAGE_SIZE`], or the repository read fails.
    pub fn list_journal_history(
        &self,
        page_size: usize,
        after: Option<JournalHistoryCursor>,
    ) -> Result<Page<JournalTransaction, JournalHistoryCursor>, ServiceError> {
        let page_size = PageSize::new(page_size)?;
        Ok(self.repository.journal_history(page_size, after)?)
    }
}
