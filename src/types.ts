export interface BridgeStatus {
  state: string;
  pid: number | null;
  job_pids: number[];
  handshake_ok: boolean;
  hermes_home: string;
  python_exe: string | null;
  hermes_exe: string | null;
  provider_configured: boolean;
  runtime_ok: boolean | null;
  runtime_error: string | null;
  active_provider: string | null;
  active_model: string | null;
  last_error: string | null;
  stderr_tail: string[];
}

export interface SessionSummary {
  id: string;
  title: string;
  preview: string;
  started_at: number;
  message_count: number;
  source: string;
}

export interface ToolCallRecord {
  toolId: string;
  name: string;
  context?: string;
  argsText?: string;
  outputPreview?: string;
  spooled?: boolean;
  fullBytes?: number;
  toolLogId?: string;
  inlineDiff?: string;
  filePath?: string;
  durationMs?: number;
  summary?: string;
  status: "running" | "complete" | "error";
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | "system" | "error";
  content: string;
  reasoning?: string;
  toolCalls?: ToolCallRecord[];
  status?: "streaming" | "complete" | "interrupted" | "error";
  timestamp?: number;
}

export interface ServerRequestFrame {
  id: string | number;
  method: string;
  params: Record<string, unknown>;
}

export interface SettledRequestRecord {
  id: string | number;
  method: string;
  summary: string;
  outcome: "Approved" | "Denied" | "Cancelled" | "Submitted";
}

export interface ModelProviderGroup {
  slug: string;
  name: string;
  authenticated?: boolean;
  is_current?: boolean;
  models: Array<{ id?: string; name?: string; label?: string } | string>;
}

export interface DirEntryItem {
  name: string;
  rel_path: string;
  is_dir: boolean;
  size_bytes: number;
  ignored: boolean;
}

export interface FilePreviewResult {
  rel_path: string;
  kind: "text" | "image" | "binary";
  content: string;
  truncated: boolean;
  total_bytes: number;
  total_lines_shown: number;
  language_hint: string;
  mime?: string | null;
}

export type PreviewTab = "code" | "diff" | "markdown" | "web" | "supervisor";

export interface PreviewState {
  tab: PreviewTab;
  filePreview: FilePreviewResult | null;
  diffText: string | null;
  diffPath: string | null;
  webUrl: string;
  webActive: boolean;
}

export interface SupervisorAuditEntry {
  timestamp: number;
  action: string;
  detail: string;
  outcome: string;
}

export interface WorkerTracker {
  worker_id: string;
  label: string;
  model?: string | null;
  status: "running" | "complete" | "error" | "stopped" | string;
  started_at: number;
  updated_at: number;
  duration_s?: number | null;
  tool_count: number;
  last_action?: string | null;
  summary?: string | null;
}

export interface RemoteHostCandidate {
  ip: string;
  label: string;
  kind: "tailscale" | "lan" | "loopback" | string;
}

export interface RemoteStatusView {
  enabled: boolean;
  active_port: number | null;
  configured_port: number;
  token_masked: string;
  token_last4: string;
  hosts: RemoteHostCandidate[];
  primary_host: string;
  ws_clients: number;
  config_path: string;
  last_error: string | null;
}

export interface SupervisorStatusView {
  port: number;
  bind_addr: string;
  linked: boolean;
  active_session_id: string | null;
  human_takeover_paused: boolean;
  approval_policy: string;
  max_turns_per_session: number;
  active_turns_used: number;
  max_concurrent_workers?: number;
  active_workers?: WorkerTracker[];
  audit_log: SupervisorAuditEntry[];
}
