# Pulse HTTP 0.3.0

The Ubuntu 24.04 amd64 package includes the application, desktop launcher,
icon, and offline documentation. Collections now support nested folders,
colored HTTP method labels, clearer tree navigation, and a more responsive
request and response layout. This release also includes cURL import and
export, history, environment variables, Secret Service integration, and
streaming downloads with crash recovery.

## Upgrade and remove

Close Pulse HTTP before upgrading, then install the release
package with APT. Reopen Pulse HTTP from the application menu. Saved
collections, settings, and history use the same XDG profile. Credentials
held for the current session need to be entered again after restarting.

```sh
pulse-http --version
sudo apt remove pulse-http
```

The package manager owns the application files. User data lives under the
`pulse-http` directories in XDG data, config, and state. Back up important
collections through the collection menu. The backup leaves out credential
values, which are held in the system Secret Service or the running session.
See [Security](SECURITY.md) and [Architecture](ARCHITECTURE.md).

Opening an existing profile applies database migration 4. Pulse HTTP makes a
private pre-migration SQLite snapshot before changing the profile. Older
versions cannot open the upgraded database. Collection backups with nested
folders use format 3; older versions cannot restore that format.

## Verify a release build

Build on Ubuntu 24.04 amd64. Run the Rust checks and create the package.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
python3 packaging/build_deb.py
(cd dist && sha256sum -c pulse-http_0.3.0_amd64.deb.sha256)
```

Inspect the package metadata and check an APT install plan with
`apt-get -s install ./dist/pulse-http_0.3.0_amd64.deb`. Verify a clean install,
an upgrade from the preview, and removal in an isolated root. Launch the
packaged app on Wayland and X11, import a cURL command, send it to a loopback
fixture, and verify the response. Validate the desktop entry and check icon
lookup in the hicolor theme. See the [test plan](TEST_PLAN.md).
