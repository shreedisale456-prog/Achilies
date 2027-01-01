use crate::bridge_client::BridgeManager;
use crate::hermes_locator::resolve_hermes;
use crate::job_supervisor::run_command_in_job;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use serde_yaml::Value as YamlValue;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Component, Path};
use tauri::AppHandle;

const SKILL_DOC_CAP_BYTES: usize = 256 * 1024;
const CLI_TIMEOUT_SECS: u64 = 30;

fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "Target path has no parent directory".to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;

    let fname = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{fname}.tmp.{}.{nanos}", std::process::id()));

    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }

    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Atomic replace failed: {e}"));
    }
    Ok(())
}

fn backup_config_yaml(hermes_home: &Path) -> Result<Option<String>, String> {
    let cfg_path = hermes_home.join("config.yaml");
    if !cfg_path.is_file() {
        return Ok(None);
    }
    let backups_dir = hermes_home.join("backups").join("config");
    std::fs::create_dir_all(&backups_dir).map_err(|e| e.to_string())?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup_path = backups_dir.join(format!("config.yaml.{ts}.bak"));
    std::fs::copy(&cfg_path, &backup_path).map_err(|e| e.to_string())?;
    Ok(Some(backup_path.to_string_lossy().to_string()))
}

fn is_sensitive_key(key: &str) -> bool {
    let u = key.to_ascii_uppercase();
    if u == "KEY_ENV" || u == "KEY_SOURCE" || u == "PATTERN_KEY" || u == "PATTERN_KEYS" || u == "AUTH" {
        return false;
    }
    u.contains("KEY")
        || u.contains("TOKEN")
        || u.contains("SECRET")
        || u.contains("PASSWORD")
        || u.contains("AUTH")
}

