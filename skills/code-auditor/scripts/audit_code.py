#!/usr/bin/env python3
"""Zero-dependency Python fallback for `zing code-audit` (15-stack anti-slop & best-practice compliance scanner).

Usage:
  python3 .agents/skills/code-auditor/scripts/audit_code.py [--diff] [--stack <s1,s2>] [--severity warn|error]
      [--strict] [--all] [--json] [--baseline <path>] [--write-baseline] [--no-baseline]
      [--include-scaffolding] [project_dir]
"""
from __future__ import annotations

import collections
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time

SKIP_DIRS = {
    ".git", ".hg", ".svn", "node_modules", "target", "vendor", "build",
    ".gradle", ".dart_tool", ".idea", "__pycache__", ".venv", "venv",
    ".ruff_cache", "dist", "tmp", "storage", "private", "cache", ".agents",
}
FLUTTER_CPP_RUNNER_PREFIXES = (
    "linux/runner/", "linux/flutter/", "windows/runner/", "windows/flutter/",
    "ios/Runner/", "ios/Flutter/", "macos/Runner/", "macos/Flutter/",
)
FLUTTER_SWIFT_RUNNER_PREFIXES = (
    "ios/Runner/", "ios/RunnerTests/", "ios/Flutter/",
    "macos/Runner/", "macos/RunnerTests/", "macos/Flutter/",
)
FLUTTER_ANDROID_CUSTOM_MARKERS = (
    "MethodChannel", "EventChannel", "BasicMessageChannel", "FlutterPlugin", "@Composable",
)
GENERATED_SUFFIXES = (
    ".min.js", ".min.css", ".g.dart", ".freezed.dart", ".gr.dart",
    ".pb.go", ".pb.cc", ".pb.h", ".lock", "package-lock.json",
)
AUDITABLE_EXTS = {
    "php", "phtml", "sql", "ts", "tsx", "js", "jsx", "css", "html",
    "rs", "go", "py", "c", "cc", "cpp", "h", "hpp", "dart", "kt",
    "java", "swift", "sh", "service", "conf",
}
DEFAULT_EXAMPLES = 3
MAX_FILE_BYTES = 1_500_000
HUNK_RE = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")


def _matches_rel_prefix(rel: str, prefixes: tuple[str, ...]) -> bool:
    return any(rel.startswith(px) or f"/{px}" in rel for px in prefixes)


def _is_runner_scaffolding_rel(rel: str, is_flutter: bool) -> bool:
    if not is_flutter:
        return False
    if _matches_rel_prefix(rel, FLUTTER_CPP_RUNNER_PREFIXES) or _matches_rel_prefix(rel, FLUTTER_SWIFT_RUNNER_PREFIXES):
        return True
    return rel in ("linux/CMakeLists.txt", "windows/CMakeLists.txt") or rel.endswith(
        ("/linux/CMakeLists.txt", "/windows/CMakeLists.txt")
    )


