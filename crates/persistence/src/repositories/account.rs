//! Account storage, hierarchy validation, and deterministic ordered listing.

use domain::{Account, AccountId};
use rusqlite::{Connection, OptionalExtension, params};

use super::LedgerRepository;
use super::conversions::{account_kind, parse_id};
use super::error::{RepositoryError, classify_write};
use super::pagination::{AccountCursor, Page, PageSize, fetch_limit, into_page};
use super::rows::{account_from_row, account_row};

impl LedgerRepository {
    /// Inserts an account after checking the complete persisted parent chain.
    pub fn insert_account(&self, account: &Account) -> Result<(), RepositoryError> {
        let connection = self.write_connection()?;
        if let Some(parent) = account.parent_id() {
            let ancestors = ancestor_chain(&connection, parent)?;
            if Account::would_create_cycle(account.id(), parent, &ancestors) {
                return Err(RepositoryError::AccountHierarchyCycle);
            }
        }
        connection
            .execute(
                "INSERT INTO accounts(id, code, name, kind, parent_id) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    account.id().to_string(),
                    account.code().as_str(),
                    account.name().as_str(),
                    account_kind(account.kind()),
                    account.parent_id().map(|id| id.to_string())
                ],
            )
            .map(|_| ())
            .map_err(classify_write)
    }

    /// Loads an account by id.
    pub fn account(&self, id: AccountId) -> Result<Account, RepositoryError> {
        let connection = self.read_connection()?;
        let row = connection
            .query_row(
                "SELECT id, code, name, kind, parent_id FROM accounts WHERE id = ?1",
                [id.to_string()],
                account_row,
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::NotFound)?;
        account_from_row(row)
    }

    /// Lists accounts in ascending `code` order.
    pub fn accounts(
        &self,
        page_size: PageSize,
        after: Option<AccountCursor>,
    ) -> Result<Page<Account, AccountCursor>, RepositoryError> {
        let connection = self.read_connection()?;
        let limit = fetch_limit(page_size);
        let code = after
            .map(|cursor| cursor.code().as_str().to_owned())
            .unwrap_or_default();
        let mut statement = connection
            .prepare(
                "SELECT id, code, name, kind, parent_id FROM accounts WHERE code > ?1 ORDER BY code LIMIT ?2",
            )
            .map_err(|_| RepositoryError::ReadFailed)?;
        let rows = statement
            .query_map(params![code, limit], account_row)
            .map_err(|_| RepositoryError::ReadFailed)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(account_from_row(
                row.map_err(|_| RepositoryError::ReadFailed)?,
            )?);
        }
        into_page(items, page_size, |last| {
            AccountCursor::new(last.code().clone())
        })
    }
}

/// Walks the persisted parent chain upward, rejecting a cycle already stored
/// and a parent that no longer exists.
fn ancestor_chain(
    connection: &Connection,
    parent: AccountId,
) -> Result<Vec<AccountId>, RepositoryError> {
    let mut chain = Vec::new();
    let mut current = Some(parent);
    while let Some(id) = current {
        if chain.contains(&id) {
            return Err(RepositoryError::AccountHierarchyCycle);
        }
        chain.push(id);
        current = connection
            .query_row(
                "SELECT parent_id FROM accounts WHERE id = ?1",
                [id.to_string()],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|_| RepositoryError::ReadFailed)?
            .ok_or(RepositoryError::MissingReference)?
            .as_deref()
            .map(parse_id)
            .transpose()?;
    }
    Ok(chain)
}
