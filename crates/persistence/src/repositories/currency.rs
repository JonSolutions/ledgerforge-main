//! Currency definition storage and deterministic ordered listing.

use domain::{Currency, CurrencyCode};
use rusqlite::{OptionalExtension, params};

use super::LedgerRepository;
use super::error::{RepositoryError, classify_write};
use super::pagination::{CurrencyCursor, Page, PageSize, fetch_limit, into_page};
use super::rows::{currency_from_row, currency_row};

impl LedgerRepository {
    /// Inserts an immutable currency definition.
    pub fn insert_currency(&self, currency: &Currency) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        connection
            .execute(
                "INSERT INTO currencies(code, name, minor_unit_scale) VALUES (?1, ?2, ?3)",
                params![
                    currency.code().as_str(),
                    currency.name().as_str(),
                    currency.minor_unit_scale()
                ],
            )
            .map(|_| ())
            .map_err(classify_write)
    }

    /// Loads a currency by its strongly typed code.
    pub fn currency(&self, code: CurrencyCode) -> Result<Currency, RepositoryError> {
        let connection = self.read_connection()?;
        let row = connection
            .query_row(
                "SELECT code, name, minor_unit_scale FROM currencies WHERE code = ?1",
                [code.as_str()],
                currency_row,
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        currency_from_row(row)
    }

    /// Lists currencies in ascending `code` order.
    pub fn currencies(
        &self,
        page_size: PageSize,
        after: Option<CurrencyCursor>,
    ) -> Result<Page<Currency, CurrencyCursor>, RepositoryError> {
        let connection = self.read_connection()?;
        let limit = fetch_limit(page_size);
        let code = after
            .map(|cursor| cursor.code().as_str().to_owned())
            .unwrap_or_default();
        let mut statement = connection
            .prepare(
                "SELECT code, name, minor_unit_scale FROM currencies WHERE code > ?1 ORDER BY code LIMIT ?2",
            )
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map(params![code, limit], currency_row)
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(currency_from_row(
                row.map_err(|_| RepositoryError::ReadFailed)?,
            )?);
        }
        into_page(items, page_size, |last| CurrencyCursor::new(last.code()))
    }
}
