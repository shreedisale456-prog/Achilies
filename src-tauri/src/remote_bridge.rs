use crate::bridge_client::BridgeManager;
use crate::hermes_locator::{resolve_runtime_dir, validate_model_selection};
use crate::supervisor_bridge::{
    generate_hex_token_32, load_active_secrets, scrub_secrets_in_json, SupervisorManager,
};
use crate::workspace_fs::{
    list_directory_for_manager, read_file_preview_for_manager, read_free_models_only_setting,
    WorkspaceManager,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::UdpSocket;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch, Mutex};
use tokio::time::{sleep, timeout, Duration};

const DEFAULT_REMOTE_PORT: u16 = 47622;
const STUDIO_3D_ROOT: &str = "G:\\hermes-3d-studio";
const STUDIO_3D_BRIDGE_REL: &str = ".runtime\\kernel-bridge.json";
const MAX_3D_PREVIEW_BYTES: u64 = 8 * 1024 * 1024;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const DELTA_COALESCE_MS: u64 = 35;

fn remote_config_path() -> PathBuf {
    resolve_runtime_dir().join("remote-config.json")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RemoteConfigFile {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_remote_port")]
    port: u16,
    #[serde(default = "generate_hex_token_32")]
    token: String,
}

fn default_remote_port() -> u16 {
    DEFAULT_REMOTE_PORT
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteHostCandidate {
    pub ip: String,
    pub label: String,
    pub kind: String, // "tailscale" | "lan" | "loopback"
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteStatusView {
    pub enabled: bool,
    pub active_port: Option<u16>,
    pub configured_port: u16,
    pub token_masked: String,
    pub token_last4: String,
    pub hosts: Vec<RemoteHostCandidate>,
    pub primary_host: String,
    pub ws_clients: usize,
    pub config_path: String,
    pub last_error: Option<String>,
}

struct RemoteInner {
    enabled: bool,
    configured_port: u16,
    active_port: Option<u16>,
    token: String,
    last_error: Option<String>,
    stop_tx: Option<watch::Sender<bool>>,
    ws_kick_tx: watch::Sender<(u64, u16)>, // (generation, close_code)
    ws_kick_gen: u64,
    ws_clients: Arc<AtomicUsize>,
}

#[derive(Clone)]
pub struct RemoteManager {
    inner: Arc<Mutex<RemoteInner>>,
}

fn load_or_init_remote_config() -> RemoteConfigFile {
    let path = remote_config_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<RemoteConfigFile>(&raw) {
            if cfg.port == 0 {
                cfg.port = DEFAULT_REMOTE_PORT;
            }
            if cfg.token.trim().len() < 32 {
                cfg.token = generate_hex_token_32();
                let _ = save_remote_config_atomic(&cfg);
            }
            return cfg;
        }
    }
    RemoteConfigFile {
        enabled: false,
        port: DEFAULT_REMOTE_PORT,
        token: generate_hex_token_32(),
    }
}

fn save_remote_config_atomic(cfg: &RemoteConfigFile) -> Result<(), String> {
    let path = remote_config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn mask_token(tok: &str) -> (String, String) {
    let last4: String = tok
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    (format!("••••{last4}"), last4)
}

fn is_tailscale_ip(ip: &str, adapter_name: &str) -> bool {
    if adapter_name.to_ascii_lowercase().contains("tailscale") {
        return true;
    }
    let parts: Vec<u8> = ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
    parts.len() == 4 && parts[0] == 100 && (64..=127).contains(&parts[1])
}

fn is_private_lan_ip(ip: &str) -> bool {
    let parts: Vec<u8> = ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
    if parts.len() != 4 {
        return false;
    }
    match (parts[0], parts[1]) {
        (192, 168) => true,
        (10, _) => true,
        (172, b) if (16..=31).contains(&b) => true,
        _ => false,
    }
}

pub fn detect_local_ipv4s() -> Vec<RemoteHostCandidate> {
    let mut list: Vec<RemoteHostCandidate> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if let Ok(out) = std::process::Command::new("ipconfig")
        .creation_flags(0x0800_0000)
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut current_adapter = String::from("Network");
        for line in text.lines() {
            let trimmed = line.trim_end();
            if !line.starts_with(' ') && !trimmed.is_empty() && trimmed.ends_with(':') {
                current_adapter = trimmed.trim_end_matches(':').to_string();
                continue;
            }
            if trimmed.contains("IPv4 Address") {
                if let Some((_, rhs)) = trimmed.split_once(':') {
                    let ip = rhs
                        .trim()
                        .trim_end_matches("(Preferred)")
                        .trim()
                        .to_string();
                    if ip.is_empty()
                        || ip == "127.0.0.1"
                        || ip.starts_with("169.254.")
                        || ip.parse::<std::net::Ipv4Addr>().is_err()
                    {
                        continue;
                    }
                    if seen.insert(ip.clone()) {
                        let kind = if is_tailscale_ip(&ip, &current_adapter) {
                            "tailscale"
                        } else if is_private_lan_ip(&ip) {
                            "lan"
                        } else {
                            "lan"
                        };
                        list.push(RemoteHostCandidate {
                            ip,
                            label: current_adapter.clone(),
                            kind: kind.to_string(),
                        });
                    }
                }
            }
        }
    }

    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(local) = sock.local_addr() {
                let ip = local.ip().to_string();
                if ip != "127.0.0.1" && !ip.starts_with("169.254.") && seen.insert(ip.clone()) {
                    let kind = if is_tailscale_ip(&ip, "") {
                        "tailscale"
                    } else {
                        "lan"
                    };
                    list.push(RemoteHostCandidate {
                        ip,
                        label: "Primary Outbound".to_string(),
                        kind: kind.to_string(),
                    });
                }
            }
        }
    }

    list.sort_by_key(|c| match c.kind.as_str() {
        "tailscale" => 0,
        "lan" => 1,
        _ => 2,
    });

    if list.is_empty() {
        list.push(RemoteHostCandidate {
            ip: "127.0.0.1".to_string(),
            label: "Loopback Only".to_string(),
            kind: "loopback".to_string(),
        });
    } else if !list.iter().any(|c| c.ip == "127.0.0.1") {
        list.push(RemoteHostCandidate {
            ip: "127.0.0.1".to_string(),
            label: "Local Loopback".to_string(),
            kind: "loopback".to_string(),
        });
    }
    list
}

