//! Core engine initialization, selection, recovery, and completion behavior.

use std::collections::BTreeSet;

use domain::{JournalTransactionId, Timestamp};
use persistence::{
    ClaimantId, ConnectionManager, LedgerRepository, MigrationReport, RepositoryError,
};

use crate::claim::{ClaimLease, ClaimedJournal};
use crate::error::{EngineError, ExecutionError};
use crate::graph::validate_candidate_graph;
use crate::retry::{AttemptOutcome, Completion, RetryPolicy};
use crate::scheduling::ScheduledJournal;

/// A deterministic core engine bound to one ledger database and one
/// validated claimant identity.
///
/// An `Engine` is only constructed through [`Engine::initialize`], so every
/// live instance has already confirmed its database schema is current and
/// its claimant identity is valid.
#[derive(Clone, Debug)]
pub struct Engine {
    repository: LedgerRepository,
    claimant_id: ClaimantId,
    migration_report: MigrationReport,
    claim_lease: ClaimLease,
}

impl Engine {
    /// Brings the engine up against one ledger database.
    ///
    /// Initialization, in order:
    ///
    /// 1. Validates `claimant_id` (bounded, non-empty; see [`ClaimantId`]).
    ///    Invalid input is rejected before storage is touched.
    /// 2. Migrates the database to [`persistence::CURRENT_SCHEMA_VERSION`]
    ///    if it is not already current. This step is idempotent, so
    ///    re-initializing an up-to-date database applies nothing.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::InvalidClaimantId`] if `claimant_id` is empty
    /// or exceeds [`persistence::MAX_CLAIMANT_ID_LENGTH`] characters, or
    /// [`EngineError::Storage`] if the database cannot be opened, is
    /// misconfigured, or its migration history is incompatible with this
    /// build.
    pub fn initialize(
        manager: ConnectionManager,
        claimant_id: impl AsRef<str>,
    ) -> Result<Self, EngineError> {
        Self::initialize_with_lease(manager, claimant_id, ClaimLease::default())
    }

    /// Initializes an engine with an explicit validated claim lease.
    pub fn initialize_with_lease(
        manager: ConnectionManager,
        claimant_id: impl AsRef<str>,
        claim_lease: ClaimLease,
    ) -> Result<Self, EngineError> {
        let claimant_id = ClaimantId::parse(claimant_id)?;
        let migration_report = manager.migrate()?;
        Ok(Self {
            repository: LedgerRepository::new(manager),
            claimant_id,
            migration_report,
            claim_lease,
        })
    }

    /// Returns this engine's validated claimant identity.
    #[must_use]
    pub fn claimant_id(&self) -> &ClaimantId {
        &self.claimant_id
    }

    /// Returns the schema migration outcome observed during initialization.
    #[must_use]
    pub fn migration_report(&self) -> MigrationReport {
        self.migration_report
    }

    /// Returns the repository this engine will use to process journal work.
    #[must_use]
    pub fn repository(&self) -> &LedgerRepository {
        &self.repository
    }

    #[must_use]
    pub const fn claim_lease(&self) -> ClaimLease {
        self.claim_lease
    }