fn check_no_empty_api_keys(val: &YamlValue, path: &str) -> Result<(), String> {
    match val {
        YamlValue::Mapping(map) => {
            for (k, v) in map {
                let key_str = k.as_str().unwrap_or("");
                let next_path = if path.is_empty() {
                    key_str.to_string()
                } else {
                    format!("{path}.{key_str}")
                };
                if key_str.eq_ignore_ascii_case("api_key") {
                    if let Some(s) = v.as_str() {
                        if s.trim().is_empty() {
                            return Err(format!(
                                "Refused empty string at '{next_path}': an empty api_key shadows .env credentials. Remove the key instead."
                            ));
                        }
                    }
                }
                check_no_empty_api_keys(v, &next_path)?;
            }
        }
        YamlValue::Sequence(seq) => {
            for (i, item) in seq.iter().enumerate() {
                check_no_empty_api_keys(item, &format!("{path}[{i}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn mask_yaml_secrets(val: &YamlValue) -> YamlValue {
    match val {
        YamlValue::Mapping(map) => {
            let mut out = serde_yaml::Mapping::new();
            for (k, v) in map {
                let key_str = k.as_str().unwrap_or("");
                if is_sensitive_key(key_str) && !key_str.eq_ignore_ascii_case("auth") {
                    if let Some(s) = v.as_str() {
                        let masked = if s.is_empty() {
                            "<UNSET>".to_string()
                        } else {
                            format!("•••••••• (len={})", s.len())
                        };
                        out.insert(k.clone(), YamlValue::String(masked));
                        continue;
                    }
                }
                out.insert(k.clone(), mask_yaml_secrets(v));
            }
            YamlValue::Mapping(out)
        }
        YamlValue::Sequence(seq) => {
            YamlValue::Sequence(seq.iter().map(mask_yaml_secrets).collect())
        }
        _ => val.clone(),
    }
}

async fn run_hermes_cli(args: &[&str]) -> Result<(bool, String), String> {
    let loc = resolve_hermes(None);
    let hermes_exe = loc
        .hermes_exe
        .ok_or_else(|| "hermes.exe not found".to_string())?;
    let envs = [
        ("HERMES_HOME", loc.hermes_home.as_os_str()),
        ("PYTHONUTF8", OsStr::new("1")),
    ];
    run_command_in_job(&hermes_exe, args, &envs, CLI_TIMEOUT_SECS).await
}

fn load_config_yaml_value(hermes_home: &Path) -> Result<(String, YamlValue), String> {
    let cfg_path = hermes_home.join("config.yaml");
    let raw = std::fs::read_to_string(&cfg_path)
        .map_err(|e| format!("Failed to read config.yaml: {e}"))?;
    let parsed: YamlValue =
        serde_yaml::from_str(&raw).map_err(|e| format!("Invalid config.yaml: {e}"))?;
    Ok((raw, parsed))
}

fn redact_raw_yaml_lines(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') {
            if let Some((lhs, rhs)) = line.split_once(':') {
                let key = lhs.trim();
                let val_trim = rhs.trim();
                if is_sensitive_key(key)
                    && !key.eq_ignore_ascii_case("auth")
                    && !val_trim.is_empty()
                    && !val_trim.starts_with('#')
                {
                    out.push_str(&format!("{lhs}: \"<REDACTED>\"\n"));
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[tauri::command]
pub async fn get_config_summary() -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let masked = mask_yaml_secrets(&parsed);
    let json_val = serde_json::to_value(&masked).map_err(|e| e.to_string())?;
    Ok(json!({
        "hermes_home": loc.hermes_home.to_string_lossy(),
        "config": json_val
    }))
}

#[tauri::command]
pub async fn get_raw_config_yaml() -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (raw, _parsed) = load_config_yaml_value(&loc.hermes_home)?;
    Ok(json!({
        "path": loc.hermes_home.join("config.yaml").to_string_lossy(),
        "content": redact_raw_yaml_lines(&raw)
    }))
}

#[tauri::command]
pub async fn validate_config_cli() -> Result<JsonValue, String> {
    let (ok, output) = run_hermes_cli(&["config", "check"]).await?;
    Ok(json!({ "ok": ok, "output": output }))
}

fn merge_redacted_secrets(
    submitted: &mut YamlValue,
    original: Option<&YamlValue>,
    path: &str,
) -> Result<bool, String> {
    match submitted {
        YamlValue::String(s) if s.trim() == "<REDACTED>" => {
            if let Some(orig) = original {
                let is_non_empty = match orig {
                    YamlValue::String(os) => !os.is_empty(),
                    YamlValue::Null => false,
                    _ => true,
                };
                if is_non_empty {
                    *submitted = orig.clone();
                    return Ok(true);
                }
            }
            Err(format!(
                "Cannot save '<REDACTED>' placeholder at '{path}': no prior secret exists on disk."
            ))
        }
        YamlValue::Mapping(sub_map) => {
            let orig_map = original.and_then(|v| v.as_mapping());
            let mut merged_any = false;
            for (k, v) in sub_map.iter_mut() {
                let key_str = k.as_str().unwrap_or("");
                let next_path = if path.is_empty() {
                    key_str.to_string()
                } else {
                    format!("{path}.{key_str}")
                };
                let orig_child = orig_map.and_then(|m| m.get(k));
                if merge_redacted_secrets(v, orig_child, &next_path)? {
                    merged_any = true;
                }
            }
            Ok(merged_any)
        }
        YamlValue::Sequence(sub_seq) => {
            let orig_seq = original.and_then(|v| v.as_sequence());
            let mut merged_any = false;
            for (i, item) in sub_seq.iter_mut().enumerate() {
                let orig_child = orig_seq.and_then(|s| s.get(i));
                if merge_redacted_secrets(item, orig_child, &format!("{path}[{i}]"))? {
                    merged_any = true;
                }
            }
            Ok(merged_any)
        }
        _ => Ok(false),
    }
}

#[tauri::command]
pub async fn save_raw_config_yaml(
    app: AppHandle,
    bridge: tauri::State<'_, BridgeManager>,
    raw_yaml: String,
) -> Result<JsonValue, String> {
    let mut parsed: YamlValue =
        serde_yaml::from_str(&raw_yaml).map_err(|e| format!("YAML syntax error: {e}"))?;
    let loc = resolve_hermes(None);
    let orig_opt = load_config_yaml_value(&loc.hermes_home).ok().map(|(_, v)| v);
    let merged = merge_redacted_secrets(&mut parsed, orig_opt.as_ref(), "")?;
    check_no_empty_api_keys(&parsed, "")?;

    let final_yaml = if merged {
        serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?
    } else {
        raw_yaml
    };

    let backup = backup_config_yaml(&loc.hermes_home)?;
    let cfg_path = loc.hermes_home.join("config.yaml");
    atomic_write_bytes(&cfg_path, final_yaml.as_bytes())?;

    let (ok, check_out) = run_hermes_cli(&["config", "check"]).await?;
    bridge.refresh_runtime_status(&app).await;
    Ok(json!({
        "saved": true,
        "backup_path": backup,
        "check_ok": ok,
        "check_output": check_out
    }))
}

pub fn persist_default_model_in_config(model: &str) -> Result<(), String> {
    let loc = resolve_hermes(None);
    let cfg_path = loc.hermes_home.join("config.yaml");
    let raw = std::fs::read_to_string(&cfg_path)
        .map_err(|e| format!("Failed reading config.yaml: {e}"))?;
    let mut parsed: YamlValue =
        serde_yaml::from_str(&raw).map_err(|e| format!("config.yaml YAML error: {e}"))?;

    // Preserve comments & line formatting by replacing `  default:` inside the top-level `model:` block.
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
    let mut in_model_block = false;
    let mut replaced = false;

    for line in lines.iter_mut() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !line.starts_with('\t') && !trimmed.is_empty() && !trimmed.starts_with('#') {
            in_model_block = trimmed.starts_with("model:");
            continue;
        }
        if in_model_block && (trimmed.starts_with("default:") || trimmed.starts_with("# default:")) && line.starts_with("  default:") {
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            *line = format!("{indent}default: {model}");
            replaced = true;
            break;
        }
    }

    let final_yaml = if replaced {
        let mut out = lines.join(eol);
        if raw.ends_with('\n') {
            out.push_str(eol);
        }
        serde_yaml::from_str::<YamlValue>(&out)
            .map_err(|e| format!("Updated config.yaml YAML validation failed: {e}"))?;
        out
    } else {
        if let YamlValue::Mapping(ref mut root_map) = parsed {
            let mkey = YamlValue::String("model".to_string());
            let dkey = YamlValue::String("default".to_string());
            match root_map.get_mut(&mkey) {
                Some(YamlValue::Mapping(m_map)) => {
                    m_map.insert(dkey, YamlValue::String(model.to_string()));
                }
                _ => {
                    let mut m_map = serde_yaml::Mapping::new();
                    m_map.insert(dkey, YamlValue::String(model.to_string()));
                    root_map.insert(mkey, YamlValue::Mapping(m_map));
                }
            }
        }
        serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?
    };

    let _ = backup_config_yaml(&loc.hermes_home)?;
    atomic_write_bytes(&cfg_path, final_yaml.as_bytes())?;
    Ok(())
}

#[tauri::command]
pub async fn update_config_patch(
    app: AppHandle,
    bridge: tauri::State<'_, BridgeManager>,
    patch: JsonValue,
) -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (_raw, mut parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let YamlValue::Mapping(ref mut root_map) = parsed else {
        return Err("config.yaml root is not a mapping".to_string());
    };

    if let Some(patch_obj) = patch.as_object() {
        for (section, val) in patch_obj {
            let yaml_val: YamlValue = serde_json::from_value(val.clone())
                .map_err(|e| format!("Invalid value for {section}: {e}"))?;
            check_no_empty_api_keys(&yaml_val, section)?;
            let sec_key = YamlValue::String(section.clone());
            if let (Some(YamlValue::Mapping(existing)), YamlValue::Mapping(incoming)) =
                (root_map.get_mut(&sec_key), &yaml_val)
            {
                for (k, v) in incoming {
                    if v.is_null() {
                        existing.remove(k);
                    } else {
                        existing.insert(k.clone(), v.clone());
                    }
                }
            } else if yaml_val.is_null() {
                root_map.remove(&sec_key);
            } else {
                root_map.insert(sec_key, yaml_val);
            }
        }
    }

    check_no_empty_api_keys(&parsed, "")?;
    let serialized = serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?;
    let backup = backup_config_yaml(&loc.hermes_home)?;
    atomic_write_bytes(&loc.hermes_home.join("config.yaml"), serialized.as_bytes())?;

    let (ok, check_out) = run_hermes_cli(&["config", "check"]).await?;
    bridge.refresh_runtime_status(&app).await;
    Ok(json!({
        "saved": true,
        "backup_path": backup,
        "check_ok": ok,
        "check_output": check_out
    }))
}

// ── Redacted .env Secrets Vault ───────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct EnvEntryView {
    pub key: String,
    pub sensitive: bool,
    pub is_set: bool,
    pub masked_preview: String,
    pub value_if_non_sensitive: Option<String>,
}

const KNOWN_VAULT_KEYS: &[&str] = &[
    "OPENROUTER_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "OPENAI_BASE_URL",
    "OLLAMA_BASE_URL",
    "EXA_API_KEY",
    "GITHUB_TOKEN",
];

fn mask_secret_preview(val: &str) -> String {
    let trimmed = val.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return "<UNSET>".to_string();
    }
    let len = trimmed.chars().count();
    if len <= 6 {
        return format!("•••• (len={len})");
    }
    let tail: String = trimmed.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("••••••••{tail} (len={len})")
}

#[tauri::command]
pub async fn list_env_entries() -> Result<Vec<EnvEntryView>, String> {
    let loc = resolve_hermes(None);
    let env_path = loc.hermes_home.join(".env");
    let content = std::fs::read_to_string(&env_path).unwrap_or_default();

    let mut entries = Vec::new();
    let mut seen = HashSet::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k_raw, v_raw)) = trimmed.split_once('=') {
            let key = k_raw.trim().to_string();
            if key.is_empty() {
                continue;
            }
            let val = v_raw.trim().trim_matches('"').trim_matches('\'');
            let sensitive = is_sensitive_key(&key);
            let is_set = !val.is_empty();
            let masked_preview = if !is_set {
                "<UNSET>".to_string()
            } else if sensitive {
                mask_secret_preview(val)
            } else {
                val.to_string()
            };
            seen.insert(key.clone());
            entries.push(EnvEntryView {
                key,
                sensitive,
                is_set,
                masked_preview,
                value_if_non_sensitive: if !sensitive && is_set {
                    Some(val.to_string())
                } else {
                    None
                },
            });
        }
    }

    for &k in KNOWN_VAULT_KEYS {
        if !seen.contains(k) {
            entries.push(EnvEntryView {
                key: k.to_string(),
                sensitive: is_sensitive_key(k),
                is_set: false,
                masked_preview: "<UNSET>".to_string(),
                value_if_non_sensitive: None,
            });
        }
    }

    Ok(entries)
}

