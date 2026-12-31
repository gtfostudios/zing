---
name: flutter-dart-standards
description: >-
  Default Flutter 3.x + Rust core mobile/cross-platform standard (FFI/flutter_rust_bridge,
  Mobile Dark Zinc UI, sealed Dart 3, caches). Trigger for new mobile or Flutter/Dart apps;
  skip native-only Kotlin/web/PHP.
---

# `flutter-dart-standards` — Default Flutter 3.x + Rust Core Mobile Standard

**BLUF**: Default to **Flutter 3.x + Rust core** for all new mobile and cross-platform apps so UI and heavy logic stay in one centralized ecosystem instead of maintaining duplicate native codebases. Put networking, crypto, storage, parsers, and domain logic in a shared Rust crate (`flutter_rust_bridge` or typed C-ABI `dart:ffi`), render one **Mobile Dark Zinc** Flutter UI (`sealed` Dart 3 states + `const` widgets), preserve build caches, and gate with `flutter analyze`, `cargo clippy`, and `papz-mobile`.

## 1. Architecture & Performance Matrix (`IF / THEN`)

| Layer / Surface | Standard Practice | Avoid |
| :--- | :--- | :--- |
| New mobile & cross-platform apps (default) | **Flutter 3.x UI + centralized Rust core** (`flutter_rust_bridge` or panic-guarded C-ABI `cdylib` via `dart:ffi`) shipping Android, iOS, and desktop from one codebase | Writing two separate native apps (Kotlin + Swift) or duplicating crypto, protocol, or storage logic across platforms |
| Rust <-> Dart FFI core | Keep core crate `#![forbid(unsafe_code)]` with a thin panic-guarded FFI boundary; run Rust work off the UI isolate (`flutter_rust_bridge` async / `Isolate.run`); keep generated `ephemeral/` untracked | Blocking the UI isolate on synchronous FFI or disk I/O; letting Rust panics unwind across FFI; hand-writing `MethodChannel` glue for portable logic |
| Visual system (default) | **Mobile Dark Zinc** OLED standard ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` grouped cards, `#2563EB` primary/switches, non-wrapping `>=46dp` CTAs | Nested cards; blue-slate tints; brown/yellow/amber accents; wrapping CTA labels |
| State modeling | `sealed class` states + exhaustive `switch` expressions; immutable view models | Boolean flag soup (`isLoading` + `hasError` + `data != null`) |
| Widget tree & insets | `const` widgets; `ListView.builder` / `SliverList` w/ `ValueKey(item.id)`; granular `MediaQuery.sizeOf` / `viewPaddingOf` / `viewInsetsOf` + `SafeArea` | `MediaQuery.of(context)` rebuild storms; eager `.map().toList()` on large lists; fixed heights clipping `TextScaler` |
| Navigation, gestures & adaptive UI | `PopScope` (`onPopInvokedWithResult`, `canPop` true unless dirty); `GestureDetector(behavior: HitTestBehavior.opaque)`; `>=48x48` touch targets + `Semantics`; `<600px` `NavigationBar` -> `>=600px` `NavigationRail` ([references/ui-gestures-and-adaptive.md](references/ui-gestures-and-adaptive.md)) | Deprecated `WillPopScope`; default `deferToChild` dead padding hitboxes; phone-only hardcoded widths on desktop/tablet |
| Async & thin OS hooks | Repository pattern owning Rust FFI / HTTP / thin OS-only `MethodChannel` hooks (biometrics, push, OS intents); cancel timers/streams in `dispose()`; check `context.mounted` after `await` | Direct FFI/HTTP/DB calls inside `Widget.build()` or `State` methods |
| Non-Play-Store OTA | 2-flavor split (`beta`/`internal` vs `play` + CI `aapt2` guard); FCM data push (`type=app_update`) + `WorkManager` fallback -> 1-tap notification auto-downloads pinned `version.json`, verifies SHA-256, launches `PackageInstaller.Session` (optional Wi-Fi pre-download) | Putting `REQUEST_INSTALL_PACKAGES` or OTA code in `play`; trusting APK URLs inside push payloads |

## 2. Build Cache & Commenting Rules
- **Preserve caches**: Keep `PUB_CACHE`, `.dart_tool/`, `build/`, `android/.gradle/`, and Rust `target/` (`RUSTC_WRAPPER=sccache`) warm; **NEVER** run `flutter clean` or `cargo clean` routinely.
- **Comments**: Use `///` dartdoc summaries on public widgets/controllers explaining *when* to use them; add `// 1.` stage landmarks in >40-line async workflows and `// Why:` notes on FFI/platform quirks.

## 3. Verification Gate
```bash
flutter analyze && flutter test
# Rust core crate: cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
# Pure Dart packages: dart analyze --fatal-infos && dart test
# When papz-mobile is installed and a dev phone/emulator is online (see `papz-mobile` skill):
# papz-mobile flutter-tree --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
