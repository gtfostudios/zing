use crate::ai;
use crate::config::load_project_config;
use crate::plugins::discover_inventory;
use crate::tools::{find_binary, load_user_tools};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const MAX_WALK_FILES: usize = 40_000;

pub(crate) const SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "vendor",
    "build",
    ".gradle",
    ".dart_tool",
    ".idea",
    "__pycache__",
    ".venv",
    "venv",
    ".ruff_cache",
    "dist",
    "tmp",
    "storage",
    "private",
    "cache",
    ".agents",
];

const FLUTTER_CPP_RUNNER_PREFIXES: &[&str] = &[
    "linux/runner/",
    "linux/flutter/",
    "windows/runner/",
    "windows/flutter/",
    "ios/Runner/",
    "ios/Flutter/",
    "macos/Runner/",
    "macos/Flutter/",
];

const FLUTTER_SWIFT_RUNNER_PREFIXES: &[&str] = &[
    "ios/Runner/",
    "ios/RunnerTests/",
    "ios/Flutter/",
    "macos/Runner/",
    "macos/RunnerTests/",
    "macos/Flutter/",
];

const FLUTTER_CPP_CUSTOM_MARKERS: &[&str] = &[
    "MethodChannel",
    "EventChannel",
    "FlMethodChannel",
    "FFI_PLUGIN_EXPORT",
    "DART_EXPORT",
];

const FLUTTER_SWIFT_CUSTOM_MARKERS: &[&str] = &[
    "FlutterMethodChannel",
    "FlutterEventChannel",
    "FlutterBasicMessageChannel",
];

const FLUTTER_ANDROID_CUSTOM_MARKERS: &[&str] = &[
    "MethodChannel",
    "EventChannel",
    "BasicMessageChannel",
    "FlutterPlugin",
    "@Composable",
];

fn matches_rel_prefix(rel: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|px| {
        if rel.starts_with(px) {
            return true;
        }
        let nested = format!("/{px}");
        rel.contains(&nested)
    })
}

fn is_flutter_cpp_runner_path(rel: &str) -> bool {
    if matches_rel_prefix(rel, FLUTTER_CPP_RUNNER_PREFIXES) {
        return true;
    }
    rel == "linux/CMakeLists.txt"
        || rel == "windows/CMakeLists.txt"
        || rel.ends_with("/linux/CMakeLists.txt")
        || rel.ends_with("/windows/CMakeLists.txt")
}

fn is_flutter_android_path(rel: &str) -> bool {
    rel.starts_with("android/") || rel.contains("/android/")
}

pub(crate) fn detect_workspace_stacks(root: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut scan = RepoScan::default();
    walk_repo(root, root, 0, &mut scan);
    classify_stacks_with_scaffolding(&scan)
}

pub(crate) fn is_runner_scaffolding_rel_path(rel: &str, is_flutter: bool) -> bool {
    if !is_flutter {
        return false;
    }
    is_flutter_cpp_runner_path(rel) || matches_rel_prefix(rel, FLUTTER_SWIFT_RUNNER_PREFIXES)
}

fn has_custom_flutter_android_code(txt: &str) -> bool {
    if FLUTTER_ANDROID_CUSTOM_MARKERS
        .iter()
        .any(|m| txt.contains(m))
    {
        return true;
    }
    txt.lines().filter(|ln| !ln.trim().is_empty()).count() > 25
}

#[derive(Default)]
struct RepoScan {
    ext_counts: BTreeMap<String, usize>,
    manifests: BTreeSet<String>,
    has_rust_jni_cdylib: bool,
    has_rust_thin_lto: bool,
    has_android_gradle: bool,
    has_android_tv: bool,
    has_android_auto: bool,
    has_gradle_build_cache: bool,
    has_sql_migrations: bool,
    has_systemd_units: bool,
    has_spa_framework: bool,
    php_framework: Option<&'static str>,
    non_runner_cmake: bool,
    runner_cmake: bool,
    non_runner_pkg_swift: bool,
    primary_cpp_files: usize,
    runner_cpp_files: usize,
    primary_swift_files: usize,
    runner_swift_files: usize,
    android_code_files: usize,
    custom_android_code: usize,
    files_scanned: usize,
}

