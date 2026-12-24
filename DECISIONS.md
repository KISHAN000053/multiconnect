# Architecture & Stack Decisions

## Initial Technology Stack

| Component | Decision | Scope / Notes |
|---|---|---|
| Core language | Rust (stable, `edition = "2021"`) | Shared audio timeline, protocol, mixing, calibration, and clock math (`crates/core`) |
| Desktop UI | Slint | Cross-platform native-feeling UI for Windows, macOS, and Linux |
| Host media playback | GStreamer | Host-only integrated local-file player (video, audio, subtitles) |
| Android client & capture | Kotlin + `MediaCodec` + `AudioTrack` | Native Android playback and API 29+ `AudioPlaybackCapture` |
| Audio codec | `libopus` | Low-latency 48 kHz Opus frames over QUIC datagrams/streams |
| Resampling & DSP | `rubato`, `rustfft` | Per-device ±300 ppm drift resampling and FFT-based acoustic mark analysis |
| Transport & TLS | `quinn` + `rustls` | QUIC with ephemeral TLS 1.3 certificates (LAN-only) |
| Discovery | `mdns-sd` | Zero-config LAN room advertisement and discovery |
| Authentication | `opaque-ke` | Password-authenticated key exchange (OPAQUE) using offline QR/PIN |
| Serialization | `serde` | Control-plane and session state serialization |
| License | `MIT OR Apache-2.0` | Matches workspace `Cargo.toml` dual license |

## Phase 0 Feasibility Gates

Before advancing from Phase 0 to full feature implementation, the following gates must be verified:
1. **Core workspace & protocol**: `crates/core` compiles cleanly and passes unit tests for 48 kHz clock math, session epochs, and bounds-checked media datagrams.
2. **Host toolchain & media**: GStreamer development libraries (`gstreamer-1.0`) and Rust build tools available on host.
3. **Android NDK / SDK**: Android SDK/NDK availability verified for `cargo-ndk` cross-compilation.
4. **Source capture & isolation**: Platform `SourceAdapter` feasibility verified for host speaker suppression and Android `AudioPlaybackCapture` policy handling.
