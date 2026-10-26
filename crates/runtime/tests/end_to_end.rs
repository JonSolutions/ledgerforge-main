//! Genuine end-to-end verification of the combined `engine` + `runtime`
//! processing loop: `Engine::claim_next` selects and durably claims work,
//! `RuntimeCoordinator::poll` dispatches a registered operation against that
//! claimed transaction, and `Engine::complete_attempt` evaluates the outcome
//! and releases ownership. No other test combines these two crates into one
//! realistic processing cycle, and none exercises that cycle across a clean
//! application restart (`LF-M09-001`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::BTreeSet,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use configuration::DatabasePath;
use domain::{
    Account, AccountCode, AccountId, AccountKind, AccountName, CalendarDate, Currency,
    CurrencyCode, CurrencyName, DebitOrCredit, JournalTransaction, JournalTransactionId,
    JournalTransactionStatus, Money, Posting, PostingId, Timestamp,
};
use engine::{
    AttemptOutcome, ClaimLease, Completion, DEFAULT_CLAIM_LEASE_SECONDS, Engine, EngineError,
    Priority, RetryPolicy, ScheduledJournal,
};
use persistence::{ConnectionManager, LedgerRepository, StorageError};
use runtime::{
    CatalogError, ECHO_OPERATION_NAME, FailureMessage, LifecycleError, Operation, OperationCatalog,
    OperationFailure, OperationInvocation, OperationName, OperationPayload, PollConcurrency,
    PollError, REQUIRE_UTF8_OPERATION_NAME, RuntimeCoordinator, WorkerId, built_in_catalog,
};
use tempfile::TempDir;

/// A deterministic test-only operation that fails retryably while
/// `invocation.attempt()` is at or below `fails_through_attempt`, then
/// succeeds on every later attempt. It exists only to let this suite drive a
/// real `RetryableFailure` through an actual `RuntimeCoordinator::poll`
/// dispatch; it is never registered in the production `built_in_catalog`.
#[derive(Debug)]
struct FlakyOperation {
    name: OperationName,
    fails_through_attempt: u16,
}

impl FlakyOperation {
    fn new(fails_through_attempt: u16) -> Self {
        Self {
            name: OperationName::parse("test.flaky").unwrap(),
            fails_through_attempt,
        }
    }
}

impl Operation for FlakyOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> runtime::OperationResult {
        if invocation.attempt() <= self.fails_through_attempt {
            return Err(OperationFailure::Retryable(
                FailureMessage::new("dependency temporarily unavailable").unwrap(),
            ));
        }
        Ok(invocation.payload().clone())
    }
}

fn flaky_coordinator(fails_through_attempt: u16) -> RuntimeCoordinator {
    let catalog =
        OperationCatalog::new(vec![Arc::new(FlakyOperation::new(fails_through_attempt))]).unwrap();
    RuntimeCoordinator::new(catalog, PollConcurrency::new(4).unwrap())
}

/// A deterministic test-only operation that records how many times it was
/// actually executed. It exists only to prove a cooperatively cancelled poll
/// never reaches an operation's `execute`; it is never registered in the
/// production `built_in_catalog`.
#[derive(Debug)]
struct CountingOperation {
    name: OperationName,
    calls: Arc<AtomicUsize>,
}

impl Operation for CountingOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> runtime::OperationResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(invocation.payload().clone())
    }
}

fn database_path(directory: &TempDir) -> DatabasePath {
    DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap()
}

fn at(seconds: u64) -> Timestamp {
    Timestamp::from_unix_seconds(seconds).unwrap()
}

fn worker() -> WorkerId {
    WorkerId::parse("worker-1").unwrap()
}

fn coordinator() -> RuntimeCoordinator {
    RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(4).unwrap(),
    )
}