fn validate_env_key_name(key: &str) -> Result<String, String> {
    let k = key.trim();
    if k.is_empty()
        || !k
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err("Invalid env variable name (use A-Z, 0-9, _ only)".to_string());
    }
    Ok(k.to_string())
}

#[tauri::command]
pub async fn set_env_entry(
    app: AppHandle,
    bridge: tauri::State<'_, BridgeManager>,
    key: String,
    value: String,
) -> Result<(), String> {
    let clean_key = validate_env_key_name(&key)?;
    if value.contains('\n') || value.contains('\r') {
        return Err("Env value cannot contain newlines".to_string());
    }

    let loc = resolve_hermes(None);
    let env_path = loc.hermes_home.join(".env");
    let content = std::fs::read_to_string(&env_path).unwrap_or_default();

    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    let formatted_val = if value.contains(' ') || value.contains('#') {
        format!("\"{value}\"")
    } else {
        value
    };

    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((k_raw, _)) = trimmed.split_once('=') {
                if k_raw.trim() == clean_key {
                    lines.push(format!("{clean_key}={formatted_val}"));
                    replaced = true;
                    continue;
                }
            }
        }
        lines.push(line.to_string());
    }

    if !replaced {
        lines.push(format!("{clean_key}={formatted_val}"));
    }

    let mut final_str = lines.join("\n");
    if !final_str.ends_with('\n') {
        final_str.push('\n');
    }
    atomic_write_bytes(&env_path, final_str.as_bytes())?;
    bridge.refresh_runtime_status(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn unset_env_entry(
    app: AppHandle,
    bridge: tauri::State<'_, BridgeManager>,
    key: String,
) -> Result<(), String> {
    let clean_key = validate_env_key_name(&key)?;
    let loc = resolve_hermes(None);
    let env_path = loc.hermes_home.join(".env");
    let content = std::fs::read_to_string(&env_path).unwrap_or_default();

    let mut lines: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((k_raw, _)) = trimmed.split_once('=') {
                if k_raw.trim() == clean_key {
                    continue;
                }
            }
        }
        lines.push(line.to_string());
    }

    let mut final_str = lines.join("\n");
    if !final_str.is_empty() && !final_str.ends_with('\n') {
        final_str.push('\n');
    }
    atomic_write_bytes(&env_path, final_str.as_bytes())?;
    bridge.refresh_runtime_status(&app).await;
    Ok(())
}

