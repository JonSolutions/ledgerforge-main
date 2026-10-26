#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use domain::{JournalTransactionId, Timestamp};
use runtime::{
    CatalogError, ContractError, CoordinatorError, ECHO_OPERATION_NAME, EchoOperation,
    FailureMessage, LifecycleError, MAX_CONCURRENT_POLLS, MAX_OPERATION_ATTEMPTS,
    MAX_OPERATION_FAILURE_MESSAGE_BYTES, MAX_OPERATION_NAME_BYTES, MAX_OPERATION_PAYLOAD_BYTES,
    MAX_REGISTERED_OPERATIONS, MAX_REGISTERED_WORKERS, MAX_RUNTIME_TIMEOUT_SECONDS,
    MAX_WORKER_ID_BYTES, NOOP_OPERATION_NAME, NoopOperation, Operation, OperationCatalog,
    OperationFailure, OperationInvocation, OperationName, OperationPayload, OperationResult,
    PollConcurrency, PollError, REQUIRE_UTF8_OPERATION_NAME, RegistrationError,
    RequireUtf8Operation, RuntimeCoordinator, RuntimeLifecycle, ShutdownOutcome, WorkerId,
    built_in_catalog,
};

#[derive(Debug)]
struct TestOperation {
    name: OperationName,
    failure: Option<OperationFailure>,
}

impl TestOperation {
    fn named(name: &str) -> Self {
        Self {
            name: OperationName::parse(name).unwrap(),
            failure: None,
        }
    }
}

impl Operation for TestOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> OperationResult {
        match &self.failure {
            Some(failure) => Err(failure.clone()),
            None => Ok(invocation.payload().clone()),
        }
    }
}

fn invocation(
    attempt: u16,
    payload: OperationPayload,
) -> Result<OperationInvocation, ContractError> {
    OperationInvocation::new(
        JournalTransactionId::parse("00000000-0000-0000-0000-000000000001").unwrap(),
        attempt,
        payload,
    )
}

fn timestamp(seconds: u64) -> Timestamp {
    Timestamp::from_unix_seconds(seconds).unwrap()
}

#[test]
fn contracts_preserve_valid_invocation_and_payload_values() {
    let payload = OperationPayload::new(b"balanced-journal".to_vec()).unwrap();
    let invocation = invocation(3, payload.clone()).unwrap();
    assert_eq!(invocation.attempt(), 3);
    assert_eq!(invocation.payload(), &payload);
    assert_eq!(payload.as_bytes(), b"balanced-journal");
    assert_eq!(
        OperationName::parse("ledger.post_v2").unwrap().as_str(),
        "ledger.post_v2"
    );
}

#[test]
fn payload_and_invocation_debug_output_redacts_contents() {
    let secret = "customer-secret-account-token";
    let payload = OperationPayload::new(secret.as_bytes().to_vec()).unwrap();
    let invocation = invocation(1, payload.clone()).unwrap();
    for rendered in [format!("{payload:?}"), format!("{invocation:?}")] {
        assert!(!rendered.contains(secret));
        assert!(rendered.contains("[REDACTED]"));
    }
}

#[test]
fn contracts_accept_exact_inclusive_boundaries() {
    let name = format!("a{}", "z".repeat(MAX_OPERATION_NAME_BYTES - 1));
    assert_eq!(OperationName::parse(&name).unwrap().as_str(), name);
    assert_eq!(
        OperationPayload::new(vec![0; MAX_OPERATION_PAYLOAD_BYTES])
            .unwrap()
            .as_bytes()
            .len(),
        MAX_OPERATION_PAYLOAD_BYTES
    );
    let message = "x".repeat(MAX_OPERATION_FAILURE_MESSAGE_BYTES);
    assert_eq!(FailureMessage::new(&message).unwrap().as_str(), message);
    assert_eq!(
        invocation(
            MAX_OPERATION_ATTEMPTS,
            OperationPayload::new(Vec::new()).unwrap()
        )
        .unwrap()
        .attempt(),
        MAX_OPERATION_ATTEMPTS
    );
}

