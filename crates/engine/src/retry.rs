//! Retry policy and processing-attempt outcomes.

use domain::JournalTransactionId;

use crate::{ExecutionError, ScheduledJournal};

pub const MAX_ATTEMPTS: u16 = 100;
/// Inclusive maximum fixed delay between attempts (24 hours).
pub const MAX_RETRY_DELAY_SECONDS: u64 = 86_400;
/// Validated retry limits for a scheduled journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryPolicy {
    pub(crate) max_attempts: u16,
    pub(crate) delay_seconds: u64,
}

impl RetryPolicy {
    /// Creates a policy with a non-zero bounded attempt count and delay.
    pub fn new(max_attempts: u16, delay_seconds: u64) -> Result<Self, ExecutionError> {
        if max_attempts == 0 || max_attempts > MAX_ATTEMPTS {
            return Err(ExecutionError::InvalidMaxAttempts {
                actual: max_attempts,
                max: MAX_ATTEMPTS,
            });
        }
        if delay_seconds > MAX_RETRY_DELAY_SECONDS {
            return Err(ExecutionError::InvalidRetryDelay {
                actual: delay_seconds,
                max: MAX_RETRY_DELAY_SECONDS,
            });
        }
        Ok(Self {
            max_attempts,
            delay_seconds,
        })
    }

    #[must_use]
    pub const fn max_attempts(self) -> u16 {
        self.max_attempts
    }

    #[must_use]
    pub const fn delay_seconds(self) -> u64 {
        self.delay_seconds
    }
}

/// Result reported by the processor for one claimed attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptOutcome {
    Succeeded,
    RetryableFailure,
    PermanentFailure,
}

/// Observable result after evaluating or cancelling claimed work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Completion {
    Succeeded {
        transaction_id: JournalTransactionId,
    },
    RetryScheduled {
        schedule: ScheduledJournal,
        next_attempt: u16,
    },
    PermanentlyFailed {
        transaction_id: JournalTransactionId,
    },
    RetriesExhausted {
        transaction_id: JournalTransactionId,
        attempts: u16,
    },
    Cancelled {
        transaction_id: JournalTransactionId,
    },
}
