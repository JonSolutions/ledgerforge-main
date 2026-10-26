//! LedgerForge deterministic core engine.
//!
//! Initialization validates engine identity and storage. Scheduling accepts a
//! bounded candidate graph, validates all dependencies, and atomically claims
//! the first eligible journal in stable priority/availability/id order.
//! Retry and claim recovery remain deterministic because callers supply all
//! evaluation times and attempt information.

mod claim;
mod core;
mod error;
mod graph;
mod retry;
mod scheduling;

pub use claim::{ClaimLease, ClaimedJournal, DEFAULT_CLAIM_LEASE_SECONDS, MAX_CLAIM_LEASE_SECONDS};
pub use core::Engine;
pub use error::{EngineError, ExecutionError, RecoveryError, SchedulingError};
pub use graph::MAX_SELECTION_CANDIDATES;
pub use persistence::{ClaimantId, ClaimantIdError};
pub use retry::{AttemptOutcome, Completion, MAX_ATTEMPTS, MAX_RETRY_DELAY_SECONDS, RetryPolicy};
pub use scheduling::{
    MAX_DEPENDENCIES_PER_JOURNAL, MAX_PRIORITY, MIN_PRIORITY, Priority, ScheduledJournal,
};
