//! Bounded page sizes, keyset cursors, and deterministic page assembly.

use domain::{
    AccountCode, AuditEventId, CalendarDate, CurrencyCode, JournalTransactionId, Timestamp,
};

use super::error::RepositoryError;

/// Inclusive maximum number of history records returned by one query.
pub const MAX_PAGE_SIZE: usize = 1_000;

/// A validated non-zero history page size bounded by [`MAX_PAGE_SIZE`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageSize(usize);

impl PageSize {
    pub fn new(value: usize) -> Result<Self, RepositoryError> {
        if value == 0 || value > MAX_PAGE_SIZE {
            return Err(RepositoryError::InvalidPageSize {
                actual: value,
                max: MAX_PAGE_SIZE,
            });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Keyset position after an audit event in `(timestamp, id)` order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuditEventCursor {
    recorded_at: Timestamp,
    id: AuditEventId,
}

/// Keyset position after a journal transaction in `(date, id)` order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JournalHistoryCursor {
    occurred_at: CalendarDate,
    id: JournalTransactionId,
}

/// Keyset position after a currency in ascending `code` order. `code` is the
/// table's primary key, so it alone is a total order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrencyCursor {
    code: CurrencyCode,
}

/// Keyset position after an account in ascending `code` order. `code` is
/// unique, so it alone is a total order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountCursor {
    code: AccountCode,
}

impl AuditEventCursor {
    /// Creates a continuation position from validated history fields.
    #[must_use]
    pub const fn new(recorded_at: Timestamp, id: AuditEventId) -> Self {
        Self { recorded_at, id }
    }

    #[must_use]
    pub const fn recorded_at(self) -> Timestamp {
        self.recorded_at
    }

    #[must_use]
    pub const fn id(self) -> AuditEventId {
        self.id
    }
}

impl JournalHistoryCursor {
    /// Creates a continuation position from validated history fields.
    #[must_use]
    pub const fn new(occurred_at: CalendarDate, id: JournalTransactionId) -> Self {
        Self { occurred_at, id }
    }

    #[must_use]
    pub const fn occurred_at(self) -> CalendarDate {
        self.occurred_at
    }

    #[must_use]
    pub const fn id(self) -> JournalTransactionId {
        self.id
    }
}

impl CurrencyCursor {
    /// Creates a continuation position from an already validated currency code.
    #[must_use]
    pub const fn new(code: CurrencyCode) -> Self {
        Self { code }
    }

    /// Returns the stable code represented by this cursor.
    #[must_use]
    pub const fn code(self) -> CurrencyCode {
        self.code
    }
}

impl AccountCursor {
    /// Creates a continuation position from an already validated account code.
    #[must_use]
    pub fn new(code: AccountCode) -> Self {
        Self { code }
    }

    /// Returns the stable code represented by this cursor.
    #[must_use]
    pub fn code(&self) -> &AccountCode {
        &self.code
    }
}

/// One deterministic page and the cursor for continuing after its final item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page<T, C> {
    pub items: Vec<T>,
    pub next_cursor: Option<C>,
}

/// Returns the row limit that over-fetches one record, so a query can detect
/// whether a further page exists without a second round trip.
pub(super) fn fetch_limit(page_size: PageSize) -> i64 {
    page_size.get() as i64 + 1
}

/// Truncates an over-fetched result to `page_size` and derives the
/// continuation cursor from the final retained item.
pub(super) fn into_page<T, C>(
    mut items: Vec<T>,
    page_size: PageSize,
    cursor: impl FnOnce(&T) -> C,
) -> Result<Page<T, C>, RepositoryError> {
    let has_more = items.len() > page_size.get();
    items.truncate(page_size.get());
    into_page_with(items, has_more, cursor)
}

/// Assembles a page whose over-fetch the caller already resolved, for queries
/// that detect the boundary before materializing their items.
pub(super) fn into_page_with<T, C>(
    items: Vec<T>,
    has_more: bool,
    cursor: impl FnOnce(&T) -> C,
) -> Result<Page<T, C>, RepositoryError> {
    let next_cursor = if has_more {
        Some(cursor(
            items.last().ok_or(RepositoryError::InvalidStoredData)?,
        ))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}