def detect_stacks(root: pathlib.Path) -> tuple[set[str], set[str]]:
    """Detect active primary stacks and optional Flutter runner scaffolding."""
    exts: collections.Counter[str] = collections.Counter()
    manifests: set[str] = set()
    flags: set[str] = set()
    non_runner_cmake = False
    runner_cmake = False
    non_runner_pkg_swift = False
    primary_cpp = 0
    runner_cpp = 0
    primary_swift = 0
    runner_swift = 0
    android_code_files = 0
    custom_android_code = 0
    php_fw: str | None = None

    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = pathlib.Path(dirpath).relative_to(root)
        depth = len(rel_dir.parts)
        dirnames[:] = [
            d for d in dirnames
            if d not in SKIP_DIRS and not (depth > 0 and d.startswith("."))
        ]
        if depth > 8:
            dirnames.clear()
            continue
        if rel_dir.name == "systemd":
            flags.add("shell-systemd")
        if rel_dir.name.lower() == "migrations":
            flags.add("sql-database")
        for fn in filenames:
            p = pathlib.Path(dirpath) / fn
            rel_str = p.relative_to(root).as_posix()
            if fn in {
                "Cargo.toml", "package.json", "bun.lock", "bun.lockb", "biome.json",
                "tsconfig.json", "composer.json", "pubspec.yaml", "build.gradle.kts",
                "build.gradle", "AndroidManifest.xml", "CMakeLists.txt", "pyproject.toml",
                "requirements.txt", "uv.lock", ".htaccess", "go.mod", "Package.swift",
            }:
                manifests.add("bun.lock" if fn == "bun.lockb" else fn)
            if fn == "CMakeLists.txt":
                if _is_runner_scaffolding_rel(rel_str, True):
                    runner_cmake = True
                else:
                    non_runner_cmake = True
            elif fn == "Package.swift" and not _matches_rel_prefix(rel_str, FLUTTER_SWIFT_RUNNER_PREFIXES):
                non_runner_pkg_swift = True
            elif fn == "package.json":
                txt = p.read_text(encoding="utf-8", errors="ignore")
                if any(k in txt for k in ('"react"', '"next"', '"vue"', '"svelte"', '"@angular/core"')):
                    flags.add("spa-fw")
            elif fn == "composer.json":
                txt = p.read_text(encoding="utf-8", errors="ignore")
                if '"laravel/framework"' in txt:
                    php_fw = "php-laravel"
                elif '"symfony/framework-bundle"' in txt:
                    php_fw = "php-symfony"
            elif fn in ("build.gradle", "build.gradle.kts"):
                txt = p.read_text(encoding="utf-8", errors="ignore")
                if "com.android." in txt or "android {" in txt:
                    flags.add("android-gradle")
            elif fn == "AndroidManifest.xml":
                txt = p.read_text(encoding="utf-8", errors="ignore")
                if "android.software.leanback" in txt or "LEANBACK_LAUNCHER" in txt:
                    flags.add("android-tv")
                if "com.google.android.gms.car.application" in txt or "MediaLibraryService" in txt or "CarAppService" in txt:
                    flags.add("android-auto")
            ext = fn.rsplit(".", 1)[-1].lower() if "." in fn else ""
            if ext:
                exts[ext] += 1
                if ext in ("c", "cc", "cpp", "hpp"):
                    if _is_runner_scaffolding_rel(rel_str, True):
                        runner_cpp += 1
                    else:
                        primary_cpp += 1
                elif ext == "swift":
                    if _matches_rel_prefix(rel_str, FLUTTER_SWIFT_RUNNER_PREFIXES):
                        runner_swift += 1
                    else:
                        primary_swift += 1
                elif ext in ("kt", "java") and (rel_str.startswith("android/") or "/android/" in rel_str):
                    android_code_files += 1
                    txt = p.read_text(encoding="utf-8", errors="ignore")
                    if any(m in txt for m in FLUTTER_ANDROID_CUSTOM_MARKERS) or sum(1 for ln in txt.splitlines() if ln.strip()) > 25:
                        custom_android_code += 1

    stacks: set[str] = set()
    scaffolding: set[str] = set()
    if "Cargo.toml" in manifests or exts["rs"]:
        stacks.add("rust")
    if "composer.json" in manifests or exts["php"] or exts["phtml"]:
        stacks.add(php_fw or "php")
    js_ts = exts["js"] + exts["mjs"] + exts["ts"] + exts["tsx"] + exts["jsx"]
    if {"package.json", "bun.lock", "biome.json", "tsconfig.json"} & manifests or js_ts >= 2:
        stacks.add("web-spa" if ("spa-fw" in flags and "bun.lock" not in manifests) else "web-bun")
    is_flutter = "pubspec.yaml" in manifests or bool(exts["dart"])
    if is_flutter:
        stacks.add("flutter-dart")
    if "AndroidManifest.xml" in manifests or "android-gradle" in flags:
        if not is_flutter or "android-tv" in flags or "android-auto" in flags or custom_android_code > 0 or android_code_files > 1:
            stacks.add("android")
        else:
            scaffolding.add("android")
    if "android-tv" in flags:
        stacks.add("android-tv")
    if "android-auto" in flags:
        stacks.add("android-auto")
    if {"pyproject.toml", "requirements.txt", "uv.lock"} & manifests or exts["py"]:
        stacks.add("python")
    if not is_flutter:
        if "CMakeLists.txt" in manifests or exts["cpp"] or exts["cc"] or exts["c"] or exts["hpp"]:
            stacks.add("cpp")
    elif non_runner_cmake or primary_cpp > 0:
        stacks.add("cpp")
    elif runner_cmake or runner_cpp > 0:
        scaffolding.add("cpp")
    if exts["sql"] or "sql-database" in flags:
        stacks.add("sql-database")
    if exts["sh"] or exts["service"] or exts["timer"] or "shell-systemd" in flags:
        stacks.add("shell-systemd")
    if ".htaccess" in manifests:
        stacks.add("apache-isolation")
    if "go.mod" in manifests or exts["go"]:
        stacks.add("go")
    if not is_flutter:
        if "Package.swift" in manifests or exts["swift"]:
            stacks.add("swift")
    elif non_runner_pkg_swift or primary_swift > 0:
        stacks.add("swift")
    elif runner_swift > 0:
        scaffolding.add("swift")
    return stacks, scaffolding


