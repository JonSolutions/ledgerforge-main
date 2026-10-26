//! Raw service-layer inputs validated before persistence.

use domain::DebitOrCredit;

/// One posting leg supplied to [`LedgerService::post_journal_transaction`]
/// before its fields are parsed into validated domain types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PostingInput {
    pub id: String,
    pub account_id: String,
    pub direction: DebitOrCredit,
    pub currency_code: String,
    pub minor_units: i64,
}
