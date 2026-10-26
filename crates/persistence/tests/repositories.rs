#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Barrier};

use configuration::DatabasePath;
use domain::{
    Account, AccountCode, AccountId, AccountKind, AccountName, AccountingPeriod,
    AccountingPeriodId, ActorId, AuditEvent, AuditEventId, CalendarDate, Currency, CurrencyCode,
    CurrencyName, DebitOrCredit, EventSummary, JournalTransaction, JournalTransactionId,
    JournalTransactionStatus, Money, PeriodStatus, Posting, PostingId, Reconciliation,
    ReconciliationId, ReconciliationStatus, Timestamp,
};
use persistence::{
    ClaimantId, ClaimantIdError, ConnectionManager, LedgerRepository, MAX_CLAIMANT_ID_LENGTH,
    MAX_PAGE_SIZE, MAX_POSTINGS_PER_TRANSACTION, PageSize, RepositoryError,
};
use tempfile::TempDir;

fn repository() -> (TempDir, ConnectionManager, LedgerRepository) {
    let directory = TempDir::new().unwrap();
    let path = DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);
    manager.migrate().unwrap();
    let repository = LedgerRepository::new(manager.clone());
    (directory, manager, repository)
}

fn usd() -> Currency {
    Currency::new(
        CurrencyCode::parse("USD").unwrap(),
        CurrencyName::parse("US Dollar").unwrap(),
        2,
    )
    .unwrap()
}

fn account(id: AccountId, code: &str, parent: Option<AccountId>) -> Account {
    Account::new(
        id,
        AccountCode::parse(code).unwrap(),
        AccountName::parse(format!("Account {code}")).unwrap(),
        AccountKind::Asset,
        parent,
    )
    .unwrap()
}

fn journal(debit_account: AccountId, credit_account: AccountId) -> JournalTransaction {
    let code = CurrencyCode::parse("USD").unwrap();
    JournalTransaction::new(
        JournalTransactionId::generate(),
        vec![
            Posting::new(
                PostingId::generate(),
                debit_account,
                DebitOrCredit::Debit,
                Money::new(code, 12_345),
            )
            .unwrap(),
            Posting::new(
                PostingId::generate(),
                credit_account,
                DebitOrCredit::Credit,
                Money::new(code, 12_345),
            )
            .unwrap(),
        ],
        JournalTransactionStatus::Posted,
        CalendarDate::new(2026, 8, 7).unwrap(),
    )
    .unwrap()
}

fn stored_journal(repository: &LedgerRepository) -> JournalTransaction {
    repository.insert_currency(&usd()).unwrap();
    let debit = account(AccountId::generate(), "1010", None);
    let credit = account(AccountId::generate(), "1020", None);
    repository.insert_account(&debit).unwrap();
    repository.insert_account(&credit).unwrap();
    let transaction = journal(debit.id(), credit.id());
    repository.insert_journal_transaction(&transaction).unwrap();
    transaction
}

fn audit_event(id: &str, seconds: u64, summary: &str) -> AuditEvent {
    AuditEvent::new(
        AuditEventId::parse(id).unwrap(),
        Timestamp::from_unix_seconds(seconds).unwrap(),
        ActorId::parse("test-runner").unwrap(),
        EventSummary::parse(summary).unwrap(),
    )
}

#[test]
fn repositories_round_trip_currency_account_and_atomic_journal() {
    let (_directory, _manager, repository) = repository();
    let currency = usd();
    repository.insert_currency(&currency).unwrap();
    assert_eq!(repository.currency(currency.code()).unwrap(), currency);

    let debit = account(AccountId::generate(), "1010", None);
    let credit = account(AccountId::generate(), "1020", Some(debit.id()));
    repository.insert_account(&debit).unwrap();
    repository.insert_account(&credit).unwrap();
    assert_eq!(repository.account(credit.id()).unwrap(), credit);

    let journal = journal(debit.id(), credit.id());
    repository.insert_journal_transaction(&journal).unwrap();
    let loaded = repository.journal_transaction(journal.id()).unwrap();
    assert_eq!(loaded.id(), journal.id());
    assert_eq!(loaded.status(), JournalTransactionStatus::Posted);
    assert_eq!(loaded.occurred_at(), journal.occurred_at());
    assert_eq!(loaded.postings().len(), 2);
    assert!(
        loaded
            .postings()
            .iter()
            .all(|posting| posting.amount().minor_units() == 12_345)
    );
}

