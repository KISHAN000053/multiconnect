# Architecture & Stack Decisions

## Initial Technology Stack

| Component | Decision | Scope / Notes |
|---|---|---|
| Core language | Rust (stable, `edition = "2021"`) | Shared audio timeline, protocol, mixing, calibration, and clock math (`crates/core`) |
| Desktop UI | `slint 1.19.1` (`renderer-software` + `accessibility`) | Cross-platform UI for Windows, macOS, and Linux with software-rendering fallback |
| Host media playback | GStreamer `1.28.10` (`gstreamer 0.23.7`, `gstreamer-app 0.23.5`) | Host-only integrated local-file player (video, audio, subtitles); `appsink` decode verified |
| Host audio I/O | `cpal 0.15.3` | Cross-platform audio output; monotonic `OutputStreamTimestamp` verified on macOS 48 kHz stereo f32 |
| macOS capture (14.2+) | Core Audio Process Taps (`AudioHardwareCreateProcessTap` / `CATapDescription`) | Native per-process tap & mute behavior (`CATapMuteBehavior`); requires GUI `.app` TCC permission |
| Android client & capture | Kotlin + `MediaCodec` + `AudioTrack` | Native Android playback and API 29+ `AudioPlaybackCapture` |
| Audio codec | System `libopus` (`opus 1.6.1`) | Low-latency 48 kHz Opus frames over QUIC datagrams (`crates/transport/src/opus_codec.rs`) |
| Resampling & DSP | `rubato`, `rustfft` | Per-device ±300 ppm drift resampling and FFT-based acoustic mark analysis |
| Transport & TLS | `quinn` + `rustls` (TLS 1.3-only, 0-RTT disabled) | QUIC with ephemeral TLS 1.3 certificates & SHA-256 leaf fingerprint pinning (LAN-only) |
| Discovery | `mdns-sd` | Zero-config LAN room advertisement and discovery |
| Authentication | Custom `X25519 + HKDF-SHA256 + HMAC-SHA256` code confirmation | Bound to `(PROTOCOL_VERSION, room_id, cert_fingerprint, code)` inside fingerprint-pinned TLS; not OPAQUE or independently audited PAKE |
| Serialization | `serde` | Control-plane and session state serialization |
| License | `MIT OR Apache-2.0` | Matches workspace `Cargo.toml` dual license |

## Phase 0 Feasibility Gates

Before advancing from Phase 0 to full feature implementation, the following gates must be verified:
1. **Core workspace & protocol**: `crates/core` compiles cleanly and passes unit tests for 48 kHz clock math, session epochs, and bounds-checked media datagrams.
2. **Host toolchain & media**: GStreamer development libraries (`gstreamer-1.0`) and Rust build tools available on host.
3. **Android NDK / SDK**: Android SDK/NDK availability verified for `cargo-ndk` cross-compilation.
4. **Source capture & isolation**: Platform `SourceAdapter` feasibility verified for host speaker suppression and Android `AudioPlaybackCapture` policy handling.
