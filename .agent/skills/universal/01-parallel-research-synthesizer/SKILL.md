---
name: parallel-research-synthesizer
description: Model-agnostic skill for decomposing a research/audit request into 2-3 independent worker subtasks and synthesizing their outputs into a single verified, schema-clean JSON report.
version: 1.0.0
compatible_runtimes:
  - hermes-agent
  - antigravity
  - standard-skill-md
---

# Parallel Research Synthesizer

Use this skill when a user or supervisor requests multi-source analysis, codebase auditing, or document comparison that splits cleanly into **2 or 3 independent read-only subtasks**.

## Hard Constraints
1. **Max 3 Workers:** Never spawn more than 3 parallel workers at once (8 GB RAM + rate-limit safety).
2. **Flat Delegation Only:** Workers must not spawn sub-workers (`max_spawn_depth = 1`).
3. **Free/Local Models Only:** Only invoke approved `:free` or local models.
4. **No Fabricated Facts:** Every claim in the final synthesis must trace directly to a worker output or read file.

## Execution Procedure

### Step 1: Decompose into 2-3 Disjoint Subtasks
Partition the request so workers do not duplicate work:
- Worker 1: Target file/module A (or policy/requirements)
- Worker 2: Target file/module B (or implementation/evidence)
- Worker 3 (optional): Cross-cutting verification or edge-case check

### Step 2: Dispatch Concurrently
Pass self-contained `goal` and `context` to each worker, explicitly requiring each worker to return valid JSON (no prose outside JSON).

### Step 3: Synthesize & Reconcile
Merge worker outputs into ONE strict JSON response matching this contract:

```json
{
  "status": "complete",
  "synthesis": "2-4 sentence executive summary merging all worker findings.",
  "workers": [
    {
      "label": "worker-label",
      "status": "complete",
      "findings": ["bullet 1", "bullet 2"]
    }
  ],
  "conflicts_or_gaps": [],
  "confidence": "high"
}
```

## Validation Checklist (Before Returning)
- Output parses cleanly with `JSON.parse()`.
- `status` is one of `"complete" | "partial" | "error"`.
- `workers` is a non-empty array with `label`, `status`, and `findings` per entry.
- Zero raw secrets or `.env` values appear anywhere in the output.
