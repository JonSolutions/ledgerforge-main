//! Ledger accounts: validated codes and names, the five fundamental account
//! kinds, and optional parent linkage for account hierarchies.

use crate::ids::AccountId;

/// The maximum length, in characters, of an [`AccountCode`].
const ACCOUNT_CODE_MAX_LEN: usize = 32;

/// The maximum length, in characters, of an [`AccountName`].
const ACCOUNT_NAME_MAX_LEN: usize = 128;

/// The five fundamental account categories of double-entry accounting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Asset,
    Liability,
    Equity,
    Revenue,
    Expense,
}

/// Which side of a ledger entry increases an account's balance, under
/// standard double-entry accounting policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalBalance {
    Debit,
    Credit,
}

impl AccountKind {
    /// The side of a ledger entry that increases a balance of this kind.
    ///
    /// This is a fixed accounting policy, not a per-account setting: assets
    /// and expenses increase with debits; liabilities, equity, and revenue
    /// increase with credits.
    #[must_use]
    pub fn normal_balance(self) -> NormalBalance {
        match self {
            AccountKind::Asset | AccountKind::Expense => NormalBalance::Debit,
            AccountKind::Liability | AccountKind::Equity | AccountKind::Revenue => {
                NormalBalance::Credit
            }
        }
    }
}

/// A validated, bounded, non-empty account code (for example `1010`, `CASH-USD`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountCode(String);

