//! Deterministic balance aggregation over posted journal activity.

use domain::{AccountId, CurrencyCode, DebitOrCredit, Money};
use rusqlite::OptionalExtension;

use super::LedgerRepository;
use super::conversions::{parse_direction, parse_id};
use super::error::RepositoryError;
use super::rows::balance_row;

impl LedgerRepository {
    /// Returns one entry per currency `account_id` has posted activity in,
    /// ascending by currency code: the net of debit postings minus credit
    /// postings summed across every `Posted` journal transaction. `Draft`
    /// postings are not yet real and a `Voided` transaction's original
    /// postings are excluded (voiding is a status change, not an automatic
    /// reversing entry), so only `Posted` transactions contribute.
    ///
    /// Returns [`RepositoryError::NotFound`] if no account has `account_id`,
    /// or [`RepositoryError::BalanceOverflow`] if summing a currency's
    /// postings does not fit in an `i64`.
    pub fn account_balance(&self, account_id: AccountId) -> Result<Vec<Money>, RepositoryError> {
        let connection = self.read_connection()?;
        connection
            .query_row(
                "SELECT 1 FROM accounts WHERE id = ?1",
                [account_id.to_string()],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        let mut statement = connection
            .prepare(
                "SELECT p.currency_code, p.direction, p.minor_units \
                 FROM postings p JOIN journal_transactions j ON j.id = p.transaction_id \
                 WHERE p.account_id = ?1 AND j.status = 'posted' \
                 ORDER BY p.currency_code",
            )
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map([account_id.to_string()], balance_row)
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut balances: Vec<Money> = Vec::new();
        for row in rows {
            let (currency_code, direction, minor_units) =
                row.map_err(|_| RepositoryError::ReadFailed)?;
            let currency = CurrencyCode::parse(&currency_code)
                .map_err(|_| RepositoryError::InvalidStoredData)?;
            let direction = parse_direction(&direction)?;
            accumulate_balance(&mut balances, currency, direction, minor_units)?;
        }
        Ok(balances)
    }

    /// Returns the net balance of every account with `Posted` activity in
    /// `currency`, ascending by account id. Every entry's net is debit
    /// postings minus credit postings across `Posted` transactions only (see
    /// [`LedgerRepository::account_balance`]); the entries always sum to
    /// zero because every posted transaction balances within a currency.
    ///
    /// Returns [`RepositoryError::BalanceOverflow`] if summing one account's
    /// postings does not fit in an `i64`. An unused or unregistered currency
    /// simply yields an empty list.
    pub fn trial_balance(
        &self,
        currency: CurrencyCode,
    ) -> Result<Vec<(AccountId, Money)>, RepositoryError> {
        let connection = self.read_connection()?;
        let mut statement = connection
            .prepare(
                "SELECT p.account_id, p.direction, p.minor_units \
                 FROM postings p JOIN journal_transactions j ON j.id = p.transaction_id \
                 WHERE p.currency_code = ?1 AND j.status = 'posted' \
                 ORDER BY p.account_id",
            )
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map([currency.as_str()], balance_row)
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut entries: Vec<(AccountId, Money)> = Vec::new();
        for row in rows {
            let (account_id, direction, minor_units) =
                row.map_err(|_| RepositoryError::ReadFailed)?;
            let account_id = parse_id(&account_id)?;
            let direction = parse_direction(&direction)?;
            match entries.last_mut() {
                Some((last_id, balance)) if *last_id == account_id => {
                    *balance = apply_direction(*balance, direction, minor_units)?;
                }
                _ => {
                    entries.push((
                        account_id,
                        apply_direction(Money::zero(currency), direction, minor_units)?,
                    ));
                }
            }
        }
        Ok(entries)
    }
}

/// Applies one posting's signed effect (debit increases, credit decreases)
/// to a running balance, using checked arithmetic.
fn apply_direction(
    balance: Money,
    direction: DebitOrCredit,
    minor_units: i64,
) -> Result<Money, RepositoryError> {
    let posting_amount = Money::new(balance.currency(), minor_units);
    match direction {
        DebitOrCredit::Debit => balance.checked_add(posting_amount),
        DebitOrCredit::Credit => balance.checked_sub(posting_amount),
    }
    .map_err(|_| RepositoryError::BalanceOverflow)
}

/// Accumulates one posting into `balances`, which is kept in ascending
/// currency-code order matching the caller's query ordering: a new currency
/// starts a new zero-based entry, and a repeated currency accumulates into
/// the last one.
fn accumulate_balance(
    balances: &mut Vec<Money>,
    currency: CurrencyCode,
    direction: DebitOrCredit,
    minor_units: i64,
) -> Result<(), RepositoryError> {
    match balances.last_mut() {
        Some(last) if last.currency() == currency => {
            *last = apply_direction(*last, direction, minor_units)?;
        }
        _ => {
            balances.push(apply_direction(
                Money::zero(currency),
                direction,
                minor_units,
            )?);
        }
    }
    Ok(())
}