pub fn run(args: &[String]) -> ExitCode {
    let ai_early = ai::has_ai_flag(args);
    let mut target_dir: Option<PathBuf> = None;
    let mut catalog_dirs: Vec<PathBuf> = Vec::new();
    let mut as_json = false;
    let mut as_ai = false;
    let mut top: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--ai" => as_ai = true,
            "--top" => {
                i += 1;
                match ai::parse_top(args.get(i)) {
                    Ok(v) => top = Some(v),
                    Err(msg) => {
                        if ai_early {
                            ai::eprint_err("env-audit", msg, None);
                        } else {
                            eprintln!("zing env-audit: {msg}");
                        }
                        return ExitCode::from(2);
                    }
                }
            }
            "--catalog" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    catalog_dirs.push(PathBuf::from(p));
                } else {
                    if ai_early {
                        ai::eprint_err("env-audit", "--catalog requires a directory path", None);
                    } else {
                        eprintln!("zing env-audit: --catalog requires a directory path");
                    }
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing env-audit [--json | --ai] [--top <N>] [--catalog <skills_dir>] [project_dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                if ai_early {
                    ai::eprint_err(
                        "env-audit",
                        &format!("unknown option '{other}'"),
                        Some("run 'zing env-audit --help'"),
                    );
                } else {
                    eprintln!("zing env-audit: unknown option '{other}'");
                }
                return ExitCode::from(2);
            }
            other => target_dir = Some(PathBuf::from(other)),
        }
        i += 1;
    }

    let root = target_dir
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    if !root.is_dir() {
        if ai_early {
            ai::eprint_err(
                "env-audit",
                &format!("'{}' is not a directory", root.display()),
                None,
            );
        } else {
            eprintln!("zing env-audit: '{}' is not a directory", root.display());
        }
        return ExitCode::from(2);
    }

    let zing_cfg = load_project_config(&root);
    if catalog_dirs.is_empty() {
        if let Ok(env_dir) = env::var("ZING_SKILLS_DIR") {
            let p = PathBuf::from(env_dir.trim());
            if p.is_dir() {
                catalog_dirs.push(p);
            }
        }
        for p in &zing_cfg.skills_catalogs {
            if p.is_dir() && !catalog_dirs.contains(p) {
                catalog_dirs.push(p.clone());
            }
        }
        if let Ok(exe) = env::current_exe() {
            if let Some(bin_dir) = exe.parent() {
                for cand in [bin_dir.join("../share/zing/skills"), bin_dir.join("skills")] {
                    if cand.is_dir() && !catalog_dirs.contains(&cand) {
                        catalog_dirs.push(cand);
                    }
                }
            }
        }
    }

    // Layer 1: Deep codebase & manifest census
    let mut scan = RepoScan::default();
    walk_repo(&root, &root, 0, &mut scan);

    // Layer 2: Fast CLI, build caches, and deterministic linters
    let tools = probe_tools();

    // Layer 3: Detected stacks + optional Flutter runner scaffolding + Day-1 build/cache & repo gate advice
    let (stacks, scaffolding) = classify_stacks_with_scaffolding(&scan);
    let cache_notes = evaluate_build_caches(&stacks, &scan, &tools);
    let repo_gates = extract_repo_gates(&root);

    // Layer 4: Relevant running systemd services (Linux)
    let services = probe_relevant_services();

    // Layer 5: Antigravity plugins, mounted skills, conflict detection & catalog gaps
    let plugin_inv = discover_inventory(&root);
    let mounted_skills = plugin_inv.all_mounted_skill_names();
    let mut catalog_skills = BTreeSet::new();
    for cdir in &catalog_dirs {
        for s in list_skill_names_in(cdir) {
            catalog_skills.insert(s);
        }
    }

    let desired = recommend_skills(&stacks);
    let mut active_matched = Vec::new();
    let mut covered_by_plugins = Vec::new();
    let mut mount_from_catalog = Vec::new();
    let mut uncovered_gaps = Vec::new();

    for (stack_label, candidates) in &desired {
        if let Some(hit) = candidates.iter().find(|c| mounted_skills.contains(**c)) {
            active_matched.push(format!("{hit} ({stack_label})"));
        } else if let Some(plug_id) = plugin_inv.plugin_covering_domain(stack_label) {
            covered_by_plugins.push(format!("{plug_id} ({stack_label})"));
        } else if let Some(avail) = candidates.iter().find(|c| catalog_skills.contains(**c)) {
            mount_from_catalog.push(format!("{avail} ({stack_label})"));
        } else {
            uncovered_gaps.push(format!(
                "{stack_label} -> synthesize `{}` via skill-architect",
                candidates[0]
            ));
        }
    }

    let plugin_ids: Vec<String> = plugin_inv.plugins.iter().map(|p| p.id.clone()).collect();
    let duplicate_names: Vec<String> = plugin_inv.duplicate_skills.keys().cloned().collect();
    let (missing_fast, install_hints) = recommend_companion_tools(&tools);
    let context_tools = recommend_context_tools(&stacks, &scan, &tools);
    let user_tools: Vec<String> = load_user_tools()
        .into_iter()
        .map(|u| {
            let status = if find_binary(&u.bin).is_some() {
                "ok"
            } else {
                "missing"
            };
            format!("{} [{status}]", u.name)
        })
        .collect();

    if as_ai {
        print!(
            "{}",
            render_ai_env_audit(
                scan.files_scanned,
                &stacks,
                &scaffolding,
                &missing_fast,
                &context_tools,
                &cache_notes,
                &plugin_ids,
                &active_matched,
                &covered_by_plugins,
                &mount_from_catalog,
                &uncovered_gaps,
                top,
            )
        );
        return ExitCode::SUCCESS;
    }

    if as_json {
        print_json_report(
            &root,
            &scan,
            &stacks,
            &scaffolding,
            &tools,
            &missing_fast,
            &install_hints,
            &context_tools,
            &user_tools,
            &cache_notes,
            &services,
            &plugin_ids,
            &covered_by_plugins,
            &duplicate_names,
            &active_matched,
            &mount_from_catalog,
            &uncovered_gaps,
        );
        return ExitCode::SUCCESS;
    }

    println!("[zing env-audit] {}", root.display());
    println!(
        "1. Code Census ({} files): {}",
        scan.files_scanned,
        format_top_exts(&scan.ext_counts)
    );
    if !scan.manifests.is_empty() {
        let m: Vec<&str> = scan.manifests.iter().map(|s| s.as_str()).collect();
        println!("   Manifests: {}", m.join(", "));
    }
    println!(
        "2. Detected Stacks: {}",
        if stacks.is_empty() {
            "(none)".to_string()
        } else {
            stacks.iter().cloned().collect::<Vec<_>>().join(", ")
        }
    );
    if !scaffolding.is_empty() {
        println!(
            "   Runner Scaffolding (optional, skipped by default): {}",
            scaffolding.iter().cloned().collect::<Vec<_>>().join(", ")
        );
    }

    let fast_nav: Vec<&str> = [
        "rg", "fd", "ast-grep", "rtk", "jaq", "jq", "dust", "procs", "tokei", "papz", "squiz",
        "zing",
    ]
    .into_iter()
    .filter(|t| tools.contains(*t))
    .collect();
    let linters: Vec<&str> = [
        "php",
        "bun",
        "biome",
        "eslint",
        "cargo",
        "clippy-driver",
        "ruff",
        "uv",
        "flutter",
        "dart",
        "clang-tidy",
        "cmake",
        "ninja",
        "sccache",
        "ccache",
        "shellcheck",
        "shfmt",
        "gitleaks",
        "osv-scanner",
        "cargo-audit",
        "cargo-deny",
        "semgrep",
        "lynis",
    ]
    .into_iter()
    .filter(|t| tools.contains(*t))
    .collect();
    println!("3. Fast Tools Installed: {}", fast_nav.join(", "));
    if !missing_fast.is_empty() {
        println!("   Missing Optional Fast CLIs: {}", missing_fast.join(", "));
        for hint in &install_hints {
            println!("   Install hint: {hint}");
        }
    }
    if !context_tools.is_empty() {
        println!("   Context-Gated Tool Suggestions:");
        for note in &context_tools {
            println!("   - {note}");
        }
    }
    if !user_tools.is_empty() {
        println!("   User Tools (tools.toml): {}", user_tools.join(", "));
    }
    println!("   Build/Linters Installed: {}", linters.join(", "));

    if !cache_notes.is_empty() {
        println!("4. Build & Cache Optimization:");
        for note in &cache_notes {
            println!("   - {note}");
        }
    }
    if !repo_gates.is_empty() {
        println!("   Extracted Repo Gates: {}", repo_gates.join(", "));
    }

    if !services.is_empty() {
        println!("5. Active Host Services: {}", services.join(", "));
    }

    println!("6. Plugin & Skill Alignment:");
    if !plugin_ids.is_empty() {
        println!(
            "   Installed Plugins ({}): {}",
            plugin_ids.len(),
            plugin_ids.join(", ")
        );
    }
    if !active_matched.is_empty() {
        println!("   Active Skills: {}", active_matched.join(", "));
    }
    if !covered_by_plugins.is_empty() {
        println!(
            "   Covered by Installed Plugins (skipped to avoid conflicts): {}",
            covered_by_plugins.join(", ")
        );
    }
    if !duplicate_names.is_empty() {
        println!(
            "   [WARN] Skill Name Collisions Across Layers: {}",
            duplicate_names.join(", ")
        );
    }
    if plugin_inv.session_start_hooks.len() > 1 {
        println!(
            "   [WARN] Multiple SessionStart hooks detected ({} active)",
            plugin_inv.session_start_hooks.len()
        );
    }
    if !mount_from_catalog.is_empty() {
        println!("   Mount from Catalog: {}", mount_from_catalog.join(", "));
    }
    if !uncovered_gaps.is_empty() {
        println!("   Gaps to Synthesize:");
        for g in &uncovered_gaps {
            println!("     * {g}");
        }
    }
    if mount_from_catalog.is_empty() && uncovered_gaps.is_empty() {
        println!("   Status: All detected stacks covered.");
    }

    ExitCode::SUCCESS
}

