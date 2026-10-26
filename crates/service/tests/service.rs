#![allow(clippy::unwrap_used)]

use configuration::DatabasePath;
use domain::{
    AccountError, AccountId, AccountKind, AccountingPeriodError, AccountingPeriodId, ActorIdError,
    AuditEventId, CalendarDateError, CurrencyCode, CurrencyCodeError, DebitOrCredit,
    EventSummaryError, IdError, JournalTransactionError, JournalTransactionId,
    JournalTransactionStatus, Money, PeriodStatus, Posting, PostingError, ReconciliationError,
    ReconciliationId, ReconciliationStatus, TimestampError,
};
use persistence::{ConnectionManager, LedgerRepository, MAX_PAGE_SIZE, RepositoryError};
use service::{LedgerService, PostingInput, ServiceError};
use tempfile::TempDir;

fn service() -> (TempDir, LedgerService) {
    let directory = TempDir::new().unwrap();
    let path = DatabasePath::new(directory.path().join("ledger.sqlite3")).unwrap();
    let manager = ConnectionManager::new(&path);
    manager.migrate().unwrap();
    (
        directory,
        LedgerService::new(LedgerRepository::new(manager)),
    )
}

fn uid() -> String {
    AccountId::generate().to_string()
}

fn create_usd(service: &LedgerService) {
    service.create_currency("USD", "US Dollar", 2).unwrap();
}

fn create_account(service: &LedgerService, code: &str, parent_id: Option<&str>) -> String {
    let id = uid();
    service
        .create_account(
            &id,
            code,
            &format!("Account {code}"),
            AccountKind::Asset,
            parent_id,
        )
        .unwrap();
    id
}

fn posting(
    id: String,
    account_id: String,
    direction: DebitOrCredit,
    minor_units: i64,
) -> PostingInput {
    PostingInput {
        id,
        account_id,
        direction,
        currency_code: "USD".to_string(),
        minor_units,
    }
}

// --- Currency ---

#[test]
fn creates_and_reads_back_a_currency() {
    let (_directory, service) = service();
    let created = service.create_currency("USD", "US Dollar", 2).unwrap();
    assert_eq!(created.code().as_str(), "USD");
    let loaded = service.get_currency("USD").unwrap();
    assert_eq!(loaded, created);
}

#[test]
fn accepts_the_maximum_minor_unit_scale() {
    let (_directory, service) = service();
    let created = service.create_currency("XTS", "Test Currency", 6).unwrap();
    assert_eq!(created.minor_unit_scale(), 6);
}

#[test]
fn rejects_an_invalid_currency_code() {
    let (_directory, service) = service();
    assert_eq!(
        service.create_currency("US", "US Dollar", 2),
        Err(ServiceError::InvalidCurrencyCode(
            CurrencyCodeError::InvalidLength { length: 2 }
        ))
    );
}

#[test]
fn rejects_a_currency_with_a_scale_over_the_limit() {
    let (_directory, service) = service();
    assert!(matches!(
        service.create_currency("XTS", "Test Currency", 7),
        Err(ServiceError::InvalidCurrency(_))
    ));
}

#[test]
fn rejects_a_duplicate_currency_code() {
    let (_directory, service) = service();
    create_usd(&service);
    assert_eq!(
        service.create_currency("USD", "US Dollar Again", 2),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn reports_not_found_for_an_unknown_currency() {
    let (_directory, service) = service();
    assert_eq!(
        service.get_currency("EUR"),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn lists_currencies_in_ascending_code_order_with_pagination() {
    let (_directory, service) = service();
    for code in ["USD", "EUR", "AUD"] {
        service.create_currency(code, "Currency", 2).unwrap();
    }

    let first = service.list_currencies(2, None).unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|entry| entry.code().as_str().to_string())
            .collect::<Vec<_>>(),
        vec!["AUD".to_string(), "EUR".to_string()]
    );
    assert!(first.next_cursor.is_some());
    let second = service.list_currencies(2, first.next_cursor).unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].code().as_str(), "USD");
    assert_eq!(second.next_cursor, None);
}

#[test]
fn lists_currencies_as_empty_when_none_are_registered() {
    let (_directory, service) = service();
    let page = service.list_currencies(MAX_PAGE_SIZE, None).unwrap();
    assert_eq!(page.items, Vec::new());
    assert_eq!(page.next_cursor, None);
}

