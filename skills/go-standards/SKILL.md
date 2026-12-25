---
name: go-standards
description: >-
  Idiomatic Go 1.23+, context propagation, errgroup concurrency, slog, HTTP timeouts, and -race testing.
  Trigger ONLY when writing, building, or reviewing Go (`go.mod`, `.go`); skip for Rust/Python/PHP.
---

# `go-standards` — Idiomatic Go 1.23+, Structured Concurrency & Race-Free Services

**BLUF**: Propagate `ctx context.Context` first, bound goroutines via `errgroup.WithContext` + `SetLimit`, wrap errors with `%w`, enforce explicit `http.Server`/`http.Client` timeouts, preserve `GOCACHE`/`GOMODCACHE`, and gate edits with `go test -race` + `golangci-lint`.

## 1. Concurrency, I/O & Error Matrix (`IF / THEN`)

| Concern | Idiomatic Go Standard | Anti-Pattern / Slop (Forbidden) |
| :--- | :--- | :--- |
| `context.Context` | Pass `ctx context.Context` as 1st arg; `defer cancel()` immediately after `context.WithTimeout`/`WithCancel`; check `ctx.Err()` in loops | Storing `Context` inside structs, using `context.Background()` inside request handlers, or leaking uncancelled timers |
| Goroutines & channels | `g, ctx := errgroup.WithContext(ctx)` + `g.SetLimit(N)` for bounded fan-out; clear channel writer ownership (only sender closes) | Fire-and-forget `go fn()` without shutdown/error join, unbounded goroutine spawns per item, or unbuffered channel leaks on early return |
| Error handling | Wrap context with `fmt.Errorf("load user %d: %w", id, err)`; inspect via `errors.Is` / `errors.As`; close `resp.Body` (`defer resp.Body.Close()`) after reading/draining | `panic` on normal runtime errors, `%v` stripping error chains, `_ = err` silent drops, or string-matching `err.Error()` |
| HTTP & DB servers | Explicit `http.Server{ReadHeaderTimeout, ReadTimeout, WriteTimeout, IdleTimeout}` + `srv.Shutdown(shutdownCtx)` on `SIGINT`/`SIGTERM`; `http.Client{Timeout: ...}`; parameterized SQL (`QueryContext` + `$1`/`?`) | Zero-timeout `http.ListenAndServe` / `http.DefaultClient` (Slowloris & goroutine leaks) or `fmt.Sprintf` SQL queries |
| Logging & observability | Structured `log/slog` key-value pairs (`slog.InfoContext(ctx, "msg", slog.Int64("id", id))`) + `slog.LogValuer` secret redaction | Unstructured `fmt.Println` in services or logging raw credentials/tokens |

## 2. Build Cache & Code Clarity
- **Preserve caches**: Keep `GOCACHE` and `GOMODCACHE` warm; **NEVER** run `go clean -cache` or `-modcache` routinely.
- **Comments**: Start packages/services with a concise doc comment (`// Package <name> ...`), keep interfaces small at consumer boundaries, and add `// 1.` stage landmarks in >40-line handlers.

## 3. Mandatory Verification Gate
```bash
go vet ./... && go test -race ./...
# When golangci-lint is installed: golangci-lint run
```
