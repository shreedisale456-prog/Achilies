import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BridgeStatus } from "../types";

interface DiagnosticsDrawerProps {
  open: boolean;
  onClose: () => void;
  status: BridgeStatus | null;
  totalMessages: number;
  activeSupervisorSessionId?: string | null;
  onLoadStressTranscript: () => void;
  onSimulateStreamAndInterrupt: () => void;
}

export function DiagnosticsDrawer({
  open,
  onClose,
  status,
  totalMessages,
  activeSupervisorSessionId,
  onLoadStressTranscript,
  onSimulateStreamAndInterrupt,
}: DiagnosticsDrawerProps) {
  const [rpcOutput, setRpcOutput] = useState("No probe run yet.");
  const [domCount, setDomCount] = useState<number | null>(null);

  if (!open) return null;

  const measureDom = () => {
    const nodes = document.querySelectorAll("[data-msg-id]").length;
    setDomCount(nodes);
  };

  return (
    <div className="diag-overlay">
      <div className="diag-panel">
        <div className="rail-header">
          <span>BRIDGE DIAGNOSTICS</span>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>

        <div className="diag-body">
          <div className="kv-grid">
            <span className="kv-key">State</span>
            <span className="kv-val">{status?.state ?? "-"}</span>

            <span className="kv-key">Root PID / Job PIDs</span>
            <span className="kv-val">
              {status?.pid ?? "-"} / [{(status?.job_pids ?? []).join(", ")}]
            </span>

            <span className="kv-key">Runtime Auth Ready</span>
            <span className="kv-val">
              {status?.runtime_ok === null
                ? "Checking..."
                : status?.runtime_ok
                ? "OK"
                : `False (${status?.runtime_error ?? "No credentials"})`}
            </span>

            <span className="kv-key">HERMES_HOME</span>
            <span className="kv-val">{status?.hermes_home ?? "-"}</span>

            <span className="kv-key">Python</span>
            <span className="kv-val">{status?.python_exe ?? "-"}</span>

            <span className="kv-key">Messages / Mounted DOM</span>
            <span className="kv-val">
              {totalMessages} loaded | {domCount ?? "?"} mounted `[data-msg-id]` nodes
            </span>
          </div>

          <div className="btn-row" style={{ marginTop: 12, marginBottom: 10 }}>
            <button
              type="button"
              onClick={async () => {
                const res = await invoke("rpc_ping_status");
                setRpcOutput(JSON.stringify(res, null, 2));
              }}
            >
              RPC Ping & Setup
            </button>
            <button
              type="button"
              onClick={async () => {
                const res = await invoke("get_process_tree_stats");
                setRpcOutput(JSON.stringify(res, null, 2));
              }}
            >
              Job Tree PIDs
            </button>
            <button
              type="button"
              onClick={async () => {
                await invoke("restart_bridge");
                setRpcOutput("Bridge restarted.");
              }}
            >
              Restart Bridge
            </button>
            <button type="button" onClick={measureDom}>
              Count Mounted DOM Nodes
            </button>
            {import.meta.env.DEV && (
              <>
                <button
                  type="button"
                  className="btn-primary-sm"
                  onClick={() => {
                    onLoadStressTranscript();
                    setTimeout(measureDom, 150);
                  }}
                >
                  Load 200-Msg Stress Fixture
                </button>
                <button type="button" onClick={onSimulateStreamAndInterrupt}>
                  Verify 40ms Coalesce + Stop
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    await invoke("probe_phase3_tool_and_approval");
                    setRpcOutput("Dispatched 24KB spooled tool + approval card probe.");
                  }}
                >
                  Probe Tool Spool + Approval
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const reqId = await invoke<string>("probe_phase6_denylist_approval", {
                      sessionId: activeSupervisorSessionId || "sup-probe",
                    });
                    setRpcOutput(`Injected prohibited approval ${reqId} for denylist test.`);
                  }}
                >
                  Probe Denylist Approval
                </button>
              </>
            )}
          </div>

          <pre className="json-box">{rpcOutput}</pre>
        </div>
      </div>
    </div>
  );
}
