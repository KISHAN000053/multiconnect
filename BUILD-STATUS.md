# Build Status

- **Current Phase:** `Phases 0–7 Core & Scaffolds Complete (Host Verified)` on `multiconnect-build`
- **Active Branch:** `multiconnect-build`
- **Remote Origin:** `https://github.com/KISHAN000053/multiconnect.git`

## Repository State
- **Total Verified Tests:** **57 passed, 0 failed, 0 ignored**, **0 clippy warnings** across all Rust crates:
  - Workspace (`crates/core`, `crates/transport`, `tools/sim`): `33 passed` (`26` core + `6` transport unit + `1` `loopback_e2e`), `cargo clippy --workspace --all-targets -- -D warnings` clean.
  - `crates/desktop` (Slint UI): `9 passed` (including headless software render `1280x800` & `640x800`), clippy clean.
  - `crates/android-jni` (JNI bridge): `3 passed`, clippy clean.
  - `crates/capture` (Platform adapters, delayed viewer, loop guard): `12 passed`, clippy clean.
- **2-Hour Seeded Impairment Sim** (`cargo run --release -p multiconnect-sim -- --seed 42`):
  - Historical run recorded `overruns=0`; latest rerun on this checkout produced `underruns=2858`, `late_drops=22014`, `overruns=0`, `resyncs=11`, `rms_error_ms=12.033`, `p99_error_ms=29.562`, `max_resync_ms=150`. This remains a seeded simulation, not an acoustic measurement.
- **Implemented Crates, Apps, Docs & Scaffolds:**
  - Crates: `crates/core`, `crates/transport`, `crates/desktop`, `crates/android-jni`, `crates/capture`
  - Probes & Sim: `tools/probe-capture`, `tools/probe-media`, `tools/sim`
  - Android & Companion: `android/` (Gradle Kotlin DSL + Kotlin services/UI), `companion/chromium/` (MV3 extension + native messaging manifest)
  - Docs & Scaffolds: `README.md`, `PRODUCT.md`, `DESIGN.md`, `REQUIREMENTS.md`, `DECISIONS.md`, `BUILD-STATUS.md`, `BLOCKERS.md`, `COMPATIBILITY.md`, `docs/one-minute-setup.md`, `.github/workflows/ci.yml`, `packaging/`
- **Android Real-Device Verification & Release APK:**
  - `10BG3U2LM4002ZB` (`I2507`, Android 16 / SDK 36, `arm64-v8a`): `app-debug.apk` (`5.0M`, SHA-256 `8a62596f4b715a73733443d70f592789c7637f717655d0264304c731490d5025`) installed and cold-launched (`1139 ms`, PID `29786`, no crash).
  - `AYAV6R4202005102` (`CRT-NX1`, Android 15 / SDK 35, `arm64-v8a`, `1080x2388`): `app-debug.apk` installed and cold-launched (`1123 ms`, PID `31180`, zero `logcat` crashes); `uiautomator` verified `content-desc` and `48dp` (`144px`) touch targets on `btnJoinRoom`, `btnShareWatching`, `btnOpenMovie`.
  - Unsigned release APK (`gradle assembleRelease`): `android/app/build/outputs/apk/release/app-release-unsigned.apk` (`3.9M`, SHA-256 `dd9b04f107cff0eecdfc9d2342a7ff961d948b7e9b75968add50281ba9135687`).
- **Desktop Release Binary (macOS arm64):**
  - `crates/desktop/target/release/multiconnect-desktop` (`15M`, SHA-256 `85d32e48013c7c6992ca4c477d6d54338f5424b18f2be6a10084791af8580eaa`).
- **`BLK-01` (GitHub CLI):** **Resolved** (`gh` authenticated as `KISHAN000053`, CI & release workflows active).
- **`codebase-memory-mcp`:** Indexed `77` files, `1417` nodes, `4817` edges, `0` parse errors.
- **Host Toolchains Verified:** `gstreamer 1.28.10`, `opus 1.6.1`, `cargo-ndk 4.1.2`, `gradle 9.9.4`, Temurin JDK 17. `adb` was previously used for `I2507` and `CRT-NX1`, but could not start in this managed session.

## Next Actions
1. Install Android NDK (`~/Library/Android/sdk/ndk`) + Rust `aarch64-linux-android` stdlib target (`rustup`) to bundle `libmulticonnect_android_jni.so` (`BLK-02`).
2. Verify live macOS `kTCCServiceAudioCapture` IOProc inside a signed GUI `.app` bundle with `NSAudioCaptureUsageDescription` (`BLK-03`).
3. Run multi-device LAN/hardware QA across macOS, Windows, Linux, and Android targets.

## 2026-12-24 implementation checkpoint
- The desktop host now creates a private-interface QUIC room, generates a real `MC1` invite payload, performs the existing PAKE admission exchange, and streams a lawful generated 440 Hz fixture in 5 ms Opus RLD packets. This is a transport fixture, not external movie capture.
- Android now passes room ID, invite code and certificate pin through JNI, performs the guest control handshake, and refuses to show the speaker screen unless the native pipeline and QUIC connection succeed. The numeric-code-only path is explicitly rejected because it cannot locate a LAN endpoint.
- The desktop QR is now generated from the complete invite payload using a real QR encoder rather than the previous deterministic placeholder matrix.
- Verified in this checkout: desktop clippy/tests `9/9`; Android JNI clippy/tests `3/3`; workspace tests `33/33`; capture tests `12/12`; Android Gradle debug compile with Temurin JDK 17; macOS ad-hoc `.app.zip` packaging.
- Not verified: native Android `.so` inside an APK, a real-device join, captured movie audio, picture-to-sound latency, speaker-to-speaker offset, source-app compatibility, or WAN-blocked packet capture. Do not read this checkpoint as an acoustic or real-device result.

## Android CI gate

The Android job is not proof of a native APK unless both target JNI
libraries are packaged and verified. Earlier run 51656184080 marked
Android green after skipping NDK/Gradle. This branch makes the APK step
mandatory and validates the included ELF ABI headers and Opus notice.

Repeatable developer path (JDK 17, Gradle 8.9, Android SDK platform 35,
build-tools 34.0.0, NDK 27.0.12077973, CMake, Python 3, Rust, curl):

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk --version 4.1.2 --locked
export ANDROID_NDK_HOME="${ANDROID_HOME}/ndk/27.0.12077973"
packaging/build-android.sh debug
# or packaging/build-android.sh release (unsigned)
```

Install the SDK/NDK through Android Studio/SDK Manager with its required
license acceptance first. The script downloads the upstream Opus 1.6.1
source with the published SHA-256 check and builds static copies for both
ABIs rather than linking host libopus. A successful run verifies the APK
and prints its digest; CI must upload the debug artifact or fail. The
Android build still does not prove a physical phone can join or play audio;
real device networking, capture, and acoustic tests remain separate gates.
