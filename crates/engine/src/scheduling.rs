//! Validated per-journal scheduling metadata.
//!
//! A [`ScheduledJournal`] carries everything selection needs about one
//! persisted journal transaction -- its [`Priority`], the time it becomes
//! available, and the journals it waits on -- and can only exist once that
//! metadata is bounded, self-consistent, and free of repeated dependencies.

use std::collections::BTreeSet;

use domain::{JournalTransactionId, Timestamp};

use crate::error::SchedulingError;

/// Inclusive number of dependencies allowed for one scheduled journal.
pub const MAX_DEPENDENCIES_PER_JOURNAL: usize = 64;
/// Lowest accepted scheduling priority.
pub const MIN_PRIORITY: i16 = -100;
/// Highest accepted scheduling priority.
pub const MAX_PRIORITY: i16 = 100;

/// A validated scheduling priority. Higher values run first.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Priority(i16);

impl Priority {
    /// Constructs a priority in the inclusive [`MIN_PRIORITY`] to
    /// [`MAX_PRIORITY`] range.
    pub fn new(value: i16) -> Result<Self, SchedulingError> {
        if !(MIN_PRIORITY..=MAX_PRIORITY).contains(&value) {
            return Err(SchedulingError::InvalidPriority {
                actual: value,
                min: MIN_PRIORITY,
                max: MAX_PRIORITY,
            });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn get(self) -> i16 {
        self.0
    }
}

/// Immutable scheduling metadata for one persisted journal transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledJournal {
    pub(crate) transaction_id: JournalTransactionId,
    pub(crate) priority: Priority,
    pub(crate) available_at: Timestamp,
    pub(crate) dependencies: Vec<JournalTransactionId>,
}

impl ScheduledJournal {
    /// Validates per-journal scheduling metadata.
    pub fn new(
        transaction_id: JournalTransactionId,
        priority: Priority,
        available_at: Timestamp,
        dependencies: Vec<JournalTransactionId>,
    ) -> Result<Self, SchedulingError> {
        if dependencies.len() > MAX_DEPENDENCIES_PER_JOURNAL {
            return Err(SchedulingError::TooManyDependencies {
                actual: dependencies.len(),
                max: MAX_DEPENDENCIES_PER_JOURNAL,
            });
        }
        let mut seen = BTreeSet::new();
        for dependency in &dependencies {
            if *dependency == transaction_id {
                return Err(SchedulingError::SelfDependency { transaction_id });
            }
            if !seen.insert(*dependency) {
                return Err(SchedulingError::DuplicateDependency {
                    transaction_id,
                    dependency_id: *dependency,
                });
            }
        }
        Ok(Self {
            transaction_id,
            priority,
            available_at,
            dependencies,
        })
    }

    #[must_use]
    pub const fn transaction_id(&self) -> JournalTransactionId {
        self.transaction_id
    }

    #[must_use]
    pub const fn priority(&self) -> Priority {
        self.priority
    }

    #[must_use]
    pub const fn available_at(&self) -> Timestamp {
        self.available_at
    }

    #[must_use]
    pub fn dependencies(&self) -> &[JournalTransactionId] {
        &self.dependencies
    }
}