#[test]
fn rejects_an_invalid_page_size_when_listing_currencies() {
    let (_directory, service) = service();
    assert_eq!(
        service.list_currencies(0, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: 0,
            max: MAX_PAGE_SIZE
        }))
    );
    assert_eq!(
        service.list_currencies(MAX_PAGE_SIZE + 1, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: MAX_PAGE_SIZE + 1,
            max: MAX_PAGE_SIZE
        }))
    );
}

// --- Account ---

#[test]
fn creates_a_root_and_child_account_and_reads_them_back() {
    let (_directory, service) = service();
    let root_id = uid();
    let root = service
        .create_account(&root_id, "1000", "Assets", AccountKind::Asset, None)
        .unwrap();
    assert_eq!(root.parent_id(), None);

    let child_id = uid();
    let child = service
        .create_account(
            &child_id,
            "1010",
            "Cash",
            AccountKind::Asset,
            Some(&root_id),
        )
        .unwrap();
    assert_eq!(child.parent_id(), Some(root.id()));

    assert_eq!(service.get_account(&root_id).unwrap(), root);
    assert_eq!(service.get_account(&child_id).unwrap(), child);
}

#[test]
fn rejects_an_account_that_is_its_own_parent() {
    let (_directory, service) = service();
    let id = uid();
    assert_eq!(
        service.create_account(&id, "1000", "Assets", AccountKind::Asset, Some(&id)),
        Err(ServiceError::InvalidAccount(AccountError::SelfParent))
    );
}

#[test]
fn rejects_an_account_with_a_missing_parent() {
    let (_directory, service) = service();
    let missing_parent = uid();
    let id = uid();
    assert_eq!(
        service.create_account(
            &id,
            "1010",
            "Cash",
            AccountKind::Asset,
            Some(&missing_parent)
        ),
        Err(ServiceError::Repository(RepositoryError::MissingReference))
    );
}

#[test]
fn rejects_a_duplicate_account_id() {
    let (_directory, service) = service();
    let id = uid();
    service
        .create_account(&id, "1000", "Assets", AccountKind::Asset, None)
        .unwrap();
    assert_eq!(
        service.create_account(&id, "1001", "Assets Again", AccountKind::Asset, None),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn rejects_an_account_id_that_would_create_a_hierarchy_cycle() {
    let (_directory, service) = service();
    let root_id = create_account(&service, "1000", None);
    let child_id = create_account(&service, "1010", Some(&root_id));
    // Reusing the root's own id as a "new" account whose parent is its
    // former child walks straight back to itself in the persisted chain.
    assert_eq!(
        service.create_account(
            &root_id,
            "1020",
            "Cycle",
            AccountKind::Asset,
            Some(&child_id)
        ),
        Err(ServiceError::Repository(
            RepositoryError::AccountHierarchyCycle
        ))
    );
}

#[test]
fn rejects_an_invalid_account_id() {
    let (_directory, service) = service();
    assert_eq!(
        service.create_account("not-a-uuid", "1000", "Assets", AccountKind::Asset, None),
        Err(ServiceError::InvalidId(IdError::Malformed {
            input: "not-a-uuid".to_string()
        }))
    );
}

#[test]
fn reports_not_found_for_an_unknown_account() {
    let (_directory, service) = service();
    assert_eq!(
        service.get_account(&uid()),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn lists_accounts_in_ascending_code_order_with_pagination() {
    let (_directory, service) = service();
    create_account(&service, "3000", None);
    create_account(&service, "1000", None);
    create_account(&service, "2000", None);

    let first = service.list_accounts(2, None).unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|entry| entry.code().as_str().to_string())
            .collect::<Vec<_>>(),
        vec!["1000".to_string(), "2000".to_string()]
    );
    assert!(first.next_cursor.is_some());
    let second = service.list_accounts(2, first.next_cursor).unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].code().as_str(), "3000");
    assert_eq!(second.next_cursor, None);
}

#[test]
fn lists_accounts_as_empty_when_none_exist() {
    let (_directory, service) = service();
    let page = service.list_accounts(MAX_PAGE_SIZE, None).unwrap();
    assert_eq!(page.items, Vec::new());
    assert_eq!(page.next_cursor, None);
}

