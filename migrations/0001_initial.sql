CREATE TABLE collections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    name_key TEXT NOT NULL,
    spec_version INTEGER NOT NULL CHECK (spec_version >= 1),
    spec_json TEXT NOT NULL CHECK (json_valid(spec_json)),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX request_names ON requests(collection_id, name_key, id);

CREATE TABLE environments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE secret_refs (
    id TEXT PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE environment_vars (
    environment_id INTEGER NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    key TEXT NOT NULL CHECK (length(key) > 0),
    value_text TEXT,
    secret_id TEXT REFERENCES secret_refs(id),
    CHECK ((value_text IS NULL) != (secret_id IS NULL)),
    PRIMARY KEY (environment_id, key)
) STRICT;

CREATE TABLE request_secret_refs (
    request_id INTEGER NOT NULL REFERENCES requests(id) ON DELETE CASCADE,
    slot TEXT NOT NULL CHECK (length(slot) > 0),
    secret_id TEXT NOT NULL REFERENCES secret_refs(id),
    PRIMARY KEY (request_id, slot)
) STRICT;

CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at INTEGER NOT NULL,
    method TEXT NOT NULL CHECK (method IN ('GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS')),
    safe_origin TEXT,
    request_id INTEGER REFERENCES requests(id) ON DELETE SET NULL,
    status_code INTEGER CHECK (status_code BETWEEN 100 AND 599),
    outcome TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms >= 0)
) STRICT;

CREATE INDEX history_recent ON history(started_at DESC, id DESC);
