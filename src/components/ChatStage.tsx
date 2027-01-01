import React, { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { invoke } from "@tauri-apps/api/core";
import {
  ChatMessage,
  ServerRequestFrame,
  SettledRequestRecord,
  ToolCallRecord,
} from "../types";
import { IconCheck, IconChevronDown, IconChevronRight } from "./Icons";
import { MarkdownRenderer } from "./MarkdownRenderer";

const ToolCallCard = React.memo(function ToolCallCard({
  tc,
  onOpenPreviewFile,
  onOpenPreviewDiff,
}: {
  tc: ToolCallRecord;
  onOpenPreviewFile: (path: string) => void;
  onOpenPreviewDiff: (diffText: string, path: string | null) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [extraChunks, setExtraChunks] = useState<string>("");
  const [chunkOffset, setChunkOffset] = useState<number>(16384);
  const [hasMoreChunks, setHasMoreChunks] = useState<boolean>(true);
  const [loadingChunk, setLoadingChunk] = useState(false);

  const statusGlyph =
    tc.status === "running" ? "●" : tc.status === "error" ? "✗" : "✓";
  const statusClass =
    tc.status === "running"
      ? "tc-dot-run"
      : tc.status === "error"
      ? "tc-dot-err"
      : "tc-dot-ok";

  const durationText =
    typeof tc.durationMs === "number"
      ? tc.durationMs < 1000
        ? `${Math.round(tc.durationMs)}ms`
        : `${(tc.durationMs / 1000).toFixed(1)}s`
      : tc.status === "running"
      ? "running"
      : "";

  const previewLine = tc.summary || tc.context || "";

  const handleLoadFull = async () => {
    if (!tc.toolLogId || loadingChunk) return;
    setLoadingChunk(true);
    try {
      const res = await invoke<{
        content: string;
        next_offset: number;
        has_more: boolean;
      }>("read_tool_log_chunk", {
        callId: tc.toolLogId,
        offset: chunkOffset,
        limit: 65536,
      });
      setExtraChunks((prev) => prev + res.content);
      setChunkOffset(res.next_offset);
      setHasMoreChunks(res.has_more);
    } catch (e) {
      setExtraChunks((prev) => prev + `\n[Failed to load spooled log: ${String(e)}]`);
      setHasMoreChunks(false);
    } finally {
      setLoadingChunk(false);
    }
  };

  const fullOutputDisplayed = (tc.outputPreview || "") + extraChunks;

  return (
    <div className={`tool-card ${expanded ? "tool-card-expanded" : ""}`} data-tool-id={tc.toolId}>
      <div className="tool-card-header" onClick={() => setExpanded((e) => !e)}>
        <div className="tool-card-left">
          {tc.status === "running" ? (
            <span className="tc-dot-live" />
          ) : tc.status === "error" ? (
            <span className="tc-dot-err">✗</span>
          ) : (
            <span className="tc-dot-ok">
              <IconCheck size={11} />
            </span>
          )}
          <code className="tool-card-name">{tc.name}</code>
          {tc.filePath && <span className="tool-card-file">· {tc.filePath.split(/[/\\]/).pop()}</span>}
        </div>
        <div className="tool-card-right">
          {durationText && <span className="tool-card-dur">{durationText}</span>}
          <span className="tool-card-chev">
            {expanded ? <IconChevronDown size={11} /> : <IconChevronRight size={11} />}
          </span>
        </div>
      </div>

      {!expanded && previewLine && (
        <div className="tool-card-sub" onClick={() => setExpanded(true)}>
          {previewLine}
        </div>
      )}

      {expanded && (
        <div className="tool-card-body">
          {tc.argsText && (
            <div className="tool-section">
              <div className="tool-section-label">Arguments</div>
              <pre className="tool-pre">{tc.argsText}</pre>
            </div>
          )}

          {(fullOutputDisplayed || tc.summary) && (
            <div className="tool-section">
              <div className="tool-section-label">
                Output {tc.spooled ? `(16 KB cap / ${((tc.fullBytes ?? 0) / 1024).toFixed(1)} KB spooled)` : ""}
              </div>
              <pre className="tool-pre">{fullOutputDisplayed || tc.summary}</pre>
              {tc.spooled && hasMoreChunks && (
                <button
                  type="button"
                  className="btn-xs btn-primary-sm"
                  style={{ marginTop: 6 }}
                  disabled={loadingChunk}
                  onClick={handleLoadFull}
                >
                  {loadingChunk ? "Loading..." : "Truncated — Load full output"}
                </button>
              )}
            </div>
          )}

          {(tc.filePath || tc.inlineDiff) && (
            <div className="btn-row" style={{ marginTop: 6 }}>
              {tc.filePath && (
                <button
                  type="button"
                  className="btn-xs"
                  onClick={() => onOpenPreviewFile(tc.filePath!)}
                >
                  Open in Preview Rail
                </button>
              )}
              {tc.inlineDiff && (
                <button
                  type="button"
                  className="btn-xs"
                  onClick={() => onOpenPreviewDiff(tc.inlineDiff!, tc.filePath ?? null)}
                >
                  Inspect Diff →
                </button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
});

const MessageRow = React.memo(function MessageRow({
  msg,
  onOpenPreviewFile,
  onOpenPreviewDiff,
}: {
  msg: ChatMessage;
  onOpenPreviewFile: (path: string) => void;
  onOpenPreviewDiff: (diffText: string, path: string | null) => void;
}) {
  const [thinkingOpen, setThinkingOpen] = useState(false);

  return (
    <div className={`msg-row msg-role-${msg.role}`} data-msg-id={msg.id}>
      {msg.role === "error" && (
        <div className="msg-header">
          <span className="msg-author">Error</span>
        </div>
      )}

      {msg.reasoning && (
        <div className="thinking-box">
          <button
            type="button"
            className="thinking-toggle"
            onClick={() => setThinkingOpen((o) => !o)}
          >
            {thinkingOpen ? <IconChevronDown size={11} /> : <IconChevronRight size={11} />}
            <span>
              Thought · {msg.reasoning.length} chars
            </span>
          </button>
          {thinkingOpen && <pre className="thinking-pre">{msg.reasoning}</pre>}
        </div>
      )}

      {msg.toolCalls && msg.toolCalls.length > 0 && (
        <div className="tool-cards-list">
          {msg.toolCalls.map((tc) => (
            <ToolCallCard
              key={tc.toolId}
              tc={tc}
              onOpenPreviewFile={onOpenPreviewFile}
              onOpenPreviewDiff={onOpenPreviewDiff}
            />
          ))}
        </div>
      )}

      {msg.role === "user" ? (
        <div className="msg-user-text">{msg.content}</div>
      ) : msg.role === "error" ? (
        <div className="msg-error-text">{msg.content}</div>
      ) : (
        <>
          {(msg.content || msg.status === "streaming") && (
            <MarkdownRenderer content={msg.content || (msg.status === "streaming" ? "..." : "")} />
          )}
          {msg.status === "interrupted" && (
            <div className="msg-interrupted-note">Turn interrupted</div>
          )}
        </>
      )}
    </div>
  );
});

interface ChatStageProps {
  messages: ChatMessage[];
  isStreaming: boolean;
  isStopping: boolean;
  activeToolChip: string | null;
  pendingRequests: ServerRequestFrame[];
  settledRequests: SettledRequestRecord[];
  composerText: string;
  activeTitle?: string;
  isSupervisorActive?: boolean;
  onComposerChange: (val: string) => void;
  onSend: () => void;
  onStop: () => void;
  onRespondServerRequest: (
    req: ServerRequestFrame,
    result: Record<string, unknown>,
    outcome: SettledRequestRecord["outcome"]
  ) => void;
  onOpenPreviewFile: (path: string) => void;
  onOpenPreviewDiff: (diffText: string, path: string | null) => void;
}

const VIRTUALIZE_THRESHOLD = 80;

export function ChatStage({
  messages,
  isStreaming,
  isStopping,
  activeToolChip,
  pendingRequests,
  settledRequests,
  composerText,
  activeTitle,
  isSupervisorActive,
  onComposerChange,
  onSend,
  onStop,
  onRespondServerRequest,
  onOpenPreviewFile,
  onOpenPreviewDiff,
}: ChatStageProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const streamingRowRef = useRef<HTMLDivElement | null>(null);
  const [pinnedToBottom, setPinnedToBottom] = useState(true);
  const [valueInput, setValueInput] = useState("");

  const useVirtualized = messages.length > VIRTUALIZE_THRESHOLD;

  const virtualizer = useVirtualizer({
    count: useVirtualized ? messages.length : 0,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => messages[index]?.id ?? index,
    estimateSize: () => 120,
    overscan: 6,
    measureElement: (el) => el.getBoundingClientRect().height,
  });

  const lastMsg = messages[messages.length - 1];
  const lastToolCount = lastMsg?.toolCalls?.length ?? 0;
  const lastContentLen = lastMsg?.content?.length ?? 0;
  const lastReasonLen = lastMsg?.reasoning?.length ?? 0;

  useEffect(() => {
    if (!useVirtualized) return;
    const targetEl = streamingRowRef.current;
    if (!targetEl || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      virtualizer.measureElement(targetEl);
      if (pinnedToBottom) {
        virtualizer.scrollToIndex(messages.length - 1, { align: "end" });
      }
    });
    ro.observe(targetEl);
    return () => ro.disconnect();
  }, [useVirtualized, messages.length, pinnedToBottom, virtualizer, lastMsg?.id]);

  useEffect(() => {
    if (messages.length === 0) return;
    requestAnimationFrame(() => {
      if (useVirtualized) {
        virtualizer.measure();
        if (pinnedToBottom) {
          virtualizer.scrollToIndex(messages.length - 1, { align: "end" });
        }
      } else if (pinnedToBottom && scrollRef.current) {
        scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
      }
    });
  }, [
    useVirtualized,
    messages.length,
    lastToolCount,
    lastContentLen,
    lastReasonLen,
    lastMsg?.status,
    pinnedToBottom,
    virtualizer,
  ]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    setPinnedToBottom(distanceFromBottom < 72);
  };

  useEffect(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 180)}px`;
  }, [composerText]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.closest?.(".xterm")) return;
      if (e.key === "Escape" && isStreaming && !isStopping) {
        onStop();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isStreaming, isStopping, onStop]);

  const contextEyebrow = pendingRequests.length > 0
    ? "SESSION PAUSED  /  APPROVAL REQUIRED"
    : isSupervisorActive
    ? `AG SUPERVISOR  /  ${(activeTitle || "HERMES WORKER").replace(/^\[AG-Sup\]\s*/i, "").toUpperCase()}`
    : isStreaming
    ? "ACTIVE SESSION  /  STREAMING"
    : "ACTIVE SESSION  /  READY";

  return (
    <div className="chat-stage">
      <div ref={scrollRef} className="chat-scroll" onScroll={handleScroll} data-testid="chat-scroll">
        <div className="chat-eyebrow">{contextEyebrow}</div>
        {messages.length === 0 ? (
          <div className="chat-empty-card">
            <div className="chat-empty-title">Hermes Agent Workbench</div>
            <div className="chat-empty-sub">
              Free-only routing active · Browse workspace files on the left, inspect diffs and live files on the right, or start a prompt below.
            </div>
            <div className="chat-starter-row">
              <button
                type="button"
                className="chat-starter-chip"
                onClick={() => onComposerChange("Inspect this workspace structure and summarize active modules.")}
              >
                Inspect workspace structure
              </button>
              <button
                type="button"
                className="chat-starter-chip"
                onClick={() => onComposerChange("Review recent changes and check for potential edge cases.")}
              >
                Review recent changes
              </button>
              <button
                type="button"
                className="chat-starter-chip"
                onClick={() => onComposerChange("Run unit tests and report results concisely.")}
              >
                Run project checks
              </button>
            </div>
          </div>
        ) : !useVirtualized ? (
          <div className="chat-flow-list" data-testid="chat-flow-list">
            {messages.map((msg) => (
              <MessageRow
                key={msg.id}
                msg={msg}
                onOpenPreviewFile={onOpenPreviewFile}
                onOpenPreviewDiff={onOpenPreviewDiff}
              />
            ))}
          </div>
        ) : (
          <div
            data-testid="chat-virtual-list"
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualizer.getVirtualItems().map((vItem) => {
              const msg = messages[vItem.index];
              const isTail = vItem.index === messages.length - 1;
              return (
                <div
                  key={msg.id}
                  data-index={vItem.index}
                  className="chat-vrow"
                  ref={(el) => {
                    virtualizer.measureElement(el);
                    if (isTail) {
                      streamingRowRef.current = el;
                    }
                  }}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    transform: `translateY(${vItem.start}px)`,
                  }}
                >
                  <MessageRow
                    msg={msg}
                    onOpenPreviewFile={onOpenPreviewFile}
                    onOpenPreviewDiff={onOpenPreviewDiff}
                  />
                </div>
              );
            })}
          </div>
        )}
      </div>

      {!pinnedToBottom && messages.length > 0 && (
        <button
          type="button"
          className="jump-bottom-btn"
          onClick={() => {
            setPinnedToBottom(true);
            if (useVirtualized) {
              virtualizer.scrollToIndex(messages.length - 1, { align: "end" });
            } else if (scrollRef.current) {
              scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
            }
          }}
        >
          ↓ Jump to bottom
        </button>
      )}

      {(pendingRequests.length > 0 || settledRequests.length > 0) && (
        <div className="server-req-stack">
          {settledRequests.slice(-3).map((sr) => (
            <div key={String(sr.id)} className="settled-req-badge">
              <span>
                <code>{sr.method}</code> — {sr.summary}
              </span>
              <span
                className={
                  sr.outcome === "Approved" || sr.outcome === "Submitted"
                    ? "settled-ok"
                    : "settled-warn"
                }
              >
                {sr.outcome}
              </span>
            </div>
          ))}

          {pendingRequests.map((req) => {
            const choices = Array.isArray(req.params.choices)
              ? (req.params.choices as string[])
              : ["once", "deny"];
            const diffText =
              typeof req.params.inline_diff === "string"
                ? req.params.inline_diff
                : typeof req.params.diff === "string"
                ? req.params.diff
                : null;
            const targetPath =
              typeof req.params.path === "string" ? req.params.path : null;

            return (
              <div key={String(req.id)} className="approval-group" data-testid="approval-card">
                <div className="approval-card">
                  <div className="approval-main">
                    <div className="approval-header">
                      <span className="approval-title">
                        {req.method === "approval"
                          ? `Approval required · ${String(req.params.tool_name || "tool")}`
                          : `Input required · ${req.method}`}
                      </span>
                    </div>

                    {req.method === "approval" ? (
                      <>
                        <div className="approval-target">
                          {String(
                            req.params.command ||
                              req.params.path ||
                              req.params.host ||
                              req.params.description ||
                              "Tool action requires approval"
                          )}
                        </div>
                        {(req.params.risk || req.params.description) && (
                          <div className="approval-risk">
                            {String(req.params.risk || req.params.description)}
                          </div>
                        )}
                        <div className="btn-row">
                          {diffText && (
                            <button
                              type="button"
                              className="btn-outline-sm"
                              onClick={() => onOpenPreviewDiff(diffText, targetPath)}
                            >
                              Inspect Diff
                            </button>
                          )}
                          <button
                            type="button"
                            className="btn-primary-sm"
                            onClick={() =>
                              onRespondServerRequest(req, { choice: "once" }, "Approved")
                            }
                          >
                            Approve Once
                          </button>
                          {choices.includes("session") && (
                            <button
                              type="button"
                              className="btn-outline-sm"
                              onClick={() =>
                                onRespondServerRequest(req, { choice: "session" }, "Approved")
                              }
                            >
                              Allow Session
                            </button>
                          )}
                          <button
                            type="button"
                            className="btn-deny-pill"
                            onClick={() =>
                              onRespondServerRequest(req, { choice: "deny" }, "Denied")
                            }
                          >
                            Deny
                          </button>
                        </div>
                      </>
                    ) : req.method === "clarify" ? (
                      <div className="btn-row">
                        <span className="approval-risk">Clarify prompt received.</span>
                        <button
                          type="button"
                          className="btn-deny-pill"
                          onClick={() =>
                            onRespondServerRequest(req, { outcome: "cancelled" }, "Cancelled")
                          }
                        >
                          Dismiss
                        </button>
                      </div>
                    ) : (
                      <div className="btn-row">
                        <input
                          type="text"
                          className="sidebar-search"
                          placeholder="Enter response..."
                          value={valueInput}
                          onChange={(e) => setValueInput(e.target.value)}
                        />
                        <button
                          type="button"
                          className="btn-primary-sm"
                          onClick={() => {
                            onRespondServerRequest(req, { value: valueInput }, "Submitted");
                            setValueInput("");
                          }}
                        >
                          Submit
                        </button>
                        <button
                          type="button"
                          className="btn-outline-sm"
                          onClick={() =>
                            onRespondServerRequest(req, { value: "" }, "Cancelled")
                          }
                        >
                          Skip
                        </button>
                      </div>
                    )}
                  </div>
                </div>
                {req.method === "approval" && (
                  <div className="approval-status-strip">
                    Workspace write is waiting for your decision.
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      {activeToolChip && (
        <div className="active-tool-bar">
          <span className="dot dot-warn" /> Running tool: <code>{activeToolChip}</code>
        </div>
      )}

      <div className="composer-dock">
        <div className="composer-wrap">
          <textarea
            ref={textareaRef}
            rows={1}
            className="composer-input"
            placeholder={
              isSupervisorActive
                ? "Hermes is streaming an autonomous task..."
                : "Describe the next change... (Enter to send, Shift+Enter for newline)"
            }
            value={composerText}
            onChange={(e) => onComposerChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                if (!isStreaming) onSend();
              }
            }}
          />
          {isStreaming ? (
            <button
              type="button"
              className="btn-stop"
              disabled={isStopping}
              onClick={onStop}
            >
              {isStopping ? "Stopping..." : "Stop · Esc"}
            </button>
          ) : (
            <button
              type="button"
              className="btn-send"
              disabled={!composerText.trim()}
              onClick={onSend}
            >
              Send
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
