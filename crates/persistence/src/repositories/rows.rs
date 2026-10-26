//! Decoding of stored SQLite rows into validated domain aggregates.
//!
//! Each aggregate has one row shape and one decoder, so a single-record lookup
//! and its listing counterpart always reconstruct records identically.

use domain::{
    Account, AccountCode, AccountName, AccountingPeriod, ActorId, AuditEvent, AuditEventId,
    Currency, CurrencyCode, CurrencyName, EventSummary, Money, Posting, Reconciliation, Timestamp,
};
use rusqlite::Row;

use super::conversions::{
    parse_account_kind, parse_accounting_period_id, parse_date, parse_direction, parse_id,
    parse_period_status, parse_posting_id, parse_reconciliation_id, parse_reconciliation_status,
};
use super::error::RepositoryError;

/// `code, name, minor_unit_scale` from `currencies`.
pub(super) type CurrencyRow = (String, String, u8);
/// `id, code, name, kind, parent_id` from `accounts`.
pub(super) type AccountRow = (String, String, String, String, Option<String>);
/// `id, start_date, end_date, status` from `accounting_periods`.
pub(super) type AccountingPeriodRow = (String, String, String, String);
/// `id, account_id, currency_code, statement_minor_units, statement_date,
/// status` from `reconciliations`.
pub(super) type ReconciliationRow = (String, String, String, i64, String, String);
/// `id, occurred_at_unix_seconds, actor_id, summary` from `audit_events`.
pub(super) type AuditEventRow = (String, i64, String, String);
/// `id, account_id, direction, currency_code, minor_units` from `postings`.
pub(super) type PostingRow = (String, String, String, String, i64);
/// `status, occurred_at` from `journal_transactions`.
pub(super) type JournalHeaderRow = (String, String);
/// A posting's contribution to one balance: its grouping key, direction, and
/// signed magnitude.
pub(super) type BalanceRow = (String, String, i64);

pub(super) fn currency_row(row: &Row<'_>) -> rusqlite::Result<CurrencyRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

pub(super) fn currency_from_row(row: CurrencyRow) -> Result<Currency, RepositoryError> {
    Currency::new(
        CurrencyCode::parse(&row.0).map_err(|_| RepositoryError::InvalidStoredData)?,
        CurrencyName::parse(row.1).map_err(|_| RepositoryError::InvalidStoredData)?,
        row.2,
    )
    .map_err(|_| RepositoryError::InvalidStoredData)
}

pub(super) fn account_row(row: &Row<'_>) -> rusqlite::Result<AccountRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

pub(super) fn account_from_row(row: AccountRow) -> Result<Account, RepositoryError> {
    Account::new(
        parse_id(&row.0)?,
        AccountCode::parse(row.1).map_err(|_| RepositoryError::InvalidStoredData)?,
        AccountName::parse(row.2).map_err(|_| RepositoryError::InvalidStoredData)?,
        parse_account_kind(&row.3)?,
        row.4.as_deref().map(parse_id).transpose()?,
    )
    .map_err(|_| RepositoryError::InvalidStoredData)
}

pub(super) fn accounting_period_row(row: &Row<'_>) -> rusqlite::Result<AccountingPeriodRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

pub(super) fn accounting_period_from_row(
    row: AccountingPeriodRow,
) -> Result<AccountingPeriod, RepositoryError> {
    AccountingPeriod::new(
        parse_accounting_period_id(&row.0)?,
        parse_date(&row.1)?,
        parse_date(&row.2)?,
        parse_period_status(&row.3)?,
    )
    .map_err(|_| RepositoryError::InvalidStoredData)
}

pub(super) fn reconciliation_row(row: &Row<'_>) -> rusqlite::Result<ReconciliationRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

pub(super) fn reconciliation_from_row(
    row: ReconciliationRow,
) -> Result<Reconciliation, RepositoryError> {
    Ok(Reconciliation::new(
        parse_reconciliation_id(&row.0)?,
        parse_id(&row.1)?,
        Money::new(
            CurrencyCode::parse(&row.2).map_err(|_| RepositoryError::InvalidStoredData)?,
            row.3,
        ),
        parse_date(&row.4)?,
        parse_reconciliation_status(&row.5)?,
    ))
}

pub(super) fn audit_event_row(row: &Row<'_>) -> rusqlite::Result<AuditEventRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

pub(super) fn audit_event_from_row(row: AuditEventRow) -> Result<AuditEvent, RepositoryError> {
    let seconds = u64::try_from(row.1).map_err(|_| RepositoryError::InvalidStoredData)?;
    Ok(AuditEvent::new(
        AuditEventId::parse(&row.0).map_err(|_| RepositoryError::InvalidStoredData)?,
        Timestamp::from_unix_seconds(seconds).map_err(|_| RepositoryError::InvalidStoredData)?,
        ActorId::parse(row.2).map_err(|_| RepositoryError::InvalidStoredData)?,
        EventSummary::parse(row.3).map_err(|_| RepositoryError::InvalidStoredData)?,
    ))
}

pub(super) fn posting_row(row: &Row<'_>) -> rusqlite::Result<PostingRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

pub(super) fn posting_from_row(row: PostingRow) -> Result<Posting, RepositoryError> {
    Posting::new(
        parse_posting_id(&row.0)?,
        parse_id(&row.1)?,
        parse_direction(&row.2)?,
        Money::new(
            CurrencyCode::parse(&row.3).map_err(|_| RepositoryError::InvalidStoredData)?,
            row.4,
        ),
    )
    .map_err(|_| RepositoryError::InvalidStoredData)
}

pub(super) fn journal_header_row(row: &Row<'_>) -> rusqlite::Result<JournalHeaderRow> {
    Ok((row.get(0)?, row.get(1)?))
}

pub(super) fn balance_row(row: &Row<'_>) -> rusqlite::Result<BalanceRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}
