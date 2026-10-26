//! Currencies: a validated ISO-4217-style code, a validated display name,
//! and how many decimal places ("minor units") the currency is subdivided
//! into.

use std::fmt;

/// The largest number of minor-unit decimal places a [`Currency`] may
/// declare. Real-world currencies use 0 (Japanese yen), 2 (US dollar), or 3
/// (Bahraini dinar); 6 leaves headroom without accepting nonsensical values.
const MAX_MINOR_UNIT_SCALE: u8 = 6;

/// The maximum length, in characters, of a [`CurrencyName`].
const CURRENCY_NAME_MAX_LEN: usize = 64;

/// A validated three-letter uppercase ASCII currency code (for example
/// `USD`, `EUR`, `JPY`), matching the shape of ISO 4217 alphabetic codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CurrencyCode([u8; 3]);

/// Error returned when text cannot be parsed into a [`CurrencyCode`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CurrencyCodeError {
    #[error("currency code must be exactly 3 characters, got {length}")]
    InvalidLength { length: usize },
    #[error("currency code '{input}' must be 3 uppercase ASCII letters")]
    InvalidCharacters { input: String },
}

impl CurrencyCode {
    /// Parse a validated currency code from its canonical text form.
    ///
    /// # Errors
    ///
    /// Returns [`CurrencyCodeError::InvalidLength`] if `input` is not
    /// exactly 3 bytes long, or [`CurrencyCodeError::InvalidCharacters`] if
    /// it contains anything other than uppercase ASCII letters.
    pub fn parse(input: &str) -> Result<Self, CurrencyCodeError> {
        if input.len() != 3 {
            return Err(CurrencyCodeError::InvalidLength {
                length: input.len(),
            });
        }
        let bytes = input.as_bytes();
        if !bytes.iter().all(u8::is_ascii_uppercase) {
            return Err(CurrencyCodeError::InvalidCharacters {
                input: input.to_string(),
            });
        }
        Ok(Self([bytes[0], bytes[1], bytes[2]]))
    }

    /// The code's canonical 3-letter text form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Every byte was validated to be ASCII uppercase in `parse`, so this
        // is always valid UTF-8.
        std::str::from_utf8(&self.0).unwrap_or("???")
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A validated, bounded, non-empty human-readable currency name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CurrencyName(String);

/// Error returned when text cannot be parsed into a [`CurrencyName`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CurrencyNameError {
    #[error("currency name must not be empty")]
    Empty,
    #[error("currency name must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl CurrencyName {
    /// Parse a validated currency name, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`CurrencyNameError::Empty`] if the trimmed input is empty,
    /// or [`CurrencyNameError::TooLong`] if it exceeds
    /// [`CURRENCY_NAME_MAX_LEN`] characters.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, CurrencyNameError> {
        let trimmed = input.as_ref().trim();
        if trimmed.is_empty() {
            return Err(CurrencyNameError::Empty);
        }
        let length = trimmed.chars().count();
        if length > CURRENCY_NAME_MAX_LEN {
            return Err(CurrencyNameError::TooLong {
                max: CURRENCY_NAME_MAX_LEN,
                actual: length,
            });
        }
        Ok(Self(trimmed.to_string()))
    }

    /// The validated name text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A currency: its code, display name, and minor-unit decimal scale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Currency {
    code: CurrencyCode,
    name: CurrencyName,
    minor_unit_scale: u8,
}

/// Error returned when a [`Currency`] cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CurrencyError {
    #[error("minor unit scale must be at most {max}, got {actual}")]
    ScaleTooLarge { max: u8, actual: u8 },
}

impl Currency {
    /// Construct a validated currency.
    ///
    /// # Errors
    ///
    /// Returns [`CurrencyError::ScaleTooLarge`] if `minor_unit_scale`
    /// exceeds [`MAX_MINOR_UNIT_SCALE`].
    pub fn new(
        code: CurrencyCode,
        name: CurrencyName,
        minor_unit_scale: u8,
    ) -> Result<Self, CurrencyError> {
        if minor_unit_scale > MAX_MINOR_UNIT_SCALE {
            return Err(CurrencyError::ScaleTooLarge {
                max: MAX_MINOR_UNIT_SCALE,
                actual: minor_unit_scale,
            });
        }
        Ok(Self {
            code,
            name,
            minor_unit_scale,
        })
    }

