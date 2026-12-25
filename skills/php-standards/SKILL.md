---
name: php-standards
description: >-
  Modern PHP 8.3-8.5 OOP, strict_types, PDO security, and FPM performance standards. Trigger ONLY
  when writing, refactoring, or reviewing `.php` backend/CLI code; skip for frontend-only CSS/JS or Rust.
---

# `php-standards` — Modern PHP 8.3–8.5 Engineering

**BLUF**: Write strict, framework-lean OOP PHP (`declare(strict_types=1)`), enforce parameterized PDO queries and CSRF/auth gates at controller boundaries, preserve OPcache/FPM isolation, and lint every touched file with `php -l`.

## 1. Architecture & Layer Separation (`IF / THEN`)

| Layer | Owns | Forbidden |
| :--- | :--- | :--- |
| **Controller / Handler** | Auth/privilege gate, CSRF check, input validation, flash/JSON response | Raw SQL queries or inline HTML layout |
| **Service / Domain** | Business workflows, multi-model transactions, external I/O timeouts | `$_GET`/`$_POST`/`$_SESSION` superglobal coupling |
| **Model / Repository** | Parameterized `PDO` SQL, batched `IN (...)` lookups, domain entities | HTML escaping or HTTP headers/exit |
| **View / Component (`.phtml`)** | Escaped semantic markup (`htmlspecialchars(..., ENT_QUOTES, 'UTF-8')`), i18n | DB queries or state mutations |

## 2. Execution & Coding Standards
1. **Types & Immutability**: Start every `.php` class/script with `declare(strict_types=1);`. Use typed properties, return types, `readonly` classes/DTOs (or PHP 8.4+ `public private(set)` asymmetric visibility), `DateTimeImmutable` (never mutable `DateTime`), backed `enum`s, and `match` expressions. Always pass `JSON_THROW_ON_ERROR` to `json_encode()`/`json_decode()`. Document complex array shapes via `@param array<string, mixed>` and add `// 1.` stage landmarks in >40-line methods.
2. **Security & Isolation**:
   - **Auth & sessions**: Return generic messages on login/reset (prevent user enumeration); call `session_regenerate_id(true)` on login/privilege elevation and enforce `HttpOnly`, `Secure`, and `SameSite=Lax` (or `Strict`) session cookies.
   - **SSRF protection**: Before fetching any user-supplied URL, enforce `https://`, resolve host IPs, reject private/loopback/link-local ranges (`FILTER_FLAG_NO_PRIV_RANGE | FILTER_FLAG_NO_RES_RANGE`), and set `CURLOPT_FOLLOWLOCATION => false`.
   - **File uploads**: Validate MIME via `finfo_file()`, enforce size caps, generate random server filenames outside executable web roots, and set `0640` permissions.
   - **`open_basedir` safety**: Under restricted FPM pools, probe external CLI binaries via `proc_open` (`command -v`) rather than `is_executable('/usr/bin/...')`.
3. **Performance**: Batch child lookups (`WHERE id IN (...)`) to eliminate N+1 loops; set explicit `CURLOPT_CONNECTTIMEOUT` & `CURLOPT_TIMEOUT` on every cURL call; keep Composer `autoload --optimize` warm.

## 3. Hard Guardrails (`ALWAYS / NEVER`)
- **ALWAYS** use `PDO` prepared statements, wrap multi-step DB writes/audit logs in `$pdo->beginTransaction()` + `commit()` with `try/catch (\Throwable)` `rollBack()`, write generated/exported files atomically via temp file + `rename()`, and use `password_hash()`/`password_verify()` + `hash_equals()` for secrets.
- **NEVER** use `extract()`, `eval()`, unvalidated `unserialize()`, silent error-ignoring `json_decode()`, raw SQL string interpolation, or `@` error suppression without explicit handling.

## 4. Verification Gate
```bash
php -l <modified_file.php>
# Fast multi-file Rust lint when installed: mago lint <paths> (keep php -l for PHP 8.5 engine parity)
# Run global phpstan or vendor/bin/phpstan (--generate-baseline for legacy repos) + vendor/bin/phpunit when present; batch with zing check "php -l file1.php" "phpstan analyse"
```