#[test]
fn duplicate_records_conflict_and_missing_records_are_typed() {
    let (_directory, _manager, repository) = repository();
    let currency = usd();
    repository.insert_currency(&currency).unwrap();
    assert_eq!(
        repository.insert_currency(&currency),
        Err(RepositoryError::Conflict)
    );
    assert_eq!(
        repository.currency(CurrencyCode::parse("EUR").unwrap()),
        Err(RepositoryError::NotFound)
    );
    assert_eq!(
        repository.account(AccountId::generate()),
        Err(RepositoryError::NotFound)
    );
}

#[test]
fn missing_parent_and_foreign_keys_return_safe_typed_errors() {
    let (_directory, _manager, repository) = repository();
    let orphan = account(AccountId::generate(), "1010", Some(AccountId::generate()));
    assert_eq!(
        repository.insert_account(&orphan),
        Err(RepositoryError::MissingReference)
    );

    repository.insert_currency(&usd()).unwrap();
    let transaction = journal(AccountId::generate(), AccountId::generate());
    assert_eq!(
        repository.insert_journal_transaction(&transaction),
        Err(RepositoryError::MissingReference)
    );
    for rendered in [
        RepositoryError::MissingReference.to_string(),
        format!("{:?}", RepositoryError::WriteFailed),
    ] {
        assert!(!rendered.contains("INSERT"));
        assert!(!rendered.contains("sqlite"));
        assert!(!rendered.contains("ledger.sqlite3"));
    }
}

