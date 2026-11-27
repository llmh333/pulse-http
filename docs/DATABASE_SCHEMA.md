# Database schema

The initial migration defines SQLite tables for a single local profile.
Database writes run on one worker connection. Enable foreign keys per
connection and use DELETE journaling with `synchronous=EXTRA`.

| Tables | Purpose |
| --- | --- |
| `collections`, `requests` | Named request templates, revision and normalized search key. Templates preserve the order of duplicate fields. Deleting a collection cascades to its requests. |
| `folders` | One level of named folders inside a collection, added in migration 3. A request with no folder belongs to the collection root. Deleting a folder moves its requests to the root. |
| `environments`, `environment_vars` | Named variable sets. Each variable has either a non-secret value or a secret reference. |
| `secret_refs`, `request_secret_refs` | Opaque IDs and request slots for Linux Secret Service. Migration 2 records whether the system stored an item durably or the item exists for the running session. Credential values never enter SQLite. |
| `history` | Sanitized request metadata indexed by recency. Deleting a request nulls the history link. |

All timestamps are UTC Unix milliseconds. History has no request or
response body columns. Serialize templates explicitly after removing secret
values. A SQLite transaction covers mutations that span multiple rows.

Use `PRAGMA user_version` for the migration number. Snapshot existing data
before an upgrade and commit the migration with its version update.
The portable collection backup contains reviewed templates and secret
placeholders. Version 2 adds a folder list and optional zero-based folder
indexes on requests. Version 1 backups restore their requests to the
collection root. The SQLite snapshot supports local recovery.
