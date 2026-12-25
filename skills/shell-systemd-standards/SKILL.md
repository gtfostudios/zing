---
name: shell-systemd-standards
description: >-
  Safe Bash scripting (`set -euo pipefail`, atomic writes, shellcheck/shfmt) and hardened systemd units/timers.
  Trigger ONLY when writing or editing `.sh` scripts or systemd `.service`/`.timer` units; skip for app code.
---

# `shell-systemd-standards` — Defensive Shell & Hardened Systemd

**BLUF**: Write fail-fast, quoted Bash (`set -euo pipefail`), stage config/binary updates atomically with rollback validation, harden systemd services under least-privilege users, and gate every `.sh` file with `shellcheck`.

## 1. Defensive Bash Rules (`ALWAYS / NEVER`)
- **Header, umask & traps**: Start Bash scripts with `#!/usr/bin/env bash` and `set -euo pipefail`; set `umask 027` (or `077` before writing secrets/keys) and register `trap cleanup EXIT` whenever creating temp files/dirs (`TMP="$(mktemp)"`).
- **Quoting, arrays & `pipefail` gotchas**: Double-quote all expansions (`"$var"`, `"${arr[@]}"`); pass dynamic command flags via Bash arrays (`cmd=("rsync" "-az"); "${cmd[@]}"`), **NEVER** via `eval`. Guard expected zero-match `grep` calls inside `pipefail` pipelines (`grep ... || true`) and avoid masking command-substitution exit codes (`local x="$(failing_cmd)"` swallows `set -e` unless assigned separately!).
- **Concurrency & atomic writes**: Prevent overlapping cron/timer runs with `flock -n /run/lock/<job>.lock` (or systemd `Type=oneshot`). Write generated configs or binaries to `$DEST.tmp.$$`, validate syntax (`apache2ctl configtest`, `sshd -t`, `jq empty`, etc.), and atomically `mv -f "$DEST.tmp.$$" "$DEST"`.
- **Portability & comments**: Resolve script root via `SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"`; add `# 1.` stage landmarks in multi-step deploy scripts and `# Why:` notes on non-obvious flags.

## 2. Hardened Systemd `.service` & `.timer` Standards
- **Least privilege & resource caps**: Always set a dedicated non-root `User=` / `Group=`, explicit `WorkingDirectory=`, `Restart=on-failure` (`RestartSec=3s`), bounded `TimeoutStopSec=15s`, and defensive `MemoryMax=` / `TasksMax=` ceilings; log to stdout/stderr (`journalctl -u <unit>`, never unrotated `/tmp/*.log`).
- **Sandboxing** (enable all compatible with unit): `NoNewPrivileges=true`, `PrivateTmp=true`, `ProtectSystem=strict` (with explicit `ReadWritePaths=`), and `ProtectHome=true` (keep binaries in `/usr/local/bin/`, never under `/home/` when `ProtectHome=true` is set).
- **Timers**: Prefer systemd `.timer` + `Type=oneshot` `.service` over user crontabs (`Persistent=true`, `RandomizedDelaySec=30s` to prevent thundering herds), followed by `sudo systemctl daemon-reload`.

## 3. Verification Gate
```bash
shellcheck <script.sh> && shfmt -d <script.sh>
# For systemd units: systemd-analyze verify /etc/systemd/system/<unit>.service
```
