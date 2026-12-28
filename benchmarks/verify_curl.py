#!/usr/bin/env python3
"""External parity & runtime verifier for the C curl -> Rust rewrite."""
from __future__ import annotations

import base64
import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


class _CurlHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        if self.path == "/hello":
            body = b"hello-curl-bench"
            self.send_response(200)
            self.send_header("X-Bench", "yes")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/hello")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif self.path == "/err404":
            body = b"missing"
            self.send_response(404)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/auth":
            expected = "Basic " + base64.b64encode(b"alice:secret").decode()
            ok = self.headers.get("Authorization") == expected
            body = b"authorized" if ok else b"denied"
            self.send_response(200 if ok else 401)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/chunked":
            self.send_response(200)
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            for chunk in (b"chunk-one-", b"chunk-two"):
                self.wfile.write(f"{len(chunk):x}\r\n".encode() + chunk + b"\r\n")
            self.wfile.write(b"0\r\n\r\n")
        else:
            self.send_response(200)
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")

    def do_HEAD(self) -> None:
        self.send_response(200)
        self.send_header("X-Head", "ok")
        self.send_header("Content-Length", "16")
        self.end_headers()

    def do_POST(self) -> None:
        n = int(self.headers.get("Content-Length", "0"))
        data = self.rfile.read(n)
        hdr = self.headers.get("X-Custom", "")
        body = f"{hdr}:{data.decode(errors='replace')}".encode()
        self.send_response(200)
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
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
        times.append((time.perf_counter() - t0) * 1000.0)
    if Path("/usr/bin/time").is_file():
        tr = subprocess.run(["/usr/bin/time", "-f", "%M", *cmd], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, timeout=15)
        for line in tr.stderr.splitlines()[::-1]:
            if line.strip().isdigit():
                rss_kb = int(line.strip())
                break
    times.sort()
    return (times[len(times) // 2] if times else -1.0), rss_kb / 1024.0


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: verify_curl.py <rust_bin>", file=sys.stderr)
        return 2
    bin_path = sys.argv[1]

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _CurlHandler)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{port}"
    checks: list[tuple[str, bool, str]] = []

    try:
        with tempfile.TemporaryDirectory(prefix="zing-verify-curl-") as td:
            r1 = subprocess.run([bin_path, "-s", f"{base}/hello"], capture_output=True, text=True, timeout=10)
            checks.append(("basic_get", r1.returncode == 0 and r1.stdout == "hello-curl-bench", f"rc={r1.returncode}"))

            r2 = subprocess.run([bin_path, "-s", "-i", f"{base}/hello"], capture_output=True, text=True, timeout=10)
            checks.append(("include_headers", r2.returncode == 0 and "x-bench: yes" in r2.stdout.lower() and "hello-curl-bench" in r2.stdout, f"rc={r2.returncode}"))

            r3 = subprocess.run([bin_path, "-s", "-I", f"{base}/hello"], capture_output=True, text=True, timeout=10)
            checks.append(("head_request", r3.returncode == 0 and "x-head: ok" in r3.stdout.lower(), f"rc={r3.returncode}"))

            r4 = subprocess.run([bin_path, "-s", "-X", "POST", "-H", "X-Custom: hi", "-d", "payload=1", f"{base}/post"], capture_output=True, text=True, timeout=10)
            checks.append(("post_header_data", r4.returncode == 0 and r4.stdout == "hi:payload=1", f"rc={r4.returncode}"))

            r5 = subprocess.run([bin_path, "-s", "-L", f"{base}/redirect"], capture_output=True, text=True, timeout=10)
            checks.append(("follow_redirect", r5.returncode == 0 and r5.stdout == "hello-curl-bench", f"rc={r5.returncode}"))

            r6 = subprocess.run([bin_path, "-s", "-f", f"{base}/err404"], capture_output=True, text=True, timeout=10)
            checks.append(("fail_404_exit_22", r6.returncode == 22, f"rc={r6.returncode}"))

            r7 = subprocess.run([bin_path, "-s", "-u", "alice:secret", f"{base}/auth"], capture_output=True, text=True, timeout=10)
            checks.append(("basic_auth", r7.returncode == 0 and r7.stdout == "authorized", f"rc={r7.returncode}"))

            r8 = subprocess.run([bin_path, "-s", f"{base}/chunked"], capture_output=True, text=True, timeout=10)
            checks.append(("chunked_decode", r8.returncode == 0 and r8.stdout == "chunk-one-chunk-two", f"rc={r8.returncode}"))

            out_f = Path(td) / "out.txt"
            r9 = subprocess.run([bin_path, "-s", "-o", str(out_f), "-w", "%{http_code}:%{size_download}", f"{base}/hello"], capture_output=True, text=True, timeout=10)
            checks.append(("output_and_writeout", r9.returncode == 0 and out_f.is_file() and out_f.read_text() == "hello-curl-bench" and "200:16" in r9.stdout, f"rc={r9.returncode} out={r9.stdout.strip()}"))

            med_ms, rss_mib = _measure([bin_path, "-s", f"{base}/hello"], runs=5)
            ref_ms, ref_rss = (-1.0, -1.0)
            if Path("/usr/bin/curl").is_file():
                ref_ms, ref_rss = _measure(["/usr/bin/curl", "-s", f"{base}/hello"], runs=5)
    finally:
        srv.shutdown()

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
