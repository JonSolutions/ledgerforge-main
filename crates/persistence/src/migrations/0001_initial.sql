CREATE TABLE currencies (
    code TEXT PRIMARY KEY CHECK (length(code) = 3),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    minor_unit_scale INTEGER NOT NULL CHECK (minor_unit_scale BETWEEN 0 AND 6)
) STRICT;

CREATE TABLE accounts (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    code TEXT NOT NULL UNIQUE CHECK (length(code) BETWEEN 1 AND 32),
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    kind TEXT NOT NULL CHECK (kind IN ('asset', 'liability', 'equity', 'revenue', 'expense')),
    parent_id TEXT REFERENCES accounts(id) ON DELETE RESTRICT,
    CHECK (parent_id IS NULL OR parent_id <> id)
) STRICT;

CREATE TABLE accounting_periods (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('open', 'closed')),
    CHECK (start_date <= end_date)
) STRICT;

CREATE TABLE journal_transactions (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    status TEXT NOT NULL CHECK (status IN ('draft', 'posted', 'voided')),
    occurred_at TEXT NOT NULL
) STRICT;

CREATE TABLE postings (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    transaction_id TEXT NOT NULL REFERENCES journal_transactions(id) ON DELETE RESTRICT,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
    direction TEXT NOT NULL CHECK (direction IN ('debit', 'credit')),
    currency_code TEXT NOT NULL REFERENCES currencies(code) ON DELETE RESTRICT,
    minor_units INTEGER NOT NULL CHECK (minor_units > 0)
) STRICT;

CREATE INDEX postings_transaction_order ON postings(transaction_id, id);
CREATE INDEX postings_account_order ON postings(account_id, transaction_id, id);

CREATE TABLE reconciliations (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
    currency_code TEXT NOT NULL REFERENCES currencies(code) ON DELETE RESTRICT,
    statement_minor_units INTEGER NOT NULL,
    statement_date TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'matched', 'discrepancy'))
) STRICT;

CREATE TABLE audit_events (
    id TEXT PRIMARY KEY CHECK (length(id) = 36),
    occurred_at_unix_seconds INTEGER NOT NULL,
    actor_id TEXT NOT NULL CHECK (length(actor_id) BETWEEN 1 AND 128),
    summary TEXT NOT NULL CHECK (length(summary) BETWEEN 1 AND 512)
) STRICT;

CREATE INDEX audit_events_stable_order
    ON audit_events(occurred_at_unix_seconds, id);
