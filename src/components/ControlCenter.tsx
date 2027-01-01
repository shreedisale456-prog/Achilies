import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { APPROVED_FREE_TEXT_MODELS, isFreeOrLocalModel } from "../constants/models";
import { BridgeStatus, RemoteStatusView, SupervisorStatusView } from "../types";
import { generateQrMatrix } from "../utils/qrSvg";
import { MarkdownRenderer } from "./MarkdownRenderer";

export type ControlSection =
  | "models"
  | "secrets"
  | "mcp"
  | "skills"
  | "memory"
  | "gateway"
  | "supervisor"
  | "remote"
  | "raw";

interface EnvEntryView {
  key: string;
  sensitive: boolean;
  is_set: boolean;
  masked_preview: string;
  value_if_non_sensitive: string | null;
}

interface McpServerEntry {
  name: string;
  transport: string;
  command: string | null;
  args: string[];
  url: string | null;
  enabled: boolean;
  env_keys: string[];
}

interface SkillItem {
  name: string;
  category: string;
  rel_path: string;
  enabled: boolean;
}

interface PluginItem {
  name: string;
  path: string;
}

interface ControlCenterProps {
  initialSection: ControlSection;
  status: BridgeStatus | null;
  freeModelsOnly: boolean;
  onFreeModelsOnlyChange: (enabled: boolean) => void;
  onOpenDiagnostics: () => void;
  onOpenShortcuts: () => void;
  onBack: () => void;
  onConfigUpdated: () => void;
}