    #[must_use]
    pub fn code(&self) -> CurrencyCode {
        self.code
    }

    #[must_use]
    pub fn name(&self) -> &CurrencyName {
        &self.name
    }

    #[must_use]
    pub fn minor_unit_scale(&self) -> u8 {
        self.minor_unit_scale
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn parses_a_valid_code() {
        let code = CurrencyCode::parse("USD").unwrap();
        assert_eq!(code.as_str(), "USD");
        assert_eq!(code.to_string(), "USD");
    }

    #[test]
    fn rejects_a_code_that_is_too_short() {
        assert_eq!(
            CurrencyCode::parse("US"),
            Err(CurrencyCodeError::InvalidLength { length: 2 })
        );
    }

    #[test]
    fn rejects_a_code_that_is_too_long() {
        assert_eq!(
            CurrencyCode::parse("USDD"),
            Err(CurrencyCodeError::InvalidLength { length: 4 })
        );
    }

    #[test]
    fn rejects_lowercase_letters() {
        assert_eq!(
            CurrencyCode::parse("usd"),
            Err(CurrencyCodeError::InvalidCharacters {
                input: "usd".to_string()
            })
        );
    }

    #[test]
    fn rejects_non_letter_characters() {
        assert_eq!(
            CurrencyCode::parse("U5D"),
            Err(CurrencyCodeError::InvalidCharacters {
                input: "U5D".to_string()
            })
        );
    }

    #[test]
    fn rejects_multi_byte_characters_without_panicking() {
        // "é" is 2 bytes in UTF-8, so this is 4 bytes total, not 3.
        assert_eq!(
            CurrencyCode::parse("éSD"),
            Err(CurrencyCodeError::InvalidLength { length: 4 })
        );
    }

    #[test]
    fn currency_codes_order_and_compare_by_value() {
        let a = CurrencyCode::parse("EUR").unwrap();
        let b = CurrencyCode::parse("USD").unwrap();
        assert_ne!(a, b);
        assert!(a < b);
    }

    #[test]
    fn parses_a_valid_name() {
        let name = CurrencyName::parse("  US Dollar  ").unwrap();
        assert_eq!(name.as_str(), "US Dollar");
    }

    #[test]
    fn rejects_an_empty_name() {
        assert_eq!(CurrencyName::parse("   "), Err(CurrencyNameError::Empty));
    }

    #[test]
    fn rejects_a_name_over_the_length_limit() {
        let too_long = "x".repeat(CURRENCY_NAME_MAX_LEN + 1);
        assert_eq!(
            CurrencyName::parse(&too_long),
            Err(CurrencyNameError::TooLong {
                max: CURRENCY_NAME_MAX_LEN,
                actual: CURRENCY_NAME_MAX_LEN + 1
            })
        );
    }

    #[test]
    fn accepts_a_name_exactly_at_the_length_limit() {
        let exactly_max = "x".repeat(CURRENCY_NAME_MAX_LEN);
        assert!(CurrencyName::parse(&exactly_max).is_ok());
    }

    #[test]
    fn constructs_a_valid_currency() {
        let code = CurrencyCode::parse("JPY").unwrap();
        let name = CurrencyName::parse("Japanese Yen").unwrap();
        let currency = Currency::new(code, name, 0).unwrap();
        assert_eq!(currency.code(), code);
        assert_eq!(currency.minor_unit_scale(), 0);
    }

    #[test]
    fn accepts_the_maximum_minor_unit_scale() {
        let code = CurrencyCode::parse("XTS").unwrap();
        let name = CurrencyName::parse("Test Currency").unwrap();
        assert!(Currency::new(code, name, MAX_MINOR_UNIT_SCALE).is_ok());
    }

    #[test]
    fn rejects_a_minor_unit_scale_over_the_limit() {
        let code = CurrencyCode::parse("XTS").unwrap();
        let name = CurrencyName::parse("Test Currency").unwrap();
        assert_eq!(
            Currency::new(code, name, MAX_MINOR_UNIT_SCALE + 1),
            Err(CurrencyError::ScaleTooLarge {
                max: MAX_MINOR_UNIT_SCALE,
                actual: MAX_MINOR_UNIT_SCALE + 1
            })
        );
    }
}
