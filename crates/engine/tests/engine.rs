#![allow(clippy::unwrap_used)]

use configuration::DatabasePath;
use domain::{JournalTransactionId, Timestamp};
use engine::{
    AttemptOutcome, ClaimLease, ClaimantIdError, Completion, DEFAULT_CLAIM_LEASE_SECONDS, Engine,
    EngineError, ExecutionError, MAX_ATTEMPTS, MAX_CLAIM_LEASE_SECONDS,
    MAX_DEPENDENCIES_PER_JOURNAL, MAX_PRIORITY, MAX_RETRY_DELAY_SECONDS, MAX_SELECTION_CANDIDATES,
    MIN_PRIORITY, Priority, RecoveryError, RetryPolicy, ScheduledJournal, SchedulingError,
};
use persistence::{
    CURRENT_SCHEMA_VERSION, ConnectionManager, MAX_CLAIMANT_ID_LENGTH, StorageError,
};
use rusqlite::params;
use std::collections::BTreeSet;
use tempfile::TempDir;

fn manager() -> (TempDir, ConnectionManager) {
    let directory = TempDir::new().unwrap();
    let path = DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap();
    (directory, ConnectionManager::new(&path))
}

fn id(value: u128) -> JournalTransactionId {
    JournalTransactionId::parse(&uuid_text(value)).unwrap()
}

fn uuid_text(value: u128) -> String {
    format!("{value:032x}")
}

fn at(seconds: u64) -> Timestamp {
    Timestamp::from_unix_seconds(seconds).unwrap()
}

fn scheduled(
    transaction_id: JournalTransactionId,
    priority: i16,
    available_at: u64,
    dependencies: Vec<JournalTransactionId>,
) -> ScheduledJournal {
    ScheduledJournal::new(
        transaction_id,
        Priority::new(priority).unwrap(),
        at(available_at),
        dependencies,
    )
    .unwrap()
}

fn insert_journals(manager: &ConnectionManager, ids: &[JournalTransactionId]) {
    let connection = manager.connect().unwrap();
    for transaction_id in ids {
        connection
            .execute(
                "INSERT INTO journal_transactions(id, status, occurred_at) VALUES (?1, 'draft', '2026-08-09')",
                params![transaction_id.to_string()],
            )
            .unwrap();
    }
}

#[test]
fn initializes_a_fresh_database_and_reports_the_migration() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager, "engine-1").unwrap();
    assert_eq!(engine.claimant_id().as_str(), "engine-1");
    assert_eq!(
        engine.migration_report().current_version,
        CURRENT_SCHEMA_VERSION
    );
    assert_eq!(engine.migration_report().previous_version, 0);
    assert!(engine.migration_report().applied > 0);
}

#[test]
fn reinitializing_an_up_to_date_database_is_idempotent_and_deterministic() {
    let (_directory, manager) = manager();
    let first = Engine::initialize(manager.clone(), "engine-1").unwrap();

    let second = Engine::initialize(manager, "engine-2").unwrap();
    assert_eq!(
        second.migration_report().previous_version,
        CURRENT_SCHEMA_VERSION
    );
    assert_eq!(second.migration_report().applied, 0);
    assert_eq!(
        first.migration_report().current_version,
        second.migration_report().current_version
    );
}

#[test]
fn claimant_id_accepts_the_exact_boundary_length() {
    let (_directory, manager) = manager();
    let boundary = "x".repeat(MAX_CLAIMANT_ID_LENGTH);
    let engine = Engine::initialize(manager, &boundary).unwrap();
    assert_eq!(engine.claimant_id().as_str(), boundary);
}

