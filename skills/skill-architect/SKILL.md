---
name: skill-architect
description: >-
  Author, compress, and audit Antigravity skills using BLUF + STE100 + native-agy-first rules.
  Trigger ONLY when creating, editing, or auditing SKILL.md files or hooks; skip for normal coding.
---

# `skill-architect` — Native-`agy`-First & Lossless Skill Engineering

**BLUF**: Prioritize native Antigravity tools and built-in skills first. Author custom skills only for non-obvious conventions, build caches, and traps via **3-tier Progressive Disclosure + Info-Mapping + Imperative STE100**, verified losslessly.

## 1. Anti-Reinvention Gate (Check `agy` First)
1. **Consult `agy` specs**: Read `agy-customizations` (`docs/skills.md`, `docs/hooks.md`, `docs/rules.md`) or `antigravity-guide` (`antigravity.google/docs/*.md`) first.
2. **NEVER shadow built-in `agy` skills or native tools**:
   - Built-in skills: `agy-customizations`, `antigravity-guide`, `run-workflow`, `conversations`, `memory`, `plugin`, `automation`, `mcp-app-development`, `generative_ui`, `document_deliverables`, `swarm` / `native_swarm*`, `theme`.
   - Native tools: parallel `read_file` / `edit_file(Edits)`, `write_file`, `run_command`, `invoke_subagent` (`research`, `self`, `image-generator`), `run_workflow`, `schedule`, `ask_question`, `update_steps`, reactive wakeup (NEVER `sleep` poll).
3. **Mechanism Matrix (`IF / THEN`)**:
   | Need | Use | Avoid |
   | :--- | :--- | :--- |
   | Needed on >80% of turns | `AGENTS.md` rule (keep ≤12 KB) | Repeating across skills |
   | Stack / domain standard or runbook | On-demand `SKILL.md` (+ `references/`; `.agents/skills.json` for local non-git sharing) | Always-on rules / hooks |
   | Headless `-p` persona | `.agents/agents/<name>.md` (`--agent <name>`, `subagent: false`) or `disable-slash-command: true` + `disable-model-invocation: true` | `/` menu or auto-trigger |
   | Toggleable bundle (`skills`+`hooks`+`agents`+`mcp`) | Plugin (`plugin.json`, `agy plugin validate --strict`, `.agents/plugins/`, `.agents/plugins.json`) | Single-skill plugins |
   | Stateless lookup or static lint | Fast CLI (`rg`, `fd`, `zing`) + `SKILL.md` | Local Node/Bun MCP daemons |
   | Bounded large-input → small-answer scan | Subagent (`research`, `self`) | Output ≈ input size |
   | Mechanical tool-loop gate | `.agents/hooks.json` (`0` always-on tok) | Repeating prose warnings |
   | Stateful live session / OAuth | MCP server (e.g. `playwright`) | Stateless local MCPs |

## 2. BLUF + Info-Mapping + STE100 Rules
- **Tier 1 (`description`)**: ≤55 tok (≤220c, warn >260c; Antigravity caps total active customizations at 20,000 tok). Router signal ONLY (`Domain` + `Trigger ONLY when...` + `Skip/never load for...`).
- **Tier 2 (`SKILL.md` body)**: ≤900 tok / 35–100L (warn >120L / >1100t under `--telegraphic`). BLUF → `IF / THEN` routing table → imperative pipeline with explicit **STOP condition** → Day-1 build/cache & commenting landmarks → `ALWAYS / NEVER` block → 1-command linter gate.
- **Tier 3 (`references/`, `scripts/`)**: Offload >15-line recipes, lookup tables, and templates. Keep `name:` == folder name; split public procedures (`<slug>`) from private verified workspace facts (`<slug>-private`) via [references/template.md](references/template.md).
- **Strip prose filler**: Ban `"You should"`, `"Make sure to"`, `"Remember to"`, `"It is important"`, `"Please ensure"`, `"In order to"`.

## 3. Lossless Compression & Audit Gate (Mandatory)
- **NEVER delete technical literals**: keep every path, `:port`, `0640`/`0750` mode, `--flag`, `Key=Value`, identifier, and `NEVER` ban in Tier 2 or `references/*.md`.
- Snapshot non-git skills (`cp SKILL.md /tmp/before.md`) first, then verify (`zing` or [scripts/audit_skill.py](scripts/audit_skill.py)):
```bash
# Rust CLI (--public, --check-git, --diff <before.md>, --verify-split <orig> <pub> <priv>, --doctor .):
zing skill-audit --strict --telegraphic /path/to/skill/SKILL.md
python3 .agents/skills/skill-architect/scripts/audit_skill.py --strict --telegraphic /path/to/skill/SKILL.md
```

## 4. Post-Change Reload Notice (`IF / THEN`)
- **IF** `SKILL.md` body or `references/*` changed → live immediately (no reload).
- **IF** skill added/removed or `name`/`description` changed → run `/skills reload` (or `agy -c`).
- **IF** `hooks.json`, plugins, or MCP changed → quit and run `agy -c`.
