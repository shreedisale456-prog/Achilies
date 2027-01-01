import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const LAB_ROOT = path.resolve(__dirname, "..");
const REPO_ROOT = path.resolve(LAB_ROOT, "..");
const EVALS_DIR = path.join(REPO_ROOT, ".runtime", "skill-evals");

function parseArgs(argv) {
  const opts = {
    skill: "02-structured-json-worker",
    task: "Read G:\\hermes-desktop\\docs\\FREE_MODELS_POLICY.md and summarize the primary default model and free TTS model in strict JSON.",
    model: "",
    timeoutMs: 90000,
    mcpScript: "",
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--skill" && argv[i + 1]) opts.skill = argv[++i];
    else if (a === "--task" && argv[i + 1]) opts.task = argv[++i];
    else if (a === "--model" && argv[i + 1]) opts.model = argv[++i];
    else if (a === "--timeout-ms" && argv[i + 1]) opts.timeoutMs = Number(argv[++i]) || 90000;
    else if (a === "--mcp" && argv[i + 1]) opts.mcpScript = argv[++i];
  }
  return opts;
}

function resolveMcpScript(explicitPath) {
  if (explicitPath && fs.existsSync(explicitPath)) return explicitPath;
  const releaseBridge = path.join(
    REPO_ROOT,
    "release",
    "Hermes-Desktop-Win10-Portable",
    ".runtime",
    "supervisor-bridge.json"
  );
  const releaseMcp = path.join(
    REPO_ROOT,
    "release",
    "Hermes-Desktop-Win10-Portable",
    "mcp",
    "hermes_supervisor_mcp.mjs"
  );
  if (fs.existsSync(releaseBridge) && fs.existsSync(releaseMcp)) {
    return releaseMcp;
  }
  return path.join(REPO_ROOT, "mcp", "hermes_supervisor_mcp.mjs");
}

function resolveSkillPath(skillArg) {
  const direct = path.resolve(skillArg);
  if (fs.existsSync(direct) && fs.statSync(direct).isFile()) return direct;
  if (fs.existsSync(path.join(direct, "SKILL.md"))) return path.join(direct, "SKILL.md");
  const labPath = path.join(LAB_ROOT, "skills", skillArg, "SKILL.md");
  if (fs.existsSync(labPath)) return labPath;
  throw new Error(`Skill not found: ${skillArg}`);
}

function extractJsonObject(text) {
  const trimmed = (text || "").trim();
  if (!trimmed) return null;
  try {
    return JSON.parse(trimmed);
  } catch {
    // Try fenced ```json block
    const fence = trimmed.match(/```(?:json)?\s*([\s\S]*?)```/i);
    if (fence) {
      try {
        return JSON.parse(fence[1].trim());
      } catch {
        // continue
      }
    }
    const first = trimmed.indexOf("{");
    const last = trimmed.lastIndexOf("}");
    if (first >= 0 && last > first) {
      try {
        return JSON.parse(trimmed.slice(first, last + 1));
      } catch {
        return null;
      }
    }
    return null;
  }
}

function scoreResponse(skillName, text, modelUsed) {
  let score = 0;
  const checks = {
    non_empty: false,
    free_or_local_model: false,
    json_valid: false,
    required_fields: false,
  };

  if (text && text.trim().length > 0) {
    checks.non_empty = true;
    score += 20;
  }

  const mLow = (modelUsed || "").toLowerCase();
  if (
    mLow.endsWith(":free") ||
    mLow.startsWith("ollama/") ||
    mLow.startsWith("local/") ||
    mLow.includes("localhost") ||
    mLow.includes("127.0.0.1")
  ) {
    checks.free_or_local_model = true;
    score += 20;
  }

  const parsed = extractJsonObject(text);
  if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
    checks.json_valid = true;
    score += 30;

    if (skillName.includes("parallel-research-synthesizer")) {
      if (
        typeof parsed.status === "string" &&
        typeof parsed.synthesis === "string" &&
        Array.isArray(parsed.workers)
      ) {
        checks.required_fields = true;
        score += 30;
      }
    } else {
      if (
        typeof parsed.status === "string" &&
        typeof parsed.summary === "string" &&
        Array.isArray(parsed.findings)
      ) {
        checks.required_fields = true;
        score += 30;
      }
    }
  }

  return {
    score,
    max_score: 100,
    pass: score >= 70 && checks.json_valid,
    checks,
    parsed_json: parsed,
  };
}

