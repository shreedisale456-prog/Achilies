use crate::hermes_locator::{
    resolve_hermes, resolve_runtime_dir, validate_model_selection, HermesLocation,
};
use crate::job_supervisor::JobSupervisor;
use crate::supervisor_bridge::SupervisorManager;
use crate::workspace_fs::read_free_models_only_setting;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::{oneshot, Mutex};
use tokio::time::{timeout, Duration};

const STDERR_CAP: usize = 200;
const TOOL_OUTPUT_CAP_BYTES: usize = 16 * 1024;

fn exports_dir() -> PathBuf {
    resolve_runtime_dir().join("exports")
}

fn tool_logs_dir() -> PathBuf {
    resolve_runtime_dir().join("tool-logs")
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeStatus {
    pub state: String,
    pub pid: Option<u32>,
    pub job_pids: Vec<u32>,
    pub handshake_ok: bool,
    pub hermes_home: String,
    pub python_exe: Option<String>,
    pub hermes_exe: Option<String>,
    pub provider_configured: bool,
    pub runtime_ok: Option<bool>,
    pub runtime_error: Option<String>,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub last_error: Option<String>,
    pub stderr_tail: Vec<String>,
}

struct BridgeRuntime {
    supervisor: Option<JobSupervisor>,
    stdin: Option<ChildStdin>,
    child: Option<tokio::process::Child>,
    pending: HashMap<u64, oneshot::Sender<Value>>,
    stderr_lines: VecDeque<String>,
    state: String,
    handshake_ok: bool,
    runtime_ok: Option<bool>,
    runtime_error: Option<String>,
    last_error: Option<String>,
    location: HermesLocation,
}

#[derive(Clone)]
pub struct BridgeManager {
    inner: Arc<Mutex<BridgeRuntime>>,
    next_id: Arc<AtomicU64>,
    supervisor: SupervisorManager,
}

impl BridgeManager {
    pub fn new(supervisor: SupervisorManager) -> Self {
        let location = resolve_hermes(None);
        Self {
            inner: Arc::new(Mutex::new(BridgeRuntime {
                supervisor: None,
                stdin: None,
                child: None,
                pending: HashMap::new(),
                stderr_lines: VecDeque::with_capacity(STDERR_CAP),
                state: "Stopped".to_string(),
                handshake_ok: false,
                runtime_ok: None,
                runtime_error: None,
                last_error: None,
                location,
            })),
            next_id: Arc::new(AtomicU64::new(1)),
            supervisor,
        }
    }

    pub async fn start(&self, app: AppHandle) -> Result<(), String> {
        self.shutdown().await;

        let location = resolve_hermes(None);
        let python_exe = location
            .python_exe
            .clone()
            .ok_or_else(|| "Could not resolve Hermes Python interpreter".to_string())?;

        let (supervisor, mut child) = JobSupervisor::spawn_tui_gateway(
            &python_exe,
            &location.hermes_agent_dir,
            &location.hermes_home,
        )?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to capture tui_gateway stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "Failed to capture tui_gateway stderr".to_string())?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to capture tui_gateway stdin".to_string())?;

        {
            let mut guard = self.inner.lock().await;
            guard.location = location;
            guard.supervisor = Some(supervisor);
            guard.stdin = Some(stdin);
            guard.child = Some(child);
            guard.pending.clear();
            guard.stderr_lines.clear();
            guard.state = "Starting".to_string();
            guard.handshake_ok = false;
            guard.runtime_ok = None;
            guard.runtime_error = None;
            guard.last_error = None;
        }
        let _ = app.emit("bridge://status", self.status().await);

        let manager_out = self.clone();
        let app_out = app.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    manager_out.handle_frame(&app_out, val).await;
                }
            }
            let unexpected = {
                let mut guard = manager_out.inner.lock().await;
                let was_unexpected = guard.state != "Stopping" && guard.state != "Stopped";
                if was_unexpected {
                    guard.state = "Disconnected".to_string();
                    guard.handshake_ok = false;
                    guard.last_error = Some("tui_gateway stdout closed unexpectedly".to_string());
                }
                was_unexpected
            };
            let st = manager_out.status().await;
            let _ = app_out.emit("bridge://status", &st);
            if unexpected {
                let _ = app_out.emit("bridge:disconnected", &st);
            }
        });

        let manager_err = self.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let mut guard = manager_err.inner.lock().await;
                if guard.stderr_lines.len() >= STDERR_CAP {
                    guard.stderr_lines.pop_front();
                }
                guard.stderr_lines.push_back(line);
            }
        });

        Ok(())
    }

    async fn handle_frame(&self, app: &AppHandle, val: Value) {
        let has_method = val.get("method").and_then(|m| m.as_str()).is_some();
        let id_val = val.get("id");

        // 1. JSON-RPC Response frame (no method, numeric id)
        if !has_method {
            if let Some(id) = id_val.and_then(|v| v.as_u64()) {
                let tx = {
                    let mut guard = self.inner.lock().await;
                    guard.pending.remove(&id)
                };
                if let Some(sender) = tx {
                    let _ = sender.send(val);
                }
            }
            return;
        }

        // 2. Server-to-Client Request frame (has both id and method != "event")
        if let Some(req_id) = id_val.cloned() {
            if val.get("method").and_then(|m| m.as_str()) != Some("event") {
                let req_frame = json!({
                    "id": req_id,
                    "method": val.get("method").cloned().unwrap_or(Value::Null),
                    "params": val.get("params").cloned().unwrap_or(json!({})),
                });
                self.supervisor.on_server_request(&req_frame).await;
                let _ = app.emit("bridge://server_request", &req_frame);
                return;
            }
        }

        // 3. Gateway notification event
        if val.get("method").and_then(|m| m.as_str()) == Some("event") {
            let ev_type = val
                .pointer("/params/type")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
            let mut outbound = val;
            if ev_type == "tool.complete" {
                spool_large_tool_output(&mut outbound);
            }
            let ev_sid = outbound.pointer("/params/session_id").and_then(|v| v.as_str());
            let ev_payload = outbound.pointer("/params/payload").cloned().unwrap_or(json!({}));
            self.supervisor
                .on_gateway_event_with_app(&ev_type, ev_sid, &ev_payload, Some(app))
                .await;
            let _ = app.emit("bridge://event", &outbound);

            if ev_type == "gateway.ready" {
                let mgr = self.clone();
                let app_c = app.clone();
                tokio::spawn(async move {
                    match mgr
                        .call_rpc("client.capabilities", json!({ "server_requests": true }), 8000)
                        .await
                    {
                        Ok(_) => {
                            // Also run setup.runtime_check for accurate credential readiness
                            let rt = mgr
                                .call_rpc_result("setup.runtime_check", json!({}), 10000)
                                .await
                                .ok();
                            let mut guard = mgr.inner.lock().await;
                            guard.state = "Connected".to_string();
                            guard.handshake_ok = true;
                            guard.last_error = None;
                            if let Some(rt_val) = rt {
                                guard.runtime_ok = rt_val.get("ok").and_then(|v| v.as_bool());
                                guard.runtime_error = rt_val
                                    .get("error")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string());
                                if let Some(p) = rt_val.get("provider").and_then(|v| v.as_str()) {
                                    if !p.is_empty() {
                                        guard.location.active_provider = Some(p.to_string());
                                    }
                                }
                                if let Some(m) = rt_val.get("model").and_then(|v| v.as_str()) {
                                    if !m.is_empty() {
                                        guard.location.active_model = Some(m.to_string());
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let mut guard = mgr.inner.lock().await;
                            guard.state = "Error".to_string();
                            guard.handshake_ok = false;
                            guard.last_error = Some(format!("Handshake failed: {e}"));
                        }
                    }
                    let _ = app_c.emit("bridge://status", mgr.status().await);
                });
            }
        }
    }

    pub async fn send_raw_frame(&self, frame: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(frame).map_err(|e| e.to_string())?;
        line.push('\n');
        let mut guard = self.inner.lock().await;
        let Some(stdin) = guard.stdin.as_mut() else {
            return Err("Bridge stdin is not connected".to_string());
        };
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Write failed: {e}"))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("Flush failed: {e}"))?;
        Ok(())
    }

    pub async fn call_rpc(&self, method: &str, params: Value, timeout_ms: u64) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        line.push('\n');

        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self.inner.lock().await;
            if guard.stdin.is_none() {
                return Err("Bridge stdin is not connected".to_string());
            }
            guard.pending.insert(id, tx);
            let stdin = guard.stdin.as_mut().unwrap();
            if let Err(e) = stdin.write_all(line.as_bytes()).await {
                guard.pending.remove(&id);
                return Err(format!("Write failed: {e}"));
            }
            if let Err(e) = stdin.flush().await {
                guard.pending.remove(&id);
                return Err(format!("Flush failed: {e}"));
            }
        }

        match timeout(Duration::from_millis(timeout_ms), rx).await {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(_)) => Err("RPC response channel closed".to_string()),
            Err(_) => {
                let mut guard = self.inner.lock().await;
                guard.pending.remove(&id);
                Err(format!("RPC timeout after {timeout_ms}ms for {method}"))
            }
        }
    }

    pub async fn call_rpc_result(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let frame = self.call_rpc(method, params, timeout_ms).await?;
        if let Some(err) = frame.get("error") {
            let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(-1);
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Unknown RPC error");
            return Err(format!("RPC error ({code}): {msg}"));
        }
        Ok(frame.get("result").cloned().unwrap_or(Value::Null))
    }

    pub async fn status(&self) -> BridgeStatus {
        let guard = self.inner.lock().await;
        let job_pids = guard
            .supervisor
            .as_ref()
            .map(|s| s.list_job_pids())
            .unwrap_or_default();
        BridgeStatus {
            state: guard.state.clone(),
            pid: guard.supervisor.as_ref().map(|s| s.root_pid),
            job_pids,
            handshake_ok: guard.handshake_ok,
            hermes_home: guard.location.hermes_home.to_string_lossy().to_string(),
            python_exe: guard
                .location
                .python_exe
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            hermes_exe: guard
                .location
                .hermes_exe
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            provider_configured: guard.location.provider_configured,
            runtime_ok: guard.runtime_ok,
            runtime_error: guard.runtime_error.clone(),
            active_provider: guard.location.active_provider.clone(),
            active_model: guard.location.active_model.clone(),
            last_error: guard.last_error.clone(),
            stderr_tail: guard.stderr_lines.iter().cloned().collect(),
        }
    }

    pub async fn shutdown(&self) {
        let (mut child_opt, sup_opt) = {
            let mut guard = self.inner.lock().await;
            guard.state = "Stopping".to_string();
            guard.handshake_ok = false;
            guard.stdin.take();
            guard.pending.clear();
            (guard.child.take(), guard.supervisor.take())
        };

        if let Some(child) = child_opt.as_mut() {
            let _ = timeout(Duration::from_millis(1500), child.wait()).await;
        }
        if let Some(sup) = sup_opt {
            sup.close_job();
        }
        let _ = std::fs::remove_dir_all(tool_logs_dir());
        let mut guard = self.inner.lock().await;
        guard.state = "Stopped".to_string();
    }

    pub async fn refresh_runtime_status(&self, app: &AppHandle) {
        let loc = resolve_hermes(None);
        let rt = self
            .call_rpc_result("setup.runtime_check", json!({}), 10000)
            .await
            .ok();
        {
            let mut guard = self.inner.lock().await;
            guard.location = loc;
            if let Some(rt_val) = rt {
                guard.runtime_ok = rt_val.get("ok").and_then(|v| v.as_bool());
                guard.runtime_error = rt_val
                    .get("error")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if let Some(p) = rt_val.get("provider").and_then(|v| v.as_str()) {
                    if !p.is_empty() {
                        guard.location.active_provider = Some(p.to_string());
                    }
                }
                if let Some(m) = rt_val.get("model").and_then(|v| v.as_str()) {
                    if !m.is_empty() {
                        guard.location.active_model = Some(m.to_string());
                    }
                }
            }
        }
        let _ = app.emit("bridge://status", self.status().await);
    }
}

