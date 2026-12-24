---
name: MultiConnect Desktop
description: Operate-mode spatial cinema speaker array interface for local LAN sessions.
colors:
  cinema-obsidian: "#0B0F10"
  slate-surface: "#151B1D"
  slate-elevated: "#1D272A"
  slate-border: "#2C3A3E"
  warm-ivory: "#F7F3EA"
  muted-ash: "#AEB9BA"
  signal-teal: "#65E6C5"
  signal-teal-hover: "#8AF0D5"
  teal-ink: "#071512"
  amber-action: "#F6B84B"
  amber-action-hover: "#FFCC72"
  amber-ink: "#1B1407"
  amber-caution: "#F6B84B"
  coral-alert: "#FF9288"
typography:
  headline:
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif"
    fontSize: "20px"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.01em"
  title:
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif"
    fontSize: "16px"
    fontWeight: 600
    lineHeight: 1.3
  body:
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.45
  label:
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif"
    fontSize: "12px"
    fontWeight: 600
    lineHeight: 1.3
    letterSpacing: "0.02em"
  tabular-code:
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace"
    fontSize: "22px"
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: "0.08em"
rounded:
  sm: "6px"
  md: "10px"
  lg: "14px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "16px"
  lg: "24px"
  xl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.amber-action}"
    textColor: "{colors.amber-ink}"
    rounded: "{rounded.sm}"
    padding: "10px 18px"
    height: "40px"
  button-primary-hover:
    backgroundColor: "{colors.amber-action-hover}"
    textColor: "{colors.amber-ink}"
  button-secondary:
    backgroundColor: "{colors.slate-surface}"
    textColor: "{colors.warm-ivory}"
    rounded: "{rounded.sm}"
    padding: "10px 16px"
    height: "40px"
  button-danger:
    backgroundColor: "{colors.coral-alert}"
    textColor: "{colors.teal-ink}"
    rounded: "{rounded.sm}"
    padding: "10px 16px"
    height: "40px"
  surface-panel:
    backgroundColor: "{colors.slate-surface}"
    textColor: "{colors.warm-ivory}"
    rounded: "{rounded.md}"
    padding: "16px"
---

# Design System: MultiConnect Desktop

## Overview

**Creative North Star: "The Projection Booth Console"**

MultiConnect Desktop is an **Operate-mode** utility designed for dimly lit living rooms and dorms where friends are setting up a movie. The interface stays calm, legible, and restrained so it never competes with the screen or delays playback.

Rather than decorative chrome, MultiConnect uses a low-glare obsidian canvas (`#0B0F10`), raised slate surfaces (`#151B1D`) with crisp `1px` structural borders (`#2C3A3E`), warm ivory typography (`#F7F3EA`), amber for the next important action, and teal for trusted room status and focus.

**Key Characteristics:**
- Dark-room friendly contrast without harsh pure-black/pure-white glare.
- Single-family system sans typography with monospace/tabular digits for room codes, countdowns, and millisecond timing offsets.
- Predictable 64 px top bar, flexible workspace + 320 px guest rail, and anchored bottom action row.
- Full keyboard and screen-reader parity, including an accessible list equivalent for the spatial room map.

## Colors

Restrained semantic palette tuned for dark-room legibility and ≥ 4.5:1 contrast.

### Primary & Semantic
- **Amber Action** (`#F6B84B`): The next important CTA, such as starting a room or opening the local movie. Always paired with **Amber Ink** (`#1B1407`) text for high contrast.
- **Signal Teal** (`#65E6C5`): Verified room status, active selections, and `2px` keyboard focus rings. Always paired with **Teal Ink** (`#071512`) text for high contrast.
- **Amber Caution** (`#F6B84B`): Uncertain acoustic measurement badges, expiry warnings, and non-fatal recovery notices.
- **Coral Alert** (`#FF9288`): Connection errors, rejected pins, failed measurements, and destructive actions (`Stop sharing`, `Leave`).