/// Seeds one currency, two accounts, and `count` distinct balanced posted
/// journal transactions through the real repository, mirroring how a caller
/// would have produced work for the engine to process.
fn seed_journals(repository: &LedgerRepository, count: usize) -> Vec<JournalTransactionId> {
    let code = CurrencyCode::parse("USD").unwrap();
    repository
        .insert_currency(
            &Currency::new(code, CurrencyName::parse("US Dollar").unwrap(), 2).unwrap(),
        )
        .unwrap();
    let debit_account = Account::new(
        AccountId::generate(),
        AccountCode::parse("1000").unwrap(),
        AccountName::parse("Cash").unwrap(),
        AccountKind::Asset,
        None,
    )
    .unwrap();
    let credit_account = Account::new(
        AccountId::generate(),
        AccountCode::parse("4000").unwrap(),
        AccountName::parse("Revenue").unwrap(),
        AccountKind::Revenue,
        None,
    )
    .unwrap();
    repository.insert_account(&debit_account).unwrap();
    repository.insert_account(&credit_account).unwrap();

    (0..count)
        .map(|_| {
            let transaction_id = JournalTransactionId::generate();
            let transaction = JournalTransaction::new(
                transaction_id,
                vec![
                    Posting::new(
                        PostingId::generate(),
                        debit_account.id(),
                        DebitOrCredit::Debit,
                        Money::new(code, 1_250),
                    )
                    .unwrap(),
                    Posting::new(
                        PostingId::generate(),
                        credit_account.id(),
                        DebitOrCredit::Credit,
                        Money::new(code, 1_250),
                    )
                    .unwrap(),
                ],
                JournalTransactionStatus::Posted,
                CalendarDate::new(2026, 8, 15).unwrap(),
            )
            .unwrap();
            repository.insert_journal_transaction(&transaction).unwrap();
            transaction_id
        })
        .collect()
}

/// Seeds exactly one balanced posted journal transaction.
fn seed_journal(repository: &LedgerRepository) -> JournalTransactionId {
    seed_journals(repository, 1)
        .into_iter()
        .next()
        .expect("seed_journals(_, 1) always returns exactly one id")
}

fn schedule(transaction_id: JournalTransactionId) -> ScheduledJournal {
    ScheduledJournal::new(transaction_id, Priority::new(0).unwrap(), at(1_000), vec![]).unwrap()
}

/// Claims `transaction_id`, dispatches the echo operation with `payload`
/// through the coordinator, and evaluates the result with the engine,
/// returning both the operation's raw output and the engine's completion.
fn run_one_echo_cycle(
    engine: &Engine,
    coordinator: &RuntimeCoordinator,
    transaction_id: JournalTransactionId,
    payload: &[u8],
    as_of: u64,
) -> (OperationPayload, Completion) {
    let candidates = [schedule(transaction_id)];
    let claimed = engine
        .claim_next(&candidates, &BTreeSet::new(), at(as_of))
        .unwrap()
        .expect("work is eligible and unclaimed");

    let invocation =
        OperationInvocation::new(transaction_id, 1, OperationPayload::new(payload).unwrap())
            .unwrap();
    let echo = OperationName::parse(ECHO_OPERATION_NAME).unwrap();
    let output = coordinator
        .poll(&worker(), &echo, &invocation, at(as_of))
        .unwrap()
        .unwrap();

    let completion = engine
        .complete_attempt(
            claimed,
            1,
            AttemptOutcome::Succeeded,
            at(as_of),
            RetryPolicy::new(3, 60).unwrap(),
        )
        .unwrap();
    (output, completion)
}

#[test]
fn successful_execution_dispatches_completes_and_releases_the_claim() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());
    let coordinator = coordinator();
    coordinator.register(worker(), at(1_000)).unwrap();

    let (output, completion) = run_one_echo_cycle(
        &engine,
        &coordinator,
        transaction_id,
        b"post journal",
        1_000,
    );

    assert_eq!(output.as_bytes(), b"post journal");
    assert_eq!(completion, Completion::Succeeded { transaction_id });

    // The claim was released: the same candidate is immediately claimable
    // again, proving `complete_attempt` did not leave stale ownership behind.
    let reclaimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_001))
        .unwrap()
        .expect("a released claim must be immediately reclaimable");
    engine.cancel(reclaimed).unwrap();

    let stored = engine
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
}

