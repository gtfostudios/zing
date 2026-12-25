#!/usr/bin/env python3
"""Portable zero-dependency 5-layer workspace, repo-gate, build-cache, and toolchain auditor."""
import collections
import json
import os
import pathlib
import re
import shutil
import sys

SKIP = {
    ".git", ".hg", "node_modules", "target", "vendor", "build", ".gradle",
    ".dart_tool", "__pycache__", ".venv", "venv", "dist", "tmp", ".agents",
}
MANIFESTS = {
    "Cargo.toml", "package.json", "bun.lock", "bun.lockb", "biome.json",
    "tsconfig.json", "composer.json", "pubspec.yaml", "build.gradle.kts",
    "build.gradle", "AndroidManifest.xml", "CMakeLists.txt", "Makefile",
    "pyproject.toml", "requirements.txt", "uv.lock", ".htaccess",
    "Dockerfile", "compose.yml", "go.mod", "Package.swift",
}
EXTS = {
    "php", "phtml", "rs", "kt", "kts", "java", "dart", "py", "c", "cc",
    "cpp", "h", "hpp", "js", "mjs", "ts", "tsx", "jsx", "css", "sql",
    "sh", "service", "timer", "go", "swift",
}
SPA_FRAMEWORKS = ('"react"', '"next"', '"vue"', '"nuxt"', '"svelte"', '"@angular/core"', '"astro"')
FLUTTER_CPP_RUNNER_PREFIXES = (
    "linux/runner/", "linux/flutter/", "windows/runner/", "windows/flutter/",
    "ios/Runner/", "ios/Flutter/", "macos/Runner/", "macos/Flutter/",
)
FLUTTER_SWIFT_RUNNER_PREFIXES = (
    "ios/Runner/", "ios/RunnerTests/", "ios/Flutter/",
    "macos/Runner/", "macos/RunnerTests/", "macos/Flutter/",
)
FLUTTER_CPP_CUSTOM_MARKERS = (
    "MethodChannel", "EventChannel", "FlMethodChannel", "FFI_PLUGIN_EXPORT", "DART_EXPORT",
)
FLUTTER_SWIFT_CUSTOM_MARKERS = (
    "FlutterMethodChannel", "FlutterEventChannel", "FlutterBasicMessageChannel",
)
FLUTTER_ANDROID_CUSTOM_MARKERS = (
    "MethodChannel", "EventChannel", "BasicMessageChannel", "FlutterPlugin", "@Composable",
)
MAKE_TARGET_RE = re.compile(r"^([a-zA-Z0-9][a-zA-Z0-9._-]{0,30})\s*:(?!=)")
GATE_KEY_RE = re.compile(
    r"^(verify|check(?:[:_-][a-z0-9_-]+)?|lint(?:[:_-][a-z0-9_-]+)?|test(?:[:_-][a-z0-9_-]+)?|"
    r"typecheck|build|ci|fmt|format|stan|phpstan|psalm|audit|analyze)$",
    re.IGNORECASE,
)


def _matches_rel_prefix(rel: str, prefixes: tuple[str, ...]) -> bool:
    return any(rel.startswith(px) or f"/{px}" in rel for px in prefixes)


def _is_flutter_cpp_runner_path(rel: str) -> bool:
    if _matches_rel_prefix(rel, FLUTTER_CPP_RUNNER_PREFIXES):
        return True
    return rel in ("linux/CMakeLists.txt", "windows/CMakeLists.txt") or rel.endswith(
        ("/linux/CMakeLists.txt", "/windows/CMakeLists.txt")
    )


def _is_flutter_android_path(rel: str) -> bool:
    return rel.startswith("android/") or "/android/" in rel


def _has_custom_flutter_android_code(txt: str) -> bool:
    if any(m in txt for m in FLUTTER_ANDROID_CUSTOM_MARKERS):
        return True
    return sum(1 for ln in txt.splitlines() if ln.strip()) > 25


