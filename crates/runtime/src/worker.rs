//! Worker identity and observable per-worker state.

use std::fmt;

use domain::Timestamp;

use crate::RegistrationError;
use crate::validation::is_valid_worker_id;

/// Inclusive maximum UTF-8 byte length of a worker identity.
pub const MAX_WORKER_ID_BYTES: usize = 64;
/// Inclusive maximum number of workers registered with one coordinator.
pub const MAX_REGISTERED_WORKERS: usize = 128;

/// Validated stable identity of one registered runtime worker.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WorkerId(String);

impl WorkerId {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, RegistrationError> {
        let value = value.as_ref();
        if value.is_empty() {
            return Err(RegistrationError::EmptyWorkerId);
        }
        if value.len() > MAX_WORKER_ID_BYTES {
            return Err(RegistrationError::WorkerIdTooLong {
                actual: value.len(),
                max: MAX_WORKER_ID_BYTES,
            });
        }
        if !is_valid_worker_id(value) {
            return Err(RegistrationError::InvalidWorkerId);
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkerId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Observable state of a registered worker, returned in stable identity order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkerSnapshot {
    worker_id: WorkerId,
    last_heartbeat: Timestamp,
    active_polls: usize,
}

impl WorkerSnapshot {
    pub(crate) const fn new(
        worker_id: WorkerId,
        last_heartbeat: Timestamp,
        active_polls: usize,
    ) -> Self {
        Self {
            worker_id,
            last_heartbeat,
            active_polls,
        }
    }

    #[must_use]
    pub fn worker_id(&self) -> &WorkerId {
        &self.worker_id
    }

    #[must_use]
    pub const fn last_heartbeat(&self) -> Timestamp {
        self.last_heartbeat
    }

    #[must_use]
    pub const fn active_polls(&self) -> usize {
        self.active_polls
    }
}

/// Coordinator-owned mutable state for one registered worker.
#[derive(Debug)]
pub(crate) struct WorkerState {
    pub(crate) last_heartbeat: Timestamp,
    pub(crate) active_polls: usize,
}
