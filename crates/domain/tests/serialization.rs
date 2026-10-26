#![allow(clippy::unwrap_used)]

use domain::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const ID1: &str = "550e8400-e29b-41d4-a716-446655440001";
const ID2: &str = "550e8400-e29b-41d4-a716-446655440002";
const ID3: &str = "550e8400-e29b-41d4-a716-446655440003";

fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(serde_json::from_str::<T>(&json).unwrap(), *value);
}

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}

fn posting(id: &str, account: &str, direction: DebitOrCredit, amount: i64) -> Posting {
    Posting::new(
        PostingId::parse(id).unwrap(),
        AccountId::parse(account).unwrap(),
        direction,
        Money::new(usd(), amount),
    )
    .unwrap()
}

#[test]
fn canonical_scalars_and_enums_are_human_readable() {
    assert_eq!(
        serde_json::to_value(AccountId::parse(ID1).unwrap()).unwrap(),
        json!(ID1)
    );
    assert_eq!(serde_json::to_value(usd()).unwrap(), json!("USD"));
    assert_eq!(
        serde_json::to_value(CalendarDate::new(2026, 8, 5).unwrap()).unwrap(),
        json!("2026-08-05")
    );
    assert_eq!(
        serde_json::to_value(DebitOrCredit::Credit).unwrap(),
        json!("credit")
    );
    assert_eq!(
        serde_json::to_value(NormalBalance::Debit).unwrap(),
        json!("debit")
    );
}

#[test]
fn all_primary_entities_round_trip_without_losing_state() {
    let account = Account::new(
        AccountId::parse(ID1).unwrap(),
        AccountCode::parse("1010").unwrap(),
        AccountName::parse("Cash").unwrap(),
        AccountKind::Asset,
        Some(AccountId::parse(ID2).unwrap()),
    )
    .unwrap();
    let currency = Currency::new(usd(), CurrencyName::parse("US Dollar").unwrap(), 2).unwrap();
    let debit = posting(ID1, ID2, DebitOrCredit::Debit, 500);
    let credit = posting(ID2, ID3, DebitOrCredit::Credit, 500);
    let transaction = JournalTransaction::new(
        JournalTransactionId::parse(ID3).unwrap(),
        vec![debit.clone(), credit],
        JournalTransactionStatus::Posted,
        CalendarDate::new(2026, 8, 5).unwrap(),
    )
    .unwrap();
    let period = AccountingPeriod::new(
        AccountingPeriodId::parse(ID1).unwrap(),
        CalendarDate::new(2026, 1, 1).unwrap(),
        CalendarDate::new(2026, 12, 31).unwrap(),
        PeriodStatus::Closed,
    )
    .unwrap();
    let reconciliation = Reconciliation::new(
        ReconciliationId::parse(ID2).unwrap(),
        AccountId::parse(ID1).unwrap(),
        Money::new(usd(), -500),
        CalendarDate::new(2026, 8, 5).unwrap(),
        ReconciliationStatus::Discrepancy,
    );
    let audit = AuditEvent::new(
        AuditEventId::parse(ID3).unwrap(),
        Timestamp::from_unix_seconds(253_402_300_799).unwrap(),
        ActorId::parse("user-42").unwrap(),
        EventSummary::parse("posted transaction").unwrap(),
    );

    round_trip(&account);
    round_trip(&currency);
    round_trip(&Money::new(usd(), i64::MIN));
    round_trip(&debit);
    round_trip(&transaction);
    round_trip(&period);
    round_trip(&reconciliation);
    round_trip(&audit);
}

fn rejects<T: DeserializeOwned + std::fmt::Debug>(value: Value, expected: &str) {
    let error = serde_json::from_value::<T>(value).unwrap_err().to_string();
    assert!(
        error.contains(expected),
        "expected {error:?} to contain {expected:?}"
    );
}

#[test]
fn malformed_and_out_of_range_scalar_payloads_are_rejected() {
    rejects::<AccountId>(json!("not-a-uuid"), "not a valid UUID");
    rejects::<AccountId>(json!("00000000-0000-0000-0000-000000000000"), "nil UUID");
    rejects::<CurrencyCode>(json!("usd"), "uppercase ASCII");
    rejects::<AccountCode>(json!("x".repeat(33)), "at most 32 characters");
    rejects::<ActorId>(json!("x".repeat(129)), "at most 128 characters");
    rejects::<EventSummary>(json!("x".repeat(513)), "at most 512 characters");
    rejects::<CalendarDate>(json!("2023-02-29"), "not valid");
    rejects::<CalendarDate>(json!("2026-8-05"), "YYYY-MM-DD");
    rejects::<Timestamp>(json!(253_402_300_800_u64), "exceeds the maximum");
    rejects::<PeriodStatus>(json!("OPEN"), "unknown variant");
}

#[test]
fn entity_deserialization_reenforces_constructor_invariants() {
    rejects::<Currency>(
        json!({"code":"USD", "name":"US Dollar", "minor_unit_scale":7}),
        "at most 6",
    );
    rejects::<Posting>(
        json!({"id":ID1, "account_id":ID2, "direction":"debit", "amount":{"currency":"USD", "minor_units":0}}),
        "strictly positive",
    );
    rejects::<Account>(
        json!({"id":ID1, "code":"1000", "name":"Assets", "kind":"asset", "parent_id":ID1}),
        "own parent",
    );
    rejects::<AccountingPeriod>(
        json!({"id":ID1, "start":"2026-12-31", "end":"2026-01-01", "status":"open"}),
        "must not be after",
    );
}

#[test]
fn transaction_payloads_cannot_bypass_size_or_balance_invariants() {
    let one_posting = json!({
        "id": ID1,
        "postings": [{"id":ID2, "account_id":ID3, "direction":"debit", "amount":{"currency":"USD", "minor_units":500}}],
        "status": "draft",
        "occurred_at": "2026-08-05"
    });
    rejects::<JournalTransaction>(one_posting, "at least 2 postings");

    let unbalanced = json!({
        "id": ID1,
        "postings": [
            {"id":ID1, "account_id":ID2, "direction":"debit", "amount":{"currency":"USD", "minor_units":500}},
            {"id":ID2, "account_id":ID3, "direction":"credit", "amount":{"currency":"USD", "minor_units":499}}
        ],
        "status": "posted",
        "occurred_at": "2026-08-05"
    });
    rejects::<JournalTransaction>(unbalanced, "do not balance");
}

#[test]
fn unknown_entity_fields_fail_instead_of_being_silently_ignored() {
    rejects::<Money>(
        json!({"currency":"USD", "minor_units":100, "floating_amount":1.0}),
        "unknown field",
    );
}