#[test]
fn invalid_names_payload_attempts_and_messages_have_typed_errors() {
    assert_eq!(
        OperationName::parse(""),
        Err(ContractError::EmptyOperationName)
    );
    assert_eq!(
        OperationName::parse("Ledger.Post"),
        Err(ContractError::InvalidOperationName)
    );
    assert_eq!(
        OperationName::parse("ledger..post"),
        Err(ContractError::InvalidOperationName)
    );
    assert_eq!(
        OperationName::parse("ledger.2post"),
        Err(ContractError::InvalidOperationName)
    );
    assert_eq!(
        OperationName::parse(format!("a{}", "z".repeat(MAX_OPERATION_NAME_BYTES))),
        Err(ContractError::OperationNameTooLong {
            actual: MAX_OPERATION_NAME_BYTES + 1,
            max: MAX_OPERATION_NAME_BYTES,
        })
    );
    assert_eq!(
        OperationPayload::new(vec![0; MAX_OPERATION_PAYLOAD_BYTES + 1]),
        Err(ContractError::PayloadTooLarge {
            actual: MAX_OPERATION_PAYLOAD_BYTES + 1,
            max: MAX_OPERATION_PAYLOAD_BYTES,
        })
    );
    assert_eq!(
        invocation(0, OperationPayload::new(vec![]).unwrap()),
        Err(ContractError::InvalidAttempt {
            actual: 0,
            max: MAX_OPERATION_ATTEMPTS,
        })
    );
    assert_eq!(
        invocation(
            MAX_OPERATION_ATTEMPTS + 1,
            OperationPayload::new(vec![]).unwrap()
        ),
        Err(ContractError::InvalidAttempt {
            actual: MAX_OPERATION_ATTEMPTS + 1,
            max: MAX_OPERATION_ATTEMPTS,
        })
    );
    assert_eq!(
        FailureMessage::new("  "),
        Err(ContractError::EmptyFailureMessage)
    );
    assert_eq!(
        FailureMessage::new("x".repeat(MAX_OPERATION_FAILURE_MESSAGE_BYTES + 1)),
        Err(ContractError::FailureMessageTooLong {
            actual: MAX_OPERATION_FAILURE_MESSAGE_BYTES + 1,
            max: MAX_OPERATION_FAILURE_MESSAGE_BYTES,
        })
    );
}

#[test]
fn catalog_is_immutable_and_names_are_stably_sorted() {
    let catalog = OperationCatalog::new(vec![
        Arc::new(TestOperation::named("reports.trial_balance")),
        Arc::new(TestOperation::named("journal.post")),
    ])
    .unwrap();
    let names: Vec<_> = catalog.names().map(OperationName::as_str).collect();
    assert_eq!(names, ["journal.post", "reports.trial_balance"]);
    assert_eq!(catalog.len(), 2);
    assert!(!catalog.is_empty());
}

#[test]
fn empty_and_exact_capacity_catalogs_are_valid() {
    assert!(OperationCatalog::new(vec![]).unwrap().is_empty());
    let operations: Vec<Arc<dyn Operation>> = (0..MAX_REGISTERED_OPERATIONS)
        .map(|index| {
            Arc::new(TestOperation::named(&format!("operation.n{index}"))) as Arc<dyn Operation>
        })
        .collect();
    assert_eq!(
        OperationCatalog::new(operations).unwrap().len(),
        MAX_REGISTERED_OPERATIONS
    );
}

#[test]
fn duplicate_and_over_capacity_catalogs_fail_atomically() {
    let duplicate: Vec<Arc<dyn Operation>> = vec![
        Arc::new(TestOperation::named("journal.post")),
        Arc::new(TestOperation::named("journal.post")),
    ];
    assert_eq!(
        OperationCatalog::new(duplicate).unwrap_err(),
        CatalogError::DuplicateOperation {
            name: OperationName::parse("journal.post").unwrap(),
        }
    );

    let excessive: Vec<Arc<dyn Operation>> = (0..=MAX_REGISTERED_OPERATIONS)
        .map(|index| {
            Arc::new(TestOperation::named(&format!("operation.n{index}"))) as Arc<dyn Operation>
        })
        .collect();
    assert_eq!(
        OperationCatalog::new(excessive).unwrap_err(),
        CatalogError::TooManyOperations {
            actual: MAX_REGISTERED_OPERATIONS + 1,
            max: MAX_REGISTERED_OPERATIONS,
        }
    );
}

