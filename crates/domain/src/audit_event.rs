//! Audit history: an immutable record of a single action taken against the
//! ledger.
//!
//! This crate performs no I/O, so [`Timestamp`] is always supplied by the
//! caller rather than read from the system clock; domain logic stays pure
//! and deterministic without depending on wall-clock time (see
//! `PROJECT_GOAL.md`).

use crate::ids::AuditEventId;

/// The latest representable timestamp: 9999-12-31T23:59:59Z in Unix
/// seconds, matching [`CalendarDate`](crate::accounting_period::CalendarDate)'s
/// maximum supported year.
const MAX_TIMESTAMP_SECONDS: u64 = 253_402_300_799;

/// The maximum length, in characters, of an [`ActorId`].
const ACTOR_ID_MAX_LEN: usize = 128;

/// The maximum length, in characters, of an [`EventSummary`].
const EVENT_SUMMARY_MAX_LEN: usize = 512;

/// A Unix timestamp (seconds since the epoch), supplied by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

/// Error returned when a [`Timestamp`] cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TimestampError {
    #[error("timestamp {actual} exceeds the maximum supported value {max}")]
    OutOfRange { actual: u64, max: u64 },
}

impl Timestamp {
    /// Construct a validated timestamp from Unix seconds.
    ///
    /// # Errors
    ///
    /// Returns [`TimestampError::OutOfRange`] if `seconds` exceeds
    /// [`MAX_TIMESTAMP_SECONDS`].
    pub fn from_unix_seconds(seconds: u64) -> Result<Self, TimestampError> {
        if seconds > MAX_TIMESTAMP_SECONDS {
            return Err(TimestampError::OutOfRange {
                actual: seconds,
                max: MAX_TIMESTAMP_SECONDS,
            });
        }
        Ok(Self(seconds))
    }

    #[must_use]
    pub fn unix_seconds(&self) -> u64 {
        self.0
    }
}

/// A validated, bounded, non-empty identifier for the actor who caused an
/// audit event (a user id, service name, or similar).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActorId(String);

/// Error returned when text cannot be parsed into an [`ActorId`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActorIdError {
    #[error("actor id must not be empty")]
    Empty,
    #[error("actor id must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl ActorId {
    /// Parse a validated actor id, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`ActorIdError::Empty`] if the trimmed input is empty, or
    /// [`ActorIdError::TooLong`] if it exceeds [`ACTOR_ID_MAX_LEN`]
    /// characters.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, ActorIdError> {
        let trimmed = input.as_ref().trim();
        if trimmed.is_empty() {
            return Err(ActorIdError::Empty);
        }
        let length = trimmed.chars().count();
        if length > ACTOR_ID_MAX_LEN {
            return Err(ActorIdError::TooLong {
                max: ACTOR_ID_MAX_LEN,
                actual: length,
            });
        }
        Ok(Self(trimmed.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A validated, bounded, non-empty human-readable summary of what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSummary(String);

/// Error returned when text cannot be parsed into an [`EventSummary`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventSummaryError {
    #[error("event summary must not be empty")]
    Empty,
    #[error("event summary must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl EventSummary {
    /// Parse a validated event summary, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`EventSummaryError::Empty`] if the trimmed input is empty,
    /// or [`EventSummaryError::TooLong`] if it exceeds
    /// [`EVENT_SUMMARY_MAX_LEN`] characters.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, EventSummaryError> {
        let trimmed = input.as_ref().trim();
        if trimmed.is_empty() {
            return Err(EventSummaryError::Empty);
        }
        let length = trimmed.chars().count();
        if length > EVENT_SUMMARY_MAX_LEN {
            return Err(EventSummaryError::TooLong {
                max: EVENT_SUMMARY_MAX_LEN,
                actual: length,
            });
        }
        Ok(Self(trimmed.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An immutable record of a single action taken against the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    id: AuditEventId,
    recorded_at: Timestamp,
    actor: ActorId,
    summary: EventSummary,
}

impl AuditEvent {
    /// Construct an audit event. Every field is already validated by its
    /// own type, so this never fails.
    #[must_use]
    pub fn new(
        id: AuditEventId,
        recorded_at: Timestamp,
        actor: ActorId,
        summary: EventSummary,
    ) -> Self {
        Self {
            id,
            recorded_at,
            actor,
            summary,
        }
    }

    #[must_use]
    pub fn id(&self) -> AuditEventId {
        self.id
    }

    #[must_use]
    pub fn recorded_at(&self) -> Timestamp {
        self.recorded_at
    }

    #[must_use]
    pub fn actor(&self) -> &ActorId {
        &self.actor
    }

    #[must_use]
    pub fn summary(&self) -> &EventSummary {
        &self.summary
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn constructs_a_valid_timestamp() {
        let timestamp = Timestamp::from_unix_seconds(1_754_352_000).unwrap();
        assert_eq!(timestamp.unix_seconds(), 1_754_352_000);
    }

    #[test]
    fn accepts_the_maximum_timestamp() {
        assert!(Timestamp::from_unix_seconds(MAX_TIMESTAMP_SECONDS).is_ok());
    }

    #[test]
    fn rejects_a_timestamp_past_the_maximum() {
        assert_eq!(
            Timestamp::from_unix_seconds(MAX_TIMESTAMP_SECONDS + 1),
            Err(TimestampError::OutOfRange {
                actual: MAX_TIMESTAMP_SECONDS + 1,
                max: MAX_TIMESTAMP_SECONDS
            })
        );
    }

    #[test]
    fn accepts_the_unix_epoch() {
        assert!(Timestamp::from_unix_seconds(0).is_ok());
    }

    #[test]
    fn parses_a_valid_actor_id() {
        let actor = ActorId::parse("  user-42  ").unwrap();
        assert_eq!(actor.as_str(), "user-42");
    }

    #[test]
    fn rejects_an_empty_actor_id() {
        assert_eq!(ActorId::parse("   "), Err(ActorIdError::Empty));
    }

    #[test]
    fn rejects_an_actor_id_over_the_length_limit() {
        let too_long = "x".repeat(ACTOR_ID_MAX_LEN + 1);
        assert_eq!(
            ActorId::parse(&too_long),
            Err(ActorIdError::TooLong {
                max: ACTOR_ID_MAX_LEN,
                actual: ACTOR_ID_MAX_LEN + 1
            })
        );
    }

    #[test]
    fn rejects_an_empty_event_summary() {
        assert_eq!(EventSummary::parse(""), Err(EventSummaryError::Empty));
    }

    #[test]
    fn rejects_an_event_summary_over_the_length_limit() {
        let too_long = "x".repeat(EVENT_SUMMARY_MAX_LEN + 1);
        assert_eq!(
            EventSummary::parse(&too_long),
            Err(EventSummaryError::TooLong {
                max: EVENT_SUMMARY_MAX_LEN,
                actual: EVENT_SUMMARY_MAX_LEN + 1
            })
        );
    }

    #[test]
    fn constructs_an_audit_event() {
        let event = AuditEvent::new(
            AuditEventId::generate(),
            Timestamp::from_unix_seconds(1_754_352_000).unwrap(),
            ActorId::parse("user-42").unwrap(),
            EventSummary::parse("posted journal transaction").unwrap(),
        );
        assert_eq!(event.actor().as_str(), "user-42");
        assert_eq!(event.summary().as_str(), "posted journal transaction");
    }
}
