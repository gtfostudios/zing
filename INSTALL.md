# Installation and Configuration

`zing` has zero external Rust dependencies (`[dependencies]` is empty in `Cargo.toml`) and builds offline in seconds.

## Prerequisites

- **Rust toolchain:** 1.80+ (`cargo`, `rustc`)
- **Optional companion CLIs:** `rg`, `fd`, `ast-grep`, `jaq`, `rtk`, `dust`, `procs`, `tokei`, `gitleaks`, `osv-scanner` (`install.sh` and `zing env-audit` report what is present or missing)

## Quick Install

```bash
git clone https://github.com/gtfostudios/zing.git zing
cd zing
bash install.sh
```

This builds `zing`, copies it to `~/.local/bin/zing` (or `/usr/local/bin/zing` as root), links non-conflicting skills from `skills/` into `~/.gemini/config/skills/`, and checks companion CLI availability.

To install only the binary without linking skills:

```bash
bash install.sh --no-skills
```

## Cargo Feature Profiles

```bash
# Default: all 14 commands (~1.2 MB stripped)
cargo build --release

# Core token-saving commands only (map, impact, diff-context, check, snap, plugins)
cargo build --release --no-default-features --features core

# Lint and test
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## Optional Configuration Files

Everything works with zero configuration. Two optional files let you tailor `zing` per repo or machine:

- **Per-project `.zing.toml`:** Wire custom route or framework probes into `zing sec-audit`, or register extra skill directories. See [config/zing.example.toml](config/zing.example.toml).
- **Private leak blocklist (`~/.config/zing/public-blocklist.txt`):** List internal hostnames, usernames, or private project names so `zing skill-audit --public` blocks them automatically (private LAN IPs, `/var/www/`, `~/.ssh/`, and PEM key headers are always blocked). See [config/public-blocklist.example.txt](config/public-blocklist.example.txt).

## Using With Antigravity

The repository ships a root [plugin.json](plugin.json) so Antigravity can load `zing` directly as a plugin, or you can run `bash install.sh` to install the binary globally and link non-conflicting skills.

## Uninstalling

```bash
rm -f ~/.local/bin/zing
# Or if installed as root:
sudo rm -f /usr/local/bin/zing
```
