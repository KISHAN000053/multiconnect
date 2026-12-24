#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
JNI_OUT="${ROOT_DIR}/android/app/src/main/jniLibs"

: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to an installed Android NDK}"
command -v cargo-ndk >/dev/null || { echo "cargo-ndk is required" >&2; exit 1; }

rm -rf "${JNI_OUT}"
mkdir -p "${JNI_OUT}"
cargo ndk -t arm64-v8a -t armeabi-v7a -o "${JNI_OUT}" \
  build --manifest-path "${ROOT_DIR}/crates/android-jni/Cargo.toml" --release

(cd "${ROOT_DIR}/android" && ./gradlew assembleRelease --no-daemon)
APK="${ROOT_DIR}/android/app/build/outputs/apk/release/app-release-unsigned.apk"
test -s "${APK}"
echo "Built complete native APK: ${APK}"
shasum -a 256 "${APK}"
