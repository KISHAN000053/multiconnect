<div align="center">

# MultiConnect

**Turn phones and laptops in the same room into a phase-aligned spatial cinema speaker array — zero cloud, local LAN only.**

[![Phase](https://img.shields.io/badge/Phase-0%20Active%20Build-amber?style=flat-square)](BUILD-STATUS.md)
[![Branch](https://img.shields.io/badge/Branch-multiconnect--build-blue?style=flat-square)](BUILD-STATUS.md)
[![Platforms](https://img.shields.io/badge/Platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux%20%C2%B7%20Android-2ea44f?style=flat-square)](#target-platform-matrix)
[![Stack](https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Slint%20%C2%B7%20Kotlin%20%C2%B7%20QUIC%20%C2%B7%20Opus-555555?style=flat-square)](#architecture)
[![Network](https://img.shields.io/badge/Network-Local--Only%20LAN-0969da?style=flat-square)](#privacy--non-goals)
[![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue?style=flat-square)](#license)

[The Experience](#the-experience) · [Architecture](#architecture) · [Engineering Pillars](#key-engineering-pillars) · [1-Minute Setup](#1-minute-hostel-setup-guide) · [Platform Matrix](#target-platform-matrix) · [Docs](#project-structure--docs)

</div>

> [!NOTE]
> **Active Initial Build (Phase 0 · `multiconnect-build`)**
> MultiConnect is currently in active initial build on the `multiconnect-build` branch. Prebuilt release binaries are not yet published, and platform/source compatibility matrices are unverified targets under active feasibility testing. See [BUILD-STATUS.md](BUILD-STATUS.md) and [COMPATIBILITY.md](COMPATIBILITY.md) for current ground truth.

---

## The Experience

Watching a movie together on a laptop in a dorm or living room usually means crowding around tiny built-in speakers. MultiConnect lets everyone in the room place their own laptop or phone around the seating area and turns them into a synchronized, role-aware spatial speaker system (Center, Left/Right, Surrounds) over local Wi-Fi or a phone hotspot.

MultiConnect treats **two source modes as first-class citizens**:

### 1. Share What I'm Watching (Live External Capture)
Stream audio directly from whatever is already playing on your host device — a browser tab, desktop media player, or supported mobile app — without switching players.
- **Tight live-latency budget**: Engineered for interactive/live playback where the host's screen and the room's speakers stay locked together.
- **Source-audio suppression**: Automatically mutes or isolates the captured source on the host when the platform OS supports per-app/per-process loopback isolation, preventing echo from the host's own speakers while leaving other system sounds untouched.
- **Capability-driven fallback**: Where an OS or app restricts isolated capture or audio suppression, MultiConnect surfaces clear guidance rather than failing silently.

### 2. Open a Movie (Integrated Local-File Player)
Load a local video file directly inside MultiConnect's built-in player for the highest playback stability and lip-sync precision.
- **Controlled timeline**: Frame-accurate playback state, seeking, and pause/resume synchronized across all room epochs.
- **Subtitles**: Built-in subtitle rendering on the host screen.
- **350 ms prebuffer**: Deterministic pre-roll buffer smooths Wi-Fi jitter before playout begins, allowing tighter synchronization and cleaner drift tracking than live capture.

---

## Architecture

MultiConnect separates **host media ingestion & mixing** from **per-device clock alignment & playout** over a zero-cloud, local-network QUIC transport:

```mermaid
flowchart LR
    A["Source / Local File (App Capture or Player)"] --> B["48 kHz Timeline & Epochs (Integer Sample Clock)"]
    B --> C["Role Mix & True-Peak Headroom (Spatial Roles + Limiter)"]
    C --> D["Opus + QUIC TLS 1.3 (LAN-Only Ephemeral Session)"]
    D --> E["Per-Device Drift Resampler & Native Output (Seat-Arrival Alignment)"]
```

- **48 kHz Integer Sample Timeline**: Every audio frame is anchored to a monotonic 64-bit nanosecond clock and a 48 kHz integer sample counter, scoped by `RoomEpoch` so seeks, pauses, and mode switches cleanly invalidate stale packets.
- **Role-Aware Mixing**: Spatial roles (e.g., Center dialogue, Front L/R, Rear/Surround) are mixed per connected speaker with true-peak headroom protection to prevent clipping on small laptop and phone drivers.
- **Opus over QUIC (TLS 1.3)**: Low-overhead, packet-loss-resilient audio frames delivered over local-network QUIC streams/datagrams.

---

## Key Engineering Pillars

### Seat-Arrival Acoustic Alignment & ±300 ppm Drift Correction
Consumer oscillators in laptops and phones drift relative to one another, and speakers sit at different physical distances from the viewer. MultiConnect combines a 4-timestamp (`c1, h2, h3, c4`) LAN clock offset/RTT estimator with acoustic arrival alignment at the listening seat, applying continuous adaptive resampling (±300 ppm range) so speakers stay phase-coherent without audible pitch wobble or buffer underruns.

### Guided 4-Mark Room Placement with Confidence Rejection
Instead of forcing users to measure distances with a tape measure or configure IP addresses, a guided 4-mark acoustic calibration locates each device in the room relative to the seating area.
- **Confidence rejection**: Poor signal-to-noise measurements or ambiguous reflections are automatically rejected and flagged for re-try rather than corrupting the spatial mix.
- **Quick manual fallback**: Users can assign or adjust speaker roles (Left, Center, Right, Surround) manually in seconds if the room is too noisy for acoustic placement.

### Zero-Cloud LAN-Only Security
Every session stays strictly on your local network (home Wi-Fi, dorm router, or phone hotspot):
- **Pinned-TLS room authentication**: The current custom X25519/HKDF/HMAC code-confirmation exchange runs inside fingerprint-pinned TLS. This is not OPAQUE or an independently audited PAKE. Use trusted QR invites; an 8-digit code is not a high-entropy credential.
- **Ephemeral TLS 1.3**: Self-signed, session-scoped certificates pinned via an offline QR code or short room code — no certificate authorities, no internet access required.

### Platform-Native `SourceAdapter`s
Capture and output are abstracted behind capability-driven `SourceAdapter` interfaces that report exact OS capabilities (`sample_rate`, `channels`, `timestamp_quality`, `can_mute_without_losing_capture`, `scope`, `controllable_pts`) so the core timeline and mixer adapt cleanly to Windows, macOS, Linux, and Android constraints.

---

## 1-Minute Hostel Setup Guide

1. **Connect to the same local network**: Put all laptops and phones on the same Wi-Fi network or a single phone's local hotspot (no internet connection required).
2. **Start the host**: Open MultiConnect on the laptop connected to the screen/projector, choose **Share what I'm watching** or **Open a movie**, and display the room QR code.
3. **Join from other devices**: Open MultiConnect on each friend's phone or laptop and scan the QR code (or enter the short room code).
4. **Place & calibrate**: Set the devices around the bed, desk, or couch, run the quick 4-mark room placement (or tap each device's role manually), and hit play.

---

## Target Platform Matrix

All platforms below are **target platforms currently in active development** (Phase 0). Compatibility and hardware coverage will be tracked in [COMPATIBILITY.md](COMPATIBILITY.md) as each platform passes verification.

| Platform | Target OS / Minimum Version | Role | Status |
| :--- | :--- | :--- | :--- |
| **Windows** | Windows 10 22H2 / Windows 11 (x64) | Host & Speaker | Target · In Progress |
| **macOS** | macOS 13+ (Apple Silicon & Intel) | Host & Speaker | Target · In Progress |
| **Linux** | Ubuntu 22.04+ (x64, PipeWire/Pulse) | Host & Speaker | Target · In Progress |
| **Android** | Android 8+ (Speaker) / API 29+ (App Audio Capture) | Host & Speaker | Target · In Progress |

---

## Privacy & Non-Goals

MultiConnect is built with strict boundaries:
- **No cloud relay**: Audio, video, and room metadata never leave your local network.
- **No accounts or telemetry**: No sign-ups, no analytics, no background phone-home.
- **No DRM bypass**: MultiConnect respects OS-level capture permissions (such as Android `ALLOW_CAPTURE_BY_NONE` / `PlaybackCapture` policies) and platform DRM boundaries.
- **No piracy links or content hosting**: MultiConnect is strictly a local playback and LAN speaker-synchronization tool.

---

## Project Structure & Docs

| Document | Purpose |
| :--- | :--- |
| [REQUIREMENTS.md](REQUIREMENTS.md) | End-to-end engineering requirement ledger mapped to code and verification evidence |
| [DECISIONS.md](DECISIONS.md) | Architecture, stack, and license decisions (Rust, Slint, Kotlin, QUIC, Opus) |
| [BUILD-STATUS.md](BUILD-STATUS.md) | Live phase status (`Phase 0 · Feasibility`), active branch, and next milestones |
| [COMPATIBILITY.md](COMPATIBILITY.md) | Source-by-platform capture & isolation matrix (currently unverified Phase 0 baseline) |
| [BLOCKERS.md](BLOCKERS.md) | Active tooling, environment, and platform blockers |

---

## License

Dual-licensed under **MIT OR Apache-2.0** (matching [Cargo.toml](Cargo.toml); see [DECISIONS.md](DECISIONS.md)).