fn sanitize_log_id(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(64)
        .collect();
    if clean.is_empty() {
        "tool_log".to_string()
    } else {
        clean
    }
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn spool_large_tool_output(frame: &mut Value) {
    let Some(payload) = frame.pointer_mut("/params/payload").and_then(|p| p.as_object_mut()) else {
        return;
    };
    let tool_id = payload
        .get("tool_id")
        .and_then(|v| v.as_str())
        .unwrap_or("tool")
        .to_string();

    let full_text = if let Some(rt) = payload.get("result_text").and_then(|v| v.as_str()) {
        rt.to_string()
    } else if let Some(r) = payload.get("result") {
        if let Some(s) = r.as_str() {
            s.to_string()
        } else {
            serde_json::to_string_pretty(r).unwrap_or_default()
        }
    } else {
        return;
    };

    if full_text.len() <= TOOL_OUTPUT_CAP_BYTES {
        return;
    }

    let log_id = sanitize_log_id(&tool_id);
    let logs_dir = tool_logs_dir();
    if std::fs::create_dir_all(&logs_dir).is_ok() {
        let log_path = logs_dir.join(format!("{log_id}.txt"));
        let _ = std::fs::write(&log_path, full_text.as_bytes());
    }

    let preview = truncate_utf8_bytes(&full_text, TOOL_OUTPUT_CAP_BYTES).to_string();
    let total_bytes = full_text.len();
    payload.insert("result_text".to_string(), Value::String(preview));
    payload.insert("result".to_string(), Value::Null);
    payload.insert("_spooled".to_string(), Value::Bool(true));
    payload.insert("_full_bytes".to_string(), json!(total_bytes));
    payload.insert("_tool_log_id".to_string(), Value::String(log_id));
}

#[tauri::command]
pub async fn get_bridge_status(state: tauri::State<'_, BridgeManager>) -> Result<BridgeStatus, String> {
    Ok(state.status().await)
}

#[tauri::command]
pub async fn restart_bridge(
    app: AppHandle,
    state: tauri::State<'_, BridgeManager>,
) -> Result<BridgeStatus, String> {
    state.start(app).await?;
    Ok(state.status().await)
}

#[tauri::command]
pub async fn rpc_ping_status(state: tauri::State<'_, BridgeManager>) -> Result<Value, String> {
    let ping = state.call_rpc("ping", json!({}), 5000).await?;
    let setup = state.call_rpc("setup.status", json!({}), 5000).await?;
    let runtime = state.call_rpc("setup.runtime_check", json!({}), 8000).await?;
    Ok(json!({
        "ping": ping,
        "setup_status": setup,
        "setup_runtime_check": runtime
    }))
}

#[tauri::command]
pub async fn test_interrupt_signal(state: tauri::State<'_, BridgeManager>) -> Result<Value, String> {
    state
        .call_rpc("session.interrupt", json!({ "session_id": "__phase1_probe__" }), 5000)
        .await
}

#[tauri::command]
pub async fn get_setup_status(state: tauri::State<'_, BridgeManager>) -> Result<Value, String> {
    let status = state.call_rpc_result("setup.status", json!({}), 8000).await?;
    let runtime = state
        .call_rpc_result("setup.runtime_check", json!({}), 10000)
        .await?;
    Ok(json!({
        "setup_status": status,
        "runtime_check": runtime
    }))
}

#[tauri::command]
pub async fn list_sessions(
    state: tauri::State<'_, BridgeManager>,
    limit: Option<u32>,
) -> Result<Value, String> {
    state
        .call_rpc_result("session.list", json!({ "limit": limit.unwrap_or(200) }), 10000)
        .await
}

#[tauri::command]
pub async fn create_session(
    state: tauri::State<'_, BridgeManager>,
    title: Option<String>,
    model: Option<String>,
    provider: Option<String>,
) -> Result<Value, String> {
    let mut params = json!({ "source": "desktop" });
    if let Some(t) = title.as_deref().filter(|s| !s.trim().is_empty()) {
        params["title"] = Value::String(t.to_string());
    }
    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
        params["model"] = Value::String(m);
    }
    if let Some(p) = provider.filter(|s| !s.trim().is_empty()) {
        params["provider"] = Value::String(p);
    }
    let res = state.call_rpc_result("session.create", params, 15000).await?;
    if let Some(rt_id) = res.get("session_id").and_then(|v| v.as_str()) {
        let st_id = res.get("stored_session_id").and_then(|v| v.as_str());
        let t_str = res
            .pointer("/info/title")
            .and_then(|v| v.as_str())
            .or_else(|| title.as_deref());
        state.supervisor.register_session(rt_id, st_id, t_str).await;
    }
    Ok(res)
}

