//! Deterministic built-in operations and their complete catalog.

use std::sync::Arc;

use crate::{
    BuiltInError, ContractError, FailureMessage, Operation, OperationCatalog, OperationFailure,
    OperationInvocation, OperationName, OperationPayload, OperationResult,
};

/// Stable name of the built-in operation that returns an empty payload.
pub const NOOP_OPERATION_NAME: &str = "runtime.noop";
/// Stable name of the built-in operation that returns its opaque input.
pub const ECHO_OPERATION_NAME: &str = "runtime.echo";
/// Stable name of the built-in operation that accepts only UTF-8 input.
pub const REQUIRE_UTF8_OPERATION_NAME: &str = "runtime.require_utf8";

const INVALID_UTF8_MESSAGE: &str = "operation payload must be valid UTF-8";

/// Deterministic built-in that ignores its input and returns an empty payload.
#[derive(Debug)]
pub struct NoopOperation {
    name: OperationName,
    output: OperationPayload,
}

impl NoopOperation {
    pub fn new() -> Result<Self, ContractError> {
        Ok(Self {
            name: OperationName::parse(NOOP_OPERATION_NAME)?,
            output: OperationPayload::new(Vec::new())?,
        })
    }
}

impl Operation for NoopOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, _invocation: &OperationInvocation) -> OperationResult {
        Ok(self.output.clone())
    }
}

/// Deterministic built-in that returns an exact copy of its opaque input.
#[derive(Debug)]
pub struct EchoOperation {
    name: OperationName,
}

impl EchoOperation {
    pub fn new() -> Result<Self, ContractError> {
        Ok(Self {
            name: OperationName::parse(ECHO_OPERATION_NAME)?,
        })
    }
}

impl Operation for EchoOperation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> OperationResult {
        Ok(invocation.payload().clone())
    }
}

/// Deterministic built-in that validates opaque input as UTF-8.
///
/// Valid bytes are returned unchanged. Invalid bytes produce a bounded,
/// payload-independent permanent failure and are never rendered.
#[derive(Debug)]
pub struct RequireUtf8Operation {
    name: OperationName,
    invalid_message: FailureMessage,
}

impl RequireUtf8Operation {
    pub fn new() -> Result<Self, ContractError> {
        Ok(Self {
            name: OperationName::parse(REQUIRE_UTF8_OPERATION_NAME)?,
            invalid_message: FailureMessage::new(INVALID_UTF8_MESSAGE)?,
        })
    }
}

impl Operation for RequireUtf8Operation {
    fn name(&self) -> &OperationName {
        &self.name
    }

    fn execute(&self, invocation: &OperationInvocation) -> OperationResult {
        if std::str::from_utf8(invocation.payload().as_bytes()).is_err() {
            return Err(OperationFailure::Permanent(self.invalid_message.clone()));
        }
        Ok(invocation.payload().clone())
    }
}

/// Constructs the complete built-in catalog atomically.
///
/// This function returns typed errors instead of assuming that the built-in
/// names and messages remain valid as their constants evolve.
pub fn built_in_catalog() -> Result<OperationCatalog, BuiltInError> {
    let operations: Vec<Arc<dyn Operation>> = vec![
        Arc::new(NoopOperation::new()?),
        Arc::new(EchoOperation::new()?),
        Arc::new(RequireUtf8Operation::new()?),
    ];
    Ok(OperationCatalog::new(operations)?)
}
