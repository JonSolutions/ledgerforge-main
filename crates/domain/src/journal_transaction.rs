//! A double-entry journal transaction: an identified set of postings.

use crate::accounting_period::CalendarDate;
use crate::currency::CurrencyCode;
use crate::ids::JournalTransactionId;
use crate::money::Money;
use crate::posting::{DebitOrCredit, Posting};

/// The minimum number of postings a legal double-entry transaction can have.
const MIN_POSTINGS: usize = 2;

/// The lifecycle status of a [`JournalTransaction`].
///
/// The only legal transitions are [`JournalTransaction::post`] (`Draft` ->
/// `Posted`) and [`JournalTransaction::void`] (`Posted` -> `Voided`); a
/// `Voided` transaction can never return to `Draft`, and only a `Draft`
/// transaction may be posted. Voiding, not editing, is how a posted
/// transaction is corrected, matching the immutability invariant in
/// `PROJECT_GOAL.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalTransactionStatus {
    Draft,
    Posted,
    Voided,
}

/// A double-entry journal transaction: an identified, ordered set of
/// postings dated to a specific day.
///
/// Construction enforces both structural validity (at least two postings)
/// and the core accounting invariant that debit and credit totals balance
/// per currency. Cross-checking `occurred_at` against an
/// [`AccountingPeriod`](crate::accounting_period::AccountingPeriod)'s status
/// and date range is that type's responsibility
/// (`AccountingPeriod::validate_posting_date`), since this type has no
/// knowledge of periods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalTransaction {
    id: JournalTransactionId,
    postings: Vec<Posting>,
    status: JournalTransactionStatus,
    occurred_at: CalendarDate,
}

/// Error returned when a [`JournalTransaction`] cannot be constructed or
/// transitioned.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JournalTransactionError {
    #[error("a journal transaction requires at least {min} postings, got {actual}")]
    InsufficientPostings { min: usize, actual: usize },
    #[error(
        "postings in {currency} do not balance: debits {debit_minor_units}, credits {credit_minor_units}"
    )]
    Unbalanced {
        currency: CurrencyCode,
        debit_minor_units: i64,
        credit_minor_units: i64,
    },
    #[error("summing postings in {currency} overflowed the minor-unit range")]
    AmountOverflow { currency: CurrencyCode },
    #[error("cannot transition a journal transaction from {from:?} to {to:?}")]
    IllegalTransition {
        from: JournalTransactionStatus,
        to: JournalTransactionStatus,
    },
}

/// Verify that debits equal credits within every currency present among
/// `postings`. Currencies are checked independently: a transaction may
/// legally mix currencies as long as each one balances on its own.
fn validate_balance_by_currency(postings: &[Posting]) -> Result<(), JournalTransactionError> {
    let mut currencies: Vec<CurrencyCode> = Vec::new();
    for posting in postings {
        let currency = posting.amount().currency();
        if !currencies.contains(&currency) {
            currencies.push(currency);
        }
    }
    for currency in currencies {
        let mut debit_total = Money::zero(currency);
        let mut credit_total = Money::zero(currency);
        for posting in postings
            .iter()
            .filter(|p| p.amount().currency() == currency)
        {
            let target = match posting.direction() {
                DebitOrCredit::Debit => &mut debit_total,
                DebitOrCredit::Credit => &mut credit_total,
            };
            *target = target
                .checked_add(posting.amount())
                .map_err(|_| JournalTransactionError::AmountOverflow { currency })?;
        }
        if debit_total != credit_total {
            return Err(JournalTransactionError::Unbalanced {
                currency,
                debit_minor_units: debit_total.minor_units(),
                credit_minor_units: credit_total.minor_units(),
            });
        }
    }
    Ok(())
}

impl JournalTransaction {
    /// Construct a structurally validated, balanced journal transaction.
    ///
    /// # Errors
    ///
    /// Returns [`JournalTransactionError::InsufficientPostings`] if fewer
    /// than [`MIN_POSTINGS`] postings are supplied,
    /// [`JournalTransactionError::Unbalanced`] if debits and credits do not
    /// match within some currency, or
    /// [`JournalTransactionError::AmountOverflow`] if summing a currency's
    /// postings overflows.
    pub fn new(
        id: JournalTransactionId,
        postings: Vec<Posting>,
        status: JournalTransactionStatus,
        occurred_at: CalendarDate,
    ) -> Result<Self, JournalTransactionError> {
        if postings.len() < MIN_POSTINGS {
            return Err(JournalTransactionError::InsufficientPostings {
                min: MIN_POSTINGS,
                actual: postings.len(),
            });
        }
        validate_balance_by_currency(&postings)?;
        Ok(Self {
            id,
            postings,
            status,
            occurred_at,
        })
    }