def extract_gates(root: pathlib.Path) -> list[str]:
    gates: list[str] = []
    for mk_name, runner in (("Makefile", "make"), ("GNUmakefile", "make"), ("justfile", "just")):
        mk = root / mk_name
        if mk.is_file():
            for line in mk.read_text(encoding="utf-8", errors="ignore")[:65536].splitlines():
                m = MAKE_TARGET_RE.match(line)
                if m and GATE_KEY_RE.match(m.group(1)):
                    cmd = f"{runner} {m.group(1)}"
                    if cmd not in gates:
                        gates.append(cmd)
    for fn, default_runner in (("package.json", "npm run"), ("composer.json", "composer")):
        p = root / fn
        if p.is_file():
            try:
                data = json.loads(p.read_text(encoding="utf-8", errors="ignore")[:65536])
            except json.JSONDecodeError:
                data = {}
            runner = "bun run" if fn == "package.json" and ((root / "bun.lock").is_file() or (root / "bun.lockb").is_file()) else default_runner
            scripts = data.get("scripts") if isinstance(data.get("scripts"), dict) else {}
            for k in scripts:
                if GATE_KEY_RE.match(str(k)):
                    gates.append(f"{runner} {k}")
    return gates[:8]


def scan_repo(root: pathlib.Path):
    exts: collections.Counter[str] = collections.Counter()
    manifests: set[str] = set()
    flags: set[str] = set()
    php_framework: str | None = None
    total = 0
    # Track primary vs untouched Flutter host-runner boilerplate for 3-way detector parity.
    non_runner_cmake = False
    runner_cmake = False
    non_runner_pkg_swift = False
    primary_cpp = 0
    runner_cpp = 0
    primary_swift = 0
    runner_swift = 0
    android_code_files = 0
    custom_android_code = 0

    def current_stats():
        return (
            exts, manifests, flags, php_framework, total,
            non_runner_cmake, runner_cmake, non_runner_pkg_swift,
            primary_cpp, runner_cpp, primary_swift, runner_swift,
            android_code_files, custom_android_code,
        )

    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [
            d for d in dirnames
            if d not in SKIP and not (dirpath != str(root) and d.startswith("."))
        ]
        if "systemd" in dirnames:
            flags.add("shell-systemd")
        for fn in filenames:
            total += 1
            if total > 40000:
                return current_stats()
            p = pathlib.Path(dirpath) / fn
            rel = p.relative_to(root).as_posix()
            if fn in MANIFESTS:
                manifests.add("bun.lock" if fn == "bun.lockb" else fn)
            if fn == "CMakeLists.txt":
                if _is_flutter_cpp_runner_path(rel):
                    runner_cmake = True
                else:
                    non_runner_cmake = True
            if fn == "Package.swift" and not _matches_rel_prefix(rel, FLUTTER_SWIFT_RUNNER_PREFIXES):
                non_runner_pkg_swift = True
            if fn == "Makefile":
                mtxt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                if any(k in mtxt for k in ("shellcheck", "shfmt", "systemctl")):
                    flags.add("shell-systemd")
            if "/migrations/" in str(p).lower():
                flags.add("sql-database")
            if fn == "package.json":
                txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                if any(fw in txt for fw in SPA_FRAMEWORKS):
                    flags.add("spa-framework")
            if fn == "composer.json":
                txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                if '"laravel/framework"' in txt:
                    php_framework = "php-laravel"
                elif '"symfony/framework-bundle"' in txt:
                    php_framework = "php-symfony"
            if fn in ("build.gradle", "build.gradle.kts"):
                txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                if "com.android." in txt or "android {" in txt:
                    flags.add("android-gradle")
            if fn == "AndroidManifest.xml":
                txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                if "leanback" in txt.lower():
                    flags.add("android-tv")
                if (
                    "car.application" in txt
                    or "CarAppService" in txt
                    or "MediaLibraryService" in txt
                ):
                    flags.add("android-auto")
            ext = p.suffix.lstrip(".").lower()
            if ext in EXTS:
                exts[ext] += 1
                if ext in ("c", "cc", "cpp", "hpp"):
                    if _is_flutter_cpp_runner_path(rel):
                        txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                        if any(m in txt for m in FLUTTER_CPP_CUSTOM_MARKERS):
                            primary_cpp += 1
                        else:
                            runner_cpp += 1
                    else:
                        primary_cpp += 1
                elif ext == "swift":
                    if _matches_rel_prefix(rel, FLUTTER_SWIFT_RUNNER_PREFIXES):
                        txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                        if any(m in txt for m in FLUTTER_SWIFT_CUSTOM_MARKERS):
                            primary_swift += 1
                        else:
                            runner_swift += 1
                    else:
                        primary_swift += 1
                elif ext in ("kt", "java"):
                    android_code_files += 1
                    if not _is_flutter_android_path(rel):
                        custom_android_code += 1
                    else:
                        txt = p.read_text(encoding="utf-8", errors="ignore")[:65536]
                        if _has_custom_flutter_android_code(txt):
                            custom_android_code += 1
    return current_stats()


