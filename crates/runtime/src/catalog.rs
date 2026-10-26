//! Immutable, deterministically ordered registration and dispatch catalog.

use std::{collections::BTreeMap, fmt, sync::Arc};

use crate::{CatalogError, Operation, OperationInvocation, OperationName, OperationResult};

/// Inclusive maximum number of operations in one catalog.
pub const MAX_REGISTERED_OPERATIONS: usize = 128;

/// Immutable, deterministically ordered registered operation catalog.
#[derive(Clone)]
pub struct OperationCatalog {
    operations: BTreeMap<OperationName, Arc<dyn Operation>>,
}

impl OperationCatalog {
    /// Validates all registrations before returning a usable catalog.
    pub fn new(operations: Vec<Arc<dyn Operation>>) -> Result<Self, CatalogError> {
        if operations.len() > MAX_REGISTERED_OPERATIONS {
            return Err(CatalogError::TooManyOperations {
                actual: operations.len(),
                max: MAX_REGISTERED_OPERATIONS,
            });
        }
        let mut registered = BTreeMap::new();
        for operation in operations {
            let name = operation.name().clone();
            if registered.insert(name.clone(), operation).is_some() {
                return Err(CatalogError::DuplicateOperation { name });
            }
        }
        Ok(Self {
            operations: registered,
        })
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.operations.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Returns names in stable lexical order.
    pub fn names(&self) -> impl ExactSizeIterator<Item = &OperationName> {
        self.operations.keys()
    }

    pub fn dispatch(
        &self,
        name: &OperationName,
        invocation: &OperationInvocation,
    ) -> Result<OperationResult, CatalogError> {
        let operation = self
            .operations
            .get(name)
            .ok_or_else(|| CatalogError::UnknownOperation { name: name.clone() })?;
        Ok(operation.execute(invocation))
    }
}

impl fmt::Debug for OperationCatalog {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OperationCatalog")
            .field("names", &self.operations.keys().collect::<Vec<_>>())
            .finish()
    }
}