#[test]
fn a_completed_cycle_and_its_data_survive_a_clean_restart_and_can_run_again() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let transaction_id;
    {
        let manager = ConnectionManager::new(&path);
        let engine = Engine::initialize(manager, "processor-1").unwrap();
        transaction_id = seed_journal(engine.repository());
        let coordinator = coordinator();
        coordinator.register(worker(), at(1_000)).unwrap();
        let (_output, completion) =
            run_one_echo_cycle(&engine, &coordinator, transaction_id, b"first cycle", 1_000);
        assert_eq!(completion, Completion::Succeeded { transaction_id });
    } // `engine` and its `ConnectionManager` are dropped here: a clean exit.

    // A brand new connection manager against the same file models a fresh
    // process starting up again.
    let manager = ConnectionManager::new(&path);
    let restarted = Engine::initialize(manager, "processor-2").unwrap();
    assert_eq!(
        restarted.migration_report().previous_version,
        restarted.migration_report().current_version,
        "restart migration must be idempotent"
    );

    let stored = restarted
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
    assert_eq!(stored.postings().len(), 2);

    // The pre-restart release was durable, not an in-memory illusion: the
    // work is immediately claimable, and a full second cycle still succeeds.
    let coordinator = coordinator();
    coordinator.register(worker(), at(2_000)).unwrap();
    let (output, completion) = run_one_echo_cycle(
        &restarted,
        &coordinator,
        transaction_id,
        b"second cycle after restart",
        2_000,
    );
    assert_eq!(output.as_bytes(), b"second cycle after restart");
    assert_eq!(completion, Completion::Succeeded { transaction_id });
}

#[test]
fn an_in_flight_claim_survives_restart_until_its_lease_actually_expires() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let transaction_id;
    {
        let manager = ConnectionManager::new(&path);
        let engine = Engine::initialize(manager, "crashed-worker").unwrap();
        transaction_id = seed_journal(engine.repository());
        let claimed = engine
            .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
            .unwrap()
            .expect("work is eligible and unclaimed");
        // Simulate a crash: the claim is never completed or cancelled, and
        // both the claim and its connection manager are dropped uncleanly.
        drop(claimed);
    }

    let manager = ConnectionManager::new(&path);
    let restarted = Engine::initialize(manager, "recovering-worker").unwrap();
    let candidates = [schedule(transaction_id)];

    assert!(
        restarted
            .claim_next(
                &candidates,
                &BTreeSet::new(),
                at(1_000 + DEFAULT_CLAIM_LEASE_SECONDS - 1)
            )
            .unwrap()
            .is_none(),
        "an unexpired claim must not be stolen just because the process restarted"
    );
    let recovered = restarted
        .claim_next(
            &candidates,
            &BTreeSet::new(),
            at(1_000 + DEFAULT_CLAIM_LEASE_SECONDS),
        )
        .unwrap()
        .expect("the claim becomes recoverable at its exact expiry boundary");
    restarted.cancel(recovered).unwrap();
}

#[test]
fn dispatching_an_unregistered_operation_is_a_typed_failure_and_leaves_the_claim_intact() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());
    let coordinator = coordinator();
    coordinator.register(worker(), at(1_000)).unwrap();

    let claimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .unwrap();
    let unknown = OperationName::parse("runtime.unregistered").unwrap();
    let invocation = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(Vec::new()).unwrap(),
    )
    .unwrap();
    let error = coordinator
        .poll(&worker(), &unknown, &invocation, at(1_000))
        .unwrap_err();
    assert_eq!(
        error,
        PollError::Catalog(CatalogError::UnknownOperation { name: unknown })
    );

    // The claim is still ours: a dispatch failure never touched engine state.
    assert_eq!(
        engine.cancel(claimed).unwrap(),
        Completion::Cancelled { transaction_id }
    );
}

#[test]
fn a_permanent_operation_failure_still_completes_and_releases_the_claim() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());
    let coordinator = coordinator();
    coordinator.register(worker(), at(1_000)).unwrap();

    let claimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .unwrap();
    let require_utf8 = OperationName::parse(REQUIRE_UTF8_OPERATION_NAME).unwrap();
    let invalid_utf8 = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(vec![0xff, 0xfe]).unwrap(),
    )
    .unwrap();
    let outcome = coordinator
        .poll(&worker(), &require_utf8, &invalid_utf8, at(1_000))
        .unwrap();
    assert!(
        outcome.is_err(),
        "invalid UTF-8 must be a permanent failure"
    );

    let completion = engine
        .complete_attempt(
            claimed,
            1,
            AttemptOutcome::PermanentFailure,
            at(1_000),
            RetryPolicy::new(3, 60).unwrap(),
        )
        .unwrap();
    assert_eq!(completion, Completion::PermanentlyFailed { transaction_id });

    let reclaimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_001))
        .unwrap()
        .expect("a permanently failed attempt still releases its claim");
    engine.cancel(reclaimed).unwrap();

    // A permanent failure never mutates the journal transaction it protected.
    let stored = engine
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
    assert_eq!(stored.postings().len(), 2);
}

