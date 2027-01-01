import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ChatStage } from "./components/ChatStage";
import { ControlCenter, ControlSection } from "./components/ControlCenter";
import { DiagnosticsDrawer } from "./components/DiagnosticsDrawer";
import { IconChevronDown } from "./components/Icons";
import { PreviewRail } from "./components/PreviewRail";
import { SessionSidebar } from "./components/SessionSidebar";
import { ShortcutsModal } from "./components/ShortcutsModal";
import { TerminalDrawer } from "./components/TerminalDrawer";
import {
  APPROVED_FREE_TEXT_MODELS,
  formatModelLabel,
  isFreeOrLocalModel,
} from "./constants/models";
import {
  BridgeStatus,
  ChatMessage,
  FilePreviewResult,
  ModelProviderGroup,
  PreviewState,
  PreviewTab,
  ServerRequestFrame,
  SessionSummary,
  SettledRequestRecord,
  SupervisorStatusView,
  ToolCallRecord,
} from "./types";

interface GatewayEventEnvelope {
  method?: string;
  params?: {
    type?: string;
    session_id?: string;
    payload?: Record<string, unknown>;
  };
}

function extractFilePathFromArgs(args: Record<string, unknown> | undefined): string | undefined {
  if (!args) return undefined;
  for (const k of ["path", "file_path", "target_file", "filename", "Path"]) {
    const v = args[k];
    if (typeof v === "string" && v.trim()) return v.trim();
  }
  return undefined;
}

function coerceTranscript(rawMessages: unknown[]): ChatMessage[] {
  const out: ChatMessage[] = [];
  for (let idx = 0; idx < rawMessages.length; idx++) {
    const obj = rawMessages[idx] as Record<string, unknown>;
    const roleRaw = String(obj.role ?? "assistant");

    if (roleRaw === "tool") {
      const args = (obj.args as Record<string, unknown> | undefined) ?? undefined;
      const meta = (obj.display_metadata as Record<string, unknown> | undefined) ?? undefined;
      const inlineDiff =
        typeof meta?.inline_diff === "string" ? meta.inline_diff : undefined;
      const tc: ToolCallRecord = {
        toolId: String(obj.tool_call_id ?? `hist-tc-${idx}`),
        name: String(obj.name ?? "tool"),
        context: typeof obj.context === "string" ? obj.context : undefined,
        argsText: args ? JSON.stringify(args, null, 2) : undefined,
        outputPreview: typeof obj.content === "string" ? obj.content : undefined,
        inlineDiff,
        filePath: extractFilePathFromArgs(args),
        status: "complete",
      };
      const last = out[out.length - 1];
      if (last && last.role === "assistant") {
        last.toolCalls = [...(last.toolCalls ?? []), tc];
      } else {
        out.push({
          id: `hist-tool-turn-${idx}`,
          role: "assistant",
          content: "",
          toolCalls: [tc],
          status: "complete",
        });
      }
      continue;
    }

    const role: ChatMessage["role"] =
      roleRaw === "user"
        ? "user"
        : roleRaw === "system"
        ? "system"
        : roleRaw === "error"
        ? "error"
        : "assistant";
    const content =
      typeof obj.content === "string"
        ? obj.content
        : typeof obj.text === "string"
        ? obj.text
        : "";
    if (!content.trim() && role !== "user") continue;

    out.push({
      id: String(obj.id ?? obj._row_id ?? `hist-${idx}`),
      role,
      content,
      reasoning: typeof obj.reasoning === "string" ? obj.reasoning : undefined,
      status: "complete",
    });
  }
  return out;
}

function buildStressTranscript(count = 200): ChatMessage[] {
  const out: ChatMessage[] = [];
  for (let i = 1; i <= count; i++) {
    if (i % 2 === 1) {
      out.push({
        id: `stress-${i}`,
        role: "user",
        content: `Stress turn #${i}: Check table & code rendering performance under virtualization.`,
        status: "complete",
      });
    } else {
      out.push({
        id: `stress-${i}`,
        role: "assistant",
        content:
          `### Stress Response ${i}\n\n| Metric | Value | Status |\n| --- | --- | --- |\n| Turn | ${i} | OK |\n| Mode | Virtualized | 60fps |\n\n` +
          "```rust\nfn verify_virtualization(rows: usize) -> bool {\n    rows >= 200\n}\n```",
        reasoning: `Thinking trace for stress turn ${i}...`,
        status: "complete",
      });
    }
  }
  return out;
}

