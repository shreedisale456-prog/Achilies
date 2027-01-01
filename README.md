# Harness-1.2 - By shree

> **A lightweight, hardware-respectful, local-first AI Agent Desktop Workbench & 3-Tier Autonomous Harness for Windows 10/11 x64.**

---

## One-Command Download & Install (Windows x64)

Run this single command in **PowerShell** to download the latest portable release (`hermes-desktop.exe` + MCP bridge + docs), extract it to `%LOCALAPPDATA%\Harness-1.2`, create a Desktop shortcut, and launch:

```powershell
irm https://raw.githubusercontent.com/shreedisale456-prog/Harness-1.2-By-Shree/main/install.ps1 | iex
```

Or download the portable `.zip` directly with `curl.exe`:

```powershell
curl.exe -L -o Harness-1.2-Win10-x64-Portable.zip https://github.com/shreedisale456-prog/Harness-1.2-By-Shree/releases/latest/download/Harness-1.2-Win10-x64-Portable.zip
```

---

## Detailed Summary

**Harness-1.2 - By shree** (built on **Hermes Desktop `v1.0.5`**) is a native desktop command center and orchestration harness for **Hermes Agent** (`tui_gateway`). Instead of running AI agents inside fragile browser tabs or heavy Electron wrappers that eat gigabytes of RAM, Harness-1.2 pairs a **Rust + Tauri v2** native core with a crisp, **Nocturnal Darkroom** React/TypeScript workbench.

It enables a **3-Tier Autonomous Command Chain**:
1. **Tier 1 — Supervisor:** High-level architectural reasoning and milestone review.
2. **Tier 2 — Manager (Antigravity / MCP Client):** Connects via `mcp/hermes_supervisor_mcp.mjs` to create sessions, dispatch tasks, inspect tool outputs, and coordinate parallel workers.
3. **Tier 3 — Parallel Hermes Workers:** Executes concurrent research, coding, file editing, and terminal workflows inside a single shared `tui_gateway` instance—watched live in real time by the user.

---

## How It Is Made

### Architecture & Tech Stack
- **Shell & Runtime:** [Tauri v2](https://v2.tauri.app/) (Rust backend + OS Edge WebView2) — no bundled Chromium bloat.
- **Frontend (`src/`):** React 18, TypeScript, Vite, `@tanstack/react-virtual` (hybrid normal-flow + virtualized chat rendering to prevent message overlap), `react-markdown` + `remark-gfm`, `highlight.js` (lean code/file preview), and `@xterm/xterm` (DOM/Canvas renderer, zero WebGL for Intel HD GPU stability).
- **Visual System:** **Nocturnal Darkroom** opaque-flat design tokens (`#0B0B0B` canvas, `#121212` panels, `#0A84FF` primary accent, `1px` hairlines, zero `backdrop-filter: blur()` for smooth 60 FPS on integrated graphics).
- **Rust Backend Modules (`src-tauri/src/`):**
  - `job_supervisor.rs` — Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) with `CREATE_NO_WINDOW` ensuring zero orphaned Python or ConPTY child processes on exit or crash.
  - `bridge_client.rs` — Stdio newline-delimited JSON-RPC client for `tui_gateway` with dual session-ID alias matching, 40 ms delta coalescing, and immediate structural tool/turn commits.
  - `supervisor_bridge.rs` — Loopback-only (`127.0.0.1`) Bearer-authenticated HTTP API for MCP orchestration, enforcing a **Free-Only Model Lock (`403`)**, **Human Takeover Pause Lock (`423`)**, and a **Hard Destructive-Command Denylist (`403`)**.
  - `remote_bridge.rs` — Opt-in LAN / Tailscale WebSocket (`/v1/ws`) & HTTP bridge for mobile monitoring/approvals (off by default, first-message WS auth, one-click token rotation).
  - `control_center.rs` — Atomic `config.yaml` and `.env` vault management with masked secret metadata (plaintext secrets never leave the backend to UI logs or IPC).
  - `pty_terminal.rs` — Lazy-spawned native Windows ConPTY terminal drawer (`portable-pty`) with deterministic disposal.
  - `workspace_fs.rs` — Workspace-scoped lazy 1-level file browser with a 256 KB preview cap and 16 KB tool output spooling.

### Build From Source
```powershell
# Load G:-drive isolated cache/toolchain environment
. .\scripts\env.ps1

# Install dependencies & build frontend
npm install
npm run build

# Build Tauri v2 release binary
npx tauri build
```

---

## Inspiration

This project was inspired by **Shree**'s vision for a disciplined, local-first AI agent harness:
- Proving that serious multi-agent orchestration does **not** require expensive cloud VMs, paid API lock-in, or 32 GB RAM workstations.
- Treating **safety, deterministic cleanup, and visual clarity** as first-class engineering constraints—built specifically to stay responsive on a **Windows 10 x64, 8 GB RAM, Intel Core i3 / Intel HD 530** machine while still delivering a studio-grade **Nocturnal Darkroom** UI.

---

## Best Use Cases

1. **Autonomous Coding & Research Pipelines:** Dispatch structured tasks from an external Supervisor/MCP client while watching every file read, terminal command, and diff stream live in the desktop UI.
2. **Zero-Cost / Free-Only AI Workflows:** Enforce approved OpenRouter `:free` models and local runtimes at the Rust backend level so paid models can never be accidentally invoked.
3. **Human-in-the-Loop Agent Supervision:** Review tool approvals (`Approve Once`, `Approve Session`, `Deny`), pause/take over execution instantly (`423 Locked`), or jump into the integrated ConPTY terminal drawer.
4. **Remote Monitoring on LAN / Tailscale:** Opt in to the authenticated WebSocket bridge to monitor progress and approve/pause agent actions from a companion mobile client.

---

## Who Is It For?

- **Indie Developers & Makers** building and running multi-agent coding workflows on modest Windows hardware.
- **AI Engineers & Tinkerers** who want full protocol transparency, local-first data ownership, and strict security/cost guardrails.
- **Power Users of Hermes Agent** looking for a fast native desktop cockpit with live tool traces, workspace file preview, config/secrets control center, and ConPTY terminal access in one unified app.

---

## License & Author

Created by **Shree** (`shreedisale456-prog`).
