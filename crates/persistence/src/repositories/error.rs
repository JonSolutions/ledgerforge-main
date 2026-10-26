//! Typed repository failures and sanitized SQLite error classification.

use rusqlite::ErrorCode;
use thiserror::Error;

/// Typed, sanitized repository failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RepositoryError {
    #[error("the requested ledger record was not found")]
    NotFound,
    #[error("the ledger record conflicts with existing data")]
    Conflict,
    #[error("a referenced ledger record does not exist")]
    MissingReference,
    #[error("account hierarchy would contain a cycle")]
    AccountHierarchyCycle,
    #[error("journal transaction has {actual} postings; the maximum is {max}")]
    TooManyPostings { actual: usize, max: usize },
    #[error("page size must be between 1 and {max}, got {actual}")]
    InvalidPageSize { actual: usize, max: usize },
    #[error("could not read ledger data")]
    ReadFailed,
    #[error("could not write ledger data")]
    WriteFailed,
    #[error("stored ledger data is invalid")]
    InvalidStoredData,
    #[error("the journal transaction is already claimed")]
    AlreadyClaimed,
    #[error("the journal claim is not owned by this claimant")]
    ClaimNotOwned,
    #[error("account balance overflowed the minor-unit range")]
    BalanceOverflow,
}

/// Maps a SQLite write diagnostic onto its sanitized repository category,
/// distinguishing foreign-key violations from other constraint conflicts.
pub(super) fn classify_write(error: rusqlite::Error) -> RepositoryError {
    match error.sqlite_error() {
        Some(code)
            if code.code == ErrorCode::ConstraintViolation
                && code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
        {
            RepositoryError::MissingReference
        }
        Some(code) if code.code == ErrorCode::ConstraintViolation => RepositoryError::Conflict,
        _ => RepositoryError::WriteFailed,
    }
}
