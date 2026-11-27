# Requirements

Pulse HTTP is a local-first desktop API client for day-to-day backend work.
Priorities are stability, performance, security, usability, and maintainability.
Secret protection and certificate verification are mandatory.

- HTTP(S): GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS. Ordered, independently
  enabled query and header rows, including duplicates. None, JSON, raw text,
  URL-encoded, multipart, and binary file bodies. Bearer, Basic, and API key
  auth. Cancellation, configurable timeouts, and restricted redirects.
- Viewer: status, elapsed time, bytes, headers, pretty/raw, JSON highlighting,
  search, copy, binary preview, and streaming download. Clearly label partial
  responses and display HTTP error responses.
- Collections: create, rename, delete, duplicate and search requests. Organize
  requests in one level of folders within each collection. Detect unsaved drafts
  and preserve committed data across restarts. Portable backup and restore
  preserve folders and omit credential values.
- Environments: multiple named environments, one-pass `{{variable}}`
  substitution throughout request fields, masked secrets in Linux Secret Service,
  and session-only fallback. Missing variables prevent sends.
- Tabs: separate drafts and responses, one in-flight request across the app.
  Local sanitized history defaults to 100 entries, configurable or disabled.
- Exchange: parse one supported cURL command into a draft and export a
  shell-quoted command. Confirm before including credentials.
- UI: light/dark themes, resize and collapse controls, HiDPI, clipboard,
  keyboard navigation, Ctrl+Enter/S/T/W/F/Tab, contextual errors and loading.

No telemetry, remote backend, cloud sync, script execution, Postman format
interchange, nested folders, automatic cookies, proxy configuration, custom CA,
OAuth 2.0, GraphQL, WebSocket, gRPC, runners, parallel sends, or plugins in the MVP.