#[test]
fn a_retryable_failure_reschedules_and_a_later_attempt_succeeds() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());
    let coordinator = flaky_coordinator(1);
    coordinator.register(worker(), at(1_000)).unwrap();
    let flaky = OperationName::parse("test.flaky").unwrap();
    let policy = RetryPolicy::new(3, 60).unwrap();

    // Attempt 1: claim, dispatch, and observe a real retryable failure.
    let claimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .expect("work is eligible and unclaimed");
    let first_invocation = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(b"payload".to_vec()).unwrap(),
    )
    .unwrap();
    let first_outcome = coordinator
        .poll(&worker(), &flaky, &first_invocation, at(1_000))
        .unwrap();
    assert!(
        matches!(first_outcome, Err(OperationFailure::Retryable(_))),
        "the flaky operation must fail retryably on attempt 1"
    );

    let completion = engine
        .complete_attempt(
            claimed,
            1,
            AttemptOutcome::RetryableFailure,
            at(1_000),
            policy,
        )
        .unwrap();
    assert!(
        matches!(completion, Completion::RetryScheduled { .. }),
        "expected a rescheduled retry, got {completion:?}"
    );
    let (rescheduled, next_attempt) = match completion {
        Completion::RetryScheduled {
            schedule,
            next_attempt,
        } => (schedule, next_attempt),
        _ => unreachable!("the prior assertion already confirmed a rescheduled retry"),
    };
    assert_eq!(next_attempt, 2);
    assert_eq!(rescheduled.available_at(), at(1_060));

    // Boundary: the retry is not claimable one second before its exact
    // rescheduled availability, and is claimable at that exact boundary.
    assert!(
        engine
            .claim_next(
                std::slice::from_ref(&rescheduled),
                &BTreeSet::new(),
                at(1_059)
            )
            .unwrap()
            .is_none(),
        "a retry must not be claimable before its rescheduled availability"
    );
    let reclaimed = engine
        .claim_next(&[rescheduled], &BTreeSet::new(), at(1_060))
        .unwrap()
        .expect("the retry becomes claimable at its exact rescheduled availability");

    // Attempt 2: the same operation now succeeds.
    let second_invocation = OperationInvocation::new(
        transaction_id,
        2,
        OperationPayload::new(b"payload".to_vec()).unwrap(),
    )
    .unwrap();
    let output = coordinator
        .poll(&worker(), &flaky, &second_invocation, at(1_060))
        .unwrap()
        .unwrap();
    assert_eq!(output.as_bytes(), b"payload");
    let completion = engine
        .complete_attempt(reclaimed, 2, AttemptOutcome::Succeeded, at(1_060), policy)
        .unwrap();
    assert_eq!(completion, Completion::Succeeded { transaction_id });

    // The retry-then-success cycle never touched the underlying transaction.
    let stored = engine
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
}

