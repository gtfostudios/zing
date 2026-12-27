//! Config-driven remote build offloader with automatic local fallback (`zing offload`).
//!
//! Zero hardcoded hosts, IPs, or usernames: reads `~/.config/zing/offload.toml`, repo `.zing.toml`,
//! or `ZING_OFFLOAD_*` env vars. Always excludes secrets and incremental build caches on `rsync`.

use crate::check;
use crate::config;
use crate::verify::shell_quote;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

/// Mandatory rsync safety/cache excludes (never overridden).
pub const MANDATORY_EXCLUDES: &[&str] = &[
    ".git/",
    "target/",
    "build/",
    ".gradle/",
    ".dart_tool/",
    "node_modules/",
    "private/",
    "config/config.php",
    ".env",
    ".env.*",
    "*.jks",
    "*.keystore",
    "keystore.properties",
    "*.p12",
    "*.pem",
];

pub fn run(args: &[String]) -> ExitCode {
    let mut force_local = false;
    let mut dry_run = false;
    let mut raw_mode = false;
    let mut cmd_override: Option<String> = None;
    let mut pulls: Vec<String> = Vec::new();
    let mut target_override: Option<String> = None;
    let mut dir = ".".to_string();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--local" => force_local = true,
            "--dry-run" => dry_run = true,
            "--raw" => raw_mode = true,
            "--cmd" => {
                i += 1;
                if let Some(c) = args.get(i) {
                    cmd_override = Some(c.clone());
                } else {
                    eprintln!("zing offload: --cmd requires a shell command");
                    return ExitCode::from(2);
                }
            }
            "--pull" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    pulls.push(p.clone());
                } else {
                    eprintln!("zing offload: --pull requires a relative path");
                    return ExitCode::from(2);
                }
            }
            "--target" => {
                i += 1;
                if let Some(t) = args.get(i) {
                    target_override = Some(t.clone());
                } else {
                    eprintln!("zing offload: --target requires a target name");
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing offload [--local] [--dry-run] [--raw] [--cmd <shell>] [--pull <rel>] [--target <name>] [dir]"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("zing offload: unknown option '{other}'");
                return ExitCode::from(2);
            }
            other => dir = other.to_string(),
        }
        i += 1;
    }

    let proj_path = fs::canonicalize(&dir).unwrap_or_else(|_| Path::new(&dir).to_path_buf());
    let cfg = config::load_project_config(&proj_path);
    let project_name = target_override.unwrap_or_else(|| {
        proj_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    });

    let build_cmd = cmd_override
        .or(cfg.offload.default_cmd.clone())
        .unwrap_or_else(|| {
            detect_default_cmd(
                &proj_path,
                cfg.offload.cargo_jobs,
                cfg.offload.gradle_workers,
            )
        });

    let mut pull_list = cfg.offload.pull_paths.clone();
    for p in pulls {
        if !pull_list.contains(&p) {
            pull_list.push(p);
        }
    }

    let mut excludes: Vec<String> = MANDATORY_EXCLUDES.iter().map(|s| s.to_string()).collect();
    for ex in &cfg.offload.extra_excludes {
        if !excludes.contains(ex) {
            excludes.push(ex.clone());
        }
    }

    let remote_configured = cfg.offload.host.is_some() && cfg.offload.remote_root.is_some();
    let use_remote = if force_local || !remote_configured {
        false
    } else if dry_run {
        true
    } else {
        ssh_reachable(cfg.offload.host.as_deref().unwrap_or(""))
    };

    if dry_run {
        let mode = if use_remote {
            "REMOTE"
        } else {
            "LOCAL (fallback)"
        };
        println!("[zing offload --dry-run] mode={mode} project={project_name}");
        if use_remote {
            let host = cfg.offload.host.as_deref().unwrap_or("");
            let root = cfg
                .offload
                .remote_root
                .as_deref()
                .unwrap_or("")
                .trim_end_matches('/');
            println!("  remote: {host}:{root}/{project_name}/");
            if let Some(ref envp) = cfg.offload.env_prefix {
                println!("  env: {envp}");
            }
        }
        println!("  cmd: {build_cmd}");
        println!("  excludes: {}", excludes.join(", "));
        if !pull_list.is_empty() {
            println!("  pull: {}", pull_list.join(", "));
        }
        return ExitCode::SUCCESS;
    }

    let t0 = Instant::now();
    if !use_remote {
        let reason = if force_local {
            "--local"
        } else if !remote_configured {
            "no offload host configured"
        } else {
            "remote host offline"
        };
        let out = Command::new("sh")
            .arg("-c")
            .arg(&build_cmd)
            .current_dir(&proj_path)
            .output();
        return report_output(
            &format!("LOCAL ({reason})"),
            &build_cmd,
            &[],
            out,
            t0.elapsed().as_millis(),
            raw_mode,
        );
    }

    let host = cfg.offload.host.as_deref().unwrap_or("");
    let root = cfg
        .offload
        .remote_root
        .as_deref()
        .unwrap_or("")
        .trim_end_matches('/');
    let rdir = format!("{root}/{project_name}");

    // 1. Ensure remote build directory exists
    let mkdir_ok = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            host,
            &format!("mkdir -p {}", shell_quote(&rdir)),
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !mkdir_ok {
        eprintln!("OFFLOAD FAIL: could not create remote directory {host}:{rdir}");
        return ExitCode::from(1);
    }

    // 2. Sync workspace safely with mandatory secret & cache excludes
    let mut rsync = Command::new("rsync");
    rsync.args(["-az", "--delete"]);
    for ex in &excludes {
        rsync.arg("--exclude").arg(ex);
    }
    let src_slash = format!("{}/", proj_path.display());
    let dest = format!("{host}:{rdir}/");
    rsync.arg(&src_slash).arg(&dest);

    let sync_out = rsync.output();
    match sync_out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            println!(
                "OFFLOAD FAIL [rsync]: {}",
                check::fold_diagnostic_output(&err, 12)
            );
            return ExitCode::from(1);
        }
        Err(e) => {
            println!("OFFLOAD FAIL [rsync spawn]: {e}");
            return ExitCode::from(1);
        }
    }

    // 3. Execute build remotely as a polite guest (`nice -n 10`)
    let env_part = cfg
        .offload
        .env_prefix
        .as_deref()
        .map(|e| format!("export {e}; "))
        .unwrap_or_default();
    let remote_cmd = format!(
        "cd {} && {env_part}nice -n 10 sh -c {}",
        shell_quote(&rdir),
        shell_quote(&build_cmd)
    );
    let build_out = Command::new("ssh")
        .args(["-o", "BatchMode=yes", host, &remote_cmd])
        .output();

    let ok = build_out
        .as_ref()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let mut pulled_ok = Vec::new();
    if ok {
        // 4. Pull requested build artifacts back cleanly
        for rel in &pull_list {
            let clean_rel = rel.trim_start_matches('/');
            let local_dest = proj_path.join(clean_rel);
            if let Some(parent) = local_dest.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let r_art = format!("{host}:{rdir}/{clean_rel}");
            let st = Command::new("rsync")
                .args(["-az", &r_art, &local_dest.display().to_string()])
                .status();
            if st.map(|s| s.success()).unwrap_or(false) {
                pulled_ok.push(clean_rel.to_string());
            } else {
                println!("OFFLOAD WARN: failed pulling artifact {clean_rel}");
            }
        }
    }

    report_output(
        &format!("OFFLOAD ({host})"),
        &build_cmd,
        &pulled_ok,
        build_out,
        t0.elapsed().as_millis(),
        raw_mode,
    )
}

