# Hermes Desktop <-> `tui_gateway` Bridge Contract

## 1. Launch & Transport (Update-Safe, Stdio JSON-RPC)
- **Transport:** Newline-delimited JSON-RPC 2.0 over `stdin` / `stdout` (`tui_gateway.entry`).
- **Update-Safe Resolution:**
  1. Locate `hermes.exe` (`HERMES_BIN` override -> `%LOCALAPPDATA%\hermes\bin\hermes.exe` -> `PATH`).
  2. Locate `HERMES_HOME` (`HERMES_HOME` env var -> `%LOCALAPPDATA%\hermes`).
  3. Locate `hermes-agent` source root at `<HERMES_HOME>\hermes-agent`.
  4. Resolve Python interpreter dynamically without hardcoding `installs\<hash>`:
     - Check `<HERMES_HOME>\hermes-agent\.venv\Scripts\python.exe`
     - Else scan `<HERMES_HOME>\installs\*\environments\*\venv\Scripts\python.exe` (newest)
     - Else fallback to `<HERMES_HOME>\tools\python-*\python.exe`
  5. Spawn: `<python.exe> -u -m tui_gateway.entry` with `cwd = <HERMES_HOME>\hermes-agent`, `PYTHONUNBUFFERED=1`, `PYTHONUTF8=1`, `CREATE_NO_WINDOW (0x08000000)`.
  - Note: `tui_gateway.entry` internally spawns Hermes's `pm/worker.py` subprocess; both are tracked and cleaned up under our Win32 Job Object (`KILL_ON_JOB_CLOSE`).

## 2. Startup Handshake
1. **Gateway -> Client (Notification):**
   `{"jsonrpc": "2.0", "method": "event", "params": {"type": "gateway.ready", "payload": {"skin": ..., "change_events": true, "replay_epoch": "..."}}}`
2. **Client -> Gateway (Request):**
   `{"jsonrpc": "2.0", "id": 1, "method": "client.capabilities", "params": {"server_requests": true}}`

## 3. Setup Readiness & `setup.status` vs `setup.runtime_check`
- `setup.status` calls `_has_any_provider_configured()`, returning `true` when `config.yaml` has a `model` dict with `provider`.
- `setup.runtime_check` checks actual credentials and returns `{ "ok": bool, "provider": str, "model": str, "source": str, "error": str? }`.

## 4. Session Lifecycle, Prompt, & History Hydration
- `session.create`, `session.list`, `session.resume`, `session.history`, `session.title`, `session.close`, `session.delete`, `prompt.submit`, `session.interrupt`, `model.options`, `config.set`.
- **History Tool Hydration (`session_history._history_to_messages`):**
  - Tool rows in `messages` have `role: "tool"`, `tool_call_id`, `name`, `context` (80-char arg preview), `args` (parsed dict), optional `content` (preserved for `write_file`, `patch`, `skill_manage`, `clarify`), `timestamp`, `labels`, `display_metadata`.

## 5. Tool Lifecycle Events (`tui_gateway/tool_progress.py` & `contracts/events.py`)
- **`tool.start`**: `{ tool_id: str, name: str, context?: str, args?: dict, args_text?: str, preview?: str, labels?: ToolLabel[] }`
- **`tool.progress`**: `{ tool_id: str, name: str, progress: float, total?: float, percent?: int, message?: str }`
- **`tool.complete`**: `{ tool_id: str, name: str, args?: dict, duration_s?: float, result?: any, summary?: str, result_text?: str, inline_diff?: str, todos?: any[], revision?: int, labels?: ToolLabel[], image_path?: str }`
- **`tool.output_risk`**: `{ tool_id: str, name: str, risk: str, findings: string[], redacted: bool }`

## 6. Server-to-Client Requests (`approval` & `clarify`)
- **`approval` Request Params**:
  - `session_id: str`, `request_id: str`, `command: str`, `description: str`, `choices: ("once" | "session" | "always" | "deny")[]`, `allow_permanent?: bool`, `allow_session?: bool`, `smart_denied?: bool`, `tool_name?: str`, `kind?: "command"|"access"|"network"`, `path?: str`, `access?: "read"|"read_write"`, `host?: str`, `label?: str`, `risk?: str`, plus optional `inline_diff`/`diff` context.
- **`approval` Response Result**:
  - `{ "choice": "once" | "session" | "always" | "deny", "reason"?: str }`
- **`clarify` Request Params**:
  - `session_id: str`, `questions: [{ qid, question, choices?, multi_select }]`, `answers?`, `owner?`
- **`clarify` Response Result**:
  - `{ "answers"?: Record<string, string | null>, "outcome": "submitted" | "timed_out" | "cancelled" }`
- **`request.cancel` Event**: `{ id, method, reason }` — auto-settles/removes open cards.
- **`approval.cancelled` Event**: `{ session_id, stored_session_id, reason, cancelled_count, request_ids }`.

