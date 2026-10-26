//! Money as a currency plus a signed count of that currency's minor units
//! (for example, US cents). `PROJECT_GOAL.md` requires money to never be
//! represented as a floating-point value; nothing in this module uses one.

use crate::currency::CurrencyCode;

/// An amount of money: a currency plus a signed `i64` count of that
/// currency's minor units.
///
/// Zero and negative values are valid `Money` values on their own (a ledger
/// balance can be zero, and a contra account's balance can be negative);
/// callers that require a strictly positive amount (such as a
/// [`Posting`](crate::posting::Posting)) enforce that themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money {
    currency: CurrencyCode,
    minor_units: i64,
}

/// Error returned by a [`Money`] operation that cannot be represented
/// exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("cannot combine amounts in different currencies")]
    CurrencyMismatch,
    #[error("amount overflowed the minor-unit range")]
    Overflow,
}

impl Money {
    /// Construct a `Money` value. Every `i64` minor-unit count is
    /// representable, so this never fails.
    #[must_use]
    pub fn new(currency: CurrencyCode, minor_units: i64) -> Self {
        Self {
            currency,
            minor_units,
        }
    }

    /// The zero amount in the given currency.
    #[must_use]
    pub fn zero(currency: CurrencyCode) -> Self {
        Self::new(currency, 0)
    }

    #[must_use]
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }

    #[must_use]
    pub fn minor_units(&self) -> i64 {
        self.minor_units
    }

    #[must_use]
    pub fn is_positive(&self) -> bool {
        self.minor_units > 0
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.minor_units == 0
    }

    /// Add two amounts.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] if the two amounts are in
    /// different currencies, or [`MoneyError::Overflow`] if the sum does not
    /// fit in an `i64`.
    pub fn checked_add(&self, other: Money) -> Result<Money, MoneyError> {
        if self.currency != other.currency {
            return Err(MoneyError::CurrencyMismatch);
        }
        let minor_units = self
            .minor_units
            .checked_add(other.minor_units)
            .ok_or(MoneyError::Overflow)?;
        Ok(Money::new(self.currency, minor_units))
    }

    /// Subtract `other` from `self`.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] if the two amounts are in
    /// different currencies, or [`MoneyError::Overflow`] if the difference
    /// does not fit in an `i64`.
    pub fn checked_sub(&self, other: Money) -> Result<Money, MoneyError> {
        if self.currency != other.currency {
            return Err(MoneyError::CurrencyMismatch);
        }
        let minor_units = self
            .minor_units
            .checked_sub(other.minor_units)
            .ok_or(MoneyError::Overflow)?;
        Ok(Money::new(self.currency, minor_units))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn usd() -> CurrencyCode {
        CurrencyCode::parse("USD").unwrap()
    }

    fn eur() -> CurrencyCode {
        CurrencyCode::parse("EUR").unwrap()
    }

    #[test]
    fn zero_is_zero_and_not_positive() {
        let zero = Money::zero(usd());
        assert!(zero.is_zero());
        assert!(!zero.is_positive());
    }

    #[test]
    fn adds_same_currency_amounts() {
        let a = Money::new(usd(), 150);
        let b = Money::new(usd(), 250);
        assert_eq!(a.checked_add(b).unwrap(), Money::new(usd(), 400));
    }

    #[test]
    fn subtracts_same_currency_amounts_and_can_go_negative() {
        let a = Money::new(usd(), 100);
        let b = Money::new(usd(), 300);
        let difference = a.checked_sub(b).unwrap();
        assert_eq!(difference.minor_units(), -200);
        assert!(!difference.is_positive());
    }

    #[test]
    fn rejects_mixed_currency_addition() {
        let a = Money::new(usd(), 100);
        let b = Money::new(eur(), 100);
        assert_eq!(a.checked_add(b), Err(MoneyError::CurrencyMismatch));
    }

    #[test]
    fn rejects_mixed_currency_subtraction() {
        let a = Money::new(usd(), 100);
        let b = Money::new(eur(), 100);
        assert_eq!(a.checked_sub(b), Err(MoneyError::CurrencyMismatch));
    }

    #[test]
    fn detects_addition_overflow_at_the_i64_boundary() {
        let a = Money::new(usd(), i64::MAX);
        let b = Money::new(usd(), 1);
        assert_eq!(a.checked_add(b), Err(MoneyError::Overflow));
    }

    #[test]
    fn detects_subtraction_overflow_at_the_i64_boundary() {
        let a = Money::new(usd(), i64::MIN);
        let b = Money::new(usd(), 1);
        assert_eq!(a.checked_sub(b), Err(MoneyError::Overflow));
    }

    #[test]
    fn accepts_addition_exactly_at_the_i64_boundary() {
        let a = Money::new(usd(), i64::MAX - 1);
        let b = Money::new(usd(), 1);
        assert_eq!(a.checked_add(b).unwrap().minor_units(), i64::MAX);
    }
}
