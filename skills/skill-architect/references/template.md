# Canonical `SKILL.md` Template & STE100 Compression Reference

Read on demand when drafting a new skill or compressing an existing verbose skill.

---

## 1. Canonical BLUF + Information-Mapped + STE100 Skeleton

```markdown
---
name: <kebab-case-skill-name>
description: >-
  <1-phrase domain summary>. Trigger ONLY when <exact positive condition>;
  never load for <explicit negative exclusion>.
---

# `<kebab-case-skill-name>` — <Short Title>

**BLUF**: <1-2 sentence bottom-line directive naming primary native agy / CLI tools, build-cache rule, and outcome>.

## 1. Routing & Decision Gates (`IF / THEN`)

| Condition | Tool / Action |
| :--- | :--- |
| <Common case A> | <Exact native agy tool or fast CLI invocation> |
| <Deep branch B> | Read [references/<subdoc>.md](references/<subdoc>.md) |

## 2. Execution Pipeline (`Trigger -> Gather -> Act -> Verify`)
1. **Gather**: <Targeted `rg` / `fd` / parallel `read_file` slice>. **STOP** once target state is confirmed (max 2 lookup rounds).
2. **Act**: <Exact mutation rules, build/compile cache preservation, commenting landmarks (`// 1.` stages + *Why* invariants)>.
3. **Verify**: Run `<single deterministic linter/test command>`.

## 3. Hard Guardrails (`ALWAYS / NEVER`)
- **ALWAYS** <concrete technical invariant: types, cache preservation, permission mode, flag>.
- **NEVER** <destructive clean, raw unparameterized query, or anti-pattern>.
```

---

## 2. Prose-to-STE100 Compression Patterns (Lossless)

| Bloated Prose (Avoid) | Telegraphic STE100 (Use) |
| :--- | :--- |
| *"When editing application files, it is important to remember that you should always ensure permissions remain restricted to the web runtime group..."* | **ALWAYS** set `0750` on directories and `0640` on files for isolated web pools. |
| *"Try to avoid running clean builds because recompiling all dependencies from scratch wastes several minutes."* | **ALWAYS** preserve `target/`, `build/`, `.gradle/`, and `node_modules/` caches; **NEVER** run `clean` unless debugging cache corruption. |
| *"Explore the codebase thoroughly to understand how the handler works before making edits."* | Outline >500-line files first, then `read_file` target method lines only. **STOP** once signature + callers are confirmed. |

---

## 3. Lossless Refactor Procedure (Existing Skills)

1. Snapshot before editing (`cp SKILL.md /tmp/skill-before.md`).
2. Inventory every concrete technical literal (paths, `:port`s, `0640`/`0750` modes, `--flag`s, `Key=Value` settings, identifiers, `NEVER` bans).
3. Relocate >15-line bash recipes, schema dumps, or templates **verbatim** into `references/<topic>.md` linked from a Tier-2 `IF / THEN` row.
4. Rewrite remaining Tier-2 paragraphs into BLUF + `IF / THEN` tables + `ALWAYS / NEVER` bullets.
5. Verify zero lost literals and zero STE100 warnings (`zing skill-audit --strict --telegraphic --diff /tmp/skill-before.md SKILL.md` or `scripts/audit_skill.py`).

---

## 4. Public Baseline + Private Overlay Split (`<slug>` + `<slug>-private`)

Use when upgrading or adopting a public catalog skill (`<slug>`) alongside user/team-customized rules without overwriting or shadowing private knowledge:

1. **Backup & Install Public Baseline**: Snapshot original to `.agents/.skill-backups/<ts>-<slug>/` at `0` router tokens before splitting into public + private skills.
2. **Separate Procedures from Verified Workspace Facts**:
   - **Public `<slug>`**: Keeps reusable stack procedures, compiler caches, and standard linter gates (auto-upgradable).
   - **Private `<slug>-private`**: Encodes **only** verified workspace/org facts (exact repo paths, internal hosts/ports, custom scripts, local overrides), pruning generic prose already covered by `<slug>`.
3. **Private Overlay Skeleton (`.agents/skills/<slug>-private/SKILL.md`)**:
   ```markdown
   ---
   name: <slug>-private
   description: >-
     Repo-specific overrides and verified workspace facts extending <slug>.
     Trigger ONLY when <repo/org-specific cue>; skip for generic tasks.
   ---

   # `<slug>-private` — Workspace Facts & Overrides

   > Companion to `<slug>`: load alongside `<slug>` for local rules; where rules conflict, this overlay wins.

   ## 1. Verified Workspace Facts & Mappings
   - <Concrete local paths, internal scripts, ports, manifest targets, or boundaries>

   ## 2. Local Overrides (`ALWAYS / NEVER`)
   - **ALWAYS** <project-specific requirement>.
   - **NEVER** <project-specific ban>.
   ```
4. **Mandatory Lossless Union Verification**:
   ```bash
   zing skill-audit --strict --telegraphic --verify-split .agents/.skill-backups/<ts>-<slug>/SKILL.md .agents/skills/<slug>/SKILL.md .agents/skills/<slug>-private/SKILL.md
   ```
   *(Mechanically verifies `name == dir`, distinct skill names, non-colliding triggers, and `literals(original) ⊆ literals(public) ∪ literals(private)`.)*

---

## 5. Mandatory 3-Point Anti-Slop Research Checklist (New & Upgraded Stack Skills)

Before publishing or synthesizing any language/framework skill, research live platform documentation and verify all three pillars are encoded:

1. **Current Platform Spec & Breaking Changes**: Target modern releases (e.g., Android SDK 35+ edge-to-edge/predictive back, Swift 6 `@MainActor`/`Sendable`, React 19 RSC/Actions, Python 3.12+ `datetime.UTC`, PHP 8.4/8.5, Go 1.23+ `errgroup`/`slog`, WCAG 2.2) rather than deprecated pretraining habits.
2. **UI, Gesture, Inset & Accessibility Physics** *(all user-facing stacks)*: Explicit touch target minimums (`44px` Web / `44pt` Apple HIG / `48dp` Android & Flutter / `76dp` Android Auto), system gesture/safe-area inset boundaries, keyboard/D-pad/rotary focus traversal, and `prefers-reduced-motion`.
3. **Top-5 Silent Pass-1 LLM Slop Traps**: Explicitly ban the deprecated APIs, lock-across-await deadlocks, dangling views, N+1 query loops, unkeyed lists, and timeout-free network calls models emit when unguided.