## 7. Control Center Read/Write Surface (Phase 4)
- **Config (`config.yaml`):** Live reads via `config.get` (`full`) / `model.options` / `setup.runtime_check`; atomic writes create a timestamped backup in `HERMES_HOME\backups\config\`, reject empty `api_key: ""` strings that shadow `.env`, validate YAML syntax, and verify with `hermes.exe config check`.
- **Secrets Vault (`.env`):** Line-preserving atomic edits on `HERMES_HOME\.env`; sensitive keys (`*KEY*`, `*TOKEN*`, `*SECRET*`, `*PASSWORD*`, `*AUTH*`) are never returned over IPC (masked metadata only). Refreshes `setup.runtime_check` after changes.
- **MCP Servers:** Configured under `config.yaml -> mcp_servers.<name>` (`command`, `args`, `env`, `url`, `enabled`); validated via `hermes config check` and inspectable via `hermes mcp list`.
- **Skills & Plugins:** Discovered from `HERMES_HOME\skills\<category>\<skill>\SKILL.md` (12 categories + custom) and `HERMES_HOME\plugins\`; enable/disable toggles write `config.yaml -> skills.disabled` atomically.
- **Memory:** Atomically reads/writes `HERMES_HOME\SOUL.md`, `HERMES_HOME\memories\MEMORY.md`, and `HERMES_HOME\memories\USER.md`.
- **Gateway & Cron:** Read-only status via `hermes.exe gateway status` and `hermes.exe cron list` / `cron/jobs.json`, mutations via `hermes.exe cron {create,pause,resume,remove}` in short-lived `CREATE_NO_WINDOW` subprocesses.

## 8. Native `delegate_task` Config & `tui_gateway` Subagent Events (Phase S1 Audit)
Audited against `%LOCALAPPDATA%\hermes\hermes-agent\` (`hermes_cli/config_defaults.py`, `agent/subagents/{config,progress,registry,spawn}.py`, `tools/delegate_task_tool.py`, `tui_gateway/{methods_session,methods_subagents,tool_progress}.py`, `tui_gateway/contracts/{billing_delegation_pets,events,profiles_vault_complete_foreign_subagents,common}.py`).

### 8.1 `config.yaml` Delegation Keys
- **`delegation.max_concurrent_children`** (`int`, default `10`, floor `1`): Caps both parallel batch size (`tasks.maxItems`) and concurrent background units. **Hermes Desktop 8 GB RAM Lock:** capped to `3` (`1–3` configurable in Control Center). Note: `delegation.max_async_children` is deprecated/ignored; top-level `max_concurrent_sessions` caps global active chat sessions across CLI/TUI/gateway, not subagents.
- **`delegation.max_spawn_depth`** (`int`, default `1`, floor `1`): `1` = flat (`parent -> leaf`), `2` = `orchestrator -> leaf`. **Hermes Desktop 8 GB RAM Lock:** pinned to `1` (flat) to prevent recursive RAM exhaustion.
- **`delegation.orchestrator_enabled`** (`bool`, default `true`): `false` forces every child to leaf regardless of `max_spawn_depth`.
- **Child Model / Provider Overrides:** `delegation.model`, `delegation.provider`, `delegation.base_url`, `delegation.api_key`, `delegation.api_mode`, `delegation.fallback_providers`, `delegation.reasoning_effort`, `delegation.request_overrides` (empty = inherit parent). Note: `delegate_task` schema (`tasks[]`) accepts `{ goal, context?, output_schema?, images?, group? }` and does NOT take per-task `model` overrides; children inherit the parent or `delegation.model`.
- **Budgets & Behavior:** `delegation.max_iterations` (`null` = unlimited), `delegation.max_summary_chars` (`24000`), `delegation.child_timeout_seconds` (`0` = no inactivity cap), `delegation.independent_completions` (`false`), `delegation.gateway_mode` (`"auto"` | `"inline"` | `"background"`), `delegation.subagent_auto_approve` (`false`), `delegation.worktree_isolation` (`false`), `delegation.oneshot_max_children` (`2`), `delegation.compression_threshold_tokens` (`0`).

### 8.2 `tui_gateway` Subagent JSON-RPC Methods
- **`delegation.status`** (`{ profile? }`) -> `{ active: ActiveSubagent[], paused: bool, max_spawn_depth: int, max_concurrent_children: int }`
- **`delegation.pause`** (`{ paused: bool, profile? }`) -> `{ paused: bool }` (blocks/unblocks new spawns globally)
- **`subagent.list`** (`{ session_id }`) -> `{ subagents: SubagentSnapshot[], delegations: FailedDelegation[] }` (live owned children + durable failed async delegations)
- **`subagent.roster`** (`{ profile? }`) -> `{ sessions: [{ session_id, subagents, background, tasks }] }`
- **`subagent.steer`** (`{ session_id, subagent_id, text }`) -> `{ status: "queued" | "rejected", subagent_id, text }`
- **`subagent.interrupt`** (`{ session_id, subagent_id }`) -> `{ found: bool, subagent_id }`
- **`subagent.tail`** (`{ session_id, subagent_id }`) -> `{ subagent_id, available: bool, text: str, truncated: bool }`
- **`spawn_tree.save`** / **`spawn_tree.list`** -> Persist/query finished delegation tree snapshots.

### 8.3 `tui_gateway` Streaming Events (`method: "event"`)
Emitted with `params: { type, session_id, payload }`:
- **`subagent.spawn_requested`**: `delegate_task` accepted a child goal before the child starts.
- **`subagent.start`**: Child started running (`goal`, `task_count`, `task_index`, `subagent_id`, `parent_id`, `child_session_id`, `delegation_id`, `depth`, `model`, `toolsets`).
- **`subagent.tool`**: Child invoked a tool (`tool_name`, `tool_preview`, `text`, `tool_count`).
- **`subagent.progress`**: Batched tool-name progress emitted every 5 tool calls.
- **`subagent.thinking`**: Child reasoning chunk (`text` omitted when `display.show_reasoning` is false).
- **`subagent.text`**: Child token stream (relayed only to child watch mirrors; suppressed on parent).
- **`subagent.complete`**: Child finished (`status`: `"queued" | "running" | "completed" | "failed" | "error" | "timeout" | "interrupted"`, `summary`, `duration_seconds`, `tool_count`, `input_tokens`, `output_tokens`, `files_read`, `files_written`, `output_tail`).


