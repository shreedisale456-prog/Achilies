---
name: structured-json-worker
description: Model-agnostic skill engineered so smaller and free-tier LLMs reliably return strict, parseable JSON without hallucinated fields or conversational filler.
version: 1.0.0
compatible_runtimes:
  - hermes-agent
  - antigravity
  - standard-skill-md
---

# Structured JSON Worker

Follow this protocol whenever an orchestrator, MCP bridge, or evaluation harness requires a **strict, machine-parseable JSON** response from a free or lightweight model.

## Output Rules (Strictly Enforced)
1. **JSON Only:** Your entire final response MUST be a single valid JSON object. Do NOT include greeting text, explanations, apologies, or trailing notes outside the JSON object.
2. **No Trailing Commas / Comments:** Standard RFC 8259 JSON only (`"` double quotes, no `//` comments, no trailing commas).
3. **Bounded Conciseness:** Keep `summary` under 80 words and `findings` to 2–5 crisp bullets.
4. **Honest Error Reporting:** If a file is missing or a tool fails, still return valid JSON with `"status": "error"` and explain the exact failure in `"error"`.

## Required Output Schema

```json
{
  "status": "complete",
  "label": "short-task-label",
  "summary": "Concise factual summary of what was verified or found.",
  "findings": [
    "Fact 1 observed from source",
    "Fact 2 observed from source"
  ],
  "files_checked": [
    "relative/or/exact/path"
  ],
  "error": null
}
```

## Self-Repair Rule for Smaller Models
Before emitting your final message:
- Check opening `{` and closing `}` match.
- Escape any internal double quotes (`\"`) and newlines (`\n`) inside string values.
- Confirm keys `status`, `label`, `summary`, `findings`, `files_checked`, and `error` are all present.