#[test]
fn failed_posting_insert_rolls_back_the_transaction_header() {
    let (_directory, manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let existing = account(AccountId::generate(), "1010", None);
    repository.insert_account(&existing).unwrap();
    let transaction = journal(existing.id(), AccountId::generate());

    assert_eq!(
        repository.insert_journal_transaction(&transaction),
        Err(RepositoryError::MissingReference)
    );
    assert_eq!(
        repository.journal_transaction(transaction.id()),
        Err(RepositoryError::NotFound)
    );
    let connection = manager.connect().unwrap();
    let count: i64 = connection
        .query_row("SELECT count(*) FROM postings", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn invalid_stored_aggregate_is_rejected_on_load() {
    let (_directory, manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let account_id = AccountId::generate();
    repository
        .insert_account(&account(account_id, "1010", None))
        .unwrap();
    let transaction_id = JournalTransactionId::generate();
    let connection = manager.connect().unwrap();
    connection
        .execute(
            "INSERT INTO journal_transactions(id, status, occurred_at) VALUES (?1, 'draft', '2026-08-07')",
            [transaction_id.to_string()],
        )
        .unwrap();
    for direction in ["debit", "credit"] {
        connection
            .execute(
                "INSERT INTO postings(id, transaction_id, account_id, direction, currency_code, minor_units) VALUES (?1, ?2, ?3, ?4, 'USD', ?5)",
                rusqlite::params![
                    PostingId::generate().to_string(),
                    transaction_id.to_string(),
                    account_id.to_string(),
                    direction,
                    if direction == "debit" { 2 } else { 1 }
                ],
            )
            .unwrap();
    }

    assert_eq!(
        repository.journal_transaction(transaction_id),
        Err(RepositoryError::InvalidStoredData)
    );
}

#[test]
fn posting_limit_accepts_the_boundary_and_rejects_one_over_before_writing() {
    let (_directory, manager, repository) = repository();
    let code = CurrencyCode::parse("USD").unwrap();
    let account_id = AccountId::generate();
    repository.insert_currency(&usd()).unwrap();
    repository
        .insert_account(&account(account_id, "1010", None))
        .unwrap();
    let boundary_postings = (0..MAX_POSTINGS_PER_TRANSACTION)
        .map(|index| {
            Posting::new(
                PostingId::generate(),
                account_id,
                if index % 2 == 0 {
                    DebitOrCredit::Debit
                } else {
                    DebitOrCredit::Credit
                },
                Money::new(code, 1),
            )
            .unwrap()
        })
        .collect();
    let boundary = JournalTransaction::new(
        JournalTransactionId::generate(),
        boundary_postings,
        JournalTransactionStatus::Draft,
        CalendarDate::new(2026, 8, 7).unwrap(),
    )
    .unwrap();
    repository.insert_journal_transaction(&boundary).unwrap();

    let mut postings = Vec::with_capacity(MAX_POSTINGS_PER_TRANSACTION + 1);
    for index in 0..=MAX_POSTINGS_PER_TRANSACTION {
        postings.push(
            Posting::new(
                PostingId::generate(),
                account_id,
                if index % 2 == 0 {
                    DebitOrCredit::Debit
                } else {
                    DebitOrCredit::Credit
                },
                Money::new(code, 1),
            )
            .unwrap(),
        );
    }
    // Make the odd-sized set balance while retaining 1,001 persisted children.
    postings[0] = Posting::new(
        PostingId::generate(),
        account_id,
        DebitOrCredit::Credit,
        Money::new(code, 1),
    )
    .unwrap();
    postings[2] = Posting::new(
        PostingId::generate(),
        account_id,
        DebitOrCredit::Debit,
        Money::new(code, 2),
    )
    .unwrap();
    let transaction = JournalTransaction::new(
        JournalTransactionId::generate(),
        postings,
        JournalTransactionStatus::Draft,
        CalendarDate::new(2026, 8, 7).unwrap(),
    )
    .unwrap();
    assert_eq!(
        repository.insert_journal_transaction(&transaction),
        Err(RepositoryError::TooManyPostings {
            actual: MAX_POSTINGS_PER_TRANSACTION + 1,
            max: MAX_POSTINGS_PER_TRANSACTION
        })
    );
    let connection = manager.connect().unwrap();
    let count: i64 = connection
        .query_row("SELECT count(*) FROM journal_transactions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn audit_events_persist_across_restart_and_paginate_by_timestamp_then_id() {
    let (_directory, manager, repository) = repository();
    let events = [
        audit_event("00000000-0000-0000-0000-000000000003", 11, "third"),
        audit_event("00000000-0000-0000-0000-000000000002", 10, "second"),
        audit_event("00000000-0000-0000-0000-000000000001", 10, "first"),
    ];
    for event in &events {
        repository.insert_audit_event(event).unwrap();
    }
    drop(repository);

    let reopened = LedgerRepository::new(manager);
    assert_eq!(reopened.audit_event(events[0].id()).unwrap(), events[0]);
    let first = reopened
        .audit_events(PageSize::new(2).unwrap(), None)
        .unwrap();
    assert_eq!(
        first.items.iter().map(AuditEvent::id).collect::<Vec<_>>(),
        vec![events[2].id(), events[1].id()]
    );
    let second = reopened
        .audit_events(PageSize::new(2).unwrap(), first.next_cursor)
        .unwrap();
    assert_eq!(second.items, vec![events[0].clone()]);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn journal_history_uses_stable_date_and_identifier_keysets() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let debit = account(AccountId::generate(), "1010", None);
    let credit = account(AccountId::generate(), "1020", None);
    repository.insert_account(&debit).unwrap();
    repository.insert_account(&credit).unwrap();

    let mut expected = Vec::new();
    for id in [
        "00000000-0000-0000-0000-000000000003",
        "00000000-0000-0000-0000-000000000001",
        "00000000-0000-0000-0000-000000000002",
    ] {
        let source = journal(debit.id(), credit.id());
        let value = JournalTransaction::new(
            JournalTransactionId::parse(id).unwrap(),
            source.postings().to_vec(),
            source.status(),
            source.occurred_at(),
        )
        .unwrap();
        repository.insert_journal_transaction(&value).unwrap();
        expected.push(value.id());
    }
    expected.sort();

    let first = repository
        .journal_history(PageSize::new(2).unwrap(), None)
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(JournalTransaction::id)
            .collect::<Vec<_>>(),
        expected[..2]
    );
    let second = repository
        .journal_history(PageSize::new(2).unwrap(), first.next_cursor)
        .unwrap();
    assert_eq!(second.items[0].id(), expected[2]);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn page_size_limits_and_audit_conflicts_are_typed() {
    let (_directory, _manager, repository) = repository();
    assert_eq!(PageSize::new(MAX_PAGE_SIZE).unwrap().get(), MAX_PAGE_SIZE);
    assert_eq!(
        PageSize::new(0),
        Err(RepositoryError::InvalidPageSize {
            actual: 0,
            max: MAX_PAGE_SIZE
        })
    );
    assert_eq!(
        PageSize::new(MAX_PAGE_SIZE + 1),
        Err(RepositoryError::InvalidPageSize {
            actual: MAX_PAGE_SIZE + 1,
            max: MAX_PAGE_SIZE
        })
    );
    let event = audit_event("00000000-0000-0000-0000-000000000001", 0, "created");
    repository.insert_audit_event(&event).unwrap();
    assert_eq!(
        repository.insert_audit_event(&event),
        Err(RepositoryError::Conflict)
    );
    assert_eq!(
        repository.audit_event(AuditEventId::generate()),
        Err(RepositoryError::NotFound)
    );
}

#[test]
fn corrupt_history_and_unavailable_storage_return_sanitized_failures() {
    let (directory, manager, repository) = repository();
    let connection = manager.connect().unwrap();
    connection
        .execute(
            "INSERT INTO audit_events(id, occurred_at_unix_seconds, actor_id, summary) VALUES (?1, -1, 'actor', 'summary')",
            [AuditEventId::generate().to_string()],
        )
        .unwrap();
    drop(connection);
    assert_eq!(
        repository.audit_events(PageSize::new(1).unwrap(), None),
        Err(RepositoryError::InvalidStoredData)
    );

    drop(repository);
    directory.close().unwrap();
    let unavailable = LedgerRepository::new(manager);
    assert_eq!(
        unavailable.audit_events(PageSize::new(1).unwrap(), None),
        Err(RepositoryError::ReadFailed)
    );
    assert_eq!(
        unavailable.currencies(PageSize::new(1).unwrap(), None),
        Err(RepositoryError::ReadFailed)
    );
    assert_eq!(
        unavailable.accounts(PageSize::new(1).unwrap(), None),
        Err(RepositoryError::ReadFailed)
    );
    let event = audit_event("00000000-0000-0000-0000-000000000001", 0, "created");
    assert_eq!(
        unavailable.insert_audit_event(&event),
        Err(RepositoryError::WriteFailed)
    );
    assert_eq!(
        unavailable.claim_journal_transaction(
            JournalTransactionId::generate(),
            ClaimantId::parse("processor").unwrap(),
        ),
        Err(RepositoryError::WriteFailed)
    );
    for rendered in [
        RepositoryError::ReadFailed.to_string(),
        format!("{:?}", RepositoryError::InvalidStoredData),
    ] {
        assert!(!rendered.contains("SELECT"));
        assert!(!rendered.contains("sqlite3"));
    }
}

#[test]
fn journal_claims_are_exclusive_durable_and_owner_released() {
    let (_directory, manager, repository) = repository();
    let transaction = stored_journal(&repository);
    let owner = ClaimantId::parse("processor-a").unwrap();
    let claim = repository
        .claim_journal_transaction(transaction.id(), owner.clone())
        .unwrap();
    assert_eq!(claim.transaction_id(), transaction.id());
    assert_eq!(claim.claimant_id(), &owner);
    let rendered = format!("{claim:?}");
    assert!(rendered.contains("[REDACTED]"));
    assert_eq!(
        repository
            .claim_journal_transaction(transaction.id(), ClaimantId::parse("processor-b").unwrap()),
        Err(RepositoryError::AlreadyClaimed)
    );

    drop(repository);
    let reopened = LedgerRepository::new(manager);
    assert_eq!(
        reopened
            .claim_journal_transaction(transaction.id(), ClaimantId::parse("processor-b").unwrap()),
        Err(RepositoryError::AlreadyClaimed)
    );
    reopened.release_journal_claim(&claim).unwrap();
    reopened
        .claim_journal_transaction(transaction.id(), ClaimantId::parse("processor-b").unwrap())
        .unwrap();
}

#[test]
fn stale_claim_handles_cannot_release_a_replacement_claim() {
    let (_directory, _manager, repository) = repository();
    let transaction = stored_journal(&repository);
    let owner = ClaimantId::parse("processor").unwrap();
    let stale = repository
        .claim_journal_transaction(transaction.id(), owner.clone())
        .unwrap();
    repository.release_journal_claim(&stale).unwrap();
    let replacement = repository
        .claim_journal_transaction(transaction.id(), owner)
        .unwrap();

    assert_eq!(
        repository.release_journal_claim(&stale),
        Err(RepositoryError::ClaimNotOwned)
    );
    repository.release_journal_claim(&replacement).unwrap();
}

#[test]
fn claimant_limits_and_missing_journal_claims_are_typed() {
    let (_directory, _manager, repository) = repository();
    let boundary = "x".repeat(MAX_CLAIMANT_ID_LENGTH);
    assert_eq!(ClaimantId::parse(&boundary).unwrap().as_str(), boundary);
    assert_eq!(ClaimantId::parse(" \t "), Err(ClaimantIdError::Empty));
    assert_eq!(
        ClaimantId::parse("x".repeat(MAX_CLAIMANT_ID_LENGTH + 1)),
        Err(ClaimantIdError::TooLong {
            actual: MAX_CLAIMANT_ID_LENGTH + 1,
            max: MAX_CLAIMANT_ID_LENGTH,
        })
    );
    assert_eq!(
        repository.claim_journal_transaction(
            JournalTransactionId::generate(),
            ClaimantId::parse("processor").unwrap(),
        ),
        Err(RepositoryError::MissingReference)
    );
}

#[test]
fn concurrent_connections_allow_exactly_one_claim_owner() {
    let (_directory, _manager, repository) = repository();
    let transaction = stored_journal(&repository);
    let transaction_id = transaction.id();
    let competitors = 8;
    let barrier = Arc::new(Barrier::new(competitors));
    let mut threads = Vec::new();
    for index in 0..competitors {
        let repository = repository.clone();
        let barrier = Arc::clone(&barrier);
        threads.push(std::thread::spawn(move || {
            let claimant = ClaimantId::parse(format!("processor-{index}")).unwrap();
            barrier.wait();
            repository.claim_journal_transaction(transaction_id, claimant)
        }));
    }
    let results = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| **result == Err(RepositoryError::AlreadyClaimed))
            .count(),
        competitors - 1
    );
}

fn accounting_period(id: AccountingPeriodId, status: PeriodStatus) -> AccountingPeriod {
    AccountingPeriod::new(
        id,
        CalendarDate::new(2026, 1, 1).unwrap(),
        CalendarDate::new(2026, 1, 31).unwrap(),
        status,
    )
    .unwrap()
}

fn reconciliation(
    id: ReconciliationId,
    account_id: AccountId,
    status: ReconciliationStatus,
) -> Reconciliation {
    Reconciliation::new(
        id,
        account_id,
        Money::new(CurrencyCode::parse("USD").unwrap(), 10_000),
        CalendarDate::new(2026, 1, 31).unwrap(),
        status,
    )
}

#[test]
fn accounting_periods_round_trip_and_transition() {
    let (_directory, _manager, repository) = repository();
    let id = AccountingPeriodId::generate();
    let period = accounting_period(id, PeriodStatus::Open);
    repository.insert_accounting_period(&period).unwrap();
    assert_eq!(repository.accounting_period(id).unwrap(), period);

    repository
        .transition_accounting_period_status(id, PeriodStatus::Open, PeriodStatus::Closed)
        .unwrap();
    assert_eq!(
        repository.accounting_period(id).unwrap().status(),
        PeriodStatus::Closed
    );
}

#[test]
fn accounting_period_transition_conflicts_when_status_no_longer_matches() {
    let (_directory, _manager, repository) = repository();
    let id = AccountingPeriodId::generate();
    repository
        .insert_accounting_period(&accounting_period(id, PeriodStatus::Open))
        .unwrap();
    repository
        .transition_accounting_period_status(id, PeriodStatus::Open, PeriodStatus::Closed)
        .unwrap();
    assert_eq!(
        repository.transition_accounting_period_status(
            id,
            PeriodStatus::Open,
            PeriodStatus::Closed
        ),
        Err(RepositoryError::Conflict)
    );
    assert_eq!(
        repository.transition_accounting_period_status(
            AccountingPeriodId::generate(),
            PeriodStatus::Open,
            PeriodStatus::Closed
        ),
        Err(RepositoryError::Conflict)
    );
}

#[test]
fn duplicate_accounting_period_id_conflicts_and_missing_period_is_not_found() {
    let (_directory, _manager, repository) = repository();
    let id = AccountingPeriodId::generate();
    let period = accounting_period(id, PeriodStatus::Open);
    repository.insert_accounting_period(&period).unwrap();
    assert_eq!(
        repository.insert_accounting_period(&period),
        Err(RepositoryError::Conflict)
    );
    assert_eq!(
        repository.accounting_period(AccountingPeriodId::generate()),
        Err(RepositoryError::NotFound)
    );
}

#[test]
fn reconciliations_round_trip_and_transition() {
    let (_directory, _manager, repository) = repository();
    let account_id = AccountId::generate();
    repository
        .insert_account(&account(account_id, "1010", None))
        .unwrap();
    repository.insert_currency(&usd()).unwrap();

    let id = ReconciliationId::generate();
    let record = reconciliation(id, account_id, ReconciliationStatus::Pending);
    repository.insert_reconciliation(&record).unwrap();
    assert_eq!(repository.reconciliation(id).unwrap(), record);

    repository
        .transition_reconciliation_status(
            id,
            ReconciliationStatus::Pending,
            ReconciliationStatus::Matched,
        )
        .unwrap();
    assert_eq!(
        repository.reconciliation(id).unwrap().status(),
        ReconciliationStatus::Matched
    );
}

#[test]
fn reconciliation_transition_conflicts_when_status_no_longer_matches() {
    let (_directory, _manager, repository) = repository();
    let account_id = AccountId::generate();
    repository
        .insert_account(&account(account_id, "1010", None))
        .unwrap();
    repository.insert_currency(&usd()).unwrap();
    let id = ReconciliationId::generate();
    repository
        .insert_reconciliation(&reconciliation(
            id,
            account_id,
            ReconciliationStatus::Pending,
        ))
        .unwrap();
    repository
        .transition_reconciliation_status(
            id,
            ReconciliationStatus::Pending,
            ReconciliationStatus::Discrepancy,
        )
        .unwrap();
    assert_eq!(
        repository.transition_reconciliation_status(
            id,
            ReconciliationStatus::Pending,
            ReconciliationStatus::Matched
        ),
        Err(RepositoryError::Conflict)
    );
}

#[test]
fn reconciliation_insert_rejects_missing_account_and_currency_references() {
    let (_directory, _manager, repository) = repository();
    assert_eq!(
        repository.insert_reconciliation(&reconciliation(
            ReconciliationId::generate(),
            AccountId::generate(),
            ReconciliationStatus::Pending
        )),
        Err(RepositoryError::MissingReference)
    );
    assert_eq!(
        repository.reconciliation(ReconciliationId::generate()),
        Err(RepositoryError::NotFound)
    );
}

#[test]
fn journal_transaction_lifecycle_transitions_and_conflicts() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let debit = account(AccountId::generate(), "1010", None);
    let credit = account(AccountId::generate(), "1020", None);
    repository.insert_account(&debit).unwrap();
    repository.insert_account(&credit).unwrap();
    let draft = JournalTransaction::new(
        JournalTransactionId::generate(),
        vec![
            Posting::new(
                PostingId::generate(),
                debit.id(),
                DebitOrCredit::Debit,
                Money::new(CurrencyCode::parse("USD").unwrap(), 500),
            )
            .unwrap(),
            Posting::new(
                PostingId::generate(),
                credit.id(),
                DebitOrCredit::Credit,
                Money::new(CurrencyCode::parse("USD").unwrap(), 500),
            )
            .unwrap(),
        ],
        JournalTransactionStatus::Draft,
        CalendarDate::new(2026, 8, 7).unwrap(),
    )
    .unwrap();
    repository.insert_journal_transaction(&draft).unwrap();

    repository
        .transition_journal_transaction_status(
            draft.id(),
            JournalTransactionStatus::Draft,
            JournalTransactionStatus::Posted,
        )
        .unwrap();
    assert_eq!(
        repository.journal_transaction(draft.id()).unwrap().status(),
        JournalTransactionStatus::Posted
    );
    assert_eq!(
        repository.transition_journal_transaction_status(
            draft.id(),
            JournalTransactionStatus::Draft,
            JournalTransactionStatus::Posted
        ),
        Err(RepositoryError::Conflict)
    );

    repository
        .transition_journal_transaction_status(
            draft.id(),
            JournalTransactionStatus::Posted,
            JournalTransactionStatus::Voided,
        )
        .unwrap();
    assert_eq!(
        repository.journal_transaction(draft.id()).unwrap().status(),
        JournalTransactionStatus::Voided
    );
}

// --- Account balance and trial balance ---

fn currency(code: &str) -> Currency {
    Currency::new(
        CurrencyCode::parse(code).unwrap(),
        CurrencyName::parse(format!("Currency {code}")).unwrap(),
        2,
    )
    .unwrap()
}

fn posting_in(
    account: AccountId,
    direction: DebitOrCredit,
    code: &str,
    minor_units: i64,
) -> Posting {
    Posting::new(
        PostingId::generate(),
        account,
        direction,
        Money::new(CurrencyCode::parse(code).unwrap(), minor_units),
    )
    .unwrap()
}

fn transaction_with(
    postings: Vec<Posting>,
    status: JournalTransactionStatus,
) -> JournalTransaction {
    JournalTransaction::new(
        JournalTransactionId::generate(),
        postings,
        status,
        CalendarDate::new(2026, 8, 11).unwrap(),
    )
    .unwrap()
}

#[test]
fn account_balance_sums_posted_postings_across_currencies_ascending_by_code() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&currency("EUR")).unwrap();
    repository.insert_currency(&currency("USD")).unwrap();
    let debit_account = account(AccountId::generate(), "1010", None);
    let credit_account = account(AccountId::generate(), "4000", None);
    repository.insert_account(&debit_account).unwrap();
    repository.insert_account(&credit_account).unwrap();

    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "USD", 500),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "USD", 500),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();
    // A second, posted USD transaction that credits the debit account
    // reduces its net USD balance.
    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(credit_account.id(), DebitOrCredit::Debit, "USD", 200),
                posting_in(debit_account.id(), DebitOrCredit::Credit, "USD", 200),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();
    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "EUR", 300),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "EUR", 300),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();

    let balances = repository.account_balance(debit_account.id()).unwrap();
    assert_eq!(
        balances,
        vec![
            Money::new(CurrencyCode::parse("EUR").unwrap(), 300),
            Money::new(CurrencyCode::parse("USD").unwrap(), 300),
        ]
    );
}