/// Error returned when text cannot be parsed into an [`AccountCode`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountCodeError {
    #[error("account code must not be empty")]
    Empty,
    #[error("account code must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl AccountCode {
    /// Parse a validated account code, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`AccountCodeError::Empty`] if the trimmed input is empty, or
    /// [`AccountCodeError::TooLong`] if it exceeds [`ACCOUNT_CODE_MAX_LEN`]
    /// characters.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, AccountCodeError> {
        let trimmed = input.as_ref().trim();
        if trimmed.is_empty() {
            return Err(AccountCodeError::Empty);
        }
        let length = trimmed.chars().count();
        if length > ACCOUNT_CODE_MAX_LEN {
            return Err(AccountCodeError::TooLong {
                max: ACCOUNT_CODE_MAX_LEN,
                actual: length,
            });
        }
        Ok(Self(trimmed.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A validated, bounded, non-empty display name for an account.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountName(String);

/// Error returned when text cannot be parsed into an [`AccountName`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountNameError {
    #[error("account name must not be empty")]
    Empty,
    #[error("account name must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl AccountName {
    /// Parse a validated account name, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`AccountNameError::Empty`] if the trimmed input is empty, or
    /// [`AccountNameError::TooLong`] if it exceeds [`ACCOUNT_NAME_MAX_LEN`]
    /// characters.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, AccountNameError> {
        let trimmed = input.as_ref().trim();
        if trimmed.is_empty() {
            return Err(AccountNameError::Empty);
        }
        let length = trimmed.chars().count();
        if length > ACCOUNT_NAME_MAX_LEN {
            return Err(AccountNameError::TooLong {
                max: ACCOUNT_NAME_MAX_LEN,
                actual: length,
            });
        }
        Ok(Self(trimmed.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A ledger account: a validated code and display name, its fundamental
/// kind, and an optional parent for account hierarchies (for example, a
/// `1010 Cash` account nested under `1000 Assets`).
///
/// Direct self-parenting is rejected at construction. Detecting longer
/// cycles (an account nested under its own descendant) needs the full
/// ancestor chain, which only a repository can supply once persistence
/// exists; [`Account::would_create_cycle`] is the pure policy function a
/// future repository calls with that chain, keeping this I/O-free crate the
/// single source of truth for what counts as a cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    id: AccountId,
    code: AccountCode,
    name: AccountName,
    kind: AccountKind,
    parent_id: Option<AccountId>,
}

/// Error returned when an [`Account`] cannot be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    #[error("an account cannot be its own parent")]
    SelfParent,
}

impl Account {
    /// Construct an account.
    ///
    /// # Errors
    ///
    /// Returns [`AccountError::SelfParent`] if `parent_id` is `Some(id)`.
    pub fn new(
        id: AccountId,
        code: AccountCode,
        name: AccountName,
        kind: AccountKind,
        parent_id: Option<AccountId>,
    ) -> Result<Self, AccountError> {
        if parent_id == Some(id) {
            return Err(AccountError::SelfParent);
        }
        Ok(Self {
            id,
            code,
            name,
            kind,
            parent_id,
        })
    }

    /// Whether reparenting the account identified by `account_id` under
    /// `proposed_parent_id` would create a cycle in the account hierarchy.
    ///
    /// `proposed_parent_ancestor_chain` must contain `proposed_parent_id`
    /// itself followed by each of its ancestors up to the hierarchy root, in
    /// order. This is a pure policy check: it does not walk the hierarchy
    /// itself, since this crate has no repository to walk it with.
    #[must_use]
    pub fn would_create_cycle(
        account_id: AccountId,
        proposed_parent_id: AccountId,
        proposed_parent_ancestor_chain: &[AccountId],
    ) -> bool {
        account_id == proposed_parent_id || proposed_parent_ancestor_chain.contains(&account_id)
    }

    #[must_use]
    pub fn id(&self) -> AccountId {
        self.id
    }

    #[must_use]
    pub fn code(&self) -> &AccountCode {
        &self.code
    }

    #[must_use]
    pub fn name(&self) -> &AccountName {
        &self.name
    }

    #[must_use]
    pub fn kind(&self) -> AccountKind {
        self.kind
    }

    #[must_use]
    pub fn parent_id(&self) -> Option<AccountId> {
        self.parent_id
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn parses_a_valid_code_and_name() {
        let code = AccountCode::parse("  1010  ").unwrap();
        assert_eq!(code.as_str(), "1010");
        let name = AccountName::parse("  Cash  ").unwrap();
        assert_eq!(name.as_str(), "Cash");
    }

    #[test]
    fn rejects_an_empty_code() {
        assert_eq!(AccountCode::parse("   "), Err(AccountCodeError::Empty));
    }

    #[test]
    fn rejects_an_empty_name() {
        assert_eq!(AccountName::parse(""), Err(AccountNameError::Empty));
    }

    #[test]
    fn rejects_a_code_over_the_length_limit() {
        let too_long = "1".repeat(ACCOUNT_CODE_MAX_LEN + 1);
        assert_eq!(
            AccountCode::parse(&too_long),
            Err(AccountCodeError::TooLong {
                max: ACCOUNT_CODE_MAX_LEN,
                actual: ACCOUNT_CODE_MAX_LEN + 1
            })
        );
    }

    #[test]
    fn accepts_a_code_exactly_at_the_length_limit() {
        let exactly_max = "1".repeat(ACCOUNT_CODE_MAX_LEN);
        assert!(AccountCode::parse(&exactly_max).is_ok());
    }

    #[test]
    fn rejects_a_name_over_the_length_limit() {
        let too_long = "x".repeat(ACCOUNT_NAME_MAX_LEN + 1);
        assert_eq!(
            AccountName::parse(&too_long),
            Err(AccountNameError::TooLong {
                max: ACCOUNT_NAME_MAX_LEN,
                actual: ACCOUNT_NAME_MAX_LEN + 1
            })
        );
    }

    #[test]
    fn constructs_a_root_account_with_no_parent() {
        let account = Account::new(
            AccountId::generate(),
            AccountCode::parse("1000").unwrap(),
            AccountName::parse("Assets").unwrap(),
            AccountKind::Asset,
            None,
        )
        .unwrap();
        assert_eq!(account.kind(), AccountKind::Asset);
        assert_eq!(account.parent_id(), None);
    }

    #[test]
    fn constructs_a_child_account_with_a_parent() {
        let parent_id = AccountId::generate();
        let account = Account::new(
            AccountId::generate(),
            AccountCode::parse("1010").unwrap(),
            AccountName::parse("Cash").unwrap(),
            AccountKind::Asset,
            Some(parent_id),
        )
        .unwrap();
        assert_eq!(account.parent_id(), Some(parent_id));
    }

    #[test]
    fn rejects_an_account_that_is_its_own_parent() {
        let id = AccountId::generate();
        assert_eq!(
            Account::new(
                id,
                AccountCode::parse("1000").unwrap(),
                AccountName::parse("Assets").unwrap(),
                AccountKind::Asset,
                Some(id),
            ),
            Err(AccountError::SelfParent)
        );
    }

    #[test]
    fn would_create_cycle_detects_direct_self_parenting() {
        let id = AccountId::generate();
        assert!(Account::would_create_cycle(id, id, &[]));
    }

    #[test]
    fn would_create_cycle_detects_an_indirect_ancestor_cycle() {
        let grandparent = AccountId::generate();
        let parent = AccountId::generate();
        let proposed_parent = AccountId::generate();
        // grandparent is being reparented under proposed_parent, but
        // proposed_parent's ancestor chain already contains grandparent.
        assert!(Account::would_create_cycle(
            grandparent,
            proposed_parent,
            &[proposed_parent, parent, grandparent],
        ));
    }

    #[test]
    fn would_create_cycle_allows_an_unrelated_reparenting() {
        let account_id = AccountId::generate();
        let proposed_parent = AccountId::generate();
        let unrelated_ancestor = AccountId::generate();
        assert!(!Account::would_create_cycle(
            account_id,
            proposed_parent,
            &[proposed_parent, unrelated_ancestor],
        ));
    }

    #[test]
    fn assets_and_expenses_have_a_debit_normal_balance() {
        assert_eq!(AccountKind::Asset.normal_balance(), NormalBalance::Debit);
        assert_eq!(AccountKind::Expense.normal_balance(), NormalBalance::Debit);
    }

    #[test]
    fn liabilities_equity_and_revenue_have_a_credit_normal_balance() {
        assert_eq!(
            AccountKind::Liability.normal_balance(),
            NormalBalance::Credit
        );
        assert_eq!(AccountKind::Equity.normal_balance(), NormalBalance::Credit);
        assert_eq!(AccountKind::Revenue.normal_balance(), NormalBalance::Credit);
    }
}
