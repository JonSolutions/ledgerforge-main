//! Calendar dates and accounting periods.
//!
//! `CalendarDate` is a self-contained, dependency-free value type rather
//! than a wrapper around a system clock or timezone: `PROJECT_GOAL.md`
//! requires domain tests to never depend on the machine timezone or the
//! current date, and this crate performs no I/O, so every date a caller
//! constructs is supplied explicitly and validated against real calendar
//! rules (including leap years).

use crate::ids::AccountingPeriodId;

/// The earliest year a [`CalendarDate`] may represent.
const MIN_YEAR: i32 = 1;
/// The latest year a [`CalendarDate`] may represent.
const MAX_YEAR: i32 = 9999;

/// A proleptic-Gregorian calendar date, validated against real calendar
/// rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate {
    year: i32,
    month: u8,
    day: u8,
}

/// Error returned when a [`CalendarDate`] cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CalendarDateError {
    #[error("year must be between {min} and {max}, got {actual}")]
    YearOutOfRange { min: i32, max: i32, actual: i32 },
    #[error("month must be between 1 and 12, got {actual}")]
    MonthOutOfRange { actual: u8 },
    #[error("day {day} is not valid for {year:04}-{month:02}")]
    DayOutOfRange { year: i32, month: u8, day: u8 },
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 31,
    }
}

impl CalendarDate {
    /// Construct a validated calendar date.
    ///
    /// # Errors
    ///
    /// Returns [`CalendarDateError::YearOutOfRange`] if `year` is outside
    /// `1..=9999`, [`CalendarDateError::MonthOutOfRange`] if `month` is
    /// outside `1..=12`, or [`CalendarDateError::DayOutOfRange`] if `day` is
    /// not a valid day of that year and month (accounting for leap years).
    pub fn new(year: i32, month: u8, day: u8) -> Result<Self, CalendarDateError> {
        if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
            return Err(CalendarDateError::YearOutOfRange {
                min: MIN_YEAR,
                max: MAX_YEAR,
                actual: year,
            });
        }
        if !(1..=12).contains(&month) {
            return Err(CalendarDateError::MonthOutOfRange { actual: month });
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return Err(CalendarDateError::DayOutOfRange { year, month, day });
        }
        Ok(Self { year, month, day })
    }

    #[must_use]
    pub fn year(&self) -> i32 {
        self.year
    }

    #[must_use]
    pub fn month(&self) -> u8 {
        self.month
    }

    #[must_use]
    pub fn day(&self) -> u8 {
        self.day
    }
}

/// Whether an accounting period currently accepts new postings.
///
/// The only legal transitions are [`AccountingPeriod::close`] (`Open` ->
/// `Closed`) and [`AccountingPeriod::reopen`] (`Closed` -> `Open`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodStatus {
    Open,
    Closed,
}

/// A named accounting period spanning an inclusive date range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountingPeriod {
    id: AccountingPeriodId,
    start: CalendarDate,
    end: CalendarDate,
    status: PeriodStatus,
}

/// Error returned when an [`AccountingPeriod`] cannot be constructed,
/// transitioned, or when it rejects a posting date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccountingPeriodError {
    #[error("period start {start:?} must not be after end {end:?}")]
    StartAfterEnd {
        start: CalendarDate,
        end: CalendarDate,
    },
    #[error("cannot transition an accounting period from {from:?} to {to:?}")]
    IllegalTransition {
        from: PeriodStatus,
        to: PeriodStatus,
    },
    #[error("period is closed and rejects new postings")]
    PeriodClosed,
    #[error("date {date:?} is outside the period range {start:?}..={end:?}")]
    DateOutsidePeriod {
        date: CalendarDate,
        start: CalendarDate,
        end: CalendarDate,
    },
}

impl AccountingPeriod {
    /// Construct a structurally validated accounting period.
    ///
    /// # Errors
    ///
    /// Returns [`AccountingPeriodError::StartAfterEnd`] if `start` is later
    /// than `end`.
    pub fn new(
        id: AccountingPeriodId,
        start: CalendarDate,
        end: CalendarDate,
        status: PeriodStatus,
    ) -> Result<Self, AccountingPeriodError> {
        if start > end {
            return Err(AccountingPeriodError::StartAfterEnd { start, end });
        }
        Ok(Self {
            id,
            start,
            end,
            status,
        })
    }

    #[must_use]
    pub fn id(&self) -> AccountingPeriodId {
        self.id
    }

    #[must_use]
    pub fn start(&self) -> CalendarDate {
        self.start
    }

    #[must_use]
    pub fn end(&self) -> CalendarDate {
        self.end
    }

