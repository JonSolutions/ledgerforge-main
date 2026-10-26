//! Worker registration, bounded polling, and deterministic graceful shutdown.

use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use domain::Timestamp;

use crate::validation::validate_interval;
use crate::worker::WorkerState;
use crate::{
    CoordinatorError, ExecutionControl, LifecycleError, MAX_REGISTERED_WORKERS, OperationCatalog,
    OperationInvocation, OperationName, OperationResult, PollError, RegistrationError, WorkerId,
    WorkerSnapshot,
};

/// Inclusive maximum number of operation polls executing concurrently.
pub const MAX_CONCURRENT_POLLS: usize = 1_024;

/// Validated non-zero concurrent poll limit for one coordinator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PollConcurrency(usize);

impl PollConcurrency {
    pub fn new(value: usize) -> Result<Self, CoordinatorError> {
        if value == 0 || value > MAX_CONCURRENT_POLLS {
            return Err(CoordinatorError::InvalidConcurrency {
                actual: value,
                max: MAX_CONCURRENT_POLLS,
            });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug)]
struct CoordinatorState {
    workers: BTreeMap<WorkerId, WorkerState>,
    active_polls: usize,
    active_controls: Vec<ExecutionControl>,
    lifecycle: RuntimeLifecycle,
}

impl Default for CoordinatorState {
    fn default() -> Self {
        Self {
            workers: BTreeMap::new(),
            active_polls: 0,
            active_controls: Vec::new(),
            lifecycle: RuntimeLifecycle::Running,
        }
    }
}

/// Observable coordinator lifecycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeLifecycle {
    Running,
    Draining { deadline: Timestamp },
    Stopped,
}

/// Result of deterministically advancing graceful shutdown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShutdownOutcome {
    Draining { active_polls: usize },
    Complete,
    TimedOut { cancelled_polls: usize },
}

/// Thread-safe coordinator for registration, polling, and heartbeats.
///
/// It never reads a clock: registration, polling, and heartbeat timestamps are
/// supplied by the caller. A poll either reserves one slot atomically or
/// returns [`CoordinatorError::AtCapacity`] without invoking an operation.
#[derive(Clone)]
pub struct RuntimeCoordinator {
    catalog: OperationCatalog,
    concurrency: PollConcurrency,
    state: Arc<Mutex<CoordinatorState>>,
}

impl RuntimeCoordinator {
    pub fn new(catalog: OperationCatalog, concurrency: PollConcurrency) -> Self {
        Self {
            catalog,
            concurrency,
            state: Arc::new(Mutex::new(CoordinatorState::default())),
        }
    }

    pub fn register(
        &self,
        worker_id: WorkerId,
        registered_at: Timestamp,
    ) -> Result<(), RegistrationError> {
        let mut state = self.lock_state();
        if state.workers.contains_key(&worker_id) {
            return Err(RegistrationError::DuplicateWorker { worker_id });
        }
        if state.workers.len() == MAX_REGISTERED_WORKERS {
            return Err(RegistrationError::TooManyWorkers {
                max: MAX_REGISTERED_WORKERS,
            });
        }
        state.workers.insert(
            worker_id,
            WorkerState {
                last_heartbeat: registered_at,
                active_polls: 0,
            },
        );
        Ok(())
    }

    pub fn unregister(&self, worker_id: &WorkerId) -> Result<(), RegistrationError> {
        let mut state = self.lock_state();
        let worker =
            state
                .workers
                .get(worker_id)
                .ok_or_else(|| RegistrationError::UnknownWorker {
                    worker_id: worker_id.clone(),
                })?;
        if worker.active_polls != 0 {
            return Err(RegistrationError::WorkerBusy {
                worker_id: worker_id.clone(),
            });
        }
        state.workers.remove(worker_id);
        Ok(())
    }

    pub fn heartbeat(
        &self,
        worker_id: &WorkerId,
        observed_at: Timestamp,
    ) -> Result<(), RegistrationError> {
        let mut state = self.lock_state();
        let worker =
            state
                .workers
                .get_mut(worker_id)
                .ok_or_else(|| RegistrationError::UnknownWorker {
                    worker_id: worker_id.clone(),
                })?;
        if observed_at < worker.last_heartbeat {
            return Err(RegistrationError::HeartbeatRegressed {
                worker_id: worker_id.clone(),
                previous: worker.last_heartbeat,
                actual: observed_at,
            });
        }
        worker.last_heartbeat = observed_at;
        Ok(())
    }

    pub fn poll(
        &self,
        worker_id: &WorkerId,
        operation_name: &OperationName,
        invocation: &OperationInvocation,
        observed_at: Timestamp,
    ) -> Result<OperationResult, PollError> {
        invocation.control().checkpoint(observed_at)?;
        self.reserve_poll(worker_id, invocation.control(), observed_at)?;
        let _permit = PollPermit {
            coordinator: self,
            worker_id,
            control: invocation.control(),
        };
        self.catalog
            .dispatch(operation_name, invocation)
            .map_err(PollError::Catalog)
    }

