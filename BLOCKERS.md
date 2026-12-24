# Blockers

## Active Blockers

### BLK-01: GitHub CLI (`gh`) TLS & Token Failure
- **Component:** `gh` CLI (system `gh` and plugin wrapper `/Users/kishan/.gemini/config/plugins/github/skills/github/scripts/gh`)
- **Observed Errors:**
  - `gh auth status`: `Failed to log in to github.com using token (GH_TOKEN)` — `The token in GH_TOKEN is invalid.`
  - `gh repo view` / `gh repo clone`: `Post "https://api.github.com/graphql": tls: failed to verify certificate: x509: “api.github.com” certificate is not trusted`
- **Impact:** Remote GitHub API queries, issue/PR management, and release operations via `gh` are blocked.
- **Workaround / Status:** Local `git` (`git ls-remote`, `git clone`) succeeded against `https://github.com/KISHAN000053/multiconnect.git`, so local repository initialization, development, and testing on `multiconnect-build` are unblocked.

### BLK-02: Android NDK Missing
- **Component:** Android NDK (`~/Library/Android/sdk/ndk`)
- **Observed State:** `sdkmanager`, `platform-tools` (37.0.1), `build-tools` (34.0.0, 35.0.0, 36.0.0), and `platforms` (`android-35`, `android-37.0`) are installed, and `cargo-ndk 4.1.2` is installed, but `~/Library/Android/sdk/ndk` is absent.
- **Impact:** Android Rust cross-compilation via `cargo-ndk` is blocked until an NDK package is installed (e.g. `sdkmanager "ndk;<version>"`).
- **Workaround / Status:** Host macOS Rust, GStreamer, and core crate development/testing proceed independently.