#[test]
fn repeated_retryable_failures_exhaust_the_configured_attempt_limit_and_release_the_claim() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());
    let coordinator = flaky_coordinator(u16::MAX);
    coordinator.register(worker(), at(1_000)).unwrap();
    let flaky = OperationName::parse("test.flaky").unwrap();
    let policy = RetryPolicy::new(2, 10).unwrap();

    let mut candidate = schedule(transaction_id);
    let mut as_of: u64 = 1_000;
    for attempt in 1..=2u16 {
        let claimed = engine
            .claim_next(&[candidate.clone()], &BTreeSet::new(), at(as_of))
            .unwrap()
            .expect("work must be eligible on every attempt in this loop");
        let invocation = OperationInvocation::new(
            transaction_id,
            attempt,
            OperationPayload::new(Vec::new()).unwrap(),
        )
        .unwrap();
        let outcome = coordinator
            .poll(&worker(), &flaky, &invocation, at(as_of))
            .unwrap();
        assert!(
            outcome.is_err(),
            "the operation must keep failing retryably"
        );

        let completion = engine
            .complete_attempt(
                claimed,
                attempt,
                AttemptOutcome::RetryableFailure,
                at(as_of),
                policy,
            )
            .unwrap();
        assert!(
            matches!(
                completion,
                Completion::RetryScheduled { .. } | Completion::RetriesExhausted { .. }
            ),
            "unexpected completion at attempt {attempt}: {completion:?}"
        );
        match completion {
            Completion::RetryScheduled {
                schedule: next_schedule,
                next_attempt,
            } => {
                assert_eq!(attempt, 1, "only the first attempt should reschedule");
                assert_eq!(next_attempt, 2);
                as_of = next_schedule.available_at().unix_seconds();
                candidate = next_schedule;
            }
            Completion::RetriesExhausted {
                transaction_id: exhausted_id,
                attempts,
            } => {
                assert_eq!(attempt, 2, "only the final attempt should exhaust retries");
                assert_eq!(exhausted_id, transaction_id);
                assert_eq!(attempts, 2);
            }
            _ => unreachable!("the prior assertion already confirmed a valid retry completion"),
        }
    }

    // Exhaustion still released the claim: the work remains inspectable and
    // cancellable rather than left durably owned forever.
    let reclaimed = engine
        .claim_next(&[candidate], &BTreeSet::new(), at(as_of))
        .unwrap()
        .expect("exhausted work still releases its durable claim");
    assert_eq!(
        engine.cancel(reclaimed).unwrap(),
        Completion::Cancelled { transaction_id }
    );
}

#[test]
fn restart_against_unavailable_storage_is_a_sanitized_typed_failure() {
    let directory = TempDir::new().unwrap();
    let secret = "customer-secret-ledger.sqlite3";
    let path = DatabasePath::new(directory.path().join(secret).join("ledger.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);

    let error = Engine::initialize(manager, "processor-1").unwrap_err();
    assert_eq!(error, EngineError::Storage(StorageError::ConnectionFailed));
    let rendered = error.to_string();
    assert!(!rendered.contains(secret));
    assert!(!rendered.contains("SQL"));
    assert!(!rendered.contains(directory.path().to_str().unwrap()));
}

#[test]
fn cooperative_cancellation_stops_dispatch_and_the_claim_is_then_released() {
    let directory = TempDir::new().unwrap();
    let manager = ConnectionManager::new(&database_path(&directory));
    let engine = Engine::initialize(manager, "processor-1").unwrap();
    let transaction_id = seed_journal(engine.repository());

    let calls = Arc::new(AtomicUsize::new(0));
    let name = OperationName::parse("test.counting").unwrap();
    let catalog = OperationCatalog::new(vec![Arc::new(CountingOperation {
        name: name.clone(),
        calls: Arc::clone(&calls),
    })])
    .unwrap();
    let coordinator = RuntimeCoordinator::new(catalog, PollConcurrency::new(4).unwrap());
    coordinator.register(worker(), at(1_000)).unwrap();

    let claimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .expect("work is eligible and unclaimed");

    let invocation = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(b"payload".to_vec()).unwrap(),
    )
    .unwrap();
    // An operator or a graceful-shutdown signal cancels this invocation's
    // execution control before the worker actually dispatches it.
    invocation.control().cancel();

    let error = coordinator
        .poll(&worker(), &name, &invocation, at(1_000))
        .unwrap_err();
    assert_eq!(error, PollError::Lifecycle(LifecycleError::Cancelled));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "a cooperatively cancelled poll must never execute the operation"
    );
    assert_eq!(
        coordinator.active_polls(),
        0,
        "a cancelled poll must not hold a concurrency permit"
    );

    // Cooperative cancellation only stopped runtime dispatch; the durable
    // engine claim is untouched, so the caller must still terminate it
    // explicitly through the engine.
    assert_eq!(
        engine.cancel(claimed).unwrap(),
        Completion::Cancelled { transaction_id }
    );

    let reclaimed = engine
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_001))
        .unwrap()
        .expect("a cancelled claim must be immediately reclaimable");
    engine.cancel(reclaimed).unwrap();

    let stored = engine
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
    assert_eq!(stored.postings().len(), 2);
}

