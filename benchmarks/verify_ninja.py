#!/usr/bin/env python3
"""External parity & runtime verifier for the C++ ninja -> Rust rewrite."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def _measure(cmd: list[str], cwd: str, runs: int = 5) -> tuple[float, float]:
    times = []
    rss_kb = 0
    for _ in range(runs):
        t0 = time.perf_counter()
        subprocess.run(cmd, cwd=cwd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
        times.append((time.perf_counter() - t0) * 1000.0)
    if Path("/usr/bin/time").is_file():
        tr = subprocess.run(["/usr/bin/time", "-f", "%M", *cmd], cwd=cwd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, timeout=15)
        for line in tr.stderr.splitlines()[::-1]:
            if line.strip().isdigit():
                rss_kb = int(line.strip())
                break
    times.sort()
    return (times[len(times) // 2] if times else -1.0), rss_kb / 1024.0


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: verify_ninja.py <rust_bin>", file=sys.stderr)
        return 2
    bin_path = sys.argv[1]
    checks: list[tuple[str, bool, str]] = []

    with tempfile.TemporaryDirectory(prefix="zing-verify-ninja-") as td:
        root = Path(td)
        (root / "a.in").write_text("alpha\n")
        (root / "b.in").write_text("beta\n")
        (root / "build.ninja").write_text(
            "prefix = out\n"
            "rule upper\n"
            "  command = tr a-z A-Z < $in > $out\n"
            "rule join\n"
            "  command = cat $in > $out\n"
            "build $prefix/a.out: upper a.in\n"
            "build $prefix/b.out: upper b.in\n"
            "build final.txt: join $prefix/a.out $prefix/b.out\n"
            "default final.txt\n"
        )
        (root / "out").mkdir()

        # 1. Dry-run (-n) does not create final.txt
        r_dry = subprocess.run([bin_path, "-n", "-C", str(root)], capture_output=True, text=True, timeout=10)
        checks.append(("dry_run_no_output", r_dry.returncode == 0 and not (root / "final.txt").exists(), f"rc={r_dry.returncode}"))

        # 2. Full parallel build (-j 2) produces expected merged output
        r_bld = subprocess.run([bin_path, "-j", "2", "-C", str(root)], capture_output=True, text=True, timeout=10)
        final_ok = (root / "final.txt").is_file() and (root / "final.txt").read_text() == "ALPHA\nBETA\n"
        checks.append(("parallel_build", r_bld.returncode == 0 and final_ok, f"rc={r_bld.returncode}"))

        # 3. Incremental no-op skip preserves mtime
        mtime1 = (root / "final.txt").stat().st_mtime_ns
        time.sleep(0.05)
        r_noop = subprocess.run([bin_path, "-C", str(root)], capture_output=True, text=True, timeout=10)
        mtime2 = (root / "final.txt").stat().st_mtime_ns if (root / "final.txt").exists() else 0
        checks.append(("incremental_noop", r_noop.returncode == 0 and mtime1 == mtime2, f"rc={r_noop.returncode}"))

        # 4. Touching input rebuilds downstream
        time.sleep(0.05)
        (root / "a.in").write_text("gamma\n")
        r_reb = subprocess.run([bin_path, "-C", str(root)], capture_output=True, text=True, timeout=10)
        reb_ok = (root / "final.txt").is_file() and (root / "final.txt").read_text() == "GAMMA\nBETA\n"
        checks.append(("incremental_rebuild", r_reb.returncode == 0 and reb_ok, f"rc={r_reb.returncode}"))

        # 5. Cycle detection exits non-zero
        cyc = root / "cycle.ninja"
        cyc.write_text(
            "rule cp\n"
            "  command = cp $in $out\n"
            "build x: cp y\n"
            "build y: cp x\n"
        )
        r_cyc = subprocess.run([bin_path, "-f", str(cyc), "-C", str(root)], capture_output=True, text=True, timeout=10)
        checks.append(("cycle_detection", r_cyc.returncode != 0, f"rc={r_cyc.returncode}"))

        # 6. Runtime no-op startup latency vs system ninja (if installed)
        med_ms, rss_mib = _measure([bin_path, "-C", str(root)], str(root), runs=5)
        ref_ms, ref_rss = (-1.0, -1.0)
        wn = subprocess.run(["which", "ninja"], capture_output=True, text=True)
        if wn.returncode == 0 and wn.stdout.strip():
            ref_ms, ref_rss = _measure([wn.stdout.strip(), "-C", str(root)], str(root), runs=5)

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