def main() -> None:
    root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
    (
        exts, manifests, flags, php_framework, total,
        non_runner_cmake, runner_cmake, non_runner_pkg_swift,
        primary_cpp, runner_cpp, primary_swift, runner_swift,
        android_code_files, custom_android_code,
    ) = scan_repo(root)
    stacks: list[str] = []
    scaffolding: list[str] = []
    if "Cargo.toml" in manifests or exts["rs"]:
        stacks.append("rust")
    if "composer.json" in manifests or exts["php"] or exts["phtml"]:
        stacks.append(php_framework or "php")
    js_ts = exts["js"] + exts["mjs"] + exts["ts"] + exts["tsx"] + exts["jsx"]
    if {"package.json", "bun.lock", "biome.json", "tsconfig.json"} & manifests or js_ts >= 2:
        if "spa-framework" in flags and "bun.lock" not in manifests:
            stacks.append("web-spa")
        else:
            stacks.append("web-bun")
    is_flutter = "pubspec.yaml" in manifests or bool(exts["dart"])
    if is_flutter:
        stacks.append("flutter-dart")
    if "AndroidManifest.xml" in manifests or "android-gradle" in flags:
        if (
            not is_flutter
            or "android-tv" in flags
            or "android-auto" in flags
            or custom_android_code > 0
            or android_code_files > 1
        ):
            stacks.append("android")
        else:
            scaffolding.append("android")
    else:
        if exts["java"]:
            stacks.append("java")
        if exts["kt"]:
            stacks.append("kotlin-jvm")
    if "android-tv" in flags:
        stacks.append("android-tv")
    if "android-auto" in flags:
        stacks.append("android-auto")
    if {"pyproject.toml", "requirements.txt", "uv.lock"} & manifests or exts["py"]:
        stacks.append("python")
    if not is_flutter:
        if "CMakeLists.txt" in manifests or exts["cpp"] or exts["cc"] or exts["c"] or exts["hpp"]:
            stacks.append("cpp")
    else:
        if non_runner_cmake or primary_cpp > 0:
            stacks.append("cpp")
        elif runner_cmake or runner_cpp > 0:
            scaffolding.append("cpp")
    if exts["sql"] or "sql-database" in flags:
        stacks.append("sql-database")
    if exts["sh"] or exts["service"] or exts["timer"] or "shell-systemd" in flags:
        stacks.append("shell-systemd")
    if ".htaccess" in manifests:
        stacks.append("apache-isolation")
    if "go.mod" in manifests or exts["go"]:
        stacks.append("go")
    if not is_flutter:
        if "Package.swift" in manifests or exts["swift"]:
            stacks.append("swift")
    else:
        if non_runner_pkg_swift or primary_swift > 0:
            stacks.append("swift")
        elif runner_swift > 0:
            scaffolding.append("swift")

    tool_names = (
        "rg", "fd", "fdfind", "ast-grep", "rtk", "jaq", "jq", "zing", "php", "bun",
        "biome", "eslint", "cargo", "ruff", "uv", "flutter", "dart",
        "clang-tidy", "cmake", "ninja", "sccache", "ccache", "shellcheck",
        "shfmt", "gitleaks",
    )
    tools = [t for t in tool_names if shutil.which(t)]
    gates = extract_gates(root)
    top_exts = " ".join(f".{k}:{v}" for k, v in exts.most_common(10)) or "(no source files)"
    print(f"[env-audit] {root}")
    print(f"1. Code Census ({total} files): {top_exts}")
    if manifests:
        print(f"   Manifests: {', '.join(sorted(manifests))}")
    print(f"2. Detected Stacks: {', '.join(stacks) or '(none)'}")
    if scaffolding:
        print(f"   Runner Scaffolding (optional, skipped by default): {', '.join(sorted(scaffolding))}")
    print(f"3. Installed Tools/Caches/Linters: {', '.join(tools)}")
    if gates:
        print(f"4. Extracted Repo Verification Gates: {', '.join(gates)}")


if __name__ == "__main__":
    main()