// ── MCP Servers ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerEntry {
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub enabled: bool,
    pub env_keys: Vec<String>,
}

#[tauri::command]
pub async fn list_mcp_servers() -> Result<Vec<McpServerEntry>, String> {
    let loc = resolve_hermes(None);
    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let mut out = Vec::new();

    if let Some(servers) = parsed.get("mcp_servers").and_then(|v| v.as_mapping()) {
        for (k, v) in servers {
            let Some(name) = k.as_str() else { continue };
            let url = v.get("url").and_then(|u| u.as_str()).map(|s| s.to_string());
            let command = v.get("command").and_then(|c| c.as_str()).map(|s| s.to_string());
            let args = v
                .get("args")
                .and_then(|a| a.as_sequence())
                .map(|seq| {
                    seq.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let enabled = v.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true);
            let env_keys = v
                .get("env")
                .and_then(|e| e.as_mapping())
                .map(|m| {
                    m.keys()
                        .filter_map(|ek| ek.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let transport = if url.is_some() { "http" } else { "stdio" }.to_string();

            out.push(McpServerEntry {
                name: name.to_string(),
                transport,
                command,
                args,
                url,
                enabled,
                env_keys,
            });
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn upsert_mcp_server(
    name: String,
    transport: String,
    command: Option<String>,
    args: Option<Vec<String>>,
    url: Option<String>,
    enabled: bool,
) -> Result<JsonValue, String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("MCP server name is required".to_string());
    }
    let loc = resolve_hermes(None);
    let (_raw, mut parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let YamlValue::Mapping(ref mut root_map) = parsed else {
        return Err("config.yaml root is not a mapping".to_string());
    };

    let mut entry = serde_yaml::Mapping::new();
    entry.insert(YamlValue::String("enabled".into()), YamlValue::Bool(enabled));
    if transport == "http" {
        let u = url.unwrap_or_default().trim().to_string();
        if u.is_empty() {
            return Err("URL is required for HTTP/SSE MCP server".to_string());
        }
        entry.insert(YamlValue::String("url".into()), YamlValue::String(u));
    } else {
        let c = command.unwrap_or_default().trim().to_string();
        if c.is_empty() {
            return Err("Command is required for stdio MCP server".to_string());
        }
        entry.insert(YamlValue::String("command".into()), YamlValue::String(c));
        let arg_vals: Vec<YamlValue> = args
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .map(YamlValue::String)
            .collect();
        if !arg_vals.is_empty() {
            entry.insert(YamlValue::String("args".into()), YamlValue::Sequence(arg_vals));
        }
    }

    let mcp_key = YamlValue::String("mcp_servers".into());
    if !matches!(root_map.get(&mcp_key), Some(YamlValue::Mapping(_))) {
        root_map.insert(mcp_key.clone(), YamlValue::Mapping(serde_yaml::Mapping::new()));
    }
    if let Some(YamlValue::Mapping(servers)) = root_map.get_mut(&mcp_key) {
        servers.insert(
            YamlValue::String(clean_name.to_string()),
            YamlValue::Mapping(entry),
        );
    }

    let backup = backup_config_yaml(&loc.hermes_home)?;
    let serialized = serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?;
    atomic_write_bytes(&loc.hermes_home.join("config.yaml"), serialized.as_bytes())?;
    Ok(json!({ "saved": true, "backup_path": backup }))
}

#[tauri::command]
pub async fn remove_mcp_server(name: String) -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (_raw, mut parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let YamlValue::Mapping(ref mut root_map) = parsed else {
        return Err("config.yaml root is not a mapping".to_string());
    };
    let mcp_key = YamlValue::String("mcp_servers".into());
    if let Some(YamlValue::Mapping(servers)) = root_map.get_mut(&mcp_key) {
        servers.remove(&YamlValue::String(name.clone()));
        if servers.is_empty() {
            root_map.remove(&mcp_key);
        }
    }
    let backup = backup_config_yaml(&loc.hermes_home)?;
    let serialized = serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?;
    atomic_write_bytes(&loc.hermes_home.join("config.yaml"), serialized.as_bytes())?;
    Ok(json!({ "removed": name, "backup_path": backup }))
}

// ── Skills & Plugins ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct SkillItem {
    pub name: String,
    pub category: String,
    pub rel_path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginItem {
    pub name: String,
    pub path: String,
}

#[tauri::command]
pub async fn list_skills_and_plugins() -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home)?;

    let mut disabled = HashSet::new();
    if let Some(seq) = parsed
        .get("skills")
        .and_then(|s| s.get("disabled"))
        .and_then(|d| d.as_sequence())
    {
        for item in seq {
            if let Some(s) = item.as_str() {
                disabled.insert(s.trim().to_string());
            }
        }
    }

    let skills_root = loc.hermes_home.join("skills");
    let mut categories = Vec::new();
    let mut skills = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&skills_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let cat_name = entry.file_name().to_string_lossy().to_string();
            if cat_name.starts_with('.') {
                continue;
            }
            // Check if this dir is itself a skill (custom root skill) or a category folder
            let direct_skill = p.join("SKILL.md");
            if direct_skill.is_file() {
                skills.push(SkillItem {
                    name: cat_name.clone(),
                    category: "custom".to_string(),
                    rel_path: format!("{cat_name}/SKILL.md"),
                    enabled: !disabled.contains(&cat_name),
                });
                continue;
            }
            categories.push(cat_name.clone());
            if let Ok(sub_entries) = std::fs::read_dir(&p) {
                for sub in sub_entries.flatten() {
                    let sp = sub.path();
                    if sp.is_dir() && sp.join("SKILL.md").is_file() {
                        let s_name = sub.file_name().to_string_lossy().to_string();
                        skills.push(SkillItem {
                            name: s_name.clone(),
                            category: cat_name.clone(),
                            rel_path: format!("{cat_name}/{s_name}/SKILL.md"),
                            enabled: !disabled.contains(&s_name),
                        });
                    }
                }
            }
        }
    }
    categories.sort();
    skills.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.name.cmp(&b.name)));

    let mut plugins = Vec::new();
    let plugins_root = loc.hermes_home.join("plugins");
    if let Ok(entries) = std::fs::read_dir(&plugins_root) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                plugins.push(PluginItem {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: entry.path().to_string_lossy().to_string(),
                });
            }
        }
    }
    plugins.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(json!({
        "categories": categories,
        "skills": skills,
        "plugins": plugins
    }))
}

