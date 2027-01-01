use crate::hermes_locator::resolve_hermes;
use crate::job_supervisor::JobSupervisor;
use portable_pty::{native_pty_system, Child as PtyChild, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn PtyChild + Send + Sync>,
    job: Option<JobSupervisor>,
    pid: u32,
    mode: String,
}

#[derive(Clone)]
pub struct PtyManager {
    sessions: Arc<StdMutex<HashMap<String, PtySession>>>,
    next_id: Arc<AtomicU64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PtySpawnResult {
    pub pty_id: String,
    pub pid: u32,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PtyStatusInfo {
    pub active_count: usize,
    pub sessions: Vec<PtySpawnResult>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(StdMutex::new(HashMap::new())),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn spawn(
        &self,
        app: AppHandle,
        mode: String,
        cols: u16,
        rows: u16,
        cwd: String,
    ) -> Result<PtySpawnResult, String> {
        let loc = resolve_hermes(None);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(8),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open Win10 ConPTY: {e}"))?;

        let mut cmd = if mode == "hermes_shell" {
            let mut c = CommandBuilder::new("powershell.exe");
            c.arg("-NoLogo");
            c
        } else {
            let hermes_exe = loc
                .hermes_exe
                .clone()
                .ok_or_else(|| "hermes.exe not found".to_string())?;
            CommandBuilder::new(hermes_exe)
        };

        let work_dir = if std::path::Path::new(&cwd).is_dir() {
            cwd
        } else {
            loc.hermes_home.to_string_lossy().to_string()
        };
        cmd.cwd(&work_dir);
        cmd.env("HERMES_HOME", loc.hermes_home.to_string_lossy().as_ref());
        cmd.env("PYTHONUTF8", "1");
        cmd.env("TERM", "xterm-256color");

        // Pre-inject %LOCALAPPDATA%\hermes\bin onto PATH for Hermes Shell mode
        let bin_dir = loc.hermes_home.join("bin");
        let existing_path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{};{existing_path}", bin_dir.to_string_lossy()));

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to spawn ConPTY child: {e}"))?;
        drop(pair.slave);

        let pid = child.process_id().unwrap_or(0);
        let job = if pid > 0 {
            JobSupervisor::assign_pid_to_new_job(pid).ok()
        } else {
            None
        };

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("Failed to clone ConPTY reader: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("Failed to take ConPTY writer: {e}"))?;

        let pty_id = format!("pty-{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let info = PtySpawnResult {
            pty_id: pty_id.clone(),
            pid,
            mode: mode.clone(),
        };

        {
            let mut guard = self.sessions.lock().map_err(|e| e.to_string())?;
            guard.insert(
                pty_id.clone(),
                PtySession {
                    master: pair.master,
                    writer,
                    child,
                    job,
                    pid,
                    mode,
                },
            );
        }

        // Coalesce ConPTY output over ~20ms windows before emitting to UI
        let sessions_ref = self.sessions.clone();
        let id_clone = pty_id.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::with_capacity(8192);
            let mut last_flush = Instant::now();

            loop {
                match reader.read(&mut buf) {
                    Ok(0) => {
                        if !pending.is_empty() {
                            let text = String::from_utf8_lossy(&pending).into_owned();
                            let _ = app.emit("pty://output", json!({ "pty_id": id_clone, "data": text }));
                            pending.clear();
                        }
                        break;
                    }
                    Ok(n) => {
                        pending.extend_from_slice(&buf[..n]);
                        if pending.len() >= 8192 || last_flush.elapsed() >= Duration::from_millis(20) {
                            let text = String::from_utf8_lossy(&pending).into_owned();
                            let _ = app.emit("pty://output", json!({ "pty_id": id_clone, "data": text }));
                            pending.clear();
                            last_flush = Instant::now();
                        } else {
                            // Brief coalescing wait if pipe has immediate follow-up burst
                            std::thread::sleep(Duration::from_millis(12));
                            if !pending.is_empty() {
                                let text = String::from_utf8_lossy(&pending).into_owned();
                                let _ = app.emit("pty://output", json!({ "pty_id": id_clone, "data": text }));
                                pending.clear();
                                last_flush = Instant::now();
                            }
                        }
                    }
                    Err(_) => {
                        if !pending.is_empty() {
                            let text = String::from_utf8_lossy(&pending).into_owned();
                            let _ = app.emit("pty://output", json!({ "pty_id": id_clone, "data": text }));
                        }
                        break;
                    }
                }
            }

            if let Ok(mut guard) = sessions_ref.lock() {
                guard.remove(&id_clone);
            }
            let _ = app.emit("pty://exit", json!({ "pty_id": id_clone }));
        });

        Ok(info)
    }

    pub fn write(&self, pty_id: &str, data: &str) -> Result<(), String> {
        let mut guard = self.sessions.lock().map_err(|e| e.to_string())?;
        let sess = guard
            .get_mut(pty_id)
            .ok_or_else(|| "PTY session not found".to_string())?;
        sess.writer
            .write_all(data.as_bytes())
            .map_err(|e| format!("PTY write failed: {e}"))?;
        sess.writer
            .flush()
            .map_err(|e| format!("PTY flush failed: {e}"))?;
        Ok(())
    }

    pub fn resize(&self, pty_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let guard = self.sessions.lock().map_err(|e| e.to_string())?;
        let sess = guard
            .get(pty_id)
            .ok_or_else(|| "PTY session not found".to_string())?;
        sess.master
            .resize(PtySize {
                rows: rows.max(8),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("PTY resize failed: {e}"))?;
        Ok(())
    }

    pub fn kill(&self, pty_id: &str) -> Result<(), String> {
        let sess_opt = {
            let mut guard = self.sessions.lock().map_err(|e| e.to_string())?;
            guard.remove(pty_id)
        };
        if let Some(mut sess) = sess_opt {
            let _ = sess.writer.write_all(&[0x03]);
            let _ = sess.writer.flush();
            let _ = sess.child.kill();
            drop(sess.writer);
            drop(sess.master);
            if let Some(job) = sess.job.take() {
                job.close_job();
            }
        }
        Ok(())
    }

    pub fn shutdown_all(&self) {
        let drained: Vec<PtySession> = {
            let Ok(mut guard) = self.sessions.lock() else {
                return;
            };
            guard.drain().map(|(_, v)| v).collect()
        };
        for mut sess in drained {
            let _ = sess.writer.write_all(&[0x03]);
            let _ = sess.child.kill();
            drop(sess.writer);
            drop(sess.master);
            if let Some(job) = sess.job.take() {
                job.close_job();
            }
        }
    }

    pub fn status(&self) -> PtyStatusInfo {
        let guard = self.sessions.lock().unwrap();
        let sessions = guard
            .iter()
            .map(|(id, s)| PtySpawnResult {
                pty_id: id.clone(),
                pid: s.pid,
                mode: s.mode.clone(),
            })
            .collect::<Vec<_>>();
        PtyStatusInfo {
            active_count: sessions.len(),
            sessions,
        }
    }
}

#[tauri::command]
pub async fn pty_spawn(
    app: AppHandle,
    state: tauri::State<'_, PtyManager>,
    mode: String,
    cols: u16,
    rows: u16,
    cwd: String,
) -> Result<PtySpawnResult, String> {
    let mgr = state.inner().clone();
    tokio::task::spawn_blocking(move || mgr.spawn(app, mode, cols, rows, cwd))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn pty_write(
    state: tauri::State<'_, PtyManager>,
    pty_id: String,
    data: String,
) -> Result<(), String> {
    state.write(&pty_id, &data)
}

#[tauri::command]
pub async fn pty_resize(
    state: tauri::State<'_, PtyManager>,
    pty_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.resize(&pty_id, cols, rows)
}

#[tauri::command]
pub async fn pty_kill(
    state: tauri::State<'_, PtyManager>,
    pty_id: String,
) -> Result<(), String> {
    let mgr = state.inner().clone();
    tokio::task::spawn_blocking(move || mgr.kill(&pty_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_pty_status(state: tauri::State<'_, PtyManager>) -> Result<PtyStatusInfo, String> {
    Ok(state.status())
}