#[tauri::command]
pub async fn resume_session(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
) -> Result<Value, String> {
    let res = state
        .call_rpc_result(
            "session.resume",
            json!({ "session_id": session_id, "source": "desktop" }),
            15000,
        )
        .await?;
    if let Some(rt_id) = res.get("session_id").and_then(|v| v.as_str()) {
        let st_id = res
            .get("stored_session_id")
            .or_else(|| res.get("resumed"))
            .and_then(|v| v.as_str())
            .or(Some(session_id.as_str()));
        let t_str = res.pointer("/info/title").and_then(|v| v.as_str());
        state.supervisor.register_session(rt_id, st_id, t_str).await;
    }
    Ok(res)
}

#[tauri::command]
pub async fn close_session(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
) -> Result<Value, String> {
    state
        .call_rpc_result("session.close", json!({ "session_id": session_id }), 10000)
        .await
}

#[tauri::command]
pub async fn rename_session(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
    title: String,
    is_live: bool,
) -> Result<Value, String> {
    if is_live {
        return state
            .call_rpc_result(
                "session.title",
                json!({ "session_id": session_id, "title": title }),
                10000,
            )
            .await;
    }
    // Stored-only session: resume transiently, rename, then close
    let resumed = state
        .call_rpc_result(
            "session.resume",
            json!({ "session_id": session_id, "lazy": true, "omit_messages": true }),
            15000,
        )
        .await?;
    let runtime_id = resumed
        .get("session_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing runtime session_id on resume".to_string())?;
    let res = state
        .call_rpc_result(
            "session.title",
            json!({ "session_id": runtime_id, "title": title }),
            10000,
        )
        .await;
    let _ = state
        .call_rpc_result("session.close", json!({ "session_id": runtime_id }), 8000)
        .await;
    res
}

