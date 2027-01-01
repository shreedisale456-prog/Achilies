---
name: "Hermes Desktop"
description: "Nocturnal Darkroom engineering precision design system for Hermes Desktop, a local-first AI agent workbench."
---

## Overview

Hermes Desktop is a high-craft, local-first AI agent workbench built for developers and power users controlling the local Hermes CLI on Desktop Web and Windows 10. Its aesthetic direction pairs a **Nocturnal Darkroom** palette with **Linear-grade engineering precision**: calm, razor-sharp, high-contrast, and ultra-legible for long coding and research sessions.

Every surface is strictly opaque and flat. Depth comes from disciplined luminance steps (`#0B0B0B` -> `#121212` -> `#161616` -> `#1E1E1E`) and crisp `1px` hairline structural borders (`#242424`), never from translucency, blurs, or heavy drop shadows.

## Colors

The palette is mode-invariant dark-first. Brand and status accents are reserved strictly for interactive focus, active session state, and semantic tool/connection outcomes.

- **Canvas & Surfaces:** Obsidian (`#0B0B0B`) anchors the center stage and code canvas; elevated panels and sidebars step up to `#121212` and `#161616`; interactive hover and active rows step to `#1E1E1E`.
- **Borders:** Hairline `1px` structural dividers use `#242424`, with `#303036` for focused or interactive control outlines.
- **Text Hierarchy:** Primary text uses `#F5F5F7`, secondary labels and body prose use `#9A9AA2`, and muted metadata (timestamps, token counts, line numbers) uses `#63636B`.
- **Primary Brand Accent:** Electric Blue (`#0A84FF`) marks active tabs, primary send/approve actions, focus rings, and the active session indicator bar.
- **Danger & Interrupt Accent:** Crimson (`#FF3B30`) is reserved for the Stop streaming button, Deny tool action, and destructive warnings.
- **Status Semantics:** Connected / Approved green (`#30D158`) and Pending approval / Warning amber (`#FF9F0A`) communicate live daemon and tool-execution states.

```yaml
colors:
  canvas: "#0B0B0B"
  on-canvas: "#F5F5F7"
  surface: "#121212"
  on-surface: "#F5F5F7"
  surface-elevated: "#161616"
  on-surface-elevated: "#F5F5F7"
  surface-hover: "#1E1E1E"
  on-surface-hover: "#F5F5F7"
  surface-subtle: "#1A1A1D"
  on-surface-subtle: "#9A9AA2"
  border: "#242424"
  border-strong: "#34343A"
  text-primary: "#F5F5F7"
  text-secondary: "#9A9AA2"
  text-muted: "#63636B"
  primary: "#0A84FF"
  on-primary: "#0B0B0B"
  primary-tint: "#0D1D30"
  on-primary-tint: "#68B4FF"
  danger: "#FF3B30"
  on-danger: "#0B0B0B"
  danger-tint: "#241111"
  on-danger-tint: "#FF6961"
  success: "#30D158"
  on-success: "#0B0B0B"
  success-tint: "#0F2215"
  on-success-tint: "#4CD96E"
  warning: "#FF9F0A"
  on-warning: "#0B0B0B"
  warning-tint: "#1A1610"
  on-warning-tint: "#FFB340"
  diff-add-bg: "#102016"
  diff-add-text: "#7EE787"
  diff-remove-bg: "#251314"
  diff-remove-text: "#FFA198"
```

## Typography

Hermes Desktop uses a two-family system hosted on Google Fonts: **Inter** (substituting cleanly for Windows Segoe UI Variable across web and desktop) for all UI chrome, headings, and prose, and **JetBrains Mono** for code blocks, file paths, CLI commands, diffs, and telemetry readouts.

- **Tabular Numerals:** All timestamps, latency metrics (`14ms`), token throughput (`42 tok/s`), and diff line numbers apply `tabular-nums` so columns never jitter during live streaming.
- **Code Readability:** Monospace blocks render at `13px` with a generous `1.55` (`20px`) line-height.

```yaml
typography:
  headline-lg:
    fontFamily: "Inter"
    fontSize: 20px
    fontWeight: 600
    lineHeight: 28px
    letterSpacing: -0.3px
  headline-md:
    fontFamily: "Inter"
    fontSize: 16px
    fontWeight: 600
    lineHeight: 24px
    letterSpacing: -0.2px
  title-sm:
    fontFamily: "Inter"
    fontSize: 14px
    fontWeight: 600
    lineHeight: 20px
    letterSpacing: -0.1px
  body-md:
    fontFamily: "Inter"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 22px
    letterSpacing: 0px
  body-sm:
    fontFamily: "Inter"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 20px
    letterSpacing: 0px
  label-lg:
    fontFamily: "Inter"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 18px
    letterSpacing: 0px
  label-sm:
    fontFamily: "Inter"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 16px
    letterSpacing: 0.1px
  meta-xs:
    fontFamily: "Inter"
    fontSize: 11px
    fontWeight: 500
    lineHeight: 14px
    letterSpacing: 0.2px
  code-md:
    fontFamily: "JetBrains Mono"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 20px
    letterSpacing: 0px
  code-sm:
    fontFamily: "JetBrains Mono"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 18px
    letterSpacing: 0px
```