def collect_git_diff_ranges(root: pathlib.Path) -> dict[str, list[tuple[int, int]] | None] | None:
    res = subprocess.run(
        ["git", "-C", str(root), "diff", "--unified=0", "HEAD", "--"],
        capture_output=True, text=True, check=False,
    )
    if res.returncode != 0:
        res = subprocess.run(
            ["git", "-C", str(root), "diff", "--unified=0", "--"],
            capture_output=True, text=True, check=False,
        )
        if res.returncode != 0:
            return None

    diff_map: dict[str, list[tuple[int, int]] | None] = {}
    cur: str | None = None
    for ln in res.stdout.splitlines():
        if ln.startswith("+++ b/"):
            cur = ln[6:].strip()
            diff_map.setdefault(cur, [])
        elif ln.startswith("+++ /dev/null"):
            cur = None
        elif ln.startswith("@@ ") and cur is not None:
            m = HUNK_RE.match(ln)
            if m:
                start = int(m.group(1))
                cnt = int(m.group(2)) if m.group(2) is not None else 1
                if cnt > 0 and diff_map[cur] is not None:
                    diff_map[cur].append((max(1, start - 2), start + cnt + 1))

    untracked = subprocess.run(
        ["git", "-C", str(root), "ls-files", "--others", "--exclude-standard"],
        capture_output=True, text=True, check=False,
    )
    if untracked.returncode == 0:
        for ln in untracked.stdout.splitlines():
            rel = ln.strip()
            if rel:
                diff_map[rel] = None
    return diff_map


def is_auditable_rel(rel: str, is_flutter: bool, include_scaffolding: bool) -> bool:
    if not rel or any(part in SKIP_DIRS for part in rel.split("/")):
        return False
    if not include_scaffolding and _is_runner_scaffolding_rel(rel, is_flutter):
        return False
    low = rel.lower()
    if any(low.endswith(sfx) for sfx in GENERATED_SUFFIXES) or "_generated." in low:
        return False
    fname = rel.rsplit("/", 1)[-1]
    if fname in ("AndroidManifest.xml", ".htaccess"):
        return True
    ext = fname.rsplit(".", 1)[-1].lower() if "." in fname else ""
    return ext in AUDITABLE_EXTS


def collect_candidate_files(
    root: pathlib.Path,
    is_flutter: bool,
    include_scaffolding: bool,
    diff_map: dict[str, list[tuple[int, int]] | None] | None,
) -> list[str]:
    if diff_map is not None:
        return sorted(
            rel for rel in diff_map
            if is_auditable_rel(rel, is_flutter, include_scaffolding) and (root / rel).is_file()
        )
    rg_bin = shutil.which("rg")
    if rg_bin:
        res = subprocess.run([rg_bin, "--files"], cwd=root, capture_output=True, text=True, check=False)
        if res.returncode == 0:
            return sorted(
                rel.replace("\\", "/")
                for rel in (ln.strip() for ln in res.stdout.splitlines())
                if is_auditable_rel(rel.replace("\\", "/"), is_flutter, include_scaffolding)
            )
    out: list[str] = []
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = pathlib.Path(dirpath).relative_to(root)
        depth = len(rel_dir.parts)
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS and not (depth > 0 and d.startswith("."))]
        if depth > 10:
            dirnames.clear()
            continue
        for fn in filenames:
            rel = (pathlib.Path(dirpath) / fn).relative_to(root).as_posix()
            if is_auditable_rel(rel, is_flutter, include_scaffolding):
                out.append(rel)
    return sorted(out)


def is_test_rel(rel: str) -> bool:
    low = rel.lower()
    if low.startswith(("tests/", "test/")) or any(seg in low for seg in ("/tests/", "/test/", "/__tests__/")):
        return True
    fn = low.rsplit("/", 1)[-1]
    return (
        fn.endswith(("_test.go", "_test.rs", "_test.dart", "_test.py", "test.kt", "tests.swift"))
        or fn.startswith("test_")
        or ".test." in fn
        or ".spec." in fn
    )