#[test]
fn dispatch_returns_success_failure_and_unknown_operation_deterministically() {
    let retryable = OperationFailure::Retryable(
        FailureMessage::new("storage temporarily unavailable").unwrap(),
    );
    let catalog = OperationCatalog::new(vec![
        Arc::new(TestOperation::named("journal.echo")),
        Arc::new(TestOperation {
            name: OperationName::parse("journal.retry").unwrap(),
            failure: Some(retryable.clone()),
        }),
    ])
    .unwrap();
    let invocation = invocation(1, OperationPayload::new(b"input".to_vec()).unwrap()).unwrap();
    assert_eq!(
        catalog.dispatch(&OperationName::parse("journal.echo").unwrap(), &invocation),
        Ok(Ok(OperationPayload::new(b"input".to_vec()).unwrap()))
    );
    assert_eq!(
        catalog.dispatch(&OperationName::parse("journal.retry").unwrap(), &invocation),
        Ok(Err(retryable))
    );
    let missing = OperationName::parse("journal.missing").unwrap();
    assert_eq!(
        catalog.dispatch(&missing, &invocation),
        Err(CatalogError::UnknownOperation { name: missing })
    );
}

#[test]
fn built_in_catalog_has_only_stable_names_in_lexical_order() {
    let catalog = built_in_catalog().unwrap();
    let names: Vec<_> = catalog.names().map(OperationName::as_str).collect();
    assert_eq!(
        names,
        [
            ECHO_OPERATION_NAME,
            NOOP_OPERATION_NAME,
            REQUIRE_UTF8_OPERATION_NAME,
        ]
    );
}

#[test]
fn noop_and_echo_handle_empty_normal_and_maximum_payloads() {
    let noop = NoopOperation::new().unwrap();
    let echo = EchoOperation::new().unwrap();
    for bytes in [
        Vec::new(),
        b"journal-data".to_vec(),
        vec![7; MAX_OPERATION_PAYLOAD_BYTES],
    ] {
        let payload = OperationPayload::new(bytes).unwrap();
        let invocation = invocation(MAX_OPERATION_ATTEMPTS, payload.clone()).unwrap();
        assert_eq!(
            noop.execute(&invocation),
            Ok(OperationPayload::new(Vec::new()).unwrap())
        );
        assert_eq!(echo.execute(&invocation), Ok(payload));
    }
}

#[test]
fn require_utf8_preserves_valid_boundaries_and_classifies_invalid_input() {
    let operation = RequireUtf8Operation::new().unwrap();
    for bytes in [
        Vec::new(),
        "£".as_bytes().to_vec(),
        vec![b'x'; MAX_OPERATION_PAYLOAD_BYTES],
    ] {
        let payload = OperationPayload::new(bytes).unwrap();
        let invocation = invocation(1, payload.clone()).unwrap();
        assert_eq!(operation.execute(&invocation), Ok(payload));
    }

    let invalid = invocation(1, OperationPayload::new(vec![0xff, 0xfe]).unwrap()).unwrap();
    assert_eq!(
        operation.execute(&invalid),
        Err(OperationFailure::Permanent(
            FailureMessage::new("operation payload must be valid UTF-8").unwrap()
        ))
    );
}

#[test]
fn built_in_failures_and_debug_output_do_not_expose_payloads() {
    let secret = "database:///customer-secret";
    let invalid_bytes = [secret.as_bytes(), &[0xff]].concat();
    let invocation = invocation(1, OperationPayload::new(invalid_bytes).unwrap()).unwrap();
    let operation = RequireUtf8Operation::new().unwrap();
    let failure = operation.execute(&invocation).unwrap_err();
    for rendered in [
        format!("{operation:?}"),
        format!("{invocation:?}"),
        format!("{failure:?}"),
    ] {
        assert!(!rendered.contains(secret));
        assert!(!rendered.contains("0xff"));
    }
}

