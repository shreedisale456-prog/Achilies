mod bridge_client;
mod control_center;
mod hermes_locator;
mod job_supervisor;
mod pty_terminal;
mod remote_bridge;
mod supervisor_bridge;
mod workspace_fs;

use bridge_client::{
    close_session, create_session, delete_session, export_session, get_bridge_status,
    get_process_tree_stats, get_provider_and_models, get_setup_status, interrupt_session,
    list_sessions, read_tool_log_chunk, rename_session, respond_server_request, restart_bridge,
    resume_session, rpc_ping_status, set_active_model, submit_prompt, test_interrupt_signal,
    BridgeManager,
};
#[cfg(debug_assertions)]
use bridge_client::probe_phase3_tool_and_approval;
use control_center::{
    get_config_summary, get_delegation_limits, get_gateway_and_cron_status, get_raw_config_yaml,
    list_env_entries, list_mcp_servers, list_skills_and_plugins, manage_cron_job,
    read_memory_files, read_skill_doc, remove_mcp_server, save_memory_file, save_raw_config_yaml,
    set_delegation_limits, set_env_entry, toggle_skill, unset_env_entry, update_config_patch,
    upsert_mcp_server, validate_config_cli,
};
use hermes_locator::resolve_runtime_dir;
use pty_terminal::{get_pty_status, pty_kill, pty_resize, pty_spawn, pty_write, PtyManager};
use remote_bridge::{
    get_remote_pairing_payload, get_remote_status, rotate_remote_token, set_remote_enabled,
    set_remote_port, RemoteManager,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use supervisor_bridge::{
    control_session_worker, get_active_turn_snapshot, get_ag_mcp_config_snippet,
    get_supervisor_state, set_supervisor_paused, set_supervisor_policy, SupervisorManager,
};
#[cfg(debug_assertions)]
use supervisor_bridge::probe_phase6_denylist_approval;
use tauri::{Manager, PhysicalPosition, PhysicalSize, RunEvent, WebviewUrl, WebviewWindowBuilder};
use workspace_fs::{
    get_free_models_only, get_workspace_root, list_directory, pick_workspace_folder,
    read_file_preview, reveal_in_explorer, set_free_models_only, set_workspace_root,
    WorkspaceManager,
};

fn window_state_path() -> PathBuf {
    resolve_runtime_dir().join("window-state.json")
}

fn webview2_data_dir() -> PathBuf {
    resolve_runtime_dir().join("webview2")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WindowState {
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    maximized: bool,
}

fn load_window_state() -> Option<WindowState> {
    let content = std::fs::read_to_string(window_state_path()).ok()?;
    serde_json::from_str(&content).ok()
}

fn save_window_state(win: &tauri::WebviewWindow) {
    let Ok(maximized) = win.is_maximized() else {
        return;
    };
    let Ok(size) = win.outer_size() else {
        return;
    };
    let Ok(pos) = win.outer_position() else {
        return;
    };
    let state = WindowState {
        width: size.width.max(800),
        height: size.height.max(560),
        x: pos.x,
        y: pos.y,
        maximized,
    };
    let ws_path = window_state_path();
    if let Some(parent) = ws_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&state) {
        let _ = std::fs::write(ws_path, json);
    }
}

pub fn run() {
    let supervisor = SupervisorManager::new();
    let bridge = BridgeManager::new(supervisor.clone());
    let workspace = WorkspaceManager::new();
    let pty = PtyManager::new();
    let remote = RemoteManager::new();
    let bridge_for_setup = bridge.clone();
    let bridge_for_exit = bridge.clone();
    let pty_for_exit = pty.clone();
    let sup_for_setup = supervisor.clone();
    let ws_for_setup = workspace.clone();
    let remote_for_setup = remote.clone();
    let remote_for_exit = remote.clone();

    let builder = tauri::Builder::default()
        .manage(supervisor)
        .manage(bridge)
        .manage(workspace)
        .manage(pty)
        .manage(remote);

    #[cfg(debug_assertions)]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_bridge_status,
        restart_bridge,
        rpc_ping_status,
        test_interrupt_signal,
        get_setup_status,
        list_sessions,
        create_session,
        resume_session,
        close_session,
        rename_session,
        delete_session,
        export_session,
        submit_prompt,
        interrupt_session,
        respond_server_request,
        get_provider_and_models,
        set_active_model,
        get_process_tree_stats,
        read_tool_log_chunk,
        probe_phase3_tool_and_approval,
        get_workspace_root,
        set_workspace_root,
        get_free_models_only,
        set_free_models_only,
        pick_workspace_folder,
        list_directory,
        read_file_preview,
        reveal_in_explorer,
        get_config_summary,
        get_delegation_limits,
        get_raw_config_yaml,
        validate_config_cli,
        save_raw_config_yaml,
        update_config_patch,
        set_delegation_limits,
        list_env_entries,
        set_env_entry,
        unset_env_entry,
        list_mcp_servers,
        upsert_mcp_server,
        remove_mcp_server,
        list_skills_and_plugins,
        read_skill_doc,
        toggle_skill,
        read_memory_files,
        save_memory_file,
        get_gateway_and_cron_status,
        manage_cron_job,
        pty_spawn,
        pty_write,
        pty_resize,
        pty_kill,
        get_pty_status,
        get_active_turn_snapshot,
        get_supervisor_state,
        set_supervisor_paused,
        set_supervisor_policy,
        control_session_worker,
        get_ag_mcp_config_snippet,
        get_remote_status,
        get_remote_pairing_payload,
        set_remote_enabled,
        rotate_remote_token,
        set_remote_port,
        probe_phase6_denylist_approval
    ]);

    #[cfg(not(debug_assertions))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_bridge_status,
        restart_bridge,
        rpc_ping_status,
        test_interrupt_signal,
        get_setup_status,
        list_sessions,
        create_session,
        resume_session,
        close_session,
        rename_session,
        delete_session,
        export_session,
        submit_prompt,
        interrupt_session,
        respond_server_request,
        get_provider_and_models,
        set_active_model,
        get_process_tree_stats,
        read_tool_log_chunk,
        get_workspace_root,
        set_workspace_root,
        get_free_models_only,
        set_free_models_only,
        pick_workspace_folder,
        list_directory,
        read_file_preview,
        reveal_in_explorer,
        get_config_summary,
        get_delegation_limits,
        get_raw_config_yaml,
        validate_config_cli,
        save_raw_config_yaml,
        update_config_patch,
        set_delegation_limits,
        list_env_entries,
        set_env_entry,
        unset_env_entry,
        list_mcp_servers,
        upsert_mcp_server,
        remove_mcp_server,
        list_skills_and_plugins,
        read_skill_doc,
        toggle_skill,
        read_memory_files,
        save_memory_file,
        get_gateway_and_cron_status,
        manage_cron_job,
        pty_spawn,
        pty_write,
        pty_resize,
        pty_kill,
        get_pty_status,
        get_active_turn_snapshot,
        get_supervisor_state,
        set_supervisor_paused,
        set_supervisor_policy,
        control_session_worker,
        get_ag_mcp_config_snippet,
        get_remote_status,
        get_remote_pairing_payload,
        set_remote_enabled,
        rotate_remote_token,
        set_remote_port
    ]);

    let app = builder
        .setup(move |app| {
            let wv_dir = webview2_data_dir();
            let _ = std::fs::create_dir_all(&wv_dir);

            let base_wv_args = "--disable-extensions --disable-background-networking --disable-sync --disable-component-update --disable-domain-reliability --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter";
            let extra_wv_args = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!("{base_wv_args} {s}"))
                .unwrap_or_else(|| base_wv_args.to_string());

            let mut builder = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::App("index.html".into()),
            )
            .title("Hermes Desktop")
            .transparent(false)
            .decorations(true)
            .inner_size(1280.0, 820.0)
            .min_inner_size(900.0, 600.0)
            .additional_browser_args(&extra_wv_args)
            .data_directory(wv_dir);

            if let Some(ws) = load_window_state() {
                builder = builder.inner_size(ws.width as f64, ws.height as f64);
            }

            let win = builder.build()?;
            if let Some(ws) = load_window_state() {
                if let Ok(monitors) = win.available_monitors() {
                    let visible = monitors.iter().any(|m| {
                        let mp = m.position();
                        let ms = m.size();
                        ws.x >= mp.x - 100
                            && ws.y >= mp.y - 50
                            && ws.x < mp.x + ms.width as i32
                            && ws.y < mp.y + ms.height as i32
                    });
                    if visible {
                        let _ = win.set_position(PhysicalPosition::new(ws.x, ws.y));
                        let _ = win.set_size(PhysicalSize::new(ws.width, ws.height));
                    }
                }
                if ws.maximized {
                    let _ = win.maximize();
                }
            }

            let handle = app.handle().clone();
            let bm = bridge_for_setup.clone();
            let sup = sup_for_setup.clone();
            let ws = ws_for_setup.clone();
            let rem = remote_for_setup.clone();
            tauri::async_runtime::spawn(async move {
                let _ = bm.start(handle.clone()).await;
                sup.clone().start_server(handle.clone(), bm.clone(), ws.clone()).await;
                rem.start_if_enabled(handle, bm, sup, ws).await;
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Hermes Desktop");

    let remote_for_exit2 = remote_for_exit.clone();
    let pty_for_exit2 = pty_for_exit.clone();
    let bridge_for_exit2 = bridge_for_exit.clone();
    app.run(move |app_handle, event| match event {
        RunEvent::ExitRequested { .. } => {
            if let Some(win) = app_handle.get_webview_window("main") {
                save_window_state(&win);
            }
            SupervisorManager::cleanup_bridge_file();
            tauri::async_runtime::block_on(remote_for_exit.shutdown());
            pty_for_exit.shutdown_all();
            tauri::async_runtime::block_on(bridge_for_exit.shutdown());
        }
        RunEvent::Exit => {
            SupervisorManager::cleanup_bridge_file();
            tauri::async_runtime::block_on(remote_for_exit2.shutdown());
            pty_for_exit2.shutdown_all();
            tauri::async_runtime::block_on(bridge_for_exit2.shutdown());
        }
        _ => {}
    });
}
