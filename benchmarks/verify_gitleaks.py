#!/usr/bin/env python3
"""External parity & runtime verifier for the Go gitleaks -> Rust rewrite."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def _build_synthetic_repo(root: Path) -> None:
    (root / "src").mkdir(parents=True, exist_ok=True)
    # Build tokens dynamically so this verifier file itself never trips secret scanners.
    aws = "AKIA" + "IOSFODNN7EXAMPLE"
    ghp = "ghp_" + ("A1b2C3d4E5" * 4)[:36]
    slack = "xoxb-" + "1234567890" + "-" + "1234567890" + "-" + "aBcDeFgHiJkLmNoPqRsTuVwX"
    pem = "-----BEGIN " + "RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAtest\n-----END " + "RSA PRIVATE KEY-----\n"
    (root / "src/leaks.txt").write_text(
        f'aws_key = "{aws}"\n'
        f'gh_token = "{ghp}"\n'
        f'slack_bot = "{slack}"\n'
        f'{pem}'
    )
    (root / "src/allowed.rs").write_text(
        f'let fake = "{aws}"; // gitleaks:allow\n'
        f'let fake2 = "{ghp}"; # gitleaks:allow\n'
    )
    (root / "src/clean.rs").write_text('pub fn add(a: i32, b: i32) -> i32 { a + b }\n')


def _measure(cmd: list[str], runs: int = 5) -> tuple[float, float]:
    times = []
    rss_kb = 0
    for _ in range(runs):
        t0 = time.perf_counter()
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
        times.append((time.perf_counter() - t0) * 1000.0)
    if Path("/usr/bin/time").is_file():
        tr = subprocess.run(["/usr/bin/time", "-f", "%M", *cmd], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, timeout=30)
        for line in tr.stderr.splitlines()[::-1]:
            if line.strip().isdigit():
                rss_kb = int(line.strip())
                break
    times.sort()
    return (times[len(times) // 2] if times else -1.0), rss_kb / 1024.0


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: verify_gitleaks.py <rust_bin> [bench_scan_dir]", file=sys.stderr)
        return 2
    bin_path = sys.argv[1]
    scan_dir = sys.argv[2] if len(sys.argv) > 2 else ""

    checks: list[tuple[str, bool, str]] = []
    aws_probe = "AKIA" + "IOSFODNN7EXAMPLE"
    ghp_probe = "ghp_" + ("A1b2C3d4E5" * 4)[:36]

    with tempfile.TemporaryDirectory(prefix="zing-verify-gl-") as td:
        root = Path(td)
        _build_synthetic_repo(root)

        # 1. Clean dir exits 0
        rc_clean = subprocess.run([bin_path, str(root / "src/clean.rs")], capture_output=True, text=True, timeout=10)
        # Accept subcommand style or positional path style
        if rc_clean.returncode not in (0, 1):
            rc_clean = subprocess.run([bin_path, "scan", str(root / "src/clean.rs")], capture_output=True, text=True, timeout=10)
        checks.append(("clean_exit_0", rc_clean.returncode == 0, f"rc={rc_clean.returncode}"))

        # 2. Leaks file exits 1 and detects findings
        r_leak = subprocess.run([bin_path, str(root / "src/leaks.txt")], capture_output=True, text=True, timeout=10)
        if r_leak.returncode not in (0, 1):
            r_leak = subprocess.run([bin_path, "scan", str(root / "src/leaks.txt")], capture_output=True, text=True, timeout=10)
        out_l = r_leak.stdout + r_leak.stderr
        checks.append(("leaks_exit_1", r_leak.returncode == 1, f"rc={r_leak.returncode}"))
        checks.append(("detects_aws_ghp_pem", ("aws" in out_l.lower() or "akia" in out_l.lower()) and ("github" in out_l.lower() or "ghp" in out_l.lower()) and ("private" in out_l.lower() or "pem" in out_l.lower()), "checked aws/ghp/pem"))

        # 3. Inline allow pragma suppresses findings
        r_allow = subprocess.run([bin_path, str(root / "src/allowed.rs")], capture_output=True, text=True, timeout=10)
        checks.append(("inline_allow_pragma", r_allow.returncode == 0, f"rc={r_allow.returncode}"))

        # 4. --redact hides raw secret strings
        r_red = subprocess.run([bin_path, "--redact", str(root / "src/leaks.txt")], capture_output=True, text=True, timeout=10)
        red_out = r_red.stdout + r_red.stderr
        checks.append(("redact_flag", r_red.returncode == 1 and aws_probe not in red_out and ghp_probe not in red_out, f"rc={r_red.returncode}"))

        # 5. --format json produces parseable JSON
        r_json = subprocess.run([bin_path, "--format", "json", "--redact", str(root / "src/leaks.txt")], capture_output=True, text=True, timeout=10)
        json_ok = False
        try:
            parsed = json.loads(r_json.stdout)
            json_ok = isinstance(parsed, (list, dict))
        except Exception:
            json_ok = False
        checks.append(("json_output", json_ok, f"rc={r_json.returncode}"))

    # 6. Benchmark scan latency & RSS on a real source tree vs Go gitleaks (if installed)
    med_ms, rss_mib = (-1.0, -1.0)
    ref_ms, ref_rss = (-1.0, -1.0)
    if scan_dir and Path(scan_dir).is_dir():
        med_ms, rss_mib = _measure([bin_path, scan_dir], runs=5)
        gl_bin = "/usr/bin/gitleaks" if Path("/usr/bin/gitleaks").is_file() else ""
        if not gl_bin:
            w = subprocess.run(["which", "gitleaks"], capture_output=True, text=True)
            gl_bin = w.stdout.strip() if w.returncode == 0 else ""
        if gl_bin:
            ref_ms, ref_rss = _measure([gl_bin, "dir", scan_dir, "--no-banner", "--redact"], runs=5)

    size_mb = os.path.getsize(bin_path) / (1024 * 1024) if Path(bin_path).is_file() else 0.0
    passed = sum(1 for _, ok, _ in checks if ok)
    print(json.dumps({
        "passed": passed,
        "total": len(checks),
        "checks": [{"name": n, "ok": ok, "note": note} for n, ok, note in checks],
        "rust_bin_mb": round(size_mb, 2),
        "rust_median_ms": round(med_ms, 2),
        "rust_rss_mib": round(rss_mib, 2),
        "ref_median_ms": round(ref_ms, 2),
        "ref_rss_mib": round(ref_rss, 2),
    }))
    return 0 if passed == len(checks) else 1


if __name__ == "__main__":
    raise SystemExit(main())