#[test]
fn account_balance_excludes_draft_and_voided_transactions() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let debit_account = account(AccountId::generate(), "1010", None);
    let credit_account = account(AccountId::generate(), "4000", None);
    repository.insert_account(&debit_account).unwrap();
    repository.insert_account(&credit_account).unwrap();

    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "USD", 500),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "USD", 500),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();
    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "USD", 9_000),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "USD", 9_000),
            ],
            JournalTransactionStatus::Draft,
        ))
        .unwrap();
    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "USD", 7_000),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "USD", 7_000),
            ],
            JournalTransactionStatus::Voided,
        ))
        .unwrap();

    assert_eq!(
        repository.account_balance(debit_account.id()).unwrap(),
        vec![Money::new(CurrencyCode::parse("USD").unwrap(), 500)]
    );
}

#[test]
fn account_balance_reports_no_currencies_for_an_account_with_no_posted_activity() {
    let (_directory, _manager, repository) = repository();
    let debit_account = account(AccountId::generate(), "1010", None);
    repository.insert_account(&debit_account).unwrap();
    assert_eq!(
        repository.account_balance(debit_account.id()).unwrap(),
        Vec::new()
    );
}

#[test]
fn account_balance_reports_not_found_for_an_unknown_account() {
    let (_directory, _manager, repository) = repository();
    assert_eq!(
        repository.account_balance(AccountId::generate()),
        Err(RepositoryError::NotFound)
    );
}