    /// Validates and orders a complete candidate graph, then atomically claims
    /// the first available journal whose dependencies are all complete.
    ///
    /// Eligible journals are ordered by priority descending, availability
    /// ascending, then journal identifier ascending. A candidate already
    /// claimed by another engine is skipped and selection continues. The
    /// complete input is validated before any claim is attempted.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Scheduling`] for an invalid or excessive graph,
    /// or [`EngineError::Repository`] when claim storage fails. A dependency
    /// is valid when it appears in either `candidates` or `completed`.
    pub fn claim_next(
        &self,
        candidates: &[ScheduledJournal],
        completed: &BTreeSet<JournalTransactionId>,
        as_of: Timestamp,
    ) -> Result<Option<ClaimedJournal>, EngineError> {
        validate_candidate_graph(candidates, completed)?;

        let mut eligible: Vec<&ScheduledJournal> = candidates
            .iter()
            .filter(|candidate| {
                !completed.contains(&candidate.transaction_id)
                    && candidate.available_at <= as_of
                    && candidate
                        .dependencies
                        .iter()
                        .all(|dependency| completed.contains(dependency))
            })
            .collect();
        eligible.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| left.available_at.cmp(&right.available_at))
                .then_with(|| left.transaction_id.cmp(&right.transaction_id))
        });

        for schedule in eligible {
            match self.repository.claim_journal_transaction_at(
                schedule.transaction_id,
                self.claimant_id.clone(),
                as_of,
            ) {
                Ok(claim) => {
                    return Ok(Some(ClaimedJournal {
                        schedule: schedule.clone(),
                        claim,
                    }));
                }
                Err(RepositoryError::AlreadyClaimed) => {
                    let Some(expiry_boundary) = as_of
                        .unix_seconds()
                        .checked_sub(self.claim_lease.seconds())
                        .and_then(|seconds| Timestamp::from_unix_seconds(seconds).ok())
                    else {
                        continue;
                    };
                    match self.repository.recover_expired_journal_claim(
                        schedule.transaction_id,
                        self.claimant_id.clone(),
                        as_of,
                        expiry_boundary,
                    ) {
                        Ok(claim) => {
                            return Ok(Some(ClaimedJournal {
                                schedule: schedule.clone(),
                                claim,
                            }));
                        }
                        Err(RepositoryError::AlreadyClaimed) => {}
                        Err(error) => return Err(EngineError::Repository(error)),
                    }
                }
                Err(error) => return Err(EngineError::Repository(error)),
            }
        }
        Ok(None)
    }

    /// Evaluates one claimed processing attempt and releases its durable claim.
    /// Retryable failures below the configured attempt limit retain scheduling
    /// metadata but move availability forward by the fixed retry delay.
    pub fn complete_attempt(
        &self,
        claimed: ClaimedJournal,
        attempt: u16,
        outcome: AttemptOutcome,
        evaluated_at: Timestamp,
        policy: RetryPolicy,
    ) -> Result<Completion, EngineError> {
        if attempt == 0 || attempt > policy.max_attempts {
            return Err(ExecutionError::InvalidAttempt {
                actual: attempt,
                max: policy.max_attempts,
            }
            .into());
        }
        let transaction_id = claimed.schedule.transaction_id;
        let completion = match outcome {
            AttemptOutcome::Succeeded => Completion::Succeeded { transaction_id },
            AttemptOutcome::PermanentFailure => Completion::PermanentlyFailed { transaction_id },
            AttemptOutcome::RetryableFailure if attempt == policy.max_attempts => {
                Completion::RetriesExhausted {
                    transaction_id,
                    attempts: attempt,
                }
            }
            AttemptOutcome::RetryableFailure => {
                let seconds = evaluated_at
                    .unix_seconds()
                    .checked_add(policy.delay_seconds)
                    .ok_or(ExecutionError::RetryTimestampOutOfRange)?;
                let available_at = Timestamp::from_unix_seconds(seconds)
                    .map_err(|_| ExecutionError::RetryTimestampOutOfRange)?;
                let mut schedule = claimed.schedule.clone();
                schedule.available_at = available_at;
                Completion::RetryScheduled {
                    schedule,
                    next_attempt: attempt + 1,
                }
            }
        };
        self.repository.release_journal_claim(&claimed.claim)?;
        Ok(completion)
    }

    /// Cancels claimed work and releases ownership without scheduling a retry.
    pub fn cancel(&self, claimed: ClaimedJournal) -> Result<Completion, EngineError> {
        let transaction_id = claimed.schedule.transaction_id;
        self.repository.release_journal_claim(&claimed.claim)?;
        Ok(Completion::Cancelled { transaction_id })
    }
}
