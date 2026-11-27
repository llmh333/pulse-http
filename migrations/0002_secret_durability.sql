ALTER TABLE secret_refs ADD COLUMN persistent INTEGER NOT NULL DEFAULT 1
    CHECK (persistent IN (0, 1));
