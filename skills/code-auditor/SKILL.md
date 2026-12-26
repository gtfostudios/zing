---
name: code-auditor
description: >-
  On-demand codebase compliance auditor against active stack best-practice and anti-slop rules.
  Trigger ONLY when asked to audit, review, or check code quality or best-practice compliance; skip during normal coding.
---

# `code-auditor` — Two-Pass Anti-Slop & Best-Practice Compliance Auditor

**BLUF**: Never `read_file` an entire repository to check best-practice compliance. Run the deterministic zero-token scanner (`zing code-audit` or [scripts/audit_code.py](scripts/audit_code.py)) first, inspect `±10`-line slices only around flagged hotspots, run parallel repo linters via `zing check`, verify docs/changelog freshness, and deliver a read-only scorecard before editing any file.

## 1. Two-Pass Execution Pipeline (`Scan -> Slice-Verify -> Gate -> Report`)

1. **Pass 1 — Deterministic Pre-Scan** (`rg --files` + comment/string/test-aware stack rules + optional `ast-grep`):
   ```bash
   # Changed hunks only (PR / pre-commit review):
   zing code-audit --diff . || python3 .agents/skills/code-auditor/scripts/audit_code.py --diff .
   # Full workspace compliance scan:
   zing code-audit . || python3 .agents/skills/code-auditor/scripts/audit_code.py .
   ```
   **STOP** broad file browsing once the grouped scorecard returns.
2. **Pass 2 — Targeted Slice, UX/Concurrency & Docs Judgment**:
   - Batch `read_file(StartLine, EndLine)` (`±10` lines; `agy` 1.6.1+ omits `<line>:` prefixes, so anchor citations on Pass-1 / `zing map` / `rg -n` line numbers) around representative hits to filter intentional exceptions.
   - Read [references/judgment-checklist.md](references/judgment-checklist.md) to verify non-regex UI/gesture ergonomics, D-pad/rotary focus, async lock/cancellation invariants, and **documentation/changelog freshness** (`CHANGELOG.md`, `README.md`, example configs, and project docs on any feature, CLI, config, or security change).
3. **Pass 3 — Parallel Native Linter Gate** (folded diagnostics via `zing check`):
   - Execute active installed analyzers (`phpstan analyse` / `php -l`, `cargo clippy` / `cargo audit` / `cargo deny`, `tsc --noEmit`, `biome check`, `go vet`, `ruff check`, `flutter analyze`, `detekt`/`ktlint`, `swiftlint`, `cppcheck`/`clang-tidy`, `shellcheck`, `gitleaks`, `zing sql-lint`) in one `zing check "<cmd1>" "<cmd2>"` call.

## 2. Mode & Ratchet Routing (`IF / THEN`)

| Audit Scenario | Required Flag / Action | Forbidden |
| :--- | :--- | :--- |
| Pre-commit / PR review | `--diff` (scans modified git hunks + untracked files only) | Dumping legacy warnings outside touched files |
| Full codebase audit | Default workspace scan + prioritized read-only report (*Errors*, *UI/Perf Warnings*, *Quick Wins*) | Mass-refactoring files before user approval |
| Legacy debt onboarding | Offer `--write-baseline` (`.agents/audit-baseline.json`) to ratchet **new** regressions only | Hiding new `[ERROR]` security/crash bugs without disclosure |
| Intentional single-line exception | Annotate with inline `// code-audit: ignore` (or `# code-audit: ignore`) + brief *Why* | Disabling strict compiler/linter flags globally |
