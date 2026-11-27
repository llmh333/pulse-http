#!/usr/bin/env python3
"""Build a local Ubuntu amd64 package from the locked Rust release."""

import argparse
import hashlib
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import tomllib


MIB = 1024 * 1024
ROOT = Path(__file__).resolve().parents[1]
PACKAGING = ROOT / "packaging"
APP_ID = "io.pulsehttp.PulseHttp"
DEPENDENCIES = (
    "libc6 (>= 2.39), libgcc-s1, ca-certificates, libegl1, libgl1, "
    "libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon0, "
    "libxkbcommon-x11-0, libx11-6, "
    "libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, "
    "libfontconfig1, libdbus-1-3"
)


def copy(source, destination, mode=0o644):
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(mode)


def main():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", default=version, help="override the Debian package version")
    args = parser.parse_args()
    subprocess.run(["dpkg", "--validate-version", args.version], check=True)
    arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
    os_release = platform.freedesktop_os_release()
    if arch != "amd64" or (os_release["ID"], os_release.get("VERSION_ID")) != ("ubuntu", "24.04"):
        parser.error("build this package on Ubuntu 24.04 amd64")
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--target-dir", str(ROOT / "target")],
        cwd=ROOT,
        check=True,
    )
    subprocess.run(["desktop-file-validate", str(PACKAGING / f"{APP_ID}.desktop")], check=True)
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    filename = f"pulse-http_{args.version.split(':', 1)[-1]}_{arch}.deb"
    package = dist / filename
    checksum = dist / f"{filename}.sha256"
    with tempfile.TemporaryDirectory(dir=dist, prefix=".pulse-http-package-") as directory:
        temporary = Path(directory)
        stage = temporary / "root"
        executable = stage / "usr/bin/pulse-http"
        copy(ROOT / "target/release/pulse-http", executable, 0o755)
        reported_version = subprocess.check_output([str(executable), "--version"], text=True).strip()
        if reported_version != f"Pulse HTTP {version}":
            raise RuntimeError(f"unexpected executable version: {reported_version}")
        copy(PACKAGING / f"{APP_ID}.desktop", stage / f"usr/share/applications/{APP_ID}.desktop")
        copy(
            PACKAGING / f"{APP_ID}.svg",
            stage / f"usr/share/icons/hicolor/scalable/apps/{APP_ID}.svg",
        )
        doc_dir = stage / "usr/share/doc/pulse-http"
        copy(ROOT / "README.md", doc_dir / "README.md")
        for doc in sorted((ROOT / "docs").glob("*.md")):
            copy(doc, doc_dir / "docs" / doc.name)
        installed_bytes = sum(file.stat().st_size for file in stage.rglob("*") if file.is_file())
        installed_size = (installed_bytes + 1023) // 1024
        control = stage / "DEBIAN/control"
        control.parent.mkdir()
        control.write_text(
            f"Package: pulse-http\n"
            f"Version: {args.version}\n"
            f"Architecture: {arch}\n"
            "Section: net\n"
            "Priority: optional\n"
            "Maintainer: Pulse HTTP Local Build <pulse-http@localhost>\n"
            f"Installed-Size: {installed_size}\n"
            f"Depends: {DEPENDENCIES}\n"
            "Recommends: xdg-desktop-portal, xdg-desktop-portal-gtk | xdg-desktop-portal-gnome, gnome-keyring, zenity\n"
            "Description: Local desktop HTTP client for Linux\n"
            " Send HTTP requests, inspect responses and manage local collections and environments.\n"
            " Supports cURL import and export, protected credentials and streaming downloads.\n",
            encoding="utf-8",
        )
        output = temporary / filename
        subprocess.run(
            ["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(stage), str(output)],
            check=True,
        )
        with output.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        checksum_file = temporary / checksum.name
        checksum_file.write_text(f"{digest}  {filename}\n", encoding="utf-8")
        output.replace(package)
        checksum_file.replace(checksum)
        print(f"Executable: {executable.stat().st_size / MIB:.2f} MiB")
    print(f"{package} ({package.stat().st_size / MIB:.2f} MiB)")
    print(f"SHA-256: {digest}")


if __name__ == "__main__":
    main()
