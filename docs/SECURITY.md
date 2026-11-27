# Security

Pulse HTTP sends HTTP(S) requests when explicitly instructed. TLS certificate
verification stays enabled. The network worker uses a fixed request deadline,
does not adopt environment proxy settings and disables automatic retries.
Redirects are off by default. If enabled, only GET/HEAD requests without a
body can follow a limited number of same-origin redirects.

## Credentials

- SQLite request templates store auth modes, variable bindings and redacted
  placeholders. Portable collection backups hold the same reviewed templates
  and never include credential-store references or decrypted values.
- Auth, recognized sensitive fields and fields marked sensitive are stored in
  Linux Secret Service via a dedicated worker. The database stores only opaque
  references. OAuth, cookie jars and executable response rendering are outside
  the application.
- If Secret Service is unavailable or the unlock prompt is declined, new
  values are kept in memory for the running app. The next process cannot use
  them. A failed rotation preserves the previous durable reference.
- Protect an entire URL or body in the save dialog if it embeds private data.
  Mark individual parameter/header/form values in the editor. The app can
  detect common auth fields, but arbitrary unmarked text can contain private
  data. URL, auth, protected body and protected row inputs are masked by
  default. References to exact environment placeholders can be kept so they
  still resolve after opening a template.
- Environment values resolve once, with escaping specific to URL and JSON
  positions. Missing bindings prevent a request from reaching the network.
  Sensitive requests to a plain HTTP destination outside loopback require
  explicit confirmation.

History stores the HTTP method, time, outcome, and an origin when it can be
retained safely. Paths, query strings, headers, and request/response bodies
are excluded. A history item can link to a saved request template. Set the
retention count to zero to turn off and clear history.

The test credential backend runs against a temporary profile and isolated
D-Bus, or against an intentionally nonexistent bus. It does not use the
developer's login credential store.

The optional `pulse-http --diagnostics` switch prints request outcomes, HTTP
status, byte counts, elapsed time, and startup recovery counts to local
standard error. It accepts only Pulse's allowlisted events and values.
The app creates no diagnostics log file. Download recovery stores a
destination directory path in a private state file until cleanup.

cURL exports mask recognized credentials and protected fields by default.
The export dialog requires explicit confirmation before revealing them.
See [cURL exchange](CURL.md) for the supported syntax.
