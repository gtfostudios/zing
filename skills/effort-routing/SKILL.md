---
name: effort-routing
description: >-
  Dynamic thinking-effort routing (Low, Medium, High, XHigh) for Antigravity subagents, workflows, and swarms.
  Trigger ONLY when delegating subtasks, staging workflows, or tuning swarm effort; skip simple inline edits.
---

# `effort-routing` — Dynamic Thinking-Effort Selection

**BLUF**: Match model thinking effort (`Low` / `Medium` / `High` / `XHigh`) to subtask complexity across `invoke_subagent`, `run_workflow`, and `/swarm`. Start at the lowest tier likely to succeed cleanly; escalate one tier only when needed.

## 1. Effort Selection Matrix (`IF / THEN`)

| Effort | Task Shape | Typical Work |
| :--- | :--- | :--- |
| **`Low`** | Deterministic, low-ambiguity, mechanical | File/symbol lookups, boilerplate, doc/changelog sync, config tweaks, log triage |
| **`Medium`** | Standard engineering with clear scope *(default)* | CRUD/migrations, unit tests, single-module bug fixes, codebase exploration, wiring existing UI |
| **`High`** | Multi-file reasoning, subtle invariants, security/perf | Cross-file bug hunts, security/concurrency audits, schema/architecture design, complex refactors |
| **`XHigh`** | High-stakes, thorny, or repo-wide problems | Race conditions, gnarly cross-repo regressions, whole-repo sweeps, root-causing failures after `High` stalls |

## 2. How Effort Switching Works

1. **Subagents (`invoke_subagent`)**: Set `Model` explicitly with the target effort (e.g., `Low` for inventory, `Medium` for implementation/tests, `High` for audits, `XHigh` for hard debugging) rather than blindly inheriting the parent effort.
2. **Staged Workflows (`run_workflow`)**: Pair `Low`/`Medium` for wide `parallel(...)` fan-outs with `High`/`XHigh` for final synthesis or verification.
3. **Active Swarms (`/swarm`)**: Pin each worker's effort on `swarm(action="add", model=...)` and adjust via `swarm(action="model", ...)` if a task proves simpler or harder than expected.
4. **Main Chat Session**: Agents cannot invoke `/effort` themselves, and mid-session model switches reduce prompt-cache reuse. Keep the parent model steady and suggest `/effort low|medium|high|extra` to the user at major phase boundaries.

## 3. Hard Guardrails (`ALWAYS / NEVER`)

- **ALWAYS** separate **model choice** (capability domain) from **effort choice** (thinking depth).
- **ALWAYS** escalate on failure (bump one tier if a subtask stalls or misses edge cases) instead of defaulting to `XHigh`.
- **ALWAYS** note the chosen effort in one short phrase when delegating or suggesting a switch (e.g., `Delegating log scan at Low`).
- **NEVER** spawn a subagent solely to run a 1–2 tool-call task at `Low`; handle trivial lookups inline.
- **NEVER** burn `XHigh` on routine formatting, doc edits, or mechanical grep/rename sweeps.
