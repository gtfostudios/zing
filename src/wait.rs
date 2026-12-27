//! Zero-waste TCP & HTTP readiness poller (`zing wait`).
//!
//! Replaces brittle `sleep` polling loops with exponential-backoff probing (25ms -> 250ms cap)
//! in pure standard-library Rust.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
enum ProbeTarget {
    Tcp(String),
    Http(String),
}

pub fn run(args: &[String]) -> ExitCode {
    let mut target: Option<ProbeTarget> = None;
    let mut expect = "200".to_string();
    let mut timeout_secs: u64 = 10;
    let mut initial_ms: u64 = 25;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tcp" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    target = Some(ProbeTarget::Tcp(v.clone()));
                } else {
                    eprintln!("zing wait: --tcp requires host:port");
                    return ExitCode::from(2);
                }
            }
            "--http" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    target = Some(ProbeTarget::Http(v.clone()));
                } else {
                    eprintln!("zing wait: --http requires an http:// URL");
                    return ExitCode::from(2);
                }
            }
            "--expect" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    expect = v.trim().to_ascii_lowercase();
                } else {
                    eprintln!("zing wait: --expect requires a status code (e.g. 200 or 2xx)");
                    return ExitCode::from(2);
                }
            }
            "--timeout" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    timeout_secs = v.clamp(1, 300);
                } else {
                    eprintln!("zing wait: --timeout requires integer seconds");
                    return ExitCode::from(2);
                }
            }
            "--interval-ms" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    initial_ms = v.clamp(10, 2000);
                } else {
                    eprintln!("zing wait: --interval-ms requires integer milliseconds");
                    return ExitCode::from(2);
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: zing wait <--tcp host:port | --http http://url> [--expect 200|2xx|3xx] [--timeout <sec>] [--interval-ms <ms>]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("zing wait: unknown option '{other}'");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let Some(tgt) = target else {
        eprintln!("zing wait: specify --tcp host:port or --http http://url");
        return ExitCode::from(2);
    };

    wait_for_target(&tgt, &expect, Duration::from_secs(timeout_secs), initial_ms)
}

fn wait_for_target(
    target: &ProbeTarget,
    expect: &str,
    timeout: Duration,
    initial_ms: u64,
) -> ExitCode {
    let start = Instant::now();
    let deadline = start + timeout;
    let mut backoff_ms = initial_ms;
    let mut last_err = String::from("not attempted");

    let label = match target {
        ProbeTarget::Tcp(addr) => addr.as_str(),
        ProbeTarget::Http(url) => url.as_str(),
    };

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            println!(
                "TIMEOUT ({}ms) {label}: {last_err}",
                start.elapsed().as_millis()
            );
            return ExitCode::from(1);
        }
        let attempt_timeout = remaining.min(Duration::from_millis(1500));

        let res = match target {
            ProbeTarget::Tcp(addr) => probe_tcp(addr, attempt_timeout),
            ProbeTarget::Http(url) => probe_http(url, expect, attempt_timeout),
        };

        match res {
            Ok(detail) => {
                if detail.is_empty() {
                    println!("READY ({}ms) {label}", start.elapsed().as_millis());
                } else {
                    println!(
                        "READY ({}ms) {label} ({detail})",
                        start.elapsed().as_millis()
                    );
                }
                return ExitCode::SUCCESS;
            }
            Err(e) => last_err = e,
        }

        let rem_after = deadline.saturating_duration_since(Instant::now());
        if rem_after.is_zero() {
            println!(
                "TIMEOUT ({}ms) {label}: {last_err}",
                start.elapsed().as_millis()
            );
            return ExitCode::from(1);
        }
        thread::sleep(Duration::from_millis(backoff_ms).min(rem_after));
        backoff_ms = (backoff_ms * 2).min(250);
    }
}

fn probe_tcp(addr: &str, timeout: Duration) -> Result<String, String> {
    let mut addrs = addr
        .to_socket_addrs()
        .map_err(|e| format!("resolve failed: {e}"))?;
    let sock = addrs
        .next()
        .ok_or_else(|| "no resolved socket address".to_string())?;
    TcpStream::connect_timeout(&sock, timeout)
        .map(|_| String::new())
        .map_err(|e| e.to_string())
}

fn parse_http_url(url: &str) -> Result<(String, u16, String, String), String> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        "only http:// URLs are supported (no TLS crate in zero-dep zing)".to_string()
    })?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some(h_rest) = host_port.strip_prefix('[') {
        let (ipv6, after) = h_rest
            .split_once(']')
            .ok_or_else(|| "invalid IPv6 host".to_string())?;
        let p = after
            .strip_prefix(':')
            .and_then(|ps| ps.parse::<u16>().ok())
            .unwrap_or(80);
        (ipv6.to_string(), p)
    } else if let Some((h, ps)) = host_port.rsplit_once(':') {
        let p = ps
            .parse::<u16>()
            .map_err(|_| format!("invalid port '{ps}'"))?;
        (h.to_string(), p)
    } else {
        (host_port.to_string(), 80)
    };
    Ok((host, port, host_port.to_string(), path.to_string()))
}

fn status_matches(code: u16, expect: &str) -> bool {
    match expect {
        "2xx" => (200..300).contains(&code),
        "3xx" => (300..400).contains(&code),
        "ok" | "any" => (200..400).contains(&code),
        other => other
            .parse::<u16>()
            .map(|c| c == code)
            .unwrap_or(code == 200),
    }
}

fn probe_http(url: &str, expect: &str, timeout: Duration) -> Result<String, String> {
    let (host, port, host_hdr, path) = parse_http_url(url)?;
    let target = format!("{host}:{port}");
    let mut addrs = target
        .to_socket_addrs()
        .map_err(|e| format!("resolve failed: {e}"))?;
    let sock = addrs
        .next()
        .ok_or_else(|| "no resolved socket address".to_string())?;
    let mut stream = TcpStream::connect_timeout(&sock, timeout).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_hdr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;

    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("empty HTTP response".to_string());
    }
    let first_line = String::from_utf8_lossy(&buf[..n]);
    let status_line = first_line.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("invalid HTTP status line: {status_line}"))?;

    if status_matches(code, expect) {
        Ok(format!("HTTP {code}"))
    } else {
        Err(format!("got HTTP {code}, expected {expect}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn tcp_and_http_wait_succeed_against_ephemeral_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = thread::spawn(move || {
            // 1. Accept raw TCP probe
            let _ = listener.accept();
            // 2. Accept HTTP probe and reply 200 OK
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 512];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });

        let rc_tcp = wait_for_target(
            &ProbeTarget::Tcp(addr.to_string()),
            "200",
            Duration::from_secs(2),
            10,
        );
        assert_eq!(rc_tcp, ExitCode::SUCCESS);

        let rc_http = wait_for_target(
            &ProbeTarget::Http(format!("http://{addr}/health")),
            "2xx",
            Duration::from_secs(2),
            10,
        );
        assert_eq!(rc_http, ExitCode::SUCCESS);
        let _ = srv.join();
    }

    #[test]
    fn parses_http_urls_and_status_expectations() {
        let (h, p, hh, path) = parse_http_url("http://127.0.0.1:8080/api/health").unwrap();
        assert_eq!(h, "127.0.0.1");
        assert_eq!(p, 8080);
        assert_eq!(hh, "127.0.0.1:8080");
        assert_eq!(path, "/api/health");
        assert!(status_matches(204, "2xx"));
        assert!(!status_matches(500, "2xx"));
        assert!(status_matches(200, "200"));
    }
}