## Layout & Spacing

The application uses a persistent 3-pane desktop workbench shell locked to a `4px` / `8px` spacing grid:

- **Top Header Bar:** Fixed `44px` height spanning full viewport width (`1440px`), housing the app mark, live daemon connection pill, editable session title, model/provider selector, and right-rail / terminal drawer toggles.
- **Left Sidebar:** Fixed `248px` width (`#121212`) with collapsible support, housing the primary `+ New Session` action, session search, chronological session groups, and a compact bottom `Sessions | Files` switcher.
- **Center Stage:** Fluid center column (`#0B0B0B`) with a comfortable `780px` max-width reading measure for the streaming chat feed, tool trace cards, approval cards, and pinned multi-line composer.
- **Right Preview Rail:** Fixed `420px` width (`#121212`) with `Code / Diff`, `Markdown`, `Preview`, and `Files` tabs for side-by-side artifact inspection.

```yaml
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
  2xl: 32px
  header-h: 44px
  sidebar-w: 248px
  rail-w: 420px
```

## Elevation & Depth

Strictly **opaque flat surfaces only**. Glassmorphism, `backdrop-filter: blur()`, frosted translucency, neon glow shadows, and decorative purple gradients are forbidden. Visual separation is achieved exclusively through stepped neutral luminance (`#0B0B0B` base canvas, `#121212` sidebars, `#161616` elevated cards/composer, `#1E1E1E` hover/active states) paired with crisp `1px solid #242424` structural borders.

## Shapes

Sharp, disciplined geometry tailored for a developer tool:

- **Controls (`6px`):** Buttons, inputs, search fields, and tab pills use `6px` (`rounded-sm` / `rounded-DEFAULT`).
- **Containers (`8px`):** Tool trace cards, approval cards, code blocks, and the message composer use `8px` (`rounded-md`).
- **Overlays (`10px`):** Modals and command palettes use `10px` (`rounded-lg`).
- **Status Pills (`9999px`):** Connection indicators and compact language/status badges use full pill radii.

```yaml
rounded:
  xs: 4px
  sm: 6px
  DEFAULT: 6px
  md: 8px
  lg: 10px
  full: 9999px
```

## Motion & Micro-interaction

Motion is crisp, mechanical, and restrained. Hover transitions and toggle switches complete within `100ms` (`ease-out`), while collapsible tool-call trace bodies and drawer panels settle within `160ms`. Nothing loops or bounces, and no decorative shimmer or pulsing animations are used except a clean static status dot or subtle cursor caret during active token streaming.

```yaml
motion:
  state-change:
    duration: 100ms
    delay: 0ms
    timingFunction: ease-out
  panel-toggle:
    duration: 160ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
```

## Voice & Content Strategy

- **Tone:** Direct, technical, and unhurried. Zero marketing fluff, zero emojis, zero exclamation marks.
- **Capitalisation:** Sentence case for headings, tool descriptions, and status messages; Title Case for primary action buttons (`Approve Once`, `Always Allow in Workspace`, `New Session`).
- **Action Labels:** Explicit verb-object pairs (`Approve Once`, `Deny`, `Stop`, `Copy`, `Open`) with keyboard shortcut hints (`Esc`, `Ctrl+J`) where relevant.
- **Telemetry & Numbers:** Always monospace or `tabular-nums`, e.g., `14ms`, `42 tok/s`, `+18 / -6`, `v1.0.3`.

## Components

Component implementations live as individual HTML sticker sheet files in
`components/`. Each file contains the canonical, styled HTML components with
`<!-- COMPONENT: name -->` comment markers. Read each file before use.

- **Badge** → `@components/badge.html` — `badge-numeric`, `badge-dot`
- **Button** → `@components/button.html` — `button-primary`, `button-icon`, `button-with-icon`
- **Card** → `@components/card.html` — `card-elevated`, `card-action`, `card-interactive`, `card-interactive-2`
- **Input Field** → `@components/input-field.html` — `input-field-text`, `input-field-icon`
- **Tabs** → `@components/tabs.html` — `tabs-horizontal`, `tabs-with-icon`