#[tauri::command]
pub async fn read_skill_doc(rel_path: String) -> Result<String, String> {
    let loc = resolve_hermes(None);
    let skills_root = loc.hermes_home.join("skills");
    let mut joined = skills_root.clone();
    for comp in Path::new(&rel_path.replace('/', "\\")).components() {
        match comp {
            Component::Normal(c) => joined.push(c),
            Component::CurDir => {}
            _ => return Err("Invalid skill path".to_string()),
        }
    }
    if !joined.is_file() {
        return Err("SKILL.md not found".to_string());
    }
    let f = std::fs::File::open(&joined).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(SKILL_DOC_CAP_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[tauri::command]
pub async fn toggle_skill(skill_name: String, enabled: bool) -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (_raw, mut parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let YamlValue::Mapping(ref mut root_map) = parsed else {
        return Err("config.yaml root is not a mapping".to_string());
    };

    let skills_key = YamlValue::String("skills".into());
    if !matches!(root_map.get(&skills_key), Some(YamlValue::Mapping(_))) {
        root_map.insert(skills_key.clone(), YamlValue::Mapping(serde_yaml::Mapping::new()));
    }
    let Some(YamlValue::Mapping(skills_map)) = root_map.get_mut(&skills_key) else {
        return Err("skills section is not a mapping".to_string());
    };
    let dis_key = YamlValue::String("disabled".into());
    let mut set: HashSet<String> = skills_map
        .get(&dis_key)
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .collect()
        })
        .unwrap_or_default();

    if enabled {
        set.remove(&skill_name);
    } else {
        set.insert(skill_name.clone());
    }
    let mut sorted: Vec<String> = set.into_iter().collect();
    sorted.sort();
    skills_map.insert(
        dis_key,
        YamlValue::Sequence(sorted.into_iter().map(YamlValue::String).collect()),
    );

    let backup = backup_config_yaml(&loc.hermes_home)?;
    let serialized = serde_yaml::to_string(&parsed).map_err(|e| e.to_string())?;
    atomic_write_bytes(&loc.hermes_home.join("config.yaml"), serialized.as_bytes())?;
    Ok(json!({ "skill": skill_name, "enabled": enabled, "backup_path": backup }))
}