#[test]
fn account_balance_overflow_is_typed() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let debit_account = account(AccountId::generate(), "1010", None);
    let credit_account = account(AccountId::generate(), "4000", None);
    repository.insert_account(&debit_account).unwrap();
    repository.insert_account(&credit_account).unwrap();

    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(
                    debit_account.id(),
                    DebitOrCredit::Debit,
                    "USD",
                    i64::MAX - 1,
                ),
                posting_in(
                    credit_account.id(),
                    DebitOrCredit::Credit,
                    "USD",
                    i64::MAX - 1,
                ),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();
    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(debit_account.id(), DebitOrCredit::Debit, "USD", 2),
                posting_in(credit_account.id(), DebitOrCredit::Credit, "USD", 2),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();

    assert_eq!(
        repository.account_balance(debit_account.id()),
        Err(RepositoryError::BalanceOverflow)
    );
}

#[test]
fn trial_balance_nets_to_zero_in_ascending_account_order() {
    let (_directory, _manager, repository) = repository();
    repository.insert_currency(&usd()).unwrap();
    let accounts: Vec<Account> = [
        "00000000-0000-0000-0000-000000000001",
        "00000000-0000-0000-0000-000000000002",
        "00000000-0000-0000-0000-000000000003",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, id)| account(AccountId::parse(id).unwrap(), &format!("100{index}"), None))
    .collect();
    for entry in &accounts {
        repository.insert_account(entry).unwrap();
    }

    repository
        .insert_journal_transaction(&transaction_with(
            vec![
                posting_in(accounts[0].id(), DebitOrCredit::Debit, "USD", 700),
                posting_in(accounts[1].id(), DebitOrCredit::Debit, "USD", 300),
                posting_in(accounts[2].id(), DebitOrCredit::Credit, "USD", 1_000),
            ],
            JournalTransactionStatus::Posted,
        ))
        .unwrap();

    let usd = CurrencyCode::parse("USD").unwrap();
    let trial_balance = repository.trial_balance(usd).unwrap();
    assert_eq!(
        trial_balance,
        vec![
            (accounts[0].id(), Money::new(usd, 700)),
            (accounts[1].id(), Money::new(usd, 300)),
            (accounts[2].id(), Money::new(usd, -1_000)),
        ]
    );
    let total: i64 = trial_balance
        .iter()
        .map(|(_, balance)| balance.minor_units())
        .sum();
    assert_eq!(total, 0);
}

