//! Immutable audit-event storage and stable history ordering.

use domain::{AuditEvent, AuditEventId};
use rusqlite::{OptionalExtension, params};

use super::LedgerRepository;
use super::error::{RepositoryError, classify_write};
use super::pagination::{AuditEventCursor, Page, PageSize, fetch_limit, into_page};
use super::rows::{audit_event_from_row, audit_event_row};

impl LedgerRepository {
    /// Inserts one immutable audit event.
    pub fn insert_audit_event(&self, event: &AuditEvent) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        let seconds = i64::try_from(event.recorded_at().unix_seconds())
            .map_err(|_| RepositoryError::WriteFailed)?;
        connection
            .execute(
                "INSERT INTO audit_events(id, occurred_at_unix_seconds, actor_id, summary) VALUES (?1, ?2, ?3, ?4)",
                params![event.id().to_string(), seconds, event.actor().as_str(), event.summary().as_str()],
            )
            .map(|_| ())
            .map_err(classify_write)
    }

    /// Loads one immutable audit event by id.
    pub fn audit_event(&self, id: AuditEventId) -> Result<AuditEvent, RepositoryError> {
        let connection = self.read_connection()?;
        let row = connection
            .query_row(
                "SELECT id, occurred_at_unix_seconds, actor_id, summary FROM audit_events WHERE id = ?1",
                [id.to_string()],
                audit_event_row,
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        audit_event_from_row(row)
    }

    /// Lists audit history in ascending `(timestamp, id)` keyset order.
    pub fn audit_events(
        &self,
        page_size: PageSize,
        after: Option<AuditEventCursor>,
    ) -> Result<Page<AuditEvent, AuditEventCursor>, RepositoryError> {
        let connection = self.read_connection()?;
        let limit = fetch_limit(page_size);
        let (seconds, id) = after
            .map(|cursor| {
                (
                    cursor.recorded_at().unix_seconds() as i64,
                    cursor.id().to_string(),
                )
            })
            .unwrap_or((-1, String::new()));
        let mut statement = connection
            .prepare("SELECT id, occurred_at_unix_seconds, actor_id, summary FROM audit_events WHERE (occurred_at_unix_seconds, id) > (?1, ?2) ORDER BY occurred_at_unix_seconds, id LIMIT ?3")
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map(params![seconds, id, limit], audit_event_row)
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(audit_event_from_row(
                row.map_err(|_| RepositoryError::ReadFailed)?,
            )?);
        }
        into_page(items, page_size, |last| {
            AuditEventCursor::new(last.recorded_at(), last.id())
        })
    }
}