    #[must_use]
    pub fn status(&self) -> PeriodStatus {
        self.status
    }

    /// Close this period, rejecting new postings dated within it.
    ///
    /// # Errors
    ///
    /// Returns [`AccountingPeriodError::IllegalTransition`] unless the
    /// current status is [`PeriodStatus::Open`].
    pub fn close(mut self) -> Result<Self, AccountingPeriodError> {
        if self.status != PeriodStatus::Open {
            return Err(AccountingPeriodError::IllegalTransition {
                from: self.status,
                to: PeriodStatus::Closed,
            });
        }
        self.status = PeriodStatus::Closed;
        Ok(self)
    }

    /// Reopen this period, allowing new postings dated within it again.
    ///
    /// # Errors
    ///
    /// Returns [`AccountingPeriodError::IllegalTransition`] unless the
    /// current status is [`PeriodStatus::Closed`].
    pub fn reopen(mut self) -> Result<Self, AccountingPeriodError> {
        if self.status != PeriodStatus::Closed {
            return Err(AccountingPeriodError::IllegalTransition {
                from: self.status,
                to: PeriodStatus::Open,
            });
        }
        self.status = PeriodStatus::Open;
        Ok(self)
    }

    /// Verify that this period currently accepts a posting dated `date`.
    ///
    /// # Errors
    ///
    /// Returns [`AccountingPeriodError::DateOutsidePeriod`] if `date` falls
    /// outside `start..=end`, or [`AccountingPeriodError::PeriodClosed`] if
    /// the period's status is [`PeriodStatus::Closed`].
    pub fn validate_posting_date(&self, date: CalendarDate) -> Result<(), AccountingPeriodError> {
        if date < self.start || date > self.end {
            return Err(AccountingPeriodError::DateOutsidePeriod {
                date,
                start: self.start,
                end: self.end,
            });
        }
        if self.status == PeriodStatus::Closed {
            return Err(AccountingPeriodError::PeriodClosed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn constructs_an_ordinary_date() {
        let date = CalendarDate::new(2026, 8, 5).unwrap();
        assert_eq!((date.year(), date.month(), date.day()), (2026, 8, 5));
    }

    #[test]
    fn accepts_leap_day_in_a_leap_year() {
        assert!(CalendarDate::new(2024, 2, 29).is_ok());
    }

    #[test]
    fn rejects_leap_day_in_a_non_leap_year() {
        assert_eq!(
            CalendarDate::new(2023, 2, 29),
            Err(CalendarDateError::DayOutOfRange {
                year: 2023,
                month: 2,
                day: 29
            })
        );
    }

    #[test]
    fn rejects_leap_day_in_a_century_non_leap_year() {
        // 1900 is divisible by 4 and 100 but not 400: not a leap year.
        assert_eq!(
            CalendarDate::new(1900, 2, 29),
            Err(CalendarDateError::DayOutOfRange {
                year: 1900,
                month: 2,
                day: 29
            })
        );
    }

    #[test]
    fn accepts_leap_day_in_a_quadricentennial_year() {
        // 2000 is divisible by 400: it is a leap year.
        assert!(CalendarDate::new(2000, 2, 29).is_ok());
    }

    #[test]
    fn rejects_day_zero() {
        assert_eq!(
            CalendarDate::new(2026, 1, 0),
            Err(CalendarDateError::DayOutOfRange {
                year: 2026,
                month: 1,
                day: 0
            })
        );
    }

    #[test]
    fn rejects_the_31st_of_a_30_day_month() {
        assert_eq!(
            CalendarDate::new(2026, 4, 31),
            Err(CalendarDateError::DayOutOfRange {
                year: 2026,
                month: 4,
                day: 31
            })
        );
    }

    #[test]
    fn accepts_the_31st_of_a_31_day_month() {
        assert!(CalendarDate::new(2026, 1, 31).is_ok());
    }

    #[test]
    fn rejects_month_zero_and_month_thirteen() {
        assert_eq!(
            CalendarDate::new(2026, 0, 1),
            Err(CalendarDateError::MonthOutOfRange { actual: 0 })
        );
        assert_eq!(
            CalendarDate::new(2026, 13, 1),
            Err(CalendarDateError::MonthOutOfRange { actual: 13 })
        );
    }

    #[test]
    fn rejects_year_out_of_range() {
        assert_eq!(
            CalendarDate::new(0, 1, 1),
            Err(CalendarDateError::YearOutOfRange {
                min: 1,
                max: 9999,
                actual: 0
            })
        );
        assert_eq!(
            CalendarDate::new(10000, 1, 1),
            Err(CalendarDateError::YearOutOfRange {
                min: 1,
                max: 9999,
                actual: 10000
            })
        );
    }

    #[test]
    fn accepts_the_year_boundaries() {
        assert!(CalendarDate::new(1, 1, 1).is_ok());
        assert!(CalendarDate::new(9999, 12, 31).is_ok());
    }

    #[test]
    fn constructs_a_period_with_start_before_end() {
        let start = CalendarDate::new(2026, 1, 1).unwrap();
        let end = CalendarDate::new(2026, 1, 31).unwrap();
        let period = AccountingPeriod::new(
            AccountingPeriodId::generate(),
            start,
            end,
            PeriodStatus::Open,
        )
        .unwrap();
        assert_eq!(period.status(), PeriodStatus::Open);
    }

    #[test]
    fn constructs_a_single_day_period() {
        let day = CalendarDate::new(2026, 1, 1).unwrap();
        assert!(
            AccountingPeriod::new(AccountingPeriodId::generate(), day, day, PeriodStatus::Open)
                .is_ok()
        );
    }

    #[test]
    fn rejects_a_period_that_starts_after_it_ends() {
        let start = CalendarDate::new(2026, 2, 1).unwrap();
        let end = CalendarDate::new(2026, 1, 1).unwrap();
        assert_eq!(
            AccountingPeriod::new(
                AccountingPeriodId::generate(),
                start,
                end,
                PeriodStatus::Open
            ),
            Err(AccountingPeriodError::StartAfterEnd { start, end })
        );
    }

    fn open_period() -> AccountingPeriod {
        AccountingPeriod::new(
            AccountingPeriodId::generate(),
            CalendarDate::new(2026, 1, 1).unwrap(),
            CalendarDate::new(2026, 1, 31).unwrap(),
            PeriodStatus::Open,
        )
        .unwrap()
    }

    fn closed_period() -> AccountingPeriod {
        AccountingPeriod::new(
            AccountingPeriodId::generate(),
            CalendarDate::new(2026, 1, 1).unwrap(),
            CalendarDate::new(2026, 1, 31).unwrap(),
            PeriodStatus::Closed,
        )
        .unwrap()
    }

    #[test]
    fn closes_an_open_period() {
        let closed = open_period().close().unwrap();
        assert_eq!(closed.status(), PeriodStatus::Closed);
    }

    #[test]
    fn rejects_closing_an_already_closed_period() {
        assert_eq!(
            closed_period().close(),
            Err(AccountingPeriodError::IllegalTransition {
                from: PeriodStatus::Closed,
                to: PeriodStatus::Closed,
            })
        );
    }

    #[test]
    fn reopens_a_closed_period() {
        let reopened = closed_period().reopen().unwrap();
        assert_eq!(reopened.status(), PeriodStatus::Open);
    }

    #[test]
    fn rejects_reopening_an_already_open_period() {
        assert_eq!(
            open_period().reopen(),
            Err(AccountingPeriodError::IllegalTransition {
                from: PeriodStatus::Open,
                to: PeriodStatus::Open,
            })
        );
    }

    #[test]
    fn accepts_a_posting_date_within_an_open_period() {
        let date = CalendarDate::new(2026, 1, 15).unwrap();
        assert!(open_period().validate_posting_date(date).is_ok());
    }

    #[test]
    fn accepts_posting_dates_at_the_period_boundaries() {
        let period = open_period();
        assert!(period.validate_posting_date(period.start()).is_ok());
        assert!(period.validate_posting_date(period.end()).is_ok());
    }

    #[test]
    fn rejects_a_posting_date_before_the_period_starts() {
        let period = open_period();
        let date = CalendarDate::new(2025, 12, 31).unwrap();
        assert_eq!(
            period.validate_posting_date(date),
            Err(AccountingPeriodError::DateOutsidePeriod {
                date,
                start: period.start(),
                end: period.end(),
            })
        );
    }

    #[test]
    fn rejects_a_posting_date_after_the_period_ends() {
        let period = open_period();
        let date = CalendarDate::new(2026, 2, 1).unwrap();
        assert_eq!(
            period.validate_posting_date(date),
            Err(AccountingPeriodError::DateOutsidePeriod {
                date,
                start: period.start(),
                end: period.end(),
            })
        );
    }

    #[test]
    fn rejects_an_in_range_posting_date_when_the_period_is_closed() {
        let period = closed_period();
        let date = CalendarDate::new(2026, 1, 15).unwrap();
        assert_eq!(
            period.validate_posting_date(date),
            Err(AccountingPeriodError::PeriodClosed)
        );
    }
}
