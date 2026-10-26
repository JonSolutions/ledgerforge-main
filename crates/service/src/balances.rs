//! Account-balance and trial-balance read models.

use domain::{AccountId, CurrencyCode, Money};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Returns one entry per currency `account_id` has `Posted` activity in,
    /// ascending by currency code: debit postings minus credit postings.
    /// `Draft` and `Voided` transactions do not contribute (see
    /// [`persistence::LedgerRepository::account_balance`]).
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `account_id` fails domain
    /// validation, the repository has no matching account
    /// ([`RepositoryError::NotFound`]), or summing a currency's postings
    /// overflows ([`RepositoryError::BalanceOverflow`]).
    pub fn account_balance(&self, account_id: &str) -> Result<Vec<Money>, ServiceError> {
        let account_id = AccountId::parse(account_id)?;
        Ok(self.repository.account_balance(account_id)?)
    }

    /// Returns the net balance of every account with `Posted` activity in
    /// `currency_code`, ascending by account id. The balances always sum to
    /// zero because every posted transaction balances within a currency (see
    /// [`persistence::LedgerRepository::trial_balance`]).
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `currency_code` fails domain
    /// validation, or summing one account's postings overflows
    /// ([`RepositoryError::BalanceOverflow`]).
    pub fn trial_balance(
        &self,
        currency_code: &str,
    ) -> Result<Vec<(AccountId, Money)>, ServiceError> {
        let currency = CurrencyCode::parse(currency_code)?;
        Ok(self.repository.trial_balance(currency)?)
    }
}
