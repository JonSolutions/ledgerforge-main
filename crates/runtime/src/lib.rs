//! Runtime-facing operation contracts and deterministic registration catalog.
//!
//! It defines the bounded values that cross the runtime boundary, an immutable
//! catalog, deterministic built-in operations, and a clock-free worker
//! coordinator with bounded polling, cooperative cancellation, explicit
//! deadlines, and deterministic graceful shutdown. The runtime never reads a
//! clock; callers advance all lifecycle decisions with validated timestamps.
//!
//! Every public item is re-exported here, so callers depend on this facade
//! rather than on the module each item is defined in.

mod built_in;
mod catalog;
mod contract;
mod coordinator;
mod error;
mod execution;
mod validation;
mod worker;

pub use built_in::{
    ECHO_OPERATION_NAME, EchoOperation, NOOP_OPERATION_NAME, NoopOperation,
    REQUIRE_UTF8_OPERATION_NAME, RequireUtf8Operation, built_in_catalog,
};
pub use catalog::{MAX_REGISTERED_OPERATIONS, OperationCatalog};
pub use contract::{
    FailureMessage, MAX_OPERATION_FAILURE_MESSAGE_BYTES, MAX_OPERATION_NAME_BYTES,
    MAX_OPERATION_PAYLOAD_BYTES, Operation, OperationFailure, OperationInvocation, OperationName,
    OperationPayload, OperationResult,
};
pub use coordinator::{
    MAX_CONCURRENT_POLLS, PollConcurrency, RuntimeCoordinator, RuntimeLifecycle, ShutdownOutcome,
};
pub use engine::MAX_ATTEMPTS as MAX_OPERATION_ATTEMPTS;
pub use error::{
    BuiltInError, CatalogError, ContractError, CoordinatorError, LifecycleError, PollError,
    RegistrationError,
};
pub use execution::ExecutionControl;
pub use validation::MAX_RUNTIME_TIMEOUT_SECONDS;
pub use worker::{MAX_REGISTERED_WORKERS, MAX_WORKER_ID_BYTES, WorkerId, WorkerSnapshot};