fn ssh_reachable(host: &str) -> bool {
    Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=2",
            host,
            "true",
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn detect_default_cmd(dir: &Path, cargo_jobs: Option<u32>, gradle_workers: Option<u32>) -> String {
    if dir.join("Cargo.toml").is_file() {
        let j = cargo_jobs.map(|n| format!(" -j {n}")).unwrap_or_default();
        return format!("cargo build --release{j}");
    }
    if dir.join("build.gradle.kts").is_file() || dir.join("build.gradle").is_file() {
        let w = gradle_workers
            .map(|n| format!(" --max-workers={n}"))
            .unwrap_or_default();
        return format!("./gradlew assembleDebug{w}");
    }
    if dir.join("pubspec.yaml").is_file() {
        return "flutter build apk".to_string();
    }
    "echo 'no default build file detected; pass --cmd'".to_string()
}

fn report_output(
    mode: &str,
    cmd: &str,
    pulled: &[String],
    out: std::io::Result<std::process::Output>,
    ms: u128,
    raw_mode: bool,
) -> ExitCode {
    match out {
        Ok(o) if o.status.success() => {
            if pulled.is_empty() {
                println!("PASS ({ms}ms) [{mode}] {cmd}");
            } else {
                println!(
                    "PASS ({ms}ms) [{mode}] {cmd} | pulled: {}",
                    pulled.join(", ")
                );
            }
            ExitCode::SUCCESS
        }
        Ok(o) => {
            let code = o.status.code().unwrap_or(-1);
            println!("FAIL [{code}] ({ms}ms) [{mode}] {cmd}");
            let mut combined = String::new();
            let se = String::from_utf8_lossy(&o.stderr);
            let so = String::from_utf8_lossy(&o.stdout);
            if !se.trim().is_empty() {
                combined.push_str(se.trim());
            }
            if !so.trim().is_empty() {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(so.trim());
            }
            let body = if raw_mode {
                combined
            } else {
                check::fold_diagnostic_output(&combined, 30)
            };
            for ln in body.lines() {
                println!("  {ln}");
            }
            ExitCode::from(1)
        }
        Err(e) => {
            println!("FAIL [spawn] ({ms}ms) [{mode}] {cmd}: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mandatory_excludes_protect_secrets_and_caches() {
        for req in [
            "private/",
            ".env",
            "*.jks",
            "keystore.properties",
            "config/config.php",
            "target/",
            "build/",
            ".gradle/",
            "node_modules/",
        ] {
            assert!(
                MANDATORY_EXCLUDES.contains(&req),
                "missing mandatory exclude: {req}"
            );
        }
    }

    #[test]
    fn detects_cargo_default_command_with_jobs() {
        let tmp = std::env::temp_dir().join("zing-offload-detect-test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        let cmd = detect_default_cmd(&tmp, Some(16), None);
        let _ = fs::remove_dir_all(&tmp);
        assert_eq!(cmd, "cargo build --release -j 16");
    }
}