export default function App() {
  const [status, setStatus] = useState<BridgeStatus | null>(null);
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [activeRuntimeId, setActiveRuntimeId] = useState<string | null>(null);
  const [activeStoredId, setActiveStoredId] = useState<string | null>(null);
  const [activeTitle, setActiveTitle] = useState<string>("New Conversation");
  const [editingHeaderTitle, setEditingHeaderTitle] = useState(false);
  const [headerTitleDraft, setHeaderTitleDraft] = useState("");

  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [composerText, setComposerText] = useState("");
  const [isStreaming, setIsStreaming] = useState(false);
  const [isStopping, setIsStopping] = useState(false);
  const [activeToolChip, setActiveToolChip] = useState<string | null>(null);
  const [pendingRequests, setPendingRequests] = useState<ServerRequestFrame[]>([]);
  const [settledRequests, setSettledRequests] = useState<SettledRequestRecord[]>([]);

  const [providers, setProviders] = useState<ModelProviderGroup[]>([]);
  const [selectedModel, setSelectedModel] = useState<string>("");
  const [freeModelsOnly, setFreeModelsOnly] = useState<boolean>(true);
  const [modelMenuOpen, setModelMenuOpen] = useState<boolean>(false);
  const [toastMsg, setToastMsg] = useState<string | null>(null);
  const [supStatus, setSupStatus] = useState<SupervisorStatusView | null>(null);

  const [leftOpen, setLeftOpen] = useState(true);
  const [rightOpen, setRightOpen] = useState(() =>
    typeof window !== "undefined" ? window.innerWidth >= 1200 : true
  );
  const [rightWidth, setRightWidth] = useState(420);
  const [diagOpen, setDiagOpen] = useState(false);
  const [termOpen, setTermOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [viewMode, setViewMode] = useState<"workbench" | "control">("workbench");
  const [controlSection, setControlSection] = useState<ControlSection>("models");
  const [workspaceRoot, setWorkspaceRoot] = useState("G:\\hermes-desktop");
  const [preview, setPreview] = useState<PreviewState>({
    tab: "code",
    filePreview: null,
    diffText: null,
    diffPath: null,
    webUrl: "http://localhost:1420",
    webActive: false,
  });

  const searchInputRef = useRef<HTMLInputElement>(null);
  const activeRuntimeRef = useRef<string | null>(null);
  const activeStoredRef = useRef<string | null>(null);
  const sessionAliasesRef = useRef<Set<string>>(new Set());
  const reconnectTargetStoredRef = useRef<string | null>(null);

  const messagesRef = useRef<ChatMessage[]>([]);
  const isStreamingRef = useRef<boolean>(false);
  const lastPaintAtRef = useRef<number>(Date.now());
  const lastSupTurnKeyRef = useRef<string>("");

  const deltaBufRef = useRef<string>("");
  const reasoningBufRef = useRef<string>("");
  const streamMsgIdRef = useRef<string | null>(null);
  const flushTimerRef = useRef<number | null>(null);
  const msgSeqRef = useRef<number>(0);
  const nextMsgId = useCallback(
    (prefix: string) => `${prefix}-${Date.now()}-${++msgSeqRef.current}`,
    []
  );

  useEffect(() => {
    messagesRef.current = messages;
  }, [messages]);

  useEffect(() => {
    isStreamingRef.current = isStreaming;
  }, [isStreaming]);

  useEffect(() => {
    activeRuntimeRef.current = activeRuntimeId;
  }, [activeRuntimeId]);

  useEffect(() => {
    activeStoredRef.current = activeStoredId;
  }, [activeStoredId]);

  const setCanonicalActiveSession = useCallback(
    (runtimeId: string | null, storedId: string | null) => {
      activeRuntimeRef.current = runtimeId;
      activeStoredRef.current = storedId;
      const nextAliases = new Set<string>();
      if (runtimeId) nextAliases.add(runtimeId);
      if (storedId) nextAliases.add(storedId);
      sessionAliasesRef.current = nextAliases;
      setActiveRuntimeId(runtimeId);
      setActiveStoredId(storedId);
    },
    []
  );

  const matchesActiveSession = useCallback((evSid?: string) => {
    if (!evSid) return true;
    if (!activeRuntimeRef.current && !activeStoredRef.current && sessionAliasesRef.current.size === 0) {
      return true;
    }
    return (
      evSid === activeRuntimeRef.current ||
      evSid === activeStoredRef.current ||
      sessionAliasesRef.current.has(evSid)
    );
  }, []);

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.setTimeout(() => setToastMsg(null), 3500);
  }, []);

  const openPreviewFile = useCallback(
    async (rawPath: string) => {
      try {
        // Convert absolute path inside workspaceRoot to relative if needed
        let relPath = rawPath.replace(/\\/g, "/");
        const normRoot = workspaceRoot.replace(/\\/g, "/").replace(/\/$/, "");
        if (relPath.toLowerCase().startsWith(normRoot.toLowerCase() + "/")) {
          relPath = relPath.slice(normRoot.length + 1);
        }
        const res = await invoke<FilePreviewResult>("read_file_preview", { relPath });
        const nextTab: PreviewTab =
          res.kind === "image"
            ? "web"
            : res.language_hint === "markdown"
            ? "markdown"
            : "code";
        setPreview((prev) => ({
          ...prev,
          tab: nextTab,
          filePreview: res,
          webActive: false,
        }));
        setRightOpen(true);
      } catch (err) {
        showToast(`Preview failed: ${String(err)}`);
      }
    },
    [showToast, workspaceRoot]
  );

  const openPreviewDiff = useCallback((diffText: string, path: string | null) => {
    setPreview((prev) => ({
      ...prev,
      tab: "diff",
      diffText,
      diffPath: path,
      webActive: false,
    }));
    setRightOpen(true);
  }, []);

  const flushStreamBuffers = useCallback(() => {
    const msgId = streamMsgIdRef.current;
    const textChunk = deltaBufRef.current;
    const reasonChunk = reasoningBufRef.current;
    if (!msgId || (!textChunk && !reasonChunk)) return;
    deltaBufRef.current = "";
    reasoningBufRef.current = "";
    lastPaintAtRef.current = Date.now();

    setMessages((prev) =>
      prev.map((m) =>
        m.id === msgId
          ? {
              ...m,
              content: m.content + textChunk,
              reasoning: (m.reasoning ?? "") + reasonChunk || undefined,
            }
          : m
      )
    );
  }, []);

  const stopCoalescer = useCallback(() => {
    if (flushTimerRef.current !== null) {
      window.clearInterval(flushTimerRef.current);
      flushTimerRef.current = null;
    }
    flushStreamBuffers();
  }, [flushStreamBuffers]);

  const startCoalescer = useCallback(
    (msgId: string) => {
      if (flushTimerRef.current !== null && streamMsgIdRef.current === msgId) {
        return;
      }
      stopCoalescer();
      streamMsgIdRef.current = msgId;
      deltaBufRef.current = "";
      reasoningBufRef.current = "";
      flushTimerRef.current = window.setInterval(flushStreamBuffers, 40);
    },
    [flushStreamBuffers, stopCoalescer]
  );

  const ensureStreamingMsgId = useCallback(
    (allowAppend = true): string | null => {
      const currentId = streamMsgIdRef.current;
      const curMsgs = messagesRef.current;
      if (currentId && curMsgs.some((m) => m.id === currentId && m.status === "streaming")) {
        return currentId;
      }
      const existingStreaming = [...curMsgs]
        .reverse()
        .find((m) => m.role === "assistant" && m.status === "streaming");
      if (existingStreaming) {
        streamMsgIdRef.current = existingStreaming.id;
        if (flushTimerRef.current === null) {
          flushTimerRef.current = window.setInterval(flushStreamBuffers, 40);
        }
        return existingStreaming.id;
      }
      if (!allowAppend) return null;
      const freshId = nextMsgId("live-a");
      streamMsgIdRef.current = freshId;
      const newMsg: ChatMessage = {
        id: freshId,
        role: "assistant",
        content: "",
        toolCalls: [],
        status: "streaming",
      };
      messagesRef.current = [...curMsgs, newMsg];
      setMessages(messagesRef.current);
      setIsStreaming(true);
      isStreamingRef.current = true;
      if (flushTimerRef.current === null) {
        flushTimerRef.current = window.setInterval(flushStreamBuffers, 40);
      }
      return freshId;
    },
    [flushStreamBuffers]
  );

  const refreshSessions = useCallback(async () => {
    try {
      const res = await invoke<{ sessions?: SessionSummary[] }>("list_sessions", { limit: 200 });
      setSessions(res.sessions ?? []);
    } catch (e) {
      console.error("list_sessions failed:", e);
    }
  }, []);

  const reconcileActiveTurn = useCallback(async () => {
    const sid = activeRuntimeRef.current || activeStoredRef.current;
    if (!sid) return;
    try {
      const snap = await invoke<Record<string, unknown>>("get_active_turn_snapshot", {
        sessionId: sid,
      });
      if (!snap || !snap.found) return;

      const rt = typeof snap.session_id === "string" ? snap.session_id : null;
      const st = typeof snap.stored_session_id === "string" ? snap.stored_session_id : null;
      if (rt) sessionAliasesRef.current.add(rt);
      if (st) sessionAliasesRef.current.add(st);

      const snapStatus = String(snap.status ?? "idle");
      const snapText = typeof snap.assistant_text === "string" ? snap.assistant_text : "";
      const snapReason = typeof snap.reasoning_text === "string" ? snap.reasoning_text : "";
      const snapErr = typeof snap.error === "string" ? snap.error : "";
      const snapPrompt = typeof snap.user_prompt === "string" ? snap.user_prompt : "";
      const rawTools = Array.isArray(snap.tool_calls)
        ? (snap.tool_calls as Array<Record<string, unknown>>)
        : [];

      const mappedTools: ToolCallRecord[] = rawTools.map((t, idx) => {
        const args = (t.args as Record<string, unknown> | undefined) ?? undefined;
        const durSec = typeof t.duration_s === "number" ? t.duration_s : undefined;
        let outputPreview = "";
        if (typeof t.result_text === "string") outputPreview = t.result_text;
        else if (typeof t.result === "string") outputPreview = t.result;
        else if (t.result !== null && t.result !== undefined) outputPreview = JSON.stringify(t.result, null, 2);

        const stRaw = String(t.status ?? "complete");
        const tcStatus: ToolCallRecord["status"] =
          stRaw === "running" ? "running" : stRaw === "error" ? "error" : "complete";
        return {
          toolId: String(t.tool_id ?? `snap-tc-${idx}`),
          name: String(t.name ?? "tool"),
          context: typeof t.context === "string" ? t.context : undefined,
          argsText:
            typeof t.args_text === "string"
              ? t.args_text
              : args
              ? JSON.stringify(args, null, 2)
              : undefined,
          outputPreview: outputPreview || undefined,
          spooled: Boolean(t._spooled),
          fullBytes: typeof t._full_bytes === "number" ? t._full_bytes : undefined,
          toolLogId: typeof t._tool_log_id === "string" ? t._tool_log_id : undefined,
          inlineDiff: typeof t.inline_diff === "string" ? t.inline_diff : undefined,
          filePath: extractFilePathFromArgs(args),
          durationMs: durSec !== undefined ? durSec * 1000 : undefined,
          summary: typeof t.summary === "string" ? t.summary : undefined,
          status: tcStatus,
        };
      });

      const isTurnEmpty =
        !snapText && !snapReason && mappedTools.length === 0 && !snapErr && snapStatus === "idle";
      if (isTurnEmpty) return;

      flushStreamBuffers();
      lastPaintAtRef.current = Date.now();

      const msgStatus: ChatMessage["status"] =
        snapStatus === "streaming" || snapStatus === "waiting_approval"
          ? "streaming"
          : snapStatus === "interrupted"
          ? "interrupted"
          : snapStatus === "error"
          ? "error"
          : "complete";

      setMessages((prev) => {
        const next = [...prev];
        // Find existing active streaming message or trailing assistant turn matching this session turn
        let targetIdx = streamMsgIdRef.current
          ? next.findIndex((m) => m.id === streamMsgIdRef.current)
          : -1;
        if (targetIdx < 0) {
          for (let i = next.length - 1; i >= 0; i--) {
            if (next[i].role === "assistant" && next[i].status === "streaming") {
              targetIdx = i;
              break;
            }
          }
        }
        if (targetIdx < 0 && snapStatus !== "streaming") {
          for (let i = next.length - 1; i >= 0; i--) {
            if (next[i].role === "assistant") {
              targetIdx = i;
              break;
            }
          }
        }
        if (targetIdx < 0) {
          if (snapPrompt) {
            next.push({
              id: nextMsgId("rec-u"),
              role: "user",
              content: snapPrompt,
              status: "complete",
            });
          }
          const aid = nextMsgId("rec-a");
          streamMsgIdRef.current = msgStatus === "streaming" ? aid : null;
          next.push({
            id: aid,
            role: snapStatus === "error" && !snapText ? "error" : "assistant",
            content: snapErr && !snapText ? snapErr : snapText,
            reasoning: snapReason || undefined,
            toolCalls: mappedTools,
            status: msgStatus,
          });
          return next;
        }

        const existing = next[targetIdx];
        const mergedContent =
          snapText.length >= existing.content.length ? snapText : existing.content;
        const mergedReason =
          snapReason.length >= (existing.reasoning?.length ?? 0)
            ? snapReason || undefined
            : existing.reasoning;
        const mergedTools =
          mappedTools.length >= (existing.toolCalls?.length ?? 0)
            ? mappedTools
            : existing.toolCalls;

        next[targetIdx] = {
          ...existing,
          role: snapStatus === "error" && !mergedContent ? "error" : "assistant",
          content: snapErr && !mergedContent ? snapErr : mergedContent,
          reasoning: mergedReason,
          toolCalls: mergedTools ? [...mergedTools] : undefined,
          status: msgStatus,
        };
        if (msgStatus === "streaming") {
          streamMsgIdRef.current = existing.id;
        }
        return next;
      });

      if (msgStatus === "streaming") {
        setIsStreaming(true);
        isStreamingRef.current = true;
      } else {
        stopCoalescer();
        streamMsgIdRef.current = null;
        setIsStreaming(false);
        isStreamingRef.current = false;
        setIsStopping(false);
        setActiveToolChip(null);
        refreshSessions();
      }
    } catch {
      // Non-fatal fallback
    }
  }, [flushStreamBuffers, refreshSessions, stopCoalescer]);

  const refreshModels = useCallback(async () => {
    try {
      const res = await invoke<{
        model_options?: { model?: string; provider?: string; providers?: ModelProviderGroup[] };
      }>("get_provider_and_models");
      const opts = res.model_options;
      if (opts) {
        setProviders(opts.providers ?? []);
        if (opts.model) setSelectedModel(opts.model);
      }
    } catch (e) {
      console.error("get_provider_and_models failed:", e);
    }
  }, []);

  // Global Keyboard Shortcuts (respecting live xterm PTY focus)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inXterm = Boolean(target?.closest?.(".xterm"));

      if (e.ctrlKey && e.key.toLowerCase() === "j") {
        e.preventDefault();
        setTermOpen((o) => !o);
        return;
      }
      if (inXterm) return;

      if (e.ctrlKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setCanonicalActiveSession(null, null);
        setActiveTitle("New Conversation");
        setMessages([]);
      } else if (e.ctrlKey && (e.key.toLowerCase() === "f" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        setLeftOpen(true);
        window.setTimeout(() => searchInputRef.current?.focus(), 20);
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "d") {
        e.preventDefault();
        setDiagOpen((o) => !o);
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        setLeftOpen((o) => !o);
      } else if (e.ctrlKey && (e.key === "\\" || e.key.toLowerCase() === "b")) {
        e.preventDefault();
        setRightOpen((o) => !o);
      } else if (e.ctrlKey && e.key === ",") {
        e.preventDefault();
        setViewMode((v) => (v === "workbench" ? "control" : "workbench"));
      } else if (e.ctrlKey && e.key === "/") {
        e.preventDefault();
        setShortcutsOpen((o) => !o);
      } else if (e.key === "Escape") {
        setModelMenuOpen(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    invoke<string>("get_workspace_root")
      .then(setWorkspaceRoot)
      .catch(console.error);

    invoke<boolean>("get_free_models_only")
      .then(setFreeModelsOnly)
      .catch(console.error);

    invoke<SupervisorStatusView>("get_supervisor_state")
      .then(setSupStatus)
      .catch(console.error);

    const unlistenSup = listen<SupervisorStatusView>("supervisor://status", (ev) => {
      setSupStatus(ev.payload);
    });
    const unlistenSupFocus = listen<{
      session_id: string;
      stored_session_id?: string;
      title?: string;
    }>("supervisor://focus_session", (ev) => {
      const rt = ev.payload.session_id;
      const st = ev.payload.stored_session_id ?? rt;
      setCanonicalActiveSession(rt, st);
      setActiveTitle(ev.payload.title || "[AG-Sup] Task");
      streamMsgIdRef.current = null;
      lastSupTurnKeyRef.current = "";
      messagesRef.current = [];
      setMessages([]);
      setPendingRequests([]);
      setSettledRequests([]);
      setViewMode("workbench");
      lastPaintAtRef.current = Date.now();
      refreshSessions();
    });

    const handleSupTurnStart = (payload: {
      session_id: string;
      stored_session_id?: string;
      prompt?: string;
      prompt_preview?: string;
      title?: string;
    }) => {
      if (!matchesActiveSession(payload.session_id) && !matchesActiveSession(payload.stored_session_id)) {
        // Auto-focus if nothing is currently loaded or event matches active supervisor turn
        setCanonicalActiveSession(
          payload.session_id,
          payload.stored_session_id ?? payload.session_id
        );
        if (payload.title) setActiveTitle(payload.title);
      } else if (payload.stored_session_id) {
        sessionAliasesRef.current.add(payload.stored_session_id);
      }
      sessionAliasesRef.current.add(payload.session_id);

      const promptText = payload.prompt ?? payload.prompt_preview ?? "";
      const dedupKey = `${payload.session_id}::${promptText}`;
      const existingStreaming = [...messagesRef.current]
        .reverse()
        .find((m) => m.role === "assistant" && m.status === "streaming");
      if (lastSupTurnKeyRef.current === dedupKey && existingStreaming) {
        streamMsgIdRef.current = existingStreaming.id;
        return;
      }
      lastSupTurnKeyRef.current = dedupKey;

      flushStreamBuffers();
      const uId = nextMsgId("sup-u");
      const aId = nextMsgId("sup-a");
      const nextMsgs: ChatMessage[] = [
        ...messagesRef.current,
        { id: uId, role: "user", content: promptText, status: "complete" },
        { id: aId, role: "assistant", content: "", toolCalls: [], status: "streaming" },
      ];
      messagesRef.current = nextMsgs;
      setMessages(nextMsgs);
      setIsStreaming(true);
      isStreamingRef.current = true;
      lastPaintAtRef.current = Date.now();
      startCoalescer(aId);
    };

    const unlistenSupTurnStarted = listen<{
      session_id: string;
      stored_session_id?: string;
      prompt?: string;
      prompt_preview?: string;
      title?: string;
    }>("supervisor://turn_started", (ev) => {
      handleSupTurnStart(ev.payload);
    });
    const unlistenSupPrompt = listen<{
      session_id: string;
      stored_session_id?: string;
      prompt: string;
    }>("supervisor://prompt_submitted", (ev) => {
      handleSupTurnStart(ev.payload);
    });
    const unlistenSupModel = listen<{ model: string }>("supervisor://model_changed", (ev) => {
      if (ev.payload.model) setSelectedModel(ev.payload.model);
    });

    invoke<BridgeStatus>("get_bridge_status")
      .then((st) => {
        setStatus(st);
        if (st.active_model) setSelectedModel(st.active_model);
        if (st.state === "Connected") {
          refreshSessions();
          refreshModels();
        }
      })
      .catch(console.error);

    const unlistenStatus = listen<BridgeStatus>("bridge://status", (ev) => {
      const st = ev.payload;
      setStatus(st);
      if (st.active_model) setSelectedModel(st.active_model);
      if (st.state === "Connected") {
        refreshSessions();
        refreshModels();
        const target = reconnectTargetStoredRef.current;
        if (target) {
          reconnectTargetStoredRef.current = null;
          invoke<Record<string, unknown>>("resume_session", { sessionId: target })
            .then((snap) => {
              const rt = String(snap.session_id ?? target);
              const stId = String(snap.stored_session_id ?? snap.resumed ?? target);
              setCanonicalActiveSession(rt, stId);
              setMessages(coerceTranscript((snap.messages as unknown[]) ?? []));
              showToast("Reconnected and resumed active session.");
            })
            .catch(console.error);
        }
      }
    });

    const unlistenDisconnect = listen<BridgeStatus>("bridge:disconnected", () => {
      stopCoalescer();
      setIsStreaming(false);
      setIsStopping(false);
      setActiveToolChip(null);
      reconnectTargetStoredRef.current = activeStoredRef.current;
    });

    const unlistenServerReq = listen<ServerRequestFrame>("bridge://server_request", (ev) => {
      setPendingRequests((prev) => [...prev, ev.payload]);
    });

    const unlistenEvent = listen<GatewayEventEnvelope>("bridge://event", (ev) => {
      const p = ev.payload?.params;
      if (!p?.type) return;
      const evType = p.type;
      const payload = (p.payload ?? {}) as Record<string, unknown>;
      const evSid = p.session_id;

      if (evType !== "session.title" && !matchesActiveSession(evSid)) {
        return;
      }
      if (evSid && matchesActiveSession(evSid)) {
        sessionAliasesRef.current.add(evSid);
      }

      if (evType === "message.start") {
        flushStreamBuffers();
        ensureStreamingMsgId(true);
        setIsStreaming(true);
        isStreamingRef.current = true;
        lastPaintAtRef.current = Date.now();
      } else if (evType === "message.delta") {
        const chunk = payload.text;
        if (typeof chunk === "string" && chunk.length > 0) {
          ensureStreamingMsgId(true);
          deltaBufRef.current += chunk;
        }
      } else if (
        evType === "reasoning.delta" ||
        evType === "thinking.delta" ||
        evType === "reasoning.available"
      ) {
        const chunk = payload.text;
        if (typeof chunk === "string" && chunk.length > 0) {
          ensureStreamingMsgId(true);
          reasoningBufRef.current += chunk;
        }
      } else if (evType === "message.interim") {
        const chunk = payload.text;
        const already = Boolean(payload.already_streamed);
        if (!already && typeof chunk === "string" && chunk.length > 0) {
          flushStreamBuffers();
          const targetId = ensureStreamingMsgId(true);
          lastPaintAtRef.current = Date.now();
          if (targetId) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === targetId
                  ? {
                      ...m,
                      content: m.content ? `${m.content}\n\n${chunk}` : chunk,
                    }
                  : m
              )
            );
          }
        }
      } else if (evType === "tool.start") {
        flushStreamBuffers();
        const targetId = ensureStreamingMsgId(true);
        lastPaintAtRef.current = Date.now();
        const toolId = String(payload.tool_id ?? `tc-${Date.now()}`);
        const name = String(payload.name ?? "tool");
        const args = payload.args as Record<string, unknown> | undefined;
        const context = typeof payload.context === "string" ? payload.context : undefined;
        const argsText =
          typeof payload.args_text === "string"
            ? payload.args_text
            : args
            ? JSON.stringify(args, null, 2)
            : undefined;
        setActiveToolChip(name);
        const newTc: ToolCallRecord = {
          toolId,
          name,
          context,
          argsText,
          filePath: extractFilePathFromArgs(args),
          status: "running",
        };
        setMessages((prev) => {
          const idx = targetId ? prev.findIndex((m) => m.id === targetId) : prev.length - 1;
          if (idx < 0) return prev;
          return prev.map((m, i) => {
            if (i !== idx) return m;
            const list = m.toolCalls ?? [];
            if (list.some((t) => t.toolId === toolId)) return m;
            return { ...m, toolCalls: [...list, newTc] };
          });
        });
      } else if (evType === "tool.progress") {
        const toolId = String(payload.tool_id ?? "");
        const name = String(payload.name ?? "");
        const progressTxt = String(
          payload.summary ?? payload.preview ?? payload.message ?? ""
        ).trim();
        if (!progressTxt) return;
        const targetId = ensureStreamingMsgId(false);
        lastPaintAtRef.current = Date.now();
        setMessages((prev) =>
          prev.map((m) => {
            if (targetId && m.id !== targetId) return m;
            const list = m.toolCalls ?? [];
            let matched = false;
            const updated = list.map((t) => {
              if (
                (toolId && t.toolId === toolId) ||
                (!toolId && name && t.name === name && t.status === "running")
              ) {
                matched = true;
                return { ...t, context: progressTxt };
              }
              return t;
            });
            return matched ? { ...m, toolCalls: updated } : m;
          })
        );
      } else if (evType === "tool.complete") {
        flushStreamBuffers();
        const targetId = ensureStreamingMsgId(true);
        lastPaintAtRef.current = Date.now();
        setActiveToolChip(null);
        const toolId = String(payload.tool_id ?? "");
        const name = String(payload.name ?? "tool");
        const args = payload.args as Record<string, unknown> | undefined;
        const durSec = typeof payload.duration_s === "number" ? payload.duration_s : undefined;
        const inlineDiff =
          typeof payload.inline_diff === "string" ? payload.inline_diff : undefined;
        const spooled = Boolean(payload._spooled);
        const fullBytes = typeof payload._full_bytes === "number" ? payload._full_bytes : undefined;
        const toolLogId =
          typeof payload._tool_log_id === "string" ? payload._tool_log_id : undefined;

        let outputPreview = "";
        if (typeof payload.result_text === "string") {
          outputPreview = payload.result_text;
        } else if (typeof payload.result === "string") {
          outputPreview = payload.result;
        } else if (payload.result !== null && payload.result !== undefined) {
          outputPreview = JSON.stringify(payload.result, null, 2);
        }

        const isErr =
          typeof payload.result === "object" &&
          payload.result !== null &&
          ((payload.result as Record<string, unknown>).ok === false ||
            (payload.result as Record<string, unknown>).success === false ||
            Boolean((payload.result as Record<string, unknown>).error));

        setMessages((prev) =>
          prev.map((m) => {
            if (targetId && m.id !== targetId) return m;
            const list = m.toolCalls ?? [];
            const found = list.some((t) => t.toolId === toolId);
            if (!found) {
              if (!targetId) return m;
              return {
                ...m,
                toolCalls: [
                  ...list,
                  {
                    toolId,
                    name,
                    argsText: args ? JSON.stringify(args, null, 2) : undefined,
                    outputPreview,
                    spooled,
                    fullBytes,
                    toolLogId,
                    inlineDiff,
                    filePath: extractFilePathFromArgs(args),
                    durationMs: durSec !== undefined ? durSec * 1000 : undefined,
                    summary: typeof payload.summary === "string" ? payload.summary : undefined,
                    status: isErr ? "error" : "complete",
                  },
                ],
              };
            }
            return {
              ...m,
              toolCalls: list.map((t) =>
                t.toolId === toolId
                  ? {
                      ...t,
                      outputPreview,
                      spooled,
                      fullBytes,
                      toolLogId,
                      inlineDiff: inlineDiff ?? t.inlineDiff,
                      filePath: t.filePath ?? extractFilePathFromArgs(args),
                      durationMs: durSec !== undefined ? durSec * 1000 : t.durationMs,
                      summary: typeof payload.summary === "string" ? payload.summary : t.summary,
                      status: isErr ? "error" : "complete",
                    }
                  : t
              ),
            };
          })
        );
      } else if (evType === "request.cancel" || evType === "approval.cancelled") {
        lastPaintAtRef.current = Date.now();
        const reqId = payload.id;
        const reqIds = Array.isArray(payload.request_ids)
          ? (payload.request_ids as string[])
          : [];
        setPendingRequests((prev) => {
          const cancelled: SettledRequestRecord[] = [];
          const kept = prev.filter((r) => {
            const match =
              (reqId !== undefined && r.id === reqId) ||
              reqIds.includes(String(r.params?.request_id ?? ""));
            if (match) {
              cancelled.push({
                id: r.id,
                method: r.method,
                summary: String(r.params.command || r.params.path || r.method),
                outcome: "Cancelled",
              });
            }
            return !match;
          });
          if (cancelled.length > 0) {
            setSettledRequests((sr) => [...sr, ...cancelled]);
          }
          return kept;
        });
      } else if (evType === "session.title") {
        const sid = String(payload.session_id ?? "");
        const title = String(payload.title ?? "");
        if (title && matchesActiveSession(sid)) {
          setActiveTitle(title);
        }
        refreshSessions();
      } else if (evType === "message.complete") {
        stopCoalescer();
        setIsStreaming(false);
        isStreamingRef.current = false;
        setIsStopping(false);
        setActiveToolChip(null);
        lastPaintAtRef.current = Date.now();
        const msgId = ensureStreamingMsgId(false);
        const turnStatus = String(payload.status ?? "complete");
        const finalText = typeof payload.text === "string" ? payload.text : "";
        const errText = typeof payload.error === "string" ? payload.error : "";

        if (msgId) {
          setMessages((prev) =>
            prev.map((m) => {
              if (m.id !== msgId) return m;
              if (turnStatus === "error" && errText) {
                return {
                  ...m,
                  role: m.content ? "assistant" : "error",
                  content: m.content ? `${m.content}\n\n**Error:** ${errText}` : errText,
                  status: "error",
                };
              }
              return {
                ...m,
                content:
                  finalText && finalText.length >= m.content.length ? finalText : m.content || finalText,
                status: turnStatus === "interrupted" ? "interrupted" : "complete",
              };
            })
          );
          streamMsgIdRef.current = null;
        }
        refreshSessions();
      } else if (evType === "error") {
        stopCoalescer();
        streamMsgIdRef.current = null;
        deltaBufRef.current = "";
        reasoningBufRef.current = "";
        setIsStreaming(false);
        isStreamingRef.current = false;
        setIsStopping(false);
        setActiveToolChip(null);
        lastPaintAtRef.current = Date.now();
        const msg = String(payload.message ?? "Session error");
        setMessages((prev) => [
          ...prev,
          { id: nextMsgId("err"), role: "error", content: msg, status: "error" },
        ]);
      }
    });

    const onWindowFocus = () => {
      flushStreamBuffers();
      reconcileActiveTurn();
    };
    const onVisChange = () => {
      if (document.visibilityState === "visible") {
        flushStreamBuffers();
        reconcileActiveTurn();
      }
    };
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("visibilitychange", onVisChange);

    // Lightweight 1.5s fallback state-check only while streaming AND no event painted in >= 1.5s
    const stallFallbackTimer = window.setInterval(() => {
      if (isStreamingRef.current && Date.now() - lastPaintAtRef.current >= 1450) {
        reconcileActiveTurn();
      }
    }, 1500);

    return () => {
      window.clearInterval(stallFallbackTimer);
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("visibilitychange", onVisChange);
      stopCoalescer();
      unlistenSup.then((f) => f());
      unlistenSupFocus.then((f) => f());
      unlistenSupTurnStarted.then((f) => f());
      unlistenSupPrompt.then((f) => f());
      unlistenSupModel.then((f) => f());
      unlistenStatus.then((f) => f());
      unlistenDisconnect.then((f) => f());
      unlistenServerReq.then((f) => f());
      unlistenEvent.then((f) => f());
    };
  }, [
    ensureStreamingMsgId,
    flushStreamBuffers,
    matchesActiveSession,
    reconcileActiveTurn,
    refreshModels,
    refreshSessions,
    setCanonicalActiveSession,
    showToast,
    startCoalescer,
    stopCoalescer,
  ]);

  const handleNewChat = () => {
    stopCoalescer();
    streamMsgIdRef.current = null;
    lastSupTurnKeyRef.current = "";
    setIsStreaming(false);
    isStreamingRef.current = false;
    setCanonicalActiveSession(null, null);
    setActiveTitle("New Conversation");
    setMessages([]);
    setPendingRequests([]);
    setSettledRequests([]);
  };

  const handleSelectSession = async (storedId: string) => {
    if (matchesActiveSession(storedId) && isStreamingRef.current) {
      await reconcileActiveTurn();
      return;
    }
    try {
      const snap = await invoke<Record<string, unknown>>("resume_session", {
        sessionId: storedId,
      });
      const rtId = String(snap.session_id ?? storedId);
      const stId = String(snap.stored_session_id ?? snap.resumed ?? storedId);
      const info = (snap.info ?? {}) as Record<string, unknown>;
      const listMatch = sessions.find((s) => s.id === storedId);
      setCanonicalActiveSession(rtId, stId);
      setActiveTitle(String(info.title || listMatch?.title || "Session"));
      streamMsgIdRef.current = null;
      setMessages(coerceTranscript((snap.messages as unknown[]) ?? []));
      setPendingRequests((snap.open_requests as ServerRequestFrame[]) ?? []);
      setSettledRequests([]);
      await reconcileActiveTurn();
    } catch (err) {
      showToast(`Failed to resume session: ${String(err)}`);
    }
  };

  const handleRenameSession = async (id: string, title: string) => {
    try {
      const isLive = id === activeStoredId || id === activeRuntimeId;
      const targetId = isLive && activeRuntimeId ? activeRuntimeId : id;
      await invoke("rename_session", { sessionId: targetId, title, isLive });
      if (id === activeStoredId) setActiveTitle(title);
      await refreshSessions();
    } catch (err) {
      showToast(`Rename failed: ${String(err)}`);
    }
  };

  const handleDeleteSession = async (storedId: string) => {
    try {
      const rtToClose = storedId === activeStoredId ? activeRuntimeId : null;
      await invoke("delete_session", {
        storedSessionId: storedId,
        activeRuntimeId: rtToClose,
      });
      if (storedId === activeStoredId) {
        handleNewChat();
      }
      await refreshSessions();
      showToast("Session deleted.");
    } catch (err) {
      showToast(`Delete failed: ${String(err)}`);
    }
  };

  const handleExportSession = async (storedId: string, title: string, format: "md" | "json") => {
    try {
      const targetId = storedId === activeStoredId && activeRuntimeId ? activeRuntimeId : storedId;
      const savedPath = await invoke<string>("export_session", {
        sessionId: targetId,
        storedSessionId: storedId,
        title,
        format,
      });
      showToast(`Exported to ${savedPath}`);
    } catch (err) {
      showToast(`Export failed: ${String(err)}`);
    }
  };

  const handleSend = async () => {
    const text = composerText.trim();
    if (!text || isStreaming) return;
    setComposerText("");

    let runtimeId = activeRuntimeId;
    if (!runtimeId) {
      try {
        const created = await invoke<Record<string, unknown>>("create_session", {
          model: selectedModel || null,
          provider: status?.active_provider || null,
        });
        runtimeId = String(created.session_id);
        const storedId = String(created.stored_session_id ?? runtimeId);
        setCanonicalActiveSession(runtimeId, storedId);
        setActiveTitle(text.slice(0, 48));
      } catch (err) {
        setMessages((prev) => [
          ...prev,
          {
            id: `err-${Date.now()}`,
            role: "error",
            content: `Session create failed: ${String(err)}`,
            status: "error",
          },
        ]);
        return;
      }
    }

    const userMsgId = nextMsgId("u");
    const assistantMsgId = nextMsgId("a");
    deltaBufRef.current = "";
    reasoningBufRef.current = "";
    streamMsgIdRef.current = null;
    const nextMsgs: ChatMessage[] = [
      ...messagesRef.current,
      { id: userMsgId, role: "user", content: text, status: "complete" },
      { id: assistantMsgId, role: "assistant", content: "", toolCalls: [], status: "streaming" },
    ];
    messagesRef.current = nextMsgs;
    setMessages(nextMsgs);

    setIsStreaming(true);
    isStreamingRef.current = true;
    setIsStopping(false);
    lastPaintAtRef.current = Date.now();
    startCoalescer(assistantMsgId);

    try {
      await invoke("submit_prompt", { sessionId: runtimeId, text });
    } catch (err) {
      stopCoalescer();
      streamMsgIdRef.current = null;
      deltaBufRef.current = "";
      reasoningBufRef.current = "";
      setIsStreaming(false);
      isStreamingRef.current = false;
      setMessages((prev) =>
        prev.map((m) =>
          m.id === assistantMsgId
            ? { ...m, role: "error", content: String(err), status: "error" }
            : m
        )
      );
    }
  };

  const handleStop = async () => {
    if (!activeRuntimeId || isStopping) return;
    setIsStopping(true);
    try {
      await invoke("interrupt_session", { sessionId: activeRuntimeId });
    } catch (err) {
      showToast(`Interrupt error: ${String(err)}`);
      setIsStopping(false);
    }
  };

  const handleRespondServerRequest = async (
    req: ServerRequestFrame,
    result: Record<string, unknown>,
    outcome: SettledRequestRecord["outcome"]
  ) => {
    setPendingRequests((prev) => prev.filter((r) => r.id !== req.id));
    setSettledRequests((prev) => [
      ...prev,
      {
        id: req.id,
        method: req.method,
        summary: String(req.params.command || req.params.path || req.params.host || req.method),
        outcome,
      },
    ]);
    try {
      await invoke("respond_server_request", { id: req.id, result });
    } catch (err) {
      showToast(`Failed to send response: ${String(err)}`);
    }
  };

  const handleModelChange = async (nextModel: string) => {
    setSelectedModel(nextModel);
    try {
      await invoke("set_active_model", {
        model: nextModel,
        sessionId: activeRuntimeId,
      });
      showToast(`Model set to ${nextModel}`);
    } catch (err) {
      showToast(`Model switch failed: ${String(err)}`);
    }
  };

  const handleSimulateStreamAndInterrupt = () => {
    const id = `sim-${Date.now()}`;
    setMessages((prev) => [
      ...prev,
      { id: `sim-u-${Date.now()}`, role: "user", content: "Simulated coalescing & interrupt probe", status: "complete" },
      { id, role: "assistant", content: "", status: "streaming" },
    ]);
    setIsStreaming(true);
    startCoalescer(id);
    let tick = 0;
    const t = window.setInterval(() => {
      tick++;
      deltaBufRef.current += `TokenChunk_${tick} `;
      if (tick >= 12) {
        window.clearInterval(t);
        stopCoalescer();
        setIsStreaming(false);
        setMessages((prev) =>
          prev.map((m) => (m.id === id ? { ...m, status: "interrupted" } : m))
        );
      }
    }, 15);
  };

  const dotClass =
    status?.state === "Connected"
      ? "dot dot-ok"
      : status?.state === "Error" || status?.state === "Disconnected"
      ? "dot dot-err"
      : "dot dot-warn";

  const modelOptions: Array<{ id: string; label: string; role?: string }> = [];
  const seenModelIds = new Set<string>();
  for (const m of APPROVED_FREE_TEXT_MODELS) {
    seenModelIds.add(m.id);
    modelOptions.push(m);
  }
  for (const p of providers) {
    for (const m of p.models ?? []) {
      const id = typeof m === "string" ? m : m.id || m.name || "";
      if (!id || seenModelIds.has(id)) continue;
      if (freeModelsOnly && !isFreeOrLocalModel(id)) continue;
      seenModelIds.add(id);
      modelOptions.push({
        id,
        label: (typeof m === "object" && m.label) || formatModelLabel(id),
      });
    }
  }
  const activeModelId = selectedModel || status?.active_model || APPROVED_FREE_TEXT_MODELS[0].id;
  if (activeModelId && !seenModelIds.has(activeModelId) && (!freeModelsOnly || isFreeOrLocalModel(activeModelId))) {
    modelOptions.unshift({ id: activeModelId, label: formatModelLabel(activeModelId) });
  }

  if (viewMode === "control") {
    return (
      <>
        <ControlCenter
          initialSection={controlSection}
          status={status}
          freeModelsOnly={freeModelsOnly}
          onFreeModelsOnlyChange={setFreeModelsOnly}
          onOpenDiagnostics={() => {
            setViewMode("workbench");
            setDiagOpen(true);
          }}
          onOpenShortcuts={() => setShortcutsOpen(true)}
          onBack={() => setViewMode("workbench")}
          onConfigUpdated={() => {
            invoke<BridgeStatus>("get_bridge_status").then(setStatus).catch(console.error);
            refreshModels();
          }}
        />
        <ShortcutsModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      </>
    );
  }

  const isConnected = status?.state === "Connected";
  const isSupVisible = Boolean(
    supStatus?.linked || supStatus?.active_session_id || supStatus?.human_takeover_paused
  );

  return (
    <div
      className="workbench-shell"
      onClick={() => {
        if (modelMenuOpen) setModelMenuOpen(false);
      }}
    >
      <header className="header-bar">
        <div className="header-group header-group-left">
          <span className="brand-wordmark">HERMES</span>
          <span className={`pill ${isConnected ? "pill-conn-ok" : "pill-conn-boot"}`}>
            <span className={dotClass} />
            {status?.state ?? "Starting"}
          </span>
          {isSupVisible && supStatus && (
            <span
              className={`pill ${
                supStatus.human_takeover_paused ? "pill-sup-paused" : "pill-sup-active"
              }`}
              data-testid="supervisor-pill"
            >
              {supStatus.human_takeover_paused
                ? "Supervisor Paused — Human Control"
                : "AG Supervisor Linked · Active"}
            </span>
          )}
          {status?.state === "Disconnected" && (
            <button
              type="button"
              className="btn-primary-sm"
              onClick={() => {
                reconnectTargetStoredRef.current = activeStoredRef.current;
                invoke("restart_bridge");
              }}
            >
              Reconnect
            </button>
          )}
          {editingHeaderTitle ? (
            <form
              onSubmit={async (e) => {
                e.preventDefault();
                const next = headerTitleDraft.trim();
                if (next && activeStoredId) {
                  await handleRenameSession(activeStoredId, next);
                } else if (next) {
                  setActiveTitle(next);
                }
                setEditingHeaderTitle(false);
              }}
            >
              <input
                autoFocus
                className="session-rename-input"
                value={headerTitleDraft}
                onChange={(e) => setHeaderTitleDraft(e.target.value)}
                onBlur={() => setEditingHeaderTitle(false)}
              />
            </form>
          ) : (
            <button
              type="button"
              className="header-title-btn"
              title="Click to rename active session"
              onClick={() => {
                setHeaderTitleDraft(activeTitle);
                setEditingHeaderTitle(true);
              }}
            >
              {activeTitle}
            </button>
          )}
        </div>

        <div className="header-center-slot" onClick={(e) => e.stopPropagation()}>
          <div className="model-pill-wrap">
            <button
              type="button"
              className="model-pill-btn"
              data-testid="model-pill-btn"
              title={activeModelId}
              onClick={() => setModelMenuOpen((o) => !o)}
            >
              <span>{formatModelLabel(activeModelId)}</span>
              <IconChevronDown size={11} />
            </button>
            {modelMenuOpen && (
              <div className="model-popover" data-testid="model-popover">
                <div className="model-popover-head">
                  <span>{freeModelsOnly ? "APPROVED FREE MODELS" : "AVAILABLE MODELS"}</span>
                </div>
                <div className="model-popover-list">
                  {modelOptions.map((m) => (
                    <button
                      key={m.id}
                      type="button"
                      className={`model-popover-item ${activeModelId === m.id ? "model-popover-active" : ""}`}
                      onClick={() => {
                        setModelMenuOpen(false);
                        handleModelChange(m.id);
                      }}
                    >
                      <span className="model-popover-label">{m.label}</span>
                      {m.role && <span className="model-popover-tag">{m.role}</span>}
                    </button>
                  ))}
                </div>
              </div>
            )}
          </div>
          {isSupVisible && supStatus && (
            <button
              type="button"
              data-testid="supervisor-takeover-btn"
              className={
                supStatus.human_takeover_paused ? "btn-primary-sm" : "btn-takeover"
              }
              onClick={async () => {
                const next = await invoke<SupervisorStatusView>("set_supervisor_paused", {
                  paused: !supStatus.human_takeover_paused,
                });
                setSupStatus(next);
              }}
            >
              {supStatus.human_takeover_paused ? "Resume Supervisor" : "Pause / Take Over"}
            </button>
          )}
        </div>

        <div className="header-group header-group-right">
          <button
            type="button"
            className="btn-ghost"
            title="Hermes Control Center (Ctrl+,)"
            data-testid="open-control-center"
            onClick={() => {
              setControlSection("models");
              setViewMode("control");
            }}
          >
            Settings
          </button>
          <button
            type="button"
            className={`btn-ghost ${rightOpen ? "btn-ghost-active" : ""}`}
            onClick={() => {
              setRightOpen((o) => {
                if (o) {
                  setPreview((p) => ({ ...p, webActive: false }));
                }
                return !o;
              });
            }}
            title="Toggle Preview Rail (Ctrl+\)"
          >
            Preview
          </button>
          <button
            type="button"
            className={`btn-ghost ${termOpen ? "btn-ghost-active" : ""}`}
            title="Toggle Raw CLI Terminal Drawer (Ctrl+J)"
            data-testid="toggle-terminal"
            onClick={() => setTermOpen((o) => !o)}
          >
            Terminal
          </button>
        </div>
      </header>

      <div className="workbench">
        <SessionSidebar
          open={leftOpen}
          onToggle={() => setLeftOpen((o) => !o)}
          sessions={sessions}
          activeStoredId={activeStoredId}
          searchInputRef={searchInputRef}
          workspaceRoot={workspaceRoot}
          onChangeWorkspaceRoot={setWorkspaceRoot}
          onOpenFile={openPreviewFile}
          onNewChat={handleNewChat}
          onSelectSession={handleSelectSession}
          onRenameSession={handleRenameSession}
          onDeleteSession={handleDeleteSession}
          onExportSession={handleExportSession}
        />

        <div className="workbench-right-col">
          <div className="workbench-panes-row">
            <main className="center-stage">
              {status && status.runtime_ok === false && (
                <div className="notice-banner" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
                  <span>
                    <strong>Auth Required ({status.active_provider ?? "provider"}):</strong>{" "}
                    {status.runtime_error ?? "No usable credentials found. Run `hermes setup`."}
                  </span>
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={() => {
                      setControlSection("secrets");
                      setViewMode("control");
                    }}
                  >
                    Configure Provider →
                  </button>
                </div>
              )}

              {toastMsg && <div className="toast-banner">{toastMsg}</div>}

              <ChatStage
                messages={messages}
                isStreaming={isStreaming}
                isStopping={isStopping}
                activeToolChip={activeToolChip}
                pendingRequests={pendingRequests}
                settledRequests={settledRequests}
                composerText={composerText}
                activeTitle={activeTitle}
                isSupervisorActive={isSupVisible}
                onComposerChange={setComposerText}
                onSend={handleSend}
                onStop={handleStop}
                onRespondServerRequest={handleRespondServerRequest}
                onOpenPreviewFile={openPreviewFile}
                onOpenPreviewDiff={openPreviewDiff}
              />

              <DiagnosticsDrawer
                open={diagOpen}
                onClose={() => setDiagOpen(false)}
                status={status}
                totalMessages={messages.length}
                activeSupervisorSessionId={supStatus?.active_session_id}
                onLoadStressTranscript={() => setMessages(buildStressTranscript(200))}
                onSimulateStreamAndInterrupt={handleSimulateStreamAndInterrupt}
              />
            </main>

            <PreviewRail
              open={rightOpen}
              width={rightWidth}
              onWidthChange={setRightWidth}
              onClose={() => {
                setPreview((p) => ({ ...p, webActive: false }));
                setRightOpen(false);
              }}
              preview={preview}
              workspaceRoot={workspaceRoot}
              supervisorStatus={supStatus}
              liveMessages={messages}
              activeTitle={activeTitle}
              isStreaming={isStreaming}
              onTabChange={(tab) =>
                setPreview((p) => ({
                  ...p,
                  tab,
                  webActive: tab === "web" ? p.webActive : false,
                }))
              }
              onWebUrlChange={(webUrl) => setPreview((p) => ({ ...p, webUrl }))}
              onWebActiveChange={(webActive) => setPreview((p) => ({ ...p, webActive }))}
            />
          </div>

          <TerminalDrawer
            open={termOpen}
            cwd={workspaceRoot}
            onHide={() => setTermOpen(false)}
          />
        </div>

        <ShortcutsModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
      </div>
    </div>
  );
}
