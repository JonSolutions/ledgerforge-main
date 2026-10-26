//! Account creation, lookup, and pagination.

use domain::{Account, AccountCode, AccountId, AccountKind, AccountName};
use persistence::{AccountCursor, Page, PageSize};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Validates and persists a new account.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id`, `code`, `name`, or
    /// `parent_id` fail domain validation, the account would be its own
    /// parent ([`AccountError::SelfParent`]), or the repository rejects the
    /// write, including a missing parent
    /// ([`RepositoryError::MissingReference`]), a hierarchy cycle
    /// ([`RepositoryError::AccountHierarchyCycle`]), or a duplicate id or
    /// code ([`RepositoryError::Conflict`]).
    pub fn create_account(
        &self,
        id: &str,
        code: &str,
        name: &str,
        kind: AccountKind,
        parent_id: Option<&str>,
    ) -> Result<Account, ServiceError> {
        let parent_id = parent_id.map(AccountId::parse).transpose()?;
        let account = Account::new(
            AccountId::parse(id)?,
            AccountCode::parse(code)?,
            AccountName::parse(name)?,
            kind,
            parent_id,
        )?;
        self.repository.insert_account(&account)?;
        Ok(account)
    }

    /// Loads an account by id.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `id` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_account(&self, id: &str) -> Result<Account, ServiceError> {
        let id = AccountId::parse(id)?;
        Ok(self.repository.account(id)?)
    }

    /// Lists accounts in ascending code order.
    ///
    /// `after` is an opaque cursor returned as a previous page's
    /// `next_cursor`; passing `None` starts from the beginning.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `page_size` is zero or exceeds
    /// [`persistence::MAX_PAGE_SIZE`], or the repository read fails.
    pub fn list_accounts(
        &self,
        page_size: usize,
        after: Option<AccountCursor>,
    ) -> Result<Page<Account, AccountCursor>, ServiceError> {
        let page_size = PageSize::new(page_size)?;
        Ok(self.repository.accounts(page_size, after)?)
    }
}
