//! Cooperative cancellation and explicit deadlines for one invocation.

use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::Timestamp;

use crate::LifecycleError;
use crate::validation::validate_interval;

/// Cloneable cooperative cancellation and deadline state for one invocation.
#[derive(Clone)]
pub struct ExecutionControl {
    cancelled: Arc<AtomicBool>,
    deadline: Option<Timestamp>,
}

impl ExecutionControl {
    pub(crate) fn uncancelled() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: None,
        }
    }

    pub(crate) fn with_deadline(
        started_at: Timestamp,
        deadline: Timestamp,
    ) -> Result<Self, LifecycleError> {
        validate_interval(started_at, deadline)?;
        Ok(Self {
            deadline: Some(deadline),
            ..Self::uncancelled()
        })
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    #[must_use]
    pub const fn deadline(&self) -> Option<Timestamp> {
        self.deadline
    }

    /// Cooperatively checks cancellation first, then the exact deadline.
    pub fn checkpoint(&self, observed_at: Timestamp) -> Result<(), LifecycleError> {
        if self.is_cancelled() {
            return Err(LifecycleError::Cancelled);
        }
        if let Some(deadline) = self.deadline
            && observed_at >= deadline
        {
            return Err(LifecycleError::TimedOut { deadline });
        }
        Ok(())
    }

    /// Reports whether both handles cancel the same invocation, which clones
    /// share and equal deadlines do not imply.
    pub(crate) fn shares_handle(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }
}

impl fmt::Debug for ExecutionControl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecutionControl")
            .field("cancelled", &self.is_cancelled())
            .field("deadline", &self.deadline)
            .finish()
    }
}

impl PartialEq for ExecutionControl {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.is_cancelled() == other.is_cancelled()
    }
}

impl Eq for ExecutionControl {}