def sanitize_line(raw: str, state: dict, style: str) -> tuple[str, str]:
    no_comment: list[str] = []
    no_str: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        tq = state["triple"]
        if tq is not None:
            if raw[i:i + 3] == tq:
                state["triple"] = None
                i += 3
            else:
                i += 1
            continue
        if state["block"]:
            if raw[i:i + 2] == "*/":
                state["block"] = False
                i += 2
            else:
                i += 1
            continue
        if style == "c":
            if raw[i:i + 2] == "//":
                break
            if raw[i:i + 2] == "/*":
                state["block"] = True
                i += 2
                continue
        elif style == "hash":
            if raw[i] == "#":
                break
        elif style == "sql":
            if raw[i:i + 2] == "--":
                break
            if raw[i:i + 2] == "/*":
                state["block"] = True
                i += 2
                continue
        if style == "hash" and raw[i:i + 3] in ('"""', "'''"):
            q3 = raw[i:i + 3]
            end = raw.find(q3, i + 3)
            if end == -1:
                state["triple"] = q3
                break
            i = end + 3
            continue
        ch = raw[i]
        if ch in ('"', "'", "`"):
            if ch == "'" and style == "c" and i + 1 < n and (raw[i + 1].isalpha() or raw[i + 1] == "_") and (i + 2 >= n or raw[i + 2] != "'"):
                no_comment.append(ch)
                no_str.append(ch)
                i += 1
                continue
            no_comment.append(ch)
            no_str.append(ch)
            i += 1
            while i < n:
                c = raw[i]
                no_comment.append(c)
                if c == "\\" and i + 1 < n:
                    no_comment.append(raw[i + 1])
                    no_str.append("  ")
                    i += 2
                    continue
                if c == ch:
                    no_str.append(ch)
                    i += 1
                    break
                no_str.append(" ")
                i += 1
            continue
        no_comment.append(ch)
        no_str.append(ch)
        i += 1
    return "".join(no_comment), "".join(no_str)