#[test]
fn rejects_an_invalid_page_size_when_listing_accounts() {
    let (_directory, service) = service();
    assert_eq!(
        service.list_accounts(0, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: 0,
            max: MAX_PAGE_SIZE
        }))
    );
    assert_eq!(
        service.list_accounts(MAX_PAGE_SIZE + 1, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: MAX_PAGE_SIZE + 1,
            max: MAX_PAGE_SIZE
        }))
    );
}

// --- JournalTransaction ---

/// Postings persist in stable identifier order (`DATABASE.md`), which is
/// independent of their random-UUID insertion order, so equality checks
/// spanning a round trip must compare by that same order to stay
/// deterministic.
fn sorted_by_id(postings: &[Posting]) -> Vec<Posting> {
    let mut sorted = postings.to_vec();
    sorted.sort_by_key(Posting::id);
    sorted
}

#[test]
fn posts_a_balanced_transaction_and_reads_it_back() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);

    let transaction_id = uid();
    let postings = vec![
        posting(uid(), debit_account.clone(), DebitOrCredit::Debit, 500),
        posting(uid(), credit_account.clone(), DebitOrCredit::Credit, 500),
    ];
    let posted = service
        .post_journal_transaction(&transaction_id, postings, 2026, 8, 11)
        .unwrap();
    assert_eq!(posted.postings().len(), 2);

    let loaded = service.get_journal_transaction(&transaction_id).unwrap();
    assert_eq!(loaded.id(), posted.id());
    assert_eq!(loaded.status(), posted.status());
    assert_eq!(loaded.occurred_at(), posted.occurred_at());
    assert_eq!(
        sorted_by_id(loaded.postings()),
        sorted_by_id(posted.postings())
    );
}

#[test]
fn rejects_an_unbalanced_transaction() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);

    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 400),
    ];
    assert!(matches!(
        service.post_journal_transaction(&uid(), postings, 2026, 8, 11),
        Err(ServiceError::InvalidJournalTransaction(
            JournalTransactionError::Unbalanced { .. }
        ))
    ));
}

#[test]
fn rejects_a_transaction_with_fewer_than_two_postings() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);

    let postings = vec![posting(uid(), debit_account, DebitOrCredit::Debit, 500)];
    assert_eq!(
        service.post_journal_transaction(&uid(), postings, 2026, 8, 11),
        Err(ServiceError::InvalidJournalTransaction(
            JournalTransactionError::InsufficientPostings { min: 2, actual: 1 }
        ))
    );
}

#[test]
fn rejects_a_posting_with_a_non_positive_amount() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);

    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 0),
        posting(uid(), credit_account, DebitOrCredit::Credit, 0),
    ];
    assert_eq!(
        service.post_journal_transaction(&uid(), postings, 2026, 8, 11),
        Err(ServiceError::InvalidPosting(
            PostingError::NonPositiveAmount
        ))
    );
}

#[test]
fn rejects_an_invalid_occurred_at_date() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);

    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 500),
    ];
    assert_eq!(
        service.post_journal_transaction(&uid(), postings, 2026, 2, 30),
        Err(ServiceError::InvalidCalendarDate(
            CalendarDateError::DayOutOfRange {
                year: 2026,
                month: 2,
                day: 30
            }
        ))
    );
}

