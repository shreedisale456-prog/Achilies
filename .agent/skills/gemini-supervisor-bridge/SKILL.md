---
name: gemini-supervisor-bridge
description: Deterministic Browser MCP SOP for Tier 2 (Antigravity Manager) to consult Tier 1 (Gemini Web Supervisor) with strict Neon/Hydrogen + Thinking High routing, thread continuity, and redacted audit packets.
---

# Gemini Supervisor Bridge (Tier 2 Manager <-> Tier 1 Supervisor)

Use this skill whenever Antigravity (Tier 2 Manager) must escalate an architecture decision, phase audit, hard debugging blocker, or milestone sign-off to Tier 1 (Gemini Web Supervisor) via Browser MCP (`browsermcp`).

## 1. Mandatory Model & Thinking Routing Matrix

| Task Complexity | Target Model Tier | Thinking Level | Examples |
|---|---|---|---|
| **Complex / Architecture / Coding / Multi-file Refactor / Phase Audit** | **Neon** | **High** | System design, Rust/Tauri/IPC contracts, security audits, phase completion sign-off |
| **Simple / Quick Check / Formatting / Triage** | **Hydrogen** | **High** | Small sanity checks, copy/style check, quick classification |

**NON-NEGOTIABLE RULES:**
- **NEVER** downgrade Thinking below **High** on either Neon or Hydrogen.
- Verify the active model selector and Thinking dropdown in the Gemini web UI via `browser_snapshot` before submitting any packet.

## 2. Thread Continuity Protocol (`supervisor-registry.json`)

1. Read `G:\hermes-desktop\docs\supervisor-registry.json` first.
2. Look up `project_id` (e.g. `hermes-desktop`, `hermes-3d-studio`, `hermes-android-remote`):
   - **If `chat_url` is non-empty:** Navigate directly to that `chat_url` (`browser_navigate`) so the Supervisor retains full historical context.
   - **If `chat_url` is empty (or starting a brand-new independent workflow):** Navigate to Gemini (`https://gemini.google.com/app`), open a **New Chat**, select the routed tier (**Neon** or **Hydrogen**) + **Thinking: High**, submit the first packet, capture the resulting thread URL (`browser_snapshot` / `browser_get_console_logs` or URL bar), and save `chat_url`, `last_phase`, and `updated_at` back to `G:\hermes-desktop\docs\supervisor-registry.json`.
3. Never spam new chats for existing project phases when an active `chat_url` is already registered.

## 3. Secret-Redacted Audit Packet Protocol

Before sending any message to Gemini Web:
1. **Redact Secrets:** NEVER include raw `.env` values, API keys, Bearer tokens (`supervisor-bridge.json`), `auth.json`, or full file dumps.
2. **Use Compact Structured Framing:** Wrap every escalation in:

```text
=== SUPERVISOR AUDIT PACKET ===
PROJECT: <project_id> | PHASE: <phase_id> | ROUTE: <Neon|Hydrogen> (Thinking: High)
1. OBJECTIVE & CURRENT STATE
- ...
2. VERIFIED METRICS / TEST EVIDENCE
- ...
3. DECISION NEEDED / NEXT STEP
- ...
=== END AUDIT PACKET ===
```

3. **Wait & Extract:**
   - Send via `browser_type` + Enter/Submit, then use `browser_wait` and `browser_snapshot` until streaming completes (stop button disappears / final response stabilizes).
   - Extract the Supervisor's **locked ruling** and **next `/boost` directive**.
   - Log the handoff summary (`last_phase`, `updated_at`, ruling summary) in the active workflow notes and proceed to Tier 2/Tier 3 execution.