#[test]
fn registration_heartbeats_polling_and_unregistration_are_observable() {
    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(2).unwrap(),
    );
    let worker = WorkerId::parse("worker.nairobi-1").unwrap();
    coordinator.register(worker.clone(), timestamp(10)).unwrap();
    coordinator.heartbeat(&worker, timestamp(11)).unwrap();
    let invocation = invocation(1, OperationPayload::new(b"entry".to_vec()).unwrap()).unwrap();
    assert_eq!(
        coordinator.poll(
            &worker,
            &OperationName::parse(ECHO_OPERATION_NAME).unwrap(),
            &invocation,
            timestamp(12),
        ),
        Ok(Ok(OperationPayload::new(b"entry".to_vec()).unwrap()))
    );
    assert_eq!(coordinator.active_polls(), 0);
    let snapshots = coordinator.snapshots();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].worker_id(), &worker);
    assert_eq!(snapshots[0].last_heartbeat(), timestamp(12));
    assert_eq!(snapshots[0].active_polls(), 0);
    coordinator.unregister(&worker).unwrap();
    assert!(coordinator.snapshots().is_empty());
}

#[test]
fn worker_and_concurrency_boundaries_are_inclusive() {
    assert_eq!(
        WorkerId::parse("w".repeat(MAX_WORKER_ID_BYTES))
            .unwrap()
            .as_str()
            .len(),
        MAX_WORKER_ID_BYTES
    );
    assert_eq!(PollConcurrency::new(1).unwrap().get(), 1);
    assert_eq!(
        PollConcurrency::new(MAX_CONCURRENT_POLLS).unwrap().get(),
        MAX_CONCURRENT_POLLS
    );

    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(1).unwrap(),
    );
    for index in 0..MAX_REGISTERED_WORKERS {
        coordinator
            .register(
                WorkerId::parse(format!("worker-{index}")).unwrap(),
                timestamp(0),
            )
            .unwrap();
    }
    assert_eq!(coordinator.snapshots().len(), MAX_REGISTERED_WORKERS);
    assert_eq!(
        coordinator.register(WorkerId::parse("worker-overflow").unwrap(), timestamp(0)),
        Err(RegistrationError::TooManyWorkers {
            max: MAX_REGISTERED_WORKERS
        })
    );
}

#[test]
fn invalid_registration_concurrency_and_heartbeats_are_typed() {
    assert_eq!(WorkerId::parse(""), Err(RegistrationError::EmptyWorkerId));
    assert_eq!(
        WorkerId::parse("worker secret"),
        Err(RegistrationError::InvalidWorkerId)
    );
    assert_eq!(
        WorkerId::parse("w".repeat(MAX_WORKER_ID_BYTES + 1)),
        Err(RegistrationError::WorkerIdTooLong {
            actual: MAX_WORKER_ID_BYTES + 1,
            max: MAX_WORKER_ID_BYTES
        })
    );
    assert_eq!(
        PollConcurrency::new(0),
        Err(CoordinatorError::InvalidConcurrency {
            actual: 0,
            max: MAX_CONCURRENT_POLLS
        })
    );
    assert_eq!(
        PollConcurrency::new(MAX_CONCURRENT_POLLS + 1),
        Err(CoordinatorError::InvalidConcurrency {
            actual: MAX_CONCURRENT_POLLS + 1,
            max: MAX_CONCURRENT_POLLS
        })
    );

    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(1).unwrap(),
    );
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), timestamp(5)).unwrap();
    assert_eq!(
        coordinator.register(worker.clone(), timestamp(5)),
        Err(RegistrationError::DuplicateWorker {
            worker_id: worker.clone()
        })
    );
    assert_eq!(
        coordinator.heartbeat(&worker, timestamp(4)),
        Err(RegistrationError::HeartbeatRegressed {
            worker_id: worker.clone(),
            previous: timestamp(5),
            actual: timestamp(4)
        })
    );
    let missing = WorkerId::parse("missing").unwrap();
    assert_eq!(
        coordinator.heartbeat(&missing, timestamp(5)),
        Err(RegistrationError::UnknownWorker { worker_id: missing })
    );
}

#[derive(Debug)]
struct BlockingOperation {
    name: OperationName,
    started: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl Operation for BlockingOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> OperationResult {
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        Ok(invocation.payload().clone())
    }
}