#[test]
fn rejects_a_duplicate_transaction_id() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    let transaction_id = uid();

    let first_postings = vec![
        posting(uid(), debit_account.clone(), DebitOrCredit::Debit, 500),
        posting(uid(), credit_account.clone(), DebitOrCredit::Credit, 500),
    ];
    service
        .post_journal_transaction(&transaction_id, first_postings, 2026, 8, 11)
        .unwrap();

    let second_postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 100),
        posting(uid(), credit_account, DebitOrCredit::Credit, 100),
    ];
    assert_eq!(
        service.post_journal_transaction(&transaction_id, second_postings, 2026, 8, 11),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn rejects_a_posting_referencing_a_missing_account() {
    let (_directory, service) = service();
    create_usd(&service);
    let credit_account = create_account(&service, "4000", None);

    let postings = vec![
        posting(uid(), uid(), DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 500),
    ];
    assert_eq!(
        service.post_journal_transaction(&uid(), postings, 2026, 8, 11),
        Err(ServiceError::Repository(RepositoryError::MissingReference))
    );
}

#[test]
fn reports_not_found_for_an_unknown_transaction() {
    let (_directory, service) = service();
    assert_eq!(
        service.get_journal_transaction(&JournalTransactionId::generate().to_string()),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

// --- JournalTransaction lifecycle ---

#[test]
fn creates_a_draft_transaction_then_posts_and_voids_it() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    let transaction_id = uid();
    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 500),
    ];

    let draft = service
        .create_draft_journal_transaction(&transaction_id, postings, 2026, 8, 11)
        .unwrap();
    assert_eq!(draft.status(), JournalTransactionStatus::Draft);

    let posted = service
        .post_draft_journal_transaction(&transaction_id)
        .unwrap();
    assert_eq!(posted.status(), JournalTransactionStatus::Posted);
    assert_eq!(
        service
            .get_journal_transaction(&transaction_id)
            .unwrap()
            .status(),
        JournalTransactionStatus::Posted
    );

    let voided = service.void_journal_transaction(&transaction_id).unwrap();
    assert_eq!(voided.status(), JournalTransactionStatus::Voided);
    assert_eq!(
        service
            .get_journal_transaction(&transaction_id)
            .unwrap()
            .status(),
        JournalTransactionStatus::Voided
    );
}

#[test]
fn rejects_posting_a_transaction_that_is_already_posted() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    let transaction_id = uid();
    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 500),
    ];
    service
        .post_journal_transaction(&transaction_id, postings, 2026, 8, 11)
        .unwrap();
    assert_eq!(
        service.post_draft_journal_transaction(&transaction_id),
        Err(ServiceError::InvalidJournalTransaction(
            JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Posted,
                to: JournalTransactionStatus::Posted,
            }
        ))
    );
}

#[test]
fn rejects_voiding_a_transaction_that_is_still_a_draft() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    let transaction_id = uid();
    let postings = vec![
        posting(uid(), debit_account, DebitOrCredit::Debit, 500),
        posting(uid(), credit_account, DebitOrCredit::Credit, 500),
    ];
    service
        .create_draft_journal_transaction(&transaction_id, postings, 2026, 8, 11)
        .unwrap();
    assert_eq!(
        service.void_journal_transaction(&transaction_id),
        Err(ServiceError::InvalidJournalTransaction(
            JournalTransactionError::IllegalTransition {
                from: JournalTransactionStatus::Draft,
                to: JournalTransactionStatus::Voided,
            }
        ))
    );
}

