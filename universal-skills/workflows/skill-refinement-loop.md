# Universal Skill Refinement Loop

Use this iterative loop to harden any universal `SKILL.md` so both flagship and lightweight `:free` models achieve >= 90/100 rubric scores.

## Loop Steps

1. **Author / Edit Skill:**
   - Edit `G:\hermes-desktop\universal-skills\skills\<skill-name>\SKILL.md`.
   - Keep instructions imperative, short, and schema-explicit (small/free models degrade on long prose walls).

2. **Sync to Runtimes:**
   ```powershell
   powershell -ExecutionPolicy Bypass -File G:\hermes-desktop\universal-skills\scripts\sync-skills.ps1
   ```
   Confirms identical copies land in `%LOCALAPPDATA%\hermes\skills\universal\` and `G:\hermes-desktop\.agent\skills\universal\` without touching user custom skills.

3. **Run Live Free-Model Eval:**
   ```powershell
   node G:\hermes-desktop\universal-skills\scripts\eval-skill.mjs --skill 02-structured-json-worker --task "Read G:\hermes-desktop\docs\FREE_MODELS_POLICY.md and return a structured JSON summary of the primary default model and TTS model."
   ```
   Inspect the saved report under `G:\hermes-desktop\.runtime\skill-evals\`.

4. **Diagnose Failures & Refine:**
   - **JSON parse failure / markdown fence chatter:** Strengthen `Output Rules` and include a concrete 1-shot JSON example.
   - **Missing required keys:** Move required keys to an explicit numbered checklist at the bottom of `SKILL.md`.
   - **Hallucinated paths/facts:** Add an explicit `"If not observed in tool output, omit or set error"` rule.

5. **Re-run & Lock:**
   - Re-run `eval-skill.mjs` until `score >= 85` across at least 2 approved `:free` models.