### Neutral
- **Cinema Obsidian** (`#0B0F10`): Primary window background.
- **Slate Surface** (`#151B1D`): Raised cards, guest list sidebar, top bar, and secondary buttons.
- **Slate Elevated** (`#1D272A`): Hover states and interactive list rows.
- **Slate Border** (`#2C3A3E`): `1px` structural dividers and card outlines.
- **Warm Ivory** (`#F7F3EA`): Primary text and active icons.
- **Muted Ash** (`#AEB9BA`): Secondary labels, helper copy, and inactive metadata.

## Typography

- **System Sans** (`system-ui` / OS native sans): Used for all headings, labels, body copy, and buttons. No display/decorative fonts.
- **Fixed Scale:**
  - Headline: `20px` SemiBold (screen titles)
  - Title: `16px` SemiBold (panel headers, card titles)
  - Body: `14px` Regular (instructions, guest rows, error messages)
  - Label: `12px` SemiBold (badges, keyboard shortcut hints, field labels)
  - Tabular Code / Metrics: `22px` Bold monospace for 8-digit join codes (`XXXX-XXXX`), `14px` tabular figures for countdowns (`01:59`), speaker numbers (`#1`), and timing offsets (`+12 ms`).

## Layout

- **Desktop Target (1280×800):**
- **Top Bar (68 px height):** App identity, local-room badge, current room/step indicator, room lock & status summary, and quick navigation.
  - **Main Split:** Flexible left workspace (room diagram, calibration step, QR/Join form, or playback surface) paired with a fixed **320 px** right-hand accessible Guest List panel.
  - **Bottom Action Row:** Anchored contextual primary/secondary actions (e.g., `Back`, `Continue`, `Stop sharing`).
- **Responsive Stack (< 800 px width):**
  - Collapses the two-column split into a single vertical stack with the primary workspace above the guest list so controls remain reachable without horizontal scrolling.
- **Recovery Banner:** Non-blocking inline banner pinned directly beneath the top bar when a peer drops, a clock resync occurs, or host/guest recovery is active.

## Elevation & Depth

- **Tonal layering + `1px` borders:** Surfaces separate through `#0B0F10` → `#151B1D` → `#1D272A` with `1px solid #2C3A3E` borders. Avoid heavy drop shadows that muddy dark-room UI.
- **Focus rings:** All focusable controls render a crisp `2px` `#65E6C5` border/ring on keyboard focus.

## Shapes

- **Buttons & Inputs:** `6px` corner radius (`sm`), `40px` minimum hit height for comfortable pointer and keyboard use.
- **Panels & Cards:** `10px`–`14px` corner radius (`md` / `lg`).
- **Status Badges & Role Chips:** `999px` pill radius (`pill`).

## Components

- **Top Bar:** 64 px bar with MultiConnect wordmark, current screen pill, room code/expiry chip when active, and screen switcher/demo helper.
- **Guest List (320 px):** Accessible list of connected devices showing numbered badge (`1`, `2`, ...), device name, assigned spatial role (`Center`, `Left`, `Right`, `Surround`), verification state (`Verified` / `Uncertain` / `Connecting`), and mute/kick/role actions.
- **Action Buttons:** Consistent `40px` height across primary (`#F6B84B`), secondary (`#151B1D` + `#2C3A3E` border), and danger (`#FF9288`) variants.
- **Room Map (Place):** Visual spatial canvas with Screen at top, Seat direction arrow in the middle, and numbered device nodes — paired with an equivalent accessible list of numbered devices and role selectors.
- **QR & Code Card (Invite):** Crisp geometric QR matrix canvas + grouped 8-digit code (`4829-1047`) + tabular countdown timer + `Lock room` toggle.
- **Recovery Banner:** Inline alert strip with `#FFD27A` or `#FF9288` accent, plain-English reason, and direct `Retry` / `Dismiss` action.

## Do's and Don'ts

- **Do** keep one instruction at a time on the Measure screen (`I'm ready`, `Stop sounds`, `Skip to manual`).
- **Do** show `"Playback controls are in your source app"` when sharing an external app instead of rendering non-functional play/pause buttons.
- **Don't** use emoji or raw Unicode glyphs as UI icons when crisp geometric shapes or clear text labels work better.
- **Don't** hide uncertain measurements; badge them in `#FFD27A` and offer `Fine tune` timing.
- **Don't** block the UI with modal dialogs for recoverable network hiccups; use the inline Recovery banner.
