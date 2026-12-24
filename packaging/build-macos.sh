#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${ROOT_DIR}/dist"
APP="${DIST_DIR}/MultiConnect.app"
rm -rf "${APP}"
mkdir -p "${APP}/Contents/MacOS" "${APP}/Contents/Resources"
cargo build --manifest-path "${ROOT_DIR}/crates/desktop/Cargo.toml" --release
cp "${ROOT_DIR}/packaging/macos/Info.plist" "${APP}/Contents/Info.plist"
cp "${ROOT_DIR}/crates/desktop/target/release/multiconnect-desktop" "${APP}/Contents/MacOS/multiconnect-desktop"
chmod +x "${APP}/Contents/MacOS/multiconnect-desktop"
codesign --force --deep --sign - "${APP}"
(cd "${DIST_DIR}" && ditto -c -k --sequesterRsrc --keepParent "MultiConnect.app" "MultiConnect-macos-arm64.app.zip")
shasum -a 256 "${DIST_DIR}/MultiConnect-macos-arm64.app.zip"