// ── Persistent Memory Manager ─────────────────────────────────────────────────

#[tauri::command]
pub async fn read_memory_files() -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let soul_path = loc.hermes_home.join("SOUL.md");
    let mem_path = loc.hermes_home.join("memories").join("MEMORY.md");
    let user_path = loc.hermes_home.join("memories").join("USER.md");

    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let memory_cfg = serde_json::to_value(parsed.get("memory").unwrap_or(&YamlValue::Null))
        .unwrap_or(JsonValue::Null);

    Ok(json!({
        "soul": {
            "exists": soul_path.is_file(),
            "content": std::fs::read_to_string(&soul_path).unwrap_or_default()
        },
        "memory": {
            "exists": mem_path.is_file(),
            "content": std::fs::read_to_string(&mem_path).unwrap_or_default()
        },
        "user": {
            "exists": user_path.is_file(),
            "content": std::fs::read_to_string(&user_path).unwrap_or_default()
        },
        "config": memory_cfg
    }))
}

#[tauri::command]
pub async fn save_memory_file(which: String, content: String) -> Result<String, String> {
    let loc = resolve_hermes(None);
    let target = match which.as_str() {
        "soul" => loc.hermes_home.join("SOUL.md"),
        "memory" => loc.hermes_home.join("memories").join("MEMORY.md"),
        "user" => loc.hermes_home.join("memories").join("USER.md"),
        _ => return Err(format!("Unknown memory target: {which}")),
    };
    atomic_write_bytes(&target, content.as_bytes())?;
    Ok(target.to_string_lossy().to_string())
}

// ── Gateways & Cron Jobs ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_gateway_and_cron_status() -> Result<JsonValue, String> {
    let loc = resolve_hermes(None);
    let (gw_res, cr_res) = tokio::join!(
        run_hermes_cli(&["gateway", "status"]),
        run_hermes_cli(&["cron", "list"])
    );
    let (_gw_ok, gw_out) = gw_res?;
    let (_cr_ok, cr_out) = cr_res?;
    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let gw_cfg = serde_json::to_value(parsed.get("gateway").unwrap_or(&YamlValue::Null))
        .unwrap_or(JsonValue::Null);
    let cron_cfg = serde_json::to_value(parsed.get("cron").unwrap_or(&YamlValue::Null))
        .unwrap_or(JsonValue::Null);

    let jobs_path = loc.hermes_home.join("cron").join("jobs.json");
    let jobs_json: JsonValue = std::fs::read_to_string(&jobs_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!([]));

    Ok(json!({
        "gateway_status": gw_out,
        "gateway_running": gw_out.contains("running") && !gw_out.contains("not running"),
        "gateway_config": gw_cfg,
        "cron_config": cron_cfg,
        "cron_list_text": cr_out,
        "cron_jobs": jobs_json
    }))
}

