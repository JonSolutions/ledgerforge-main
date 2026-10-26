//! Typed, deterministic engine failures.
//!
//! Each responsibility owns one validation error -- [`RecoveryError`] for
//! claim leases, [`SchedulingError`] for candidate metadata and dependency
//! graphs, and [`ExecutionError`] for retry policies and attempt evaluation --
//! and [`EngineError`] is the single type every [`crate::Engine`] method
//! returns, wrapping those plus the already-sanitized persistence errors.

use domain::JournalTransactionId;
use persistence::{ClaimantIdError, RepositoryError, StorageError};
use thiserror::Error;

/// Typed deterministic recovery validation failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RecoveryError {
    #[error("claim lease must be between 1 and {max} seconds, got {actual}")]
    InvalidClaimLease { actual: u64, max: u64 },
}

/// Typed validation failures for attempt evaluation.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ExecutionError {
    #[error("maximum attempts must be between 1 and {max}, got {actual}")]
    InvalidMaxAttempts { actual: u16, max: u16 },
    #[error("retry delay must not exceed {max} seconds, got {actual}")]
    InvalidRetryDelay { actual: u64, max: u64 },
    #[error("attempt must be between 1 and {max}, got {actual}")]
    InvalidAttempt { actual: u16, max: u16 },
    #[error("retry availability exceeds the supported timestamp range")]
    RetryTimestampOutOfRange,
}

/// Typed deterministic scheduling validation failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum SchedulingError {
    #[error("priority must be between {min} and {max}, got {actual}")]
    InvalidPriority { actual: i16, min: i16, max: i16 },
    #[error("journal has {actual} dependencies; the maximum is {max}")]
    TooManyDependencies { actual: usize, max: usize },
    #[error("selection has {actual} candidates; the maximum is {max}")]
    TooManyCandidates { actual: usize, max: usize },
    #[error("selection contains duplicate journal {transaction_id}")]
    DuplicateCandidate {
        transaction_id: JournalTransactionId,
    },
    #[error("journal {transaction_id} depends on itself")]
    SelfDependency {
        transaction_id: JournalTransactionId,
    },
    #[error("journal {transaction_id} repeats dependency {dependency_id}")]
    DuplicateDependency {
        transaction_id: JournalTransactionId,
        dependency_id: JournalTransactionId,
    },
    #[error("journal {transaction_id} has missing dependency {dependency_id}")]
    MissingDependency {
        transaction_id: JournalTransactionId,
        dependency_id: JournalTransactionId,
    },
    #[error("journal dependency graph contains a cycle")]
    DependencyCycle,
}

/// Typed, sanitized engine initialization failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum EngineError {
    /// The supplied claimant identity is empty or over the length limit.
    #[error("engine claimant id is invalid: {0}")]
    InvalidClaimantId(#[from] ClaimantIdError),
    /// The database could not be opened, configured, or migrated.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Candidate scheduling metadata or its dependency graph is invalid.
    #[error(transparent)]
    Scheduling(#[from] SchedulingError),
    /// Retry policy or attempt evaluation input is invalid.
    #[error(transparent)]
    Execution(#[from] ExecutionError),
    /// Claim lease configuration is invalid.
    #[error(transparent)]
    Recovery(#[from] RecoveryError),
    /// A durable claim could not be read or written.
    #[error(transparent)]
    Repository(#[from] RepositoryError),
}