#[test]
fn claimant_id_rejects_empty_and_over_length_input() {
    let (_directory, manager) = manager();
    assert_eq!(
        Engine::initialize(manager, "   ").unwrap_err(),
        EngineError::InvalidClaimantId(ClaimantIdError::Empty)
    );

    let (_directory, manager) = self::manager();
    let too_long = "x".repeat(MAX_CLAIMANT_ID_LENGTH + 1);
    assert_eq!(
        Engine::initialize(manager, too_long).unwrap_err(),
        EngineError::InvalidClaimantId(ClaimantIdError::TooLong {
            actual: MAX_CLAIMANT_ID_LENGTH + 1,
            max: MAX_CLAIMANT_ID_LENGTH,
        })
    );
}

#[test]
fn invalid_claimant_id_is_rejected_before_any_migration_runs() {
    let (_directory, manager) = manager();
    assert_eq!(
        Engine::initialize(manager.clone(), "").unwrap_err(),
        EngineError::InvalidClaimantId(ClaimantIdError::Empty)
    );

    let connection = manager.connect().unwrap();
    let migrations_table_exists: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        migrations_table_exists, 0,
        "an invalid claimant id must not touch storage"
    );
}

#[test]
fn unavailable_storage_returns_a_sanitized_typed_failure() {
    let directory = TempDir::new().unwrap();
    let secret = "customer-secret-ledger.sqlite3";
    let path = DatabasePath::new(directory.path().join(secret).join("database.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);

    let error = Engine::initialize(manager, "engine-1").unwrap_err();
    assert_eq!(error, EngineError::Storage(StorageError::ConnectionFailed));

    let rendered = error.to_string();
    assert!(!rendered.contains(secret));
    assert!(!rendered.contains(directory.path().to_str().unwrap()));
}

#[test]
fn incompatible_schema_history_returns_a_typed_failure() {
    let (_directory, manager) = manager();
    manager.migrate().unwrap();
    let connection = manager.connect().unwrap();
    connection
        .execute(
            "UPDATE schema_migrations SET name = 'unexpected' WHERE version = 1",
            [],
        )
        .unwrap();
    drop(connection);

    assert_eq!(
        Engine::initialize(manager, "engine-1").unwrap_err(),
        EngineError::Storage(StorageError::IncompatibleSchema)
    );
}

#[test]
fn engine_debug_output_does_not_disclose_the_database_path() {
    let directory = TempDir::new().unwrap();
    let secret = "customer-secret-ledger.sqlite3";
    let path = DatabasePath::new(directory.path().join(secret)).unwrap();
    let manager = ConnectionManager::new(&path);

    let engine = Engine::initialize(manager, "engine-1").unwrap();
    let rendered = format!("{engine:?}");
    assert!(!rendered.contains(secret));
    assert!(!rendered.contains(directory.path().to_str().unwrap()));
}

#[test]
fn claims_available_dependency_satisfied_work_in_total_order() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let [earlier_id, later_id, high_id] = [id(1), id(2), id(3)];
    insert_journals(&manager, &[earlier_id, later_id, high_id]);
    let candidates = vec![
        scheduled(later_id, 5, 20, vec![]),
        scheduled(earlier_id, 5, 10, vec![]),
        scheduled(high_id, 6, 20, vec![]),
    ];

    let first = engine
        .claim_next(&candidates, &BTreeSet::new(), at(20))
        .unwrap()
        .unwrap();
    assert_eq!(first.schedule().transaction_id(), high_id);
    engine
        .repository()
        .release_journal_claim(first.claim())
        .unwrap();

    let equal_priority = &candidates[..2];
    let second = engine
        .claim_next(equal_priority, &BTreeSet::new(), at(20))
        .unwrap()
        .unwrap();
    assert_eq!(second.schedule().transaction_id(), earlier_id);
    engine
        .repository()
        .release_journal_claim(second.claim())
        .unwrap();

    let same_time = vec![
        scheduled(later_id, 5, 10, vec![]),
        scheduled(earlier_id, 5, 10, vec![]),
    ];
    let third = engine
        .claim_next(&same_time, &BTreeSet::new(), at(20))
        .unwrap()
        .unwrap();
    assert_eq!(third.schedule().transaction_id(), earlier_id);
}

#[test]
fn availability_and_dependencies_gate_selection_at_the_exact_instant() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let dependency = id(10);
    let candidate_id = id(11);
    insert_journals(&manager, &[candidate_id]);
    let candidate = scheduled(candidate_id, 0, 100, vec![dependency]);
    let candidates = [candidate, scheduled(dependency, 0, 200, vec![])];

    assert!(
        engine
            .claim_next(&candidates, &BTreeSet::new(), at(100))
            .unwrap()
            .is_none()
    );
    let completed = BTreeSet::from([dependency]);
    assert!(
        engine
            .claim_next(&candidates, &completed, at(99))
            .unwrap()
            .is_none()
    );
    let claim = engine
        .claim_next(&candidates, &completed, at(100))
        .unwrap()
        .unwrap();
    assert_eq!(claim.schedule().transaction_id(), candidate_id);
}

