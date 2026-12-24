# Blockers

## Active Blockers

### BLK-01: GitHub CLI (`gh`) TLS & Token Failure
- **Component:** `gh` CLI (system `gh` and plugin wrapper `/Users/kishan/.gemini/config/plugins/github/skills/github/scripts/gh`)
- **Observed Errors:**
  - `gh auth status`: `Failed to log in to github.com using token (GH_TOKEN)` — `The token in GH_TOKEN is invalid.`
  - `gh repo view` / `gh repo clone`: `Post "https://api.github.com/graphql": tls: failed to verify certificate: x509: “api.github.com” certificate is not trusted`
- **Impact:** Remote GitHub API queries, issue/PR management, and release operations via `gh` are blocked.
- **Workaround / Status:** Local `git` (`git ls-remote`, `git clone`) succeeded against `https://github.com/KISHAN000053/multiconnect.git`, so local repository initialization, development, and testing on `multiconnect-build` are unblocked.

### BLK-02: Android NDK & Gradle Missing on Host
- **Component:** Android NDK (`~/Library/Android/sdk/ndk`) and `gradle` / `kotlinc` / `android/gradlew`
- **Observed State:** `sdkmanager`, `platform-tools` (37.0.1), `build-tools` (34.0.0, 35.0.0, 36.0.0), and `platforms` (`android-35`, `android-37.0`) are installed, and `cargo-ndk 4.1.2` is installed, but `~/Library/Android/sdk/ndk`, `gradle`, `kotlinc`, and `android/gradlew` are absent on the host.
- **Impact:** Android Rust `.so` cross-compilation via `cargo-ndk` and Kotlin/APK compilation via Gradle are blocked on this host until NDK and Gradle are installed.
- **Workaround / Status:** `crates/android-jni` compiles and passes host unit tests (`3/3`, 0 clippy warnings), and the `android/` Kotlin project scaffold is complete for CI/Android Studio builds.

### BLK-03: macOS Headless Audio Capture TCC Prompt (`kTCCServiceAudioCapture`)
- **Component:** macOS Core Audio Process Tap IOProc (`tools/probe-capture/`)
- **Observed State:** `AudioHardwareCreateProcessTap`, `CATapDescription`, and `AudioHardwareCreateAggregateDevice` succeed headless, but `AudioDeviceCreateIOProcIDWithBlock` blocks synchronously in `coreaudiod` while `tccd` issues an interactive `AUTHREQ_PROMPTING` for `kTCCServiceAudioCapture` ("System Audio Recording Only"). `probe-capture` times out cleanly after 5s and reports `TCC_AUDIO_CAPTURE_REQUIRED`.
- **Impact:** Live PCM sample capture, IOProc timestamp monotonicity, and runtime `canMuteWithoutLosingCapture` verification cannot complete in a headless CLI run.
- **Workaround / Status:** Requires a GUI `.app` bundle with `NSAudioCaptureUsageDescription` where the user can interactively grant "System Audio Recording Only" permission.
