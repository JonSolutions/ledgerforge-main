//! Conversions between stored column representations and typed domain values.
//!
//! Every decoding failure collapses to [`RepositoryError::InvalidStoredData`]
//! so that stored data problems never leak parser detail to callers.

use domain::{
    AccountId, AccountKind, AccountingPeriodId, CalendarDate, DebitOrCredit, JournalTransactionId,
    JournalTransactionStatus, PeriodStatus, PostingId, ReconciliationId, ReconciliationStatus,
};

use super::error::RepositoryError;

pub(super) fn parse_id(value: &str) -> Result<AccountId, RepositoryError> {
    AccountId::parse(value).map_err(|_| RepositoryError::InvalidStoredData)
}
pub(super) fn parse_posting_id(value: &str) -> Result<PostingId, RepositoryError> {
    PostingId::parse(value).map_err(|_| RepositoryError::InvalidStoredData)
}
pub(super) fn parse_journal_id(value: &str) -> Result<JournalTransactionId, RepositoryError> {
    JournalTransactionId::parse(value).map_err(|_| RepositoryError::InvalidStoredData)
}
pub(super) fn parse_accounting_period_id(
    value: &str,
) -> Result<AccountingPeriodId, RepositoryError> {
    AccountingPeriodId::parse(value).map_err(|_| RepositoryError::InvalidStoredData)
}
pub(super) fn parse_reconciliation_id(value: &str) -> Result<ReconciliationId, RepositoryError> {
    ReconciliationId::parse(value).map_err(|_| RepositoryError::InvalidStoredData)
}
pub(super) fn period_status(value: PeriodStatus) -> &'static str {
    match value {
        PeriodStatus::Open => "open",
        PeriodStatus::Closed => "closed",
    }
}
pub(super) fn parse_period_status(value: &str) -> Result<PeriodStatus, RepositoryError> {
    match value {
        "open" => Ok(PeriodStatus::Open),
        "closed" => Ok(PeriodStatus::Closed),
        _ => Err(RepositoryError::InvalidStoredData),
    }
}
pub(super) fn reconciliation_status(value: ReconciliationStatus) -> &'static str {
    match value {
        ReconciliationStatus::Pending => "pending",
        ReconciliationStatus::Matched => "matched",
        ReconciliationStatus::Discrepancy => "discrepancy",
    }
}
pub(super) fn parse_reconciliation_status(
    value: &str,
) -> Result<ReconciliationStatus, RepositoryError> {
    match value {
        "pending" => Ok(ReconciliationStatus::Pending),
        "matched" => Ok(ReconciliationStatus::Matched),
        "discrepancy" => Ok(ReconciliationStatus::Discrepancy),
        _ => Err(RepositoryError::InvalidStoredData),
    }
}
pub(super) fn account_kind(value: AccountKind) -> &'static str {
    match value {
        AccountKind::Asset => "asset",
        AccountKind::Liability => "liability",
        AccountKind::Equity => "equity",
        AccountKind::Revenue => "revenue",
        AccountKind::Expense => "expense",
    }
}
pub(super) fn parse_account_kind(value: &str) -> Result<AccountKind, RepositoryError> {
    match value {
        "asset" => Ok(AccountKind::Asset),
        "liability" => Ok(AccountKind::Liability),
        "equity" => Ok(AccountKind::Equity),
        "revenue" => Ok(AccountKind::Revenue),
        "expense" => Ok(AccountKind::Expense),
        _ => Err(RepositoryError::InvalidStoredData),
    }
}
pub(super) fn direction(value: DebitOrCredit) -> &'static str {
    match value {
        DebitOrCredit::Debit => "debit",
        DebitOrCredit::Credit => "credit",
    }
}
pub(super) fn parse_direction(value: &str) -> Result<DebitOrCredit, RepositoryError> {
    match value {
        "debit" => Ok(DebitOrCredit::Debit),
        "credit" => Ok(DebitOrCredit::Credit),
        _ => Err(RepositoryError::InvalidStoredData),
    }
}
pub(super) fn status(value: JournalTransactionStatus) -> &'static str {
    match value {
        JournalTransactionStatus::Draft => "draft",
        JournalTransactionStatus::Posted => "posted",
        JournalTransactionStatus::Voided => "voided",
    }
}
pub(super) fn parse_status(value: &str) -> Result<JournalTransactionStatus, RepositoryError> {
    match value {
        "draft" => Ok(JournalTransactionStatus::Draft),
        "posted" => Ok(JournalTransactionStatus::Posted),
        "voided" => Ok(JournalTransactionStatus::Voided),
        _ => Err(RepositoryError::InvalidStoredData),
    }
}
pub(super) fn format_date(value: CalendarDate) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        value.year(),
        value.month(),
        value.day()
    )
}
pub(super) fn parse_date(value: &str) -> Result<CalendarDate, RepositoryError> {
    let mut parts = value.split('-');
    let year = parts
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(RepositoryError::InvalidStoredData)?;
    let month = parts
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(RepositoryError::InvalidStoredData)?;
    let day = parts
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or(RepositoryError::InvalidStoredData)?;
    if parts.next().is_some() {
        return Err(RepositoryError::InvalidStoredData);
    }
    CalendarDate::new(year, month, day).map_err(|_| RepositoryError::InvalidStoredData)
}
