ALTER TABLE folders ADD COLUMN parent_id INTEGER REFERENCES folders(id) ON DELETE CASCADE;
CREATE TRIGGER folders_parent_insert BEFORE INSERT ON folders
WHEN NEW.parent_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM folders WHERE id=NEW.parent_id AND collection_id=NEW.collection_id
)
BEGIN
    SELECT RAISE(ABORT, 'Parent folder belongs to a different collection');
END;
