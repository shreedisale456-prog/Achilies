# 3-Tier Autonomous Command Chain SOP (Gemini Supervisor -> AG Manager -> Hermes Parallel Workers)

## RULE #0: FREE & LOCAL MODELS ONLY
- **Zero Paid Models Allowed:** Tier 2 (Antigravity) and Tier 3 (Hermes Workers) MUST ONLY use approved OpenRouter `:free` models or local models (Whisper / `localhost` / `127.0.0.1`) across ALL modalities (text, image, video, speech, decisions, embeddings, rerank, STT). See `FREE_MODELS_POLICY.md`.
- **Primary Default Model:** `nvidia/nemotron-3.5-super-vl:free`.
- **Approved Fallbacks:** `~z-ai/glm-latest:free`, `z-ai/glm-5.3:free`, `nvidia/nemotron-3.5-lightning:free`, `nvidia/nemotron-3-ultra-550b-a55b:free`, `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free`.
- **Specialized Endpoints:** TTS (`fish-audio/s3-pro:free`), Decisions (`/api/alpha/decisions`: `perplexity/pplx-decider-v1.3:free`), Embeddings (`/api/v1/embeddings`: `nvidia/nemotron-3.5-embed-1b:free`, `nvidia/nemotron-3.5-embed-8b:free`), Rerank (`/api/v1/rerank`: `nvidia/nemotron-3.5-rerank-8b:free`), STT (Local Whisper only).
- Paid model selection via `hermes_set_model`, `/v1/models/select`, or `/v1/workers/dispatch` is hard-blocked (`403 Forbidden`) by Hermes Desktop's Rust Free-Only guard.

---

## 1. The 3-Tier Command Chain

1. **Tier 1 — Supervisor (Gemini Web Chat via Browser MCP `browsermcp`):**
   - **Neon (Thinking: High):** Complex architecture, multi-file refactors, hard debugging, and phase sign-off audits.
   - **Hydrogen (Thinking: High):** Simple/quick checks, formatting, and rapid triage.
   - **Rule:** Never downgrade Thinking below `High`. Continuity is tracked in `docs/supervisor-registry.json` using `.agent/skills/gemini-supervisor-bridge/SKILL.md`.
2. **Tier 2 — Manager (Antigravity Agent with `/boost`):**
   - Plans execution, edits core code, routes concurrent subtasks to Tier 3 Hermes workers via `hermes-desktop` MCP (`mcp/hermes_supervisor_mcp.mjs`), enforces verification gates, and submits secret-redacted `=== SUPERVISOR AUDIT PACKET ===` updates to Tier 1.
3. **Tier 3 — Parallel Workers (Hermes Agent Native `delegate_task` via Free/Local Models):**
   - Runs up to **3 concurrent flat child workers** (`delegation.max_concurrent_children: 3`, `delegation.max_spawn_depth: 1`) for 8 GB RAM + `:free` rate-limit safety.
   - Never spawn a second standalone `hermes` or `tui_gateway` process; always drive the live Hermes Desktop worker through the loopback MCP bridge.

---

## 2. Tier 2 -> Tier 3 Supervision Loop (Single & Parallel Workers)

1. **Preflight:** Call `hermes_health` to confirm `bridge_state == "Connected"`, `runtime_ok == true`, `human_takeover_paused == false`, `free_models_only == true`, and `max_concurrent_workers <= 3`.
2. **Model Check (Optional):** Call `hermes_list_models` and `hermes_set_model` ONLY with approved `:free` or local models.
3. **Open Task Session:** Call `hermes_create_task_session({ title: "<task>", focus_ui: true })` so the `[AG-Sup]` session is visible live in Hermes Desktop.
4. **Delegate Turn (Single vs Parallel):**
   - **Single Turn:** Call `hermes_submit_task({ session_id, prompt, wait_ms: 25000 })`.
   - **Parallel Batch (1–3 Workers):** Call `hermes_dispatch_workers({ session_id, tasks: [{ label, goal, context }], wait_ms: 25000 })`. Rust enforces `<= 3` tasks (`400 Bad Request`), Free-Only Model Lock (`403`), Rust Denylist (`403`), and Human Takeover lock (`423`).
5. **Monitor, Steer, Stop & Handle Approvals:**
   - Poll `hermes_get_workers_state({ session_id })` and `hermes_get_task_state({ session_id })` while `status == "streaming"` OR `active_count > 0` (Hermes `delegate_task` executes child workers in the background and re-enters the parent session with the final synthesized JSON once all workers complete).
   - Use `hermes_control_worker({ session_id, action: "steer" | "stop" | "stop_all", worker_id, message })` to course-correct or interrupt parallel workers cleanly.
   - If `status == "waiting_approval"`, inspect the pending request. Only call `hermes_resolve_approval` if `approval_policy == "supervisor_decides"` and the action is safe within the workspace (destructive commands, `.env`/`auth.json`, and outside-workspace paths are hard-blocked by Rust `403` escalation).
   - If `status == "paused_by_human"` or `423 Locked` is returned, stop immediately and wait for the user to resume Supervisor control.
   - Use `hermes_read_tool_output` when `spooled == true` to inspect large `>16 KB` tool outputs.
6. **Verify & Escalate:** Inspect diffs, files, and tests in the workspace before declaring the task complete or sending the `=== SUPERVISOR AUDIT PACKET ===` to Tier 1.
