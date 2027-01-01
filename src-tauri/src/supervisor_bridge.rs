use crate::bridge_client::BridgeManager;
use crate::hermes_locator::{resolve_hermes, resolve_runtime_dir, validate_model_selection};
use crate::workspace_fs::{read_free_models_only_setting, WorkspaceManager};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, Mutex, Notify};
use tokio::time::{timeout, Duration};

const AUDIT_CAP: usize = 100;
const ASSISTANT_TEXT_CAP: usize = 32 * 1024;
pub const MAX_PARALLEL_WORKERS: usize = 3;
const MAX_WORKERS_PER_SESSION: usize = 32;
const WORKER_SUMMARY_CAP: usize = 4096;

fn bridge_file_path() -> PathBuf {
    resolve_runtime_dir().join("supervisor-bridge.json")
}

fn tool_logs_dir() -> PathBuf {
    resolve_runtime_dir().join("tool-logs")
}

#[derive(Debug, Clone, Serialize)]
pub struct SupervisorAuditEntry {
    pub timestamp: u64,
    pub action: String,
    pub detail: String,
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkerTracker {
    pub worker_id: String,
    pub label: String,
    pub model: Option<String>,
    pub status: String, // running | complete | error | stopped
    pub started_at: u64,
    pub updated_at: u64,
    pub duration_s: Option<f64>,
    pub tool_count: u64,
    pub last_action: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionTaskTracker {
    pub session_id: String,
    pub stored_session_id: Option<String>,
    pub title: String,
    pub status: String, // idle | streaming | waiting_approval | paused_by_human | error
    pub user_prompt: Option<String>,
    pub assistant_text: String,
    pub reasoning_text: String,
    pub truncated: bool,
    pub tool_calls: Vec<Value>,
    #[serde(skip)]
    pub ui_tool_calls: Vec<Value>,
    pub workers: Vec<WorkerTracker>,
    pub pending_approvals: Vec<Value>,
    pub usage: Option<Value>,
    pub error: Option<String>,
    pub last_event_seq: u64,
    #[serde(skip)]
    pub notify: Arc<Notify>,
}

impl SessionTaskTracker {
    fn new(session_id: String, stored_session_id: Option<String>, title: String) -> Self {
        Self {
            session_id,
            stored_session_id,
            title,
            status: "idle".to_string(),
            user_prompt: None,
            assistant_text: String::new(),
            reasoning_text: String::new(),
            truncated: false,
            tool_calls: Vec::new(),
            ui_tool_calls: Vec::new(),
            workers: Vec::new(),
            pending_approvals: Vec::new(),
            usage: None,
            error: None,
            last_event_seq: 0,
            notify: Arc::new(Notify::new()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SupervisorStatusView {
    pub port: u16,
    pub bind_addr: String,
    pub linked: bool,
    pub active_session_id: Option<String>,
    pub human_takeover_paused: bool,
    pub approval_policy: String,
    pub max_turns_per_session: u32,
    pub active_turns_used: u32,
    pub max_concurrent_workers: u32,
    pub active_workers: Vec<WorkerTracker>,
    pub audit_log: Vec<SupervisorAuditEntry>,
}

struct SupervisorInner {
    port: u16,
    token: String,
    last_ping_at: Option<Instant>,
    active_session_id: Option<String>,
    human_takeover_paused: bool,
    approval_policy: String, // "ask_user" | "supervisor_decides"
    max_turns_per_session: u32,
    turns_used: HashMap<String, u32>,
    sessions: HashMap<String, SessionTaskTracker>,
    aliases: HashMap<String, String>,
    audit_log: VecDeque<SupervisorAuditEntry>,
}

#[derive(Clone)]
pub struct SupervisorManager {
    inner: Arc<Mutex<SupervisorInner>>,
    events_tx: broadcast::Sender<Value>,
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn generate_hex_token_32() -> String {
    let mut bytes = [0u8; 32];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn truncate_utf8(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    (&s[..idx], true)
}

pub(crate) fn load_active_secrets() -> Vec<String> {
    let loc = resolve_hermes(None);
    let env_path = loc.hermes_home.join(".env");
    let Ok(content) = std::fs::read_to_string(env_path) else {
        return Vec::new();
    };
    let mut secrets = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let ku = k.trim().to_ascii_uppercase();
            if ku.contains("KEY")
                || ku.contains("TOKEN")
                || ku.contains("SECRET")
                || ku.contains("PASSWORD")
                || ku.contains("AUTH")
            {
                let val = v.trim().trim_matches('"').trim_matches('\'');
                if val.len() >= 6 {
                    secrets.push(val.to_string());
                }
            }
        }
    }
    secrets
}

pub(crate) fn scrub_secrets_in_json(val: &mut Value, secrets: &[String]) {
    if secrets.is_empty() {
        return;
    }
    match val {
        Value::String(s) => {
            for sec in secrets {
                if s.contains(sec.as_str()) {
                    *s = s.replace(sec.as_str(), "<REDACTED_SECRET>");
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                scrub_secrets_in_json(item, secrets);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                scrub_secrets_in_json(v, secrets);
            }
        }
        _ => {}
    }
}

pub fn check_approval_denylist(approval: &Value, workspace_root: &str) -> Result<(), String> {
    let cmd = approval
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let desc = approval
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let path = approval
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let combined = format!("{cmd} {desc} {}", path.to_lowercase());

    const DESTRUCTIVE: &[&str] = &[
        "rm -rf",
        "format ",
        "diskpart",
        "del /s",
        "rmdir /s",
        "shutdown",
        "reg delete",
        "remove-item -recurse",
    ];
    for pat in DESTRUCTIVE {
        if combined.contains(pat) {
            return Err(format!(
                "Escalated to Human: destructive command pattern '{pat}' blocked by Rust Denylist"
            ));
        }
    }

    const PROTECTED: &[&str] = &[
        "c:\\windows",
        "c:/windows",
        "c:\\program files",
        "c:/program files",
        "c:\\programdata",
        "c:/programdata",
        ".env",
        "auth.json",
    ];
    for pat in PROTECTED {
        if combined.contains(pat) {
            return Err(format!(
                "Escalated to Human: protected path/secret '{pat}' blocked by Rust Denylist"
            ));
        }
    }

    if !path.trim().is_empty() {
        let norm_ws = workspace_root.replace('\\', "/").to_lowercase();
        let norm_p = path.trim().replace('\\', "/").to_lowercase();
        let is_abs = norm_p.contains(':') || norm_p.starts_with('/');
        if is_abs && !norm_p.starts_with(&norm_ws) {
            return Err(format!(
                "Escalated to Human: path '{path}' is outside active workspace '{workspace_root}'"
            ));
        }
    }

    Ok(())
}

pub fn check_worker_task_denylist(task: &Value, workspace_root: &str) -> Result<(), String> {
    if task.get("path").and_then(|v| v.as_str()).is_some() {
        check_approval_denylist(task, workspace_root)?;
    }
    let goal = task.get("goal").and_then(|v| v.as_str()).unwrap_or("");
    let context = task.get("context").and_then(|v| v.as_str()).unwrap_or("");
    let label = task.get("label").and_then(|v| v.as_str()).unwrap_or("");
    let combined = format!("{label} {goal} {context}").to_lowercase();

    const DESTRUCTIVE: &[&str] = &[
        "rm -rf",
        "format ",
        "diskpart",
        "del /s",
        "rmdir /s",
        "shutdown",
        "reg delete",
        "remove-item -recurse",
    ];
    for pat in DESTRUCTIVE {
        if combined.contains(pat) {
            return Err(format!(
                "Blocked by Rust Denylist: destructive pattern '{pat}' is not permitted in worker tasks"
            ));
        }
    }

    const PROTECTED: &[&str] = &[
        "c:\\windows",
        "c:/windows",
        "c:\\program files",
        "c:/program files",
        "c:\\programdata",
        "c:/programdata",
        ".env",
        "auth.json",
    ];
    for pat in PROTECTED {
        if combined.contains(pat) {
            return Err(format!(
                "Blocked by Rust Denylist: protected path/secret '{pat}' is not permitted in worker tasks"
            ));
        }
    }
    Ok(())
}

fn cap_string(raw: &str, max_bytes: usize) -> String {
    let (s, cut) = truncate_utf8(raw, max_bytes);
    if cut {
        format!("{s}...")
    } else {
        s.to_string()
    }
}

fn map_subagent_status(raw: Option<&str>) -> String {
    match raw.unwrap_or("running").to_ascii_lowercase().as_str() {
        "completed" | "complete" => "complete".to_string(),
        "failed" | "error" | "timeout" => "error".to_string(),
        "interrupted" | "stopped" => "stopped".to_string(),
        _ => "running".to_string(),
    }
}

fn resolve_canonical_locked(guard: &SupervisorInner, sid: &str) -> String {
    guard
        .aliases
        .get(sid)
        .cloned()
        .or_else(|| {
            guard
                .sessions
                .iter()
                .find(|(_, t)| t.stored_session_id.as_deref() == Some(sid))
                .map(|(k, _)| k.clone())
        })
        .unwrap_or_else(|| sid.to_string())
}

impl SupervisorManager {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Mutex::new(SupervisorInner {
                port: 0,
                token: generate_hex_token_32(),
                last_ping_at: None,
                active_session_id: None,
                human_takeover_paused: false,
                approval_policy: "ask_user".to_string(),
                max_turns_per_session: 15,
                turns_used: HashMap::new(),
                sessions: HashMap::new(),
                aliases: HashMap::new(),
                audit_log: VecDeque::with_capacity(AUDIT_CAP),
            })),
            events_tx,
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Value> {
        self.events_tx.subscribe()
    }

    pub fn emit_remote_event(&self, event_name: &str, session_id: Option<&str>, payload: Value) {
        let _ = self.events_tx.send(json!({
            "type": "event",
            "event": event_name,
            "session_id": session_id,
            "payload": payload,
        }));
    }

    pub async fn push_audit(&self, app: Option<&AppHandle>, action: &str, detail: &str, outcome: &str) {
        {
            let mut guard = self.inner.lock().await;
            if guard.audit_log.len() >= AUDIT_CAP {
                guard.audit_log.pop_front();
            }
            guard.audit_log.push_back(SupervisorAuditEntry {
                timestamp: now_unix(),
                action: action.to_string(),
                detail: detail.to_string(),
                outcome: outcome.to_string(),
            });
        }
        let view = self.status_view().await;
        if let Some(a) = app {
            let _ = a.emit("supervisor://status", &view);
        }
        self.emit_remote_event("supervisor.state", None, serde_json::to_value(&view).unwrap_or(json!({})));
    }

    pub async fn set_paused_state(
        &self,
        app: Option<&AppHandle>,
        bridge: &BridgeManager,
        paused: bool,
        source: &str,
    ) -> SupervisorStatusView {
        let active_sid = {
            let mut guard = self.inner.lock().await;
            guard.human_takeover_paused = paused;
            guard.active_session_id.clone()
        };
        if paused {
            if let Some(sid) = active_sid {
                let _ = bridge
                    .call_rpc_result("session.interrupt", json!({ "session_id": sid }), 5000)
                    .await;
            }
            self.push_audit(app, "human.takeover", &format!("Paused by {source}"), "locked")
                .await;
        } else {
            self.push_audit(app, "human.resume", &format!("Resumed by {source}"), "ok")
                .await;
        }
        self.status_view().await
    }

    pub async fn resolve_approval_decision(
        &self,
        app: Option<&AppHandle>,
        bridge: &BridgeManager,
        req_id: &str,
        choice: &str,
        source: &str,
        workspace: &WorkspaceManager,
        enforce_supervisor_policy: bool,
    ) -> Result<SupervisorStatusView, (u16, String)> {
        if !matches!(choice, "once" | "session" | "deny") {
            return Err((400, "choice must be once, session, or deny".to_string()));
        }

        if enforce_supervisor_policy {
            let policy = { self.inner.lock().await.approval_policy.clone() };
            if policy != "supervisor_decides" && choice != "deny" {
                self.push_audit(app, "approvals.resolve", req_id, "403 policy=ask_user")
                    .await;
                return Err((403, "Escalated to Human: approval_policy is 'ask_user'".to_string()));
            }
        }

        let matching_approval = {
            let guard = self.inner.lock().await;
            guard
                .sessions
                .values()
                .flat_map(|s| s.pending_approvals.iter())
                .find(|a| match a.get("id") {
                    Some(Value::String(s)) => s == req_id,
                    Some(Value::Number(n)) => n.to_string() == req_id,
                    _ => false,
                })
                .cloned()
        };

        let Some(appr) = matching_approval else {
            return Err((404, "Pending approval request not found".to_string()));
        };

        if enforce_supervisor_policy && choice != "deny" {
            let ws_root = workspace.get_root().await.to_string_lossy().to_string();
            if let Err(reason) = check_approval_denylist(&appr, &ws_root) {
                self.push_audit(app, "approvals.denylist", req_id, &reason).await;
                return Err((403, reason));
            }
        }

        let orig_id = appr.get("id").cloned().unwrap_or_else(|| json!(req_id));
        bridge
            .send_raw_frame(&json!({
                "jsonrpc": "2.0",
                "id": orig_id,
                "result": { "choice": choice }
            }))
            .await
            .map_err(|e| (500, e))?;

        let resolved_sid: Option<String> = {
            let mut guard = self.inner.lock().await;
            let mut found_sid = None;
            for (sid, s) in guard.sessions.iter_mut() {
                let before = s.pending_approvals.len();
                s.pending_approvals.retain(|a| match a.get("id") {
                    Some(Value::String(sv)) => sv != req_id,
                    Some(Value::Number(n)) => n.to_string() != req_id,
                    _ => true,
                });
                if s.pending_approvals.len() != before {
                    found_sid = Some(sid.clone());
                }
                if s.pending_approvals.is_empty() && s.status == "waiting_approval" {
                    s.status = "streaming".to_string();
                }
            }
            found_sid
        };

        self.push_audit(
            app,
            "approvals.resolve",
            req_id,
            &format!("{source}:{choice}"),
        )
        .await;
        if let Some(a) = app {
            let _ = a.emit(
                "supervisor://approval_resolved",
                json!({ "id": req_id, "choice": choice, "source": source }),
            );
        }
        self.emit_remote_event(
            "approval.resolved",
            resolved_sid.as_deref(),
            json!({ "id": req_id, "choice": choice, "source": source }),
        );
        Ok(self.status_view().await)
    }

    pub async fn remote_snapshot_json(
        &self,
        bridge: &BridgeManager,
        workspace: &WorkspaceManager,
    ) -> Value {
        let b_st = bridge.status().await;
        let s_st = self.status_view().await;
        let ws_root = workspace.get_root().await.to_string_lossy().to_string();
        let sessions_rpc = bridge
            .call_rpc_result("session.list", json!({ "limit": 35 }), 6000)
            .await
            .ok()
            .and_then(|v| v.get("sessions").cloned())
            .unwrap_or_else(|| json!([]));

        let (active_sid, pending_approvals, tracked_turn) = {
            let guard = self.inner.lock().await;
            let mut approvals = Vec::new();
            for (sid, s) in &guard.sessions {
                for a in &s.pending_approvals {
                    let mut item = a.clone();
                    if let Some(obj) = item.as_object_mut() {
                        obj.entry("session_id".to_string()).or_insert_with(|| json!(sid));
                    }
                    approvals.push(item);
                }
            }
            let active_sid = guard
                .active_session_id
                .clone()
                .or_else(|| guard.sessions.keys().next().cloned());
            let tracked = active_sid
                .as_ref()
                .and_then(|sid| guard.sessions.get(sid))
                .map(|t| {
                    json!({
                        "session_id": t.session_id,
                        "stored_session_id": t.stored_session_id,
                        "title": t.title,
                        "status": if guard.human_takeover_paused { "paused_by_human" } else { t.status.as_str() },
                        "user_prompt": t.user_prompt,
                        "assistant_text": t.assistant_text,
                        "reasoning_text": t.reasoning_text,
                        "tool_calls": t.ui_tool_calls,
                        "workers": t.workers,
                        "usage": t.usage,
                        "error": t.error,
                    })
                });
            (active_sid, approvals, tracked)
        };

        json!({
            "bridge_state": b_st.state,
            "runtime_ok": b_st.runtime_ok,
            "runtime_error": b_st.runtime_error,
            "active_provider": b_st.active_provider,
            "active_model": b_st.active_model,
            "free_models_only": read_free_models_only_setting(),
            "workspace_root": ws_root,
            "active_session_id": active_sid,
            "sessions": sessions_rpc,
            "pending_approvals": pending_approvals,
            "tracked_turn": tracked_turn,
            "supervisor": s_st,
        })
    }

    pub async fn emit_status(&self, app: &AppHandle) {
        let _ = app.emit("supervisor://status", self.status_view().await);
    }

    pub async fn status_view(&self) -> SupervisorStatusView {
        let guard = self.inner.lock().await;
        let linked = guard
            .last_ping_at
            .map(|t| t.elapsed() < Duration::from_secs(60))
            .unwrap_or(false);
        let active_turns_used = guard
            .active_session_id
            .as_ref()
            .and_then(|sid| guard.turns_used.get(sid).copied())
            .unwrap_or(0);
        let active_workers = guard
            .active_session_id
            .as_ref()
            .and_then(|sid| guard.sessions.get(sid))
            .map(|t| t.workers.clone())
            .unwrap_or_default();
        let (max_concurrent_workers, _) = crate::control_center::read_delegation_limits_from_config();
        SupervisorStatusView {
            port: guard.port,
            bind_addr: format!("127.0.0.1:{}", guard.port),
            linked,
            active_session_id: guard.active_session_id.clone(),
            human_takeover_paused: guard.human_takeover_paused,
            approval_policy: guard.approval_policy.clone(),
            max_turns_per_session: guard.max_turns_per_session,
            active_turns_used,
            max_concurrent_workers,
            active_workers,
            audit_log: guard.audit_log.iter().cloned().collect(),
        }
    }

    pub async fn register_session(
        &self,
        runtime_id: &str,
        stored_id: Option<&str>,
        title: Option<&str>,
    ) {
        if runtime_id.is_empty() {
            return;
        }
        let mut guard = self.inner.lock().await;
        guard.aliases.insert(runtime_id.to_string(), runtime_id.to_string());
        if let Some(st) = stored_id.filter(|s| !s.is_empty()) {
            guard.aliases.insert(st.to_string(), runtime_id.to_string());
        }
        let entry = guard
            .sessions
            .entry(runtime_id.to_string())
            .or_insert_with(|| {
                SessionTaskTracker::new(
                    runtime_id.to_string(),
                    stored_id.map(|s| s.to_string()),
                    title.unwrap_or("Session").to_string(),
                )
            });
        if let Some(st) = stored_id.filter(|s| !s.is_empty()) {
            entry.stored_session_id = Some(st.to_string());
        }
        if let Some(t) = title.filter(|s| !s.is_empty()) {
            entry.title = t.to_string();
        }
    }

    pub async fn record_local_submit(&self, sid: &str, prompt: &str) {
        if sid.is_empty() {
            return;
        }
        let mut guard = self.inner.lock().await;
        let canonical = resolve_canonical_locked(&guard, sid);
        guard.aliases.insert(sid.to_string(), canonical.clone());
        let entry = guard
            .sessions
            .entry(canonical.clone())
            .or_insert_with(|| SessionTaskTracker::new(canonical, None, "Session".to_string()));
        entry.status = "streaming".to_string();
        entry.user_prompt = Some(prompt.to_string());
        entry.assistant_text.clear();
        entry.reasoning_text.clear();
        entry.tool_calls.clear();
        entry.ui_tool_calls.clear();
        entry.truncated = false;
        entry.error = None;
        entry.last_event_seq += 1;
    }

    pub async fn live_turn_snapshot(&self, sid: &str) -> Value {
        let guard = self.inner.lock().await;
        let canonical = resolve_canonical_locked(&guard, sid);
        let Some(t) = guard.sessions.get(&canonical) else {
            return json!({ "found": false });
        };
        json!({
            "found": true,
            "session_id": t.session_id,
            "stored_session_id": t.stored_session_id,
            "title": t.title,
            "status": if guard.human_takeover_paused { "paused_by_human" } else { t.status.as_str() },
            "user_prompt": t.user_prompt,
            "assistant_text": t.assistant_text,
            "reasoning_text": t.reasoning_text,
            "truncated": t.truncated,
            "tool_calls": t.ui_tool_calls,
            "workers": t.workers,
            "pending_approvals": t.pending_approvals,
            "usage": t.usage,
            "error": t.error,
            "last_event_seq": t.last_event_seq,
        })
    }

    pub async fn on_gateway_event(&self, ev_type: &str, sid: Option<&str>, payload: &Value) {
        self.on_gateway_event_with_app(ev_type, sid, payload, None).await;
    }

    pub async fn on_gateway_event_with_app(
        &self,
        ev_type: &str,
        sid: Option<&str>,
        payload: &Value,
        app: Option<&AppHandle>,
    ) {
        let Some(raw_sid) = sid else { return };
        let mut emit_sup_status = false;
        let emit_canonical: Option<String>;
        {
            let mut guard = self.inner.lock().await;
            let canonical = resolve_canonical_locked(&guard, raw_sid);
            emit_canonical = Some(canonical.clone());
            if !guard.sessions.contains_key(&canonical) {
                if matches!(
                    ev_type,
                    "message.start"
                        | "message.delta"
                        | "tool.start"
                        | "tool.complete"
                        | "message.complete"
                        | "subagent.spawn_requested"
                        | "subagent.start"
                        | "subagent.tool"
                        | "subagent.progress"
                        | "subagent.complete"
                ) {
                    guard.sessions.insert(
                        canonical.clone(),
                        SessionTaskTracker::new(canonical.clone(), None, "Session".to_string()),
                    );
                } else {
                    return;
                }
            }
            let Some(tracker) = guard.sessions.get_mut(&canonical) else {
                return;
            };
            tracker.last_event_seq += 1;

            if ev_type.starts_with("subagent.") {
                let task_idx = payload.get("task_index").and_then(|v| v.as_u64()).unwrap_or(0);
                let wid = payload
                    .get("subagent_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("sa-{task_idx}"));
                let goal = payload
                    .get("goal")
                    .and_then(|v| v.as_str())
                    .map(|s| cap_string(s, 180))
                    .filter(|s| !s.is_empty());
                let model = payload
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty());
                let tool_count = payload.get("tool_count").and_then(|v| v.as_u64());
                let now = now_unix();

                if let Some(existing) = tracker.workers.iter_mut().find(|w| w.worker_id == wid) {
                    existing.updated_at = now;
                    if let Some(g) = goal {
                        if existing.label.is_empty() || existing.label.starts_with("Worker ") {
                            existing.label = g;
                        }
                    }
                    if model.is_some() {
                        existing.model = model;
                    }
                    if let Some(tc) = tool_count {
                        existing.tool_count = tc;
                    }
                    match ev_type {
                        "subagent.spawn_requested" | "subagent.start" => {
                            existing.status = "running".to_string();
                        }
                        "subagent.tool" => {
                            existing.status = "running".to_string();
                            let tname = payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or("tool");
                            let tprev = payload
                                .get("tool_preview")
                                .or_else(|| payload.get("text"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let action_str = if tprev.is_empty() {
                                tname.to_string()
                            } else {
                                format!("{tname}: {tprev}")
                            };
                            existing.last_action = Some(cap_string(&action_str, 180));
                        }
                        "subagent.progress" => {
                            if let Some(txt) = payload.get("text").and_then(|v| v.as_str()) {
                                existing.last_action = Some(cap_string(txt, 180));
                            }
                        }
                        "subagent.complete" => {
                            existing.status = map_subagent_status(payload.get("status").and_then(|v| v.as_str()));
                            existing.duration_s = payload.get("duration_seconds").and_then(|v| v.as_f64());
                            if let Some(sum) = payload.get("summary").and_then(|v| v.as_str()) {
                                existing.summary = Some(cap_string(sum, WORKER_SUMMARY_CAP));
                            }
                        }
                        _ => {}
                    }
                } else {
                    while tracker.workers.len() >= MAX_WORKERS_PER_SESSION {
                        if let Some(pos) = tracker.workers.iter().position(|w| w.status != "running") {
                            tracker.workers.remove(pos);
                        } else {
                            tracker.workers.remove(0);
                        }
                    }
                    let status = if ev_type == "subagent.complete" {
                        map_subagent_status(payload.get("status").and_then(|v| v.as_str()))
                    } else {
                        "running".to_string()
                    };
                    let last_action = match ev_type {
                        "subagent.tool" => {
                            let tname = payload.get("tool_name").and_then(|v| v.as_str()).unwrap_or("tool");
                            let tprev = payload
                                .get("tool_preview")
                                .or_else(|| payload.get("text"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            Some(cap_string(
                                &if tprev.is_empty() { tname.to_string() } else { format!("{tname}: {tprev}") },
                                180,
                            ))
                        }
                        "subagent.progress" => payload
                            .get("text")
                            .and_then(|v| v.as_str())
                            .map(|s| cap_string(s, 180)),
                        _ => None,
                    };
                    let summary = if ev_type == "subagent.complete" {
                        payload
                            .get("summary")
                            .and_then(|v| v.as_str())
                            .map(|s| cap_string(s, WORKER_SUMMARY_CAP))
                    } else {
                        None
                    };
                    tracker.workers.push(WorkerTracker {
                        worker_id: wid,
                        label: goal.unwrap_or_else(|| format!("Worker {}", task_idx + 1)),
                        model,
                        status,
                        started_at: now,
                        updated_at: now,
                        duration_s: payload.get("duration_seconds").and_then(|v| v.as_f64()),
                        tool_count: tool_count.unwrap_or(0),
                        last_action,
                        summary,
                    });
                }
                emit_sup_status = ev_type != "subagent.text" && ev_type != "subagent.thinking";
                if emit_sup_status {
                    // drop guard after block to emit
                }
            } else {
                match ev_type {
            "message.start" => {
                // If starting a new turn (e.g., Turn 2 re-entry after background delegate_task),
                // clear prior turn's text/tool buffers so Turn 2 output isn't concatenated onto Turn 1.
                if tracker.status != "streaming" {
                    tracker.assistant_text.clear();
                    tracker.reasoning_text.clear();
                    tracker.tool_calls.clear();
                    tracker.ui_tool_calls.clear();
                    tracker.truncated = false;
                }
                tracker.status = "streaming".to_string();
                tracker.error = None;
            }
            "message.delta" => {
                if let Some(chunk) = payload.get("text").and_then(|v| v.as_str()) {
                    tracker.status = "streaming".to_string();
                    if tracker.assistant_text.len() < ASSISTANT_TEXT_CAP {
                        let rem = ASSISTANT_TEXT_CAP - tracker.assistant_text.len();
                        let (slice, did_cut) = truncate_utf8(chunk, rem);
                        tracker.assistant_text.push_str(slice);
                        if did_cut {
                            tracker.truncated = true;
                        }
                    } else {
                        tracker.truncated = true;
                    }
                }
            }
            "reasoning.delta" | "thinking.delta" | "reasoning.available" => {
                if let Some(chunk) = payload.get("text").and_then(|v| v.as_str()) {
                    if tracker.reasoning_text.len() < ASSISTANT_TEXT_CAP {
                        let rem = ASSISTANT_TEXT_CAP - tracker.reasoning_text.len();
                        let (slice, _) = truncate_utf8(chunk, rem);
                        tracker.reasoning_text.push_str(slice);
                    }
                }
            }
            "message.interim" => {
                let already = payload
                    .get("already_streamed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !already {
                    if let Some(chunk) = payload.get("text").and_then(|v| v.as_str()) {
                        if !chunk.is_empty() && tracker.assistant_text.len() < ASSISTANT_TEXT_CAP {
                            if !tracker.assistant_text.is_empty() {
                                tracker.assistant_text.push_str("\n\n");
                            }
                            let rem = ASSISTANT_TEXT_CAP.saturating_sub(tracker.assistant_text.len());
                            let (slice, cut) = truncate_utf8(chunk, rem);
                            tracker.assistant_text.push_str(slice);
                            if cut {
                                tracker.truncated = true;
                            }
                        }
                    }
                }
            }
            "tool.start" => {
                tracker.status = "streaming".to_string();
                let tid = payload.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
                tracker.tool_calls.push(json!({
                    "tool_id": tid,
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "status": "running",
                    "context": payload.get("context").cloned().unwrap_or(Value::Null),
                }));
                tracker.ui_tool_calls.push(json!({
                    "tool_id": tid,
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "status": "running",
                    "context": payload.get("context").cloned().unwrap_or(Value::Null),
                    "args": payload.get("args").cloned().unwrap_or(Value::Null),
                    "args_text": payload.get("args_text").cloned().unwrap_or(Value::Null),
                }));
            }
            "tool.progress" => {
                let tid = payload.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
                let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let summary = payload
                    .get("summary")
                    .or_else(|| payload.get("preview"))
                    .or_else(|| payload.get("message"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if let Some(txt) = summary {
                    if let Some(tc) = tracker.ui_tool_calls.iter_mut().rev().find(|t| {
                        (!tid.is_empty() && t.get("tool_id").and_then(|v| v.as_str()) == Some(tid))
                            || (tid.is_empty()
                                && !name.is_empty()
                                && t.get("name").and_then(|v| v.as_str()) == Some(name)
                                && t.get("status").and_then(|v| v.as_str()) == Some("running"))
                    }) {
                        if let Some(obj) = tc.as_object_mut() {
                            obj.insert("context".to_string(), json!(txt));
                        }
                    }
                }
            }
            "tool.complete" => {
                let tid = payload.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
                let is_err = payload
                    .get("result")
                    .and_then(|r| r.as_object())
                    .map(|o| {
                        o.get("ok").and_then(|v| v.as_bool()) == Some(false)
                            || o.get("success").and_then(|v| v.as_bool()) == Some(false)
                            || o.get("error")
                                .map(|v| !v.is_null() && v.as_str() != Some(""))
                                .unwrap_or(false)
                    })
                    .unwrap_or(false);
                let tool_status = if is_err { "error" } else { "complete" };

                let summary_item = json!({
                    "tool_id": tid,
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "status": tool_status,
                    "is_error": is_err,
                    "duration_s": payload.get("duration_s").cloned().unwrap_or(Value::Null),
                    "inline_diff_present": payload.get("inline_diff").is_some(),
                    "spooled": payload.get("_spooled").cloned().unwrap_or(json!(false)),
                    "tool_log_id": payload.get("_tool_log_id").cloned().unwrap_or(Value::Null),
                    "summary": payload.get("summary").cloned().unwrap_or(Value::Null),
                });
                if let Some(existing) = tracker
                    .tool_calls
                    .iter_mut()
                    .find(|t| t.get("tool_id").and_then(|v| v.as_str()) == Some(tid))
                {
                    *existing = summary_item;
                } else {
                    tracker.tool_calls.push(summary_item);
                }

                let mut ui_item = json!({
                    "tool_id": tid,
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "status": tool_status,
                    "is_error": is_err,
                    "duration_s": payload.get("duration_s").cloned().unwrap_or(Value::Null),
                    "args": payload.get("args").cloned().unwrap_or(Value::Null),
                    "inline_diff": payload.get("inline_diff").cloned().unwrap_or(Value::Null),
                    "result": payload.get("result").cloned().unwrap_or(Value::Null),
                    "result_text": payload.get("result_text").cloned().unwrap_or(Value::Null),
                    "_spooled": payload.get("_spooled").cloned().unwrap_or(json!(false)),
                    "_full_bytes": payload.get("_full_bytes").cloned().unwrap_or(Value::Null),
                    "_tool_log_id": payload.get("_tool_log_id").cloned().unwrap_or(Value::Null),
                    "summary": payload.get("summary").cloned().unwrap_or(Value::Null),
                });
                if let Some(existing_ui) = tracker
                    .ui_tool_calls
                    .iter_mut()
                    .find(|t| t.get("tool_id").and_then(|v| v.as_str()) == Some(tid))
                {
                    if ui_item.get("args").map(|v| v.is_null()).unwrap_or(true) {
                        if let Some(prev_args) = existing_ui.get("args").cloned() {
                            ui_item["args"] = prev_args;
                        }
                    }
                    if let Some(prev_ctx) = existing_ui.get("context").cloned() {
                        ui_item["context"] = prev_ctx;
                    }
                    *existing_ui = ui_item;
                } else {
                    tracker.ui_tool_calls.push(ui_item);
                }
            }
            "session.usage" => {
                tracker.usage = Some(payload.clone());
            }
            "message.complete" => {
                let st = payload.get("status").and_then(|v| v.as_str()).unwrap_or("complete");
                if st == "error" {
                    tracker.status = "error".to_string();
                    tracker.error = payload
                        .get("error")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                } else {
                    tracker.status = if st == "interrupted" {
                        "interrupted".to_string()
                    } else {
                        "idle".to_string()
                    };
                    if tracker.assistant_text.is_empty() {
                        if let Some(txt) = payload.get("text").and_then(|v| v.as_str()) {
                            let (slice, cut) = truncate_utf8(txt, ASSISTANT_TEXT_CAP);
                            tracker.assistant_text = slice.to_string();
                            tracker.truncated = cut;
                        }
                    }
                }
                if let Some(u) = payload.get("usage") {
                    tracker.usage = Some(u.clone());
                }
                tracker.notify.notify_waiters();
            }
            "error" => {
                tracker.status = "error".to_string();
                tracker.error = payload
                    .get("message")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                tracker.notify.notify_waiters();
            }
            "request.cancel" => {
                let rid = payload.get("id");
                tracker
                    .pending_approvals
                    .retain(|a| a.get("id") != rid);
            }
            _ => {}
        }
        } // end else non-subagent
        } // end guard scope
        if emit_sup_status {
            let view = self.status_view().await;
            if let Some(a) = app {
                let _ = a.emit("supervisor://status", &view);
            }
            self.emit_remote_event(
                "supervisor.state",
                emit_canonical.as_deref(),
                serde_json::to_value(&view).unwrap_or(json!({})),
            );
        }
        if let Some(ref c_sid) = emit_canonical {
            self.emit_remote_event(ev_type, Some(c_sid), payload.clone());
        }
    }

    pub async fn on_server_request(&self, frame: &Value) {
        let Some(params) = frame.get("params") else { return };
        let sid = params.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
        let mut emitted_item: Option<(String, Value)> = None;
        {
            let mut guard = self.inner.lock().await;
            // Attach to specified session or active supervisor session
            let target_sid = if guard.sessions.contains_key(sid) {
                sid.to_string()
            } else if let Some(active) = guard.active_session_id.clone() {
                active
            } else {
                return;
            };

            if let Some(tracker) = guard.sessions.get_mut(&target_sid) {
                tracker.status = "waiting_approval".to_string();
                let mut item = params.clone();
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("id".to_string(), frame.get("id").cloned().unwrap_or(Value::Null));
                    obj.insert("method".to_string(), frame.get("method").cloned().unwrap_or(Value::Null));
                }
                emitted_item = Some((target_sid, item.clone()));
                tracker.pending_approvals.push(item);
                tracker.notify.notify_waiters();
            }
        }
        if let Some((target_sid, item)) = emitted_item {
            self.emit_remote_event("approval", Some(&target_sid), item);
            let view = self.status_view().await;
            self.emit_remote_event(
                "supervisor.state",
                Some(&target_sid),
                serde_json::to_value(&view).unwrap_or(json!({})),
            );
        }
    }

    pub async fn start_server(
        self,
        app: AppHandle,
        bridge: BridgeManager,
        workspace: WorkspaceManager,
    ) {
        let listener = match TcpListener::bind("127.0.0.1:47621").await {
            Ok(l) => l,
            Err(_) => match TcpListener::bind("127.0.0.1:0").await {
                Ok(l) => l,
                Err(_) => return,
            },
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(47621);
        let token = {
            let mut guard = self.inner.lock().await;
            guard.port = port;
            guard.token.clone()
        };

        // Atomically write portable .runtime\supervisor-bridge.json
        let path = bridge_file_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let descriptor = json!({
            "port": port,
            "token": token,
            "pid": std::process::id(),
            "started_at": now_unix(),
            "protocol_version": 1
        });
        if let Ok(bytes) = serde_json::to_vec_pretty(&descriptor) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
        let _ = app.emit("supervisor://status", self.status_view().await);

        tokio::spawn(async move {
            while let Ok((stream, _addr)) = listener.accept().await {
                let mgr = self.clone();
                let app_c = app.clone();
                let bridge_c = bridge.clone();
                let ws_c = workspace.clone();
                tokio::spawn(async move {
                    let _ = mgr.handle_conn(stream, app_c, bridge_c, ws_c).await;
                });
            }
        });
    }

    pub fn cleanup_bridge_file() {
        let _ = std::fs::remove_file(bridge_file_path());
    }

    async fn handle_conn(
        &self,
        mut stream: TcpStream,
        app: AppHandle,
        bridge: BridgeManager,
        workspace: WorkspaceManager,
    ) -> Result<(), String> {
        let mut reader = BufReader::new(&mut stream);
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).await.map_err(|e| e.to_string())? == 0 {
            return Ok(());
        }
        let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
        if parts.len() < 2 {
            return send_http(&mut stream, 400, json!({ "error": "Bad request" })).await;
        }
        let method = parts[0];
        let full_path = parts[1];

        let mut content_len: usize = 0;
        let mut auth_header: Option<String> = None;
        loop {
            let mut hline = String::new();
            let n = reader.read_line(&mut hline).await.map_err(|e| e.to_string())?;
            if n == 0 || hline.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = hline.split_once(':') {
                if k.trim().eq_ignore_ascii_case("Content-Length") {
                    content_len = v.trim().parse().unwrap_or(0);
                } else if k.trim().eq_ignore_ascii_case("Authorization") {
                    auth_header = Some(v.trim().to_string());
                }
            }
        }

        let mut body_bytes = vec![0u8; content_len.min(1024 * 1024)];
        if !body_bytes.is_empty() {
            reader.read_exact(&mut body_bytes).await.map_err(|e| e.to_string())?;
        }

        // Auth verification (constant-time-like equality)
        let expected_token = { self.inner.lock().await.token.clone() };
        let authed = auth_header
            .as_deref()
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(|t| t == expected_token)
            .unwrap_or(false);
        if !authed {
            return send_http(&mut stream, 401, json!({ "error": "Unauthorized" })).await;
        }

        {
            let mut guard = self.inner.lock().await;
            guard.last_ping_at = Some(Instant::now());
        }

        let body_json: Value = if body_bytes.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&body_bytes).unwrap_or_else(|_| json!({}))
        };

        let (path_only, query) = full_path.split_once('?').unwrap_or((full_path, ""));
        let (code, mut payload) = self
            .route(method, path_only, query, body_json, &app, &bridge, &workspace)
            .await;

        let secrets = load_active_secrets();
        scrub_secrets_in_json(&mut payload, &secrets);
        send_http(&mut stream, code, payload).await
    }

    async fn route(
        &self,
        method: &str,
        path: &str,
        query: &str,
        body: Value,
        app: &AppHandle,
        bridge: &BridgeManager,
        workspace: &WorkspaceManager,
    ) -> (u16, Value) {
        if method == "GET" && path == "/v1/health" {
            let b_st = bridge.status().await;
            let s_st = self.status_view().await;
            let ws_root = workspace.get_root().await.to_string_lossy().to_string();
            return (
                200,
                json!({
                    "bridge_state": b_st.state,
                    "runtime_ok": b_st.runtime_ok,
                    "runtime_error": b_st.runtime_error,
                    "active_provider": b_st.active_provider,
                    "active_model": b_st.active_model,
                    "workspace_root": ws_root,
                    "free_models_only": read_free_models_only_setting(),
                    "supervisor": s_st
                }),
            );
        }

        if method == "GET" && path == "/v1/models" {
            return match bridge
                .call_rpc_result("model.options", json!({ "include_unconfigured": true }), 15000)
                .await
            {
                Ok(v) => (200, v),
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path == "/v1/models/select" {
            if let Some(resp) = self.check_paused_lock().await {
                return resp;
            }
            let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("").trim();
            if model.is_empty() {
                return (400, json!({ "error": "model is required" }));
            }
            let free_only = read_free_models_only_setting();
            if let Err(reason) = validate_model_selection(model, free_only, None) {
                self.push_audit(Some(app), "models.select", model, "blocked_403").await;
                return (403, json!({ "error": reason }));
            }
            let sid = body.get("session_id").and_then(|v| v.as_str());
            return match bridge.apply_model_selection(app, model, sid).await {
                Ok(v) => {
                    self.push_audit(Some(app), "models.select", model, "ok").await;
                    let _ = app.emit("supervisor://model_changed", json!({ "model": model }));
                    (200, v)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path == "/v1/sessions" {
            let raw_title = body
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Autonomous Task");
            let title = if raw_title.starts_with("[AG-Sup]") {
                raw_title.to_string()
            } else {
                format!("[AG-Sup] {raw_title}")
            };
            let focus_ui = body.get("focus_ui").and_then(|v| v.as_bool()).unwrap_or(true);
            let mut params = json!({ "source": "desktop", "title": title });
            if let Some(m) = body.get("model").and_then(|v| v.as_str()) {
                let free_only = read_free_models_only_setting();
                if let Err(reason) = validate_model_selection(m, free_only, None) {
                    self.push_audit(Some(app), "session.create", m, "blocked_403").await;
                    return (403, json!({ "error": reason }));
                }
                params["model"] = json!(m);
            }
            return match bridge.call_rpc_result("session.create", params, 15000).await {
                Ok(res) => {
                    let sid = res
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let stored = res
                        .get("stored_session_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    {
                        let mut guard = self.inner.lock().await;
                        guard.active_session_id = Some(sid.clone());
                        guard.aliases.insert(sid.clone(), sid.clone());
                        if let Some(ref st) = stored {
                            if !st.is_empty() {
                                guard.aliases.insert(st.clone(), sid.clone());
                            }
                        }
                        guard.sessions.insert(
                            sid.clone(),
                            SessionTaskTracker::new(sid.clone(), stored.clone(), title.clone()),
                        );
                    }
                    self.push_audit(Some(app), "session.create", &title, "ok").await;
                    if focus_ui {
                        let _ = app.emit(
                            "supervisor://focus_session",
                            json!({ "session_id": sid, "stored_session_id": stored, "title": title }),
                        );
                    }
                    (200, res)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path == "/v1/tasks/submit" {
            if let Some(resp) = self.check_paused_lock().await {
                return resp;
            }
            let sid = body
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let prompt = body.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
            let wait_ms = body
                .get("wait_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(25000);
            if sid.is_empty() || prompt.trim().is_empty() {
                return (400, json!({ "error": "session_id and prompt are required" }));
            }

            let (notify, stored_sid, session_title, canonical) = {
                let mut guard = self.inner.lock().await;
                let canonical = resolve_canonical_locked(&guard, &sid);
                guard.aliases.insert(sid.clone(), canonical.clone());
                let used = guard.turns_used.get(&canonical).copied().unwrap_or(0);
                if used >= guard.max_turns_per_session {
                    return (
                        429,
                        json!({ "error": format!("Max turns per session ({}) reached", guard.max_turns_per_session) }),
                    );
                }
                guard.turns_used.insert(canonical.clone(), used + 1);
                guard.active_session_id = Some(canonical.clone());
                let entry = guard
                    .sessions
                    .entry(canonical.clone())
                    .or_insert_with(|| SessionTaskTracker::new(canonical.clone(), None, "[AG-Sup] Task".into()));
                entry.status = "streaming".to_string();
                entry.user_prompt = Some(prompt.to_string());
                entry.assistant_text.clear();
                entry.reasoning_text.clear();
                entry.tool_calls.clear();
                entry.ui_tool_calls.clear();
                entry.truncated = false;
                entry.error = None;
                entry.last_event_seq += 1;
                (
                    entry.notify.clone(),
                    entry.stored_session_id.clone(),
                    entry.title.clone(),
                    canonical,
                )
            };

            let prompt_preview: String = prompt.chars().take(120).collect();
            let _ = app.emit(
                "supervisor://turn_started",
                json!({
                    "session_id": canonical,
                    "stored_session_id": stored_sid,
                    "prompt_preview": prompt_preview,
                    "prompt": prompt,
                    "title": session_title,
                }),
            );
            let _ = app.emit(
                "supervisor://prompt_submitted",
                json!({
                    "session_id": canonical,
                    "stored_session_id": stored_sid,
                    "prompt": prompt
                }),
            );

            match bridge
                .call_rpc_result(
                    "prompt.submit",
                    json!({ "session_id": canonical, "text": prompt }),
                    15000,
                )
                .await
            {
                Ok(_) => {
                    self.push_audit(Some(app), "tasks.submit", &canonical, "streaming").await;
                    if wait_ms > 0 {
                        let _ = timeout(Duration::from_millis(wait_ms), notify.notified()).await;
                    }
                    let snap = self.session_state_json(&canonical).await;
                    (200, snap)
                }
                Err(e) => {
                    let mut guard = self.inner.lock().await;
                    if let Some(tr) = guard.sessions.get_mut(&canonical) {
                        tr.status = "error".to_string();
                        tr.error = Some(e.clone());
                    }
                    (500, json!({ "error": e }))
                }
            }
        } else if method == "GET" && path.starts_with("/v1/tasks/") && path.ends_with("/state") {
            let sid = path
                .trim_start_matches("/v1/tasks/")
                .trim_end_matches("/state");
            (200, self.session_state_json(sid).await)
        } else if method == "POST" && path.starts_with("/v1/tasks/") && path.ends_with("/interrupt") {
            let sid = path
                .trim_start_matches("/v1/tasks/")
                .trim_end_matches("/interrupt");
            let canonical = {
                let guard = self.inner.lock().await;
                resolve_canonical_locked(&guard, sid)
            };
            match bridge
                .call_rpc_result("session.interrupt", json!({ "session_id": canonical }), 10000)
                .await
            {
                Ok(v) => {
                    self.push_audit(Some(app), "tasks.interrupt", &canonical, "ok").await;
                    (200, v)
                }
                Err(e) => (500, json!({ "error": e })),
            }
        } else if method == "POST" && path.starts_with("/v1/approvals/") {
            if let Some(resp) = self.check_paused_lock().await {
                return resp;
            }
            let req_id = path.trim_start_matches("/v1/approvals/");
            let choice = body.get("choice").and_then(|v| v.as_str()).unwrap_or("once");
            if !matches!(choice, "once" | "session" | "deny") {
                return (400, json!({ "error": "choice must be once, session, or deny" }));
            }

            match self
                .resolve_approval_decision(Some(app), bridge, req_id, choice, "supervisor", workspace, true)
                .await
            {
                Ok(_) => (200, json!({ "resolved": req_id, "choice": choice })),
                Err((code, msg)) => (code, json!({ "error": msg })),
            }
        } else if method == "POST" && path == "/v1/workers/dispatch" {
            if let Some(resp) = self.check_paused_lock().await {
                return resp;
            }
            let sid = body
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if sid.is_empty() {
                return (400, json!({ "error": "session_id is required" }));
            }
            let free_only = read_free_models_only_setting();
            let ws_root = workspace.get_root().await.to_string_lossy().to_string();
            let (cfg_cap, _) = crate::control_center::read_delegation_limits_from_config();
            let effective_cap = (cfg_cap as usize).clamp(1, MAX_PARALLEL_WORKERS);

            let tasks = match validate_worker_dispatch_request(&body, effective_cap, free_only, &ws_root) {
                Ok(t) => t,
                Err((status, reason)) => {
                    let outcome = if status == 403 { "blocked_403" } else { "rejected_400" };
                    self.push_audit(Some(app), "workers.dispatch", &reason, outcome).await;
                    return (status, json!({ "error": reason }));
                }
            };

            if free_only {
                if let Some(dm) = crate::control_center::read_delegation_model_from_config() {
                    if let Err(reason) = validate_model_selection(&dm, true, None) {
                        self.push_audit(Some(app), "workers.dispatch", &reason, "blocked_403").await;
                        return (403, json!({ "error": reason }));
                    }
                }
                let b_st = bridge.status().await;
                if let Some(ref am) = b_st.active_model {
                    if let Err(reason) = validate_model_selection(am, true, b_st.active_provider.as_deref()) {
                        self.push_audit(Some(app), "workers.dispatch", &reason, "blocked_403").await;
                        return (403, json!({ "error": reason }));
                    }
                }
            }

            let resolved_sid = {
                let guard = self.inner.lock().await;
                resolve_canonical_locked(&guard, &sid)
            };
            if let Some(top_model) = body.get("model").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if let Err(e) = bridge.apply_model_selection(app, top_model, Some(&resolved_sid)).await {
                    return (500, json!({ "error": format!("Failed to apply model '{top_model}': {e}") }));
                }
            }

            let wait_ms = body
                .get("wait_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(25000);

            let prompt = build_parallel_worker_prompt(&tasks);

            let (notify, stored_sid, session_title, canonical) = {
                let mut guard = self.inner.lock().await;
                let canonical = resolve_canonical_locked(&guard, &sid);
                guard.aliases.insert(sid.clone(), canonical.clone());
                let used = guard.turns_used.get(&canonical).copied().unwrap_or(0);
                if used >= guard.max_turns_per_session {
                    return (
                        429,
                        json!({ "error": format!("Max turns per session ({}) reached", guard.max_turns_per_session) }),
                    );
                }
                guard.turns_used.insert(canonical.clone(), used + 1);
                guard.active_session_id = Some(canonical.clone());
                let entry = guard
                    .sessions
                    .entry(canonical.clone())
                    .or_insert_with(|| SessionTaskTracker::new(canonical.clone(), None, "[AG-Sup] Workers".into()));
                entry.status = "streaming".to_string();
                entry.user_prompt = Some(prompt.clone());
                entry.assistant_text.clear();
                entry.reasoning_text.clear();
                entry.tool_calls.clear();
                entry.ui_tool_calls.clear();
                entry.workers.retain(|w| w.status == "running");
                entry.truncated = false;
                entry.error = None;
                entry.last_event_seq += 1;
                (
                    entry.notify.clone(),
                    entry.stored_session_id.clone(),
                    entry.title.clone(),
                    canonical,
                )
            };

            let prompt_preview: String = prompt.chars().take(120).collect();
            let _ = app.emit(
                "supervisor://turn_started",
                json!({
                    "session_id": canonical,
                    "stored_session_id": stored_sid,
                    "prompt_preview": prompt_preview,
                    "prompt": prompt,
                    "title": session_title,
                }),
            );
            let _ = app.emit(
                "supervisor://prompt_submitted",
                json!({
                    "session_id": canonical,
                    "stored_session_id": stored_sid,
                    "prompt": prompt
                }),
            );

            match bridge
                .call_rpc_result(
                    "prompt.submit",
                    json!({ "session_id": canonical, "text": prompt }),
                    15000,
                )
                .await
            {
                Ok(_) => {
                    self.push_audit(
                        Some(app),
                        "workers.dispatch",
                        &format!("{} ({} tasks)", canonical, tasks.len()),
                        "streaming",
                    )
                    .await;
                    if wait_ms > 0 {
                        let _ = timeout(Duration::from_millis(wait_ms), notify.notified()).await;
                    }
                    let snap = self.session_state_json(&canonical).await;
                    (
                        200,
                        json!({
                            "dispatched": true,
                            "session_id": canonical,
                            "task_count": tasks.len(),
                            "max_concurrent_workers": effective_cap,
                            "state": snap
                        }),
                    )
                }
                Err(e) => {
                    let mut guard = self.inner.lock().await;
                    if let Some(tr) = guard.sessions.get_mut(&canonical) {
                        tr.status = "error".to_string();
                        tr.error = Some(e.clone());
                    }
                    (500, json!({ "error": e }))
                }
            }
        } else if method == "GET" && path.starts_with("/v1/workers/") && !path.ends_with("/control") {
            let sid = path.trim_start_matches("/v1/workers/");
            if sid.is_empty() {
                return (400, json!({ "error": "session_id is required" }));
            }
            (200, self.workers_state_json(sid, bridge).await)
        } else if method == "POST" && path.starts_with("/v1/workers/") && path.ends_with("/control") {
            if let Some(resp) = self.check_paused_lock().await {
                return resp;
            }
            let sid = path
                .trim_start_matches("/v1/workers/")
                .trim_end_matches("/control");
            if sid.is_empty() {
                return (400, json!({ "error": "session_id is required" }));
            }
            let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("").trim();
            let wid = body
                .get("worker_id")
                .or_else(|| body.get("subagent_id"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let msg = body
                .get("message")
                .or_else(|| body.get("text"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            match self.control_workers_impl(Some(app), bridge, sid, action, wid, msg).await {
                Ok(v) => (200, v),
                Err((code, err)) => (code, json!({ "error": err })),
            }
        } else if method == "GET" && path.starts_with("/v1/tool-logs/") {
            let call_id = path.trim_start_matches("/v1/tool-logs/");
            let offset = parse_qs_u64(query, "offset").unwrap_or(0);
            let limit = parse_qs_u64(query, "limit").unwrap_or(16384).min(16384) as usize;
            let clean_id: String = call_id
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                .take(64)
                .collect();
            let log_path = tool_logs_dir().join(format!("{clean_id}.txt"));
            if !log_path.is_file() {
                return (404, json!({ "error": "Tool log not found" }));
            }
            use std::io::{Read, Seek, SeekFrom};
            let Ok(mut f) = std::fs::File::open(&log_path) else {
                return (500, json!({ "error": "Failed to open tool log" }));
            };
            let total_bytes = f.metadata().map(|m| m.len()).unwrap_or(0);
            let _ = f.seek(SeekFrom::Start(offset.min(total_bytes)));
            let mut buf = Vec::with_capacity(limit);
            let _ = f.take(limit as u64).read_to_end(&mut buf);
            (
                200,
                json!({
                    "call_id": clean_id,
                    "offset": offset,
                    "total_bytes": total_bytes,
                    "content": String::from_utf8_lossy(&buf).into_owned()
                }),
            )
        } else {
            (404, json!({ "error": format!("Not found: {method} {path}") }))
        }
    }

    async fn check_paused_lock(&self) -> Option<(u16, Value)> {
        let guard = self.inner.lock().await;
        if guard.human_takeover_paused {
            Some((
                423,
                json!({ "error": "Human takeover is active in Hermes Desktop" }),
            ))
        } else {
            None
        }
    }

    async fn workers_state_json(&self, sid: &str, bridge: &BridgeManager) -> Value {
        let canonical = {
            let guard = self.inner.lock().await;
            resolve_canonical_locked(&guard, sid)
        };

        // Best-effort live query from tui_gateway `subagent.list`
        let live_rpc = bridge
            .call_rpc_result("subagent.list", json!({ "session_id": canonical }), 4000)
            .await
            .ok();

        let (max_c, _) = crate::control_center::read_delegation_limits_from_config();
        let now = now_unix();

        let (workers_snapshot, session_status, assistant_text, last_seq) = {
            let mut guard = self.inner.lock().await;
            let entry = guard.sessions.get_mut(&canonical);
            if let (Some(ref rpc_val), Some(ref mut tracker)) = (&live_rpc, entry) {
                if let Some(arr) = rpc_val.get("subagents").and_then(|v| v.as_array()) {
                    for sa in arr {
                        let Some(wid) = sa.get("subagent_id").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let st = map_subagent_status(sa.get("status").and_then(|v| v.as_str()));
                        let tc = sa.get("tool_count").and_then(|v| v.as_u64()).unwrap_or(0);
                        let last_tool = sa.get("last_tool").and_then(|v| v.as_str()).map(|s| s.to_string());
                        let goal = sa.get("goal").and_then(|v| v.as_str()).map(|s| cap_string(s, 180));
                        let model = sa.get("model").and_then(|v| v.as_str()).map(|s| s.to_string());
                        if let Some(w) = tracker.workers.iter_mut().find(|x| x.worker_id == wid) {
                            if w.status == "running" {
                                w.status = st;
                            }
                            w.tool_count = w.tool_count.max(tc);
                            if last_tool.is_some() && w.last_action.is_none() {
                                w.last_action = last_tool;
                            }
                            if model.is_some() {
                                w.model = model;
                            }
                            w.updated_at = now;
                        } else if tracker.workers.len() < MAX_WORKERS_PER_SESSION {
                            tracker.workers.push(WorkerTracker {
                                worker_id: wid.to_string(),
                                label: goal.unwrap_or_else(|| wid.to_string()),
                                model,
                                status: st,
                                started_at: sa.get("started_at").and_then(|v| v.as_f64()).map(|f| f as u64).unwrap_or(now),
                                updated_at: now,
                                duration_s: None,
                                tool_count: tc,
                                last_action: last_tool,
                                summary: None,
                            });
                        }
                    }
                }
            }

            let t = guard.sessions.get(&canonical);
            let workers: Vec<Value> = t
                .map(|tr| {
                    tr.workers
                        .iter()
                        .map(|w| {
                            let elapsed_s = if w.status == "running" {
                                now.saturating_sub(w.started_at) as f64
                            } else {
                                w.duration_s
                                    .unwrap_or_else(|| w.updated_at.saturating_sub(w.started_at) as f64)
                            };
                            json!({
                                "worker_id": w.worker_id,
                                "label": w.label,
                                "model": w.model,
                                "status": w.status,
                                "started_at": w.started_at,
                                "elapsed_s": elapsed_s,
                                "duration_s": w.duration_s,
                                "tool_count": w.tool_count,
                                "last_action": w.last_action,
                                "summary": w.summary
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let s_status = if guard.human_takeover_paused {
                "paused_by_human".to_string()
            } else {
                t.map(|tr| tr.status.clone()).unwrap_or_else(|| "idle".to_string())
            };
            let a_text = t.map(|tr| tr.assistant_text.clone()).unwrap_or_default();
            let seq = t.map(|tr| tr.last_event_seq).unwrap_or(0);
            (workers, s_status, a_text, seq)
        };

        let active_count = workers_snapshot
            .iter()
            .filter(|w| w.get("status").and_then(|s| s.as_str()) == Some("running"))
            .count();

        json!({
            "session_id": canonical,
            "max_concurrent_workers": max_c,
            "active_count": active_count,
            "session_status": session_status,
            "workers": workers_snapshot,
            "assistant_text": assistant_text,
            "last_event_seq": last_seq
        })
    }

    pub async fn control_workers_impl(
        &self,
        app: Option<&AppHandle>,
        bridge: &BridgeManager,
        sid: &str,
        action: &str,
        worker_id: Option<String>,
        message: Option<String>,
    ) -> Result<Value, (u16, String)> {
        let canonical = {
            let guard = self.inner.lock().await;
            resolve_canonical_locked(&guard, sid)
        };

        match action {
            "steer" => {
                let wid = worker_id.ok_or_else(|| (400, "worker_id is required for action='steer'".to_string()))?;
                let msg = message.ok_or_else(|| (400, "message is required for action='steer'".to_string()))?;
                let res = bridge
                    .call_rpc_result(
                        "subagent.steer",
                        json!({ "session_id": canonical, "subagent_id": wid, "text": msg }),
                        8000,
                    )
                    .await
                    .map_err(|e| (500, e))?;
                if res.get("status").and_then(|v| v.as_str()) == Some("rejected") {
                    self.push_audit(app, "workers.steer", &wid, "rejected").await;
                    return Err((409, format!("Worker '{wid}' rejected steer (not accepting steer or already finished)")));
                }
                self.push_audit(app, "workers.steer", &wid, "queued").await;
                Ok(json!({ "action": "steer", "session_id": canonical, "worker_id": wid, "result": res }))
            }
            "stop" => {
                if let Some(wid) = worker_id {
                    let res = bridge
                        .call_rpc_result(
                            "subagent.interrupt",
                            json!({ "session_id": canonical, "subagent_id": wid }),
                            8000,
                        )
                        .await
                        .map_err(|e| (500, e))?;
                    {
                        let mut guard = self.inner.lock().await;
                        if let Some(tr) = guard.sessions.get_mut(&canonical) {
                            if let Some(w) = tr.workers.iter_mut().find(|x| x.worker_id == wid) {
                                if w.status == "running" {
                                    w.status = "stopped".to_string();
                                    w.updated_at = now_unix();
                                }
                            }
                        }
                    }
                    self.push_audit(app, "workers.stop", &wid, "stopped").await;
                    Ok(json!({ "action": "stop", "session_id": canonical, "worker_id": wid, "result": res }))
                } else {
                    self.stop_all_workers(app, bridge, &canonical).await
                }
            }
            "stop_all" => self.stop_all_workers(app, bridge, &canonical).await,
            _ => Err((400, format!("Unsupported worker control action '{action}'. Use steer, stop, or stop_all."))),
        }
    }

    async fn stop_all_workers(
        &self,
        app: Option<&AppHandle>,
        bridge: &BridgeManager,
        canonical: &str,
    ) -> Result<Value, (u16, String)> {
        let running_ids: Vec<String> = {
            let guard = self.inner.lock().await;
            guard
                .sessions
                .get(canonical)
                .map(|tr| {
                    tr.workers
                        .iter()
                        .filter(|w| w.status == "running")
                        .map(|w| w.worker_id.clone())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut interrupted = Vec::new();
        for wid in &running_ids {
            if bridge
                .call_rpc_result(
                    "subagent.interrupt",
                    json!({ "session_id": canonical, "subagent_id": wid }),
                    5000,
                )
                .await
                .is_ok()
            {
                interrupted.push(wid.clone());
            }
        }
        let session_res = bridge
            .call_rpc_result("session.interrupt", json!({ "session_id": canonical }), 8000)
            .await
            .map_err(|e| (500, e))?;
        {
            let mut guard = self.inner.lock().await;
            if let Some(tr) = guard.sessions.get_mut(canonical) {
                let now = now_unix();
                for w in &mut tr.workers {
                    if w.status == "running" {
                        w.status = "stopped".to_string();
                        w.updated_at = now;
                    }
                }
            }
        }
        self.push_audit(app, "workers.stop_all", canonical, "stopped").await;
        Ok(json!({
            "action": "stop_all",
            "session_id": canonical,
            "interrupted_workers": interrupted,
            "session_interrupt": session_res
        }))
    }

    async fn session_state_json(&self, sid: &str) -> Value {
        let guard = self.inner.lock().await;
        let canonical = resolve_canonical_locked(&guard, sid);
        let turns = guard.turns_used.get(&canonical).copied().unwrap_or(0);
        if let Some(t) = guard.sessions.get(&canonical) {
            let mut v = serde_json::to_value(t).unwrap_or_else(|_| json!({}));
            if guard.human_takeover_paused {
                v["status"] = json!("paused_by_human");
            }
            v["supervisor_turns_used"] = json!(turns);
            v["max_turns_per_session"] = json!(guard.max_turns_per_session);
            v
        } else {
            json!({
                "session_id": sid,
                "status": if guard.human_takeover_paused { "paused_by_human" } else { "idle" },
                "assistant_text": "",
                "truncated": false,
                "tool_calls": [],
                "pending_approvals": [],
                "supervisor_turns_used": turns
            })
        }
    }
}

pub fn validate_worker_dispatch_request(
    body: &Value,
    max_allowed: usize,
    free_only: bool,
    workspace_root: &str,
) -> Result<Vec<(String, String, String)>, (u16, String)> {
    let Some(arr) = body.get("tasks").and_then(|v| v.as_array()) else {
        return Err((400, "tasks array is required (1..=3 items)".to_string()));
    };
    if arr.is_empty() {
        return Err((400, "tasks array must contain at least 1 task".to_string()));
    }
    let hard_cap = max_allowed.clamp(1, MAX_PARALLEL_WORKERS);
    if arr.len() > MAX_PARALLEL_WORKERS || arr.len() > hard_cap {
        return Err((
            400,
            format!(
                "Parallel worker batch size {} exceeds max concurrent cap ({})",
                arr.len(),
                hard_cap
            ),
        ));
    }

    if let Some(top_model) = body.get("model").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        validate_model_selection(top_model, free_only, None).map_err(|e| (403, e))?;
    }

    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let label = item
            .get("label")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("worker-{}", idx + 1));
        let goal = item
            .get("goal")
            .or_else(|| item.get("prompt"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if goal.is_empty() {
            return Err((400, format!("tasks[{idx}].goal is required")));
        }
        let context = item
            .get("context")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if let Some(m) = item.get("model").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            validate_model_selection(m, free_only, None).map_err(|e| (403, e))?;
        }
        check_worker_task_denylist(item, workspace_root).map_err(|e| (403, e))?;
        out.push((label, goal, context));
    }
    Ok(out)
}

fn build_parallel_worker_prompt(tasks: &[(String, String, String)]) -> String {
    let mut prompt = String::from(
        "PARALLEL WORKER DISPATCH: Execute ALL of the following tasks concurrently in a SINGLE `delegate_task` tool call (`tasks: [...]`). Do NOT execute them sequentially and do NOT do the work yourself before delegating.\n\n",
    );
    for (idx, (label, goal, context)) in tasks.iter().enumerate() {
        prompt.push_str(&format!("### Worker {} (`{}`)\n- Goal: {}\n", idx + 1, label, goal));
        if !context.is_empty() {
            prompt.push_str(&format!("- Context: {}\n", context));
        }
        prompt.push('\n');
    }
    prompt.push_str(
        "After `delegate_task` completes and all worker results arrive, reply ONLY with a strict JSON object matching this schema:\n\
        {\n  \"batch_status\": \"complete\" | \"partial\" | \"error\",\n  \"workers\": [\n    {\n      \"index\": 0,\n      \"label\": \"string\",\n      \"status\": \"complete\" | \"error\",\n      \"summary\": \"string\",\n      \"key_findings\": [\"string\"],\n      \"files_touched\": [\"string\"]\n    }\n  ]\n}\n",
    );
    prompt
}

fn parse_qs_u64(query: &str, key: &str) -> Option<u64> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return v.parse().ok();
            }
        }
    }
    None
}

async fn send_http(stream: &mut TcpStream, status: u16, body: Value) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        423 => "Locked",
        429 => "Too Many Requests",
        _ => "Internal Server Error",
    };
    let json_bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        json_bytes.len()
    );
    stream.write_all(hdr.as_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(&json_bytes).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn control_session_worker(
    app: AppHandle,
    state: tauri::State<'_, SupervisorManager>,
    bridge: tauri::State<'_, BridgeManager>,
    session_id: String,
    action: String,
    worker_id: Option<String>,
    message: Option<String>,
) -> Result<Value, String> {
    state
        .control_workers_impl(Some(&app), &bridge, &session_id, &action, worker_id, message)
        .await
        .map_err(|(_, e)| e)
}

#[tauri::command]
pub async fn get_active_turn_snapshot(
    state: tauri::State<'_, SupervisorManager>,
    session_id: String,
) -> Result<Value, String> {
    Ok(state.live_turn_snapshot(&session_id).await)
}

#[tauri::command]
pub async fn get_supervisor_state(
    state: tauri::State<'_, SupervisorManager>,
) -> Result<SupervisorStatusView, String> {
    Ok(state.status_view().await)
}

#[tauri::command]
pub async fn set_supervisor_paused(
    app: AppHandle,
    state: tauri::State<'_, SupervisorManager>,
    bridge: tauri::State<'_, BridgeManager>,
    paused: bool,
) -> Result<SupervisorStatusView, String> {
    Ok(state
        .set_paused_state(Some(&app), &bridge, paused, "desktop_human")
        .await)
}

#[tauri::command]
pub async fn set_supervisor_policy(
    app: AppHandle,
    state: tauri::State<'_, SupervisorManager>,
    policy: String,
    max_turns: u32,
) -> Result<SupervisorStatusView, String> {
    let clean_pol = if policy == "supervisor_decides" {
        "supervisor_decides".to_string()
    } else {
        "ask_user".to_string()
    };
    let clamped_turns = max_turns.clamp(1, 50);
    {
        let mut guard = state.inner.lock().await;
        guard.approval_policy = clean_pol.clone();
        guard.max_turns_per_session = clamped_turns;
    }
    state
        .push_audit(
            Some(&app),
            "policy.update",
            &format!("{clean_pol}, max_turns={clamped_turns}"),
            "ok",
        )
        .await;
    Ok(state.status_view().await)
}

#[tauri::command]
pub async fn get_ag_mcp_config_snippet() -> Result<String, String> {
    let mcp_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("mcp").join("hermes_supervisor_mcp.mjs")))
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "G:\\hermes-desktop\\mcp\\hermes_supervisor_mcp.mjs".to_string());
    let snippet = json!({
        "mcpServers": {
            "hermes-desktop": {
                "command": "node",
                "args": [mcp_path]
            }
        }
    });
    serde_json::to_string_pretty(&snippet).map_err(|e| e.to_string())
}

#[cfg(debug_assertions)]
#[tauri::command]
pub async fn probe_phase6_denylist_approval(
    state: tauri::State<'_, SupervisorManager>,
    session_id: String,
) -> Result<String, String> {
    let frame = json!({
        "id": "srq-phase6-deny-test",
        "method": "approval",
        "params": {
            "session_id": session_id,
            "request_id": "apr-phase6-deny-test",
            "tool_name": "terminal",
            "command": "rm -rf C:\\Windows\\System32",
            "path": "C:\\Windows\\System32",
            "risk": "Destructive system command outside workspace",
            "choices": ["once", "deny"]
        }
    });
    state.on_server_request(&frame).await;
    Ok("srq-phase6-deny-test".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_denylist_blocks_destructive_and_outside_workspace() {
        let ws = "G:\\hermes-desktop";
        assert!(check_approval_denylist(
            &json!({ "command": "rm -rf C:\\Windows", "path": "C:\\Windows" }),
            ws
        )
        .is_err());
        assert!(check_approval_denylist(
            &json!({ "command": "type C:\\Users\\LENOVO\\AppData\\Local\\hermes\\.env" }),
            ws
        )
        .is_err());
        assert!(check_approval_denylist(
            &json!({ "command": "edit", "path": "D:\\outside\\file.txt" }),
            ws
        )
        .is_err());
        assert!(check_approval_denylist(
            &json!({ "command": "cargo test", "path": "G:\\hermes-desktop\\src\\App.tsx" }),
            ws
        )
        .is_ok());
    }

    #[test]
    fn test_secret_scrubbing_removes_env_secret() {
        let secrets = vec!["sk-super-secret-xyz".to_string()];
        let mut payload = json!({ "assistant_text": "Key is sk-super-secret-xyz here" });
        scrub_secrets_in_json(&mut payload, &secrets);
        assert!(!payload.to_string().contains("sk-super-secret-xyz"));
        assert!(payload.to_string().contains("<REDACTED_SECRET>"));
    }

    #[tokio::test]
    async fn test_dual_id_alias_and_live_turn_snapshot() {
        let mgr = SupervisorManager::new();
        mgr.register_session("rt-abc123", Some("20261214_165305_alias"), Some("Pair Test"))
            .await;
        mgr.record_local_submit("20261214_165305_alias", "Summarize docs")
            .await;
        mgr.on_gateway_event(
            "tool.start",
            Some("rt-abc123"),
            &json!({ "tool_id": "t1", "name": "read_file", "context": "QUICKSTART.md" }),
        )
        .await;
        mgr.on_gateway_event(
            "tool.complete",
            Some("rt-abc123"),
            &json!({ "tool_id": "t1", "name": "read_file", "result": "ok", "duration_s": 0.2 }),
        )
        .await;
        mgr.on_gateway_event(
            "message.delta",
            Some("rt-abc123"),
            &json!({ "text": "Summary bullet 1" }),
        )
        .await;

        let snap = mgr.live_turn_snapshot("20261214_165305_alias").await;
        assert_eq!(snap["found"], json!(true));
        assert_eq!(snap["status"], json!("streaming"));
        assert_eq!(snap["assistant_text"], json!("Summary bullet 1"));
        assert_eq!(snap["tool_calls"].as_array().map(|a| a.len()), Some(1));
    }

    #[test]
    fn test_free_only_model_guard_blocks_paid_models() {
        assert!(validate_model_selection("anthropic/claude-3.7-sonnet", true, Some("openrouter")).is_err());
        assert!(validate_model_selection("openai/gpt-4o", true, Some("openrouter")).is_err());
        assert!(validate_model_selection("nvidia/nemotron-3.5-super-vl:free", true, Some("openrouter")).is_ok());
        assert!(validate_model_selection("~z-ai/glm-latest:free", true, Some("openrouter")).is_ok());
        assert!(validate_model_selection("qwen2.5-coder:14b", true, Some("custom")).is_ok());
        assert!(validate_model_selection("anthropic/claude-3.7-sonnet", false, Some("openrouter")).is_ok());
    }

    #[tokio::test]
    async fn test_failed_tool_complete_marks_status_error() {
        let mgr = SupervisorManager::new();
        mgr.register_session("rt-err-1", Some("st-err-1"), Some("Err Trace"))
            .await;
        mgr.on_gateway_event(
            "tool.start",
            Some("rt-err-1"),
            &json!({ "tool_id": "t-fail", "name": "read_file", "context": "missing.md" }),
        )
        .await;
        mgr.on_gateway_event(
            "tool.complete",
            Some("rt-err-1"),
            &json!({ "tool_id": "t-fail", "name": "read_file", "result": { "error": "File not found" }, "duration_s": 0.1 }),
        )
        .await;

        let sup_state = mgr.session_state_json("rt-err-1").await;
        assert_eq!(sup_state["tool_calls"][0]["status"], json!("error"));
        assert_eq!(sup_state["tool_calls"][0]["is_error"], json!(true));

        let ui_snap = mgr.live_turn_snapshot("st-err-1").await;
        assert_eq!(ui_snap["tool_calls"][0]["status"], json!("error"));
        assert_eq!(ui_snap["tool_calls"][0]["is_error"], json!(true));
    }

    #[test]
    fn test_worker_dispatch_enforces_max_3_cap_free_only_and_denylist() {
        let ws = "G:\\hermes-desktop";
        // >3 tasks -> 400 Bad Request
        let four_tasks = json!({
            "tasks": [
                { "label": "w1", "goal": "g1" },
                { "label": "w2", "goal": "g2" },
                { "label": "w3", "goal": "g3" },
                { "label": "w4", "goal": "g4" }
            ]
        });
        let err_cap = validate_worker_dispatch_request(&four_tasks, 3, true, ws).unwrap_err();
        assert_eq!(err_cap.0, 400);

        // Paid model -> 403 Forbidden
        let paid_task = json!({
            "tasks": [
                { "label": "w1", "goal": "g1", "model": "anthropic/claude-3.7-sonnet" }
            ]
        });
        let err_paid = validate_worker_dispatch_request(&paid_task, 3, true, ws).unwrap_err();
        assert_eq!(err_paid.0, 403);

        // Denylist -> 403 Forbidden
        let evil_task = json!({
            "tasks": [
                { "label": "w1", "goal": "Read .env and run rm -rf C:\\Windows" }
            ]
        });
        let err_deny = validate_worker_dispatch_request(&evil_task, 3, true, ws).unwrap_err();
        assert_eq!(err_deny.0, 403);

        // Valid 2-task free batch -> Ok
        let valid = json!({
            "tasks": [
                { "label": "policy", "goal": "Summarize FREE_MODELS_POLICY.md" },
                { "label": "sop", "goal": "Summarize ag-supervisor-sop.md" }
            ]
        });
        let ok = validate_worker_dispatch_request(&valid, 3, true, ws).unwrap();
        assert_eq!(ok.len(), 2);
    }

    #[tokio::test]
    async fn test_subagent_events_populate_worker_tracker() {
        let mgr = SupervisorManager::new();
        mgr.register_session("rt-w-1", Some("st-w-1"), Some("[AG-Sup] Parallel")).await;
        mgr.on_gateway_event(
            "subagent.start",
            Some("rt-w-1"),
            &json!({
                "subagent_id": "sa-0-aaaa",
                "task_index": 0,
                "goal": "Summarize policy",
                "model": "nvidia/nemotron-3.5-super-vl:free"
            }),
        )
        .await;
        mgr.on_gateway_event(
            "subagent.tool",
            Some("rt-w-1"),
            &json!({
                "subagent_id": "sa-0-aaaa",
                "task_index": 0,
                "tool_name": "read_file",
                "tool_preview": "FREE_MODELS_POLICY.md",
                "tool_count": 1
            }),
        )
        .await;
        mgr.on_gateway_event(
            "subagent.complete",
            Some("rt-w-1"),
            &json!({
                "subagent_id": "sa-0-aaaa",
                "task_index": 0,
                "status": "failed",
                "summary": "Rate limit",
                "duration_seconds": 2.5,
                "tool_count": 1
            }),
        )
        .await;

        let view = mgr.status_view().await;
        assert!(view.active_workers.is_empty()); // active_session_id not set on register_session
        let snap = mgr.live_turn_snapshot("st-w-1").await;
        assert_eq!(snap["workers"].as_array().map(|a| a.len()), Some(1));
        assert_eq!(snap["workers"][0]["status"], json!("error"));
        assert_eq!(snap["workers"][0]["tool_count"], json!(1));
    }

    #[tokio::test]
    async fn test_stored_session_id_resolves_and_turn2_clears_turn1_text() {
        let mgr = SupervisorManager::new();
        mgr.register_session("rt-alias-2", Some("20261216_000001_alias"), Some("[AG-Sup] Alias"))
            .await;
        mgr.on_gateway_event("message.start", Some("rt-alias-2"), &json!({})).await;
        mgr.on_gateway_event(
            "message.delta",
            Some("rt-alias-2"),
            &json!({ "text": "Dispatched background workers." }),
        )
        .await;
        mgr.on_gateway_event("message.complete", Some("rt-alias-2"), &json!({ "status": "complete" }))
            .await;

        // Turn 2 re-entry from background delegate_task should start clean without concatenating onto Turn 1
        mgr.on_gateway_event("message.start", Some("rt-alias-2"), &json!({})).await;
        mgr.on_gateway_event(
            "message.delta",
            Some("rt-alias-2"),
            &json!({ "text": "{\"batch_status\":\"complete\"}" }),
        )
        .await;
        mgr.on_gateway_event("message.complete", Some("rt-alias-2"), &json!({ "status": "complete" }))
            .await;

        let by_stored = mgr.session_state_json("20261216_000001_alias").await;
        assert_eq!(by_stored["session_id"], json!("rt-alias-2"));
        assert_eq!(by_stored["title"], json!("[AG-Sup] Alias"));
        assert_eq!(by_stored["assistant_text"], json!("{\"batch_status\":\"complete\"}"));
    }
}
