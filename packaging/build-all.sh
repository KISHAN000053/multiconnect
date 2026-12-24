#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${ROOT_DIR}/dist"
mkdir -p "${DIST_DIR}"

echo "==> Checking formatting"
cargo fmt --all -- --check

echo "==> Running workspace clippy & tests"
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

if [ -f "${ROOT_DIR}/crates/desktop/Cargo.toml" ]; then
  echo "==> Checking desktop UI crate"
  cargo clippy --manifest-path "${ROOT_DIR}/crates/desktop/Cargo.toml" --all-targets -- -D warnings
  cargo test --manifest-path "${ROOT_DIR}/crates/desktop/Cargo.toml"
fi

if [ -f "${ROOT_DIR}/crates/capture/Cargo.toml" ]; then
  echo "==> Checking capture crate"
  cargo clippy --manifest-path "${ROOT_DIR}/crates/capture/Cargo.toml" --all-targets -- -D warnings
  cargo test --manifest-path "${ROOT_DIR}/crates/capture/Cargo.toml"
fi

echo "==> Building workspace release artifacts"
cargo build --workspace --release

echo "==> Writing SHA-256 checksums"
SUM_FILE="${DIST_DIR}/SHA256SUMS.txt"
: > "${SUM_FILE}"
for bin in "${ROOT_DIR}/target/release/multiconnect-sim"; do
  if [ -f "${bin}" ]; then
    if command -v shasum >/dev/null 2>&1; then
      shasum -a 256 "${bin}" >> "${SUM_FILE}"
    else
      sha256sum "${bin}" >> "${SUM_FILE}"
    fi
  fi
done

echo "==> Done. Checksums written to ${SUM_FILE}"
