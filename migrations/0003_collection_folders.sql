CREATE TABLE folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) BETWEEN 1 AND 120),
    name_key TEXT NOT NULL,
    UNIQUE (collection_id, name_key)
) STRICT;

ALTER TABLE requests ADD COLUMN folder_id INTEGER REFERENCES folders(id) ON DELETE SET NULL;
CREATE INDEX requests_folder ON requests(folder_id);

CREATE TRIGGER requests_folder_insert BEFORE INSERT ON requests
WHEN NEW.folder_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM folders WHERE id = NEW.folder_id AND collection_id = NEW.collection_id
)
BEGIN
    SELECT RAISE(ABORT, 'Folder belongs to a different collection');
END;

CREATE TRIGGER requests_folder_update BEFORE UPDATE OF folder_id, collection_id ON requests
WHEN NEW.folder_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM folders WHERE id = NEW.folder_id AND collection_id = NEW.collection_id
)
BEGIN
    SELECT RAISE(ABORT, 'Folder belongs to a different collection');
END;