#[test]
fn concurrent_poll_limit_rejects_without_dispatch_and_releases_slot() {
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let operation_name = OperationName::parse("test.block").unwrap();
    let catalog = OperationCatalog::new(vec![Arc::new(BlockingOperation {
        name: operation_name.clone(),
        started: started_tx,
        release: Mutex::new(release_rx),
    })])
    .unwrap();
    let coordinator = RuntimeCoordinator::new(catalog, PollConcurrency::new(1).unwrap());
    let first = WorkerId::parse("worker-1").unwrap();
    let second = WorkerId::parse("worker-2").unwrap();
    coordinator.register(first.clone(), timestamp(0)).unwrap();
    coordinator.register(second.clone(), timestamp(0)).unwrap();

    let running = coordinator.clone();
    let running_name = operation_name.clone();
    let handle = thread::spawn(move || {
        let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
        running.poll(&first, &running_name, &invocation, timestamp(1))
    });
    started_rx.recv().unwrap();
    assert_eq!(coordinator.active_polls(), 1);
    assert_eq!(
        coordinator.unregister(&WorkerId::parse("worker-1").unwrap()),
        Err(RegistrationError::WorkerBusy {
            worker_id: WorkerId::parse("worker-1").unwrap()
        })
    );
    let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
    assert_eq!(
        coordinator.poll(&second, &operation_name, &invocation, timestamp(1)),
        Err(PollError::Coordinator(CoordinatorError::AtCapacity {
            max: 1
        }))
    );
    release_tx.send(()).unwrap();
    assert_eq!(
        handle.join().unwrap(),
        Ok(Ok(OperationPayload::new(Vec::new()).unwrap()))
    );
    assert_eq!(coordinator.active_polls(), 0);
}

#[test]
fn poll_failures_release_capacity_and_do_not_regress_heartbeat() {
    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(1).unwrap(),
    );
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), timestamp(8)).unwrap();
    let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
    let missing = OperationName::parse("runtime.missing").unwrap();
    assert_eq!(
        coordinator.poll(&worker, &missing, &invocation, timestamp(9)),
        Err(PollError::Catalog(CatalogError::UnknownOperation {
            name: missing
        }))
    );
    assert_eq!(coordinator.active_polls(), 0);
    assert_eq!(coordinator.snapshots()[0].last_heartbeat(), timestamp(9));
    assert_eq!(
        coordinator.poll(
            &worker,
            &OperationName::parse(NOOP_OPERATION_NAME).unwrap(),
            &invocation,
            timestamp(8)
        ),
        Err(PollError::Registration(
            RegistrationError::HeartbeatRegressed {
                worker_id: worker,
                previous: timestamp(9),
                actual: timestamp(8)
            }
        ))
    );
    assert_eq!(coordinator.active_polls(), 0);
}

#[test]
fn deadlines_accept_the_maximum_and_timeout_at_the_exact_boundary() {
    let started = timestamp(10);
    let deadline = timestamp(10 + MAX_RUNTIME_TIMEOUT_SECONDS);
    let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap())
        .unwrap()
        .with_deadline(started, deadline)
        .unwrap();
    assert_eq!(invocation.control().deadline(), Some(deadline));
    assert_eq!(invocation.control().checkpoint(timestamp(11)), Ok(()));
    assert_eq!(
        invocation.control().checkpoint(deadline),
        Err(LifecycleError::TimedOut { deadline })
    );

    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(1).unwrap(),
    );
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), started).unwrap();
    assert_eq!(
        coordinator.poll(
            &worker,
            &OperationName::parse(NOOP_OPERATION_NAME).unwrap(),
            &invocation,
            deadline
        ),
        Err(PollError::Lifecycle(LifecycleError::TimedOut { deadline }))
    );
    assert_eq!(coordinator.active_polls(), 0);
}

#[test]
fn invalid_deadlines_and_explicit_cancellation_are_typed_before_dispatch() {
    let base = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
    assert_eq!(
        base.clone().with_deadline(timestamp(5), timestamp(5)),
        Err(LifecycleError::InvalidDeadline {
            started_at: timestamp(5),
            deadline: timestamp(5)
        })
    );
    assert_eq!(
        base.clone()
            .with_deadline(timestamp(0), timestamp(MAX_RUNTIME_TIMEOUT_SECONDS + 1)),
        Err(LifecycleError::TimeoutTooLong {
            actual_seconds: MAX_RUNTIME_TIMEOUT_SECONDS + 1,
            max_seconds: MAX_RUNTIME_TIMEOUT_SECONDS
        })
    );
    base.control().cancel();
    assert_eq!(
        base.control().checkpoint(timestamp(0)),
        Err(LifecycleError::Cancelled)
    );
}