fn walk_repo(root: &Path, dir: &Path, depth: usize, scan: &mut RepoScan) {
    if depth > 8 || scan.files_scanned >= MAX_WALK_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if scan.files_scanned >= MAX_WALK_FILES {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) || (depth > 0 && name.starts_with('.')) {
                continue;
            }
            if name == "systemd" {
                scan.has_systemd_units = true;
            }
            walk_repo(root, &path, depth + 1, scan);
        } else if ft.is_file() {
            scan.files_scanned += 1;
            inspect_file(root, &name, &path, scan);
        }
    }
}

fn inspect_file(root: &Path, name: &str, path: &Path, scan: &mut RepoScan) {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    match name {
        "Cargo.toml" => {
            scan.manifests.insert("Cargo.toml".to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("cdylib") || txt.contains("jni") {
                    scan.has_rust_jni_cdylib = true;
                }
                if txt.contains("lto = \"thin\"") || txt.contains("lto=\"thin\"") {
                    scan.has_rust_thin_lto = true;
                }
            }
        }
        "package.json" => {
            scan.manifests.insert("package.json".to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if [
                    "\"react\"",
                    "\"next\"",
                    "\"vue\"",
                    "\"nuxt\"",
                    "\"svelte\"",
                    "\"@angular/core\"",
                    "\"astro\"",
                ]
                .iter()
                .any(|fw| txt.contains(fw))
                {
                    scan.has_spa_framework = true;
                }
            }
        }
        "bun.lock" | "bun.lockb" => {
            scan.manifests.insert("bun.lock".to_string());
        }
        "biome.json" | "biome.jsonc" => {
            scan.manifests.insert("biome.json".to_string());
        }
        "tsconfig.json" => {
            scan.manifests.insert("tsconfig.json".to_string());
        }
        "composer.json" => {
            scan.manifests.insert("composer.json".to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("\"laravel/framework\"") {
                    scan.php_framework = Some("php-laravel");
                } else if txt.contains("\"symfony/framework-bundle\"") {
                    scan.php_framework = Some("php-symfony");
                }
            }
        }
        "pubspec.yaml" => {
            scan.manifests.insert("pubspec.yaml".to_string());
        }
        "build.gradle.kts" | "build.gradle" => {
            scan.manifests.insert(name.to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("com.android.") || txt.contains("android {") {
                    scan.has_android_gradle = true;
                }
            }
        }
        "gradle.properties" => {
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("org.gradle.caching=true") {
                    scan.has_gradle_build_cache = true;
                }
            }
        }
        "AndroidManifest.xml" => {
            scan.manifests.insert("AndroidManifest.xml".to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("android.software.leanback") || txt.contains("LEANBACK_LAUNCHER") {
                    scan.has_android_tv = true;
                }
                if txt.contains("com.google.android.gms.car.application")
                    || txt.contains("androidx.car.app.CarAppService")
                    || txt.contains("MediaLibraryService")
                {
                    scan.has_android_auto = true;
                }
            }
        }
        "CMakeLists.txt" => {
            scan.manifests.insert("CMakeLists.txt".to_string());
            if is_flutter_cpp_runner_path(&rel) {
                scan.runner_cmake = true;
            } else {
                scan.non_runner_cmake = true;
            }
        }
        "Makefile" => {
            scan.manifests.insert("Makefile".to_string());
            if let Ok(txt) = fs::read_to_string(path) {
                if txt.contains("shellcheck") || txt.contains("shfmt") || txt.contains("systemctl")
                {
                    scan.has_systemd_units = true;
                }
            }
        }
        "pyproject.toml" | "requirements.txt" | "uv.lock" => {
            scan.manifests.insert(name.to_string());
        }
        ".htaccess" => {
            scan.manifests.insert(".htaccess".to_string());
        }
        "Dockerfile" | "compose.yml" | "docker-compose.yml" => {
            scan.manifests.insert(name.to_string());
        }
        "go.mod" => {
            scan.manifests.insert("go.mod".to_string());
        }
        "Package.swift" => {
            scan.manifests.insert("Package.swift".to_string());
            if !matches_rel_prefix(&rel, FLUTTER_SWIFT_RUNNER_PREFIXES) {
                scan.non_runner_pkg_swift = true;
            }
        }
        _ => {}
    }

    let p_str = path.to_string_lossy();
    if p_str.contains("/Migrations/") || p_str.contains("/migrations/") {
        scan.has_sql_migrations = true;
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let low = ext.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "php"
                | "phtml"
                | "rs"
                | "kt"
                | "kts"
                | "java"
                | "dart"
                | "py"
                | "c"
                | "cc"
                | "cpp"
                | "h"
                | "hpp"
                | "js"
                | "mjs"
                | "ts"
                | "tsx"
                | "jsx"
                | "css"
                | "sql"
                | "sh"
                | "service"
                | "timer"
                | "go"
                | "swift"
                | "lsl"
        ) {
            if low == "sql" {
                scan.has_sql_migrations = true;
            }
            if low == "service" || low == "timer" {
                scan.has_systemd_units = true;
            }
            match low.as_str() {
                "c" | "cc" | "cpp" | "hpp" => {
                    if is_flutter_cpp_runner_path(&rel) {
                        let txt = fs::read_to_string(path).unwrap_or_default();
                        if FLUTTER_CPP_CUSTOM_MARKERS.iter().any(|m| txt.contains(m)) {
                            scan.primary_cpp_files += 1;
                        } else {
                            scan.runner_cpp_files += 1;
                        }
                    } else {
                        scan.primary_cpp_files += 1;
                    }
                }
                "swift" => {
                    if matches_rel_prefix(&rel, FLUTTER_SWIFT_RUNNER_PREFIXES) {
                        let txt = fs::read_to_string(path).unwrap_or_default();
                        if FLUTTER_SWIFT_CUSTOM_MARKERS.iter().any(|m| txt.contains(m)) {
                            scan.primary_swift_files += 1;
                        } else {
                            scan.runner_swift_files += 1;
                        }
                    } else {
                        scan.primary_swift_files += 1;
                    }
                }
                "kt" | "java" => {
                    scan.android_code_files += 1;
                    if !is_flutter_android_path(&rel) {
                        scan.custom_android_code += 1;
                    } else {
                        let txt = fs::read_to_string(path).unwrap_or_default();
                        if has_custom_flutter_android_code(&txt) {
                            scan.custom_android_code += 1;
                        }
                    }
                }
                _ => {}
            }
            *scan.ext_counts.entry(low).or_insert(0) += 1;
        }
    }
}

