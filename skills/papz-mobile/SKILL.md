---
name: papz-mobile
description: >-
  Live Android/Flutter UI automation, semantic snapshots, fast WebP screenshots, Set-of-Mark, audits, and tests via papz-mobile CLI/MCP.
  Trigger ONLY when inspecting, testing, or screenshotting a live mobile device/emulator; skip pure compile-only edits.
---

# `papz-mobile` — Live Mobile UI Inspection, Screenshots & QA

**BLUF**: When `papz-mobile` is installed and an Android dev phone or emulator is online, visually verify every UI edit using fast semantic snapshots, on-device WebP screenshots, and deterministic UI audits instead of blind compile-only checks or raw `adb shell` scraping.

## 1. Availability & Routing (`IF / THEN`)

| Condition | Action |
| :--- | :--- |
| Starting mobile UI verification | Run `command -v papz-mobile && papz-mobile doctor --ai` (or check `papz-mobile` MCP tools `mobile_api_search` / `mobile_run_batch`) |
| No `papz-mobile` binary or 0 online devices | Skip live capture cleanly; rely on Gradle/Flutter build & unit tests and report live QA skipped |
| Need to understand screen layout or find tap refs | `papz-mobile snap --ai` (returns ref-addressed `[e1]..[eN]` tree; use `diff` in MCP to save tokens) |
| Need visual proof of styling, spacing, or contrast | `papz-mobile shot -o /tmp/check.webp --ai` (uses on-device `SCREENCAP_WEBP` fast-path) and inspect via `read_file` |
| Need visual grounding for tricky controls | `papz-mobile annotate -o /tmp/som.webp --ai` (numbered `[1]..[N]` Set-of-Mark legend) |
| Need deterministic a11y/layout check | `papz-mobile audit --ai` or `papz-mobile assert-audit --max-errors 0 --ai` |
| Multi-step UI flow or regression test | `papz-mobile batch '<json>' --ai` or declarative `papz-mobile test suite.toml --ai` |
| Inspecting or hot-reloading a Flutter app | `papz-mobile flutter-tree --ai` and `papz-mobile flutter-reload --ai` |
| Responsive light/dark & font-scale sweep | `papz-mobile qa-matrix -o /tmp/qa --ai` |

## 2. Core Workflow (Install -> Verify -> Inspect -> STOP)

```bash
papz-mobile doctor --ai
papz-mobile install path/to/app.apk --grant-permissions --ai
papz-mobile launch --package com.example.app --activity .MainActivity --ai
papz-mobile wait-for "Expected Headline" --timeout-ms 10000 --ai
papz-mobile shot -o /tmp/screen.webp --ai
papz-mobile audit --ai
```

1. **Always inspect the image**: Open captured `/tmp/*.webp` screenshots with `read_file` to catch clipped text, wrapping buttons, contrast bugs, or inset overlaps.
2. **Use ref-based interactions**: Prefer `papz-mobile tap e11 --ai` and `papz-mobile type --ref e19 "text" --ai` over brittle pixel coordinates.
3. **Reconnect wireless dev phones fast**: Run `papz-mobile companion-status --connect --ai` or `papz-mobile discover --connect --ai` when Wireless ADB port rotates after reboot.

## 3. Hard Guardrails (`ALWAYS / NEVER`)

- **ALWAYS** pass `--ai` for token-lean single-line output (`@papz-mobile ...`, `#table[shown/total]`).
- **ALWAYS** respect `--read-only`, `--require-lease`, and device Kill Switch (`HTTP 423 Locked`); never bypass active policy gates.
- **NEVER** target everyday personal phones in Dev Target Mode; restrict automation to dedicated dev phones or emulators.
- **NEVER** write screenshots into git-tracked repo folders; use `/tmp/` or scratch directories.

## 4. Verification Gate
```bash
papz-mobile doctor --ai && papz-mobile audit --ai
```