#[test]
fn claim_contention_skips_owned_work_and_selects_the_next_candidate() {
    let (_directory, manager) = manager();
    let first_engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let second_engine = Engine::initialize(manager.clone(), "engine-2").unwrap();
    let first_id = id(21);
    let second_id = id(22);
    insert_journals(&manager, &[first_id, second_id]);
    let candidates = vec![
        scheduled(first_id, 10, 0, vec![]),
        scheduled(second_id, 0, 0, vec![]),
    ];

    let owned = first_engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    let selected = second_engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(owned.schedule().transaction_id(), first_id);
    assert_eq!(selected.schedule().transaction_id(), second_id);
}

#[test]
fn validates_priority_and_per_journal_dependency_boundaries() {
    assert_eq!(Priority::new(MIN_PRIORITY).unwrap().get(), MIN_PRIORITY);
    assert_eq!(Priority::new(MAX_PRIORITY).unwrap().get(), MAX_PRIORITY);
    assert_eq!(
        Priority::new(MAX_PRIORITY + 1),
        Err(SchedulingError::InvalidPriority {
            actual: MAX_PRIORITY + 1,
            min: MIN_PRIORITY,
            max: MAX_PRIORITY,
        })
    );

    let dependencies: Vec<_> = (100..100 + MAX_DEPENDENCIES_PER_JOURNAL as u128)
        .map(id)
        .collect();
    assert!(
        ScheduledJournal::new(id(99), Priority::default(), at(0), dependencies.clone()).is_ok()
    );
    let mut excessive = dependencies;
    excessive.push(id(999));
    assert_eq!(
        ScheduledJournal::new(id(99), Priority::default(), at(0), excessive),
        Err(SchedulingError::TooManyDependencies {
            actual: MAX_DEPENDENCIES_PER_JOURNAL + 1,
            max: MAX_DEPENDENCIES_PER_JOURNAL,
        })
    );
}

#[test]
fn rejects_self_duplicate_missing_and_cyclic_dependencies() {
    let a = id(201);
    let b = id(202);
    assert_eq!(
        ScheduledJournal::new(a, Priority::default(), at(0), vec![a]),
        Err(SchedulingError::SelfDependency { transaction_id: a })
    );
    assert_eq!(
        ScheduledJournal::new(a, Priority::default(), at(0), vec![b, b]),
        Err(SchedulingError::DuplicateDependency {
            transaction_id: a,
            dependency_id: b,
        })
    );

    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager, "engine-1").unwrap();
    let missing = scheduled(a, 0, 0, vec![b]);
    assert_eq!(
        engine
            .claim_next(&[missing], &BTreeSet::new(), at(0))
            .unwrap_err(),
        EngineError::Scheduling(SchedulingError::MissingDependency {
            transaction_id: a,
            dependency_id: b,
        })
    );
    let cycle = vec![scheduled(a, 0, 0, vec![b]), scheduled(b, 0, 0, vec![a])];
    assert_eq!(
        engine
            .claim_next(&cycle, &BTreeSet::new(), at(0))
            .unwrap_err(),
        EngineError::Scheduling(SchedulingError::DependencyCycle)
    );
}