#[cfg(test)]
fn classify_stacks(scan: &RepoScan) -> BTreeSet<String> {
    classify_stacks_with_scaffolding(scan).0
}

fn classify_stacks_with_scaffolding(scan: &RepoScan) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut s = BTreeSet::new();
    let mut scaff = BTreeSet::new();
    let count = |e: &str| scan.ext_counts.get(e).copied().unwrap_or(0);

    if scan.manifests.contains("Cargo.toml") || count("rs") > 0 {
        s.insert("rust".to_string());
    }
    if scan.manifests.contains("composer.json") || count("php") > 0 || count("phtml") > 0 {
        s.insert(scan.php_framework.unwrap_or("php").to_string());
    }
    let js_ts_count = count("js") + count("mjs") + count("ts") + count("tsx") + count("jsx");
    if scan.manifests.contains("package.json")
        || scan.manifests.contains("bun.lock")
        || scan.manifests.contains("biome.json")
        || scan.manifests.contains("tsconfig.json")
        || js_ts_count >= 2
    {
        if scan.has_spa_framework && !scan.manifests.contains("bun.lock") {
            s.insert("web-spa".to_string());
        } else {
            s.insert("web-bun".to_string());
        }
    }
    let is_flutter = scan.manifests.contains("pubspec.yaml") || count("dart") > 0;
    if is_flutter {
        s.insert("flutter-dart".to_string());
    }
    if scan.manifests.contains("AndroidManifest.xml") || scan.has_android_gradle {
        if !is_flutter
            || scan.has_android_tv
            || scan.has_android_auto
            || scan.custom_android_code > 0
            || scan.android_code_files > 1
        {
            s.insert("android".to_string());
        } else {
            scaff.insert("android".to_string());
        }
    } else {
        if count("java") > 0 {
            s.insert("java".to_string());
        }
        if count("kt") > 0 {
            s.insert("kotlin-jvm".to_string());
        }
    }
    if scan.has_android_tv {
        s.insert("android-tv".to_string());
    }
    if scan.has_android_auto {
        s.insert("android-auto".to_string());
    }
    if scan.manifests.contains("pyproject.toml")
        || scan.manifests.contains("requirements.txt")
        || scan.manifests.contains("uv.lock")
        || count("py") > 0
    {
        s.insert("python".to_string());
    }
    if !is_flutter {
        if scan.manifests.contains("CMakeLists.txt")
            || count("cpp") + count("cc") + count("c") + count("hpp") > 0
        {
            s.insert("cpp".to_string());
        }
    } else if scan.non_runner_cmake || scan.primary_cpp_files > 0 {
        s.insert("cpp".to_string());
    } else if scan.runner_cmake || scan.runner_cpp_files > 0 {
        scaff.insert("cpp".to_string());
    }
    if scan.has_sql_migrations {
        s.insert("sql-database".to_string());
    }
    if count("sh") > 0 || scan.has_systemd_units {
        s.insert("shell-systemd".to_string());
    }
    if scan.manifests.contains(".htaccess") {
        s.insert("apache-isolation".to_string());
    }
    if scan.manifests.contains("go.mod") || count("go") > 0 {
        s.insert("go".to_string());
    }
    if !is_flutter {
        if scan.manifests.contains("Package.swift") || count("swift") > 0 {
            s.insert("swift".to_string());
        }
    } else if scan.non_runner_pkg_swift || scan.primary_swift_files > 0 {
        s.insert("swift".to_string());
    } else if scan.runner_swift_files > 0 {
        scaff.insert("swift".to_string());
    }
    (s, scaff)
}

fn evaluate_build_caches(
    stacks: &BTreeSet<String>,
    scan: &RepoScan,
    tools: &BTreeSet<String>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if stacks.contains("rust") {
        if tools.contains("sccache") {
            notes.push(
                "Rust: sccache available -> set RUSTC_WRAPPER=sccache; preserve target/"
                    .to_string(),
            );
        } else {
            notes.push("Rust: sccache not installed locally -> preserve workspace target/ (avoid cargo clean); install sccache or use thin LTO for faster rebuilds".to_string());
        }
        if !scan.has_rust_thin_lto {
            notes.push(
                "Rust: consider [profile.release] lto = \"thin\" for fast incremental LTO links"
                    .to_string(),
            );
        }
    }
    if stacks.contains("cpp") {
        let has_ninja = tools.contains("ninja");
        let has_cache = tools.contains("sccache") || tools.contains("ccache");
        notes.push(format!(
            "C/C++: Ninja={} CompilerCache={} -> use `-G Ninja -DCMAKE_EXPORT_COMPILE_COMMANDS=ON` + ccache/sccache launcher",
            if has_ninja { "yes" } else { "missing" },
            if has_cache { "yes" } else { "missing" }
        ));
    }
    if stacks.contains("android") && !scan.has_gradle_build_cache {
        notes.push(
            "Android/Gradle: enable `org.gradle.caching=true` and `org.gradle.parallel=true` in gradle.properties; avoid routine `./gradlew clean`"
                .to_string(),
        );
    }
    if stacks.contains("python") {
        if tools.contains("uv") && tools.contains("ruff") {
            notes.push("Python: uv + ruff detected -> use `uv` wheel cache & `ruff check`/`ruff format` (.ruff_cache)".to_string());
        } else {
            notes.push(
                "Python: install `uv` + `ruff` for sub-second cached dependency & lint runs"
                    .to_string(),
            );
        }
    }
    if stacks.contains("web-bun") && tools.contains("bun") {
        notes.push(format!(
            "Web/JS: bun{} detected -> use `bun install` CoW cache & incremental builds",
            if tools.contains("biome") {
                " + biome"
            } else {
                ""
            }
        ));
    }
    notes
}

