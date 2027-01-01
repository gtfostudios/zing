---
name: flutter-dart-standards
description: >-
  Default Flutter 3.x + Rust core mobile/cross-platform standard (`dart:ffi` JSON-envelope,
  Mobile Dark Zinc UI, sealed Dart 3, central-first). Trigger for new mobile or Flutter/Dart apps;
  skip native-only Kotlin/web/PHP.
---

# `flutter-dart-standards` — Default Flutter 3.x + Rust Core Mobile Standard

**BLUF**: Default to **Flutter 3.x + Rust core** via typed C-ABI `dart:ffi` + persistent `Isolate` JSON-envelope (over `flutter_rust_bridge` unless streaming binary codegen is needed). Centralize shared UI/OS/Rust primitives, render **Mobile Dark Zinc** (`sealed` Dart 3 + `const`), ship Adaptive Icons, preserve caches, and gate with `flutter analyze`, `cargo clippy`, and `papz-mobile`.

## 1. Architecture & Performance Matrix (`IF / THEN`)

| Layer / Surface | Standard Practice | Avoid |
| :--- | :--- | :--- |
| New mobile apps (default) | **Flutter 3.x + centralized Rust core** (`cdylib` via `dart:ffi` + persistent `Isolate` JSON-envelope; `flutter_rust_bridge` only for streaming binary codegen) across Android/iOS/desktop | Separate Kotlin + Swift apps; duplicating crypto, protocol, or storage |
| Shared Mobile Core (Central-First) | Centralize Dark Zinc UI, keystore/biometrics/mDNS, OTA + `dart:ffi` bridge, LAN discovery, and FFI envelopes; auto-sync reusable helpers back unless opted out | Duplicating themes, vaults, mDNS/LAN scanners, or FFI glue; weak `SharedPreferences` crypto |
| Rust <-> Dart FFI core | `#![forbid(unsafe_code)]` core + panic-guarded C-ABI off UI isolate (`Isolate` / `Isolate.run` / `flutter_rust_bridge` async); keep `ephemeral/` untracked | Sync FFI/disk I/O on UI isolate; panics across FFI; `MethodChannel` for portable logic |
| Visual system (default) | **Mobile Dark Zinc** OLED ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` cards, `#2563EB` primary/switches, non-wrapping `>=46dp` CTAs, **Section 5 Comfortable Compact Density** | Nested cards; blue-slate tints; brown/yellow/amber accents; wrapping CTAs; `80dp` nav; stacked badges |
| App Icons & Logos | Adaptive Icon (`mipmap-anydpi-v26/ic_launcher{,_round}.xml` + `<monochrome>`) + transparent foreground (Nano Banana 3 cutout, `66–72dp` safe circle) + full-bleed bg + legacy/Play/iOS ([references/app-icon-framework.md](references/app-icon-framework.md)) | Default Flutter icon; bare `ic_launcher_vector.xml` placeholders; legacy PNGs only |
| State & widget tree | `sealed class` + exhaustive `switch`; `const` widgets; `ListView.builder` / `SliverList` w/ `ValueKey(item.id)`; `MediaQuery.sizeOf` / `viewPaddingOf` / `viewInsetsOf` + `SafeArea` | Flag soup (`isLoading` + `hasError` + `data != null`); `MediaQuery.of(context)` storms; `.map().toList()`; fixed heights clipping `TextScaler` |
| Navigation & adaptive UI | `PopScope` (`onPopInvokedWithResult`, `canPop` true unless dirty); `GestureDetector(behavior: HitTestBehavior.opaque)`; `>=48x48` + `Semantics`; `<600px` `NavigationBar` -> `>=600px` `NavigationRail` ([references/ui-gestures-and-adaptive.md](references/ui-gestures-and-adaptive.md)) | `WillPopScope`; `deferToChild` dead hitboxes; phone-only widths |
| Async & thin OS hooks | Repository owning FFI / HTTP / thin OS `MethodChannel` (biometrics, push, intents); cancel timers/streams in `dispose()`; check `context.mounted` after `await` | Direct FFI/HTTP/DB in `Widget.build()` or `State` |
| Non-Play-Store OTA | 2-flavor (`beta`/`internal` vs `play` + CI `aapt2` guard); FCM (`type=app_update`) + `WorkManager` fallback -> tap downloads pinned `version.json`, verifies SHA-256, runs `PackageInstaller.Session` (Wi-Fi pre-download) | `REQUEST_INSTALL_PACKAGES` or OTA in `play`; trusting push APK URLs |

## 2. Build Cache & Commenting Rules
- **Preserve caches**: Keep `PUB_CACHE`, `.dart_tool/`, `build/`, `android/.gradle/`, and `target/` (`RUSTC_WRAPPER=sccache`) warm; **NEVER** run `flutter clean` or `cargo clean` routinely.
- **Comments**: `///` dartdoc on public APIs (*when* to use); `// 1.` landmarks in >40L async flows; `// Why:` on FFI/platform quirks.

## 3. Verification Gate
```bash
flutter analyze && flutter test
# Rust: cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
# Dart: dart analyze --fatal-infos && dart test
# Icons: verify @mipmap/ic_launcher{,_round} in AndroidManifest.xml + <monochrome> in mipmap-anydpi-v26/
# Device (`papz-mobile` skill): papz-mobile flutter-tree --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
