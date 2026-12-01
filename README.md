# Pulse HTTP

Pulse HTTP is a native Rust desktop HTTP client for Ubuntu 24.04 x86_64.
Wayland is the primary desktop target, with X11 compatibility.

## Install Pulse HTTP 0.2.0

From the project directory, verify the downloaded package and install it.

```sh
(cd dist && sha256sum -c pulse-http_0.2.0_amd64.deb.sha256)
sudo apt install ./dist/pulse-http_0.2.0_amd64.deb
```

Open **Pulse HTTP** from the application menu or run `pulse-http`.
Run `pulse-http --version` to check the installed version. The package
upgrades `0.1.0~preview1` and uses the same local profile.

Use `Ctrl+Enter` to send a request and `Ctrl+S` to save it to a collection.
The **cURL** menu next to the request tabs imports and exports drafts.
See the [cURL guide](docs/CURL.md) for supported options and credential masking.

## Build from source

On Ubuntu 24.04 amd64, use Rust through rustup and install the build tools
`build-essential`, `cmake`, and `pkg-config`. Package builds also use
Python 3, `dpkg-deb`, and `desktop-file-validate` from `desktop-file-utils`.

```sh
cargo run --release --locked
python3 packaging/build_deb.py
```

The package and checksum are written to `dist/`. Maintenance and release
checks are documented in [Release](docs/RELEASE.md), [Test plan](docs/TEST_PLAN.md),
and [Performance](docs/PERFORMANCE.md).
