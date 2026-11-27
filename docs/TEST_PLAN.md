# Test plan

Run formatting, Clippy, the test suite and a release build as listed in
[Release](RELEASE.md). HTTP integration tests bind loopback only and use
fabricated URLs, auth values and payloads. If a development sandbox prohibits
loopback listening, allow network access for these local tests.

| Area | Evidence |
| --- | --- |
| HTTP | All methods, duplicate queries and headers, Unicode query values, headers and authentication, safe redirects, timeout, cancellation, TLS errors and interrupted response bodies. |
| Upload | JSON, URL-encoded, multipart and binary request bodies verified at the loopback server. |
| Download | Full download beyond the retained capture limit, gzip over chunked transfer, over-limit and cancelled download cleanup, and simulated disk full using Linux `/dev/full`. An isolated GTK/X11 portal session selected a save path and verified the exact captured bytes on disk. |
| Viewer | Malformed JSON, binary data, invalid UTF-8, and very long Unicode lines. Manual checks for Pretty and Find with a real native window. |
| UI | Smoke tests on Wayland and X11, including clipboard and 200% scale, tab isolation and cancelling an unsaved-tab close. |
| Collections | SQLite restart and request revision conflicts, secure portable backup and restore, migration snapshots, rollback on restore failure, and corrupt file preservation. An isolated X11 profile verified Ctrl+S and opening the saved request after restarting the app. |
| Environments and secrets | Substitution, missing values, contextual escaping, credential version conflicts and secret leakage checks. On X11 the selected environment sent an encoded path to loopback and the application warned before sending sensitive values over plain HTTP. The explicitly gated keyring fixture passed with an unlocked isolated Secret Service, a declined unlock dialog, and no service. |
| Tabs and history | Retention and sanitized origins, independent tab duplication, and reopening history. X11 fixture runs verified opening an origin from history and closing an in-flight tab, then immediately sending from a new tab while preserving a single cancellation event. |
| cURL exchange | Literal quoting, duplicate fields, body and auth conversion, safe file placeholders, unsupported syntax and credential masking. An isolated X11 window imported and sent a draft to a loopback server and verified clipboard contents before and after explicit confirmation. |
| Hardening | Download recovery after SIGKILL, live journal locking, unavailable destinations, and no overwrite on publish. The native X11 fixture checks startup recovery and sends 24 loopback requests with synthetic private values, then scans local state, history, settings, and diagnostics for those markers. The M8 GTK FileChooser smoke test verified the exact response bytes on disk. |
| Release 0.1.0 | SHA-256 and APT upgrade plan verified on Ubuntu 24.04 amd64. Clean install, upgrade from preview, and removal exercised in isolated dpkg roots using the host dependency inventory. The installed desktop entry launched on Wayland, resolved the packaged icon, and reopened a request saved by the preview. The packaged binary sent loopback requests on Wayland and X11. X11 also verified masked and explicitly revealed cURL clipboard contents. |

Run `python3 tools/benchmark.py` for startup and idle measurements, and
`python3 tools/benchmark.py --scroll` for viewport rendering measurements.
Report functional and performance results separately.
