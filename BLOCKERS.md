# Blockers

## Active Blockers

### BLK-01: GitHub CLI (`gh`) TLS & Token Failure — **RESOLVED**
- **Component:** `gh` CLI (system `gh` and plugin wrapper `/Users/kishan/.gemini/config/plugins/github/skills/github/scripts/gh`)
- **Resolution:** Plugin `gh` wrapper now authenticates cleanly as `KISHAN000053` (`repo`, `workflow`, `read:org`, `gist`) and `gh repo view` / `gh api` succeed against `github.com`.

### BLK-02: Android NDK & Rust Android Target Missing on Host
- **Component:** Android NDK (`~/Library/Android/sdk/ndk`) and Rust `aarch64-linux-android` stdlib target (`rustup`)
- **Observed State:** `gradle 9.9.4` + Temurin JDK 17 successfully built `app-debug.apk` (`5.0M`), which installed and cold-launched on `I2507` (Android 16 / SDK 36, `10BG3U2LM4002ZB`). However, `~/Library/Android/sdk/ndk` is not installed and Homebrew `rustc 1.100.0` lacks `aarch64-linux-android` / `armv7-linux-androideabi` stdlib targets.
- **Impact:** Native `libmulticonnect_android_jni.so` cross-compilation via `cargo-ndk` is blocked on this host (`NativeBridge.kt` guards `UnsatisfiedLinkError` cleanly so the Kotlin UI/APK launches without crashing).
- **Workaround / Status:** `crates/android-jni` passes host unit tests (`3/3`, 0 clippy warnings) and the `android/` APK builds and launches on real hardware; bundling `.so` awaits NDK + `rustup` Android targets.

### BLK-03: macOS Headless Audio Capture TCC Prompt (`kTCCServiceAudioCapture`)
- **Component:** macOS Core Audio Process Tap IOProc (`tools/probe-capture/`)
- **Observed State:** `AudioHardwareCreateProcessTap`, `CATapDescription`, and `AudioHardwareCreateAggregateDevice` succeed headless, but `AudioDeviceCreateIOProcIDWithBlock` blocks synchronously in `coreaudiod` while `tccd` issues an interactive `AUTHREQ_PROMPTING` for `kTCCServiceAudioCapture` ("System Audio Recording Only"). `probe-capture` times out cleanly after 5s and reports `TCC_AUDIO_CAPTURE_REQUIRED`.
- **Impact:** Live PCM sample capture, IOProc timestamp monotonicity, and runtime `canMuteWithoutLosingCapture` verification cannot complete in a headless CLI run.
- **Workaround / Status:** Requires a GUI `.app` bundle with `NSAudioCaptureUsageDescription` where the user can interactively grant "System Audio Recording Only" permission.
