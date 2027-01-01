import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

interface TerminalDrawerProps {
  open: boolean;
  cwd: string;
  onHide: () => void;
}

interface PtySpawnResult {
  pty_id: string;
  pid: number;
  mode: string;
}

export function TerminalDrawer({ open, cwd, onHide }: TerminalDrawerProps) {
  const [mode, setMode] = useState<"hermes_cli" | "hermes_shell">("hermes_cli");
  const [ptyId, setPtyId] = useState<string | null>(null);
  const [pid, setPid] = useState<number | null>(null);
  const [bootState, setBootState] = useState<"idle" | "booting" | "ready" | "exited">("idle");
  const [height, setHeight] = useState(260);
  const [maximized, setMaximized] = useState(false);

  const containerRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const roRef = useRef<ResizeObserver | null>(null);
  const onDataDisposeRef = useRef<{ dispose: () => void } | null>(null);
  const ptyIdRef = useRef<string | null>(null);
  const spawningRef = useRef(false);

  useEffect(() => {
    ptyIdRef.current = ptyId;
  }, [ptyId]);

  const disposeTerminal = useCallback(() => {
    if (roRef.current) {
      roRef.current.disconnect();
      roRef.current = null;
    }
    if (onDataDisposeRef.current) {
      onDataDisposeRef.current.dispose();
      onDataDisposeRef.current = null;
    }
    if (fitRef.current) {
      fitRef.current.dispose();
      fitRef.current = null;
    }
    if (termRef.current) {
      termRef.current.dispose();
      termRef.current = null;
    }
    if (containerRef.current) {
      containerRef.current.innerHTML = "";
    }
  }, []);

  const initXtermIfNeeded = useCallback(() => {
    if (termRef.current || !containerRef.current) return;
    const term = new Terminal({
      scrollback: 2000,
      fontFamily: '"JetBrains Mono", "Cascadia Mono", Consolas, monospace',
      fontSize: 13,
      lineHeight: 1.35,
      cursorBlink: false,
      theme: {
        background: "#090909",
        foreground: "#F5F5F7",
        cursor: "#0A84FF",
        selectionBackground: "#0D1D30",
        black: "#161616",
        red: "#FF3B30",
        green: "#30D158",
        yellow: "#FF9F0A",
        blue: "#0A84FF",
        magenta: "#BF5AF2",
        cyan: "#64D2FF",
        white: "#F5F5F7",
      },
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(containerRef.current);
    fitAddon.fit();

    onDataDisposeRef.current = term.onData((data) => {
      if (ptyIdRef.current) {
        invoke("pty_write", { ptyId: ptyIdRef.current, data }).catch(console.error);
      }
    });

    let resizeTimer: number | null = null;
    const ro = new ResizeObserver(() => {
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        if (!fitRef.current || !termRef.current) return;
        fitRef.current.fit();
        if (ptyIdRef.current) {
          invoke("pty_resize", {
            ptyId: ptyIdRef.current,
            cols: termRef.current.cols,
            rows: termRef.current.rows,
          }).catch(() => {});
        }
      }, 50);
    });
    ro.observe(containerRef.current);

    termRef.current = term;
    fitRef.current = fitAddon;
    roRef.current = ro;
  }, []);

  const spawnConPty = useCallback(
    async (targetMode: "hermes_cli" | "hermes_shell") => {
      if (spawningRef.current) return;
      spawningRef.current = true;
      try {
        initXtermIfNeeded();
        fitRef.current?.fit();
        const cols = termRef.current?.cols || 100;
        const rows = termRef.current?.rows || 24;

        if (ptyIdRef.current) {
          await invoke("pty_kill", { ptyId: ptyIdRef.current }).catch(() => {});
          ptyIdRef.current = null;
          setPtyId(null);
          setPid(null);
        }

        termRef.current?.clear();
        setBootState("booting");

        const res = await invoke<PtySpawnResult>("pty_spawn", {
          mode: targetMode,
          cols,
          rows,
          cwd,
        });
        ptyIdRef.current = res.pty_id;
        setPtyId(res.pty_id);
        setPid(res.pid);
      } catch (e) {
        termRef.current?.writeln(`\r\n[ConPTY spawn error: ${String(e)}]`);
        setBootState("exited");
      } finally {
        spawningRef.current = false;
      }
    },
    [cwd, initXtermIfNeeded]
  );

  useEffect(() => {
    if (open) {
      initXtermIfNeeded();
      if (!ptyIdRef.current && !spawningRef.current) {
        spawnConPty(mode);
      } else {
        requestAnimationFrame(() => {
          fitRef.current?.fit();
          if (ptyIdRef.current && termRef.current) {
            invoke("pty_resize", {
              ptyId: ptyIdRef.current,
              cols: termRef.current.cols,
              rows: termRef.current.rows,
            }).catch(() => {});
          }
          termRef.current?.focus();
        });
      }
    }
  }, [open, mode, initXtermIfNeeded, spawnConPty]);

  useEffect(() => {
    const unlistenOut = listen<{ pty_id: string; data: string }>("pty://output", (ev) => {
      if (ev.payload.pty_id !== ptyIdRef.current) return;
      setBootState("ready");
      termRef.current?.write(ev.payload.data);
    });
    const unlistenExit = listen<{ pty_id: string }>("pty://exit", (ev) => {
      if (ev.payload.pty_id !== ptyIdRef.current) return;
      setBootState("exited");
      termRef.current?.writeln("\r\n[ConPTY process exited]");
      ptyIdRef.current = null;
      setPtyId(null);
      setPid(null);
    });
    return () => {
      unlistenOut.then((f) => f());
      unlistenExit.then((f) => f());
      disposeTerminal();
    };
  }, [disposeTerminal]);

  const handleKillAndClose = async () => {
    const id = ptyIdRef.current;
    ptyIdRef.current = null;
    setPtyId(null);
    setPid(null);
    setBootState("idle");
    if (id) {
      await invoke("pty_kill", { ptyId: id }).catch(console.error);
    }
    disposeTerminal();
    onHide();
  };

  const sendCommand = (cmd: string) => {
    if (!ptyIdRef.current) return;
    invoke("pty_write", { ptyId: ptyIdRef.current, data: `${cmd}\r` }).catch(console.error);
    termRef.current?.focus();
  };

  const startDrag = (e: React.MouseEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const startH = height;
    const onMove = (ev: MouseEvent) => {
      const next = Math.max(150, Math.min(540, startH + (startY - ev.clientY)));
      setHeight(next);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <section
      className="term-drawer"
      data-testid="terminal-drawer"
      style={{
        display: open ? "flex" : "none",
        height: maximized ? "68%" : `${height}px`,
      }}
    >
      <div className="term-splitter" onMouseDown={startDrag} title="Drag to resize terminal" />
      <header className="term-header">
        <div className="term-header-left">
          <span className="term-badge">HERMES CLI · ConPTY</span>
          <button
            type="button"
            className={`term-link-btn ${mode === "hermes_cli" ? "term-link-active" : ""}`}
            onClick={() => {
              setMode("hermes_cli");
              spawnConPty("hermes_cli");
            }}
          >
            CLI
          </button>
          <button
            type="button"
            className={`term-link-btn ${mode === "hermes_shell" ? "term-link-active" : ""}`}
            onClick={() => {
              setMode("hermes_shell");
              spawnConPty("hermes_shell");
            }}
          >
            Hermes Shell
          </button>
          <button type="button" className="term-link-btn" onClick={() => sendCommand("hermes doctor")}>
            /doctor
          </button>
          <button type="button" className="term-link-btn" onClick={() => sendCommand("/status")}>
            /status
          </button>
          <button type="button" className="term-link-btn" onClick={() => termRef.current?.clear()}>
            Clear
          </button>
          <span className="term-status-txt" data-testid="term-status-pill">
            <span
              className={`dot ${
                bootState === "ready"
                  ? "dot-ok"
                  : bootState === "booting"
                  ? "dot-warn"
                  : "dot-err"
              }`}
            />
            {bootState === "booting"
              ? "Booting..."
              : bootState === "ready"
              ? `PID ${pid}`
              : bootState === "exited"
              ? "Exited"
              : "Idle"}
          </span>
        </div>

        <div className="term-header-actions">
          <button
            type="button"
            className="term-link-btn"
            onClick={() => setMaximized((m) => !m)}
            title="Maximize / Restore"
          >
            {maximized ? "Restore" : "Maximize"}
          </button>
          <button type="button" className="term-link-btn" onClick={onHide} title="Hide Keep Warm (Ctrl+J)">
            Hide Warm
          </button>
          <button
            type="button"
            className="term-link-danger"
            data-testid="term-kill-close"
            onClick={handleKillAndClose}
            title="Terminate ConPTY Process & Close"
          >
            Kill & Close
          </button>
        </div>
      </header>

      <div
        ref={containerRef}
        className="term-xterm-host"
        data-testid="term-xterm-host"
      />
    </section>
  );
}
