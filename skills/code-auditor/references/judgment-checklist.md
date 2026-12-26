# Pass-2 Semantic Judgment Checklist (Non-Regex UI, Gesture & Concurrency Rules)

Consult during Pass 2 of `code-auditor` on touched UI screens, car/TV templates, and async/concurrent handlers.

---

## 1. Touch Targets, Hitboxes & System-Gesture Zones
- **Hitbox floors**: Web `>=44x44px` (WCAG 2.2 `24px` hard floor) · Apple HIG `>=44x44pt` (`.padding()` + `.contentShape(Rectangle())`) · Android/Flutter `>=48x48dp` (`minimumInteractiveComponentSize()`, `HitTestBehavior.opaque`) · Android Auto AAOS `>=76x76dp`.
- **System-edge & hover safety**: Keep horizontal drag handles clear of left/right swipe-back zones; preserve iOS `NavigationStack` interactive pop and Android 15+ predictive back; gate CSS hover styles behind `@media (hover: hover) and (pointer: fine)`.

## 2. Driving (`Android Auto`), 10-Foot (`Android TV`) & Font-Scale Resilience
- **Android Auto**: Enforce `<2s` glance copy, `<=5` template pushes, `ConstraintManager.getContentLimit(...)` dynamic caps, `ParkedOnlyOnClickListener` on config/login, single-handed `+`/`-` map buttons (never pinch-only), and rotary/D-pad reachability.
- **Android TV / Dynamic Type**: Verify `androidx.tv.material3` focusable surfaces + `focusGroup()`/`focusRestorer()` per row, `5%` overscan safe margins, and zero text clipping at iOS `AX5` (`ViewThatFits`) or Android `200% sp`.

## 3. Concurrency, Cancellation & Trust Boundaries
- **Lock & task lifetimes**: Confirm Rust `MutexGuard` drops before `.await` and `tokio::select!` branches stay cancel-safe; Go handlers propagate `ctx`, bound fan-out via `errgroup.WithContext` + `SetLimit`, and `defer cancel()`; React computes derived state during render instead of `useEffect` + `setState` loops; Swift 6 UI state isolates to `@MainActor`.
- **Persistence & I/O**: Verify DB mutations wrap multi-step writes in transactions, file exports use temp-file + atomic `rename`/`os.replace`, and outbound user-supplied URLs validate scheme/DNS against SSRF.

## 4. Documentation & Changelog Freshness (Any Project)
- **Living docs on code changes**: Flag missing updates to `CHANGELOG.md` (when present), `README.md`, or example config files whenever a diff adds or changes features, CLI flags, config keys, API endpoints, or security behavior.
- **Companion project docs**: When `COMPATIBILITY.md`, `BENCHMARKS.md`, `SECURITY.md`, `TESTING.md`, `TODO.md`, or architecture specs exist, verify they stay aligned with the current code and test results.
