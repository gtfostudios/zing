---
name: flutter-dart-standards
description: >-
  Default Flutter 3.x + Rust core mobile/cross-platform standard (`dart:ffi` JSON-envelope,
  Mobile Dark Zinc UI, sealed Dart 3, central-first). Trigger for new mobile or Flutter/Dart apps;
  skip native-only Kotlin/web/PHP.
---

# `flutter-dart-standards` — Default Flutter 3.x + Rust Core Mobile Standard

**BLUF**: Default to **Flutter 3.x + Rust core** for mobile/cross-platform apps via typed C-ABI `dart:ffi` + persistent `Isolate` JSON-envelope (prefer over `flutter_rust_bridge` unless streaming binary codegen is required). Centralize shared UI, OS hooks, and Rust primitives by default, render **Mobile Dark Zinc** (`sealed` Dart 3 + `const` widgets), preserve caches, and gate with `flutter analyze`, `cargo clippy`, and `papz-mobile`.

## 1. Architecture & Performance Matrix (`IF / THEN`)

| Layer / Surface | Standard Practice | Avoid |
| :--- | :--- | :--- |
| New mobile apps (default) | **Flutter 3.x UI + centralized Rust core** (panic-guarded C-ABI `cdylib` via `dart:ffi` + persistent `Isolate` JSON-envelope; `flutter_rust_bridge` only for streaming binary codegen) across Android/iOS/desktop | Separate native apps (Kotlin + Swift); duplicating crypto, protocol, or storage logic |
| Shared Mobile Core (Central-First) | Route Dark Zinc UI, hardware keystore/biometrics/mDNS hooks, OTA + `dart:ffi` bridge, LAN discovery, and FFI envelopes into central packages/crates; auto-sync reusable app helpers back unless explicitly opted out | Duplicating themes, vaults, mDNS/LAN scanners, or FFI glue per app; weak `SharedPreferences` crypto |
| Rust <-> Dart FFI core | `#![forbid(unsafe_code)]` core + panic-guarded C-ABI boundary; run off UI isolate (persistent `Isolate` / `Isolate.run` / `flutter_rust_bridge` async); keep `ephemeral/` untracked | Blocking UI isolate on sync FFI/disk I/O; panics unwinding across FFI; `MethodChannel` for portable logic |
| Visual system (default) | **Mobile Dark Zinc** OLED ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` cards, `#2563EB` primary/switches, non-wrapping `>=46dp` CTAs | Nested cards; blue-slate tints; brown/yellow/amber accents; wrapping CTA labels |
| State & widget tree | `sealed class` + exhaustive `switch`; `const` widgets; `ListView.builder` / `SliverList` w/ `ValueKey(item.id)`; granular `MediaQuery.sizeOf` / `viewPaddingOf` / `viewInsetsOf` + `SafeArea` | Boolean flag soup (`isLoading` + `hasError` + `data != null`); `MediaQuery.of(context)` storms; eager `.map().toList()`; fixed heights clipping `TextScaler` |
| Navigation & adaptive UI | `PopScope` (`onPopInvokedWithResult`, `canPop` true unless dirty); `GestureDetector(behavior: HitTestBehavior.opaque)`; `>=48x48` targets + `Semantics`; `<600px` `NavigationBar` -> `>=600px` `NavigationRail` ([references/ui-gestures-and-adaptive.md](references/ui-gestures-and-adaptive.md)) | Deprecated `WillPopScope`; default `deferToChild` dead hitboxes; phone-only hardcoded widths |
| Async & thin OS hooks | Repository owning Rust FFI / HTTP / thin OS-only `MethodChannel` hooks (biometrics, push, intents); cancel timers/streams in `dispose()`; check `context.mounted` after `await` | Direct FFI/HTTP/DB calls in `Widget.build()` or `State` |
| Non-Play-Store OTA | 2-flavor split (`beta`/`internal` vs `play` + CI `aapt2` guard); FCM data push (`type=app_update`) + `WorkManager` fallback -> tap downloads pinned `version.json`, verifies SHA-256, runs `PackageInstaller.Session` (optional Wi-Fi pre-download) | `REQUEST_INSTALL_PACKAGES` or OTA in `play`; trusting APK URLs in push payloads |

## 2. Build Cache & Commenting Rules
- **Preserve caches**: Keep `PUB_CACHE`, `.dart_tool/`, `build/`, `android/.gradle/`, and Rust `target/` (`RUSTC_WRAPPER=sccache`) warm; **NEVER** run `flutter clean` or `cargo clean` routinely.
- **Comments**: `///` dartdoc on public widgets/controllers (*when* to use); `// 1.` landmarks in >40-line async flows; `// Why:` notes on FFI/platform quirks.

## 3. Verification Gate
```bash
flutter analyze && flutter test
# Rust core crate: cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
# Pure Dart packages: dart analyze --fatal-infos && dart test
# When papz-mobile is installed and a dev phone/emulator is online (see `papz-mobile` skill):
# papz-mobile flutter-tree --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