#[tauri::command]
pub async fn delete_session(
    state: tauri::State<'_, BridgeManager>,
    stored_session_id: String,
    active_runtime_id: Option<String>,
) -> Result<Value, String> {
    if let Some(rt_id) = active_runtime_id.filter(|s| !s.is_empty()) {
        let _ = state
            .call_rpc_result("session.close", json!({ "session_id": rt_id }), 8000)
            .await;
    }
    state
        .call_rpc_result("session.delete", json!({ "session_id": stored_session_id }), 10000)
        .await
}

#[tauri::command]
pub async fn export_session(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
    stored_session_id: Option<String>,
    title: Option<String>,
    format: String,
) -> Result<String, String> {
    let snap = state
        .call_rpc_result(
            "session.history",
            json!({ "session_id": session_id }),
            15000,
        )
        .await;
    let messages = match snap {
        Ok(v) => v.get("messages").cloned().unwrap_or_else(|| json!([])),
        Err(_) => {
            let target = stored_session_id.unwrap_or_else(|| session_id.clone());
            let r = state
                .call_rpc_result("session.resume", json!({ "session_id": target }), 15000)
                .await?;
            r.get("messages").cloned().unwrap_or_else(|| json!([]))
        }
    };

    let exp_dir = exports_dir();
    std::fs::create_dir_all(&exp_dir).map_err(|e| format!("Export dir error: {e}"))?;
    let safe_title: String = title
        .as_deref()
        .unwrap_or("session")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(40)
        .collect();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let ext = if format == "json" { "json" } else { "md" };
    let path = exp_dir.join(format!("{safe_title}_{ts}.{ext}"));

    if ext == "json" {
        let content = serde_json::to_string_pretty(&json!({
            "session_id": session_id,
            "title": title,
            "messages": messages
        }))
        .map_err(|e| e.to_string())?;
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
    } else {
        let mut md = format!("# {}\n\nSession ID: `{}`\n\n---\n\n", title.unwrap_or_else(|| "Hermes Session".into()), session_id);
        if let Some(arr) = messages.as_array() {
            for msg in arr {
                let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("unknown");
                let text = msg
                    .get("content")
                    .or_else(|| msg.get("text"))
                    .and_then(|c| c.as_str())
                    .unwrap_or("");
                md.push_str(&format!("## {}\n\n{}\n\n", role.to_uppercase(), text));
            }
        }
        std::fs::write(&path, md).map_err(|e| e.to_string())?;
    }

    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn submit_prompt(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
    text: String,
) -> Result<Value, String> {
    state.supervisor.record_local_submit(&session_id, &text).await;
    state
        .call_rpc_result(
            "prompt.submit",
            json!({ "session_id": session_id, "text": text }),
            15000,
        )
        .await
}

#[tauri::command]
pub async fn interrupt_session(
    state: tauri::State<'_, BridgeManager>,
    session_id: String,
) -> Result<Value, String> {
    state
        .call_rpc_result("session.interrupt", json!({ "session_id": session_id }), 10000)
        .await
}

#[tauri::command]
pub async fn respond_server_request(
    state: tauri::State<'_, BridgeManager>,
    id: Value,
    result: Value,
) -> Result<(), String> {
    state
        .send_raw_frame(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }))
        .await
}

