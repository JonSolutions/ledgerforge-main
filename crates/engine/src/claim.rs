//! Durable claim ownership and lease recovery.

use persistence::JournalClaim;

use crate::{RecoveryError, ScheduledJournal};

/// Default durable claim lease (five minutes).
pub const DEFAULT_CLAIM_LEASE_SECONDS: u64 = 300;
/// Inclusive maximum durable claim lease (24 hours).
pub const MAX_CLAIM_LEASE_SECONDS: u64 = 86_400;

/// Validated non-zero duration after which abandoned ownership may be recovered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClaimLease(u64);

impl ClaimLease {
    pub fn new(seconds: u64) -> Result<Self, RecoveryError> {
        if seconds == 0 || seconds > MAX_CLAIM_LEASE_SECONDS {
            return Err(RecoveryError::InvalidClaimLease {
                actual: seconds,
                max: MAX_CLAIM_LEASE_SECONDS,
            });
        }
        Ok(Self(seconds))
    }

    #[must_use]
    pub const fn seconds(self) -> u64 {
        self.0
    }
}

impl Default for ClaimLease {
    fn default() -> Self {
        Self(DEFAULT_CLAIM_LEASE_SECONDS)
    }
}

/// A selected schedule entry and its exclusive durable claim.
#[derive(Debug)]
pub struct ClaimedJournal {
    pub(crate) schedule: ScheduledJournal,
    pub(crate) claim: JournalClaim,
}

impl ClaimedJournal {
    #[must_use]
    pub fn schedule(&self) -> &ScheduledJournal {
        &self.schedule
    }

    #[must_use]
    pub fn claim(&self) -> &JournalClaim {
        &self.claim
    }
}