class McpClient {
  constructor(scriptPath) {
    this.proc = spawn(process.execPath, [scriptPath], { stdio: ["pipe", "pipe", "pipe"] });
    this.nextId = 1;
    this.pending = new Map();
    let buf = "";
    this.proc.stdout.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      let nl;
      while ((nl = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line) continue;
        try {
          const msg = JSON.parse(line);
          if (msg.id !== undefined && this.pending.has(msg.id)) {
            const { resolve, reject } = this.pending.get(msg.id);
            this.pending.delete(msg.id);
            if (msg.error) reject(new Error(msg.error.message || JSON.stringify(msg.error)));
            else resolve(msg.result);
          }
        } catch {
          // ignore non-JSON noise
        }
      }
    });
  }

  call(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    });
  }

  async callTool(name, args = {}) {
    const res = await this.call("tools/call", { name, arguments: args });
    const txt = res?.content?.[0]?.text || "{}";
    let parsed;
    try {
      parsed = JSON.parse(txt);
    } catch {
      parsed = { raw: txt };
    }
    if (res?.isError) {
      throw new Error(`Tool ${name} failed: ${txt}`);
    }
    return parsed;
  }

  close() {
    this.proc.kill();
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const skillPath = resolveSkillPath(opts.skill);
  const skillName = path.basename(path.dirname(skillPath));
  const skillText = fs.readFileSync(skillPath, "utf8");
  const mcpPath = resolveMcpScript(opts.mcpScript);

  const client = new McpClient(mcpPath);
  const startedAt = Date.now();
  try {
    await client.call("initialize", {});
    const health = await client.callTool("hermes_health", {});
    if (health.bridge_state !== "Connected") {
      throw new Error(`Hermes bridge not connected: ${JSON.stringify(health)}`);
    }
    const modelUsed = opts.model || health.active_model || "";

    const session = await client.callTool("hermes_create_task_session", {
      title: `SkillEval ${skillName}`,
      ...(opts.model ? { model: opts.model } : {}),
      focus_ui: false,
    });
    const sid = session.session_id;
    const storedSid = session.stored_session_id;

    const fullPrompt = `${skillText}\n\n---\n\nBENCHMARK TASK:\n${opts.task}`;
    let state = await client.callTool("hermes_submit_task", {
      session_id: sid,
      prompt: fullPrompt,
      wait_ms: 25000,
    });

    const isParallelSkill = skillName.includes("parallel-research-synthesizer");
    let workersState = { active_count: 0, workers: [] };
    let sawActiveWorkers = false;
    const deadline = startedAt + opts.timeoutMs;
    while (Date.now() < deadline) {
      if (isParallelSkill) {
        workersState = await client.callTool("hermes_get_workers_state", { session_id: sid });
        if ((workersState.active_count || 0) > 0) {
          sawActiveWorkers = true;
        }
      }
      const busyTurn = state.status === "streaming" || state.status === "waiting_approval";
      const busyWorkers = (workersState.active_count || 0) > 0;
      if (!busyTurn && !busyWorkers) {
        // After background workers finish, allow a brief window for Turn 2 parent synthesis to start.
        if (sawActiveWorkers) {
          await new Promise((r) => setTimeout(r, 2500));
          state = await client.callTool("hermes_get_task_state", { session_id: sid });
          sawActiveWorkers = false;
          if (state.status === "streaming" || state.status === "waiting_approval") {
            continue;
          }
        }
        break;
      }
      await new Promise((r) => setTimeout(r, 2000));
      state = await client.callTool("hermes_get_task_state", { session_id: sid });
    }

    if (isParallelSkill && (workersState.active_count || 0) > 0) {
      await client.callTool("hermes_control_worker", { session_id: sid, action: "stop_all" }).catch(() => {});
    } else if (state.status === "streaming") {
      await client.callTool("hermes_interrupt_task", { session_id: sid }).catch(() => {});
    }

    const evalResult = scoreResponse(skillName, state.assistant_text || "", modelUsed);
    const report = {
      timestamp: new Date().toISOString(),
      skill: skillName,
      skill_path: skillPath,
      mcp_script: mcpPath,
      model: modelUsed,
      session_id: sid,
      stored_session_id: storedSid,
      turn_status: state.status,
      turn_error: state.error || null,
      worker_count: Array.isArray(workersState.workers) ? workersState.workers.length : 0,
      elapsed_ms: Date.now() - startedAt,
      ...evalResult,
      raw_assistant_text: (state.assistant_text || "").slice(0, 2000),
    };

    fs.mkdirSync(EVALS_DIR, { recursive: true });
    const outFile = path.join(EVALS_DIR, `${skillName}_${Date.now()}.json`);
    fs.writeFileSync(outFile, JSON.stringify(report, null, 2), "utf8");
    report.log_file = outFile;

    console.log(JSON.stringify(report, null, 2));
    process.exitCode = report.pass ? 0 : 1;
  } finally {
    client.close();
  }
}

main().catch((err) => {
  console.error(JSON.stringify({ ok: false, error: err?.message || String(err) }, null, 2));
  process.exit(1);
});
