//! Whole-graph validation of a bounded candidate selection.
//!
//! Selection validates its complete input before it claims anything: the
//! candidate set is bounded and free of duplicates, every dependency resolves
//! to another candidate or an already-completed journal, and the resulting
//! graph is acyclic. Validating first keeps an invalid graph side-effect-free.

use std::collections::{BTreeMap, BTreeSet};

use domain::JournalTransactionId;

use crate::error::SchedulingError;
use crate::scheduling::ScheduledJournal;

/// Inclusive number of candidates accepted by one selection evaluation.
pub const MAX_SELECTION_CANDIDATES: usize = 1_000;

pub(crate) fn validate_candidate_graph(
    candidates: &[ScheduledJournal],
    completed: &BTreeSet<JournalTransactionId>,
) -> Result<(), SchedulingError> {
    if candidates.len() > MAX_SELECTION_CANDIDATES {
        return Err(SchedulingError::TooManyCandidates {
            actual: candidates.len(),
            max: MAX_SELECTION_CANDIDATES,
        });
    }
    let mut by_id = BTreeMap::new();
    for candidate in candidates {
        if by_id.insert(candidate.transaction_id, candidate).is_some() {
            return Err(SchedulingError::DuplicateCandidate {
                transaction_id: candidate.transaction_id,
            });
        }
    }
    for candidate in candidates {
        for dependency in &candidate.dependencies {
            if !completed.contains(dependency) && !by_id.contains_key(dependency) {
                return Err(SchedulingError::MissingDependency {
                    transaction_id: candidate.transaction_id,
                    dependency_id: *dependency,
                });
            }
        }
    }

    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for id in by_id.keys().copied() {
        visit_candidate(id, &by_id, completed, &mut visiting, &mut visited)?;
    }
    Ok(())
}

fn visit_candidate(
    id: JournalTransactionId,
    by_id: &BTreeMap<JournalTransactionId, &ScheduledJournal>,
    completed: &BTreeSet<JournalTransactionId>,
    visiting: &mut BTreeSet<JournalTransactionId>,
    visited: &mut BTreeSet<JournalTransactionId>,
) -> Result<(), SchedulingError> {
    if visited.contains(&id) || completed.contains(&id) {
        return Ok(());
    }
    if !visiting.insert(id) {
        return Err(SchedulingError::DependencyCycle);
    }
    if let Some(candidate) = by_id.get(&id) {
        for dependency in &candidate.dependencies {
            if by_id.contains_key(dependency) {
                visit_candidate(*dependency, by_id, completed, visiting, visited)?;
            }
        }
    }
    visiting.remove(&id);
    visited.insert(id);
    Ok(())
}
