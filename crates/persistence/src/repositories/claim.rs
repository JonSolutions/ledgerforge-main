//! Exclusive journal-processing claims: validated ownership identity, the
//! durable claim record, and the atomic acquire, recover, and release paths.

use std::fmt;

use domain::{JournalTransactionId, Timestamp};
use rusqlite::params;
use thiserror::Error;
use uuid::Uuid;

use super::LedgerRepository;
use super::error::{RepositoryError, classify_write};

/// Inclusive character limit for a journal claim owner identifier.
pub const MAX_CLAIMANT_ID_LENGTH: usize = 128;

/// A validated, bounded identifier for one journal-processing claimant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimantId(String);

impl ClaimantId {
    /// Parses an identifier after trimming surrounding whitespace.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, ClaimantIdError> {
        let value = input.as_ref().trim();
        if value.is_empty() {
            return Err(ClaimantIdError::Empty);
        }
        let length = value.chars().count();
        if length > MAX_CLAIMANT_ID_LENGTH {
            return Err(ClaimantIdError::TooLong {
                actual: length,
                max: MAX_CLAIMANT_ID_LENGTH,
            });
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Invalid journal claimant identifiers.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ClaimantIdError {
    #[error("claimant id must not be empty")]
    Empty,
    #[error("claimant id must be at most {max} characters, got {actual}")]
    TooLong { actual: usize, max: usize },
}

/// Exclusive ownership of one journal transaction's pending work.
#[derive(Clone, Eq, PartialEq)]
pub struct JournalClaim {
    transaction_id: JournalTransactionId,
    claimant_id: ClaimantId,
    claim_token: Uuid,
}

impl fmt::Debug for JournalClaim {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JournalClaim")
            .field("transaction_id", &self.transaction_id)
            .field("claimant_id", &self.claimant_id)
            .field("claim_token", &"[REDACTED]")
            .finish()
    }
}

impl JournalClaim {
    #[must_use]
    pub fn transaction_id(&self) -> JournalTransactionId {
        self.transaction_id
    }

    #[must_use]
    pub fn claimant_id(&self) -> &ClaimantId {
        &self.claimant_id
    }
}

impl LedgerRepository {
    /// Atomically acquires exclusive processing ownership for one journal.
    ///
    /// SQLite serializes the conditional insert, so at most one concurrent
    /// caller can succeed. The claim remains durable until its owner releases
    /// it; expiry and recovery policy belong to the engine milestone.
    pub fn claim_journal_transaction(
        &self,
        transaction_id: JournalTransactionId,
        claimant_id: ClaimantId,
    ) -> Result<JournalClaim, RepositoryError> {
        let epoch =
            Timestamp::from_unix_seconds(0).map_err(|_| RepositoryError::InvalidStoredData)?;
        self.claim_journal_transaction_at(transaction_id, claimant_id, epoch)
    }

    /// Atomically acquires ownership and records the caller-supplied time.
    pub fn claim_journal_transaction_at(
        &self,
        transaction_id: JournalTransactionId,
        claimant_id: ClaimantId,
        acquired_at: Timestamp,
    ) -> Result<JournalClaim, RepositoryError> {
        let connection = self.write_connection()?;
        let claim_token = Uuid::new_v4();
        let changed = connection
            .execute(
                "INSERT INTO journal_claims(transaction_id, claimant_id, claim_token, acquired_at_seconds) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(transaction_id) DO NOTHING",
                params![transaction_id.to_string(), claimant_id.as_str(), claim_token.to_string(), acquired_at.unix_seconds() as i64],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::AlreadyClaimed);
        }
        Ok(JournalClaim {
            transaction_id,
            claimant_id,
            claim_token,
        })
    }

    /// Atomically replaces ownership only when the existing claim expired at
    /// or before the caller-supplied boundary.
    pub fn recover_expired_journal_claim(
        &self,
        transaction_id: JournalTransactionId,
        claimant_id: ClaimantId,
        acquired_at: Timestamp,
        expired_at_or_before: Timestamp,
    ) -> Result<JournalClaim, RepositoryError> {
        let connection = self.write_connection()?;
        let claim_token = Uuid::new_v4();
        let changed = connection
            .execute(
                "UPDATE journal_claims SET claimant_id = ?2, claim_token = ?3, acquired_at_seconds = ?4 WHERE transaction_id = ?1 AND acquired_at_seconds <= ?5",
                params![transaction_id.to_string(), claimant_id.as_str(), claim_token.to_string(), acquired_at.unix_seconds() as i64, expired_at_or_before.unix_seconds() as i64],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::AlreadyClaimed);
        }
        Ok(JournalClaim {
            transaction_id,
            claimant_id,
            claim_token,
        })
    }

    /// Releases a claim only when both its journal and owner still match.
    pub fn release_journal_claim(&self, claim: &JournalClaim) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        let changed = connection
            .execute(
                "DELETE FROM journal_claims WHERE transaction_id = ?1 AND claimant_id = ?2 AND claim_token = ?3",
                params![claim.transaction_id.to_string(), claim.claimant_id.as_str(), claim.claim_token.to_string()],
            )
            .map_err(classify_write)?;
        if changed == 0 {
            return Err(RepositoryError::ClaimNotOwned);
        }
        Ok(())
    }
}