    #[must_use]
    pub fn snapshots(&self) -> Vec<WorkerSnapshot> {
        self.lock_state()
            .workers
            .iter()
            .map(|(worker_id, state)| {
                WorkerSnapshot::new(worker_id.clone(), state.last_heartbeat, state.active_polls)
            })
            .collect()
    }

    #[must_use]
    pub fn active_polls(&self) -> usize {
        self.lock_state().active_polls
    }

    #[must_use]
    pub fn lifecycle(&self) -> RuntimeLifecycle {
        self.lock_state().lifecycle
    }

    pub fn begin_shutdown(
        &self,
        started_at: Timestamp,
        deadline: Timestamp,
    ) -> Result<ShutdownOutcome, LifecycleError> {
        validate_interval(started_at, deadline)?;
        let mut state = self.lock_state();
        if state.lifecycle != RuntimeLifecycle::Running {
            return Err(LifecycleError::ShutdownAlreadyStarted);
        }
        if state.active_polls == 0 {
            state.lifecycle = RuntimeLifecycle::Stopped;
            return Ok(ShutdownOutcome::Complete);
        }
        state.lifecycle = RuntimeLifecycle::Draining { deadline };
        Ok(ShutdownOutcome::Draining {
            active_polls: state.active_polls,
        })
    }

    pub fn advance_shutdown(
        &self,
        observed_at: Timestamp,
    ) -> Result<ShutdownOutcome, LifecycleError> {
        let mut state = self.lock_state();
        match state.lifecycle {
            RuntimeLifecycle::Running => Err(LifecycleError::ShutdownNotStarted),
            RuntimeLifecycle::Stopped => Ok(ShutdownOutcome::Complete),
            RuntimeLifecycle::Draining { .. } if state.active_polls == 0 => {
                state.lifecycle = RuntimeLifecycle::Stopped;
                Ok(ShutdownOutcome::Complete)
            }
            RuntimeLifecycle::Draining { deadline } if observed_at >= deadline => {
                let cancelled_polls = state.active_polls;
                for control in &state.active_controls {
                    control.cancel();
                }
                state.lifecycle = RuntimeLifecycle::Stopped;
                Ok(ShutdownOutcome::TimedOut { cancelled_polls })
            }
            RuntimeLifecycle::Draining { .. } => Ok(ShutdownOutcome::Draining {
                active_polls: state.active_polls,
            }),
        }
    }

    fn reserve_poll(
        &self,
        worker_id: &WorkerId,
        control: &ExecutionControl,
        observed_at: Timestamp,
    ) -> Result<(), PollError> {
        let mut state = self.lock_state();
        if state.lifecycle != RuntimeLifecycle::Running {
            return Err(LifecycleError::ShuttingDown.into());
        }
        let worker =
            state
                .workers
                .get(worker_id)
                .ok_or_else(|| RegistrationError::UnknownWorker {
                    worker_id: worker_id.clone(),
                })?;
        if observed_at < worker.last_heartbeat {
            return Err(RegistrationError::HeartbeatRegressed {
                worker_id: worker_id.clone(),
                previous: worker.last_heartbeat,
                actual: observed_at,
            }
            .into());
        }
        if state.active_polls == self.concurrency.get() {
            return Err(CoordinatorError::AtCapacity {
                max: self.concurrency.get(),
            }
            .into());
        }
        state.active_polls += 1;
        state.active_controls.push(control.clone());
        let worker =
            state
                .workers
                .get_mut(worker_id)
                .ok_or_else(|| RegistrationError::UnknownWorker {
                    worker_id: worker_id.clone(),
                })?;
        worker.active_polls += 1;
        worker.last_heartbeat = observed_at;
        Ok(())
    }

    fn release_poll(&self, worker_id: &WorkerId, control: &ExecutionControl) {
        let mut state = self.lock_state();
        state.active_polls -= 1;
        state
            .active_controls
            .retain(|active| !active.shares_handle(control));
        if let Some(worker) = state.workers.get_mut(worker_id) {
            worker.active_polls -= 1;
        }
        if state.active_polls == 0 && matches!(state.lifecycle, RuntimeLifecycle::Draining { .. }) {
            state.lifecycle = RuntimeLifecycle::Stopped;
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, CoordinatorState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl fmt::Debug for RuntimeCoordinator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RuntimeCoordinator")
            .field("catalog", &self.catalog)
            .field("concurrency", &self.concurrency)
            .field("workers", &self.snapshots())
            .finish()
    }
}

struct PollPermit<'a> {
    coordinator: &'a RuntimeCoordinator,
    worker_id: &'a WorkerId,
    control: &'a ExecutionControl,
}

impl Drop for PollPermit<'_> {
    fn drop(&mut self) {
        self.coordinator.release_poll(self.worker_id, self.control);
    }
}
