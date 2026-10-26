//! Validated, strongly-typed identifiers for every primary domain entity.
//!
//! Every identifier wraps a [`Uuid`] and rejects both malformed text and the
//! nil UUID (`00000000-0000-0000-0000-000000000000`), which is never a
//! legitimately assigned identifier. Distinct entities get distinct Rust
//! types even though they share the same representation, so an `AccountId`
//! can never be passed where a `PostingId` is expected.

use std::fmt;

use uuid::Uuid;

/// Error returned when text cannot be parsed into a validated identifier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    #[error("identifier '{input}' is not a valid UUID")]
    Malformed { input: String },
    #[error("the nil UUID is not a valid identifier")]
    Nil,
}

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a new, randomly assigned identifier.
            #[must_use]
            pub fn generate() -> Self {
                Self(Uuid::new_v4())
            }

            /// Parse a validated identifier from its canonical text form.
            ///
            /// # Errors
            ///
            /// Returns [`IdError::Malformed`] if `input` is not a valid UUID,
            /// or [`IdError::Nil`] if it is the nil UUID.
            pub fn parse(input: &str) -> Result<Self, IdError> {
                let uuid = Uuid::parse_str(input).map_err(|_| IdError::Malformed {
                    input: input.to_string(),
                })?;
                if uuid.is_nil() {
                    return Err(IdError::Nil);
                }
                Ok(Self(uuid))
            }

            /// The underlying UUID value.
            #[must_use]
            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

define_id!(
    /// Identifies an [`Account`](crate::account::Account).
    AccountId
);
define_id!(
    /// Identifies a [`JournalTransaction`](crate::journal_transaction::JournalTransaction).
    JournalTransactionId
);
define_id!(
    /// Identifies a [`Posting`](crate::posting::Posting).
    PostingId
);
define_id!(
    /// Identifies an [`AccountingPeriod`](crate::accounting_period::AccountingPeriod).
    AccountingPeriodId
);
define_id!(
    /// Identifies a [`Reconciliation`](crate::reconciliation::Reconciliation).
    ReconciliationId
);
define_id!(
    /// Identifies an [`AuditEvent`](crate::audit_event::AuditEvent).
    AuditEventId
);

#[cfg(test)]
mod tests {
    // Unwrapping a Result whose Ok side is exactly what the test asserts on
    // next is the clearest way to write these; see tests/cli.rs for the same
    // project convention on integration tests.
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn generated_ids_are_not_nil_and_round_trip_through_display() {
        let id = AccountId::generate();
        assert_ne!(id.as_uuid(), Uuid::nil());
        let parsed = AccountId::parse(&id.to_string()).unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn two_generated_ids_differ() {
        assert_ne!(AccountId::generate(), AccountId::generate());
    }

    #[test]
    fn parses_a_known_valid_uuid() {
        let text = "550e8400-e29b-41d4-a716-446655440000";
        let id = PostingId::parse(text).unwrap();
        assert_eq!(id.to_string(), text);
    }

    #[test]
    fn rejects_malformed_text() {
        assert_eq!(
            AccountId::parse("not-a-uuid"),
            Err(IdError::Malformed {
                input: "not-a-uuid".to_string()
            })
        );
    }

    #[test]
    fn rejects_the_nil_uuid() {
        assert_eq!(
            AccountId::parse("00000000-0000-0000-0000-000000000000"),
            Err(IdError::Nil)
        );
    }

    #[test]
    fn rejects_empty_text() {
        assert_eq!(
            AccountId::parse(""),
            Err(IdError::Malformed {
                input: String::new()
            })
        );
    }

    #[test]
    fn distinct_id_types_have_independent_values_for_the_same_uuid() {
        let text = "550e8400-e29b-41d4-a716-446655440000";
        let account = AccountId::parse(text).unwrap();
        let posting = PostingId::parse(text).unwrap();
        assert_eq!(account.as_uuid(), posting.as_uuid());
    }
}