#[test]
fn concurrent_processors_claim_and_process_distinct_journals_exactly_once() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let manager = ConnectionManager::new(&path);
    let bootstrap = Engine::initialize(manager.clone(), "bootstrap").unwrap();
    let transaction_ids = seed_journals(bootstrap.repository(), 6);
    drop(bootstrap);

    let candidates: Vec<ScheduledJournal> = transaction_ids.iter().copied().map(schedule).collect();
    // `Completion::Succeeded` releases a journal's durable claim the moment
    // `complete_attempt` runs, and a released claim is immediately reclaimable
    // (proven by `successful_execution_dispatches_completes_and_releases_the_claim`).
    // A processor must therefore stop offering a journal as a candidate to
    // every processor -- including itself -- no later than the instant it
    // wins that journal's claim, not merely after it finishes processing;
    // otherwise a released-but-already-succeeded claim could be reclaimed and
    // processed twice. `done` is locked across the claim decision itself
    // (read the current exclusion set, attempt the real atomic repository
    // claim, and record the winning outcome) so no other processor's
    // `claim_next` call can ever observe a stale exclusion set for a journal
    // that has already been won. Dispatch and completion still run outside
    // this lock, so processors execute their claimed work fully in parallel.
    let done: Arc<Mutex<BTreeSet<JournalTransactionId>>> = Arc::new(Mutex::new(BTreeSet::new()));
    let processed: Arc<Mutex<Vec<JournalTransactionId>>> = Arc::new(Mutex::new(Vec::new()));

    let handles: Vec<_> = (0..4)
        .map(|index| {
            let manager = manager.clone();
            let candidates = candidates.clone();
            let done = Arc::clone(&done);
            let processed = Arc::clone(&processed);
            std::thread::spawn(move || {
                let engine = Engine::initialize(manager, format!("processor-{index}")).unwrap();
                let coordinator = coordinator();
                let worker_id = WorkerId::parse(format!("worker-{index}")).unwrap();
                coordinator.register(worker_id.clone(), at(1_000)).unwrap();
                let echo = OperationName::parse(ECHO_OPERATION_NAME).unwrap();
                loop {
                    let claimed = {
                        let mut done = done.lock().unwrap();
                        if done.len() == candidates.len() {
                            break;
                        }
                        let snapshot = done.clone();
                        let Some(claimed) = engine
                            .claim_next(&candidates, &snapshot, at(1_000))
                            .unwrap()
                        else {
                            continue;
                        };
                        done.insert(claimed.schedule().transaction_id());
                        claimed
                    };
                    let transaction_id = claimed.schedule().transaction_id();
                    let invocation = OperationInvocation::new(
                        transaction_id,
                        1,
                        OperationPayload::new(Vec::new()).unwrap(),
                    )
                    .unwrap();
                    coordinator
                        .poll(&worker_id, &echo, &invocation, at(1_000))
                        .unwrap()
                        .unwrap();
                    let completion = engine
                        .complete_attempt(
                            claimed,
                            1,
                            AttemptOutcome::Succeeded,
                            at(1_000),
                            RetryPolicy::new(3, 60).unwrap(),
                        )
                        .unwrap();
                    assert_eq!(completion, Completion::Succeeded { transaction_id });
                    processed.lock().unwrap().push(transaction_id);
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap();
    }

    let mut processed = Arc::try_unwrap(processed)
        .expect("all threads have joined; no other clone remains")
        .into_inner()
        .unwrap();
    processed.sort();
    let mut expected = transaction_ids.clone();
    expected.sort();
    assert_eq!(
        processed, expected,
        "every seeded journal must be processed exactly once across all concurrent processors"
    );

    // Every journal is now recorded complete: nothing remains claimable.
    let verifier = Engine::initialize(manager, "verifier").unwrap();
    assert!(
        verifier
            .claim_next(&candidates, &done.lock().unwrap(), at(2_000))
            .unwrap()
            .is_none()
    );
}

#[test]
fn recovered_claim_after_a_crash_completes_a_full_dispatch_cycle() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let manager = ConnectionManager::new(&path);
    let crashed = Engine::initialize_with_lease(
        manager.clone(),
        "crashed-worker",
        ClaimLease::new(1).unwrap(),
    )
    .unwrap();
    let transaction_id = seed_journal(crashed.repository());
    let claimed = crashed
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .expect("work is eligible and unclaimed");
    // Simulate a crash: the claim is abandoned without completion or
    // cancellation, and the crashed engine and its connection are dropped.
    drop(claimed);
    drop(crashed);

    let recovering = Engine::initialize(manager, "recovering-worker").unwrap();
    let recovered = recovering
        .claim_next(
            &[schedule(transaction_id)],
            &BTreeSet::new(),
            at(1_000 + DEFAULT_CLAIM_LEASE_SECONDS),
        )
        .unwrap()
        .expect("the abandoned claim becomes recoverable at its exact expiry boundary");

    let coordinator = coordinator();
    let recovery_time = 1_000 + DEFAULT_CLAIM_LEASE_SECONDS;
    coordinator.register(worker(), at(recovery_time)).unwrap();
    let echo = OperationName::parse(ECHO_OPERATION_NAME).unwrap();
    let invocation = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(b"recovered".to_vec()).unwrap(),
    )
    .unwrap();
    let output = coordinator
        .poll(&worker(), &echo, &invocation, at(recovery_time))
        .unwrap()
        .unwrap();
    assert_eq!(output.as_bytes(), b"recovered");

    let completion = recovering
        .complete_attempt(
            recovered,
            1,
            AttemptOutcome::Succeeded,
            at(recovery_time),
            RetryPolicy::new(3, 60).unwrap(),
        )
        .unwrap();
    assert_eq!(completion, Completion::Succeeded { transaction_id });

    let reclaimed = recovering
        .claim_next(
            &[schedule(transaction_id)],
            &BTreeSet::new(),
            at(recovery_time + 1),
        )
        .unwrap()
        .expect("a recovered-and-completed claim must be immediately reclaimable");
    recovering.cancel(reclaimed).unwrap();

    let stored = recovering
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
    assert_eq!(stored.postings().len(), 2);
}

#[test]
fn a_late_completion_from_a_presumed_crashed_worker_is_rejected_after_recovery() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let manager = ConnectionManager::new(&path);
    let crashed = Engine::initialize_with_lease(
        manager.clone(),
        "crashed-worker",
        ClaimLease::new(1).unwrap(),
    )
    .unwrap();
    let transaction_id = seed_journal(crashed.repository());
    let stale_claim = crashed
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .expect("work is eligible and unclaimed");

    // A second processor recovers the abandoned claim and fully processes it
    // -- the original owner was only presumed dead; it eventually resumes and
    // tries to complete its own stale attempt after the fact.
    let recovering = Engine::initialize(manager, "recovering-worker").unwrap();
    let recovered = recovering
        .claim_next(
            &[schedule(transaction_id)],
            &BTreeSet::new(),
            at(1_000 + DEFAULT_CLAIM_LEASE_SECONDS),
        )
        .unwrap()
        .expect("the abandoned claim becomes recoverable at its exact expiry boundary");
    let coordinator = coordinator();
    let recovery_time = 1_000 + DEFAULT_CLAIM_LEASE_SECONDS;
    coordinator.register(worker(), at(recovery_time)).unwrap();
    let echo = OperationName::parse(ECHO_OPERATION_NAME).unwrap();
    let invocation = OperationInvocation::new(
        transaction_id,
        1,
        OperationPayload::new(b"authoritative".to_vec()).unwrap(),
    )
    .unwrap();
    coordinator
        .poll(&worker(), &echo, &invocation, at(recovery_time))
        .unwrap()
        .unwrap();
    let completion = recovering
        .complete_attempt(
            recovered,
            1,
            AttemptOutcome::Succeeded,
            at(recovery_time),
            RetryPolicy::new(3, 60).unwrap(),
        )
        .unwrap();
    assert_eq!(completion, Completion::Succeeded { transaction_id });

    // The presumed-crashed worker finally wakes up and tries to complete its
    // own stale attempt. It must be rejected, not silently accepted as a
    // second, duplicate completion of already-finished work.
    let error = crashed
        .complete_attempt(
            stale_claim,
            1,
            AttemptOutcome::Succeeded,
            at(recovery_time + 1),
            RetryPolicy::new(3, 60).unwrap(),
        )
        .unwrap_err();
    assert_eq!(
        error,
        EngineError::Repository(persistence::RepositoryError::ClaimNotOwned)
    );

    let stored = crashed
        .repository()
        .journal_transaction(transaction_id)
        .unwrap();
    assert_eq!(stored.status(), JournalTransactionStatus::Posted);
    assert_eq!(stored.postings().len(), 2);
}