#[test]
fn idle_shutdown_completes_and_rejects_restart_or_new_polls() {
    let coordinator = RuntimeCoordinator::new(
        built_in_catalog().unwrap(),
        PollConcurrency::new(1).unwrap(),
    );
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), timestamp(0)).unwrap();
    assert_eq!(
        coordinator.advance_shutdown(timestamp(0)),
        Err(LifecycleError::ShutdownNotStarted)
    );
    assert_eq!(
        coordinator.begin_shutdown(timestamp(1), timestamp(2)),
        Ok(ShutdownOutcome::Complete)
    );
    assert_eq!(coordinator.lifecycle(), RuntimeLifecycle::Stopped);
    assert_eq!(
        coordinator.begin_shutdown(timestamp(2), timestamp(3)),
        Err(LifecycleError::ShutdownAlreadyStarted)
    );
    let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
    assert_eq!(
        coordinator.poll(
            &worker,
            &OperationName::parse(NOOP_OPERATION_NAME).unwrap(),
            &invocation,
            timestamp(2)
        ),
        Err(PollError::Lifecycle(LifecycleError::ShuttingDown))
    );
}

#[test]
fn graceful_shutdown_drains_or_cancels_active_work_at_exact_deadline() {
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let operation_name = OperationName::parse("test.shutdown").unwrap();
    let catalog = OperationCatalog::new(vec![Arc::new(BlockingOperation {
        name: operation_name.clone(),
        started: started_tx,
        release: Mutex::new(release_rx),
    })])
    .unwrap();
    let coordinator = RuntimeCoordinator::new(catalog, PollConcurrency::new(1).unwrap());
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), timestamp(0)).unwrap();
    let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
    let control = invocation.control().clone();
    let running = coordinator.clone();
    let running_name = operation_name.clone();
    let handle =
        thread::spawn(move || running.poll(&worker, &running_name, &invocation, timestamp(1)));
    started_rx.recv().unwrap();

    assert_eq!(
        coordinator.begin_shutdown(timestamp(2), timestamp(5)),
        Ok(ShutdownOutcome::Draining { active_polls: 1 })
    );
    assert_eq!(
        coordinator.advance_shutdown(timestamp(4)),
        Ok(ShutdownOutcome::Draining { active_polls: 1 })
    );
    assert!(!control.is_cancelled());
    assert_eq!(
        coordinator.advance_shutdown(timestamp(5)),
        Ok(ShutdownOutcome::TimedOut { cancelled_polls: 1 })
    );
    assert!(control.is_cancelled());
    assert_eq!(coordinator.lifecycle(), RuntimeLifecycle::Stopped);
    release_tx.send(()).unwrap();
    assert!(handle.join().unwrap().is_ok());
    assert_eq!(coordinator.active_polls(), 0);
}

#[test]
fn graceful_shutdown_stops_after_active_work_drains_before_deadline() {
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let operation_name = OperationName::parse("test.drain").unwrap();
    let catalog = OperationCatalog::new(vec![Arc::new(BlockingOperation {
        name: operation_name.clone(),
        started: started_tx,
        release: Mutex::new(release_rx),
    })])
    .unwrap();
    let coordinator = RuntimeCoordinator::new(catalog, PollConcurrency::new(1).unwrap());
    let worker = WorkerId::parse("worker-1").unwrap();
    coordinator.register(worker.clone(), timestamp(0)).unwrap();
    let running = coordinator.clone();
    let handle = thread::spawn(move || {
        let invocation = invocation(1, OperationPayload::new(Vec::new()).unwrap()).unwrap();
        running.poll(&worker, &operation_name, &invocation, timestamp(1))
    });
    started_rx.recv().unwrap();
    assert_eq!(
        coordinator.begin_shutdown(timestamp(2), timestamp(5)),
        Ok(ShutdownOutcome::Draining { active_polls: 1 })
    );
    release_tx.send(()).unwrap();
    assert!(handle.join().unwrap().is_ok());
    assert_eq!(coordinator.lifecycle(), RuntimeLifecycle::Stopped);
    assert_eq!(
        coordinator.advance_shutdown(timestamp(4)),
        Ok(ShutdownOutcome::Complete)
    );
}
