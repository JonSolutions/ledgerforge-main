//! Typed runtime failures, kept together so every boundary maps onto the same
//! stable, sanitized categories.

use domain::Timestamp;
use thiserror::Error;

use crate::{OperationName, WorkerId};

/// Typed contract validation failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ContractError {
    #[error("operation name must not be empty")]
    EmptyOperationName,
    #[error("operation name has {actual} bytes; the maximum is {max}")]
    OperationNameTooLong { actual: usize, max: usize },
    #[error("operation name must be a lowercase ASCII dotted identifier")]
    InvalidOperationName,
    #[error("operation payload has {actual} bytes; the maximum is {max}")]
    PayloadTooLarge { actual: usize, max: usize },
    #[error("operation attempt must be between 1 and {max}, got {actual}")]
    InvalidAttempt { actual: u16, max: u16 },
    #[error("operation failure message must not be empty")]
    EmptyFailureMessage,
    #[error("operation failure message has {actual} bytes; the maximum is {max}")]
    FailureMessageTooLong { actual: usize, max: usize },
}

/// Typed catalog construction and lookup failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum CatalogError {
    #[error("operation catalog has {actual} entries; the maximum is {max}")]
    TooManyOperations { actual: usize, max: usize },
    #[error("operation is registered more than once: {name}")]
    DuplicateOperation { name: OperationName },
    #[error("operation is not registered: {name}")]
    UnknownOperation { name: OperationName },
}

/// Typed construction failure for the complete built-in catalog.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum BuiltInError {
    #[error("built-in operation contract is invalid: {0}")]
    Contract(#[from] ContractError),
    #[error("built-in operation catalog is invalid: {0}")]
    Catalog(#[from] CatalogError),
}

/// Typed worker identity, registration, and heartbeat failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RegistrationError {
    #[error("worker id must not be empty")]
    EmptyWorkerId,
    #[error("worker id has {actual} bytes; the maximum is {max}")]
    WorkerIdTooLong { actual: usize, max: usize },
    #[error("worker id must contain only ASCII letters, digits, dot, underscore, or hyphen")]
    InvalidWorkerId,
    #[error("worker is already registered: {worker_id}")]
    DuplicateWorker { worker_id: WorkerId },
    #[error("worker registry is full; the maximum is {max}")]
    TooManyWorkers { max: usize },
    #[error("worker is not registered: {worker_id}")]
    UnknownWorker { worker_id: WorkerId },
    #[error("worker has active polls and cannot be unregistered: {worker_id}")]
    WorkerBusy { worker_id: WorkerId },
    #[error(
        "worker heartbeat moved backwards for {worker_id}: previous {previous:?}, got {actual:?}"
    )]
    HeartbeatRegressed {
        worker_id: WorkerId,
        previous: Timestamp,
        actual: Timestamp,
    },
}

/// Typed coordinator limit failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum CoordinatorError {
    #[error("poll concurrency must be between 1 and {max}, got {actual}")]
    InvalidConcurrency { actual: usize, max: usize },
    #[error("runtime is at its concurrent poll limit of {max}")]
    AtCapacity { max: usize },
}

/// Typed timeout, cancellation, and shutdown failures.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum LifecycleError {
    #[error("deadline must be later than its start time")]
    InvalidDeadline {
        started_at: Timestamp,
        deadline: Timestamp,
    },
    #[error("runtime timeout is {actual_seconds} seconds; the maximum is {max_seconds}")]
    TimeoutTooLong {
        actual_seconds: u64,
        max_seconds: u64,
    },
    #[error("operation was cancelled")]
    Cancelled,
    #[error("operation reached its deadline {deadline:?}")]
    TimedOut { deadline: Timestamp },
    #[error("runtime is shutting down and does not accept new polls")]
    ShuttingDown,
    #[error("shutdown has already started")]
    ShutdownAlreadyStarted,
    #[error("shutdown has not started")]
    ShutdownNotStarted,
}

/// Typed failures that prevent a poll from dispatching an operation.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum PollError {
    #[error(transparent)]
    Registration(#[from] RegistrationError),
    #[error(transparent)]
    Coordinator(#[from] CoordinatorError),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Lifecycle(#[from] LifecycleError),
}