export function ControlCenter({
  initialSection,
  status,
  freeModelsOnly,
  onFreeModelsOnlyChange,
  onOpenDiagnostics,
  onOpenShortcuts,
  onBack,
  onConfigUpdated,
}: ControlCenterProps) {
  const [section, setSection] = useState<ControlSection>(initialSection);
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const [configValid, setConfigValid] = useState<boolean | null>(null);

  // Models & Config
  const [modelName, setModelName] = useState("");
  const [providerName, setProviderName] = useState("openrouter");
  const [baseUrl, setBaseUrl] = useState("");
  const [fallbackList, setFallbackList] = useState("");

  // Secrets Vault
  const [envEntries, setEnvEntries] = useState<EnvEntryView[]>([]);
  const [editingEnvKey, setEditingEnvKey] = useState<string | null>(null);
  const [envSecretInput, setEnvSecretInput] = useState("");
  const [newEnvKey, setNewEnvKey] = useState("");
  const [newEnvVal, setNewEnvVal] = useState("");

  // MCP
  const [mcpServers, setMcpServers] = useState<McpServerEntry[]>([]);
  const [selectedMcp, setSelectedMcp] = useState<McpServerEntry | null>(null);
  const [mcpFormName, setMcpFormName] = useState("");
  const [mcpFormTransport, setMcpFormTransport] = useState<"stdio" | "http">("stdio");
  const [mcpFormCmd, setMcpFormCmd] = useState("");
  const [mcpFormArgs, setMcpFormArgs] = useState("");
  const [mcpFormUrl, setMcpFormUrl] = useState("");

  // Skills & Plugins
  const [categories, setCategories] = useState<string[]>([]);
  const [skills, setSkills] = useState<SkillItem[]>([]);
  const [plugins, setPlugins] = useState<PluginItem[]>([]);
  const [skillFilter, setSkillFilter] = useState("");
  const [selectedCategory, setSelectedCategory] = useState<string>("all");
  const [selectedSkill, setSelectedSkill] = useState<SkillItem | null>(null);
  const [skillDoc, setSkillDoc] = useState<string>("");

  // Memory
  const [memTab, setMemTab] = useState<"memory" | "user" | "soul">("memory");
  const [memData, setMemData] = useState<{
    soul: { exists: boolean; content: string };
    memory: { exists: boolean; content: string };
    user: { exists: boolean; content: string };
  } | null>(null);
  const [memDraft, setMemDraft] = useState("");
  const [memDirty, setMemDirty] = useState(false);

  // Gateway & Cron
  const [gwCron, setGwCron] = useState<{
    gateway_status: string;
    gateway_running: boolean;
    cron_list_text: string;
    cron_jobs: unknown;
  } | null>(null);
  const [cronName, setCronName] = useState("");
  const [cronSched, setCronSched] = useState("0 * * * *");
  const [cronPrompt, setCronPrompt] = useState("");

  // Raw config.yaml
  const [rawYaml, setRawYaml] = useState("");
  const [rawYamlPath, setRawYamlPath] = useState("");

  // AG Supervisor Bridge
  const [supState, setSupState] = useState<SupervisorStatusView | null>(null);
  const [supPolicy, setSupPolicy] = useState<string>("ask_user");
  const [supMaxTurns, setSupMaxTurns] = useState<number>(15);
  const [supMaxWorkers, setSupMaxWorkers] = useState<number>(3);
  const [supSpawnDepth, setSupSpawnDepth] = useState<number>(1);
  const [mcpSnippet, setMcpSnippet] = useState<string>("");

  // Remote Mobile Bridge
  const [remoteState, setRemoteState] = useState<RemoteStatusView | null>(null);
  const [remoteHost, setRemoteHost] = useState<string>("");
  const [remotePortInput, setRemotePortInput] = useState<string>("47622");
  const [pairingJson, setPairingJson] = useState<string>("");
  const [remoteBusy, setRemoteBusy] = useState(false);

  useEffect(() => {
    setSection(initialSection);
  }, [initialSection]);

  const notify = (ok: boolean, text: string) => {
    setBanner({ ok, text });
  };

  const loadConfigSummary = useCallback(async () => {
    try {
      const res = await invoke<{ config: Record<string, unknown> }>("get_config_summary");
      const m = (res.config?.model ?? {}) as Record<string, unknown>;
      setModelName(String(m.default ?? m.model ?? ""));
      setProviderName(String(m.provider ?? "auto"));
      setBaseUrl(String(m.base_url ?? ""));
      const fb = res.config?.fallback_providers;
      setFallbackList(Array.isArray(fb) ? JSON.stringify(fb) : "");
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadEnv = useCallback(async () => {
    try {
      const list = await invoke<EnvEntryView[]>("list_env_entries");
      setEnvEntries(list);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadMcp = useCallback(async () => {
    try {
      const list = await invoke<McpServerEntry[]>("list_mcp_servers");
      setMcpServers(list);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadSkills = useCallback(async () => {
    try {
      const res = await invoke<{
        categories: string[];
        skills: SkillItem[];
        plugins: PluginItem[];
      }>("list_skills_and_plugins");
      setCategories(res.categories ?? []);
      setSkills(res.skills ?? []);
      setPlugins(res.plugins ?? []);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadMemory = useCallback(async () => {
    try {
      const res = await invoke<{
        soul: { exists: boolean; content: string };
        memory: { exists: boolean; content: string };
        user: { exists: boolean; content: string };
      }>("read_memory_files");
      setMemData(res);
      setMemDraft(res[memTab].content);
      setMemDirty(false);
    } catch (e) {
      notify(false, String(e));
    }
  }, [memTab]);

  const loadGwCron = useCallback(async () => {
    try {
      const res = await invoke<{
        gateway_status: string;
        gateway_running: boolean;
        cron_list_text: string;
        cron_jobs: unknown;
      }>("get_gateway_and_cron_status");
      setGwCron(res);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadRawYaml = useCallback(async () => {
    try {
      const res = await invoke<{ path: string; content: string }>("get_raw_config_yaml");
      setRawYamlPath(res.path);
      setRawYaml(res.content);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadSupervisor = useCallback(async () => {
    try {
      const [st, snip, limits] = await Promise.all([
        invoke<SupervisorStatusView>("get_supervisor_state"),
        invoke<string>("get_ag_mcp_config_snippet"),
        invoke<{ max_concurrent_children: number; max_spawn_depth: number }>(
          "get_delegation_limits"
        ),
      ]);
      setSupState(st);
      setSupPolicy(st.approval_policy);
      setSupMaxTurns(st.max_turns_per_session);
      setSupMaxWorkers(limits.max_concurrent_children ?? 3);
      setSupSpawnDepth(limits.max_spawn_depth ?? 1);
      setMcpSnippet(snip);
    } catch (e) {
      notify(false, String(e));
    }
  }, []);

  const loadRemote = useCallback(async (hostOverride?: string) => {
    try {
      const st = await invoke<RemoteStatusView>("get_remote_status");
      setRemoteState(st);
      setRemotePortInput(String(st.configured_port || 47622));
      const chosenHost = hostOverride || remoteHost || st.primary_host || "127.0.0.1";
      if (!remoteHost && chosenHost) {
        setRemoteHost(chosenHost);
      }
      const payload = await invoke<Record<string, unknown>>("get_remote_pairing_payload", {
        host: chosenHost,
      });
      setPairingJson(JSON.stringify(payload));
    } catch (e) {
      notify(false, String(e));
    }
  }, [remoteHost]);

  useEffect(() => {
    if (section === "models") {
      loadConfigSummary();
      loadEnv();
    } else if (section === "secrets") loadEnv();
    else if (section === "mcp") loadMcp();
    else if (section === "skills") loadSkills();
    else if (section === "memory") loadMemory();
    else if (section === "gateway") loadGwCron();
    else if (section === "supervisor") loadSupervisor();
    else if (section === "remote") loadRemote();
    else if (section === "raw") loadRawYaml();
  }, [
    section,
    loadConfigSummary,
    loadEnv,
    loadMcp,
    loadSkills,
    loadMemory,
    loadGwCron,
    loadSupervisor,
    loadRemote,
    loadRawYaml,
  ]);

  useEffect(() => {
    if (section !== "remote") return;
    const unlistenPromise = listen<RemoteStatusView>("remote://status", (ev) => {
      setRemoteState(ev.payload);
    });
    return () => {
      unlistenPromise.then((fn) => fn());
    };
  }, [section]);

  const qrMatrix = useMemo(() => {
    if (!pairingJson) return null;
    try {
      return generateQrMatrix(pairingJson);
    } catch {
      return null;
    }
  }, [pairingJson]);

  const filteredSkills = useMemo(() => {
    const q = skillFilter.trim().toLowerCase();
    return skills.filter((s) => {
      if (selectedCategory !== "all" && s.category !== selectedCategory) return false;
      if (q && !s.name.toLowerCase().includes(q) && !s.category.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [skills, skillFilter, selectedCategory]);

  const handleSaveProviderModel = async () => {
    const trimmedModel = modelName.trim();
    const provLow = (providerName.trim() || "auto").toLowerCase();
    const localProv = ["custom", "ollama", "lmstudio", "vllm", "llamacpp", "local", "whisper"].includes(provLow);
    if (freeModelsOnly && !localProv && trimmedModel && !isFreeOrLocalModel(trimmedModel)) {
      notify(false, `Blocked by Free-Only Model Policy: '${trimmedModel}' is not a :free or local model.`);
      return;
    }
    try {
      const modelPatch: Record<string, unknown> = {
        default: trimmedModel,
        provider: providerName.trim() || "auto",
        base_url: baseUrl.trim() ? baseUrl.trim() : null,
      };
      const patch: Record<string, unknown> = { model: modelPatch };
      if (fallbackList.trim()) {
        patch.fallback_providers = JSON.parse(fallbackList);
      }
      const res = await invoke<{ check_ok: boolean; backup_path?: string }>(
        "update_config_patch",
        { patch }
      );
      setConfigValid(res.check_ok);
      onConfigUpdated();
      notify(true, `Saved model/provider config (backup: ${res.backup_path ?? "created"}).`);
    } catch (e) {
      notify(false, String(e));
    }
  };

  const handleRunConfigCheck = async () => {
    try {
      const res = await invoke<{ ok: boolean; output: string }>("validate_config_cli");
      setConfigValid(res.ok);
      notify(res.ok, res.ok ? "hermes config check passed." : res.output.slice(0, 220));
    } catch (e) {
      notify(false, String(e));
    }
  };

  const navItems: Array<{ id: ControlSection; label: string }> = [
    { id: "models", label: "Models & Providers" },
    { id: "secrets", label: "Secrets & .env Vault" },
    { id: "mcp", label: "MCP Servers" },
    { id: "skills", label: "Skills & Plugins" },
    { id: "memory", label: "Persistent Memory" },
    { id: "gateway", label: "Gateways & Cron" },
    { id: "supervisor", label: "AG Supervisor Bridge" },
    { id: "remote", label: "Remote Mobile" },
    { id: "raw", label: "Raw config.yaml" },
  ];

  return (
    <div className="cc-root" data-testid="control-center">
      <header className="header-bar">
        <div className="header-group">
          <button type="button" className="btn-ghost" onClick={onBack} data-testid="back-to-workbench">
            ← Back to Workbench
          </button>
          <span className="cc-eyebrow">VISUAL CONTROL CENTER</span>
        </div>
        <div className="header-group">
          <span className={`pill ${configValid === false ? "" : "pill-conn-ok"}`}>
            <span
              className={`dot ${
                configValid === false ? "dot-warn" : status?.runtime_ok ? "dot-ok" : "dot-warn"
              }`}
            />
            {configValid === true
              ? "Config Valid"
              : configValid === false
              ? "Check Warnings"
              : status?.runtime_ok
              ? "Config Valid"
              : "Auth Unset"}
          </span>
          <button type="button" className="btn-outline-sm" onClick={handleRunConfigCheck}>
            Validate Config
          </button>
        </div>
      </header>

      {banner && (
        <div className={banner.ok ? "toast-banner" : "notice-banner"}>
          <span>{banner.text}</span>
          <button type="button" className="btn-xs" onClick={() => setBanner(null)}>
            ×
          </button>
        </div>
      )}

      <div className="cc-body">
        <aside className="cc-nav">
          <div className="cc-nav-label">SETTINGS</div>
          {navItems.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`cc-nav-btn ${section === item.id ? "cc-nav-active" : ""}`}
              onClick={() => setSection(item.id)}
            >
              {item.label}
            </button>
          ))}
          <div className="cc-nav-spacer" />
          <div className="cc-nav-footer">
            <button type="button" className="cc-nav-sub-btn" onClick={onOpenDiagnostics}>
              Diagnostics (Ctrl+Shift+D)
            </button>
            <button type="button" className="cc-nav-sub-btn" onClick={onOpenShortcuts}>
              Shortcuts (Ctrl+/)
            </button>
          </div>
        </aside>

        <section className="cc-main">
          {section === "models" && (
            <div className="cc-pane">
              <h2 className="cc-h2">Models & Providers</h2>
              <p className="cc-sub">Configure model routing and credentials for this workspace.</p>
              <div className="cc-card-grid-3">
                {[
                  { id: "openrouter", label: "OpenRouter", desc: "Unified routing · Free :free tier", key: "OPENROUTER_API_KEY" },
                  { id: "anthropic", label: "Anthropic", desc: "Direct API · low-latency tools", key: "ANTHROPIC_API_KEY" },
                  { id: "custom", label: "Local", desc: "Ollama / Whisper local runtime", key: "OPENAI_BASE_URL" },
                ].map((p) => {
                  const envMatch = envEntries.find((e) => e.key === p.key);
                  const connected = Boolean(envMatch?.is_set);
                  return (
                    <div
                      key={p.id}
                      className={`cc-provider-card ${
                        providerName === p.id ? "cc-provider-active" : ""
                      }`}
                      onClick={() => setProviderName(p.id)}
                    >
                      <div className="cc-provider-head">
                        <span className="cc-provider-title">{p.label}</span>
                        <span className={connected ? "cc-badge-conn" : "cc-badge-avail"}>
                          {connected ? "CONNECTED" : "AVAILABLE"}
                        </span>
                      </div>
                      <div className="cc-provider-desc">{p.desc}</div>
                      <div className="cc-provider-keybox">
                        {connected ? envMatch?.masked_preview : `${p.key} (<UNSET>)`}
                      </div>
                      <div className="cc-provider-foot">
                        {providerName === p.id ? "DEFAULT ROUTE · PRIORITY 1" : "AVAILABLE · PRIORITY 2"}
                      </div>
                    </div>
                  );
                })}
              </div>

              <div className="cc-policy-bar">
                <div className="cc-policy-info">
                  <span className={`pill ${freeModelsOnly ? "pill-conn-ok" : "pill-warn"}`}>
                    {freeModelsOnly ? "Free-Only Mode: LOCKED ON" : "Free-Only Mode: UNLOCKED"}
                  </span>
                  <span className="cc-policy-desc">
                    {freeModelsOnly
                      ? "Blocks all paid cloud models in UI and AG Supervisor MCP (403 Forbidden)."
                      : "Warning: Paid model endpoints are currently permitted."}
                  </span>
                </div>
                <button
                  type="button"
                  className="btn-outline-sm"
                  data-testid="free-only-toggle"
                  onClick={async () => {
                    const next = await invoke<boolean>("set_free_models_only", {
                      enabled: !freeModelsOnly,
                    });
                    onFreeModelsOnlyChange(next);
                    notify(true, next ? "Free-Only Mode locked ON." : "Free-Only Mode unlocked.");
                  }}
                >
                  {freeModelsOnly ? "Unlock Policy" : "Lock Free-Only"}
                </button>
              </div>

              <div className="cc-form-card" style={{ marginBottom: 16 }}>
                <div className="cc-field">
                  <label>Approved Free Text Models (Quick Select)</label>
                  <div className="cc-chip-grid">
                    {APPROVED_FREE_TEXT_MODELS.map((m) => (
                      <button
                        key={m.id}
                        type="button"
                        className={`cc-model-chip ${modelName === m.id ? "cc-model-chip-active" : ""}`}
                        onClick={() => {
                          setProviderName("openrouter");
                          setModelName(m.id);
                        }}
                      >
                        {m.label}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="cc-row-2">
                  <div className="cc-field">
                    <label>Active Provider</label>
                    <input
                      className="sidebar-search"
                      value={providerName}
                      onChange={(e) => setProviderName(e.target.value)}
                    />
                  </div>
                  <div className="cc-field">
                    <label>Default Model</label>
                    <input
                      className="sidebar-search"
                      value={modelName}
                      onChange={(e) => setModelName(e.target.value)}
                    />
                  </div>
                </div>
                <div className="cc-field">
                  <label>Custom Base URL (Optional — Ollama / vLLM / Proxy)</label>
                  <input
                    className="sidebar-search"
                    placeholder="http://localhost:11434/v1"
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                  />
                </div>
                <div className="cc-field">
                  <label>Fallback Providers JSON (Optional)</label>
                  <input
                    className="sidebar-search"
                    placeholder='[{"provider":"openrouter","model":"..."}]'
                    value={fallbackList}
                    onChange={(e) => setFallbackList(e.target.value)}
                  />
                </div>
                <div className="btn-row">
                  <button type="button" className="btn-primary-sm" onClick={handleSaveProviderModel}>
                    Save Provider & Model
                  </button>
                  <button type="button" className="btn-outline-sm" onClick={() => setSection("secrets")}>
                    Manage Secrets Vault →
                  </button>
                </div>
              </div>

              <div className="cc-secrets-summary">
                <div className="cc-secrets-summary-head">
                  <span className="cc-eyebrow">.env / WORKSPACE SECRETS</span>
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={() => setSection("secrets")}
                  >
                    + Add secret
                  </button>
                </div>
                <div className="cc-secrets-rows">
                  {[...envEntries]
                    .sort((a, b) => Number(b.sensitive) - Number(a.sensitive) || Number(b.is_set) - Number(a.is_set))
                    .slice(0, 6)
                    .map((ent) => (
                    <div key={ent.key} className="cc-secret-chip-row">
                      <code className="cc-secret-key">{ent.key}</code>
                      {ent.sensitive ? (
                        <span className={ent.is_set ? "cc-mask-chip" : "pill-warn"}>
                          {ent.is_set ? ent.masked_preview : "<UNSET>"}
                        </span>
                      ) : (
                        <span className="cc-nonsec-val">{ent.value_if_non_sensitive ?? ""}</span>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}

          {section === "secrets" && (
            <div className="cc-pane">
              <h2 className="cc-h2">Secrets & .env Vault (Write-Only / Masked Readback)</h2>
              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="btn-row">
                  <input
                    className="sidebar-search"
                    style={{ width: 220 }}
                    placeholder="NEW_KEY_NAME"
                    value={newEnvKey}
                    onChange={(e) => setNewEnvKey(e.target.value)}
                  />
                  <input
                    className="sidebar-search"
                    style={{ flex: 1 }}
                    type="password"
                    placeholder="Secret or config value"
                    value={newEnvVal}
                    onChange={(e) => setNewEnvVal(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={async () => {
                      if (!newEnvKey.trim()) return;
                      try {
                        await invoke("set_env_entry", {
                          key: newEnvKey.trim(),
                          value: newEnvVal,
                        });
                        setNewEnvKey("");
                        setNewEnvVal("");
                        await loadEnv();
                        onConfigUpdated();
                        notify(true, "Saved .env entry atomically.");
                      } catch (e) {
                        notify(false, String(e));
                      }
                    }}
                  >
                    Set Key
                  </button>
                </div>
              </div>

              <div className="cc-table-wrap">
                <table className="cc-table">
                  <thead>
                    <tr>
                      <th>Variable</th>
                      <th>Type</th>
                      <th>Status / Masked Value</th>
                      <th>Actions</th>
                    </tr>
                  </thead>
                  <tbody>
                    {envEntries.map((ent) => (
                      <tr key={ent.key}>
                        <td>
                          <code>{ent.key}</code>
                        </td>
                        <td>{ent.sensitive ? "Secret" : "Config"}</td>
                        <td>
                          {editingEnvKey === ent.key ? (
                            <div className="btn-row">
                              <input
                                autoFocus
                                type={ent.sensitive ? "password" : "text"}
                                className="sidebar-search"
                                style={{ width: 200 }}
                                placeholder="Enter new value..."
                                value={envSecretInput}
                                onChange={(e) => setEnvSecretInput(e.target.value)}
                              />
                              <button
                                type="button"
                                className="btn-primary-sm"
                                onClick={async () => {
                                  await invoke("set_env_entry", {
                                    key: ent.key,
                                    value: envSecretInput,
                                  });
                                  setEnvSecretInput("");
                                  setEditingEnvKey(null);
                                  await loadEnv();
                                  onConfigUpdated();
                                  notify(true, `Updated ${ent.key}.`);
                                }}
                              >
                                Save
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  setEnvSecretInput("");
                                  setEditingEnvKey(null);
                                }}
                              >
                                Cancel
                              </button>
                            </div>
                          ) : (
                            <span className={ent.is_set ? "pill-ok" : "pill-warn"}>
                              {ent.masked_preview}
                            </span>
                          )}
                        </td>
                        <td>
                          <div className="btn-row">
                            <button
                              type="button"
                              className="btn-xs"
                              onClick={() => {
                                setEditingEnvKey(ent.key);
                                setEnvSecretInput(ent.value_if_non_sensitive ?? "");
                              }}
                            >
                              {ent.is_set ? "Rotate" : "Set"}
                            </button>
                            {ent.is_set && (
                              <button
                                type="button"
                                className="btn-danger-xs"
                                onClick={async () => {
                                  await invoke("unset_env_entry", { key: ent.key });
                                  await loadEnv();
                                  onConfigUpdated();
                                  notify(true, `Unset ${ent.key}.`);
                                }}
                              >
                                Unset
                              </button>
                            )}
                          </div>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {section === "mcp" && (
            <div className="cc-pane">
              <h2 className="cc-h2">MCP Servers</h2>
              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="btn-row">
                  <input
                    className="sidebar-search"
                    style={{ width: 150 }}
                    placeholder="Server name"
                    value={mcpFormName}
                    onChange={(e) => setMcpFormName(e.target.value)}
                  />
                  <select
                    className="model-select"
                    value={mcpFormTransport}
                    onChange={(e) => setMcpFormTransport(e.target.value as "stdio" | "http")}
                  >
                    <option value="stdio">stdio</option>
                    <option value="http">http/sse</option>
                  </select>
                  {mcpFormTransport === "stdio" ? (
                    <>
                      <input
                        className="sidebar-search"
                        style={{ width: 140 }}
                        placeholder="command (e.g. npx)"
                        value={mcpFormCmd}
                        onChange={(e) => setMcpFormCmd(e.target.value)}
                      />
                      <input
                        className="sidebar-search"
                        style={{ flex: 1 }}
                        placeholder="args space-separated"
                        value={mcpFormArgs}
                        onChange={(e) => setMcpFormArgs(e.target.value)}
                      />
                    </>
                  ) : (
                    <input
                      className="sidebar-search"
                      style={{ flex: 1 }}
                      placeholder="https://mcp.example.com/sse"
                      value={mcpFormUrl}
                      onChange={(e) => setMcpFormUrl(e.target.value)}
                    />
                  )}
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={async () => {
                      try {
                        await invoke("upsert_mcp_server", {
                          name: mcpFormName,
                          transport: mcpFormTransport,
                          command: mcpFormTransport === "stdio" ? mcpFormCmd : null,
                          args:
                            mcpFormTransport === "stdio"
                              ? mcpFormArgs.split(/\s+/).filter(Boolean)
                              : null,
                          url: mcpFormTransport === "http" ? mcpFormUrl : null,
                          enabled: true,
                        });
                        setMcpFormName("");
                        setMcpFormCmd("");
                        setMcpFormArgs("");
                        setMcpFormUrl("");
                        await loadMcp();
                        notify(true, "Saved MCP server.");
                      } catch (e) {
                        notify(false, String(e));
                      }
                    }}
                  >
                    + Add MCP Server
                  </button>
                </div>
              </div>

              <div className="cc-split">
                <div className="cc-list-col">
                  {mcpServers.length === 0 ? (
                    <div className="rail-placeholder">No MCP servers configured.</div>
                  ) : (
                    mcpServers.map((srv) => (
                      <div
                        key={srv.name}
                        className={`cc-list-row ${
                          selectedMcp?.name === srv.name ? "cc-list-row-active" : ""
                        }`}
                        onClick={() => setSelectedMcp(srv)}
                      >
                        <div>
                          <strong>{srv.name}</strong>{" "}
                          <span className="pill-neutral">{srv.transport}</span>
                        </div>
                        <div className="btn-row" onClick={(e) => e.stopPropagation()}>
                          <button
                            type="button"
                            className="btn-xs"
                            onClick={async () => {
                              await invoke("upsert_mcp_server", {
                                name: srv.name,
                                transport: srv.transport,
                                command: srv.command,
                                args: srv.args,
                                url: srv.url,
                                enabled: !srv.enabled,
                              });
                              await loadMcp();
                            }}
                          >
                            {srv.enabled ? "Enabled" : "Disabled"}
                          </button>
                          <button
                            type="button"
                            className="btn-danger-xs"
                            onClick={async () => {
                              await invoke("remove_mcp_server", { name: srv.name });
                              if (selectedMcp?.name === srv.name) setSelectedMcp(null);
                              await loadMcp();
                            }}
                          >
                            Remove
                          </button>
                        </div>
                      </div>
                    ))
                  )}
                </div>
                <div className="cc-detail-col">
                  {selectedMcp ? (
                    <pre className="json-box">{JSON.stringify(selectedMcp, null, 2)}</pre>
                  ) : (
                    <div className="rail-placeholder">Select an MCP server to inspect details.</div>
                  )}
                </div>
              </div>
            </div>
          )}

          {section === "skills" && (
            <div className="cc-pane">
              <h2 className="cc-h2">
                Skills ({skills.length} across {categories.length} categories) & Plugins ({plugins.length})
              </h2>
              <div className="btn-row" style={{ marginBottom: 10 }}>
                <input
                  className="sidebar-search"
                  style={{ width: 240 }}
                  placeholder="Filter skills..."
                  value={skillFilter}
                  onChange={(e) => setSkillFilter(e.target.value)}
                />
                <select
                  className="model-select"
                  value={selectedCategory}
                  onChange={(e) => setSelectedCategory(e.target.value)}
                >
                  <option value="all">All Categories ({categories.length})</option>
                  {categories.map((c) => (
                    <option key={c} value={c}>
                      {c}
                    </option>
                  ))}
                </select>
              </div>

              <div className="cc-split">
                <div className="cc-list-col">
                  {filteredSkills.map((sk) => (
                    <div
                      key={sk.rel_path}
                      className={`cc-list-row ${
                        selectedSkill?.rel_path === sk.rel_path ? "cc-list-row-active" : ""
                      }`}
                      onClick={async () => {
                        setSelectedSkill(sk);
                        const doc = await invoke<string>("read_skill_doc", {
                          relPath: sk.rel_path,
                        });
                        setSkillDoc(doc);
                      }}
                    >
                      <div>
                        <strong>{sk.name}</strong>{" "}
                        <span className="pill-neutral">{sk.category}</span>
                      </div>
                      <button
                        type="button"
                        className="btn-xs"
                        onClick={async (e) => {
                          e.stopPropagation();
                          await invoke("toggle_skill", {
                            skillName: sk.name,
                            enabled: !sk.enabled,
                          });
                          await loadSkills();
                        }}
                      >
                        {sk.enabled ? "Enabled" : "Disabled"}
                      </button>
                    </div>
                  ))}
                </div>
                <div className="cc-detail-col">
                  {selectedSkill ? (
                    <div className="md-preview-scroll">
                      <MarkdownRenderer content={skillDoc} />
                    </div>
                  ) : (
                    <div className="rail-placeholder">
                      Click any skill to inspect its SKILL.md. Installed plugins:{" "}
                      {plugins.map((p) => p.name).join(", ") || "none"}.
                    </div>
                  )}
                </div>
              </div>
            </div>
          )}

          {section === "memory" && (
            <div className="cc-pane">
              <h2 className="cc-h2">Persistent Memory & Persona</h2>
              <div className="btn-row" style={{ marginBottom: 10 }}>
                {(["memory", "user", "soul"] as const).map((t) => (
                  <button
                    key={t}
                    type="button"
                    className={memTab === t ? "btn-primary-sm" : ""}
                    onClick={() => {
                      setMemTab(t);
                      setMemDraft(memData ? memData[t].content : "");
                      setMemDirty(false);
                    }}
                  >
                    {t === "memory" ? "MEMORY.md" : t === "user" ? "USER.md" : "SOUL.md"}
                    {memTab === t && memDirty ? " •" : ""}
                  </button>
                ))}
                <button
                  type="button"
                  className="btn-primary-sm"
                  onClick={async () => {
                    try {
                      const path = await invoke<string>("save_memory_file", {
                        which: memTab,
                        content: memDraft,
                      });
                      setMemDirty(false);
                      await loadMemory();
                      notify(true, `Saved ${path}`);
                    } catch (e) {
                      notify(false, String(e));
                    }
                  }}
                >
                  Save File
                </button>
              </div>
              <textarea
                className="cc-editor-area"
                value={memDraft}
                onChange={(e) => {
                  setMemDraft(e.target.value);
                  setMemDirty(true);
                }}
              />
            </div>
          )}

          {section === "gateway" && (
            <div className="cc-pane">
              <h2 className="cc-h2">Gateways & Scheduled Cron Jobs</h2>
              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="tool-section-label">Gateway Status</div>
                <pre className="json-box">{gwCron?.gateway_status ?? "Loading..."}</pre>
              </div>

              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="tool-section-label">Create Cron Job</div>
                <div className="btn-row">
                  <input
                    className="sidebar-search"
                    style={{ width: 140 }}
                    placeholder="Job name"
                    value={cronName}
                    onChange={(e) => setCronName(e.target.value)}
                  />
                  <input
                    className="sidebar-search"
                    style={{ width: 130 }}
                    placeholder="0 * * * *"
                    value={cronSched}
                    onChange={(e) => setCronSched(e.target.value)}
                  />
                  <input
                    className="sidebar-search"
                    style={{ flex: 1 }}
                    placeholder="Prompt to execute..."
                    value={cronPrompt}
                    onChange={(e) => setCronPrompt(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={async () => {
                      try {
                        const res = await invoke<{ ok: boolean; output: string }>(
                          "manage_cron_job",
                          {
                            action: "create",
                            name: cronName || "desktop-job",
                            schedule: cronSched,
                            prompt: cronPrompt,
                          }
                        );
                        notify(res.ok, res.output);
                        setCronName("");
                        setCronPrompt("");
                        await loadGwCron();
                      } catch (e) {
                        notify(false, String(e));
                      }
                    }}
                  >
                    + Add Job
                  </button>
                </div>
              </div>

              <div className="cc-form-card">
                <div className="tool-section-label">Scheduled Jobs (hermes cron list)</div>
                <pre className="json-box">{gwCron?.cron_list_text ?? "Loading..."}</pre>
              </div>
            </div>
          )}

          {section === "supervisor" && (
            <div className="cc-pane">
              <h2 className="cc-h2">AG Supervisor Bridge (Loopback MCP)</h2>
              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="kv-grid">
                  <span className="kv-key">Loopback Endpoint</span>
                  <span className="kv-val">{supState?.bind_addr ?? "127.0.0.1:..."}</span>
                  <span className="kv-key">Link Status</span>
                  <span className="kv-val">
                    {supState?.linked ? "Linked (active within 60s)" : "Standby"} ·{" "}
                    {supState?.human_takeover_paused ? "PAUSED (Human Takeover)" : "Armed"}
                  </span>
                  <span className="kv-key">Active Task / Turns</span>
                  <span className="kv-val">
                    {supState?.active_session_id ?? "None"} ({supState?.active_turns_used ?? 0} /{" "}
                    {supState?.max_turns_per_session ?? 15})
                  </span>
                </div>
              </div>

              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="cc-field">
                  <label>Approval Policy</label>
                  <select
                    className="model-select"
                    value={supPolicy}
                    onChange={(e) => setSupPolicy(e.target.value)}
                  >
                    <option value="ask_user">Ask Me (Safe Default)</option>
                    <option value="supervisor_decides">Allow AG Safe Workspace Approvals</option>
                  </select>
                </div>

                <div className="cc-field">
                  <label>Max Turns Per Session ({supMaxTurns})</label>
                  <input
                    type="range"
                    min={1}
                    max={50}
                    value={supMaxTurns}
                    onChange={(e) => setSupMaxTurns(Number(e.target.value))}
                  />
                </div>

                <div className="cc-field">
                  <label>
                    Max Parallel Workers ({supMaxWorkers} / 3 max · 8 GB RAM Cap · depth={supSpawnDepth})
                  </label>
                  <div className="btn-row">
                    <input
                      type="range"
                      min={1}
                      max={3}
                      style={{ flex: 1 }}
                      data-testid="sup-max-workers-slider"
                      value={supMaxWorkers}
                      onChange={(e) => setSupMaxWorkers(Number(e.target.value))}
                    />
                    <button
                      type="button"
                      className="btn-outline-sm"
                      onClick={async () => {
                        try {
                          const res = await invoke<{
                            max_concurrent_children: number;
                            max_spawn_depth: number;
                            check_ok: boolean;
                            backup_path?: string;
                          }>("set_delegation_limits", {
                            maxConcurrentChildren: supMaxWorkers,
                          });
                          setSupMaxWorkers(res.max_concurrent_children);
                          setSupSpawnDepth(res.max_spawn_depth);
                          setConfigValid(res.check_ok);
                          notify(
                            res.check_ok,
                            `Saved delegation.max_concurrent_children=${res.max_concurrent_children} to config.yaml (check=${res.check_ok ? "ok" : "warn"}).`
                          );
                        } catch (e) {
                          notify(false, String(e));
                        }
                      }}
                    >
                      Sync to config.yaml
                    </button>
                  </div>
                </div>

                <div className="truncation-banner">
                  <strong>Hard Rust Denylist (Never Overridable):</strong> Blocks destructive
                  commands (<code>rm -rf</code>, <code>format</code>, <code>diskpart</code>,{" "}
                  <code>del /s</code>, <code>rmdir /s</code>, <code>shutdown</code>,{" "}
                  <code>reg delete</code>), system paths (<code>C:\Windows</code>,{" "}
                  <code>C:\Program Files</code>), secrets (<code>.env</code>,{" "}
                  <code>auth.json</code>), and paths outside the active workspace.
                </div>

                <div className="btn-row">
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={async () => {
                      const updated = await invoke<SupervisorStatusView>("set_supervisor_policy", {
                        policy: supPolicy,
                        maxTurns: supMaxTurns,
                      });
                      setSupState(updated);
                      notify(true, "Updated Supervisor policy.");
                    }}
                  >
                    Save Policy
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      navigator.clipboard?.writeText(mcpSnippet);
                      notify(true, "Copied Antigravity MCP config (token-free).");
                    }}
                  >
                    Copy Antigravity MCP Config
                  </button>
                </div>
                <pre className="json-box">{mcpSnippet}</pre>
              </div>

              <div className="cc-form-card">
                <div className="tool-section-label">
                  Supervisor Audit Log ({supState?.audit_log?.length ?? 0} / 100)
                </div>
                <pre className="json-box">
                  {(supState?.audit_log ?? [])
                    .slice()
                    .reverse()
                    .map((a) => `[${a.timestamp}] ${a.action} (${a.outcome}): ${a.detail}`)
                    .join("\n") || "No supervisor actions recorded yet."}
                </pre>
              </div>
            </div>
          )}

          {section === "remote" && (
            <div className="cc-pane" data-testid="remote-mobile-section">
              <h2 className="cc-h2">Remote Mobile Bridge (Opt-In LAN / Tailscale)</h2>
              <div className="cc-form-card" style={{ marginBottom: 14 }}>
                <div className="remote-header-row">
                  <div>
                    <div className="tool-section-label" style={{ marginBottom: 4 }}>
                      REMOTE ACCESS LISTENER
                    </div>
                    <span
                      className={`pill ${remoteState?.enabled ? "pill-warn" : "pill-conn-ok"}`}
                      data-testid="remote-bind-badge"
                    >
                      <span
                        className={`dot ${remoteState?.enabled ? "dot-warn" : "dot-ok"}`}
                      />
                      {remoteState?.enabled
                        ? `Bound to ${remoteHost || remoteState.primary_host}:${remoteState.active_port ?? remoteState.configured_port} (LAN/Tailscale Only)`
                        : "OFF · Loopback Only (127.0.0.1:47621)"}
                    </span>
                  </div>
                  <div className="btn-row">
                    <span className="pill" data-testid="remote-ws-clients">
                      {remoteState?.ws_clients ?? 0} mobile client{(remoteState?.ws_clients ?? 0) === 1 ? "" : "s"} connected
                    </span>
                    <button
                      type="button"
                      disabled={remoteBusy}
                      data-testid="remote-access-toggle"
                      className={remoteState?.enabled ? "btn-danger-sm" : "btn-primary-sm"}
                      onClick={async () => {
                        setRemoteBusy(true);
                        try {
                          const next = await invoke<RemoteStatusView>("set_remote_enabled", {
                            enabled: !(remoteState?.enabled ?? false),
                          });
                          setRemoteState(next);
                          await loadRemote(remoteHost || next.primary_host);
                          notify(
                            true,
                            next.enabled
                              ? `Remote Mobile listener active on port ${next.active_port}.`
                              : "Remote Mobile listener disabled; all remote sockets closed."
                          );
                        } catch (e) {
                          notify(false, String(e));
                        } finally {
                          setRemoteBusy(false);
                        }
                      }}
                    >
                      {remoteState?.enabled ? "Disable Remote" : "Enable Remote Access"}
                    </button>
                  </div>
                </div>

                {remoteState?.last_error && (
                  <div className="notice-banner" style={{ marginTop: 10 }}>
                    <span>{remoteState.last_error}</span>
                  </div>
                )}

                <div className="kv-grid" style={{ marginTop: 12 }}>
                  <span className="kv-key">Reachable Host</span>
                  <div className="btn-row">
                    <select
                      className="model-select"
                      data-testid="remote-host-select"
                      value={remoteHost || remoteState?.primary_host || "127.0.0.1"}
                      onChange={async (e) => {
                        const h = e.target.value;
                        setRemoteHost(h);
                        await loadRemote(h);
                      }}
                    >
                      {(remoteState?.hosts ?? []).map((h) => (
                        <option key={h.ip} value={h.ip}>
                          {h.ip} ({h.kind.toUpperCase()} · {h.label})
                        </option>
                      ))}
                    </select>
                  </div>

                  <span className="kv-key">Remote Port</span>
                  <div className="btn-row">
                    <input
                      className="sidebar-search"
                      style={{ width: 110 }}
                      type="number"
                      min={1024}
                      max={65535}
                      value={remotePortInput}
                      onChange={(e) => setRemotePortInput(e.target.value)}
                    />
                    <button
                      type="button"
                      className="btn-outline-sm"
                      disabled={remoteBusy}
                      onClick={async () => {
                        const p = Number(remotePortInput);
                        if (!Number.isFinite(p) || p < 1024 || p > 65535) {
                          notify(false, "Port must be between 1024 and 65535.");
                          return;
                        }
                        setRemoteBusy(true);
                        try {
                          const st = await invoke<RemoteStatusView>("set_remote_port", { port: p });
                          setRemoteState(st);
                          await loadRemote(remoteHost || st.primary_host);
                          notify(true, `Remote port updated to ${st.configured_port}.`);
                        } catch (e) {
                          notify(false, String(e));
                        } finally {
                          setRemoteBusy(false);
                        }
                      }}
                    >
                      Apply Port
                    </button>
                  </div>

                  <span className="kv-key">Remote Token</span>
                  <div className="btn-row">
                    <code className="remote-masked-token" data-testid="remote-token-masked">
                      {remoteState?.token_masked ?? "••••••••"}
                    </code>
                    <button
                      type="button"
                      className="btn-outline-sm"
                      disabled={remoteBusy}
                      data-testid="remote-rotate-token"
                      onClick={async () => {
                        setRemoteBusy(true);
                        try {
                          const st = await invoke<RemoteStatusView>("rotate_remote_token");
                          setRemoteState(st);
                          await loadRemote(remoteHost || st.primary_host);
                          notify(
                            true,
                            "Rotated remote token. Previously paired mobile sessions have been disconnected."
                          );
                        } catch (e) {
                          notify(false, String(e));
                        } finally {
                          setRemoteBusy(false);
                        }
                      }}
                    >
                      Rotate Token
                    </button>
                    <button
                      type="button"
                      className="btn-outline-sm"
                      data-testid="remote-copy-pairing"
                      disabled={!pairingJson}
                      onClick={() => {
                        navigator.clipboard?.writeText(pairingJson);
                        notify(true, "Copied Pairing JSON to clipboard (keep confidential).");
                      }}
                    >
                      Copy Pairing JSON
                    </button>
                  </div>
                </div>
              </div>

              <div className="cc-form-card">
                <div className="tool-section-label" style={{ marginBottom: 8 }}>
                  QR PAIRING (100% OFFLINE LOCAL SVG · NO EXTERNAL API)
                </div>
                <div className="remote-qr-layout">
                  <div className="remote-qr-box" data-testid="remote-qr-container">
                    {qrMatrix ? (
                      <svg
                        data-testid="remote-pairing-qr"
                        width={200}
                        height={200}
                        viewBox={`-4 -4 ${qrMatrix.size + 8} ${qrMatrix.size + 8}`}
                        shapeRendering="crispEdges"
                        role="img"
                        aria-label="Hermes Remote Mobile Pairing QR Code"
                      >
                        <rect
                          x={-4}
                          y={-4}
                          width={qrMatrix.size + 8}
                          height={qrMatrix.size + 8}
                          fill="#FFFFFF"
                        />
                        {qrMatrix.modules.map((row, r) =>
                          row.map((dark, c) =>
                            dark ? (
                              <rect
                                key={`${r}-${c}`}
                                x={c}
                                y={r}
                                width={1}
                                height={1}
                                fill="#0B0B0B"
                              />
                            ) : null
                          )
                        )}
                      </svg>
                    ) : (
                      <div className="empty-sub">Generating QR matrix...</div>
                    )}
                  </div>
                  <div className="remote-qr-meta">
                    <div className="truncation-banner" style={{ marginTop: 0 }}>
                      <strong>Security Warning:</strong> This QR / Pairing JSON grants full session,
                      approval, and takeover control over your running Hermes Desktop instance. Only
                      pair devices you own on trusted LAN or Tailscale networks.
                    </div>
                    <div className="empty-sub" style={{ marginTop: 8 }}>
                      WebSocket authentication uses first-message JSON framing (<code>{`{"type":"auth"}`}</code>)
                      within 5s—tokens are never sent in URL query strings.
                    </div>
                    <div className="empty-sub" style={{ marginTop: 6 }}>
                      State file: <code>{remoteState?.config_path ?? ".runtime\\remote-config.json"}</code>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          )}

          {section === "raw" && (
            <div className="cc-pane">
              <h2 className="cc-h2">Raw config.yaml ({rawYamlPath})</h2>
              <div className="btn-row" style={{ marginBottom: 10 }}>
                <button type="button" onClick={handleRunConfigCheck}>
                  Validate (hermes config check)
                </button>
                <button
                  type="button"
                  className="btn-primary-sm"
                  onClick={async () => {
                    try {
                      const res = await invoke<{
                        backup_path?: string;
                        check_ok: boolean;
                        check_output: string;
                      }>("save_raw_config_yaml", { rawYaml });
                      setConfigValid(res.check_ok);
                      onConfigUpdated();
                      notify(
                        res.check_ok,
                        `Saved atomically (backup: ${res.backup_path ?? "created"}).`
                      );
                    } catch (e) {
                      notify(false, String(e));
                    }
                  }}
                >
                  Save & Backup
                </button>
              </div>
              <textarea
                className="cc-editor-area"
                value={rawYaml}
                onChange={(e) => setRawYaml(e.target.value)}
              />
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