#[tauri::command]
pub async fn get_provider_and_models(
    state: tauri::State<'_, BridgeManager>,
) -> Result<Value, String> {
    let opts = state
        .call_rpc_result(
            "model.options",
            json!({ "include_unconfigured": true }),
            15000,
        )
        .await?;
    let rt = state
        .call_rpc_result("setup.runtime_check", json!({}), 10000)
        .await
        .ok();
    Ok(json!({
        "model_options": opts,
        "runtime_check": rt
    }))
}

impl BridgeManager {
    pub async fn apply_model_selection(
        &self,
        app: &AppHandle,
        model: &str,
        session_id: Option<&str>,
    ) -> Result<Value, String> {
        let provider_hint = {
            let guard = self.inner.lock().await;
            guard.location.active_provider.clone()
        };
        validate_model_selection(
            model,
            read_free_models_only_setting(),
            provider_hint.as_deref(),
        )?;

        let clean_sid = session_id.map(str::trim).filter(|s| !s.is_empty());
        let res = if let Some(sid) = clean_sid {
            let params = json!({ "key": "model", "value": model, "session_id": sid });
            match self.call_rpc_result("config.set", params, 15000).await {
                Ok(v) => v,
                Err(e) if e.contains("live session") || e.contains("not found") || e.contains("4001") => {
                    crate::control_center::persist_default_model_in_config(model)?;
                    json!({ "key": "model", "value": model, "scope": "global", "persisted": true })
                }
                Err(e) => return Err(e),
            }
        } else {
            // tui_gateway `config.set model` requires a live session; global switches update config.yaml cleanly.
            crate::control_center::persist_default_model_in_config(model)?;
            json!({ "key": "model", "value": model, "scope": "global", "persisted": true })
        };

        {
            let mut guard = self.inner.lock().await;
            guard.location.active_model = res
                .get("value")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| Some(model.to_string()));
        }
        let _ = app.emit("bridge://status", self.status().await);
        Ok(res)
    }
}

