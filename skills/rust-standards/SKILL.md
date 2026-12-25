---
name: rust-standards
description: >-
  Production Rust, Tokio/Axum async safety, FFI/JNI boundaries, sccache/thin-LTO, and clippy rules.
  Trigger ONLY when writing, reviewing, or building Rust (`Cargo.toml`, `.rs`); skip for PHP/JS/Python.
---

# `rust-standards` — Idiomatic, Zero-Panic Rust & Async Services

**BLUF**: Enforce panic-free production paths, bounded async channels/timeouts, documented `unsafe`/FFI invariants, warm workspace `target/` + `sccache` caches, and zero `clippy -D warnings`.

## 1. Reliability & Async Safety (`IF / THEN`)

| Context | Standard Pattern | Forbidden |
| :--- | :--- | :--- |
| Fallible library APIs | Typed errors via `thiserror` (`Result<T, DomainError>`); `#[must_use]` on pure builders/validators; `TryFrom` / checked math on untrusted sizes | `.unwrap()` / `.expect()` on runtime inputs or I/O; silent truncating `as` casts on external lengths |
| Binaries / CLI / handlers | `anyhow::Context` (`.context("reading config")?`) + clean exit codes; structured `tracing` spans in services | Silent `let _ = ...` ignoring I/O/lock errors or unstructured `println!` spam in async daemons |
| Tokio / Axum concurrency & locks | Scoped `std::sync::Mutex` dropped in `{ ... }` **before** any `.await` (or dedicated actor task + bounded `mpsc::channel(N)`); `tokio::time::timeout` on all network/DB calls; `spawn_blocking` for >1ms CPU/sync disk work; cancel-safe `tokio::select!` branches + `CancellationToken` + `/health` + graceful `SIGTERM` | Holding `MutexGuard` (std or tokio) across `.await` I/O; non-cancel-safe partial writes or state mutations inside losing `tokio::select!` arms; unbounded queues; blocking `std::fs`/`std::thread::sleep` in `async fn` |
| Borrowing & hot paths | Borrow `&str` / `&[T]` / `Cow<'_, str>` at API boundaries; wrap shared Axum `AppState` in one outer `Arc<Inner>` | Gratuitous `.clone()` / `String` allocation storms in hot loops |
| `unsafe` / C FFI / Android JNI | Isolate in thin wrapper module; precede every `unsafe` block with `// SAFETY: <invariant>`; catch panics (`catch_unwind`) across `extern "C"` / JNI boundaries | Unchecked null pointers or unwinding across FFI |

## 2. Build Cache & Code Clarity
- **Day-1 Compilation Speed**: Share a single workspace root `Cargo.toml` `target/`; set `RUSTC_WRAPPER=sccache` when installed; configure `[profile.release] lto = "thin"` (`strip = true`) for fast incremental release links. **NEVER** run `cargo clean` routinely.
- **Comments & Docs**: Start service/daemon crates with a 2-line file header BLUF (role, port/IPC, invariants); add `/// # Errors` on non-obvious public APIs and `// 1.` stage landmarks in >40-line state machines.
- **Legacy ports / migrations**: Read [references/migration-parity.md](references/migration-parity.md) for the Stage 0 gate, `#![forbid(unsafe_code)]`, bounded 5-retry self-healing loop, and A/B parity checklist.

## 3. Mandatory Pre-Finish Quality Gate
```bash
cargo fmt --check -p <crate> && cargo clippy -p <crate> --all-targets -- -D warnings && cargo test -p <crate>
# Security / supply-chain when installed: cargo audit && cargo deny check
```