fn recommend_skills(stacks: &BTreeSet<String>) -> Vec<(&'static str, &'static [&'static str])> {
    let mut out = Vec::new();
    for s in stacks {
        match s.as_str() {
            "sql-database" => out.push((
                "sql-database",
                &["database-standards", "sql-database-standards"][..],
            )),
            "php" => out.push(("php", &["php-standards"][..])),
            "php-laravel" => out.push(("php-laravel", &["php-laravel-standards"][..])),
            "php-symfony" => out.push(("php-symfony", &["php-symfony-standards"][..])),
            "web-bun" => out.push(("web-bun", &["web-bun-standards"][..])),
            "web-spa" => out.push((
                "web-spa",
                &["typescript-react-standards", "web-spa-standards"][..],
            )),
            "rust" => out.push(("rust", &["rust-standards"][..])),
            "flutter-dart" => out.push(("flutter-dart", &["flutter-dart-standards"][..])),
            "android" => out.push((
                "android",
                &["android-kotlin-standards", "android-app-standards"][..],
            )),
            "android-tv" => out.push(("android-tv", &["android-tv-standards"][..])),
            "android-auto" => out.push(("android-auto", &["android-auto-standards"][..])),
            "python" => out.push(("python", &["python-standards"][..])),
            "cpp" => out.push(("cpp", &["cpp-standards"][..])),
            "shell-systemd" => out.push(("shell-systemd", &["shell-systemd-standards"][..])),
            "apache-isolation" => out.push(("apache-isolation", &["linux-web-hardening"][..])),
            "go" => out.push(("go", &["go-standards"][..])),
            "swift" => out.push(("swift", &["swift-apple-standards", "swift-standards"][..])),
            "java" => out.push(("java", &["java-standards"][..])),
            "kotlin-jvm" => out.push(("kotlin-jvm", &["kotlin-jvm-standards"][..])),
            _ => {}
        }
    }
    out
}

fn probe_tools() -> BTreeSet<String> {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = env::var("PATH") {
        for p in env::split_paths(&path_var) {
            search_dirs.push(p);
        }
    }
    if let Ok(home) = env::var("HOME") {
        let h = PathBuf::from(home);
        search_dirs.push(h.join(".local/bin"));
        search_dirs.push(h.join(".bun/bin"));
        search_dirs.push(h.join(".cargo/bin"));
    }
    for extra in ["/usr/local/bin", "/usr/sbin", "/snap/bin"] {
        search_dirs.push(PathBuf::from(extra));
    }

    let candidates = [
        "rg",
        "fd",
        "fdfind",
        "ast-grep",
        "rtk",
        "jaq",
        "jq",
        "dust",
        "procs",
        "tokei",
        "papz",
        "squiz",
        "zing",
        "apt-get",
        "dnf",
        "pacman",
        "zypper",
        "apk",
        "brew",
        "winget",
        "scoop",
        "php",
        "bun",
        "biome",
        "eslint",
        "cargo",
        "clippy-driver",
        "ruff",
        "uv",
        "flutter",
        "dart",
        "clang-tidy",
        "cmake",
        "ninja",
        "sccache",
        "ccache",
        "shellcheck",
        "shfmt",
        "gitleaks",
        "osv-scanner",
        "cargo-audit",
        "cargo-deny",
        "semgrep",
        "lynis",
    ];

    let mut found = BTreeSet::new();
    for cmd in candidates {
        let exe_name = format!("{cmd}.exe");
        if search_dirs
            .iter()
            .any(|d| d.join(cmd).is_file() || d.join(&exe_name).is_file())
        {
            let normalized = if cmd == "fdfind" { "fd" } else { cmd };
            found.insert(normalized.to_string());
        }
    }
    found
}

/// Computes missing optional companion Rust CLIs and OS-specific copy-paste install hints.
/// Never auto-installs anything; purely advisory based on detected host package managers.
fn recommend_companion_tools(tools: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let mut missing = Vec::new();
    for tool in [
        "rg", "fd", "ast-grep", "jaq", "rtk", "dust", "procs", "tokei",
    ] {
        if tool == "jaq" && (tools.contains("jaq") || tools.contains("jq")) {
            continue;
        }
        if !tools.contains(tool) {
            missing.push(tool.to_string());
        }
    }
    if missing.is_empty() {
        return (missing, Vec::new());
    }

    let has = |m: &str| tools.contains(m);
    let mut hints = Vec::new();
    let mut native_pkgs: Vec<&str> = Vec::new();
    let mut cargo_pkgs: Vec<&str> = Vec::new();
    let mut need_rtk = false;
    let mut need_fd_note = false;

    let mgr = if has("brew") {
        "brew"
    } else if has("apt-get") {
        "apt-get"
    } else if has("dnf") {
        "dnf"
    } else if has("pacman") {
        "pacman"
    } else if has("zypper") {
        "zypper"
    } else if has("apk") {
        "apk"
    } else if has("winget") {
        "winget"
    } else if has("scoop") {
        "scoop"
    } else if has("cargo") {
        "cargo"
    } else {
        "generic"
    };

    for t in &missing {
        if t == "rtk" {
            need_rtk = true;
            continue;
        }
        match (mgr, t.as_str()) {
            ("brew", "rg") => native_pkgs.push("ripgrep"),
            ("brew", "fd") => native_pkgs.push("fd"),
            ("brew", "ast-grep") => native_pkgs.push("ast-grep"),
            ("brew", "jaq") => native_pkgs.push("jaq"),
            ("brew", "dust") => native_pkgs.push("dust"),
            ("brew", "procs") => native_pkgs.push("procs"),
            ("brew", "tokei") => native_pkgs.push("tokei"),

            ("apt-get", "rg") => native_pkgs.push("ripgrep"),
            ("apt-get", "fd") => {
                native_pkgs.push("fd-find");
                need_fd_note = true;
            }
            ("apt-get", "jaq") => native_pkgs.push("jq"),
            ("apt-get", "ast-grep") => cargo_pkgs.push("ast-grep"),
            ("apt-get", "dust") => cargo_pkgs.push("du-dust"),
            ("apt-get", "procs") => cargo_pkgs.push("procs"),
            ("apt-get", "tokei") => cargo_pkgs.push("tokei"),

            ("dnf", "rg") => native_pkgs.push("ripgrep"),
            ("dnf", "fd") => native_pkgs.push("fd-find"),
            ("dnf", "jaq") => native_pkgs.push("jq"),
            ("dnf", "ast-grep") => cargo_pkgs.push("ast-grep"),
            ("dnf", "dust") => cargo_pkgs.push("du-dust"),
            ("dnf", "procs") => cargo_pkgs.push("procs"),
            ("dnf", "tokei") => cargo_pkgs.push("tokei"),

            ("pacman", "rg") => native_pkgs.push("ripgrep"),
            ("pacman", "fd") => native_pkgs.push("fd"),
            ("pacman", "ast-grep") => native_pkgs.push("ast-grep"),
            ("pacman", "jaq") => native_pkgs.push("jaq"),
            ("pacman", "dust") => native_pkgs.push("dust"),
            ("pacman", "procs") => native_pkgs.push("procs"),
            ("pacman", "tokei") => native_pkgs.push("tokei"),

            ("zypper" | "apk", "rg") => native_pkgs.push("ripgrep"),
            ("zypper" | "apk", "fd") => native_pkgs.push("fd"),
            ("zypper" | "apk", "jaq") => native_pkgs.push("jq"),
            ("zypper" | "apk", "ast-grep") => cargo_pkgs.push("ast-grep"),
            ("zypper" | "apk", "dust") => cargo_pkgs.push("du-dust"),
            ("zypper" | "apk", "procs") => cargo_pkgs.push("procs"),
            ("zypper" | "apk", "tokei") => cargo_pkgs.push("tokei"),

            ("winget", "rg") => native_pkgs.push("BurntSushi.ripgrep.MSVC"),
            ("winget", "fd") => native_pkgs.push("sharkdp.fd"),
            ("winget", "jaq") => native_pkgs.push("jqlang.jq"),
            ("winget", "dust") => native_pkgs.push("bootandy.dust"),
            ("winget", "procs") => native_pkgs.push("dalance.procs"),
            ("winget", "tokei") => native_pkgs.push("XAMPPRocky.Tokei"),
            ("winget", "ast-grep") => cargo_pkgs.push("ast-grep"),

            ("scoop", "rg") => native_pkgs.push("ripgrep"),
            ("scoop", "fd") => native_pkgs.push("fd"),
            ("scoop", "ast-grep") => native_pkgs.push("ast-grep"),
            ("scoop", "jaq") => native_pkgs.push("jaq"),
            ("scoop", "dust") => native_pkgs.push("dust"),
            ("scoop", "procs") => native_pkgs.push("procs"),
            ("scoop", "tokei") => native_pkgs.push("tokei"),

            (_, "rg") => cargo_pkgs.push("ripgrep"),
            (_, "fd") => cargo_pkgs.push("fd-find"),
            (_, "ast-grep") => cargo_pkgs.push("ast-grep"),
            (_, "jaq") => cargo_pkgs.push("jaq"),
            (_, "dust") => cargo_pkgs.push("du-dust"),
            (_, "procs") => cargo_pkgs.push("procs"),
            (_, "tokei") => cargo_pkgs.push("tokei"),
            _ => {}
        }
    }

    if !native_pkgs.is_empty() {
        let cmd = match mgr {
            "brew" => format!("brew install {}", native_pkgs.join(" ")),
            "apt-get" => {
                let base = format!("sudo apt-get install -y {}", native_pkgs.join(" "));
                if need_fd_note {
                    format!("{base} && ln -sf \"$(which fdfind)\" ~/.local/bin/fd")
                } else {
                    base
                }
            }
            "dnf" => format!("sudo dnf install -y {}", native_pkgs.join(" ")),
            "pacman" => format!("sudo pacman -S --needed {}", native_pkgs.join(" ")),
            "zypper" => format!("sudo zypper install -y {}", native_pkgs.join(" ")),
            "apk" => format!("sudo apk add {}", native_pkgs.join(" ")),
            "winget" => format!("winget install {}", native_pkgs.join(" ")),
            "scoop" => format!("scoop install {}", native_pkgs.join(" ")),
            _ => String::new(),
        };
        if !cmd.is_empty() {
            hints.push(cmd);
        }
    }

    if !cargo_pkgs.is_empty() {
        hints.push(format!("cargo install {}", cargo_pkgs.join(" ")));
    }

    if need_rtk {
        // Note: crates.io `rtk` is an unrelated crate; install rtk-ai/rtk via tap, winget, or git.
        let rtk_cmd = match mgr {
            "brew" => "brew install rtk-ai/tap/rtk",
            "winget" => "winget install rtk-ai.rtk",
            _ => "cargo install --git https://github.com/rtk-ai/rtk",
        };
        hints.push(rtk_cmd.to_string());
    }

    (missing, hints)
}

fn recommend_context_tools(
    stacks: &BTreeSet<String>,
    scan: &RepoScan,
    tools: &BTreeSet<String>,
) -> Vec<String> {
    let mut notes = Vec::new();
    let has_web = stacks.contains("web-bun")
        || stacks.contains("web-spa")
        || stacks.contains("php")
        || stacks.contains("php-laravel")
        || stacks.contains("typescript")
        || stacks.contains("javascript")
        || scan.manifests.contains("package.json")
        || scan.manifests.contains("composer.json")
        || ["html", "php", "phtml", "js", "ts", "tsx", "jsx"]
            .iter()
            .any(|ext| scan.ext_counts.contains_key(*ext));
    if has_web && !tools.contains("papz") {
        notes.push(
            "papz (web/browser QA over Playwright/Puppeteer): https://github.com/gtfostudios/papz"
                .to_string(),
        );
    }

    let has_pdf_or_py = scan.ext_counts.contains_key("pdf") || stacks.contains("python");
    if has_pdf_or_py && !tools.contains("squiz") {
        notes.push(
            "squiz (local PDF/OCR extraction for agent workflows): https://github.com/gtfostudios/squiz"
                .to_string(),
        );
    }
    notes
}

fn probe_relevant_services() -> Vec<String> {
    let Ok(out) = Command::new("systemctl")
        .args([
            "list-units",
            "--type=service",
            "--state=running",
            "--no-pager",
            "--no-legend",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut keep = Vec::new();
    for line in text.lines() {
        let Some(unit) = line.split_whitespace().next() else {
            continue;
        };
        let short = unit.strip_suffix(".service").unwrap_or(unit);
        if matches!(
            short,
            "apache2"
                | "nginx"
                | "mariadb"
                | "mysql"
                | "postgresql"
                | "redis-server"
                | "unbound"
                | "cloudflared"
                | "rgate"
                | "fail2ban"
                | "sftpgo"
                | "smbd"
                | "icecast2"
                | "docker"
                | "llama-server"
                | "whisper-server"
                | "piper-server"
        ) || short.starts_with("php")
            || short.starts_with("wg-quick@")
        {
            keep.push(short.to_string());
        }
    }
    keep.sort();
    keep
}

fn extract_repo_gates(root: &Path) -> Vec<String> {
    let mut gates = Vec::new();
    let gate_names = [
        "verify",
        "check",
        "check:a11y",
        "check:visual",
        "check:ui",
        "lint",
        "test",
        "typecheck",
        "build",
        "ci",
        "stan",
        "phpstan",
        "audit",
    ];
    for (mk_name, runner) in [("Makefile", "make"), ("justfile", "just")] {
        let mk = root.join(mk_name);
        if let Ok(txt) = fs::read_to_string(&mk) {
            for line in txt.lines() {
                if let Some((lhs, rhs)) = line.split_once(':') {
                    if rhs.starts_with('=') {
                        continue;
                    }
                    let target = lhs.trim();
                    if gate_names.contains(&target) {
                        let cmd = format!("{runner} {target}");
                        if !gates.contains(&cmd) {
                            gates.push(cmd);
                        }
                    }
                }
            }
        }
    }
    let has_bun = root.join("bun.lock").is_file() || root.join("bun.lockb").is_file();
    for (manifest, runner) in [
        ("package.json", if has_bun { "bun run" } else { "npm run" }),
        ("composer.json", "composer"),
    ] {
        let p = root.join(manifest);
        if let Ok(txt) = fs::read_to_string(&p) {
            if let Some((_, after_scripts)) = txt.split_once("\"scripts\"") {
                let slice = &after_scripts[..after_scripts.len().min(4096)];
                for g in gate_names {
                    let needle = format!("\"{g}\"");
                    if slice.contains(&needle) {
                        let cmd = format!("{runner} {g}");
                        if !gates.contains(&cmd) {
                            gates.push(cmd);
                        }
                    }
                }
            }
        }
    }
    gates.truncate(8);
    gates
}

fn list_skill_names_in(dir: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return set;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() && p.join("SKILL.md").is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                set.insert(name.to_string());
            }
        }
    }
    set
}

