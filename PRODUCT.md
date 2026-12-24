# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

## Stack

Rust (workspace edition 2021) with Slint for cross-platform desktop UI (Windows, macOS, Linux; software-rendering fallback supported), GStreamer for host local-file playback, CPAL for host audio I/O, Quinn + Rustls + Opus for LAN-only QUIC transport, and Kotlin for Android speaker/capture clients.

## Users

- **Host:** A person in a dorm room, hostel, apartment, or living room with a laptop connected to a screen or projector, wanting room-filling movie audio without tinny built-in laptop speakers.
- **Guests (Speakers):** Friends in the same room with laptops or phones who join the local session to act as synchronized Left, Center, Right, or Surround speakers around the seating area.

## Product Purpose

MultiConnect turns phones and laptops in the same room into a phase-aligned spatial cinema speaker array over local Wi-Fi or a phone hotspot — with zero cloud relay, no accounts, and no internet connection required.

## Positioning

Unlike cloud-based watch-party tools or Bluetooth single-speaker links, MultiConnect synchronizes heterogeneous consumer devices on a 48 kHz integer sample clock with ±300 ppm drift resampling, seat-arrival acoustic alignment, and role-aware spatial mixing — all strictly over local LAN.

## Operating Context

- **Environment:** Dimly lit rooms, dorms, and living rooms where a movie or video is playing on a primary screen. (Inferred from brief/spec: dark cinema-room ambient lighting motivates the `#111416` dark surface.)
- **Two first-class source modes:**
  1. **Share what I'm watching:** Live external app/browser audio capture with source-audio suppression where OS permissions allow.
  2. **Open a movie:** Integrated local-file player with controlled timeline, subtitles, and 350 ms prebuffer.
- **Session flow:** Home → Invite / Join → Room Placement (4-mark acoustic calibration or manual role assignment) → Measure → Sound Check → Now Playing (Host) / Guest Playing (Speaker), with non-blocking Recovery states.

## Capabilities and Constraints

- **LAN-only security:** Offline QR code and 8-digit grouped join code (`XXXX-XXXX`) with 2-minute expiry, room lock, PAKE authentication, and ephemeral TLS 1.3.
- **Guided 4-mark placement & manual fallback:** Acoustic measurement gives one clear instruction at a time (`I'm ready` / `Stop sounds` / `Skip to manual`), rejects low-confidence measurements cleanly, and allows instant manual role assignment.
- **External vs. local playback:** External capture displays `"Playback controls are in your source app"` instead of fake transport buttons; local file playback exposes integrated transport controls and shortcuts.
- **Strict boundaries:** No cloud relay, no accounts, no telemetry, no DRM bypass, no piracy links.
- **Software-rendering fallback:** Desktop UI must run cleanly even without hardware GPU acceleration.

## Brand Commitments

- **Name:** MultiConnect
- **Voice:** Calm, plain-English, task-focused, honest about OS capabilities and measurement confidence. Controls name their action; errors name the problem and recovery path.
- **License:** Dual-licensed `MIT OR Apache-2.0`.

## Evidence on Hand

- `README.md`, `REQUIREMENTS.md`, `DECISIONS.md`, `BUILD-STATUS.md` in repository root.
- `crates/core` Phase 1 verified (22/22 unit tests, 2-hour seeded impairment simulation).
- Desktop UI (`crates/desktop`) is being built in Phase 2 against §7 UI requirements (all UI flows and state transitions verified by unit/state-machine tests; live audio/QUIC wiring follows in integration).

## Product Principles

1. **Operate-first clarity:** The interface disappears into the task — every screen shows only the current step, clear status, and direct recovery actions.
2. **Honest capability reporting:** Never fake playback controls for external apps or hide uncertain acoustic measurements; surface exact state and manual fallbacks.
3. **One-minute hostel setup:** Plain-language guidance, grouped 8-digit codes, and one-instruction-at-a-time calibration so non-technical friends can join in under a minute.
4. **Zero-cloud privacy:** Everything stays on the local network; no sign-in walls or remote dependencies.

## Accessibility & Inclusion

- Full keyboard navigation with visible `#72E5C4` focus rings on all interactive controls.
- Screen-reader support via Slint `accessible-role`, `accessible-label`, and `accessible-description` on all controls, status badges, and lists.
- Every spatial visualization (such as the Place room map) provides an equivalent accessible list/control representation.
- High-contrast dark palette (`#F4F2EC` on `#111416` and `#20262A` ≥ 4.5:1; dark ink `#0D1412` on `#72E5C4` primary buttons).
