import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BRIDGE_FILE = path.resolve(__dirname, "..", ".runtime", "supervisor-bridge.json");

const TOOLS = [
  {
    name: "hermes_health",
    description: "Check Hermes Desktop loopback bridge health, provider/model readiness, active workspace, takeover lock, and turn budget.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "hermes_list_models",
    description: "List available Hermes inference providers and models.",
    inputSchema: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "hermes_set_model",
    description: "Switch the active Hermes model globally or for a specific session.",
    inputSchema: {
      type: "object",
      properties: {
        model: { type: "string", description: "Target model identifier" },
        session_id: { type: "string", description: "Optional runtime session ID" },
      },
      required: ["model"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_create_task_session",
    description: "Create a new [AG-Sup] tagged session inside the live Hermes Desktop window.",
    inputSchema: {
      type: "object",
      properties: {
        title: { type: "string", description: "Short task title" },
        model: { type: "string", description: "Optional model override" },
        focus_ui: { type: "boolean", description: "Focus the session in Hermes Desktop UI (default true)" },
      },
      required: ["title"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_submit_task",
    description: "Submit a prompt turn to an existing Hermes session with optional bounded long-poll wait_ms (up to 25000ms).",
    inputSchema: {
      type: "object",
      properties: {
        session_id: { type: "string" },
        prompt: { type: "string" },
        wait_ms: { type: "integer", minimum: 0, maximum: 25000 },
      },
      required: ["session_id", "prompt"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_get_task_state",
    description: "Read current turn status, capped assistant text, tool call summaries, pending approvals, and usage stats.",
    inputSchema: {
      type: "object",
      properties: { session_id: { type: "string" } },
      required: ["session_id"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_resolve_approval",
    description: "Resolve a pending tool approval request (once, session, or deny) subject to policy & Rust Denylist.",
    inputSchema: {
      type: "object",
      properties: {
        request_id: { type: "string" },
        choice: { type: "string", enum: ["once", "session", "deny"] },
      },
      required: ["request_id", "choice"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_interrupt_task",
    description: "Interrupt an active streaming Hermes turn cleanly.",
    inputSchema: {
      type: "object",
      properties: { session_id: { type: "string" } },
      required: ["session_id"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_read_tool_output",
    description: "Read a chunk of a >16 KB spooled tool log by call_id.",
    inputSchema: {
      type: "object",
      properties: {
        call_id: { type: "string" },
        offset: { type: "integer", minimum: 0 },
        limit: { type: "integer", minimum: 1, maximum: 16384 },
      },
      required: ["call_id"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_dispatch_workers",
    description:
      "Dispatch up to 3 concurrent subtasks into an active [AG-Sup] Hermes session via native delegate_task, returning a structured JSON summary per worker. Enforces Free-Only Model Lock, Rust Denylist, and max 3 tasks.",
    inputSchema: {
      type: "object",
      properties: {
        session_id: { type: "string", description: "Target [AG-Sup] runtime or stored session ID" },
        model: { type: "string", description: "Optional :free or local model override for the session" },
        wait_ms: { type: "integer", minimum: 0, maximum: 25000, description: "Optional bounded wait in ms" },
        tasks: {
          type: "array",
          minItems: 1,
          maxItems: 3,
          items: {
            type: "object",
            properties: {
              label: { type: "string", description: "Short worker label" },
              goal: { type: "string", description: "Self-contained worker goal" },
              context: { type: "string", description: "Optional background context" },
              model: { type: "string", description: "Optional :free or local model identifier for policy check" },
            },
            required: ["goal"],
            additionalProperties: false,
          },
        },
      },
      required: ["session_id", "tasks"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_get_workers_state",
    description: "Inspect live status, elapsed time, tool counts, last action, and completion summaries of parallel Hermes workers in a session.",
    inputSchema: {
      type: "object",
      properties: { session_id: { type: "string" } },
      required: ["session_id"],
      additionalProperties: false,
    },
  },
  {
    name: "hermes_control_worker",
    description: "Steer or stop a running parallel Hermes worker (or stop all workers in the session).",
    inputSchema: {
      type: "object",
      properties: {
        session_id: { type: "string" },
        action: { type: "string", enum: ["steer", "stop", "stop_all"] },
        worker_id: { type: "string", description: "Target subagent/worker ID (required for steer; optional for stop)" },
        message: { type: "string", description: "Steering instruction (required when action='steer')" },
      },
      required: ["session_id", "action"],
      additionalProperties: false,
    },
  },
];

function readDescriptor() {
  if (!fs.existsSync(BRIDGE_FILE)) {
    throw new Error("Hermes Desktop is not running. Launch hermes-desktop.exe first.");
  }
  const raw = fs.readFileSync(BRIDGE_FILE, "utf8");
  return JSON.parse(raw);
}

function requestBridge(method, path, bodyObj) {
  let desc;
  try {
    desc = readDescriptor();
  } catch (err) {
    return Promise.reject(err);
  }
  return new Promise((resolve, reject) => {
    const bodyStr = bodyObj ? JSON.stringify(bodyObj) : "";
    const req = http.request(
      {
        hostname: "127.0.0.1",
        port: desc.port,
        path,
        method,
        headers: {
          Authorization: `Bearer ${desc.token}`,
          "Content-Type": "application/json",
          ...(bodyStr ? { "Content-Length": Buffer.byteLength(bodyStr) } : {}),
        },
        timeout: 30000,
      },
      (res) => {
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          let parsed;
          try {
            parsed = JSON.parse(text);
          } catch {
            parsed = { raw: text };
          }
          resolve({ status: res.statusCode || 500, body: parsed });
        });
      }
    );
    req.on("error", () => {
      reject(new Error("Hermes Desktop is not running. Launch hermes-desktop.exe first."));
    });
    req.on("timeout", () => {
      req.destroy(new Error("Request to Hermes Desktop timed out."));
    });
    if (bodyStr) req.write(bodyStr);
    req.end();
  });
}

async function handleToolCall(name, args = {}) {
  let resp;
  if (name === "hermes_health") {
    resp = await requestBridge("GET", "/v1/health");
  } else if (name === "hermes_list_models") {
    resp = await requestBridge("GET", "/v1/models");
  } else if (name === "hermes_set_model") {
    resp = await requestBridge("POST", "/v1/models/select", args);
  } else if (name === "hermes_create_task_session") {
    resp = await requestBridge("POST", "/v1/sessions", args);
  } else if (name === "hermes_submit_task") {
    resp = await requestBridge("POST", "/v1/tasks/submit", args);
  } else if (name === "hermes_get_task_state") {
    resp = await requestBridge("GET", `/v1/tasks/${encodeURIComponent(args.session_id)}/state`);
  } else if (name === "hermes_resolve_approval") {
    resp = await requestBridge("POST", `/v1/approvals/${encodeURIComponent(args.request_id)}`, {
      choice: args.choice,
    });
  } else if (name === "hermes_interrupt_task") {
    resp = await requestBridge("POST", `/v1/tasks/${encodeURIComponent(args.session_id)}/interrupt`, {});
  } else if (name === "hermes_read_tool_output") {
    const off = args.offset ?? 0;
    const lim = args.limit ?? 16384;
    resp = await requestBridge(
      "GET",
      `/v1/tool-logs/${encodeURIComponent(args.call_id)}?offset=${off}&limit=${lim}`
    );
  } else if (name === "hermes_dispatch_workers") {
    resp = await requestBridge("POST", "/v1/workers/dispatch", args);
  } else if (name === "hermes_get_workers_state") {
    resp = await requestBridge("GET", `/v1/workers/${encodeURIComponent(args.session_id)}`);
  } else if (name === "hermes_control_worker") {
    resp = await requestBridge(
      "POST",
      `/v1/workers/${encodeURIComponent(args.session_id)}/control`,
      {
        action: args.action,
        worker_id: args.worker_id,
        message: args.message,
      }
    );
  } else {
    throw new Error(`Unknown tool: ${name}`);
  }

  const isError = resp.status >= 400;
  return {
    isError,
    content: [
      {
        type: "text",
        text: JSON.stringify({ http_status: resp.status, ...resp.body }, null, 2),
      },
    ],
  };
}

function send(msg) {
  process.stdout.write(JSON.stringify(msg) + "\n");
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", async (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let req;
  try {
    req = JSON.parse(trimmed);
  } catch {
    return;
  }
  const { id, method, params } = req;
  if (id === undefined) return; // Notification

  try {
    if (method === "initialize") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: { name: "hermes-supervisor-mcp", version: "1.0.4" },
        },
      });
    } else if (method === "ping") {
      send({ jsonrpc: "2.0", id, result: {} });
    } else if (method === "tools/list") {
      send({ jsonrpc: "2.0", id, result: { tools: TOOLS } });
    } else if (method === "tools/call") {
      const res = await handleToolCall(params?.name, params?.arguments);
      send({ jsonrpc: "2.0", id, result: res });
    } else {
      send({
        jsonrpc: "2.0",
        id,
        error: { code: -32601, message: `Method not found: ${method}` },
      });
    }
  } catch (err) {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        isError: true,
        content: [{ type: "text", text: err?.message || String(err) }],
      },
    });
  }
});
