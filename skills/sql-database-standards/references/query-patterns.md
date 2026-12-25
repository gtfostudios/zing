# High-Performance SQL Query & Concurrency Patterns

Read on demand when tuning slow queries, paginating large tables, eliminating N+1 loops, or building DB-backed job queues.

---

## 1. Eliminate N+1 Queries (`WHERE id IN (...)` Batching)
- **NEVER** execute `SELECT` inside an application `foreach`/`for` loop.
- Collect parent IDs first, run **one** parameterized `WHERE parent_id IN (?, ?, ...)` batch query, and group rows in memory by `parent_id`.
- When counting child statuses (e.g., unread counts), use a single conditional aggregate (`SUM(CASE WHEN is_read = 0 THEN 1 ELSE 0 END)`) grouped by `parent_id` instead of per-row subqueries.

## 2. Keyset (Cursor) Pagination Over Large `OFFSET`
- `LIMIT 50 OFFSET 50000` forces the engine to scan and discard 50,000 rows.
- For feeds, logs, and messages, paginate by `(created_at, id)` cursor backed by an index on `(scope_id, created_at DESC, id DESC)`:
  ```sql
  SELECT id, author_id, body, created_at
  FROM messages
  WHERE channel_id = ?
    AND (created_at < ? OR (created_at = ? AND id < ?))
  ORDER BY created_at DESC, id DESC
  LIMIT 50;
  ```

## 3. Avoid Disk Temp-Table Spills
- Including `TEXT`/`LONGTEXT`/`BLOB` columns in `SELECT *` alongside `GROUP BY` or `ORDER BY` forces MySQL/MariaDB temporary tables onto disk.
- Select only narrow columns (or sort/filter PKs in a derived subquery first, then join back to fetch `TEXT` payloads for the 20–50 winning rows).

## 4. Safe Upserts & Concurrent Worker Queues
- **Idempotent upserts**: Use `INSERT INTO ... ON DUPLICATE KEY UPDATE col = VALUES(col)` (MariaDB/MySQL), `ON CONFLICT (...) DO UPDATE` (PostgreSQL/SQLite) backed by an explicit `uq_` constraint.
- **Concurrent queue claiming**: Use `SELECT id FROM jobs WHERE status = 'pending' ORDER BY run_at ASC LIMIT 1 FOR UPDATE SKIP LOCKED` inside a short transaction (MariaDB 10.6+ / MySQL 8+ / PostgreSQL) so workers never deadlock or double-claim jobs.
- **External / system SQLite DBs** (e.g. DNS or daemon state owned by another service): Open strictly read-only (`mode=ro` / `?immutable=1`) with a short busy timeout so queries never contend with the daemon's writer lock.
