---
name: linux-web-hardening
description: >-
  Linux web server isolation (per-site FPM pools, Apache/Nginx, 0750/0640), firewall/DNS/VPN, and drift audits.
  Trigger ONLY when onboarding vhosts, editing web/FPM/sudoers/firewall configs, or auditing host security; skip for app code.
---

# `linux-web-hardening` — Multi-Tenant Web, Runtime & Edge Hardening

**BLUF**: Isolate every site under its own dedicated Linux user/group and PHP-FPM UNIX socket (`0750`/`0640`), keep `www-data` at zero `sudo`, gate config reloads behind syntax tests, and block admin/DNS/DB panels at the public edge.

## 1. Web & Runtime Isolation Matrix (`IF / THEN`)

| Surface | Hardening Standard | Forbidden |
| :--- | :--- | :--- |
| **Per-site PHP-FPM pool** | Dedicated user/group (`site-<app>`), dedicated socket (`/run/php/php-fpm-<app>.sock`), scoped `open_basedir`, `disable_functions` where appropriate | Shared `www-data` FPM pool across multiple sites or `open_basedir = /` |
| **File permissions** | Code read-only to web runtime (`<deploy_user>:site-<app>`, `0750` dirs / `0640` files); only explicit `uploads/`/`tmp/` dirs writable by `site-<app>` | `0777` / world-writable dirs or web-writable `.php` code trees |
| **Apache / Nginx headers, proxy trust & auth** | `Options -Indexes`, explicit `Authorization` Bearer passthrough to FPM, baseline security headers (`X-Content-Type-Options: nosniff`, `Frame-Options` / CSP `frame-ancestors`, `Strict-Transport-Security`, `Referrer-Policy`, `Permissions-Policy`), `RemoteIPHeader` / `set_real_ip_from` restricted strictly to trusted proxy/CDN CIDRs (never trust spoofable raw `X-Forwarded-For` / `CF-Connecting-IP` from untrusted IPs), LAN-only blocks (`403` when `CF-Ray`/`CF-Connecting-IP` present) on `/phpmyadmin`, `/pi-hole`, internal metrics | Reloading web/FPM daemons before `apache2ctl configtest` / `nginx -t` / `php-fpm -t` passes; trusting proxy IP headers when origin port 80/443 is open to the public internet |
| **Sudoers & root helpers** | `www-data` holds **ZERO** `sudo`; any privileged helper uses `NOPASSWD` on an exact root-owned script path with strict allowlist arg validation and `shell=False` | Wildcard sudoers rules or passing raw web input to shell commands |
| **Network, SSH, DNS, VPN & Secrets** | UFW default-deny inbound (expose only required LAN/WireGuard/SSH/HTTP ports), SSH key-only (`PasswordAuthentication no`, `PermitRootLogin no`), Fail2ban + `logrotate` active, read-only SQLite connections when querying live DNS/Pi-hole DBs, `gitleaks` secret scans + periodic `lynis` audits | Exposing MariaDB/Postgres/Redis/SFTP admin ports publicly or password-enabled root SSH |

## 2. Verification Gate (Before & After Any Config Change)
```bash
sudo apache2ctl configtest && sudo php-fpm8.5 -t   # (adjust FPM version / nginx -t)
# Post-reload: verify HTTPS status, Bearer API auth passthrough (200 not 401), and 403 on edge-blocked LAN endpoints.
```
