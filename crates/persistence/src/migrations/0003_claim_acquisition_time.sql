ALTER TABLE journal_claims
ADD COLUMN acquired_at_seconds INTEGER NOT NULL DEFAULT 0
    CHECK (acquired_at_seconds BETWEEN 0 AND 253402300799);
