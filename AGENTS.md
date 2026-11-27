# Pulse HTTP

Pulse HTTP is a local Linux desktop API client. Start with
[requirements](docs/REQUIREMENTS.md) and the [roadmap](docs/ROADMAP.md).

- Keep UI event driven. Network, disk, SQLite, secret access and large response
  processing belong off the UI thread.
- Never serialize or log designated secrets. Use local fixtures with fake data.
- Do not retry requests automatically or follow redirects across origins.
- Use recoverable errors for external inputs. Run formatting, Clippy, tests and
  the release build before finishing a milestone.