fn format_top_exts(counts: &BTreeMap<String, usize>) -> String {
    if counts.is_empty() {
        return "(no source files)".to_string();
    }
    let mut vec: Vec<(&String, &usize)> = counts.iter().collect();
    vec.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    vec.into_iter()
        .take(10)
        .map(|(k, v)| format!(".{k}:{v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[allow(clippy::too_many_arguments)]
fn print_json_report(
    root: &Path,
    scan: &RepoScan,
    stacks: &BTreeSet<String>,
    scaffolding: &BTreeSet<String>,
    tools: &BTreeSet<String>,
    missing_fast: &[String],
    install_hints: &[String],
    context_tools: &[String],
    user_tools: &[String],
    cache_notes: &[String],
    services: &[String],
    plugins: &[String],
    covered_by_plugins: &[String],
    duplicate_skills: &[String],
    active: &[String],
    mount: &[String],
    gaps: &[String],
) {
    let fmt_arr = |items: &[String]| -> String {
        let esc: Vec<String> = items
            .iter()
            .map(|s| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect();
        format!("[{}]", esc.join(","))
    };
    let stacks_v: Vec<String> = stacks.iter().cloned().collect();
    let scaff_v: Vec<String> = scaffolding.iter().cloned().collect();
    let tools_v: Vec<String> = tools.iter().cloned().collect();
    println!(
        "{{\"workspace\":\"{}\",\"filesScanned\":{},\"stacks\":{},\"scaffoldingStacks\":{},\"tools\":{},\"missingFastTools\":{},\"installHints\":{},\"contextTools\":{},\"userTools\":{},\"cacheNotes\":{},\"services\":{},\"plugins\":{},\"coveredByPlugins\":{},\"duplicateSkills\":{},\"activeSkills\":{},\"mountRecommended\":{},\"gaps\":{}}}",
        root.display(),
        scan.files_scanned,
        fmt_arr(&stacks_v),
        fmt_arr(&scaff_v),
        fmt_arr(&tools_v),
        fmt_arr(missing_fast),
        fmt_arr(install_hints),
        fmt_arr(context_tools),
        fmt_arr(user_tools),
        fmt_arr(cache_notes),
        fmt_arr(services),
        fmt_arr(plugins),
        fmt_arr(covered_by_plugins),
        fmt_arr(duplicate_skills),
        fmt_arr(active),
        fmt_arr(mount),
        fmt_arr(gaps)
    );
}

#[allow(clippy::too_many_arguments)]
fn render_ai_env_audit(
    files_scanned: usize,
    stacks: &BTreeSet<String>,
    scaffolding: &BTreeSet<String>,
    missing_fast: &[String],
    context_tools: &[String],
    cache_notes: &[String],
    plugin_ids: &[String],
    active_matched: &[String],
    covered_by_plugins: &[String],
    mount_from_catalog: &[String],
    uncovered_gaps: &[String],
    top: Option<usize>,
) -> String {
    let mut out = String::new();
    ai::write_header(
        &mut out,
        "env-audit",
        &[
            ("files", files_scanned.to_string()),
            ("stacks", stacks.len().to_string()),
            ("plugins", plugin_ids.len().to_string()),
            ("gaps", uncovered_gaps.len().to_string()),
            ("missing_cli", missing_fast.len().to_string()),
            ("cache_notes", cache_notes.len().to_string()),
        ],
    );

    let mut stack_rows: Vec<(&str, &str)> = Vec::new();
    for s in stacks {
        stack_rows.push((s.as_str(), "primary"));
    }
    for s in scaffolding {
        stack_rows.push((s.as_str(), "scaffolding"));
    }
    if !stack_rows.is_empty() {
        let total = stack_rows.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "stacks", shown, total, None, &["stack", "kind"]);
        for &(s, kind) in stack_rows.iter().take(shown) {
            ai::write_row(&mut out, &[(s, 32), (kind, 0)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    let mut skill_rows: Vec<(&str, &str)> = Vec::new();
    for s in active_matched {
        skill_rows.push(("active", s.as_str()));
    }
    for s in covered_by_plugins {
        skill_rows.push(("plugin", s.as_str()));
    }
    for s in mount_from_catalog {
        skill_rows.push(("catalog", s.as_str()));
    }
    for s in uncovered_gaps {
        skill_rows.push(("gap", s.as_str()));
    }
    if !skill_rows.is_empty() {
        let total = skill_rows.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(
            &mut out,
            "skills",
            shown,
            total,
            None,
            &["status", "detail"],
        );
        for &(st, det) in skill_rows.iter().take(shown) {
            ai::write_row(&mut out, &[(st, 0), (det, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }

    let mut tool_rows: Vec<(&str, &str)> = Vec::new();
    for t in missing_fast {
        tool_rows.push(("missing_cli", t.as_str()));
    }
    for t in context_tools {
        tool_rows.push(("context_tool", t.as_str()));
    }
    for c in cache_notes {
        tool_rows.push(("cache", c.as_str()));
    }
    if !tool_rows.is_empty() {
        let total = tool_rows.len();
        let shown = ai::effective_limit(top, ai::DEFAULT_TOP, total);
        ai::write_section(&mut out, "notes", shown, total, None, &["kind", "detail"]);
        for &(kind, det) in tool_rows.iter().take(shown) {
            ai::write_row(&mut out, &[(kind, 0), (det, ai::TEXT_CAP)]);
        }
        ai::write_omitted(
            &mut out,
            total.saturating_sub(shown),
            &format!("--top {total}"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_rust_and_python_stacks() {
        let mut scan = RepoScan::default();
        scan.manifests.insert("Cargo.toml".to_string());
        scan.ext_counts.insert("py".to_string(), 4);
        scan.has_android_tv = true;
        let stacks = classify_stacks(&scan);
        assert!(stacks.contains("rust"));
        assert!(stacks.contains("python"));
        assert!(stacks.contains("android-tv"));
    }

    #[test]
    fn plain_java_and_single_css_do_not_misclassify_as_android_or_web_bun() {
        let mut scan = RepoScan::default();
        scan.ext_counts.insert("java".to_string(), 12);
        scan.ext_counts.insert("css".to_string(), 1);
        let stacks = classify_stacks(&scan);
        assert!(stacks.contains("java"));
        assert!(!stacks.contains("android"));
        assert!(!stacks.contains("web-bun"));
    }

    #[test]
    fn react_spa_and_laravel_defer_to_framework_specific_stacks() {
        let mut scan = RepoScan::default();
        scan.manifests.insert("package.json".to_string());
        scan.has_spa_framework = true;
        scan.manifests.insert("composer.json".to_string());
        scan.php_framework = Some("php-laravel");
        let stacks = classify_stacks(&scan);
        assert!(stacks.contains("web-spa"));
        assert!(!stacks.contains("web-bun"));
        assert!(stacks.contains("php-laravel"));
        assert!(!stacks.contains("php"));
    }

    #[test]
    fn flutter_runner_boilerplate_is_separated_as_scaffolding() {
        let mut scan = RepoScan::default();
        scan.manifests.insert("pubspec.yaml".to_string());
        scan.manifests.insert("CMakeLists.txt".to_string());
        scan.manifests.insert("AndroidManifest.xml".to_string());
        scan.ext_counts.insert("dart".to_string(), 50);
        scan.ext_counts.insert("cpp".to_string(), 4);
        scan.ext_counts.insert("swift".to_string(), 3);
        scan.ext_counts.insert("kt".to_string(), 1);
        scan.runner_cmake = true;
        scan.runner_cpp_files = 4;
        scan.runner_swift_files = 3;
        scan.android_code_files = 1;
        scan.custom_android_code = 0;

        let (stacks, scaff) = classify_stacks_with_scaffolding(&scan);
        assert!(stacks.contains("flutter-dart"));
        assert!(!stacks.contains("cpp"));
        assert!(!stacks.contains("swift"));
        assert!(!stacks.contains("android"));
        assert!(scaff.contains("cpp"));
        assert!(scaff.contains("swift"));
        assert!(scaff.contains("android"));
    }

    #[test]
    fn companion_tool_hints_adapt_to_host_package_manager() {
        let mut apt_tools = BTreeSet::new();
        apt_tools.insert("apt-get".to_string());
        apt_tools.insert("rg".to_string());
        let (missing, hints) = recommend_companion_tools(&apt_tools);
        assert!(!missing.contains(&"rg".to_string()));
        assert!(missing.contains(&"fd".to_string()));
        assert!(hints
            .iter()
            .any(|h| h.contains("apt-get install -y fd-find jq") && h.contains("fdfind")));
        assert!(hints
            .iter()
            .any(|h| h.contains("cargo install --git https://github.com/rtk-ai/rtk")));

        let mut win_tools = BTreeSet::new();
        win_tools.insert("winget".to_string());
        let (_m2, win_hints) = recommend_companion_tools(&win_tools);
        assert!(win_hints
            .iter()
            .any(|h| h.contains("winget install BurntSushi.ripgrep.MSVC")));
        assert!(win_hints.iter().any(|h| h == "winget install rtk-ai.rtk"));

        let mut brew_tools = BTreeSet::new();
        brew_tools.insert("brew".to_string());
        let (_m3, brew_hints) = recommend_companion_tools(&brew_tools);
        assert!(brew_hints
            .iter()
            .any(|h| h.contains("brew install ripgrep fd ast-grep jaq dust procs tokei")));
        assert!(brew_hints
            .iter()
            .any(|h| h == "brew install rtk-ai/tap/rtk"));
    }

    #[test]
    fn env_audit_ai_emits_header_and_capped_sections() {
        let mut stacks = BTreeSet::new();
        stacks.insert("rust".to_string());
        let scaff = BTreeSet::new();
        let out = render_ai_env_audit(
            12,
            &stacks,
            &scaff,
            &["fd".to_string(), "tokei".to_string()],
            &[],
            &[],
            &["zing".to_string()],
            &["rust-standards (rust)".to_string()],
            &[],
            &[],
            &[],
            Some(1),
        );
        assert!(out.starts_with(
            "@zing cmd=env-audit files=12 stacks=1 plugins=1 gaps=0 missing_cli=2 cache_notes=0\n"
        ));
        assert!(out.contains("#stacks[1/1]\tstack\tkind\n"));
        assert!(out.contains("#notes[1/2]\tkind\tdetail\n"));
        assert!(out.contains("> omitted=1 next=\"--top 2\"\n"));
    }
}
