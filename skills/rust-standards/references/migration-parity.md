# Legacy-to-Rust Migration & Differential Parity Checklist

Clean-room, bounded workflow for porting legacy C/C++/Python/PHP/Shell tools to safe Rust.

## 1. Stage 0 Confirmation Gate & Baseline
- Before compiling or executing an **external/cloned** legacy repo, present the resolved build command, run command, and working directory to the user and obtain confirmation.
- Capture golden reference outputs across deterministic seeds plus baseline wall-clock runtime (ms) and peak RSS (MB).

## 2. Safe Rust Target Constraints
- Default to `#![forbid(unsafe_code)]` at crate root unless FFI/JNI strictly requires a thin isolated wrapper module (`// SAFETY: <invariant>`).
- Keep modules focused (`<=400` LOC target) with `//!` crate headers and `/// # Errors` docstrings on fallible public APIs.

## 3. Bounded Self-Healing Loop (Max 5 Iterations)
- Run `cargo test --all-targets`, `cargo test --doc`, and `cargo clippy --all-targets -- -D warnings`.
- Diagnose root cause, fix, and re-test up to **5 iterations**. If any test or seed still diverges after 5 tries, **STOP** and report the exact remaining gap instead of looping indefinitely.

## 4. A/B Differential Parity & Benchmark Staircase
- Compare legacy vs. Rust outputs across `N` deterministic seeds (documenting exact numerical tolerance for floating-point/FMA/PRNG differences).
- Benchmark progressively: `legacy_baseline` → `safe_rust` → `data_layout_zero_alloc` → `pgo_thin_lto` (only measure stages whose toolchain is installed).