#[test]
fn validates_candidate_count_and_duplicate_identity_before_storage() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager, "engine-1").unwrap();
    let candidates: Vec<_> = (1..=MAX_SELECTION_CANDIDATES as u128)
        .map(|value| scheduled(id(1_000 + value), 0, 1, vec![]))
        .collect();
    assert!(
        engine
            .claim_next(&candidates, &BTreeSet::new(), at(0))
            .unwrap()
            .is_none()
    );
    let mut excessive = candidates;
    excessive.push(scheduled(id(9_999), 0, 1, vec![]));
    assert_eq!(
        engine
            .claim_next(&excessive, &BTreeSet::new(), at(0))
            .unwrap_err(),
        EngineError::Scheduling(SchedulingError::TooManyCandidates {
            actual: MAX_SELECTION_CANDIDATES + 1,
            max: MAX_SELECTION_CANDIDATES,
        })
    );

    let duplicate_id = id(50_000);
    let duplicates = vec![
        scheduled(duplicate_id, 0, 1, vec![]),
        scheduled(duplicate_id, 1, 1, vec![]),
    ];
    assert_eq!(
        engine
            .claim_next(&duplicates, &BTreeSet::new(), at(0))
            .unwrap_err(),
        EngineError::Scheduling(SchedulingError::DuplicateCandidate {
            transaction_id: duplicate_id,
        })
    );
}

#[test]
fn claim_storage_failure_is_typed_and_sanitized() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager, "engine-1").unwrap();
    let candidate = scheduled(id(60_000), 0, 0, vec![]);
    let error = engine
        .claim_next(&[candidate], &BTreeSet::new(), at(0))
        .unwrap_err();
    assert_eq!(
        error,
        EngineError::Repository(persistence::RepositoryError::MissingReference)
    );
    let rendered = format!("{error:?} {error}");
    assert!(!rendered.contains("FOREIGN KEY"));
    assert!(!rendered.contains("journal_claims"));
}

#[test]
fn success_and_permanent_failure_are_terminal_and_release_claims() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let transaction_id = id(70_001);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 0, vec![])];
    let policy = RetryPolicy::new(3, 10).unwrap();

    let succeeded = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(
        engine
            .complete_attempt(succeeded, 1, AttemptOutcome::Succeeded, at(50), policy)
            .unwrap(),
        Completion::Succeeded { transaction_id }
    );
    let failed = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(
        engine
            .complete_attempt(failed, 1, AttemptOutcome::PermanentFailure, at(50), policy)
            .unwrap(),
        Completion::PermanentlyFailed { transaction_id }
    );
    assert!(
        engine
            .claim_next(&candidates, &BTreeSet::new(), at(0))
            .unwrap()
            .is_some(),
        "both terminal evaluations must release ownership"
    );
}

#[test]
fn retry_is_rescheduled_at_the_exact_delay_and_exhausts_at_the_limit() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let transaction_id = id(70_002);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 7, 1, vec![])];
    let policy = RetryPolicy::new(2, MAX_RETRY_DELAY_SECONDS).unwrap();
    let first = engine
        .claim_next(&candidates, &BTreeSet::new(), at(1))
        .unwrap()
        .unwrap();
    let retry = engine
        .complete_attempt(first, 1, AttemptOutcome::RetryableFailure, at(100), policy)
        .unwrap();
    assert!(matches!(retry, Completion::RetryScheduled { .. }));
    let (schedule, next_attempt) = match retry {
        Completion::RetryScheduled {
            schedule,
            next_attempt,
        } => (schedule, next_attempt),
        _ => return,
    };
    assert_eq!(next_attempt, 2);
    assert_eq!(schedule.available_at(), at(100 + MAX_RETRY_DELAY_SECONDS));
    assert_eq!(schedule.priority().get(), 7);
    assert!(
        engine
            .claim_next(std::slice::from_ref(&schedule), &BTreeSet::new(), at(100))
            .unwrap()
            .is_none()
    );
    let second = engine
        .claim_next(
            &[schedule],
            &BTreeSet::new(),
            at(100 + MAX_RETRY_DELAY_SECONDS),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        engine
            .complete_attempt(second, 2, AttemptOutcome::RetryableFailure, at(200), policy)
            .unwrap(),
        Completion::RetriesExhausted {
            transaction_id,
            attempts: 2
        }
    );
}