#[test]
fn trial_balance_is_empty_for_a_currency_with_no_posted_activity() {
    let (_directory, _manager, repository) = repository();
    let eur = CurrencyCode::parse("EUR").unwrap();
    assert_eq!(repository.trial_balance(eur).unwrap(), Vec::new());
}

#[test]
fn currencies_paginate_in_ascending_code_order() {
    let (_directory, _manager, repository) = repository();
    for code in ["USD", "EUR", "AUD"] {
        repository.insert_currency(&currency(code)).unwrap();
    }

    let first = repository
        .currencies(PageSize::new(2).unwrap(), None)
        .unwrap();
    assert_eq!(
        first.items.iter().map(Currency::code).collect::<Vec<_>>(),
        vec![
            CurrencyCode::parse("AUD").unwrap(),
            CurrencyCode::parse("EUR").unwrap()
        ]
    );
    assert!(first.next_cursor.is_some());

    let second = repository
        .currencies(PageSize::new(2).unwrap(), first.next_cursor)
        .unwrap();
    assert_eq!(
        second.items.iter().map(Currency::code).collect::<Vec<_>>(),
        vec![CurrencyCode::parse("USD").unwrap()]
    );
    assert_eq!(second.next_cursor, None);
}

#[test]
fn currencies_page_is_empty_when_no_currency_is_registered() {
    let (_directory, _manager, repository) = repository();
    let page = repository
        .currencies(PageSize::new(MAX_PAGE_SIZE).unwrap(), None)
        .unwrap();
    assert_eq!(page.items, Vec::new());
    assert_eq!(page.next_cursor, None);
}

