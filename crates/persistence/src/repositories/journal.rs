//! Atomic journal aggregate writes, status transitions, and ordered history.

use domain::{JournalTransaction, JournalTransactionId, JournalTransactionStatus};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::LedgerRepository;
use super::conversions::{
    direction, format_date, parse_date, parse_journal_id, parse_status, status,
};
use super::error::{RepositoryError, classify_write};
use super::pagination::{JournalHistoryCursor, Page, PageSize, fetch_limit, into_page_with};
use super::rows::{journal_header_row, posting_from_row, posting_row};

/// Inclusive persistence limit for postings in one journal transaction.
pub const MAX_POSTINGS_PER_TRANSACTION: usize = 1_000;

impl LedgerRepository {
    /// Atomically inserts a transaction header and its ordered posting set.
    pub fn insert_journal_transaction(
        &self,
        journal: &JournalTransaction,
    ) -> Result<(), RepositoryError> {
        if journal.postings().len() > MAX_POSTINGS_PER_TRANSACTION {
            return Err(RepositoryError::TooManyPostings {
                actual: journal.postings().len(),
                max: MAX_POSTINGS_PER_TRANSACTION,
            });
        }
        let mut connection = self.write_connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| RepositoryError::WriteFailed)?;
        insert_journal_header(&transaction, journal)?;
        for posting in journal.postings() {
            transaction
                .execute(
                    "INSERT INTO postings(id, transaction_id, account_id, direction, currency_code, minor_units) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![posting.id().to_string(), journal.id().to_string(), posting.account_id().to_string(), direction(posting.direction()), posting.amount().currency().as_str(), posting.amount().minor_units()],
                )
                .map_err(classify_write)?;
        }
        transaction
            .commit()
            .map_err(|_| RepositoryError::WriteFailed)
    }

    /// Loads a transaction and all postings in stable identifier order.
    pub fn journal_transaction(
        &self,
        id: JournalTransactionId,
    ) -> Result<JournalTransaction, RepositoryError> {
        let connection = self.read_connection()?;
        load_journal_transaction(&connection, id)
    }

    /// Atomically transitions a journal transaction's status, only when it
    /// still matches `from`.
    ///
    /// Returns [`RepositoryError::Conflict`] if the stored status no longer
    /// matches `from` (for example, a concurrent transition already ran).
    pub fn transition_journal_transaction_status(
        &self,
        id: JournalTransactionId,
        from: JournalTransactionStatus,
        to: JournalTransactionStatus,
    ) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        let changed = connection
            .execute(
                "UPDATE journal_transactions SET status = ?1 WHERE id = ?2 AND status = ?3",
                params![status(to), id.to_string(), status(from)],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::Conflict);
        }
        Ok(())
    }

    /// Lists complete journal aggregates in ascending `(date, id)` keyset order.
    pub fn journal_history(
        &self,
        page_size: PageSize,
        after: Option<JournalHistoryCursor>,
    ) -> Result<Page<JournalTransaction, JournalHistoryCursor>, RepositoryError> {
        let connection = self.read_connection()?;
        let limit = fetch_limit(page_size);
        let (date, id) = after
            .map(|cursor| (format_date(cursor.occurred_at()), cursor.id().to_string()))
            .unwrap_or((String::new(), String::new()));
        let mut statement = connection
            .prepare("SELECT id FROM journal_transactions WHERE (occurred_at, id) > (?1, ?2) ORDER BY occurred_at, id LIMIT ?3")
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map(params![date, id, limit], |row| row.get::<_, String>(0))
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(parse_journal_id(
                &row.map_err(|_| RepositoryError::ReadFailed)?,
            )?);
        }
        let has_more = ids.len() > page_size.get();
        ids.truncate(page_size.get());
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            items.push(load_journal_transaction(&connection, id)?);
        }
        into_page_with(items, has_more, |last| {
            JournalHistoryCursor::new(last.occurred_at(), last.id())
        })
    }
}

/// Loads one complete journal aggregate: its header plus every posting in
/// stable identifier order.
fn load_journal_transaction(
    connection: &Connection,
    id: JournalTransactionId,
) -> Result<JournalTransaction, RepositoryError> {
    let header = connection
        .query_row(
            "SELECT status, occurred_at FROM journal_transactions WHERE id = ?1",
            [id.to_string()],
            journal_header_row,
        )
        .optional()
        .map_err(|_| RepositoryError::ReadFailed)?
        .ok_or(RepositoryError::NotFound)?;
    let mut statement = connection.prepare("SELECT id, account_id, direction, currency_code, minor_units FROM postings WHERE transaction_id = ?1 ORDER BY id").map_err(|_| RepositoryError::ReadFailed)?;
    let rows = statement
        .query_map([id.to_string()], posting_row)
        .map_err(|_| RepositoryError::ReadFailed)?;
    let mut postings = Vec::new();
    for row in rows {
        postings.push(posting_from_row(
            row.map_err(|_| RepositoryError::ReadFailed)?,
        )?);
    }
    JournalTransaction::new(
        id,
        postings,
        parse_status(&header.0)?,
        parse_date(&header.1)?,
    )
    .map_err(|_| RepositoryError::InvalidStoredData)
}

fn insert_journal_header(
    transaction: &Transaction<'_>,
    journal: &JournalTransaction,
) -> Result<(), RepositoryError> {
    transaction
        .execute(
            "INSERT INTO journal_transactions(id, status, occurred_at) VALUES (?1, ?2, ?3)",
            params![
                journal.id().to_string(),
                status(journal.status()),
                format_date(journal.occurred_at())
            ],
        )
        .map(|_| ())
        .map_err(classify_write)
}
