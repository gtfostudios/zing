#!/usr/bin/env python3
"""External parity & runtime verifier for the Python httpstat -> Rust rewrite."""
from __future__ import annotations

import http.server
import json
import os
import resource
import subprocess
import sys
import threading
import time
from pathlib import Path


class _Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        if self.path == "/echo":
            body = json.dumps({"method": "GET", "header": self.headers.get("X-Test", "")}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b"hello-httpstat-bench\n"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        _ = self.rfile.read(length)
        body = b"posted\n"
        self.send_response(201)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        return


def _measure(cmd: list[str], runs: int = 5) -> tuple[float, float]:
    times = []
    rss_kb = 0
    for _ in range(runs):
        t0 = time.perf_counter()
        res = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
        dt = (time.perf_counter() - t0) * 1000.0
        if res.returncode == 0:
            times.append(dt)
    # Approximate child peak RSS via /usr/bin/time if available, else RUSAGE_CHILDREN delta
    if Path("/usr/bin/time").is_file():
        tr = subprocess.run(["/usr/bin/time", "-f", "%M", *cmd], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, timeout=15)
        for line in tr.stderr.splitlines()[::-1]:
            if line.strip().isdigit():
                rss_kb = int(line.strip())
                break
    if rss_kb == 0:
        rss_kb = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    times.sort()
    med = times[len(times) // 2] if times else -1.0
    return med, rss_kb / 1024.0


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: verify_httpstat.py <rust_bin> [httpstat_py]", file=sys.stderr)
        return 2
    bin_path = sys.argv[1]
    py_ref = sys.argv[2] if len(sys.argv) > 2 else ""

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    port = srv.server_address[1]
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    url = f"http://127.0.0.1:{port}/"
    echo_url = f"http://127.0.0.1:{port}/echo"

    checks: list[tuple[str, bool, str]] = []
    try:
        # 1. Basic GET returns 0 and includes HTTP 200 + timing/waterfall hints
        r1 = subprocess.run([bin_path, url], capture_output=True, text=True, timeout=10)
        ok1 = r1.returncode == 0 and "200" in (r1.stdout + r1.stderr)
        low1 = (r1.stdout + r1.stderr).lower()
        ok2 = ok1 and any(k in low1 for k in ("ms", "connect", "total", "transfer", "namelookup"))
        checks.append(("basic_get_status", ok1, f"rc={r1.returncode}"))
        checks.append(("timing_breakdown", ok2, "checked ms/connect/total"))

        # 2. Custom header + POST method
        r3 = subprocess.run([bin_path, "-H", "X-Test: bench-ok", echo_url], capture_output=True, text=True, timeout=10)
        checks.append(("custom_header", r3.returncode == 0 and ("bench-ok" in r3.stdout or "200" in r3.stdout), f"rc={r3.returncode}"))

        r4 = subprocess.run([bin_path, "-X", "POST", url], capture_output=True, text=True, timeout=10)
        checks.append(("post_method", r4.returncode == 0 and "201" in (r4.stdout + r4.stderr), f"rc={r4.returncode}"))

        # 3. Runtime speed & peak RSS
        med_ms, rss_mib = _measure([bin_path, url], runs=5)
        ref_ms, ref_rss = (-1.0, -1.0)
        if py_ref and Path(py_ref).is_file():
            ref_ms, ref_rss = _measure([sys.executable, py_ref, url], runs=5)
        size_mb = os.path.getsize(bin_path) / (1024 * 1024) if Path(bin_path).is_file() else 0.0
    finally:
        srv.shutdown()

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