def audit_file(
    root: pathlib.Path,
    rel: str,
    stacks: set[str],
    ranges: list[tuple[int, int]] | None,
) -> list[dict]:
    p = root / rel
    try:
        if p.stat().st_size > MAX_FILE_BYTES:
            return []
        content = p.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return []

    hits: list[dict] = []

    def add(rule_id: str, sev: str, skill: str, summary: str, line_no: int, raw_ln: str) -> None:
        if ranges is not None and not any(s <= line_no <= e for s, e in ranges):
            return
        if any(tok in raw_ln for tok in ("code-audit: ignore", "code-audit:ignore", "// nolint", "# noqa")):
            return
        hits.append({
            "ruleId": rule_id,
            "severity": sev,
            "skill": skill,
            "summary": summary,
            "file": rel,
            "line": line_no,
            "snippet": raw_ln.strip()[:140],
        })

    fname = rel.rsplit("/", 1)[-1]
    ext = fname.rsplit(".", 1)[-1].lower() if "." in fname else ""
    is_test = is_test_rel(rel)
    lines = content.splitlines()

    if fname == "AndroidManifest.xml" and "android-tv" in stacks:
        if "android.software.leanback" in content and "android:banner" not in content:
            add("TV001", "warn", "android-tv-standards",
                "Android TV manifest declares leanback without `android:banner` (320x180dp)",
                1, "<manifest ... android.software.leanback without android:banner>")
        return hits

    if ext == "service" and "shell-systemd" in stacks:
        if "[Service]" in content and ("NoNewPrivileges=true" not in content or "ProtectSystem=" not in content):
            add("SYS001", "warn", "shell-systemd-standards",
                "systemd [Service] unit missing `NoNewPrivileges=true` or `ProtectSystem=` sandboxing",
                1, "[Service] (missing NoNewPrivileges=true / ProtectSystem=)")
        return hits

    if ext == "sh" and "shell-systemd" in stacks:
        if "bash" in "\n".join(lines[:15]) and "pipefail" not in content:
            add("SH001", "warn", "shell-systemd-standards",
                "Bash script missing strict `set -euo pipefail` header",
                1, lines[0] if lines else "#!/usr/bin/env bash")

    if ext == "php" and "php" in stacks and not is_test and not any(x in rel for x in ("Views/", "views/", "config/")):
        if ("namespace " in content or "class " in content) and "strict_types" not in "\n".join(lines[:25]):
            add("PHP001", "warn", "php-standards",
                "PHP class/module missing `declare(strict_types=1);` near file header",
                1, lines[0] if lines else "<?php")

    style = "hash" if ext in ("py", "sh", "conf") else ("sql" if ext == "sql" else "c")
    state = {"block": False, "triple": None}
    in_rust_cfg_test = False
    rust_brace_depth = 0
    rust_lock: tuple[int, int] | None = None
    react_effect_win = 0
    has_dvh = "100dvh" in content

    for idx, raw_ln in enumerate(lines):
        line_no = idx + 1
        if ext == "rs" and raw_ln.strip().startswith("#[cfg(test)]"):
            in_rust_cfg_test = True
        is_prod = not is_test and not in_rust_cfg_test
        no_comment, no_str = sanitize_line(raw_ln, state, style)
        nc = no_comment.strip()
        ns = no_str.strip()
        if not nc:
            continue

        if ext in ("php", "phtml") and "php" in stacks:
            if ext == "php" and "json_decode(" in ns and "JSON_THROW_ON_ERROR" not in ns:
                add("PHP002", "warn", "php-standards", "`json_decode()` without `JSON_THROW_ON_ERROR` flag", line_no, raw_ln)
            if any(p in nc for p in ("echo $_GET", "echo $_POST", "<?= $_GET", "<?= $_POST")) or ("->query(" in nc and ("$_GET" in nc or "$_POST" in nc)):
                add("PHP003", "error", "php-standards", "Unescaped `$_GET`/`$_POST` superglobal in output or raw SQL query", line_no, raw_ln)
        elif ext == "sql" and "sql-database" in stacks:
            up = nc.upper()
            if "ENGINE=MYISAM" in up or "CHARSET=LATIN1" in up:
                add("SQL001", "error", "sql-database-standards", "Legacy `ENGINE=MyISAM` or `CHARSET=latin1` (require InnoDB + utf8mb4)", line_no, raw_ln)
            if (" FLOAT" in up or " DOUBLE" in up) and any(m in nc.lower() for m in ("price", "amount", "balance", "cost", "fee", "payout", "revenue")):
                add("SQL002", "error", "sql-database-standards", "Approximate `FLOAT`/`DOUBLE` on financial column (use `DECIMAL` or integer cents)", line_no, raw_ln)
        elif ext == "rs" and "rust" in stacks:
            if is_prod and ".unwrap()" in ns:
                add("RUST001", "warn", "rust-standards", "`.unwrap()` in production Rust path (prefer `?` or startup `.expect(\"why\")`)", line_no, raw_ln)
            if "unsafe {" in ns or ns.startswith("unsafe fn ") or " unsafe fn " in ns:
                if not any("SAFETY:" in l.upper() for l in lines[max(0, idx - 5):idx + 1]):
                    add("RUST002", "error", "rust-standards", "`unsafe` block/fn missing preceding `// SAFETY:` invariant comment", line_no, raw_ln)
            depth_after = max(0, rust_brace_depth + ns.count("{") - ns.count("}"))
            if rust_lock is not None:
                if depth_after < rust_lock[1] or ns.startswith("} else") or "drop(" in ns:
                    rust_lock = None
            if is_prod and ns.startswith("let ") and ".lock()" in ns:
                tail = ns.split(".lock()", 1)[1]
                tail = tail[len(".await"):] if tail.startswith(".await") else tail
                if tail.startswith(".unwrap()"):
                    tail = tail[len(".unwrap()"):]
                elif tail.startswith(".expect("):
                    end_p = tail.find(")")
                    tail = tail[end_p + 1:] if end_p != -1 else ""
                tail = tail.strip()
                if not (tail.startswith(".") or tail.startswith("[")):
                    rust_lock = (line_no, rust_brace_depth)
            if is_prod and rust_lock is not None and line_no > rust_lock[0] and ".await" in ns:
                add("RUST003", "error", "rust-standards", "`MutexGuard` potentially held across `.await` (drop guard before awaiting)", line_no, raw_ln)
                rust_lock = None
            rust_brace_depth = depth_after
        elif ext == "go" and "go" in stacks:
            if is_prod and ("http.ListenAndServe(" in ns or "http.ListenAndServeTLS(" in ns):
                add("GO001", "error", "go-standards", "`http.ListenAndServe` uses zero timeouts (configure `http.Server{ReadHeaderTimeout: ...}`)", line_no, raw_ln)
            if is_prod and any(x in ns for x in ("http.Get(", "http.Post(", "http.DefaultClient")):
                add("GO002", "warn", "go-standards", "Unbounded `http.DefaultClient` / `http.Get` without explicit `http.Client{Timeout}`", line_no, raw_ln)
            if is_prod and "fmt.Errorf(" in nc and "err)" in nc and ("%v" in nc or "%s" in nc) and "%w" not in nc:
                add("GO003", "warn", "go-standards", "`fmt.Errorf` formats `err` with `%v`/`%s` instead of `%w` error-chain wrapping", line_no, raw_ln)
        elif ext == "py" and "python" in stacks:
            if "datetime.utcnow(" in ns or "datetime.utcfromtimestamp(" in ns:
                add("PY001", "error", "python-standards", "Deprecated `datetime.utcnow()` (use timezone-aware `datetime.now(datetime.UTC)`)", line_no, raw_ln)
            if is_prod and ("shell=True" in ns or "os.system(" in ns):
                add("PY002", "error", "python-standards", "`shell=True` / `os.system()` shell injection hazard (pass argument list)", line_no, raw_ln)
            if ns == "except:" or ns.startswith("except: "):
                add("PY003", "warn", "python-standards", "Bare `except:` swallows `KeyboardInterrupt` and `asyncio.CancelledError`", line_no, raw_ln)
        elif ext in ("c", "cc", "cpp", "h", "hpp") and "cpp" in stacks:
            for bad_fn in ("strcpy(", "strcat(", "sprintf(", "gets("):
                if bad_fn in ns:
                    pre = ns.split(bad_fn, 1)[0]
                    prev = pre[-1] if pre else " "
                    if not prev.isalnum() and prev != "_":
                        add("CPP001", "error", "cpp-standards", "Unbounded C buffer write (`strcpy`/`strcat`/`sprintf`/`gets`)", line_no, raw_ln)
                        break
            if is_prod and ext != "c" and ("= new " in ns or ns.startswith("delete ") or " delete " in ns) and "= delete" not in ns:
                add("CPP002", "warn", "cpp-standards", "Raw owning `new`/`delete` (prefer RAII `std::make_unique` / Rule of Zero)", line_no, raw_ln)
        elif ext == "dart" and "flutter-dart" in stacks:
            if "WillPopScope" in ns:
                add("FLUT001", "error", "flutter-dart-standards", "Deprecated `WillPopScope` breaks predictive back (migrate to `PopScope`)", line_no, raw_ln)
            if "MediaQuery.of(" in ns and any(x in ns for x in (").size", ").padding", ").viewInsets", ").viewPadding")):
                add("FLUT002", "warn", "flutter-dart-standards", "`MediaQuery.of(context)` causes full-tree rebuilds (use `sizeOf`/`viewPaddingOf`)", line_no, raw_ln)
        elif ext in ("kt", "java") and "android" in stacks:
            if is_prod and any(x in ns for x in ("GlobalScope.launch", "GlobalScope.async", ".fallbackToDestructiveMigration()")):
                add("AND001", "error", "android-kotlin-standards", "`GlobalScope` leak or `fallbackToDestructiveMigration()` in production Android code", line_no, raw_ln)
            if "UnusedMaterial3ScaffoldPaddingParameter" in nc:
                add("AND002", "warn", "android-kotlin-standards", "Discarded `Scaffold` `innerPadding` breaks Android 15+ edge-to-edge insets", line_no, raw_ln)
            if "BackHandler(enabled = true)" in ns or ns.startswith("BackHandler {"):
                add("AND003", "warn", "android-kotlin-standards", "Unconditional `BackHandler` blocks Android 15+ predictive-back swipe previews", line_no, raw_ln)
            if "android-auto" in stacks and ".setMaxItems(6)" in ns:
                add("AUTO001", "warn", "android-auto-standards", "Hardcoded `.setMaxItems(6)` (query dynamic `ConstraintManager.getContentLimit`)", line_no, raw_ln)
        elif ext == "swift" and "swift" in stacks:
            if any(x in ns for x in (": ObservableObject", "@Published ", "@StateObject ")):
                add("SWIFT001", "warn", "swift-apple-standards", "Legacy `ObservableObject`/`@Published` (prefer Swift `@Observable` + `@State`/`@Bindable`)", line_no, raw_ln)
            if is_prod and ("Task.detached" in ns or "try! " in ns):
                add("SWIFT002", "warn", "swift-apple-standards", "`Task.detached` or `try!` in production Swift code", line_no, raw_ln)
        elif ext in ("ts", "tsx", "js", "jsx", "css", "html") and ("web-bun" in stacks or "web-spa" in stacks):
            w_skill = "typescript-react-standards" if "web-spa" in stacks else "web-bun-standards"
            if ("<div " in nc or "<span " in nc) and ("onClick=" in nc or "onclick=" in nc) and "role=" not in nc and "tabindex=" not in nc.lower():
                add("WEB001", "warn", w_skill, "`<div>`/`<span>` click handler without keyboard/ARIA semantics (use `<button type=\"button\">`)", line_no, raw_ln)
            if "dangerouslySetInnerHTML" in ns or ".innerHTML =" in ns:
                add("WEB002", "error", w_skill, "Raw HTML injection sink (`dangerouslySetInnerHTML` / `innerHTML`)", line_no, raw_ln)
            if not has_dvh and "100vh" in nc:
                add("WEB003", "warn", w_skill, "`100vh` without `100dvh` clips under mobile browser chrome", line_no, raw_ln)
            if "web-spa" in stacks:
                if "useEffect(" in ns:
                    react_effect_win = 8
                elif react_effect_win > 0:
                    react_effect_win -= 1
                    if ("fetch(" in ns or "axios." in ns) and "AbortController" not in content:
                        add("REACT001", "warn", "typescript-react-standards", "`useEffect` client fetch waterfall without `AbortController` (prefer RSC/Actions or TanStack Query)", line_no, raw_ln)
                        react_effect_win = 0
                if is_prod and ext in ("ts", "tsx") and (": any" in ns or " as any" in ns):
                    add("REACT002", "warn", "typescript-react-standards", "Explicit TypeScript `any` escape hatch (use `unknown` + narrowing or discriminated unions)", line_no, raw_ln)
        elif ext == "sh" and "shell-systemd" in stacks:
            if (nc.startswith("local ") or nc.startswith("export ")) and "=$(" in nc:
                add("SH002", "warn", "shell-systemd-standards", "`local/export var=$(cmd)` masks subshell exit code under `set -e` (declare then assign)", line_no, raw_ln)
        elif ext == "conf" and "apache-isolation" in stacks:
            if "chmod 777" in nc or "www-data ALL=" in nc:
                add("OPS001", "error", "linux-web-hardening", "Unsafe `chmod 777` or `www-data` sudo grant", line_no, raw_ln)
    return hits


