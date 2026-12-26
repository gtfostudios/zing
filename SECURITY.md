# Security

`zing` is designed as a read-only local developer CLI with zero network calls and zero third-party Rust crates.

## Security Posture

- **Zero external dependencies:** `[dependencies]` in `Cargo.toml` is empty, eliminating third-party supply-chain risk from crates.io.
- **Zero network activity:** `zing` never phones home, never collects telemetry, and never makes outbound HTTP requests.
- **Zero-sudo execution:** All commands (`code-audit`, `sec-audit`, `skill-audit`, `env-audit`, `map`, `impact`) run strictly as your unprivileged user.
- **Built-in public leak firewall (`zing skill-audit --public`):** Automatically blocks private RFC 1918 LAN IPs, `/var/www/`, `~/.ssh/`, private key headers, and any custom terms in `~/.config/zing/public-blocklist.txt` from slipping into public skills or repos.
- **Safe subprocess handling:** `zing check` and `zing sec-audit` only execute commands you explicitly pass or configure in `.zing.toml`.

## Reporting a Vulnerability

Please do not open a public GitHub issue for security vulnerabilities.

Report issues privately through GitHub Security Advisories on the repository ("Security" tab, then "Report a vulnerability") with:

1. Output of `zing --version` and your OS / architecture.
2. Affected subcommand and minimal reproduction input.

We aim to acknowledge reports within 48 hours and publish a fix before public disclosure.