#[test]
fn cancellation_is_terminal_and_releases_ownership() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let transaction_id = id(70_003);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 0, vec![])];
    let claimed = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(
        engine.cancel(claimed).unwrap(),
        Completion::Cancelled { transaction_id }
    );
    assert!(
        engine
            .claim_next(&candidates, &BTreeSet::new(), at(0))
            .unwrap()
            .is_some()
    );
}

#[test]
fn retry_policy_attempt_and_timestamp_inputs_are_bounded() {
    assert_eq!(
        RetryPolicy::new(0, 0),
        Err(ExecutionError::InvalidMaxAttempts {
            actual: 0,
            max: MAX_ATTEMPTS
        })
    );
    assert!(RetryPolicy::new(MAX_ATTEMPTS, MAX_RETRY_DELAY_SECONDS).is_ok());
    assert_eq!(
        RetryPolicy::new(MAX_ATTEMPTS + 1, 0),
        Err(ExecutionError::InvalidMaxAttempts {
            actual: MAX_ATTEMPTS + 1,
            max: MAX_ATTEMPTS
        })
    );
    assert_eq!(
        RetryPolicy::new(1, MAX_RETRY_DELAY_SECONDS + 1),
        Err(ExecutionError::InvalidRetryDelay {
            actual: MAX_RETRY_DELAY_SECONDS + 1,
            max: MAX_RETRY_DELAY_SECONDS
        })
    );

    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let transaction_id = id(70_004);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 0, vec![])];
    let claimed = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(
        engine
            .complete_attempt(
                claimed,
                0,
                AttemptOutcome::Succeeded,
                at(0),
                RetryPolicy::new(1, 0).unwrap()
            )
            .unwrap_err(),
        EngineError::Execution(ExecutionError::InvalidAttempt { actual: 0, max: 1 })
    );
    let still_owned = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap();
    assert!(
        still_owned.is_none(),
        "invalid input must not release the claim"
    );

    let overflow_id = id(70_005);
    insert_journals(&manager, &[overflow_id]);
    let overflow = engine
        .claim_next(
            &[scheduled(overflow_id, 0, 0, vec![])],
            &BTreeSet::new(),
            at(0),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        engine
            .complete_attempt(
                overflow,
                1,
                AttemptOutcome::RetryableFailure,
                Timestamp::from_unix_seconds(253_402_300_799).unwrap(),
                RetryPolicy::new(2, 1).unwrap()
            )
            .unwrap_err(),
        EngineError::Execution(ExecutionError::RetryTimestampOutOfRange)
    );
}

#[test]
fn stale_claim_release_failure_is_typed_for_completion_and_cancellation() {
    let (_directory, manager) = manager();
    let engine = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let transaction_id = id(70_006);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 0, vec![])];
    let claimed = engine
        .claim_next(&candidates, &BTreeSet::new(), at(0))
        .unwrap()
        .unwrap();
    engine
        .repository()
        .release_journal_claim(claimed.claim())
        .unwrap();
    assert_eq!(
        engine.cancel(claimed).unwrap_err(),
        EngineError::Repository(persistence::RepositoryError::ClaimNotOwned)
    );
}

