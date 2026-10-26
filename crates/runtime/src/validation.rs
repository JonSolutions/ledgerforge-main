//! Shared syntactic and interval validation used across runtime contracts.

use domain::Timestamp;

use crate::LifecycleError;

/// Inclusive maximum execution or graceful-shutdown interval.
pub const MAX_RUNTIME_TIMEOUT_SECONDS: u64 = 86_400;

/// Accepts lowercase ASCII dotted identifiers: every dot-separated segment
/// starts with a letter and continues with letters, digits, `_`, or `-`.
pub(crate) fn is_valid_operation_name(value: &str) -> bool {
    value.split('.').all(|segment| {
        let mut bytes = segment.bytes();
        bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            })
    })
}

/// Accepts ASCII letters, digits, dot, underscore, and hyphen.
pub(crate) fn is_valid_worker_id(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Requires a deadline strictly after its start and within
/// [`MAX_RUNTIME_TIMEOUT_SECONDS`].
pub(crate) fn validate_interval(
    started_at: Timestamp,
    deadline: Timestamp,
) -> Result<(), LifecycleError> {
    let started = started_at.unix_seconds();
    let ends = deadline.unix_seconds();
    if ends <= started {
        return Err(LifecycleError::InvalidDeadline {
            started_at,
            deadline,
        });
    }
    let seconds = ends - started;
    if seconds > MAX_RUNTIME_TIMEOUT_SECONDS {
        return Err(LifecycleError::TimeoutTooLong {
            actual_seconds: seconds,
            max_seconds: MAX_RUNTIME_TIMEOUT_SECONDS,
        });
    }
    Ok(())
}
