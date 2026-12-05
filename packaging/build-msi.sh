#!/usr/bin/env bash
# Build the Windows installer from target/release/tack.exe (run `cargo build --release` first).
#
# Usage: packaging/build-msi.sh OUTPUT.msi   (OUTPUT is relative to the repository root)
# Needs WiX 5: dotnet tool install --global wix --version 5.0.2
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
# Windows Installer versions are numbers only, so 1.0.0-rc.1 installs as 1.0.0.
# `-pdbtype none`: no .wixpdb debug file next to the installer.
wix build packaging/windows/tack.wxs -arch x64 -pdbtype none \
    -d "Version=${version%%-*}" -d BinDir=target/release -o "$1"
