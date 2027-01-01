use crate::hermes_locator::{resolve_default_workspace, resolve_runtime_dir};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

const PREVIEW_CAP_BYTES: usize = 256 * 1024;
const IMAGE_CAP_BYTES: usize = 4 * 1024 * 1024;
const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".cache",
    "__pycache__",
    ".venv",
    ".runtime",
    "release",
];

fn workspace_state_path() -> PathBuf {
    resolve_runtime_dir().join("workspace-state.json")
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkspaceStateFile {
    #[serde(default)]
    root: String,
    #[serde(default = "default_true")]
    free_models_only: bool,
}

pub fn read_free_models_only_setting() -> bool {
    std::fs::read_to_string(workspace_state_path())
        .ok()
        .and_then(|s| serde_json::from_str::<WorkspaceStateFile>(&s).ok())
        .map(|f| f.free_models_only)
        .unwrap_or(true)
}

pub fn write_free_models_only_setting(enabled: bool) -> Result<bool, String> {
    let ws_file = workspace_state_path();
    if let Some(parent) = ws_file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut current = std::fs::read_to_string(&ws_file)
        .ok()
        .and_then(|s| serde_json::from_str::<WorkspaceStateFile>(&s).ok())
        .unwrap_or_else(|| WorkspaceStateFile {
            root: resolve_default_workspace().to_string_lossy().to_string(),
            free_models_only: true,
        });
    current.free_models_only = enabled;
    let json = serde_json::to_string_pretty(&current).map_err(|e| e.to_string())?;
    let tmp = ws_file.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &ws_file).map_err(|e| e.to_string())?;
    Ok(enabled)
}

#[derive(Clone)]
pub struct WorkspaceManager {
    root: Arc<Mutex<PathBuf>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirEntryItem {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub ignored: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilePreviewResult {
    pub rel_path: String,
    pub kind: String, // "text" | "image" | "binary"
    pub content: String,
    pub truncated: bool,
    pub total_bytes: u64,
    pub total_lines_shown: usize,
    pub language_hint: String,
    pub mime: Option<String>,
}

impl WorkspaceManager {
    pub fn new() -> Self {
        let loaded = std::fs::read_to_string(workspace_state_path())
            .ok()
            .and_then(|s| serde_json::from_str::<WorkspaceStateFile>(&s).ok())
            .map(|f| PathBuf::from(f.root))
            .filter(|p| p.is_dir())
            .unwrap_or_else(resolve_default_workspace);

        Self {
            root: Arc::new(Mutex::new(loaded)),
        }
    }

    pub async fn get_root(&self) -> PathBuf {
        self.root.lock().await.clone()
    }

    pub async fn set_root(&self, new_root: &str) -> Result<String, String> {
        let p = PathBuf::from(new_root.trim());
        if !p.is_dir() {
            return Err(format!("Directory does not exist: {new_root}"));
        }
        let canon = p.canonicalize().unwrap_or(p);
        let clean = strip_unc_prefix(&canon);
        {
            let mut guard = self.root.lock().await;
            *guard = clean.clone();
        }
        let ws_file = workspace_state_path();
        if let Some(parent) = ws_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let state = WorkspaceStateFile {
            root: clean.to_string_lossy().to_string(),
            free_models_only: read_free_models_only_setting(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&state) {
            let _ = std::fs::write(&ws_file, json);
        }
        Ok(clean.to_string_lossy().to_string())
    }
}

fn strip_unc_prefix(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        PathBuf::from(stripped)
    } else {
        p.to_path_buf()
    }
}

fn resolve_safe_path(root: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let clean_rel = rel_path.trim().replace('/', "\\");
    let mut joined = root.to_path_buf();
    for comp in Path::new(&clean_rel).components() {
        match comp {
            Component::Normal(c) => joined.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("Invalid relative path traversal".to_string());
            }
        }
    }
    let root_canon = strip_unc_prefix(&root.canonicalize().map_err(|e| e.to_string())?);
    let target_canon = strip_unc_prefix(&joined.canonicalize().map_err(|e| e.to_string())?);
    if !target_canon.starts_with(&root_canon) {
        return Err("Path escapes workspace root".to_string());
    }
    Ok(target_canon)
}

fn language_from_ext(ext: &str) -> &'static str {
    match ext {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        "ps1" => "powershell",
        "sh" | "bash" => "bash",
        "sql" => "sql",
        "css" => "css",
        "html" | "htm" | "xml" | "svg" => "xml",
        "toml" => "toml",
        _ => "text",
    }
}