#[tauri::command]
pub async fn manage_cron_job(
    action: String,
    job_id: Option<String>,
    name: Option<String>,
    schedule: Option<String>,
    prompt: Option<String>,
) -> Result<JsonValue, String> {
    let res = match action.as_str() {
        "pause" | "resume" | "remove" => {
            let id = job_id.ok_or_else(|| "job_id required".to_string())?;
            run_hermes_cli(&["cron", &action, &id]).await?
        }
        "create" => {
            let n = name.unwrap_or_else(|| "desktop-job".to_string());
            let s = schedule.ok_or_else(|| "schedule required".to_string())?;
            let p = prompt.ok_or_else(|| "prompt required".to_string())?;
            run_hermes_cli(&["cron", "create", "--name", &n, "--schedule", &s, "--prompt", &p])
                .await?
        }
        _ => return Err(format!("Unsupported cron action: {action}")),
    };
    Ok(json!({ "ok": res.0, "output": res.1 }))
}

// ── Delegation Concurrency Limits (8 GB RAM Cap) ──────────────────────────────

pub fn read_delegation_limits_from_config() -> (u32, u32) {
    let loc = resolve_hermes(None);
    let Ok((_raw, parsed)) = load_config_yaml_value(&loc.hermes_home) else {
        return (3, 1);
    };
    let max_c = parsed
        .get("delegation")
        .and_then(|d| d.get("max_concurrent_children"))
        .and_then(|v| v.as_u64())
        .map(|n| (n as u32).clamp(1, 3))
        .unwrap_or(3);
    let depth = parsed
        .get("delegation")
        .and_then(|d| d.get("max_spawn_depth"))
        .and_then(|v| v.as_u64())
        .map(|n| (n as u32).max(1))
        .unwrap_or(1);
    (max_c, depth)
}

