---
name: env-auditor
description: >-
  5-layer project, toolchain, build-cache, service, and skill-gap discovery auditor. Trigger ONLY
  when bootstrapping a project, auditing required skills, or tuning build/compile caches; skip for normal edits.
---

# `env-auditor` — 5-Layer Project & Build-Cache Discovery

**BLUF**: Never guess a project's stack from top-level `ls`. Run the deterministic 5-layer probe first to inventory deep manifests, file extensions, installed fast CLIs/linters, compiler caches, and active services, then mount **only** matching on-demand skills.

## 1. Execution Pipeline (`Trigger -> Probe -> Optimize Caches -> Align Skills`)

1. **Run 5-Layer Probe** (`zing` if installed, else bundled zero-dep [scripts/probe_env.py](scripts/probe_env.py)):
   ```bash
   zing env-audit . || python3 .agents/skills/env-auditor/scripts/probe_env.py .
   ```
   **STOP** manual directory browsing once probe output returns.
2. **Enforce Fast Local CLI Hierarchy** (based on installed binaries reported by Layer 3; fall back cleanly when absent):
   - Search: `rg` > `grep` · `fd` > `find` · `ast-grep` · JSON: `jaq` > `jq` · Single-cmd logs: `rtk` · Disk/Procs/LOC: `dust` > `du` · `procs` > `ps` · `tokei` · >500L outlines: `zing map`.
3. **Apply Day-1 Compilation & Package Caching** (`IF / THEN` on detected stacks):
   | Detected Stack | Day-1 Cache & Linter Standard |
   | :--- | :--- |
   | **Rust** (`Cargo.toml`) | Set `RUSTC_WRAPPER=sccache` if installed; use `[profile.release] lto = "thin"`; preserve `target/`; gate with `cargo fmt --check && cargo clippy --all-targets -- -D warnings`. |
   | **C / C++** (`CMakeLists.txt`, `.cpp`) | Configure `-G Ninja -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` + `ccache`/`sccache` compiler launcher; gate with `clang-tidy` & `-Wall -Wextra -Werror`. |
   | **Android / Gradle** (`build.gradle*`) | Enable `org.gradle.caching=true` & `org.gradle.parallel=true`; detect `AndroidManifest.xml` `leanback` (TV) & `car.application`/`MediaLibraryService` (Auto); avoid `./gradlew clean`. |
   | **Flutter / Dart** (`pubspec.yaml`) | Preserve `PUB_CACHE`, `.dart_tool/`, and `build/`; gate with `flutter analyze` / `dart analyze`. |
   | **Python** (`pyproject.toml`, `.py`) | Prefer `uv` wheel cache & `ruff check` + `ruff format` (`.ruff_cache`) over uncached `pip`. |
   | **Web / JS / TS** (`package.json`, `bun.lock`) | Prefer `bun install` CoW cache & `biome check` (or `eslint`/`tsc`) + incremental builds. |
   | **PHP / SQL / Shell** | Gate PHP with `php -l` (OPcache in FPM), SQL migrations with `zing sql-lint`, shell scripts with `shellcheck` + `shfmt`. |
4. **Mount Only Matched Skills & Synthesize Gaps**:
   - Match detected stacks against the bundled `zing` skill catalog (or local catalog), skipping any domain already covered by installed Antigravity plugins (`zing plugins`).
   - **IF** an uncovered stack/service is reported → invoke `skill-architect` to synthesize a compact BLUF + STE100 project-local `SKILL.md` for that exact version, audit it, and tell the user `/skills reload`.

## 2. Hard Guardrails (`ALWAYS / NEVER`)
- **ALWAYS** inspect deep subprojects and extension counts (catches manifest-less `.php`, `.py`, `.sql`, `.sh` repos).
- **NEVER** mount skills for stacks absent from the workspace or run destructive `clean` commands on warm build caches.
