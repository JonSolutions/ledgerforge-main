//! A single leg of a double-entry journal transaction.

use crate::ids::{AccountId, PostingId};
use crate::money::Money;

/// The side of a double-entry posting: which side of an account's ledger an
/// amount affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebitOrCredit {
    Debit,
    Credit,
}

/// A single leg of a
/// [`JournalTransaction`](crate::journal_transaction::JournalTransaction): a
/// debit or credit of a strictly positive amount against one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    id: PostingId,
    account_id: AccountId,
    direction: DebitOrCredit,
    amount: Money,
}

/// Error returned when a [`Posting`] cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PostingError {
    #[error("posting amount must be strictly positive")]
    NonPositiveAmount,
}

impl Posting {
    /// Construct a validated posting.
    ///
    /// # Errors
    ///
    /// Returns [`PostingError::NonPositiveAmount`] if `amount` is zero or
    /// negative. A posting's `direction` already carries the sign meaning;
    /// its magnitude must be strictly positive.
    pub fn new(
        id: PostingId,
        account_id: AccountId,
        direction: DebitOrCredit,
        amount: Money,
    ) -> Result<Self, PostingError> {
        if !amount.is_positive() {
            return Err(PostingError::NonPositiveAmount);
        }
        Ok(Self {
            id,
            account_id,
            direction,
            amount,
        })
    }

    #[must_use]
    pub fn id(&self) -> PostingId {
        self.id
    }

    #[must_use]
    pub fn account_id(&self) -> AccountId {
        self.account_id
    }

    #[must_use]
    pub fn direction(&self) -> DebitOrCredit {
        self.direction
    }

    #[must_use]
    pub fn amount(&self) -> Money {
        self.amount
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::currency::CurrencyCode;

    fn usd() -> CurrencyCode {
        CurrencyCode::parse("USD").unwrap()
    }

    #[test]
    fn constructs_a_valid_debit_posting() {
        let posting = Posting::new(
            PostingId::generate(),
            AccountId::generate(),
            DebitOrCredit::Debit,
            Money::new(usd(), 500),
        )
        .unwrap();
        assert_eq!(posting.direction(), DebitOrCredit::Debit);
        assert_eq!(posting.amount().minor_units(), 500);
    }

    #[test]
    fn accepts_the_smallest_positive_amount() {
        assert!(
            Posting::new(
                PostingId::generate(),
                AccountId::generate(),
                DebitOrCredit::Credit,
                Money::new(usd(), 1),
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_a_zero_amount() {
        assert_eq!(
            Posting::new(
                PostingId::generate(),
                AccountId::generate(),
                DebitOrCredit::Debit,
                Money::new(usd(), 0),
            ),
            Err(PostingError::NonPositiveAmount)
        );
    }

    #[test]
    fn rejects_a_negative_amount() {
        assert_eq!(
            Posting::new(
                PostingId::generate(),
                AccountId::generate(),
                DebitOrCredit::Debit,
                Money::new(usd(), -1),
            ),
            Err(PostingError::NonPositiveAmount)
        );
    }
}
