import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { invoke } from "@tauri-apps/api/core";
import { DirEntryItem, SessionSummary } from "../types";
import {
  IconChevronDown,
  IconChevronRight,
  IconDownload,
  IconEdit,
  IconFile,
  IconFolder,
  IconTrash,
} from "./Icons";

interface FlatFileRow {
  entry: DirEntryItem;
  depth: number;
  expanded: boolean;
}

interface SessionSidebarProps {
  open: boolean;
  onToggle: () => void;
  sessions: SessionSummary[];
  activeStoredId: string | null;
  searchInputRef: React.RefObject<HTMLInputElement>;
  workspaceRoot: string;
  onChangeWorkspaceRoot: (nextRoot: string) => void;
  onOpenFile: (relPath: string) => void;
  onNewChat: () => void;
  onSelectSession: (id: string) => void;
  onRenameSession: (id: string, title: string) => Promise<void>;
  onDeleteSession: (id: string) => Promise<void>;
  onExportSession: (id: string, title: string, format: "md" | "json") => Promise<void>;
}

export function SessionSidebar({
  open,
  onToggle,
  sessions,
  activeStoredId,
  searchInputRef,
  workspaceRoot,
  onChangeWorkspaceRoot,
  onOpenFile,
  onNewChat,
  onSelectSession,
  onRenameSession,
  onDeleteSession,
  onExportSession,
}: SessionSidebarProps) {
  const [mode, setMode] = useState<"sessions" | "files">("sessions");
  const [query, setQuery] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  // Lazy File Browser state
  const [showIgnored, setShowIgnored] = useState(false);
  const [dirCache, setDirCache] = useState<Record<string, DirEntryItem[]>>({});
  const [expandedDirs, setExpandedDirs] = useState<Record<string, boolean>>({});
  const [fsError, setFsError] = useState<string | null>(null);

  const sessionsScrollRef = useRef<HTMLDivElement>(null);
  const filesScrollRef = useRef<HTMLDivElement>(null);

  const loadDir = useCallback(
    async (relPath: string, ignoredFlag: boolean) => {
      try {
        setFsError(null);
        const items = await invoke<DirEntryItem[]>("list_directory", {
          relPath,
          showIgnored: ignoredFlag,
        });
        setDirCache((prev) => ({ ...prev, [relPath]: items }));
      } catch (e) {
        setFsError(String(e));
      }
    },
    []
  );

  useEffect(() => {
    if (mode === "files") {
      setDirCache({});
      setExpandedDirs({});
      loadDir("", showIgnored);
    }
  }, [mode, workspaceRoot, showIgnored, loadDir]);

  const flatFiles = useMemo(() => {
    const out: FlatFileRow[] = [];
    const walk = (relPath: string, depth: number) => {
      const items = dirCache[relPath] || [];
      for (const item of items) {
        const exp = Boolean(expandedDirs[item.rel_path]);
        out.push({ entry: item, depth, expanded: exp });
        if (item.is_dir && exp) {
          walk(item.rel_path, depth + 1);
        }
      }
    };
    walk("", 0);
    return out;
  }, [dirCache, expandedDirs]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return sessions;
    return sessions.filter(
      (s) =>
        (s.title || "").toLowerCase().includes(q) ||
        (s.preview || "").toLowerCase().includes(q) ||
        s.id.toLowerCase().includes(q)
    );
  }, [sessions, query]);

  const rowVirtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => sessionsScrollRef.current,
    estimateSize: () => 42,
    overscan: 8,
  });

  const fileVirtualizer = useVirtualizer({
    count: flatFiles.length,
    getScrollElement: () => filesScrollRef.current,
    estimateSize: () => 28,
    overscan: 10,
  });

  if (!open) {
    return (
      <aside className="rail-left rail-collapsed">
        <button type="button" onClick={onToggle} title="Expand Sidebar">
          »
        </button>
      </aside>
    );
  }

  const rootLabel = workspaceRoot.split(/[/\\]/).filter(Boolean).pop() || workspaceRoot;

  return (
    <aside className="rail-left">
      <div className="sidebar-top-block">
        <div className="sidebar-top-row">
          <span className="sidebar-section-label">WORKSPACE</span>
        </div>
        <div className="mode-switch-flat">
          <button
            type="button"
            className={`mode-pill-btn ${mode === "sessions" ? "mode-pill-btn-active" : ""}`}
            onClick={() => setMode("sessions")}
          >
            Sessions
          </button>
          <button
            type="button"
            className={`mode-pill-btn ${mode === "files" ? "mode-pill-btn-active" : ""}`}
            onClick={() => setMode("files")}
          >
            Files
          </button>
        </div>
        {mode === "sessions" && (
          <button
            type="button"
            className="btn-primary-full"
            onClick={onNewChat}
            title="New Session (Ctrl+N)"
          >
            + New Session
          </button>
        )}
      </div>

      {mode === "sessions" ? (
        <>
          <div className="sidebar-search-wrap">
            <input
              ref={searchInputRef}
              type="text"
              className="sidebar-search"
              placeholder="Search sessions..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          <div className="sidebar-section-sub">RECENT SESSIONS</div>

          <div ref={sessionsScrollRef} className="sidebar-list">
            {filtered.length === 0 ? (
              <div className="rail-placeholder">
                {sessions.length === 0
                  ? "No sessions yet. Click + New to begin."
                  : "No matching sessions."}
              </div>
            ) : (
              <div
                style={{
                  height: `${rowVirtualizer.getTotalSize()}px`,
                  width: "100%",
                  position: "relative",
                }}
              >
                {rowVirtualizer.getVirtualItems().map((vRow) => {
                  const s = filtered[vRow.index];
                  const isActive = s.id === activeStoredId;
                  const isEditing = editingId === s.id;
                  const isDeleting = confirmDeleteId === s.id;

                  return (
                    <div
                      key={s.id}
                      style={{
                        position: "absolute",
                        top: 0,
                        left: 0,
                        width: "100%",
                        height: `${vRow.size}px`,
                        transform: `translateY(${vRow.start}px)`,
                      }}
                    >
                      <div
                        className={`session-item ${isActive ? "session-item-active" : ""}`}
                        onClick={() => {
                          if (!isEditing && !isDeleting) onSelectSession(s.id);
                        }}
                      >
                        {isEditing ? (
                          <form
                            onSubmit={async (e) => {
                              e.preventDefault();
                              const next = editTitle.trim();
                              if (next) await onRenameSession(s.id, next);
                              setEditingId(null);
                            }}
                            onClick={(e) => e.stopPropagation()}
                          >
                            <input
                              autoFocus
                              className="session-rename-input"
                              value={editTitle}
                              onChange={(e) => setEditTitle(e.target.value)}
                              onBlur={() => setEditingId(null)}
                              onKeyDown={(e) => {
                                if (e.key === "Escape") setEditingId(null);
                              }}
                            />
                          </form>
                        ) : isDeleting ? (
                          <div className="session-confirm" onClick={(e) => e.stopPropagation()}>
                            <span>Delete?</span>
                            <button
                              type="button"
                              className="btn-danger-xs"
                              onClick={async () => {
                                await onDeleteSession(s.id);
                                setConfirmDeleteId(null);
                              }}
                            >
                              Yes
                            </button>
                            <button
                              type="button"
                              className="btn-xs"
                              onClick={() => setConfirmDeleteId(null)}
                            >
                              No
                            </button>
                          </div>
                        ) : (
                          <>
                            <div className="session-title-row">
                              <span className="session-title">
                                {s.title || s.preview || "Untitled Session"}
                              </span>
                              <span
                                className="session-actions"
                                onClick={(e) => e.stopPropagation()}
                              >
                                <button
                                  type="button"
                                  className="icon-btn"
                                  title="Rename"
                                  onClick={() => {
                                    setEditingId(s.id);
                                    setEditTitle(s.title || "");
                                  }}
                                >
                                  <IconEdit size={11} />
                                </button>
                                <button
                                  type="button"
                                  className="icon-btn"
                                  title="Export Markdown"
                                  onClick={() => onExportSession(s.id, s.title || s.id, "md")}
                                >
                                  <IconDownload size={11} />
                                </button>
                                <button
                                  type="button"
                                  className="icon-btn"
                                  title="Delete"
                                  onClick={() => setConfirmDeleteId(s.id)}
                                >
                                  <IconTrash size={11} />
                                </button>
                              </span>
                            </div>
                            <div className="session-meta" style={{ display: "none" }}>
                              <span>{s.message_count ?? 0} msgs</span>
                              <span>{s.id.slice(0, 8)}</span>
                            </div>
                          </>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
          <div className="sidebar-footer" title={workspaceRoot}>
            <span>Local workspace</span>
            <span className="sidebar-footer-val">{rootLabel}</span>
          </div>
        </>
      ) : (
        <>
          <div className="files-toolbar">
            <div className="files-root-row">
              <span className="files-root-name" title={workspaceRoot}>
                📁 {rootLabel}
              </span>
              <div className="btn-row">
                <button
                  type="button"
                  className="btn-xs"
                  onClick={async () => {
                    const picked = await invoke<string | null>("pick_workspace_folder");
                    if (picked) onChangeWorkspaceRoot(picked);
                  }}
                >
                  Folder
                </button>
                <button
                  type="button"
                  className="btn-xs"
                  onClick={() => {
                    setDirCache({});
                    setExpandedDirs({});
                    loadDir("", showIgnored);
                  }}
                  title="Refresh"
                >
                  ↻
                </button>
              </div>
            </div>
            <label className="files-ignored-toggle">
              <input
                type="checkbox"
                checked={showIgnored}
                onChange={(e) => setShowIgnored(e.target.checked)}
              />
              Show ignored (.git, node_modules, .cache)
            </label>
          </div>

          {fsError && <div className="truncation-banner">{fsError}</div>}

          <div ref={filesScrollRef} className="sidebar-list" data-testid="files-tree">
            <div
              style={{
                height: `${fileVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {fileVirtualizer.getVirtualItems().map((vRow) => {
                const { entry, depth, expanded } = flatFiles[vRow.index];
                return (
                  <div
                    key={entry.rel_path}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${vRow.size}px`,
                      transform: `translateY(${vRow.start}px)`,
                    }}
                  >
                    <button
                      type="button"
                      className="file-tree-row"
                      style={{ paddingLeft: 10 + depth * 14 }}
                      onClick={async () => {
                        if (entry.is_dir) {
                          const nextExp = !expanded;
                          setExpandedDirs((prev) => ({
                            ...prev,
                            [entry.rel_path]: nextExp,
                          }));
                          if (nextExp && !dirCache[entry.rel_path]) {
                            await loadDir(entry.rel_path, showIgnored);
                          }
                        } else {
                          onOpenFile(entry.rel_path);
                        }
                      }}
                    >
                      <span className="file-icon">
                        {entry.is_dir ? (
                          expanded ? (
                            <IconChevronDown size={11} />
                          ) : (
                            <IconChevronRight size={11} />
                          )
                        ) : (
                          <IconFile size={11} />
                        )}
                      </span>
                      {entry.is_dir && (
                        <span className="file-folder-glyph">
                          <IconFolder size={11} />
                        </span>
                      )}
                      <span className="file-name">{entry.name}</span>
                      {!entry.is_dir && (
                        <span className="file-size">
                          {entry.size_bytes >= 1024
                            ? `${(entry.size_bytes / 1024).toFixed(0)}K`
                            : `${entry.size_bytes}B`}
                        </span>
                      )}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        </>
      )}
    </aside>
  );
}