#[tauri::command]
pub async fn set_active_model(
    app: AppHandle,
    state: tauri::State<'_, BridgeManager>,
    model: String,
    session_id: Option<String>,
) -> Result<Value, String> {
    state
        .apply_model_selection(&app, &model, session_id.as_deref())
        .await
}

#[tauri::command]
pub async fn get_process_tree_stats(
    state: tauri::State<'_, BridgeManager>,
) -> Result<Value, String> {
    let st = state.status().await;
    Ok(json!({
        "app_pid": std::process::id(),
        "gateway_root_pid": st.pid,
        "job_pids": st.job_pids
    }))
}

#[tauri::command]
pub async fn read_tool_log_chunk(
    call_id: String,
    offset: Option<u64>,
    limit: Option<usize>,
) -> Result<Value, String> {
    use std::io::{Read, Seek, SeekFrom};
    let log_id = sanitize_log_id(&call_id);
    let path = tool_logs_dir().join(format!("{log_id}.txt"));
    if !path.is_file() {
        return Err("Spooled tool log not found".to_string());
    }
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    let total_bytes = meta.len();
    let off = offset.unwrap_or(0).min(total_bytes);
    let lim = limit.unwrap_or(65536).min(262_144);
    let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(lim);
    file.take(lim as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    let next_offset = off + buf.len() as u64;
    Ok(json!({
        "call_id": log_id,
        "content": String::from_utf8_lossy(&buf).into_owned(),
        "offset": off,
        "next_offset": next_offset,
        "total_bytes": total_bytes,
        "has_more": next_offset < total_bytes
    }))
}

#[cfg(debug_assertions)]
#[tauri::command]
pub async fn probe_phase3_tool_and_approval(app: AppHandle) -> Result<(), String> {
    let big_output = format!(
        "{}\n[SPOOLED_TAIL_OK] End of 24KB output.",
        "X".repeat(24 * 1024)
    );
    let diff = "--- a/src/demo.rs\n+++ b/src/demo.rs\n@@ -1,3 +1,4 @@\n fn main() {\n-    println!(\"old\");\n+    println!(\"new\");\n+    println!(\"verified\");\n }";

    let start_frame = json!({
        "jsonrpc": "2.0",
        "method": "event",
        "params": {
            "type": "tool.start",
            "payload": {
                "tool_id": "probe_tc_24k",
                "name": "run_command",
                "context": "cargo check --all",
                "args": { "command": "cargo check --all", "path": "docs/bridge-contract.md" }
            }
        }
    });
    let _ = app.emit("bridge://event", &start_frame);

    let mut complete_frame = json!({
        "jsonrpc": "2.0",
        "method": "event",
        "params": {
            "type": "tool.complete",
            "payload": {
                "tool_id": "probe_tc_24k",
                "name": "run_command",
                "duration_s": 0.42,
                "result_text": big_output,
                "inline_diff": diff,
                "args": { "command": "cargo check --all", "path": "docs/bridge-contract.md" }
            }
        }
    });
    spool_large_tool_output(&mut complete_frame);
    let _ = app.emit("bridge://event", &complete_frame);

    let _ = app.emit(
        "bridge://server_request",
        json!({
            "id": "srq-probe-001",
            "method": "approval",
            "params": {
                "request_id": "apr-probe-001",
                "tool_name": "patch",
                "command": "Apply patch to src/demo.rs",
                "path": "src/demo.rs",
                "risk": "Modifies workspace source file",
                "choices": ["once", "session", "deny"],
                "inline_diff": diff
            }
        }),
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spool_large_tool_output_caps_at_16kb() {
        let big = "A".repeat(24 * 1024);
        let mut frame = json!({
            "jsonrpc": "2.0",
            "method": "event",
            "params": {
                "type": "tool.complete",
                "session_id": "s1",
                "payload": {
                    "tool_id": "unit_test_spool_24k",
                    "name": "run_command",
                    "result_text": big
                }
            }
        });
        spool_large_tool_output(&mut frame);
        let p = frame.pointer("/params/payload").unwrap();
        assert_eq!(p.get("_spooled").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(p.get("_full_bytes").and_then(|v| v.as_u64()), Some(24 * 1024));
        assert_eq!(
            p.get("result_text").and_then(|v| v.as_str()).map(|s| s.len()),
            Some(16 * 1024)
        );
        let spooled_file = tool_logs_dir().join("unit_test_spool_24k.txt");
        assert!(spooled_file.is_file());
        assert_eq!(std::fs::metadata(&spooled_file).unwrap().len(), 24 * 1024);
        let _ = std::fs::remove_file(&spooled_file);
    }
}
