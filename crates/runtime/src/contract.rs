//! Bounded values that cross the runtime boundary and the operation contract.

use std::fmt;

use domain::{JournalTransactionId, Timestamp};

use crate::validation::is_valid_operation_name;
use crate::{ContractError, ExecutionControl, LifecycleError, MAX_OPERATION_ATTEMPTS};

/// Inclusive maximum UTF-8 byte length of a registered operation name.
pub const MAX_OPERATION_NAME_BYTES: usize = 64;
/// Inclusive maximum input or output payload size (one mebibyte).
pub const MAX_OPERATION_PAYLOAD_BYTES: usize = 1_048_576;
/// Inclusive maximum safe failure-message size.
pub const MAX_OPERATION_FAILURE_MESSAGE_BYTES: usize = 512;

/// Validated stable name used to register and select an operation.
///
/// Names use lowercase ASCII dotted identifiers. The first character and the
/// first character after each dot must be a letter; remaining segment
/// characters may also be digits, `_`, or `-`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct OperationName(String);

impl OperationName {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, ContractError> {
        let value = value.as_ref();
        if value.is_empty() {
            return Err(ContractError::EmptyOperationName);
        }
        if value.len() > MAX_OPERATION_NAME_BYTES {
            return Err(ContractError::OperationNameTooLong {
                actual: value.len(),
                max: MAX_OPERATION_NAME_BYTES,
            });
        }
        if !is_valid_operation_name(value) {
            return Err(ContractError::InvalidOperationName);
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for OperationName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Opaque bounded bytes supplied to or returned from an operation.
#[derive(Clone, Eq, PartialEq)]
pub struct OperationPayload(Vec<u8>);

impl OperationPayload {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Result<Self, ContractError> {
        let bytes = bytes.into();
        if bytes.len() > MAX_OPERATION_PAYLOAD_BYTES {
            return Err(ContractError::PayloadTooLarge {
                actual: bytes.len(),
                max: MAX_OPERATION_PAYLOAD_BYTES,
            });
        }
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl fmt::Debug for OperationPayload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OperationPayload")
            .field("length", &self.0.len())
            .field("contents", &"[REDACTED]")
            .finish()
    }
}

/// Immutable input for exactly one operation attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationInvocation {
    transaction_id: JournalTransactionId,
    attempt: u16,
    payload: OperationPayload,
    control: ExecutionControl,
}

impl OperationInvocation {
    pub fn new(
        transaction_id: JournalTransactionId,
        attempt: u16,
        payload: OperationPayload,
    ) -> Result<Self, ContractError> {
        if attempt == 0 || attempt > MAX_OPERATION_ATTEMPTS {
            return Err(ContractError::InvalidAttempt {
                actual: attempt,
                max: MAX_OPERATION_ATTEMPTS,
            });
        }
        Ok(Self {
            transaction_id,
            attempt,
            payload,
            control: ExecutionControl::uncancelled(),
        })
    }

    /// Attaches a deadline that must be after `started_at` and no more than one
    /// day later. The returned cancellation handle can be shared with callers.
    pub fn with_deadline(
        mut self,
        started_at: Timestamp,
        deadline: Timestamp,
    ) -> Result<Self, LifecycleError> {
        self.control = ExecutionControl::with_deadline(started_at, deadline)?;
        Ok(self)
    }

    #[must_use]
    pub const fn transaction_id(&self) -> JournalTransactionId {
        self.transaction_id
    }

    #[must_use]
    pub const fn attempt(&self) -> u16 {
        self.attempt
    }

    #[must_use]
    pub const fn payload(&self) -> &OperationPayload {
        &self.payload
    }

    #[must_use]
    pub const fn control(&self) -> &ExecutionControl {
        &self.control
    }
}

/// A validated safe explanation of an operation failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FailureMessage(String);

impl FailureMessage {
    pub fn new(value: impl AsRef<str>) -> Result<Self, ContractError> {
        let value = value.as_ref();
        if value.trim().is_empty() {
            return Err(ContractError::EmptyFailureMessage);
        }
        if value.len() > MAX_OPERATION_FAILURE_MESSAGE_BYTES {
            return Err(ContractError::FailureMessageTooLong {
                actual: value.len(),
                max: MAX_OPERATION_FAILURE_MESSAGE_BYTES,
            });
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Failure classification used by engine retry policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OperationFailure {
    Retryable(FailureMessage),
    Permanent(FailureMessage),
}

/// Result of one operation execution.
pub type OperationResult = Result<OperationPayload, OperationFailure>;

/// A named operation callable by the runtime.
///
/// Implementations must return sanitized failures: database diagnostics,
/// secrets, paths, SQL, panics, and backtraces are not valid messages.
pub trait Operation: fmt::Debug + Send + Sync {
    fn name(&self) -> &OperationName;
    fn execute(&self, invocation: &OperationInvocation) -> OperationResult;
}
