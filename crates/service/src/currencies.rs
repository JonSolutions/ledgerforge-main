//! Currency creation, lookup, and pagination.

use domain::{Currency, CurrencyCode, CurrencyName};
use persistence::{CurrencyCursor, Page, PageSize};

use crate::{LedgerService, ServiceError};

impl LedgerService {
    /// Validates and persists a new currency definition.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `code` or `name` fail domain
    /// validation, `minor_unit_scale` exceeds the domain limit, or the
    /// repository rejects the write (for example
    /// [`RepositoryError::Conflict`] for a duplicate code).
    pub fn create_currency(
        &self,
        code: &str,
        name: &str,
        minor_unit_scale: u8,
    ) -> Result<Currency, ServiceError> {
        let currency = Currency::new(
            CurrencyCode::parse(code)?,
            CurrencyName::parse(name)?,
            minor_unit_scale,
        )?;
        self.repository.insert_currency(&currency)?;
        Ok(currency)
    }

    /// Loads a currency by its code.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `code` fails domain validation or
    /// the repository has no matching record
    /// ([`RepositoryError::NotFound`]).
    pub fn get_currency(&self, code: &str) -> Result<Currency, ServiceError> {
        let code = CurrencyCode::parse(code)?;
        Ok(self.repository.currency(code)?)
    }

    /// Lists currencies in ascending code order.
    ///
    /// `after` is an opaque cursor returned as a previous page's
    /// `next_cursor`; passing `None` starts from the beginning.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ServiceError`] if `page_size` is zero or exceeds
    /// [`persistence::MAX_PAGE_SIZE`], or the repository read fails.
    pub fn list_currencies(
        &self,
        page_size: usize,
        after: Option<CurrencyCursor>,
    ) -> Result<Page<Currency, CurrencyCursor>, ServiceError> {
        let page_size = PageSize::new(page_size)?;
        Ok(self.repository.currencies(page_size, after)?)
    }
}