#[test]
fn accounts_paginate_in_ascending_code_order() {
    let (_directory, _manager, repository) = repository();
    for (id, code) in [
        ("00000000-0000-0000-0000-000000000001", "3000"),
        ("00000000-0000-0000-0000-000000000002", "1000"),
        ("00000000-0000-0000-0000-000000000003", "2000"),
    ] {
        repository
            .insert_account(&account(AccountId::parse(id).unwrap(), code, None))
            .unwrap();
    }

    let first = repository
        .accounts(PageSize::new(2).unwrap(), None)
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|entry| entry.code().as_str())
            .collect::<Vec<_>>(),
        vec!["1000", "2000"]
    );
    assert!(first.next_cursor.is_some());

    let second = repository
        .accounts(PageSize::new(2).unwrap(), first.next_cursor)
        .unwrap();
    assert_eq!(
        second
            .items
            .iter()
            .map(|entry| entry.code().as_str())
            .collect::<Vec<_>>(),
        vec!["3000"]
    );
    assert_eq!(second.next_cursor, None);
}

#[test]
fn accounts_page_is_empty_when_no_account_exists() {
    let (_directory, _manager, repository) = repository();
    let page = repository
        .accounts(PageSize::new(MAX_PAGE_SIZE).unwrap(), None)
        .unwrap();
    assert_eq!(page.items, Vec::new());
    assert_eq!(page.next_cursor, None);
}
