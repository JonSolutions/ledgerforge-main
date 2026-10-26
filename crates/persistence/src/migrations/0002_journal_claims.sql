CREATE TABLE journal_claims (
    transaction_id TEXT PRIMARY KEY
        REFERENCES journal_transactions(id) ON DELETE RESTRICT,
    claimant_id TEXT NOT NULL CHECK (length(claimant_id) BETWEEN 1 AND 128),
    claim_token TEXT NOT NULL UNIQUE CHECK (length(claim_token) = 36)
) STRICT;
