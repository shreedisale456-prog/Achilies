use serde::Serialize;
use std::path::{Path, PathBuf};

/// Resolves the portable `.runtime` directory strictly off `C:\Users\...\AppData\Local`.
pub fn resolve_runtime_dir() -> PathBuf {
    if let Some(ov) = std::env::var_os("HERMES_DESKTOP_RUNTIME_DIR") {
        let p = PathBuf::from(ov);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            // Portable release layout: <release_dir>\hermes-desktop.exe + <release_dir>\mcp\...
            if exe_dir.join("mcp").join("hermes_supervisor_mcp.mjs").is_file() {
                return exe_dir.join(".runtime");
            }
            // Dev layout: walk up from .cache/target/... to find repo root
            for anc in exe_dir.ancestors() {
                if anc.join("package.json").is_file() && anc.join("src-tauri").is_dir() {
                    return anc.join(".runtime");
                }
            }
            return exe_dir.join(".runtime");
        }
    }
    PathBuf::from("G:\\hermes-desktop\\.runtime")
}

pub fn resolve_default_workspace() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for anc in exe_dir.ancestors() {
                if anc.join("package.json").is_file() && anc.join("src-tauri").is_dir() {
                    return anc.to_path_buf();
                }
            }
        }
    }
    let fallback = PathBuf::from("G:\\hermes-desktop");
    if fallback.is_dir() {
        return fallback;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or(fallback)
}

#[derive(Debug, Clone, Serialize)]
pub struct HermesLocation {
    pub hermes_exe: Option<PathBuf>,
    pub hermes_home: PathBuf,
    pub hermes_agent_dir: PathBuf,
    pub python_exe: Option<PathBuf>,
    pub provider_configured: bool,
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
}

pub fn resolve_hermes(override_exe: Option<&str>) -> HermesLocation {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\LENOVO\\AppData\\Local"));

    let hermes_home = std::env::var_os("HERMES_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| local_app_data.join("hermes"));

    let hermes_exe = resolve_hermes_exe(override_exe, &hermes_home);
    let hermes_agent_dir = hermes_home.join("hermes-agent");
    let python_exe = resolve_python_exe(&hermes_home, &hermes_agent_dir);

    let (active_provider, active_model) = read_config_summary(&hermes_home.join("config.yaml"));
    let has_env_key = check_env_has_api_key(&hermes_home.join(".env"));
    let has_auth_json = check_auth_json_has_creds(&hermes_home.join("auth.json"));
    let provider_configured = has_env_key || has_auth_json;

    HermesLocation {
        hermes_exe,
        hermes_home,
        hermes_agent_dir,
        python_exe,
        provider_configured,
        active_provider,
        active_model,
    }
}

fn resolve_hermes_exe(override_exe: Option<&str>, hermes_home: &Path) -> Option<PathBuf> {
    if let Some(ov) = override_exe {
        let p = PathBuf::from(ov);
        if p.is_file() {
            return Some(p);
        }
    }
    let default_bin = hermes_home.join("bin").join("hermes.exe");
    if default_bin.is_file() {
        return Some(default_bin);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("hermes.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn resolve_python_exe(hermes_home: &Path, hermes_agent_dir: &Path) -> Option<PathBuf> {
    // 1. Direct .venv inside hermes-agent
    let direct_venv = hermes_agent_dir.join(".venv").join("Scripts").join("python.exe");
    if direct_venv.is_file() {
        return Some(direct_venv);
    }

    // 2. Dynamic scan of <HERMES_HOME>\installs\*\environments\*\venv\Scripts\python.exe (newest modified)
    let installs_dir = hermes_home.join("installs");
    if let Ok(installs) = std::fs::read_dir(&installs_dir) {
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for inst in installs.flatten() {
            let envs_dir = inst.path().join("environments");
            if let Ok(envs) = std::fs::read_dir(&envs_dir) {
                for env in envs.flatten() {
                    let py = env.path().join("venv").join("Scripts").join("python.exe");
                    if py.is_file() {
                        let mtime = py
                            .metadata()
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::UNIX_EPOCH);
                        candidates.push((mtime, py));
                    }
                }
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, best)) = candidates.into_iter().next() {
            return Some(best);
        }
    }

    // 3. Fallback to <HERMES_HOME>\tools\python-*\python.exe
    let tools_dir = hermes_home.join("tools");
    if let Ok(tools) = std::fs::read_dir(&tools_dir) {
        for entry in tools.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("python-") {
                let py = entry.path().join("python.exe");
                if py.is_file() {
                    return Some(py);
                }
            }
        }
    }

    None
}

fn check_env_has_api_key(env_path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(env_path) else {
        return false;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = trimmed.split_once('=') {
            let k = key.trim();
            let v = val.trim().trim_matches('"').trim_matches('\'');
            if (k.ends_with("_API_KEY") || k.ends_with("_TOKEN")) && !v.is_empty() {
                return true;
            }
        }
    }
    false
}

fn check_auth_json_has_creds(auth_path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(auth_path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            if k == "version" {
                continue;
            }
            if v.is_object() && !v.as_object().map(|m| m.is_empty()).unwrap_or(true) {
                return true;
            }
        }
    }
    false
}

fn read_config_summary(config_path: &Path) -> (Option<String>, Option<String>) {
    let Ok(content) = std::fs::read_to_string(config_path) else {
        return (None, None);
    };
    let mut in_model = false;
    let mut provider = None;
    let mut model = None;
    for line in content.lines() {
        if line.starts_with("model:") {
            in_model = true;
            continue;
        }
        if in_model {
            if !line.starts_with(' ') && !line.starts_with('\t') && !line.trim().is_empty() {
                break;
            }
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("provider:") {
                provider = Some(rest.trim().trim_matches('"').trim_matches('\'').to_string());
            } else if let Some(rest) = t.strip_prefix("default:") {
                model = Some(rest.trim().trim_matches('"').trim_matches('\'').to_string());
            }
        }
    }
    (provider, model)
}

pub fn validate_model_selection(
    model: &str,
    free_only: bool,
    provider_hint: Option<&str>,
) -> Result<(), String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err("Model identifier must not be empty".to_string());
    }
    if !free_only {
        return Ok(());
    }
    let low = trimmed.to_ascii_lowercase();
    let prov = provider_hint.unwrap_or("").trim().to_ascii_lowercase();
    let is_local_provider = matches!(
        prov.as_str(),
        "custom" | "ollama" | "lmstudio" | "vllm" | "llamacpp" | "local" | "whisper"
    );
    let is_local_model = low.starts_with("ollama/")
        || low.starts_with("lmstudio/")
        || low.starts_with("local/")
        || low.starts_with("whisper")
        || low.contains("127.0.0.1")
        || low.contains("localhost");
    if low.ends_with(":free") || is_local_provider || is_local_model {
        return Ok(());
    }
    Err(format!(
        "403 Forbidden: Blocked by Free-Only Model Policy — '{trimmed}' is not a :free or local model"
    ))
}