def fingerprint(f: dict) -> str:
    norm = " ".join(f["snippet"].split())[:120]
    return f"{f['ruleId']}|{f['file']}|{norm}"


def main() -> int:
    args = sys.argv[1:]
    target_dir: pathlib.Path | None = None
    diff_only = False
    strict = False
    show_all = False
    as_json = False
    errors_only = False
    write_baseline = False
    no_baseline = False
    include_scaffolding = False
    baseline_override: pathlib.Path | None = None
    stack_filter: set[str] = set()

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--diff":
            diff_only = True
        elif a == "--strict":
            strict = True
        elif a == "--all":
            show_all = True
        elif a == "--json":
            as_json = True
        elif a == "--write-baseline":
            write_baseline = True
        elif a == "--no-baseline":
            no_baseline = True
        elif a == "--include-scaffolding":
            include_scaffolding = True
        elif a == "--baseline":
            i += 1
            if i >= len(args):
                print("audit_code.py: --baseline requires a path", file=sys.stderr)
                return 2
            baseline_override = pathlib.Path(args[i])
        elif a == "--stack":
            i += 1
            if i >= len(args):
                print("audit_code.py: --stack requires comma-separated stacks", file=sys.stderr)
                return 2
            stack_filter.update(s.strip() for s in args[i].split(",") if s.strip())
        elif a == "--severity":
            i += 1
            if i >= len(args) or args[i] not in ("warn", "error"):
                print("audit_code.py: --severity expects 'warn' or 'error'", file=sys.stderr)
                return 2
            errors_only = args[i] == "error"
        elif a in ("-h", "--help"):
            print(__doc__.strip())
            return 0
        elif a.startswith("-"):
            print(f"audit_code.py: unknown flag '{a}'", file=sys.stderr)
            return 2
        else:
            target_dir = pathlib.Path(a)
        i += 1

    root = (target_dir or pathlib.Path.cwd()).resolve()
    if not root.is_dir():
        print(f"audit_code.py: '{root}' is not a directory", file=sys.stderr)
        return 2

    t0 = time.monotonic()
    active_stacks, scaffolding = detect_stacks(root)
    if include_scaffolding:
        active_stacks |= scaffolding
    if stack_filter:
        active_stacks &= stack_filter
    is_flutter = "flutter-dart" in active_stacks or (root / "pubspec.yaml").is_file()

    diff_map = collect_git_diff_ranges(root) if diff_only else None
    files = collect_candidate_files(root, is_flutter, include_scaffolding, diff_map)

    all_findings: list[dict] = []
    for rel in files:
        ranges = diff_map.get(rel) if diff_map is not None else None
        all_findings.extend(audit_file(root, rel, active_stacks, ranges))

    sg_bin = shutil.which("ast-grep")
    sg_cfg = next(
        (p for p in (
            root / "sgconfig.yml",
            root / "sgconfig.yaml",
            root / ".agents" / "ast-grep" / "sgconfig.yml",
            root / ".agents" / "ast-grep" / "sgconfig.yaml",
        ) if p.is_file()),
        None,
    )
    if sg_bin and sg_cfg is not None:
        sg_res = subprocess.run(
            [sg_bin, "scan", "-c", str(sg_cfg), "--json=compact"],
            cwd=root, capture_output=True, text=True, check=False,
        )
        try:
            for item in json.loads(sg_res.stdout or "[]"):
                rel = str(item.get("file", "")).lstrip("./").replace("\\", "/")
                line_no = int(item.get("range", {}).get("start", {}).get("line", 0)) + 1
                if diff_map is not None:
                    if rel not in diff_map:
                        continue
                    r_list = diff_map[rel]
                    if r_list is not None and not any(s <= line_no <= e for s, e in r_list):
                        continue
                all_findings.append({
                    "ruleId": str(item.get("ruleId", "AST001")),
                    "severity": "error" if item.get("severity") == "error" else "warn",
                    "skill": "ast-grep",
                    "summary": str(item.get("message", "ast-grep structural match")),
                    "file": rel,
                    "line": line_no,
                    "snippet": str(item.get("lines", "")).splitlines()[0].strip()[:140] if item.get("lines") else "",
                })
        except ValueError:
            pass

    all_findings.sort(key=lambda f: (0 if f["severity"] == "error" else 1, f["ruleId"], f["file"], f["line"]))
    baseline_path = baseline_override or (root / ".agents" / "audit-baseline.json")

    if write_baseline:
        baseline_path.parent.mkdir(parents=True, exist_ok=True)
        fps = sorted({fingerprint(f) for f in all_findings})
        baseline_path.write_text(json.dumps({"schemaVersion": 1, "fingerprints": fps}, indent=2) + "\n", encoding="utf-8")
        print(f"[code-audit] Wrote {len(fps)} finding fingerprint(s) to {baseline_path}")
        return 0

    baseline_set: set[str] = set()
    if not no_baseline and baseline_path.is_file():
        try:
            baseline_set = set(json.loads(baseline_path.read_text(encoding="utf-8")).get("fingerprints", []))
        except (OSError, ValueError):
            pass

    suppressed = 0
    active: list[dict] = []
    for f in all_findings:
        if baseline_set and fingerprint(f) in baseline_set:
            suppressed += 1
            continue
        if errors_only and f["severity"] != "error":
            continue
        active.append(f)

    elapsed_ms = int((time.monotonic() - t0) * 1000)
    err_cnt = sum(1 for f in active if f["severity"] == "error")
    warn_cnt = sum(1 for f in active if f["severity"] == "warn")
    sorted_stacks = sorted(active_stacks)

    if as_json:
        print(json.dumps({
            "workspace": str(root),
            "filesScanned": len(files),
            "elapsedMs": elapsed_ms,
            "stacks": sorted_stacks,
            "errors": err_cnt,
            "warnings": warn_cnt,
            "baselinedSuppressed": suppressed,
            "findings": active,
        }))
    else:
        mode = "git-diff" if diff_only else "workspace"
        print(f"[code-audit] {root} ({len(files)} files scanned in {elapsed_ms}ms | mode: {mode} | stacks: {', '.join(sorted_stacks) or '(none)'})")
        b_note = f"; {suppressed} baselined legacy hit(s) suppressed" if suppressed else ""
        if not active:
            print(f"  Status: CLEAN (0 errors, 0 warnings{b_note})")
        else:
            status = "ACTION_REQUIRED" if err_cnt else "NEEDS_REVIEW"
            print(f"  Status: {status} ({err_cnt} error(s), {warn_cnt} warning(s){b_note})")
            grouped: dict[str, list[dict]] = {}
            for f in active:
                grouped.setdefault(f["ruleId"], []).append(f)
            for rid, items in grouped.items():
                first = items[0]
                u_files = len({x["file"] for x in items})
                print(f"  [{first['severity'].upper()}] {rid} ({first['skill']}) — {first['summary']} ({len(items)} hit(s) across {u_files} file(s)):")
                limit = len(items) if show_all else DEFAULT_EXAMPLES
                for it in items[:limit]:
                    print(f"    - {it['file']}:{it['line']}  {it['snippet']}")
                if len(items) > limit:
                    print(f"    (+{len(items) - limit} more hit(s); pass --all to list every location)")
            print("  Next: Inspect +/-10-line slices via `read_file(StartLine, EndLine)` to verify context before proposing fixes.")

    return 1 if (err_cnt > 0 or (strict and warn_cnt > 0)) else 0


if __name__ == "__main__":
    sys.exit(main())