impl RemoteManager {
    pub fn new() -> Self {
        let cfg = load_or_init_remote_config();
        let (ws_kick_tx, _) = watch::channel((0u64, 1000u16));
        Self {
            inner: Arc::new(Mutex::new(RemoteInner {
                enabled: cfg.enabled,
                configured_port: cfg.port,
                active_port: None,
                token: cfg.token,
                last_error: None,
                stop_tx: None,
                ws_kick_tx,
                ws_kick_gen: 0,
                ws_clients: Arc::new(AtomicUsize::new(0)),
            })),
        }
    }

    pub async fn start_if_enabled(
        &self,
        app: AppHandle,
        bridge: BridgeManager,
        supervisor: SupervisorManager,
        workspace: WorkspaceManager,
    ) {
        let should_start = { self.inner.lock().await.enabled };
        if should_start {
            let _ = self
                .set_enabled(Some(&app), true, bridge, supervisor, workspace)
                .await;
        }
    }

    pub async fn status_view(&self) -> RemoteStatusView {
        let hosts = detect_local_ipv4s();
        let primary_host = hosts
            .first()
            .map(|h| h.ip.clone())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let guard = self.inner.lock().await;
        let (token_masked, token_last4) = mask_token(&guard.token);
        RemoteStatusView {
            enabled: guard.enabled && guard.active_port.is_some(),
            active_port: guard.active_port,
            configured_port: guard.configured_port,
            token_masked,
            token_last4,
            hosts,
            primary_host,
            ws_clients: guard.ws_clients.load(Ordering::SeqCst),
            config_path: remote_config_path().to_string_lossy().to_string(),
            last_error: guard.last_error.clone(),
        }
    }

    pub async fn get_pairing_payload(&self, host_override: Option<String>) -> Result<Value, String> {
        let hosts = detect_local_ipv4s();
        let default_host = hosts
            .first()
            .map(|h| h.ip.clone())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let host = host_override
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .unwrap_or(default_host);
        let guard = self.inner.lock().await;
        let port = guard.active_port.unwrap_or(guard.configured_port);
        Ok(json!({
            "host": host,
            "port": port,
            "token": guard.token,
            "app": "hermes-remote",
            "v": 1
        }))
    }

