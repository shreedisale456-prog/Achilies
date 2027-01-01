import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import hljs from "highlight.js/lib/core";
import { ChatMessage, PreviewState, PreviewTab, SupervisorStatusView } from "../types";
import { IconCheck } from "./Icons";
import { MarkdownRenderer } from "./MarkdownRenderer";

interface PreviewRailProps {
  open: boolean;
  width: number;
  onWidthChange: (w: number) => void;
  onClose: () => void;
  preview: PreviewState;
  workspaceRoot: string;
  supervisorStatus?: SupervisorStatusView | null;
  liveMessages?: ChatMessage[];
  activeTitle?: string;
  isStreaming?: boolean;
  onTabChange: (tab: PreviewTab) => void;
  onWebUrlChange: (url: string) => void;
  onWebActiveChange: (active: boolean) => void;
}

function isAllowedLocalUrl(raw: string): boolean {
  try {
    const u = new URL(raw.trim());
    return (
      u.protocol === "http:" &&
      (u.hostname === "localhost" || u.hostname === "127.0.0.1")
    );
  } catch {
    return false;
  }
}

export const PreviewRail = React.memo(function PreviewRail({
  open,
  width,
  onWidthChange,
  onClose,
  preview,
  workspaceRoot,
  supervisorStatus,
  liveMessages = [],
  activeTitle = "Hermes Worker",
  isStreaming = false,
  onTabChange,
  onWebUrlChange,
  onWebActiveChange,
}: PreviewRailProps) {
  const [copied, setCopied] = useState(false);
  const [copiedPath, setCopiedPath] = useState(false);
  const [iframeKey, setIframeKey] = useState(0);
  const [urlError, setUrlError] = useState<string | null>(null);
  const [nowSec, setNowSec] = useState(() => Math.floor(Date.now() / 1000));
  const [stoppingWorkerId, setStoppingWorkerId] = useState<string | null>(null);

  const workers = supervisorStatus?.active_workers ?? [];
  const maxWorkers = supervisorStatus?.max_concurrent_workers ?? 3;
  const activeWorkerCount = useMemo(
    () => workers.filter((w) => w.status === "running").length,
    [workers]
  );

  useEffect(() => {
    if (!open || preview.tab !== "supervisor" || activeWorkerCount === 0) return;
    setNowSec(Math.floor(Date.now() / 1000));
    const t = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => window.clearInterval(t);
  }, [open, preview.tab, activeWorkerCount]);

  const file = preview.filePreview;

  const highlightedLines = useMemo(() => {
    if (!file || file.kind !== "text") return [];
    const lang = file.language_hint;
    let html = "";
    if (lang && hljs.getLanguage(lang)) {
      try {
        html = hljs.highlight(file.content, { language: lang }).value;
      } catch {
        html = "";
      }
    }
    if (html) {
      return html.split("\n");
    }
    return file.content
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .split("\n");
  }, [file]);

  const diffStats = useMemo(() => {
    const raw = preview.diffText || "";
    const lines = raw.split("\n");
    let added = 0;
    let removed = 0;
    const blocks: Array<{ kind: "add" | "del" | "hunk" | "ctx"; lines: string[] }> = [];
    for (const l of lines) {
      let kind: "add" | "del" | "hunk" | "ctx" = "ctx";
      if (l.startsWith("+") && !l.startsWith("+++")) {
        added++;
        kind = "add";
      } else if (l.startsWith("-") && !l.startsWith("---")) {
        removed++;
        kind = "del";
      } else if (l.startsWith("@@")) {
        kind = "hunk";
      }
      const last = blocks[blocks.length - 1];
      if (last && last.kind === kind) {
        last.lines.push(l);
      } else {
        blocks.push({ kind, lines: [l] });
      }
    }
    return { lines, blocks, added, removed };
  }, [preview.diffText]);

  const recentTools = useMemo(() => {
    const out: Array<{ name: string; context?: string; status: string }> = [];
    for (const m of liveMessages) {
      for (const t of m.toolCalls ?? []) {
        out.push({ name: t.name, context: t.context || t.filePath, status: t.status });
      }
    }
    return out;
  }, [liveMessages]);

  if (!open) return null;

  const startResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startW = width;
    const onMove = (ev: MouseEvent) => {
      const next = Math.max(280, Math.min(720, startW + (startX - ev.clientX)));
      onWidthChange(next);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const tabsList: PreviewTab[] = supervisorStatus?.linked || supervisorStatus?.active_session_id
    ? ["code", "diff", "markdown", "web", "supervisor"]
    : ["code", "diff", "markdown", "web"];

  const headerContextName =
    preview.tab === "diff"
      ? preview.diffPath || "Unified Diff"
      : preview.tab === "supervisor"
      ? "Supervisor Control"
      : file?.rel_path || "workspace";

  return (
    <aside className="rail-right-preview" style={{ width }}>
      <div className="splitter-handle" onMouseDown={startResize} title="Drag to resize" />

      <div className="rail-content-col">
        <div className="rail-top-strip">
          <div className="rail-top-row">
            <span className="rail-eyebrow">
              {preview.tab === "supervisor" ? "SUPERVISOR CONTROL" : "PREVIEW"}
              <span className="rail-eyebrow-sep">/</span>
              <span className="rail-eyebrow-file">{headerContextName}</span>
            </span>
            <button type="button" className="btn-xs" onClick={onClose} title="Close Preview (Ctrl+\)">
              ×
            </button>
          </div>
          <div className="rail-tabs-row">
            <div className="preview-tabs">
              {tabsList.map((t) => (
                <button
                  key={t}
                  type="button"
                  className={`preview-tab-btn ${preview.tab === t ? "preview-tab-active" : ""}`}
                  onClick={() => onTabChange(t)}
                >
                  {t === "code"
                    ? "Code"
                    : t === "diff"
                    ? "Diff"
                    : t === "markdown"
                    ? "Markdown"
                    : t === "supervisor"
                    ? "Supervisor"
                    : "Web"}
                </button>
              ))}
            </div>
            {preview.tab === "diff" && preview.diffText && (
              <span className="diff-summary-pill">
                <span className="diff-add-cnt">+{diffStats.added}</span>{" "}
                <span className="diff-del-cnt">-{diffStats.removed}</span>
              </span>
            )}
          </div>
        </div>

        <div className="preview-body">
          {preview.tab === "code" && (
            <>
              {!file ? (
                <div className="rail-placeholder">
                  Select a file in the Files browser or click "Open in Preview Rail" on a tool call.
                </div>
              ) : (
                <div className="code-viewer-wrap">
                  <div className="preview-subbar">
                    <span className="preview-breadcrumb" title={file.rel_path}>
                      {file.rel_path}
                    </span>
                    <div className="btn-row">
                      {file.kind === "text" && (
                        <button
                          type="button"
                          className="btn-xs"
                          onClick={() => {
                            navigator.clipboard?.writeText(file.content);
                            setCopied(true);
                            setTimeout(() => setCopied(false), 1200);
                          }}
                        >
                          {copied ? "Copied" : "Copy"}
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn-xs"
                        onClick={() => {
                          const full = `${workspaceRoot}\\${file.rel_path.replace(/\//g, "\\")}`;
                          navigator.clipboard?.writeText(full);
                          setCopiedPath(true);
                          setTimeout(() => setCopiedPath(false), 1200);
                        }}
                      >
                        {copiedPath ? "Copied" : "Path"}
                      </button>
                      <button
                        type="button"
                        className="btn-xs"
                        onClick={() => invoke("reveal_in_explorer", { relPath: file.rel_path })}
                      >
                        Explorer
                      </button>
                    </div>
                  </div>

                  {file.truncated && (
                    <div className="truncation-banner">
                      Preview capped at 256 KB ({file.total_lines_shown} lines shown of{" "}
                      {(file.total_bytes / 1024).toFixed(1)} KB total).
                    </div>
                  )}

                  {file.kind === "binary" ? (
                    <div className="rail-placeholder">{file.content}</div>
                  ) : file.kind === "image" ? (
                    <div className="image-preview-box">
                      <img src={file.content} alt={file.rel_path} className="preview-img" />
                      <div className="session-meta">
                        <span>{file.mime}</span>
                        <span>{(file.total_bytes / 1024).toFixed(1)} KB</span>
                      </div>
                    </div>
                  ) : (
                    <div className="line-code-frame">
                      <div className="line-code-scroll">
                        <table className="line-code-table">
                          <tbody>
                            {highlightedLines.map((lineHtml, idx) => (
                              <tr key={idx}>
                                <td className="line-num">{String(idx + 1).padStart(2, "0")}</td>
                                <td
                                  className="line-src"
                                  dangerouslySetInnerHTML={{ __html: lineHtml || " " }}
                                />
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    </div>
                  )}
                </div>
              )}
            </>
          )}

          {preview.tab === "diff" && (
            <div className="code-viewer-wrap">
              {!preview.diffText ? (
                <div className="rail-placeholder">
                  No diff loaded. Click "Inspect Diff" on an approval card or file edit tool call.
                </div>
              ) : (
                <>
                  <div className="preview-subbar">
                    <span className="preview-breadcrumb">{preview.diffPath || "Unified Diff"}</span>
                    <span className="diff-summary-pill">
                      <span className="diff-add-cnt">+{diffStats.added}</span>{" "}
                      <span className="diff-del-cnt">-{diffStats.removed}</span>
                    </span>
                  </div>
                  <div className="diff-blocks-scroll">
                    {diffStats.blocks.map((blk, bi) => (
                      <div key={bi} className={`diff-block diff-block-${blk.kind}`}>
                        {blk.lines.map((line, li) => (
                          <div key={li} className="diff-line">
                            {line || " "}
                          </div>
                        ))}
                      </div>
                    ))}
                  </div>
                </>
              )}
            </div>
          )}

          {preview.tab === "markdown" && (
            <div className="md-preview-scroll">
              {file && file.kind === "text" ? (
                <MarkdownRenderer content={file.content} />
              ) : (
                <div className="rail-placeholder">Open a Markdown file to render it here.</div>
              )}
            </div>
          )}

          {preview.tab === "web" && (
            <div className="code-viewer-wrap">
              {file?.kind === "image" ? (
                <div className="image-preview-box">
                  <img src={file.content} alt={file.rel_path} className="preview-img" />
                  <div className="session-meta">
                    <span>{file.rel_path}</span>
                    <span>{(file.total_bytes / 1024).toFixed(1)} KB</span>
                  </div>
                </div>
              ) : (
                <>
                  <div className="preview-subbar">
                    <input
                      type="text"
                      className="sidebar-search"
                      placeholder="http://localhost:3000"
                      value={preview.webUrl}
                      onChange={(e) => {
                        setUrlError(null);
                        onWebUrlChange(e.target.value);
                      }}
                    />
                    <button
                      type="button"
                      className="btn-xs btn-primary-sm"
                      onClick={() => {
                        if (!isAllowedLocalUrl(preview.webUrl)) {
                          setUrlError("Strictly limited to http://localhost:* or http://127.0.0.1:*");
                          onWebActiveChange(false);
                          return;
                        }
                        setUrlError(null);
                        onWebActiveChange(true);
                        setIframeKey((k) => k + 1);
                      }}
                    >
                      Load
                    </button>
                    {preview.webActive && (
                      <button
                        type="button"
                        className="btn-xs btn-danger-xs"
                        onClick={() => onWebActiveChange(false)}
                      >
                        Unload
                      </button>
                    )}
                  </div>
                  {urlError && <div className="truncation-banner">{urlError}</div>}
                  {preview.webActive && isAllowedLocalUrl(preview.webUrl) ? (
                    <iframe
                      key={iframeKey}
                      title="Localhost Preview"
                      src={preview.webUrl}
                      sandbox="allow-scripts allow-forms allow-same-origin"
                      className="local-web-iframe"
                    />
                  ) : (
                    <div className="rail-placeholder">
                      Enter a local dev URL (<code>http://localhost:*</code> or{" "}
                      <code>http://127.0.0.1:*</code>) and click Load. Unmounting clears all
                      preview WebView memory.
                    </div>
                  )}
                </>
              )}
            </div>
          )}
          {preview.tab === "supervisor" && (
            <div className="sup-rail-pane">
              <div className="sup-card">
                <div className="sup-card-title">{activeTitle.replace(/^\[AG-Sup\]\s*/i, "") || "Hermes Worker"}</div>
                <div className="sup-card-status">
                  {supervisorStatus?.human_takeover_paused
                    ? "PAUSED  ·  HUMAN CONTROL"
                    : isStreaming
                    ? `STREAMING  ·  ${recentTools.length} tool call${recentTools.length === 1 ? "" : "s"}`
                    : `IDLE  ·  Turn ${supervisorStatus?.active_turns_used ?? 0}/${supervisorStatus?.max_turns_per_session ?? 15}`}
                </div>
                <div className="sup-card-meta">
                  <span>Workspace</span>
                  <span>{workspaceRoot.split(/[/\\]/).filter(Boolean).pop() || workspaceRoot}</span>
                </div>
              </div>

              <div className="sup-card">
                <div className="sup-card-head-row">
                  <div className="sup-card-label" style={{ marginBottom: 0 }}>
                    SUPERVISOR PLAN
                  </div>
                  <span className="sup-worker-badge" data-testid="sup-workers-badge">
                    {activeWorkerCount}/{maxWorkers} active
                  </span>
                </div>

                {workers.length > 0 && (
                  <div className="sup-workers-list" data-testid="sup-workers-list">
                    {workers.slice(-6).map((w) => {
                      const elapsed =
                        w.status === "running"
                          ? Math.max(0, nowSec - w.started_at)
                          : Math.round(w.duration_s ?? Math.max(0, w.updated_at - w.started_at));
                      const canStop =
                        w.status === "running" && Boolean(supervisorStatus?.active_session_id);
                      return (
                        <div key={w.worker_id} className="sup-worker-row">
                          <span
                            className={
                              w.status === "running"
                                ? "tc-dot-live"
                                : w.status === "error"
                                ? "tc-dot-err"
                                : w.status === "complete"
                                ? "tc-dot-ok"
                                : "tc-dot-muted"
                            }
                          >
                            {w.status === "running" ? null : w.status === "error" ? (
                              "✗"
                            ) : w.status === "complete" ? (
                              <IconCheck size={11} />
                            ) : (
                              "■"
                            )}
                          </span>
                          <span className="sup-plan-txt" title={w.last_action || w.label}>
                            {w.label}
                          </span>
                          <span className="sup-worker-elapsed">{elapsed}s</span>
                          {canStop && (
                            <button
                              type="button"
                              className="btn-danger-xs"
                              disabled={stoppingWorkerId === w.worker_id}
                              onClick={async () => {
                                if (!supervisorStatus?.active_session_id) return;
                                setStoppingWorkerId(w.worker_id);
                                try {
                                  await invoke("control_session_worker", {
                                    sessionId: supervisorStatus.active_session_id,
                                    action: "stop",
                                    workerId: w.worker_id,
                                  });
                                } finally {
                                  setStoppingWorkerId(null);
                                }
                              }}
                            >
                              {stoppingWorkerId === w.worker_id ? "..." : "Stop"}
                            </button>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}

                {recentTools.length === 0 && workers.length === 0 ? (
                  <div className="sup-empty" style={{ marginTop: 8 }}>
                    Waiting for tool calls...
                  </div>
                ) : recentTools.length > 0 ? (
                  <div className="sup-plan-list" style={{ marginTop: workers.length > 0 ? 8 : 8 }}>
                    {recentTools.slice(-8).map((rt, i) => (
                      <div key={i} className="sup-plan-row">
                        <span
                          className={
                            rt.status === "running"
                              ? "tc-dot-live"
                              : rt.status === "error"
                              ? "tc-dot-err"
                              : "tc-dot-ok"
                          }
                        >
                          {rt.status === "running" ? null : rt.status === "error" ? "✗" : <IconCheck size={11} />}
                        </span>
                        <span className="sup-plan-txt">
                          <code>{rt.name}</code> {rt.context ? `· ${rt.context}` : ""}
                        </span>
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>

              <div className="sup-card sup-card-grow">
                <div className="sup-card-label">LIVE EVENT STREAM</div>
                <div className="sup-stream-log">
                  {(supervisorStatus?.audit_log ?? []).slice(-12).map((a, idx, arr) => (
                    <div key={idx} className={`sup-log-line ${idx === arr.length - 1 ? "sup-log-latest" : ""}`}>
                      <span className="sup-log-action">{a.action}</span>
                      <span className="sup-log-detail">{a.detail}</span>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    </aside>
  );
});