    /// Post this transaction, making it immutable.
    ///
    /// # Errors
    ///
    /// Returns [`JournalTransactionError::IllegalTransition`] unless the
    /// current status is [`JournalTransactionStatus::Draft`].
    pub fn post(mut self) -> Result<Self, JournalTransactionError> {
        if self.status != JournalTransactionStatus::Draft {
            return Err(JournalTransactionError::IllegalTransition {
                from: self.status,
                to: JournalTransactionStatus::Posted,
            });
        }
        self.status = JournalTransactionStatus::Posted;
        Ok(self)
    }

    /// Void this transaction, reversing a posted entry.
    ///
    /// # Errors
    ///
    /// Returns [`JournalTransactionError::IllegalTransition`] unless the
    /// current status is [`JournalTransactionStatus::Posted`].
    pub fn void(mut self) -> Result<Self, JournalTransactionError> {
        if self.status != JournalTransactionStatus::Posted {
            return Err(JournalTransactionError::IllegalTransition {
                from: self.status,
                to: JournalTransactionStatus::Voided,
            });
        }
        self.status = JournalTransactionStatus::Voided;
        Ok(self)
    }

    #[must_use]
    pub fn id(&self) -> JournalTransactionId {
        self.id
    }

    #[must_use]
    pub fn postings(&self) -> &[Posting] {
        &self.postings
    }

    #[must_use]
    pub fn status(&self) -> JournalTransactionStatus {
        self.status
    }