#[test]
fn reports_not_found_when_transitioning_an_unknown_transaction() {
    let (_directory, service) = service();
    let id = JournalTransactionId::generate().to_string();
    assert_eq!(
        service.post_draft_journal_transaction(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
    assert_eq!(
        service.void_journal_transaction(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn rejects_an_invalid_id_when_transitioning_a_transaction() {
    let (_directory, service) = service();
    assert_eq!(
        service.post_draft_journal_transaction("not-a-uuid"),
        Err(ServiceError::InvalidId(IdError::Malformed {
            input: "not-a-uuid".to_string()
        }))
    );
    assert_eq!(
        service.void_journal_transaction("not-a-uuid"),
        Err(ServiceError::InvalidId(IdError::Malformed {
            input: "not-a-uuid".to_string()
        }))
    );
}

// --- AccountingPeriod ---

fn period_id() -> String {
    AccountingPeriodId::generate().to_string()
}

#[test]
fn creates_and_reads_back_an_open_accounting_period() {
    let (_directory, service) = service();
    let id = period_id();
    let created = service
        .create_accounting_period(&id, 2026, 1, 1, 2026, 1, 31)
        .unwrap();
    assert_eq!(created.status(), PeriodStatus::Open);
    assert_eq!(service.get_accounting_period(&id).unwrap(), created);
}

#[test]
fn rejects_an_accounting_period_that_starts_after_it_ends() {
    let (_directory, service) = service();
    assert!(matches!(
        service.create_accounting_period(&period_id(), 2026, 2, 1, 2026, 1, 1),
        Err(ServiceError::InvalidAccountingPeriod(
            AccountingPeriodError::StartAfterEnd { .. }
        ))
    ));
}

#[test]
fn closes_an_open_period_and_reopens_it() {
    let (_directory, service) = service();
    let id = period_id();
    service
        .create_accounting_period(&id, 2026, 1, 1, 2026, 1, 31)
        .unwrap();

    let closed = service.close_accounting_period(&id).unwrap();
    assert_eq!(closed.status(), PeriodStatus::Closed);
    assert_eq!(
        service.get_accounting_period(&id).unwrap().status(),
        PeriodStatus::Closed
    );

    let reopened = service.reopen_accounting_period(&id).unwrap();
    assert_eq!(reopened.status(), PeriodStatus::Open);
}

#[test]
fn rejects_closing_an_already_closed_accounting_period() {
    let (_directory, service) = service();
    let id = period_id();
    service
        .create_accounting_period(&id, 2026, 1, 1, 2026, 1, 31)
        .unwrap();
    service.close_accounting_period(&id).unwrap();
    assert_eq!(
        service.close_accounting_period(&id),
        Err(ServiceError::InvalidAccountingPeriod(
            AccountingPeriodError::IllegalTransition {
                from: PeriodStatus::Closed,
                to: PeriodStatus::Closed,
            }
        ))
    );
}

#[test]
fn rejects_reopening_an_already_open_accounting_period() {
    let (_directory, service) = service();
    let id = period_id();
    service
        .create_accounting_period(&id, 2026, 1, 1, 2026, 1, 31)
        .unwrap();
    assert_eq!(
        service.reopen_accounting_period(&id),
        Err(ServiceError::InvalidAccountingPeriod(
            AccountingPeriodError::IllegalTransition {
                from: PeriodStatus::Open,
                to: PeriodStatus::Open,
            }
        ))
    );
}

#[test]
fn rejects_a_duplicate_accounting_period_id() {
    let (_directory, service) = service();
    let id = period_id();
    service
        .create_accounting_period(&id, 2026, 1, 1, 2026, 1, 31)
        .unwrap();
    assert_eq!(
        service.create_accounting_period(&id, 2026, 2, 1, 2026, 2, 28),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn reports_not_found_for_an_unknown_accounting_period() {
    let (_directory, service) = service();
    let id = period_id();
    assert_eq!(
        service.get_accounting_period(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
    assert_eq!(
        service.close_accounting_period(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
    assert_eq!(
        service.reopen_accounting_period(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn rejects_an_invalid_accounting_period_date() {
    let (_directory, service) = service();
    assert_eq!(
        service.create_accounting_period(&period_id(), 2026, 2, 30, 2026, 3, 1),
        Err(ServiceError::InvalidCalendarDate(
            CalendarDateError::DayOutOfRange {
                year: 2026,
                month: 2,
                day: 30
            }
        ))
    );
}

// --- Reconciliation ---

fn reconciliation_id() -> String {
    ReconciliationId::generate().to_string()
}

#[test]
fn creates_and_reads_back_a_pending_reconciliation() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    let created = service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    assert_eq!(created.status(), ReconciliationStatus::Pending);
    assert_eq!(service.get_reconciliation(&id).unwrap(), created);
}

#[test]
fn compare_matches_an_equal_ledger_balance() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    let compared = service.compare_reconciliation(&id, "USD", 10_000).unwrap();
    assert_eq!(compared.status(), ReconciliationStatus::Matched);
}

#[test]
fn compare_flags_a_discrepancy_for_a_different_ledger_balance() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    let compared = service.compare_reconciliation(&id, "USD", 9_500).unwrap();
    assert_eq!(compared.status(), ReconciliationStatus::Discrepancy);
}

#[test]
fn compare_rejects_a_different_currency() {
    let (_directory, service) = service();
    create_usd(&service);
    service.create_currency("EUR", "Euro", 2).unwrap();
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    assert_eq!(
        service.compare_reconciliation(&id, "EUR", 10_000),
        Err(ServiceError::InvalidReconciliation(
            ReconciliationError::CurrencyMismatch
        ))
    );
}

#[test]
fn compare_rejects_an_already_compared_reconciliation() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    service.compare_reconciliation(&id, "USD", 10_000).unwrap();
    assert_eq!(
        service.compare_reconciliation(&id, "USD", 10_000),
        Err(ServiceError::InvalidReconciliation(
            ReconciliationError::AlreadyCompared {
                status: ReconciliationStatus::Matched
            }
        ))
    );
}

#[test]
fn rejects_a_reconciliation_referencing_a_missing_account() {
    let (_directory, service) = service();
    create_usd(&service);
    assert_eq!(
        service.create_reconciliation(&reconciliation_id(), &uid(), "USD", 10_000, 2026, 1, 31),
        Err(ServiceError::Repository(RepositoryError::MissingReference))
    );
}

#[test]
fn rejects_a_duplicate_reconciliation_id() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    let id = reconciliation_id();
    service
        .create_reconciliation(&id, &account_id, "USD", 10_000, 2026, 1, 31)
        .unwrap();
    assert_eq!(
        service.create_reconciliation(&id, &account_id, "USD", 5_000, 2026, 1, 31),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn reports_not_found_for_an_unknown_reconciliation() {
    let (_directory, service) = service();
    let id = reconciliation_id();
    assert_eq!(
        service.get_reconciliation(&id),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
    assert_eq!(
        service.compare_reconciliation(&id, "USD", 0),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn rejects_an_invalid_currency_code_when_creating_a_reconciliation() {
    let (_directory, service) = service();
    create_usd(&service);
    let account_id = create_account(&service, "1010", None);
    assert_eq!(
        service.create_reconciliation(&reconciliation_id(), &account_id, "US", 10_000, 2026, 1, 31),
        Err(ServiceError::InvalidCurrencyCode(
            CurrencyCodeError::InvalidLength { length: 2 }
        ))
    );
}

// --- Audit events ---

fn audit_event_id() -> String {
    AuditEventId::generate().to_string()
}

#[test]
fn records_and_reads_back_an_audit_event() {
    let (_directory, service) = service();
    let id = audit_event_id();
    let created = service
        .record_audit_event(&id, 1_754_352_000, "user-42", "posted a transaction")
        .unwrap();
    assert_eq!(created.actor().as_str(), "user-42");
    assert_eq!(service.get_audit_event(&id).unwrap(), created);
}

#[test]
fn rejects_a_duplicate_audit_event_id() {
    let (_directory, service) = service();
    let id = audit_event_id();
    service
        .record_audit_event(&id, 0, "user-42", "first")
        .unwrap();
    assert_eq!(
        service.record_audit_event(&id, 1, "user-42", "second"),
        Err(ServiceError::Repository(RepositoryError::Conflict))
    );
}

#[test]
fn reports_not_found_for_an_unknown_audit_event() {
    let (_directory, service) = service();
    assert_eq!(
        service.get_audit_event(&audit_event_id()),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn rejects_an_empty_actor_id_when_recording_an_audit_event() {
    let (_directory, service) = service();
    assert_eq!(
        service.record_audit_event(&audit_event_id(), 0, "  ", "summary"),
        Err(ServiceError::InvalidActorId(ActorIdError::Empty))
    );
}

#[test]
fn rejects_an_empty_summary_when_recording_an_audit_event() {
    let (_directory, service) = service();
    assert_eq!(
        service.record_audit_event(&audit_event_id(), 0, "user-42", "  "),
        Err(ServiceError::InvalidEventSummary(EventSummaryError::Empty))
    );
}

#[test]
fn rejects_a_timestamp_past_the_maximum_when_recording_an_audit_event() {
    let (_directory, service) = service();
    assert!(matches!(
        service.record_audit_event(&audit_event_id(), u64::MAX, "user-42", "summary"),
        Err(ServiceError::InvalidTimestamp(
            TimestampError::OutOfRange { .. }
        ))
    ));
}

#[test]
fn lists_audit_events_in_ascending_timestamp_then_id_order_with_pagination() {
    let (_directory, service) = service();
    let ids = [
        "00000000-0000-0000-0000-000000000003",
        "00000000-0000-0000-0000-000000000002",
        "00000000-0000-0000-0000-000000000001",
    ];
    for id in ids {
        service
            .record_audit_event(id, 10, "user-42", "event")
            .unwrap();
    }

    let first = service.list_audit_events(2, None).unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.next_cursor.is_some());
    let second = service.list_audit_events(2, first.next_cursor).unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn rejects_an_invalid_page_size_when_listing_audit_events() {
    let (_directory, service) = service();
    assert_eq!(
        service.list_audit_events(0, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: 0,
            max: MAX_PAGE_SIZE
        }))
    );
    assert_eq!(
        service.list_audit_events(MAX_PAGE_SIZE + 1, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: MAX_PAGE_SIZE + 1,
            max: MAX_PAGE_SIZE
        }))
    );
}

// --- Journal history ---

#[test]
fn lists_journal_history_in_ascending_date_then_id_order_with_pagination() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    for day in [3, 1, 2] {
        let postings = vec![
            posting(uid(), debit_account.clone(), DebitOrCredit::Debit, 100),
            posting(uid(), credit_account.clone(), DebitOrCredit::Credit, 100),
        ];
        service
            .post_journal_transaction(&uid(), postings, 2026, 1, day)
            .unwrap();
    }

    let first = service.list_journal_history(2, None).unwrap();
    assert_eq!(first.items.len(), 2);
    assert_eq!(first.items[0].occurred_at().day(), 1);
    assert_eq!(first.items[1].occurred_at().day(), 2);
    let second = service.list_journal_history(2, first.next_cursor).unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].occurred_at().day(), 3);
    assert_eq!(second.next_cursor, None);
}

#[test]
fn rejects_an_invalid_page_size_when_listing_journal_history() {
    let (_directory, service) = service();
    assert_eq!(
        service.list_journal_history(0, None),
        Err(ServiceError::Repository(RepositoryError::InvalidPageSize {
            actual: 0,
            max: MAX_PAGE_SIZE
        }))
    );
}

// --- Account balance and trial balance ---

#[test]
fn account_balance_sums_posted_activity_by_currency() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    service
        .post_journal_transaction(
            &uid(),
            vec![
                posting(uid(), debit_account.clone(), DebitOrCredit::Debit, 500),
                posting(uid(), credit_account.clone(), DebitOrCredit::Credit, 500),
            ],
            2026,
            8,
            11,
        )
        .unwrap();

    assert_eq!(
        service.account_balance(&debit_account).unwrap(),
        vec![Money::new(CurrencyCode::parse("USD").unwrap(), 500)]
    );
    assert_eq!(
        service.account_balance(&credit_account).unwrap()[0].minor_units(),
        -500
    );
}

#[test]
fn account_balance_reports_not_found_for_an_unknown_account() {
    let (_directory, service) = service();
    assert_eq!(
        service.account_balance(&uid()),
        Err(ServiceError::Repository(RepositoryError::NotFound))
    );
}

#[test]
fn account_balance_rejects_an_invalid_account_id() {
    let (_directory, service) = service();
    assert_eq!(
        service.account_balance("not-a-uuid"),
        Err(ServiceError::InvalidId(IdError::Malformed {
            input: "not-a-uuid".to_string()
        }))
    );
}

#[test]
fn trial_balance_nets_to_zero_across_accounts() {
    let (_directory, service) = service();
    create_usd(&service);
    let debit_account = create_account(&service, "1010", None);
    let credit_account = create_account(&service, "4000", None);
    service
        .post_journal_transaction(
            &uid(),
            vec![
                posting(uid(), debit_account.clone(), DebitOrCredit::Debit, 750),
                posting(uid(), credit_account.clone(), DebitOrCredit::Credit, 750),
            ],
            2026,
            8,
            11,
        )
        .unwrap();

    let trial_balance = service.trial_balance("USD").unwrap();
    let total: i64 = trial_balance
        .iter()
        .map(|(_, balance)| balance.minor_units())
        .sum();
    assert_eq!(total, 0);
    assert_eq!(trial_balance.len(), 2);
}

#[test]
fn trial_balance_is_empty_for_an_unused_currency() {
    let (_directory, service) = service();
    assert_eq!(service.trial_balance("EUR").unwrap(), Vec::new());
}

#[test]
fn trial_balance_rejects_an_invalid_currency_code() {
    let (_directory, service) = service();
    assert_eq!(
        service.trial_balance("US"),
        Err(ServiceError::InvalidCurrencyCode(
            CurrencyCodeError::InvalidLength { length: 2 }
        ))
    );
}
