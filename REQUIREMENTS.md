# MultiConnect Requirements Ledger

This ledger tracks every core requirement from the MultiConnect specification through implementation and verification.

| ID | Area | Plan Section | Code Location | Check | Evidence | Status |
|---|---|---|---|---|---|---|
| REQ-01 | Source capture (external app/browser audio & live latency) | §4A | `crates/core/src/source.rs` (trait), `tools/probe-capture/` | Adapter unit & macOS tap probe | `probe-capture` detects Core Audio taps at 48 kHz; IOProc blocked headless by TCC (`BLK-03`) | Phase 0 Probed |
| REQ-02 | Source isolation (host speaker suppression without losing capture) | §4A | Platform `SourceAdapter` implementations TBD | Isolation & mute-retention check | `CATapMuteBehavior.muted` tap created in `probe-capture`; runtime PCM unverified headless (`BLK-03`) | Phase 0 Probed |
| REQ-03 | Integrated local-file player (controlled timeline, subtitles, 350 ms prebuffer) | §4 / §5.1 | `tools/probe-media/` (GStreamer `appsink` probe) | Playback & prebuffer seek tests | `appsink` decoded 48 kHz F32LE + RGBA video from `test_clip.mp4` | Phase 0 Probed |
| REQ-04 | Joining & discovery (QR code / 8-digit PIN, LAN-only bounds) | §6 | `crates/transport/src/invite.rs`, `crates/desktop/` | `cargo test -p multiconnect-transport` | `OfflineInvite` rejects loopback/public/multicast/expired; Join & Invite UI tested | Verified (Phase 2) |
| REQ-05 | Security (PAKE auth, ephemeral QUIC TLS 1.3, offline QR pin) | §6 | `crates/transport/src/auth.rs`, `quic.rs` | `cargo test -p multiconnect-transport` (`loopback_e2e`) | `PinnedCertVerifier`, 0-RTT disabled, X25519+HKDF-SHA256 PAKE, wrong-pin rejected | Verified (Phase 2) |
| REQ-06 | Room placement (guided 4-mark calibration, confidence rejection, manual fallback) | §5.2 | `crates/core/src/calibration.rs` (stubs) | Confidence threshold & fallback unit tests | — | In Progress (Phase 0) |
| REQ-07 | Mixing & headroom (role mix, true-peak limiter, no clipping) | §5.3 | `crates/core/src/mix.rs` (stubs) | Headroom & peak-limiting unit tests | — | In Progress (Phase 0) |
| REQ-08 | Timing & drift (48 kHz integer timeline, 4-timestamp clock sync, ±300 ppm drift) | §5.1 | `crates/core/src/clock.rs`, `resampler.rs`, `playout.rs`, `tools/sim/` | `cargo test --workspace` & 2h sim (`--seed 42`) | 22/22 tests, clippy 0 warnings; 2h sim `rms=12.033ms`, `p99=29.562ms`, `max_resync=150ms`, `overruns=0` | Phase 1 Verified |
| REQ-09 | Reconnection & recovery (epoch fencing, jitter buffer, reconnect grants) | §8 | `crates/core/src/session.rs`, `crates/transport/src/auth.rs`, `tests/loopback_e2e.rs` | `cargo test -p multiconnect-transport` | Seek epoch reset + stale-epoch rejection; 30s reconnect grant invalidated on kick/end | Verified (Phase 2) |
| REQ-10 | Accessibility & UI (clear role controls, keyboard/screen-reader labels, status) | §7 | `crates/desktop/`, `PRODUCT.md`, `DESIGN.md` | `cargo test --manifest-path crates/desktop/Cargo.toml` | 9/9 tests passed (8 state-machine + headless `1280x800` & `640x800` software render) | Verified (Phase 2) |
| REQ-11 | Four-platform builds (Windows 10/11 x64, macOS 13+, Linux Ubuntu 22.04+, Android 8+/API 29+) | §4 / §10 | CI & platform targets TBD | Cross-platform build & smoke checks | — | Planned |
| REQ-12 | Privacy & non-goals (LAN-only, zero cloud relay, no accounts, no DRM bypass) | §4A / §6 | Architecture-wide | Network & policy audit (no outbound telemetry) | — | Planned |
