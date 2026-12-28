#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
JNI_OUT="${ROOT_DIR}/android/app/src/main/jniLibs"

case "${1:-release}" in
    release) task=assembleRelease; apk=app-release-unsigned.apk ;;
    debug) task=assembleDebug; apk=app-debug.apk ;;
    *) echo "Usage: $0 [debug|release]" >&2; exit 2 ;;
esac

: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to an installed Android NDK}"
test -f "${ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake" || {
    echo "Invalid ANDROID_NDK_HOME: missing NDK CMake toolchain" >&2; exit 1;
}
for tool in cargo cargo-ndk cmake curl python3; do
    command -v "${tool}" >/dev/null || { echo "${tool} is required" >&2; exit 1; }
done
if [ -x "${ROOT_DIR}/android/gradlew" ]; then
    gradle_command="./gradlew"
else
    command -v gradle >/dev/null || {
        echo "Gradle 8.9 is required (repository has no Gradle wrapper)" >&2; exit 1;
    }
    gradle_command="gradle"
fi

# Android cannot link the desktop machine's libopus. Compile the same pinned
# release for each supported ABI before building the JNI library.
OPUS_VERSION=1.6.1
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
work_dir="$(mktemp -d "${TMPDIR:-/tmp}/multiconnect-android.XXXXXX")"
trap 'rm -rf -- "${work_dir}"' EXIT
archive="${work_dir}/opus.tar.gz"
curl --fail --location --retry 3 --output "${archive}" \
    "https://downloads.xiph.org/releases/opus/opus-${OPUS_VERSION}.tar.gz"
python3 - "${archive}" "${OPUS_SHA256}" <<'PY'
import hashlib
import sys
from pathlib import Path
if hashlib.sha256(Path(sys.argv[1]).read_bytes()).hexdigest() != sys.argv[2]:
    raise SystemExit("Opus archive checksum mismatch")
PY
tar -xzf "${archive}" -C "${work_dir}"
export MULTICONNECT_ANDROID_OPUS_DIR="${work_dir}/opus-install"
for abi in arm64-v8a armeabi-v7a; do
    cmake -S "${work_dir}/opus-${OPUS_VERSION}" -B "${work_dir}/build-${abi}" \
        -DCMAKE_TOOLCHAIN_FILE="${ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake" \
        -DANDROID_ABI="${abi}" -DANDROID_PLATFORM=android-26 \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
        -DBUILD_SHARED_LIBS=OFF -DOPUS_BUILD_SHARED_LIBRARY=OFF \
        -DOPUS_BUILD_TESTING=OFF -DOPUS_BUILD_PROGRAMS=OFF \
        -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_INSTALL_PREFIX="${MULTICONNECT_ANDROID_OPUS_DIR}/${abi}"
    cmake --build "${work_dir}/build-${abi}" --parallel 2
    cmake --install "${work_dir}/build-${abi}"
    test -s "${MULTICONNECT_ANDROID_OPUS_DIR}/${abi}/lib/libopus.a"
done

cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -o "${work_dir}/jniLibs" \
    build --manifest-path "${ROOT_DIR}/crates/android-jni/Cargo.toml" --locked --release

# Only replace our JNI binaries after both have been successfully built; keep
# other files in jniLibs intact.
for abi in arm64-v8a armeabi-v7a; do
    test -s "${work_dir}/jniLibs/${abi}/libmulticonnect_android_jni.so"
done
for abi in arm64-v8a armeabi-v7a; do
    mkdir -p "${JNI_OUT}/${abi}"
    cp "${work_dir}/jniLibs/${abi}/libmulticonnect_android_jni.so" "${JNI_OUT}/${abi}/"
done

# Preserve the third-party notice alongside the statically linked native library.
notice_dir="${ROOT_DIR}/android/app/src/main/assets/third-party"
mkdir -p "${notice_dir}"
cp "${work_dir}/opus-${OPUS_VERSION}/COPYING" "${notice_dir}/opus-COPYING.txt"

(cd "${ROOT_DIR}/android" && "${gradle_command}" "${task}" --no-daemon)
APK="${ROOT_DIR}/android/app/build/outputs/apk/${1:-release}/${apk}"
python3 "${ROOT_DIR}/packaging/verify-android-apk.py" "${APK}"
echo "Built and verified native APK: ${APK}"