pub fn read_delegation_model_from_config() -> Option<String> {
    let loc = resolve_hermes(None);
    let (_raw, parsed) = load_config_yaml_value(&loc.hermes_home).ok()?;
    parsed
        .get("delegation")
        .and_then(|d| d.get("model"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn patch_delegation_yaml_preserving_comments(
    raw: &str,
    max_concurrent_children: u32,
    max_spawn_depth: u32,
) -> Result<String, String> {
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();

    let mut del_idx: Option<usize> = None;
    let mut del_end: usize = lines.len();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !line.starts_with('\t') && !trimmed.is_empty() && !trimmed.starts_with('#') {
            if del_idx.is_some() {
                del_end = idx;
                break;
            }
            if trimmed == "delegation:" || trimmed.starts_with("delegation:") {
                del_idx = Some(idx);
            }
        }
    }

    if let Some(start) = del_idx {
        // Normalize `delegation: {}` / `delegation: null` / `delegation: ~` so inserting child keys is valid YAML.
        if let Some((lhs, rhs)) = lines[start].split_once(':') {
            let (val_part, comment_part) = match rhs.find('#') {
                Some(ci) => (rhs[..ci].trim(), rhs[ci..].trim_end()),
                None => (rhs.trim(), ""),
            };
            if matches!(val_part, "{}" | "null" | "~") {
                lines[start] = if comment_part.is_empty() {
                    format!("{lhs}:")
                } else {
                    format!("{lhs}: {comment_part}")
                };
            }
        }
        let mut found_conc = false;
        let mut found_depth = false;
        for line in lines.iter_mut().take(del_end).skip(start + 1) {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            if trimmed.starts_with("max_concurrent_children:") {
                *line = format!("{indent}max_concurrent_children: {max_concurrent_children}");
                found_conc = true;
            } else if trimmed.starts_with("max_spawn_depth:") {
                *line = format!("{indent}max_spawn_depth: {max_spawn_depth}");
                found_depth = true;
            }
        }
        let mut insert_at = start + 1;
        while insert_at < del_end && lines[insert_at].trim().starts_with('#') {
            insert_at += 1;
        }
        if !found_depth {
            lines.insert(insert_at, format!("  max_spawn_depth: {max_spawn_depth}"));
        }
        if !found_conc {
            lines.insert(insert_at, format!("  max_concurrent_children: {max_concurrent_children}"));
        }
    } else {
        if !lines.is_empty() && !lines.last().map(|l| l.trim().is_empty()).unwrap_or(true) {
            lines.push(String::new());
        }
        lines.push("# Subagent Delegation Concurrency Cap (8 GB RAM Safe)".to_string());
        lines.push("delegation:".to_string());
        lines.push(format!("  max_concurrent_children: {max_concurrent_children}"));
        lines.push(format!("  max_spawn_depth: {max_spawn_depth}"));
    }

    let mut out = lines.join(eol);
    if raw.ends_with('\n') || !out.ends_with(eol) {
        out.push_str(eol);
    }
    serde_yaml::from_str::<YamlValue>(&out)
        .map_err(|e| format!("Updated config.yaml YAML validation failed: {e}"))?;
    Ok(out)
}

#[tauri::command]
pub async fn get_delegation_limits() -> Result<JsonValue, String> {
    let (max_c, depth) = read_delegation_limits_from_config();
    Ok(json!({
        "max_concurrent_children": max_c,
        "max_spawn_depth": depth
    }))
}

#[tauri::command]
pub async fn set_delegation_limits(
    app: AppHandle,
    supervisor: tauri::State<'_, crate::supervisor_bridge::SupervisorManager>,
    max_concurrent_children: u32,
) -> Result<JsonValue, String> {
    let clamped = max_concurrent_children.clamp(1, 3);
    let depth = 1u32;
    let loc = resolve_hermes(None);
    let (raw, _parsed) = load_config_yaml_value(&loc.hermes_home)?;
    let updated = patch_delegation_yaml_preserving_comments(&raw, clamped, depth)?;
    let backup = backup_config_yaml(&loc.hermes_home)?;
    atomic_write_bytes(&loc.hermes_home.join("config.yaml"), updated.as_bytes())?;

    let (ok, check_out) = run_hermes_cli(&["config", "check"]).await?;
    supervisor.emit_status(&app).await;
    Ok(json!({
        "max_concurrent_children": clamped,
        "max_spawn_depth": depth,
        "backup_path": backup,
        "check_ok": ok,
        "check_output": check_out
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_api_key_guard_blocks_shadowing() {
        let yaml: YamlValue = serde_yaml::from_str("model:\n  provider: openrouter\n  api_key: \"\"\n").unwrap();
        let err = check_no_empty_api_keys(&yaml, "").unwrap_err();
        assert!(err.contains("shadows .env credentials"));
    }

    #[test]
    fn test_secret_masking_never_exposes_plaintext() {
        let secret = "sk-test-supersecret-9876";
        assert!(is_sensitive_key("PHASE4_TEST_SECRET_KEY"));
        let masked = mask_secret_preview(secret);
        assert!(!masked.contains(secret));
        assert!(masked.contains("9876"));
        assert!(masked.contains("len=24"));
    }

    #[test]
    fn test_raw_yaml_redacted_merge_preserves_secret() {
        let original: YamlValue = serde_yaml::from_str(
            "model:\n  provider: openrouter\n  api_key: sk-real-inline-1234\ndisplay:\n  compact: false\n",
        )
        .unwrap();
        let mut submitted: YamlValue = serde_yaml::from_str(
            "model:\n  provider: openrouter\n  api_key: \"<REDACTED>\"\ndisplay:\n  compact: true\n",
        )
        .unwrap();
        let merged = merge_redacted_secrets(&mut submitted, Some(&original), "").unwrap();
        assert!(merged);
        assert_eq!(
            submitted["model"]["api_key"].as_str(),
            Some("sk-real-inline-1234")
        );
        assert_eq!(submitted["display"]["compact"].as_bool(), Some(true));

        let mut bogus: YamlValue = serde_yaml::from_str("new_secret_key: \"<REDACTED>\"\n").unwrap();
        assert!(merge_redacted_secrets(&mut bogus, Some(&original), "").is_err());
    }

    #[test]
    fn test_patch_delegation_yaml_appends_and_updates_preserving_comments() {
        let base = "# Keep this comment\nmodel:\n  default: nvidia/nemotron-3.5-super-vl:free\n";
        let added = patch_delegation_yaml_preserving_comments(base, 3, 1).unwrap();
        assert!(added.contains("# Keep this comment"));
        let parsed_added: YamlValue = serde_yaml::from_str(&added).unwrap();
        assert_eq!(parsed_added["delegation"]["max_concurrent_children"].as_u64(), Some(3));
        assert_eq!(parsed_added["delegation"]["max_spawn_depth"].as_u64(), Some(1));

        let updated = patch_delegation_yaml_preserving_comments(&added, 2, 1).unwrap();
        let parsed_updated: YamlValue = serde_yaml::from_str(&updated).unwrap();
        assert_eq!(parsed_updated["delegation"]["max_concurrent_children"].as_u64(), Some(2));
        assert_eq!(parsed_updated["delegation"]["max_spawn_depth"].as_u64(), Some(1));

        let empty_map = "delegation: {}\nother: 1\n";
        let fixed_empty = patch_delegation_yaml_preserving_comments(empty_map, 3, 1).unwrap();
        let parsed_empty: YamlValue = serde_yaml::from_str(&fixed_empty).unwrap();
        assert_eq!(parsed_empty["delegation"]["max_concurrent_children"].as_u64(), Some(3));
        assert_eq!(parsed_empty["delegation"]["max_spawn_depth"].as_u64(), Some(1));
        assert_eq!(parsed_empty["other"].as_u64(), Some(1));
    }
}
