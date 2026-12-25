---
name: sql-database-standards
description: >-
  Strict SQL snake_case, InnoDB/utf8mb4, PostgreSQL, SQLite WAL/STRICT, and ESR indexing rules.
  Trigger ONLY when writing migrations, altering schemas/indexes, or tuning SQL; skip for UI/app code.
---

# `sql-database-standards` — MySQL / MariaDB, PostgreSQL & SQLite

**BLUF**: Enforce lowercase `snake_case`, exact numeric/temporal types, ESR composite indexes, idempotent migrations, and bound parameters across all SQL engines.

## 1. Engine Decision Matrix (`IF / THEN`)

| Engine | Mandatory Schema & Runtime Rules |
| :--- | :--- |
| **MariaDB / MySQL** | `ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci` (**NEVER** `MyISAM`, `latin1`, 3-byte `utf8`, or mixed collations). PK: narrow monotonic `INT/BIGINT UNSIGNED AUTO_INCREMENT` (or `UUID_v7()`, never clustered `UUID_v4()`). Booleans: `TINYINT(1)`. Money: `DECIMAL(p,s)`. Bounded `VARCHAR(n)` on indexed/sorted columns. |
| **PostgreSQL** | `BIGINT GENERATED ALWAYS AS IDENTITY` PKs, `TIMESTAMPTZ` (UTC), `NUMERIC(p,s)` for money, `JSONB` over `JSON`, `CREATE INDEX CONCURRENTLY` on live tables. |
| **SQLite / Room** | On open: `PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA synchronous=NORMAL;`. Use `STRICT` tables, `INTEGER` for booleans/epoch `*_at`/minor-unit cents, `INTEGER PRIMARY KEY` (avoid `AUTOINCREMENT`). Room: explicit `snake_case` `@Entity`/`@ColumnInfo` and `Migration(a,b)` (**NEVER** `fallbackToDestructiveMigration()` in prod). |
| **Hot query / pagination / locking** | Read [references/query-patterns.md](references/query-patterns.md) for anti-N+1 batching, keyset pagination, and queue locking. |

## 2. Universal Naming & Indexing (`ALWAYS / NEVER`)
- **ALWAYS** use ASCII `snake_case` (`[a-z][a-z0-9_]*`) for plural tables (`user_sessions`), alphabetical join tables (`post_tags`), columns, indexes, and numbered migrations (`NNNN_snake_case.*`).
- **ALWAYS** use `id` PK, `<singular>_id` FKs (matching referenced PK signedness/width + explicit `ON DELETE RESTRICT`/`SET NULL` rather than blind `ON DELETE CASCADE` on financial/audit rows), `is_*`/`has_*` booleans, `*_at` UTC timestamps, and prefixes `idx_<table>_<cols>`, `uq_<table>_<cols>`, `fk_<table>_<ref>`.
- **ALWAYS** use **expand/contract zero-downtime migrations** on live tables (add nullable/defaulted column first, backfill in batches, deploy code, drop old column in a later release — never rename or drop active columns in one deploy; set `lock_timeout` / `lock_wait_timeout` on DDL).
- **ALWAYS** check existing indexes before adding one (**STOP** if a prefix match exists), index every FK column, order composite indexes **Equality (`=`) → Range (`>`, `<`, `BETWEEN`) → Sort (`ORDER BY`/`GROUP BY`)**, and cap at ≤5–6 indexes/table.
- **ALWAYS** bind parameters — **NEVER** interpolate user strings, **NEVER** add standalone boolean indexes, and **NEVER** use `FLOAT`/`DOUBLE`/`REAL` for money.

## 3. Verification Gate
```bash
# Static schema lint (if zing installed) + EXPLAIN / EXPLAIN QUERY PLAN on hot queries:
zing sql-lint --strict <migration_or_sql_file...>
```