fn image_mime(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

fn b64_encode(bytes: &[u8]) -> String {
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

#[tauri::command]
pub async fn get_workspace_root(
    state: tauri::State<'_, WorkspaceManager>,
) -> Result<String, String> {
    Ok(state.get_root().await.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn set_workspace_root(
    state: tauri::State<'_, WorkspaceManager>,
    path: String,
) -> Result<String, String> {
    state.set_root(&path).await
}

#[tauri::command]
pub async fn pick_workspace_folder(
    state: tauri::State<'_, WorkspaceManager>,
) -> Result<Option<String>, String> {
    let current = state.get_root().await;
    let initial = current.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
         $d.SelectedPath = '{initial}'; \
         $d.Description = 'Select Hermes Desktop Workspace Folder'; \
         if ($d.ShowDialog() -eq 'OK') {{ Write-Output $d.SelectedPath }}"
    );
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let picked = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if picked.is_empty() {
        return Ok(None);
    }
    let updated = state.set_root(&picked).await?;
    Ok(Some(updated))
}

#[tauri::command]
pub async fn list_directory(
    state: tauri::State<'_, WorkspaceManager>,
    rel_path: String,
    show_ignored: bool,
) -> Result<Vec<DirEntryItem>, String> {
    list_directory_for_manager(&state, &rel_path, show_ignored).await
}

pub async fn list_directory_for_manager(
    mgr: &WorkspaceManager,
    rel_path: &str,
    show_ignored: bool,
) -> Result<Vec<DirEntryItem>, String> {
    let root = mgr.get_root().await;
    let target = resolve_safe_path(&root, rel_path)?;
    if !target.is_dir() {
        return Err("Target path is not a directory".to_string());
    }

    let entries = std::fs::read_dir(&target).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        let is_ignored = is_dir && IGNORED_DIRS.iter().any(|d| d.eq_ignore_ascii_case(&name));
        if is_ignored && !show_ignored {
            continue;
        }
        let child_rel = if rel_path.trim().is_empty() {
            name.clone()
        } else {
            format!("{}/{}", rel_path.trim_end_matches(&['/', '\\'][..]), name)
        };
        items.push(DirEntryItem {
            name,
            rel_path: child_rel.replace('\\', "/"),
            is_dir,
            size_bytes: if is_dir { 0 } else { meta.len() },
            ignored: is_ignored,
        });
    }

    items.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(items)
}

#[tauri::command]
pub async fn read_file_preview(
    state: tauri::State<'_, WorkspaceManager>,
    rel_path: String,
) -> Result<FilePreviewResult, String> {
    read_file_preview_for_manager(&state, &rel_path).await
}

pub async fn read_file_preview_for_manager(
    mgr: &WorkspaceManager,
    rel_path: &str,
) -> Result<FilePreviewResult, String> {
    let root = mgr.get_root().await;
    let target = resolve_safe_path(&root, rel_path)?;
    if !target.is_file() {
        return Err("Target path is not a file".to_string());
    }

    let meta = std::fs::metadata(&target).map_err(|e| e.to_string())?;
    let total_bytes = meta.len();
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if let Some(mime) = image_mime(&ext) {
        if ext != "svg" && total_bytes <= IMAGE_CAP_BYTES as u64 {
            let bytes = std::fs::read(&target).map_err(|e| e.to_string())?;
            let data_url = format!("data:{mime};base64,{}", b64_encode(&bytes));
            return Ok(FilePreviewResult {
                rel_path: rel_path.replace('\\', "/"),
                kind: "image".to_string(),
                content: data_url,
                truncated: false,
                total_bytes,
                total_lines_shown: 0,
                language_hint: ext,
                mime: Some(mime.to_string()),
            });
        } else if ext != "svg" {
            return Ok(FilePreviewResult {
                rel_path: rel_path.replace('\\', "/"),
                kind: "binary".to_string(),
                content: format!("Image too large for inline preview ({total_bytes} bytes)."),
                truncated: true,
                total_bytes,
                total_lines_shown: 0,
                language_hint: ext,
                mime: Some(mime.to_string()),
            });
        }
    }

    // Strict streaming read capped at PREVIEW_CAP_BYTES (256 KB)
    let file = std::fs::File::open(&target).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(PREVIEW_CAP_BYTES.min(total_bytes as usize));
    file.take(PREVIEW_CAP_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;

    // Binary detection via null-byte sniff in first 8 KB
    let sniff_len = buf.len().min(8192);
    if buf[..sniff_len].contains(&0) {
        return Ok(FilePreviewResult {
            rel_path: rel_path.replace('\\', "/"),
            kind: "binary".to_string(),
            content: format!("Binary file ({total_bytes} bytes)"),
            truncated: total_bytes > PREVIEW_CAP_BYTES as u64,
            total_bytes,
            total_lines_shown: 0,
            language_hint: "binary".to_string(),
            mime: None,
        });
    }

    let truncated = total_bytes > buf.len() as u64;
    let content = String::from_utf8_lossy(&buf).into_owned();
    let total_lines_shown = content.lines().count();

    Ok(FilePreviewResult {
        rel_path: rel_path.replace('\\', "/"),
        kind: "text".to_string(),
        content,
        truncated,
        total_bytes,
        total_lines_shown,
        language_hint: language_from_ext(&ext).to_string(),
        mime: None,
    })
}

#[tauri::command]
pub async fn get_free_models_only() -> Result<bool, String> {
    Ok(read_free_models_only_setting())
}

#[tauri::command]
pub async fn set_free_models_only(enabled: bool) -> Result<bool, String> {
    write_free_models_only_setting(enabled)
}

#[tauri::command]
pub async fn reveal_in_explorer(
    state: tauri::State<'_, WorkspaceManager>,
    rel_path: String,
) -> Result<(), String> {
    let root = state.get_root().await;
    let target = resolve_safe_path(&root, &rel_path)?;
    std::process::Command::new("explorer.exe")
        .arg(format!("/select,{}", target.to_string_lossy()))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