#[test]
fn claim_lease_limits_are_validated_at_both_inclusive_boundaries() {
    assert_eq!(ClaimLease::new(1).unwrap().seconds(), 1);
    assert_eq!(
        ClaimLease::new(MAX_CLAIM_LEASE_SECONDS).unwrap().seconds(),
        MAX_CLAIM_LEASE_SECONDS
    );
    for actual in [0, MAX_CLAIM_LEASE_SECONDS + 1] {
        assert_eq!(
            ClaimLease::new(actual),
            Err(RecoveryError::InvalidClaimLease {
                actual,
                max: MAX_CLAIM_LEASE_SECONDS
            })
        );
    }
}

#[test]
fn abandoned_claim_is_recovered_only_at_the_exact_expiry_boundary() {
    let (_directory, manager) = manager();
    let first = Engine::initialize(manager.clone(), "engine-1").unwrap();
    let second = Engine::initialize(manager.clone(), "engine-2").unwrap();
    let transaction_id = id(80_001);
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 100, vec![])];
    let stale = first
        .claim_next(&candidates, &BTreeSet::new(), at(100))
        .unwrap()
        .unwrap();

    assert!(
        second
            .claim_next(
                &candidates,
                &BTreeSet::new(),
                at(100 + DEFAULT_CLAIM_LEASE_SECONDS - 1)
            )
            .unwrap()
            .is_none()
    );
    let recovered = second
        .claim_next(
            &candidates,
            &BTreeSet::new(),
            at(100 + DEFAULT_CLAIM_LEASE_SECONDS),
        )
        .unwrap()
        .unwrap();
    assert_eq!(recovered.claim().claimant_id().as_str(), "engine-2");
    assert_eq!(
        first.cancel(stale).unwrap_err(),
        EngineError::Repository(persistence::RepositoryError::ClaimNotOwned)
    );
    second.cancel(recovered).unwrap();
}

#[test]
fn recovery_survives_restart_and_repeated_evaluation_is_idempotent() {
    let (_directory, manager) = manager();
    let transaction_id = id(80_002);
    let departed = Engine::initialize(manager.clone(), "departed").unwrap();
    insert_journals(&manager, &[transaction_id]);
    let candidates = [scheduled(transaction_id, 0, 10, vec![])];
    let abandoned = departed
        .claim_next(&candidates, &BTreeSet::new(), at(10))
        .unwrap()
        .unwrap();
    drop(abandoned);

    let restarted =
        Engine::initialize_with_lease(manager, "restarted", ClaimLease::new(1).unwrap()).unwrap();
    let recovered = restarted
        .claim_next(&candidates, &BTreeSet::new(), at(11))
        .unwrap()
        .unwrap();
    assert!(
        restarted
            .claim_next(&candidates, &BTreeSet::new(), at(11))
            .unwrap()
            .is_none(),
        "replaying recovery must not create a second ownership result"
    );
    restarted.cancel(recovered).unwrap();
}

#[test]
fn concurrent_expiry_recovery_has_exactly_one_winner() {
    let (_directory, manager) = manager();
    let transaction_id = id(80_003);
    let abandoned =
        Engine::initialize_with_lease(manager.clone(), "departed", ClaimLease::new(1).unwrap())
            .unwrap();
    insert_journals(&manager, &[transaction_id]);
    let candidates = vec![scheduled(transaction_id, 0, 1, vec![])];
    let claim = abandoned
        .claim_next(&candidates, &BTreeSet::new(), at(1))
        .unwrap()
        .unwrap();
    drop(claim);

    let handles: Vec<_> = (0..8)
        .map(|index| {
            let manager = manager.clone();
            let candidates = candidates.clone();
            std::thread::spawn(move || {
                Engine::initialize_with_lease(
                    manager,
                    format!("recoverer-{index}"),
                    ClaimLease::new(1).unwrap(),
                )
                .unwrap()
                .claim_next(&candidates, &BTreeSet::new(), at(2))
                .unwrap()
            })
        })
        .collect();
    let winners = handles
        .into_iter()
        .filter_map(|handle| handle.join().unwrap())
        .count();
    assert_eq!(winners, 1);
}