    pub async fn set_enabled(
        &self,
        app: Option<&AppHandle>,
        enable: bool,
        bridge: BridgeManager,
        supervisor: SupervisorManager,
        workspace: WorkspaceManager,
    ) -> Result<RemoteStatusView, String> {
        if !enable {
            {
                let mut guard = self.inner.lock().await;
                if let Some(tx) = guard.stop_tx.take() {
                    let _ = tx.send(true);
                }
                guard.ws_kick_gen = guard.ws_kick_gen.wrapping_add(1);
                let next_gen = guard.ws_kick_gen;
                let _ = guard.ws_kick_tx.send((next_gen, 1000));
                guard.enabled = false;
                guard.active_port = None;
                guard.last_error = None;
                let cfg = RemoteConfigFile {
                    enabled: false,
                    port: guard.configured_port,
                    token: guard.token.clone(),
                };
                save_remote_config_atomic(&cfg)?;
            }
            let view = self.status_view().await;
            if let Some(a) = app {
                let _ = a.emit("remote://status", &view);
            }
            supervisor
                .push_audit(app, "remote.toggle", "Remote access disabled", "off")
                .await;
            return Ok(view);
        }

        // Check if already running cleanly
        {
            let guard = self.inner.lock().await;
            if guard.active_port.is_some() && guard.stop_tx.is_some() {
                return Ok(self.status_view().await);
            }
        }

        let (port, token) = {
            let guard = self.inner.lock().await;
            (guard.configured_port, guard.token.clone())
        };

        let bind_target = format!("0.0.0.0:{port}");
        let listener = match TcpListener::bind(&bind_target).await {
            Ok(l) => l,
            Err(e) => {
                let msg = format!("Failed to bind {bind_target}: {e}");
                let mut guard = self.inner.lock().await;
                guard.enabled = false;
                guard.active_port = None;
                guard.last_error = Some(msg.clone());
                return Err(msg);
            }
        };
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        let (stop_tx, mut stop_rx) = watch::channel(false);

        {
            let mut guard = self.inner.lock().await;
            guard.enabled = true;
            guard.configured_port = actual_port;
            guard.active_port = Some(actual_port);
            guard.last_error = None;
            guard.stop_tx = Some(stop_tx);
            let cfg = RemoteConfigFile {
                enabled: true,
                port: actual_port,
                token,
            };
            save_remote_config_atomic(&cfg)?;
        }

        let mgr = self.clone();
        let app_opt = app.cloned();
        let sup_spawn = supervisor.clone();
        let bridge_spawn = bridge.clone();
        let ws_spawn = workspace.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _)) => {
                                let mgr_c = mgr.clone();
                                let app_c = app_opt.clone();
                                let bridge_c = bridge_spawn.clone();
                                let sup_c = sup_spawn.clone();
                                let ws_c = ws_spawn.clone();
                                tokio::spawn(async move {
                                    let _ = mgr_c.handle_conn(stream, app_c, bridge_c, sup_c, ws_c).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        let view = self.status_view().await;
        if let Some(a) = app {
            let _ = a.emit("remote://status", &view);
        }
        supervisor
            .push_audit(
                app,
                "remote.toggle",
                &format!("Remote access enabled on port {actual_port}"),
                "on",
            )
            .await;
        Ok(view)
    }

    pub async fn rotate_token(
        &self,
        app: Option<&AppHandle>,
        supervisor: &SupervisorManager,
    ) -> Result<RemoteStatusView, String> {
        {
            let mut guard = self.inner.lock().await;
            guard.token = generate_hex_token_32();
            guard.ws_kick_gen = guard.ws_kick_gen.wrapping_add(1);
            let next_gen = guard.ws_kick_gen;
            let _ = guard.ws_kick_tx.send((next_gen, 4001));
            let cfg = RemoteConfigFile {
                enabled: guard.enabled && guard.active_port.is_some(),
                port: guard.configured_port,
                token: guard.token.clone(),
            };
            save_remote_config_atomic(&cfg)?;
        }
        let view = self.status_view().await;
        if let Some(a) = app {
            let _ = a.emit("remote://status", &view);
        }
        supervisor
            .push_audit(
                app,
                "remote.rotate_token",
                "Remote bearer token rotated; active mobile sessions dropped",
                "ok",
            )
            .await;
        Ok(view)
    }

    pub async fn set_port(
        &self,
        app: Option<&AppHandle>,
        new_port: u16,
        bridge: BridgeManager,
        supervisor: SupervisorManager,
        workspace: WorkspaceManager,
    ) -> Result<RemoteStatusView, String> {
        if new_port < 1024 {
            return Err("Remote port must be between 1024 and 65535".to_string());
        }
        let was_enabled = {
            let mut guard = self.inner.lock().await;
            let active = guard.active_port.is_some();
            if active {
                if let Some(tx) = guard.stop_tx.take() {
                    let _ = tx.send(true);
                }
                guard.ws_kick_gen = guard.ws_kick_gen.wrapping_add(1);
                let next_gen = guard.ws_kick_gen;
                let _ = guard.ws_kick_tx.send((next_gen, 1000));
                guard.active_port = None;
            }
            guard.configured_port = new_port;
            let cfg = RemoteConfigFile {
                enabled: active,
                port: new_port,
                token: guard.token.clone(),
            };
            save_remote_config_atomic(&cfg)?;
            active
        };
        if was_enabled {
            sleep(Duration::from_millis(50)).await;
            return self
                .set_enabled(app, true, bridge, supervisor, workspace)
                .await;
        }
        let view = self.status_view().await;
        if let Some(a) = app {
            let _ = a.emit("remote://status", &view);
        }
        Ok(view)
    }

    pub async fn shutdown(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(tx) = guard.stop_tx.take() {
            let _ = tx.send(true);
        }
        guard.ws_kick_gen = guard.ws_kick_gen.wrapping_add(1);
        let next_gen = guard.ws_kick_gen;
        let _ = guard.ws_kick_tx.send((next_gen, 1000));
        guard.active_port = None;
    }

    async fn current_token(&self) -> String {
        self.inner.lock().await.token.clone()
    }

    async fn handle_conn(
        &self,
        stream: TcpStream,
        app: Option<AppHandle>,
        bridge: BridgeManager,
        supervisor: SupervisorManager,
        workspace: WorkspaceManager,
    ) -> Result<(), String> {
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        if reader
            .read_line(&mut request_line)
            .await
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(());
        }
        let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
        if parts.len() < 2 {
            let mut inner = reader.into_inner();
            return send_json_http(&mut inner, 400, json!({ "error": "Bad request" }), None).await;
        }
        let method = parts[0].to_string();
        let full_path = parts[1].to_string();

        let mut content_len: usize = 0;
        let mut auth_header: Option<String> = None;
        let mut origin_header: Option<String> = None;
        let mut upgrade_header: Option<String> = None;
        let mut ws_key: Option<String> = None;
        loop {
            let mut hline = String::new();
            let n = reader
                .read_line(&mut hline)
                .await
                .map_err(|e| e.to_string())?;
            if n == 0 || hline.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = hline.split_once(':') {
                let kl = k.trim();
                let val = v.trim();
                if kl.eq_ignore_ascii_case("Content-Length") {
                    content_len = val.parse().unwrap_or(0);
                } else if kl.eq_ignore_ascii_case("Authorization") {
                    auth_header = Some(val.to_string());
                } else if kl.eq_ignore_ascii_case("Origin") {
                    origin_header = Some(val.to_string());
                } else if kl.eq_ignore_ascii_case("Upgrade") {
                    upgrade_header = Some(val.to_string());
                } else if kl.eq_ignore_ascii_case("Sec-WebSocket-Key") {
                    ws_key = Some(val.to_string());
                }
            }
        }

        let cors_origin = resolve_cors_origin(origin_header.as_deref());
        let (path_only, query) = full_path.split_once('?').unwrap_or((&full_path, ""));

        if method.eq_ignore_ascii_case("OPTIONS") {
            let mut inner = reader.into_inner();
            return send_preflight_http(&mut inner, cors_origin.as_deref()).await;
        }

        if method.eq_ignore_ascii_case("GET")
            && path_only == "/v1/ws"
            && upgrade_header
                .as_deref()
                .map(|u| u.eq_ignore_ascii_case("websocket"))
                .unwrap_or(false)
        {
            return self
                .handle_ws_upgrade(
                    reader,
                    ws_key,
                    cors_origin.as_deref(),
                    app,
                    bridge,
                    supervisor,
                    workspace,
                )
                .await;
        }

        let mut body_bytes = vec![0u8; content_len.min(1024 * 1024)];
        if !body_bytes.is_empty() {
            reader
                .read_exact(&mut body_bytes)
                .await
                .map_err(|e| e.to_string())?;
        }

        let mut inner_stream = reader.into_inner();
        let expected_token = self.current_token().await;
        let authed = auth_header
            .as_deref()
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(|t| constant_time_eq(t, &expected_token))
            .unwrap_or(false);
        if !authed {
            return send_json_http(
                &mut inner_stream,
                401,
                json!({ "error": "Unauthorized" }),
                cors_origin.as_deref(),
            )
            .await;
        }

        let body_json: Value = if body_bytes.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&body_bytes).unwrap_or_else(|_| json!({}))
        };

        // Special binary image route for 3D Studio Render Preview
        if method == "GET" && path_only == "/v1/remote/3d-preview" {
            return match fetch_3d_preview_bytes().await {
                Ok((mime, bytes)) => {
                    send_binary_http(&mut inner_stream, 200, &mime, &bytes, cors_origin.as_deref())
                        .await
                }
                Err((code, msg)) => {
                    send_json_http(
                        &mut inner_stream,
                        code,
                        json!({ "error": msg }),
                        cors_origin.as_deref(),
                    )
                    .await
                }
            };
        }

        let (code, mut payload) = self
            .route_http(
                &method,
                path_only,
                query,
                body_json,
                app.as_ref(),
                &bridge,
                &supervisor,
                &workspace,
            )
            .await;

        let secrets = load_active_secrets();
        scrub_secrets_in_json(&mut payload, &secrets);
        send_json_http(&mut inner_stream, code, payload, cors_origin.as_deref()).await
    }

    async fn route_http(
        &self,
        method: &str,
        path: &str,
        query: &str,
        body: Value,
        app: Option<&AppHandle>,
        bridge: &BridgeManager,
        supervisor: &SupervisorManager,
        workspace: &WorkspaceManager,
    ) -> (u16, Value) {
        if method == "GET" && path == "/v1/remote/snapshot" {
            let mut snap = supervisor.remote_snapshot_json(bridge, workspace).await;
            if let Some(obj) = snap.as_object_mut() {
                let guard = self.inner.lock().await;
                obj.insert(
                    "ws_clients".to_string(),
                    json!(guard.ws_clients.load(Ordering::SeqCst)),
                );
                obj.insert("remote_port".to_string(), json!(guard.active_port));
            }
            return (200, snap);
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
            let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("").trim();
            if model.is_empty() {
                return (400, json!({ "error": "model is required" }));
            }
            let free_only = read_free_models_only_setting();
            if let Err(reason) = validate_model_selection(model, free_only, None) {
                supervisor
                    .push_audit(app, "remote.models.select", model, "blocked_403")
                    .await;
                return (403, json!({ "error": reason }));
            }
            let sid = body.get("session_id").and_then(|v| v.as_str());
            let Some(a) = app else {
                return (500, json!({ "error": "App handle unavailable" }));
            };
            return match bridge.apply_model_selection(a, model, sid).await {
                Ok(v) => {
                    supervisor
                        .push_audit(app, "remote.models.select", model, "ok")
                        .await;
                    let _ = a.emit("supervisor://model_changed", json!({ "model": model }));
                    (200, v)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path == "/v1/sessions" {
            if let Some(resume_id) = body.get("resume_session_id").and_then(|v| v.as_str()) {
                return match bridge
                    .call_rpc_result("session.resume", json!({ "session_id": resume_id }), 15000)
                    .await
                {
                    Ok(res) => {
                        let rsid = res
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or(resume_id);
                        let stored = res.get("stored_session_id").and_then(|v| v.as_str());
                        let title = res.get("title").and_then(|v| v.as_str());
                        supervisor.register_session(rsid, stored, title).await;
                        supervisor
                            .push_audit(app, "remote.session.resume", rsid, "ok")
                            .await;
                        if let Some(a) = app {
                            let _ = a.emit(
                                "supervisor://focus_session",
                                json!({ "session_id": rsid, "stored_session_id": stored, "title": title }),
                            );
                        }
                        (200, res)
                    }
                    Err(e) => (500, json!({ "error": e })),
                };
            }

            let raw_title = body
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("[Mobile] Session");
            let mut params = json!({ "source": "desktop", "title": raw_title });
            if let Some(m) = body.get("model").and_then(|v| v.as_str()) {
                let free_only = read_free_models_only_setting();
                if let Err(reason) = validate_model_selection(m, free_only, None) {
                    supervisor
                        .push_audit(app, "remote.session.create", m, "blocked_403")
                        .await;
                    return (403, json!({ "error": reason }));
                }
                params["model"] = json!(m);
            }
            return match bridge.call_rpc_result("session.create", params, 15000).await {
                Ok(res) => {
                    let sid = res
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let stored = res.get("stored_session_id").and_then(|v| v.as_str());
                    supervisor
                        .register_session(sid, stored, Some(raw_title))
                        .await;
                    supervisor
                        .push_audit(app, "remote.session.create", raw_title, "ok")
                        .await;
                    if let Some(a) = app {
                        let _ = a.emit(
                            "supervisor://focus_session",
                            json!({ "session_id": sid, "stored_session_id": stored, "title": raw_title }),
                        );
                    }
                    (200, res)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "GET" && path.starts_with("/v1/sessions/") && path.ends_with("/history") {
            let sid = path
                .trim_start_matches("/v1/sessions/")
                .trim_end_matches("/history");
            if sid.is_empty() {
                return (400, json!({ "error": "session_id is required" }));
            }
            let hist = bridge
                .call_rpc_result("session.history", json!({ "session_id": sid }), 12000)
                .await;
            let res = match hist {
                Ok(v) => Ok(v),
                Err(_) => {
                    bridge
                        .call_rpc_result("session.resume", json!({ "session_id": sid }), 15000)
                        .await
                }
            };
            return match res {
                Ok(v) => (200, v),
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path == "/v1/tasks/submit" {
            let sid = body
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let prompt = body.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
            if sid.is_empty() || prompt.trim().is_empty() {
                return (400, json!({ "error": "session_id and prompt are required" }));
            }

            let submit_res = bridge
                .call_rpc_result(
                    "prompt.submit",
                    json!({ "session_id": sid, "text": prompt }),
                    15000,
                )
                .await;

            let (live_sid, final_res) = match submit_res {
                Ok(v) => (sid.clone(), Ok(v)),
                Err(ref e) if e.contains("session not found") || e.contains("4001") => {
                    match bridge
                        .call_rpc_result("session.resume", json!({ "session_id": sid }), 15000)
                        .await
                    {
                        Ok(resumed) => {
                            let rsid = resumed
                                .get("session_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&sid)
                                .to_string();
                            let stored = resumed.get("stored_session_id").and_then(|v| v.as_str());
                            let title = resumed.get("title").and_then(|v| v.as_str());
                            supervisor.register_session(&rsid, stored, title).await;
                            let r = bridge
                                .call_rpc_result(
                                    "prompt.submit",
                                    json!({ "session_id": rsid, "text": prompt }),
                                    15000,
                                )
                                .await;
                            (rsid, r)
                        }
                        Err(re) => (sid.clone(), Err(re)),
                    }
                }
                Err(e) => (sid.clone(), Err(e)),
            };

            supervisor.record_local_submit(&live_sid, prompt).await;
            supervisor.emit_remote_event(
                "turn.started",
                Some(&live_sid),
                json!({ "prompt": prompt, "source": "mobile_human" }),
            );
            supervisor
                .push_audit(app, "remote.tasks.submit", &live_sid, "streaming")
                .await;
            return match final_res {
                Ok(mut v) => {
                    if let Some(obj) = v.as_object_mut() {
                        obj.entry("session_id".to_string()).or_insert_with(|| json!(live_sid));
                    }
                    (200, v)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path.starts_with("/v1/tasks/") && path.ends_with("/interrupt") {
            let sid = path
                .trim_start_matches("/v1/tasks/")
                .trim_end_matches("/interrupt");
            if sid.is_empty() {
                return (400, json!({ "error": "session_id is required" }));
            }
            return match bridge
                .call_rpc_result("session.interrupt", json!({ "session_id": sid }), 10000)
                .await
            {
                Ok(v) => {
                    supervisor
                        .push_audit(app, "remote.tasks.interrupt", sid, "ok")
                        .await;
                    (200, v)
                }
                Err(e) => (500, json!({ "error": e })),
            };
        }

        if method == "POST" && path.starts_with("/v1/remote/approvals/") {
            let req_id = path.trim_start_matches("/v1/remote/approvals/");
            let choice = body.get("choice").and_then(|v| v.as_str()).unwrap_or("once");
            return match supervisor
                .resolve_approval_decision(
                    app,
                    bridge,
                    req_id,
                    choice,
                    "mobile_human",
                    workspace,
                    false,
                )
                .await
            {
                Ok(view) => (
                    200,
                    json!({ "resolved": req_id, "choice": choice, "supervisor": view }),
                ),
                Err((code, msg)) => (code, json!({ "error": msg })),
            };
        }

        if method == "POST" && path == "/v1/remote/takeover" {
            let Some(paused) = body.get("paused").and_then(|v| v.as_bool()) else {
                return (400, json!({ "error": "paused boolean is required" }));
            };
            let view = supervisor
                .set_paused_state(app, bridge, paused, "mobile_human")
                .await;
            return (200, json!({ "paused": paused, "supervisor": view }));
        }

        if method == "GET" && path == "/v1/remote/files" {
            let rel_path = parse_qs_str(query, "path").unwrap_or_default();
            let show_ignored = parse_qs_str(query, "show_ignored")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            return match list_directory_for_manager(workspace, &rel_path, show_ignored).await {
                Ok(items) => {
                    let root = workspace.get_root().await.to_string_lossy().to_string();
                    (200, json!({ "root": root, "path": rel_path, "entries": items }))
                }
                Err(e) => (400, json!({ "error": e })),
            };
        }

        if method == "GET" && path == "/v1/remote/file-preview" {
            let rel_path = parse_qs_str(query, "path").unwrap_or_default();
            if rel_path.trim().is_empty() {
                return (400, json!({ "error": "path query param is required" }));
            }
            return match read_file_preview_for_manager(workspace, &rel_path).await {
                Ok(preview) => (200, serde_json::to_value(preview).unwrap_or(json!({}))),
                Err(e) => (400, json!({ "error": e })),
            };
        }

        if method == "GET" && path == "/v1/remote/3d-status" {
            return (200, fetch_3d_status_json().await);
        }

        (404, json!({ "error": format!("Not found: {method} {path}") }))
    }

    async fn handle_ws_upgrade(
        &self,
        reader: BufReader<TcpStream>,
        ws_key: Option<String>,
        cors_origin: Option<&str>,
        app: Option<AppHandle>,
        bridge: BridgeManager,
        supervisor: SupervisorManager,
        workspace: WorkspaceManager,
    ) -> Result<(), String> {
        let Some(key) = ws_key.filter(|k| !k.trim().is_empty()) else {
            let mut inner = reader.into_inner();
            return send_json_http(
                &mut inner,
                400,
                json!({ "error": "Missing Sec-WebSocket-Key" }),
                cors_origin,
            )
            .await;
        };

        let accept = compute_ws_accept(&key);
        let origin_hdr = cors_origin.unwrap_or("https://localhost");
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\
             Access-Control-Allow-Origin: {origin_hdr}\r\n\
             Access-Control-Allow-Credentials: true\r\n\r\n"
        );
        let mut stream = reader.into_inner();
        stream
            .write_all(resp.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        stream.flush().await.map_err(|e| e.to_string())?;

        // First-message JSON auth gate within 5 seconds (ZERO tokens in URL!)
        let auth_result = timeout(Duration::from_secs(5), read_ws_frame(&mut stream)).await;
        let expected_token = self.current_token().await;
        let authed = match auth_result {
            Ok(Ok(Some(WsFrame::Text(txt)))) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    val.get("type").and_then(|v| v.as_str()) == Some("auth")
                        && val
                            .get("token")
                            .and_then(|v| v.as_str())
                            .map(|t| constant_time_eq(t, &expected_token))
                            .unwrap_or(false)
                } else {
                    false
                }
            }
            _ => false,
        };

        if !authed {
            let _ = write_ws_close(&mut stream, 4001, "Unauthorized").await;
            return Ok(());
        }

        // Register live WS client with RAII decrement guard
        let ws_counter = { self.inner.lock().await.ws_clients.clone() };
        ws_counter.fetch_add(1, Ordering::SeqCst);
        let _guard = WsCountGuard {
            counter: ws_counter,
            app: app.clone(),
            mgr: self.clone(),
        };
        if let Some(ref a) = app {
            let _ = a.emit("remote://status", self.status_view().await);
        }

        let _ = write_ws_text(
            &mut stream,
            &json!({ "type": "auth_ok", "protocol_version": 1 }).to_string(),
        )
        .await;
        let sup_view = supervisor.status_view().await;
        let _ = write_ws_text(
            &mut stream,
            &json!({ "type": "event", "event": "supervisor.state", "payload": sup_view }).to_string(),
        )
        .await;
        let snap = supervisor.remote_snapshot_json(&bridge, &workspace).await;
        let _ = write_ws_text(
            &mut stream,
            &json!({ "type": "event", "event": "snapshot", "payload": snap }).to_string(),
        )
        .await;

        let mut events_rx = supervisor.subscribe_events();
        let mut kick_rx = { self.inner.lock().await.ws_kick_tx.subscribe() };
        let init_kick_gen = kick_rx.borrow().0;
        let (mut rd, mut wr) = stream.into_split();

        let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::channel::<WsCtrlMsg>(16);
        let rd_task = tokio::spawn(async move {
            loop {
                match read_ws_frame(&mut rd).await {
                    Ok(Some(WsFrame::Ping(payload))) => {
                        if ctrl_tx.send(WsCtrlMsg::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Ok(Some(WsFrame::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            if v.get("type").and_then(|t| t.as_str()) == Some("ping") {
                                let _ = ctrl_tx.send(WsCtrlMsg::PongJson).await;
                            }
                        }
                    }
                    Ok(Some(WsFrame::Close)) | Ok(None) | Err(_) => break,
                    Ok(Some(_)) => {}
                }
            }
        });

        let mut delta_buf: Option<(Option<String>, String)> = None;
        let coalesce_sleep = sleep(Duration::from_secs(3600));
        tokio::pin!(coalesce_sleep);

        loop {
            tokio::select! {
                _ = kick_rx.changed() => {
                    let (gen, close_code) = *kick_rx.borrow();
                    if gen != init_kick_gen {
                        let _ = write_ws_close(&mut wr, close_code, "Remote session terminated").await;
                        break;
                    }
                }
                ctrl = ctrl_rx.recv() => {
                    match ctrl {
                        Some(WsCtrlMsg::Pong(payload)) => {
                            if write_ws_frame(&mut wr, 0xA, &payload).await.is_err() {
                                break;
                            }
                        }
                        Some(WsCtrlMsg::PongJson) => {
                            if write_ws_text(&mut wr, "{\"type\":\"pong\"}").await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                _ = &mut coalesce_sleep, if delta_buf.is_some() => {
                    if let Some((sid, text)) = delta_buf.take() {
                        let mut frame_val = json!({
                            "type": "event",
                            "event": "message.delta",
                            "session_id": sid,
                            "payload": { "text": text }
                        });
                        let secrets = load_active_secrets();
                        scrub_secrets_in_json(&mut frame_val, &secrets);
                        if write_ws_text(&mut wr, &frame_val.to_string()).await.is_err() {
                            break;
                        }
                    }
                    coalesce_sleep.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(3600));
                }
                ev = events_rx.recv() => {
                    match ev {
                        Ok(mut val) => {
                            let ev_name = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
                            if ev_name == "message.delta" {
                                let sid = val.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string());
                                let chunk = val.pointer("/payload/text").and_then(|v| v.as_str()).unwrap_or("");
                                if let Some((ref cur_sid, ref mut buf)) = delta_buf {
                                    if *cur_sid == sid {
                                        buf.push_str(chunk);
                                        continue;
                                    } else {
                                        let (old_sid, old_text) = delta_buf.take().unwrap();
                                        let mut flush_val = json!({
                                            "type": "event",
                                            "event": "message.delta",
                                            "session_id": old_sid,
                                            "payload": { "text": old_text }
                                        });
                                        let secrets = load_active_secrets();
                                        scrub_secrets_in_json(&mut flush_val, &secrets);
                                        if write_ws_text(&mut wr, &flush_val.to_string()).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                delta_buf = Some((sid, chunk.to_string()));
                                coalesce_sleep.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(DELTA_COALESCE_MS));
                                continue;
                            }

                            // Flush pending delta first to preserve causal ordering before structural events
                            if let Some((sid, text)) = delta_buf.take() {
                                let mut flush_val = json!({
                                    "type": "event",
                                    "event": "message.delta",
                                    "session_id": sid,
                                    "payload": { "text": text }
                                });
                                let secrets = load_active_secrets();
                                scrub_secrets_in_json(&mut flush_val, &secrets);
                                if write_ws_text(&mut wr, &flush_val.to_string()).await.is_err() {
                                    break;
                                }
                                coalesce_sleep.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(3600));
                            }

                            let secrets = load_active_secrets();
                            scrub_secrets_in_json(&mut val, &secrets);
                            if write_ws_text(&mut wr, &val.to_string()).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
        rd_task.abort();
        Ok(())
    }
}

struct WsCountGuard {
    counter: Arc<AtomicUsize>,
    app: Option<AppHandle>,
    mgr: RemoteManager,
}

impl Drop for WsCountGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
        if let Some(a) = self.app.clone() {
            let mgr = self.mgr.clone();
            tauri::async_runtime::spawn(async move {
                let _ = a.emit("remote://status", mgr.status_view().await);
            });
        }
    }
}

enum WsCtrlMsg {
    Pong(Vec<u8>),
    PongJson,
}

enum WsFrame {
    Text(String),
    Ping(Vec<u8>),
    Pong,
    Close,
}

fn resolve_cors_origin(origin: Option<&str>) -> Option<String> {
    let Some(orig) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some("https://localhost".to_string());
    };
    let lower = orig.to_ascii_lowercase();
    if lower == "https://localhost"
        || lower == "capacitor://localhost"
        || lower.starts_with("http://localhost:")
        || lower == "http://localhost"
        || lower.starts_with("http://127.0.0.1:")
        || lower == "http://127.0.0.1"
        || lower.starts_with("https://127.0.0.1:")
        || lower == "https://127.0.0.1"
        || lower.starts_with("http://192.168.")
        || lower.starts_with("http://10.")
        || lower.starts_with("http://100.")
    {
        return Some(orig.to_string());
    }
    None
}

async fn send_preflight_http(stream: &mut TcpStream, cors_origin: Option<&str>) -> Result<(), String> {
    let origin = cors_origin.unwrap_or("https://localhost");
    let hdr = format!(
        "HTTP/1.1 204 No Content\r\n\
         Access-Control-Allow-Origin: {origin}\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
         Access-Control-Max-Age: 600\r\n\
         Content-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    stream
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn send_json_http(
    stream: &mut TcpStream,
    code: u16,
    body: Value,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let status_text = http_status_text(code);
    let json_bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let origin = cors_origin.unwrap_or("https://localhost");
    let hdr = format!(
        "HTTP/1.1 {code} {status_text}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: {origin}\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        json_bytes.len()
    );
    stream
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&json_bytes)
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn send_binary_http(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    bytes: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let status_text = http_status_text(code);
    let origin = cors_origin.unwrap_or("https://localhost");
    let hdr = format!(
        "HTTP/1.1 {code} {status_text}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: {origin}\r\n\
         Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        bytes.len()
    );
    stream
        .write_all(hdr.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(bytes).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

fn http_status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        423 => "Locked",
        _ => "Internal Server Error",
    }
}

fn parse_qs_str(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------- Read-Only 3D Studio Monitor Proxy ----------

fn read_3d_bridge_descriptor() -> Option<(u16, String)> {
    let path = Path::new(STUDIO_3D_ROOT).join(STUDIO_3D_BRIDGE_REL);
    let raw = std::fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let port = val.get("port").and_then(|v| v.as_u64())? as u16;
    let token = val.get("token").and_then(|v| v.as_str())?.to_string();
    if port == 0 || token.is_empty() {
        return None;
    }
    Some((port, token))
}

async fn loopback_get_json(port: u16, path: &str, token: &str) -> Result<Value, String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = timeout(Duration::from_millis(1200), TcpStream::connect(&addr))
        .await
        .map_err(|_| "3D Studio connect timeout".to_string())?
        .map_err(|e| e.to_string())?;

    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;

    let mut raw = Vec::with_capacity(16384);
    timeout(Duration::from_millis(2000), stream.read_to_end(&mut raw))
        .await
        .map_err(|_| "3D Studio read timeout".to_string())?
        .map_err(|e| e.to_string())?;

    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response from 3D Studio".to_string())?;
    let body = &raw[split_pos + 4..];
    serde_json::from_slice(body).map_err(|e| e.to_string())
}

fn sanitize_3d_render_rel(raw_path: &str) -> String {
    let norm = raw_path.replace('/', "\\");
    let root_lower = STUDIO_3D_ROOT.to_ascii_lowercase();
    let lower = norm.to_ascii_lowercase();
    if lower.starts_with(&root_lower) {
        norm[STUDIO_3D_ROOT.len()..]
            .trim_start_matches('\\')
            .replace('\\', "/")
    } else {
        Path::new(&norm)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }
}

async fn fetch_3d_status_json() -> Value {
    let Some((port, token)) = read_3d_bridge_descriptor() else {
        return json!({
            "running": false,
            "offline": true,
            "studio_root": STUDIO_3D_ROOT,
        });
    };

    match loopback_get_json(port, "/v1/studio/state", &token).await {
        Ok(state) => {
            let last_render = state
                .get("last_render_path")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let rel_render = if last_render.is_empty() {
                None
            } else {
                Some(sanitize_3d_render_rel(last_render))
            };
            let has_preview = !last_render.is_empty() && Path::new(last_render).is_file();
            let events: Vec<Value> = state
                .get("recent_events")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().rev().take(12).cloned().collect())
                .unwrap_or_default();
            json!({
                "running": true,
                "offline": false,
                "studio_root": STUDIO_3D_ROOT,
                "state_revision": state.get("state_revision").cloned().unwrap_or(json!(0)),
                "last_render_kind": state.get("last_render_kind").cloned().unwrap_or(Value::Null),
                "last_render_rel_path": rel_render,
                "has_render_preview": has_preview,
                "active_scene": state
                    .get("active_scene")
                    .or_else(|| state.get("scene_name"))
                    .cloned()
                    .unwrap_or(Value::Null),
                "recent_events": events,
            })
        }
        Err(_) => json!({
            "running": false,
            "offline": true,
            "studio_root": STUDIO_3D_ROOT,
        }),
    }
}

async fn fetch_3d_preview_bytes() -> Result<(String, Vec<u8>), (u16, String)> {
    let Some((port, token)) = read_3d_bridge_descriptor() else {
        return Err((404, "Hermes 3D Studio is offline".to_string()));
    };
    let state = loopback_get_json(port, "/v1/studio/state", &token)
        .await
        .map_err(|_| (404, "Hermes 3D Studio is unreachable".to_string()))?;
    let raw_path = state
        .get("last_render_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (404, "No 3D render preview generated yet".to_string()))?;

    let root_canon = Path::new(STUDIO_3D_ROOT)
        .canonicalize()
        .map_err(|e| (500, e.to_string()))?;
    let target_canon = Path::new(raw_path)
        .canonicalize()
        .map_err(|_| (404, "3D render preview file not found".to_string()))?;
    if !target_canon.starts_with(&root_canon) || !target_canon.is_file() {
        return Err((403, "3D preview path escapes G:\\hermes-3d-studio".to_string()));
    }

    let meta = std::fs::metadata(&target_canon).map_err(|e| (500, e.to_string()))?;
    if meta.len() > MAX_3D_PREVIEW_BYTES {
        return Err((413, "3D render preview exceeds 8 MB cap".to_string()));
    }
    let ext = target_canon
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    let bytes = std::fs::read(&target_canon).map_err(|e| (500, e.to_string()))?;
    Ok((mime.to_string(), bytes))
}

// ---------- Built-in RFC 6455 SHA-1 + Base64 + WebSocket Framing ----------

fn sha1_digest(input: &[u8]) -> [u8; 20] {
    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn compute_ws_accept(sec_websocket_key: &str) -> String {
    let combined = format!("{}{WS_GUID}", sec_websocket_key.trim());
    let digest = sha1_digest(combined.as_bytes());
    base64_encode(&digest)
}

async fn read_ws_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Option<WsFrame>, String> {
    let mut head = [0u8; 2];
    match reader.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let mut len = (head[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| e.to_string())?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| e.to_string())?;
        len = u64::from_be_bytes(ext);
    }
    if len > 2 * 1024 * 1024 {
        return Err("WebSocket frame exceeds 2 MB cap".to_string());
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        reader.read_exact(&mut m).await.map_err(|e| e.to_string())?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len as usize];
    if !payload.is_empty() {
        reader
            .read_exact(&mut payload)
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    match opcode {
        0x1 | 0x0 => Ok(Some(WsFrame::Text(
            String::from_utf8_lossy(&payload).into_owned(),
        ))),
        0x8 => Ok(Some(WsFrame::Close)),
        0x9 => Ok(Some(WsFrame::Ping(payload))),
        0xA => Ok(Some(WsFrame::Pong)),
        _ => Ok(Some(WsFrame::Pong)),
    }
}

async fn write_ws_frame<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
) -> Result<(), String> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len < 126 {
        header.push(len as u8);
    } else if len <= 65535 {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    writer
        .write_all(&header)
        .await
        .map_err(|e| e.to_string())?;
    if !payload.is_empty() {
        writer
            .write_all(payload)
            .await
            .map_err(|e| e.to_string())?;
    }
    writer.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn write_ws_text<W: AsyncWriteExt + Unpin>(writer: &mut W, txt: &str) -> Result<(), String> {
    write_ws_frame(writer, 0x1, txt.as_bytes()).await
}

async fn write_ws_close<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    code: u16,
    reason: &str,
) -> Result<(), String> {
    let mut buf = Vec::with_capacity(2 + reason.len());
    buf.extend_from_slice(&code.to_be_bytes());
    buf.extend_from_slice(reason.as_bytes());
    write_ws_frame(writer, 0x8, &buf).await
}

// ---------- Tauri IPC Commands ----------

#[tauri::command]
pub async fn get_remote_status(
    state: tauri::State<'_, RemoteManager>,
) -> Result<RemoteStatusView, String> {
    Ok(state.status_view().await)
}

#[tauri::command]
pub async fn get_remote_pairing_payload(
    state: tauri::State<'_, RemoteManager>,
    host: Option<String>,
) -> Result<Value, String> {
    state.get_pairing_payload(host).await
}

#[tauri::command]
pub async fn set_remote_enabled(
    app: AppHandle,
    state: tauri::State<'_, RemoteManager>,
    bridge: tauri::State<'_, BridgeManager>,
    supervisor: tauri::State<'_, SupervisorManager>,
    workspace: tauri::State<'_, WorkspaceManager>,
    enabled: bool,
) -> Result<RemoteStatusView, String> {
    state
        .set_enabled(
            Some(&app),
            enabled,
            bridge.inner().clone(),
            supervisor.inner().clone(),
            workspace.inner().clone(),
        )
        .await
}

#[tauri::command]
pub async fn rotate_remote_token(
    app: AppHandle,
    state: tauri::State<'_, RemoteManager>,
    supervisor: tauri::State<'_, SupervisorManager>,
) -> Result<RemoteStatusView, String> {
    state.rotate_token(Some(&app), &supervisor).await
}

#[tauri::command]
pub async fn set_remote_port(
    app: AppHandle,
    state: tauri::State<'_, RemoteManager>,
    bridge: tauri::State<'_, BridgeManager>,
    supervisor: tauri::State<'_, SupervisorManager>,
    workspace: tauri::State<'_, WorkspaceManager>,
    port: u16,
) -> Result<RemoteStatusView, String> {
    state
        .set_port(
            Some(&app),
            port,
            bridge.inner().clone(),
            supervisor.inner().clone(),
            workspace.inner().clone(),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ws_accept_rfc6455_vector() {
        // Official RFC 6455 Section 1.3 vector
        let accept = compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ==");
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn test_cors_and_token_masking() {
        assert_eq!(
            resolve_cors_origin(Some("https://localhost")),
            Some("https://localhost".to_string())
        );
        assert_eq!(
            resolve_cors_origin(Some("capacitor://localhost")),
            Some("capacitor://localhost".to_string())
        );
        assert_eq!(resolve_cors_origin(Some("https://evil.example.com")), None);

        let (masked, last4) = mask_token("0123456789abcdef");
        assert_eq!(last4, "cdef");
        assert_eq!(masked, "••••cdef");
    }

    #[tokio::test]
    async fn test_remote_manager_defaults_and_token_rotation() {
        let rm = RemoteManager::new();
        let tok1 = rm.current_token().await;
        assert_eq!(tok1.len(), 64);

        let sup = SupervisorManager::new();
        let rotated = rm.rotate_token(None, &sup).await.unwrap();
        let tok2 = rm.current_token().await;
        assert_eq!(tok2.len(), 64);
        assert_ne!(tok1, tok2);
        assert!(!rotated.enabled);
    }

    #[tokio::test]
    async fn test_ws_auth_4001_reject_and_first_msg_success() {
        let rm = RemoteManager::new();
        let expected = rm.current_token().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_tok = expected.clone();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let key = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("sec-websocket-key:"))
                    .and_then(|l| l.split_once(':'))
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap();
                let accept = compute_ws_accept(&key);
                let resp = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
                if let Ok(Some(WsFrame::Text(txt))) = read_ws_frame(&mut stream).await {
                    let ok = serde_json::from_str::<Value>(&txt)
                        .ok()
                        .and_then(|v| {
                            if v.get("type").and_then(|x| x.as_str()) == Some("auth") {
                                v.get("token").and_then(|x| x.as_str()).map(|t| constant_time_eq(t, &srv_tok))
                            } else {
                                Some(false)
                            }
                        })
                        .unwrap_or(false);
                    if ok {
                        write_ws_text(&mut stream, "{\"type\":\"auth_ok\"}").await.unwrap();
                    } else {
                        write_ws_close(&mut stream, 4001, "Unauthorized").await.unwrap();
                    }
                }
            }
        });

        // Case 1: wrong token -> server sends close code 4001
        let mut c1 = TcpStream::connect(addr).await.unwrap();
        let req1 = "GET /v1/ws?token=leaktest HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        c1.write_all(req1.as_bytes()).await.unwrap();
        let mut hbuf = [0u8; 512];
        let _ = c1.read(&mut hbuf).await.unwrap();
        write_ws_text(&mut c1, "{\"type\":\"auth\",\"token\":\"wrong\"}").await.unwrap();
        let mut close_raw = [0u8; 64];
        let cn = c1.read(&mut close_raw).await.unwrap();
        assert!(cn >= 4);
        assert_eq!(close_raw[0], 0x88); // Close opcode
        let code = u16::from_be_bytes([close_raw[2], close_raw[3]]);
        assert_eq!(code, 4001);

        // Case 2: valid first-message JSON auth -> auth_ok
        let mut c2 = TcpStream::connect(addr).await.unwrap();
        c2.write_all(req1.as_bytes()).await.unwrap();
        let _ = c2.read(&mut hbuf).await.unwrap();
        write_ws_text(
            &mut c2,
            &json!({ "type": "auth", "token": expected }).to_string(),
        )
        .await
        .unwrap();
        let ok_frame = read_ws_frame(&mut c2).await.unwrap();
        match ok_frame {
            Some(WsFrame::Text(t)) => assert!(t.contains("auth_ok")),
            _ => panic!("expected auth_ok frame"),
        }
        let _ = srv.await;
    }
}
