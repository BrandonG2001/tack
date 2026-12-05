#!/usr/bin/env bash
# Build the Linux packages from target/release/tack (run `cargo build --release` first):
# STEM.deb and STEM.AppImage, for the machine's architecture (x86_64 or aarch64).
#
# Usage: packaging/build-linux.sh STEM   (e.g. tack-v1.0.0-linux-x64, relative to the repository)
# Needs cargo-deb (cargo install cargo-deb) and curl.
set -euo pipefail
cd "$(dirname "$0")/.."
stem=$1

# The .deb: contents and dependencies are in [package.metadata.deb] in Cargo.toml.
cargo deb --no-build --output "$stem.deb"

# The AppImage. Its tools are pinned and checked, so a changed download cannot slip in.
arch=$(uname -m)
case "$arch" in
    x86_64)
        tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
        runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64)
        tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
        runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
    *)
        echo "No AppImage tools for $arch" >&2
        exit 1
        ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tool="$work/appimagetool.AppImage"
runtime="$work/runtime"
curl -fsSL -o "$tool" \
    "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$arch.AppImage"
curl -fsSL -o "$runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch"
printf '%s  %s\n%s  %s\n' "$tool_sum" "$tool" "$runtime_sum" "$runtime" | sha256sum -c --quiet
chmod +x "$tool"

# An AppDir is the AppImage's contents: the program, its .desktop file and icon at the top,
# and `AppRun`, which the AppImage starts.
appdir="$work/Tack.AppDir"
icons="$appdir/usr/share/icons/hicolor/256x256/apps"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" "$icons"
cp target/release/tack "$appdir/usr/bin/"
cp packaging/linux/tack.desktop "$appdir/"
cp packaging/linux/tack.desktop "$appdir/usr/share/applications/"
cp assets/icon.png "$appdir/tack.png"
cp assets/icon.png "$icons/tack.png"
ln -s usr/bin/tack "$appdir/AppRun"
# `--appimage-extract-and-run` lets the tool run without FUSE, as in containers and CI.
ARCH=$arch "$tool" --appimage-extract-and-run --no-appstream --runtime-file "$runtime" \
    "$appdir" "$stem.AppImage"