#[test]
fn concurrent_recovery_races_dispatch_the_operation_exactly_once() {
    let directory = TempDir::new().unwrap();
    let path = database_path(&directory);
    let manager = ConnectionManager::new(&path);
    let abandoned = Engine::initialize_with_lease(
        manager.clone(),
        "crashed-worker",
        ClaimLease::new(1).unwrap(),
    )
    .unwrap();
    let transaction_id = seed_journal(abandoned.repository());
    let claim = abandoned
        .claim_next(&[schedule(transaction_id)], &BTreeSet::new(), at(1_000))
        .unwrap()
        .expect("work is eligible and unclaimed");
    // Simulate a crash: the claim is abandoned without completion.
    drop(claim);
    drop(abandoned);

    let calls = Arc::new(AtomicUsize::new(0));
    let name = OperationName::parse("test.counting").unwrap();
    let candidates = vec![schedule(transaction_id)];
    let recovery_time = 1_000 + DEFAULT_CLAIM_LEASE_SECONDS;
    let recoverer_count = 8;
    let claim_start = Arc::new(Barrier::new(recoverer_count));
    let claims_finished = Arc::new(Barrier::new(recoverer_count));

    let handles: Vec<_> = (0..recoverer_count)
        .map(|index| {
            let manager = manager.clone();
            let calls = Arc::clone(&calls);
            let name = name.clone();
            let candidates = candidates.clone();
            let claim_start = Arc::clone(&claim_start);
            let claims_finished = Arc::clone(&claims_finished);
            std::thread::spawn(move || {
                let engine = Engine::initialize(manager, format!("recoverer-{index}")).unwrap();

                // Start every contender together, then keep the winning claim
                // held until every contender has completed its one recovery
                // attempt. Otherwise the winner can complete and release the
                // claim before a late thread calls claim_next, allowing that
                // late thread to legitimately reclaim the same journal.
                claim_start.wait();
                let claimed = engine
                    .claim_next(&candidates, &BTreeSet::new(), at(recovery_time))
                    .unwrap();
                claims_finished.wait();
                let claimed = claimed?;
                let catalog = OperationCatalog::new(vec![Arc::new(CountingOperation {
                    name: name.clone(),
                    calls,
                })])
                .unwrap();
                let coordinator =
                    RuntimeCoordinator::new(catalog, PollConcurrency::new(1).unwrap());
                let worker_id = WorkerId::parse(format!("worker-{index}")).unwrap();
                coordinator
                    .register(worker_id.clone(), at(recovery_time))
                    .unwrap();
                let invocation = OperationInvocation::new(
                    transaction_id,
                    1,
                    OperationPayload::new(Vec::new()).unwrap(),
                )
                .unwrap();
                coordinator
                    .poll(&worker_id, &name, &invocation, at(recovery_time))
                    .unwrap()
                    .unwrap();
                let completion = engine
                    .complete_attempt(
                        claimed,
                        1,
                        AttemptOutcome::Succeeded,
                        at(recovery_time),
                        RetryPolicy::new(3, 60).unwrap(),
                    )
                    .unwrap();
                Some(completion)
            })
        })
        .collect();

    let completions: Vec<Completion> = handles
        .into_iter()
        .filter_map(|handle| handle.join().unwrap())
        .collect();
    assert_eq!(
        completions.len(),
        1,
        "exactly one recoverer must win the abandoned claim"
    );
    assert_eq!(completions[0], Completion::Succeeded { transaction_id });
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the operation must never be dispatched more than once across racing recoverers"
    );

    let verifier = Engine::initialize(manager, "verifier").unwrap();
    let reclaimed = verifier
        .claim_next(&candidates, &BTreeSet::new(), at(recovery_time + 1_000))
        .unwrap()
        .expect("the winning claim must have been released after completion");
    verifier.cancel(reclaimed).unwrap();
}
