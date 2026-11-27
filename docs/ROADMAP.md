# Roadmap

A milestone is done after its automated checks and manual acceptance checks.
Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
`cargo test`, and `cargo build --release` before each milestone commit.

| Milestone | Acceptance focus |
| --- | --- |
| 0. Prototype | Release window, Wayland/X11, clipboard, HiDPI, system integration preflight and baseline measurements. |
| 1. Shell | Tabs, sidebar, themes, splitter, focus, shortcuts and idle repaint. |
| 2. HTTP lifecycle | Local fixtures verify methods, headers, auth, timeout, TLS, redirects and cancel/resend. |
| 3. Editor and viewer | Body modes, upload, bounded preview, formatting/search and cancel-safe download. |
| 4. SQLite and collections | CRUD, search, migrations, backup/restore and committed data survives restart/failure. |
| 5. Environments and secrets | Substitution, Secret Service, session fallback and leakage fixtures. |
| 6. Tabs and history | Tab isolation, close/cancel races, retention and safe reopen. |
| 7. cURL exchange | Supported round trips, rejected shell syntax and confirmed secret export. |
| 8. Hardening | Failure paths, regressions, leak checks and measured optimizations. |
| 9. Release | Ubuntu x86_64 binary, desktop entry, icon, documentation and release verification. |