    #[must_use]
    pub fn occurred_at(&self) -> CalendarDate {
        self.occurred_at
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::ids::AccountId;

    fn usd() -> CurrencyCode {
        CurrencyCode::parse("USD").unwrap()
    }

    fn posting(direction: DebitOrCredit, amount: i64) -> Posting {
        Posting::new(
            crate::ids::PostingId::generate(),
            AccountId::generate(),
            direction,
            Money::new(usd(), amount),
        )
        .unwrap()
    }

    fn some_date() -> CalendarDate {
        CalendarDate::new(2026, 8, 5).unwrap()
    }

    #[test]
    fn constructs_a_transaction_with_two_balanced_postings() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Draft,
            some_date(),
        )
        .unwrap();
        assert_eq!(transaction.postings().len(), 2);
    }

    #[test]
    fn constructs_a_transaction_with_more_than_two_postings() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 300),
                posting(DebitOrCredit::Debit, 200),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Draft,
            some_date(),
        )
        .unwrap();
        assert_eq!(transaction.postings().len(), 3);
    }

    #[test]
    fn rejects_zero_postings() {
        assert_eq!(
            JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![],
                JournalTransactionStatus::Draft,
                some_date(),
            ),
            Err(JournalTransactionError::InsufficientPostings { min: 2, actual: 0 })
        );
    }

    #[test]
    fn rejects_a_single_posting() {
        assert_eq!(
            JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![posting(DebitOrCredit::Debit, 500)],
                JournalTransactionStatus::Draft,
                some_date(),
            ),
            Err(JournalTransactionError::InsufficientPostings { min: 2, actual: 1 })
        );
    }

    #[test]
    fn reports_the_status_and_date_it_was_constructed_with() {
        let date = CalendarDate::new(2026, 1, 1).unwrap();
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Posted,
            date,
        )
        .unwrap();
        assert_eq!(transaction.status(), JournalTransactionStatus::Posted);
        assert_eq!(transaction.occurred_at(), date);
    }

    #[test]
    fn constructs_a_transaction_in_each_lifecycle_status() {
        for status in [
            JournalTransactionStatus::Draft,
            JournalTransactionStatus::Posted,
            JournalTransactionStatus::Voided,
        ] {
            let transaction = JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![
                    posting(DebitOrCredit::Debit, 500),
                    posting(DebitOrCredit::Credit, 500),
                ],
                status,
                some_date(),
            )
            .unwrap();
            assert_eq!(transaction.status(), status);
        }
    }

    #[test]
    fn accepts_the_calendar_date_year_boundaries_as_the_occurred_at_date() {
        let earliest = CalendarDate::new(1, 1, 1).unwrap();
        let latest = CalendarDate::new(9999, 12, 31).unwrap();
        for date in [earliest, latest] {
            let transaction = JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![
                    posting(DebitOrCredit::Debit, 500),
                    posting(DebitOrCredit::Credit, 500),
                ],
                JournalTransactionStatus::Draft,
                date,
            )
            .unwrap();
            assert_eq!(transaction.occurred_at(), date);
        }
    }

    fn eur() -> CurrencyCode {
        CurrencyCode::parse("EUR").unwrap()
    }

    fn posting_in(currency: CurrencyCode, direction: DebitOrCredit, amount: i64) -> Posting {
        Posting::new(
            crate::ids::PostingId::generate(),
            AccountId::generate(),
            direction,
            Money::new(currency, amount),
        )
        .unwrap()
    }

    #[test]
    fn rejects_postings_that_do_not_balance() {
        assert_eq!(
            JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![
                    posting(DebitOrCredit::Debit, 500),
                    posting(DebitOrCredit::Credit, 400),
                ],
                JournalTransactionStatus::Draft,
                some_date(),
            ),
            Err(JournalTransactionError::Unbalanced {
                currency: usd(),
                debit_minor_units: 500,
                credit_minor_units: 400,
            })
        );
    }

    #[test]
    fn balances_each_currency_independently_in_a_mixed_currency_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting_in(usd(), DebitOrCredit::Debit, 500),
                posting_in(usd(), DebitOrCredit::Credit, 500),
                posting_in(eur(), DebitOrCredit::Debit, 300),
                posting_in(eur(), DebitOrCredit::Credit, 300),
            ],
            JournalTransactionStatus::Draft,
            some_date(),
        )
        .unwrap();
        assert_eq!(transaction.postings().len(), 4);
    }

    #[test]
    fn rejects_a_mixed_currency_transaction_where_only_one_currency_is_unbalanced() {
        assert_eq!(
            JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![
                    posting_in(usd(), DebitOrCredit::Debit, 500),
                    posting_in(usd(), DebitOrCredit::Credit, 500),
                    posting_in(eur(), DebitOrCredit::Debit, 300),
                    posting_in(eur(), DebitOrCredit::Credit, 100),
                ],
                JournalTransactionStatus::Draft,
                some_date(),
            ),
            Err(JournalTransactionError::Unbalanced {
                currency: eur(),
                debit_minor_units: 300,
                credit_minor_units: 100,
            })
        );
    }

    #[test]
    fn detects_overflow_when_summing_one_side_of_a_currency() {
        assert_eq!(
            JournalTransaction::new(
                JournalTransactionId::generate(),
                vec![
                    posting(DebitOrCredit::Debit, i64::MAX),
                    posting(DebitOrCredit::Debit, 1),
                    posting(DebitOrCredit::Credit, i64::MAX),
                ],
                JournalTransactionStatus::Draft,
                some_date(),
            ),
            Err(JournalTransactionError::AmountOverflow { currency: usd() })
        );
    }

    #[test]
    fn posts_a_draft_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Draft,
            some_date(),
        )
        .unwrap();
        let posted = transaction.post().unwrap();
        assert_eq!(posted.status(), JournalTransactionStatus::Posted);
    }

    #[test]
    fn rejects_posting_an_already_posted_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Posted,
            some_date(),
        )
        .unwrap();
        assert_eq!(
            transaction.post(),
            Err(JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Posted,
                to: JournalTransactionStatus::Posted,
            })
        );
    }

    #[test]
    fn rejects_posting_a_voided_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Voided,
            some_date(),
        )
        .unwrap();
        assert_eq!(
            transaction.post(),
            Err(JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Voided,
                to: JournalTransactionStatus::Posted,
            })
        );
    }

    #[test]
    fn voids_a_posted_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Posted,
            some_date(),
        )
        .unwrap();
        let voided = transaction.void().unwrap();
        assert_eq!(voided.status(), JournalTransactionStatus::Voided);
    }

    #[test]
    fn rejects_voiding_a_draft_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Draft,
            some_date(),
        )
        .unwrap();
        assert_eq!(
            transaction.void(),
            Err(JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Draft,
                to: JournalTransactionStatus::Voided,
            })
        );
    }

    #[test]
    fn rejects_voiding_an_already_voided_transaction() {
        let transaction = JournalTransaction::new(
            JournalTransactionId::generate(),
            vec![
                posting(DebitOrCredit::Debit, 500),
                posting(DebitOrCredit::Credit, 500),
            ],
            JournalTransactionStatus::Voided,
            some_date(),
        )
        .unwrap();
        assert_eq!(
            transaction.void(),
            Err(JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Voided,
                to: JournalTransactionStatus::Voided,
            })
        );
    }
}
