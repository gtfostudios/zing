---
name: flutter-dart-standards
description: >-
  Opt-in Flutter 3.x + Rust cross-platform UI (iOS/Web/Desktop; dart:ffi JSON-envelope, Dark Zinc,
  Dart 3). Trigger ONLY for multi-OS or existing Flutter apps; Android-first defaults to
  android-kotlin-standards.
---

# `flutter-dart-standards` — Opt-In Cross-Platform Flutter 3.x + Rust Standard

**BLUF**: **Opt-in cross-platform UI only** (iOS, Web, Desktop, or existing Flutter repos) — **Android-first apps default to `android-kotlin-standards`** (Compose + Kotlin + Rust JNI). Pair Flutter 3.x with a Rust core via typed `dart:ffi` + persistent `Isolate` JSON-envelope (over `flutter_rust_bridge` unless streaming binary codegen is needed), **Mobile Dark Zinc** (`sealed` Dart 3 + `const`), Adaptive Icons, and warm caches.

## 1. Architecture & Performance Matrix (`IF / THEN`)

| Layer / Surface | Standard Practice | Avoid |
| :--- | :--- | :--- |
| Cross-platform (opt-in) | **Flutter 3.x + Rust core** (`cdylib` via `dart:ffi` + persistent `Isolate` JSON-envelope; `flutter_rust_bridge` only for streaming codegen) for iOS/Web/Desktop or existing Flutter apps; Android-first uses `android-kotlin-standards` | Flutter by default for Android-only apps; duplicating crypto/protocol/storage |
| Shared Core (Central-First) | Centralize Dark Zinc UI, keystore/biometrics/mDNS, OTA + `dart:ffi` bridge, LAN discovery, and FFI envelopes; sync reusable helpers back unless opted out | Duplicating themes, vaults, mDNS scanners, or FFI glue; weak `SharedPreferences` crypto |
| Rust <-> Dart FFI | `#![forbid(unsafe_code)]` core + panic-guarded C-ABI off UI isolate (`Isolate`/`Isolate.run`); 16KB ELF (`-C link-arg=-Wl,-z,max-page-size=16384`) on Android; `ephemeral/` untracked | Sync FFI/I/O on UI isolate; panics across FFI; `MethodChannel` for portable logic |
| Visual system | **Mobile Dark Zinc** OLED ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` cards, `#2563EB` primary/switches, `>=46dp` single-line CTAs, **Section 5 Comfortable Compact Density** | Nested cards; drop shadows; blue-slate tints; brown/yellow/amber; wrapping CTAs; `80dp` nav; stacked badges |
| App Icons | Adaptive Icon (`mipmap-anydpi-v26/ic_launcher{,_round}.xml` + `<monochrome>`) + transparent fg (Nano Banana 3, `66–72dp` safe circle) + full-bleed bg + legacy/Play/iOS ([references/app-icon-framework.md](references/app-icon-framework.md)) | Default Flutter icon; `ic_launcher_vector.xml` placeholders; legacy PNGs only |
| State & widget tree | `sealed class` + exhaustive `switch`; `const` widgets; `ListView.builder`/`SliverList` w/ `ValueKey(item.id)`; `MediaQuery.sizeOf`/`viewPaddingOf`/`viewInsetsOf` + `SafeArea` | Flag soup (`isLoading`+`hasError`); `MediaQuery.of(context)` storms; `.map().toList()`; fixed heights clipping `TextScaler` |
| Navigation & adaptive | `PopScope` (`onPopInvokedWithResult`, `canPop` true unless dirty); `GestureDetector(behavior: HitTestBehavior.opaque)`; `>=48x48` + `Semantics`; `<600px` `NavigationBar` -> `>=600px` `NavigationRail` ([references/ui-gestures-and-adaptive.md](references/ui-gestures-and-adaptive.md)) | `WillPopScope`; `deferToChild` dead hitboxes; phone-only widths |
| Async & OS hooks | Repository owning FFI/HTTP/thin `MethodChannel` (biometrics, push, intents); cancel timers/streams in `dispose()`; check `context.mounted` after `await` | Direct FFI/HTTP/DB in `Widget.build()` or `State` |
| Non-Play OTA | 2-flavor (`beta`/`internal` vs `play` + `aapt2` guard); FCM (`type=app_update`) + `WorkManager` -> pinned `version.json`, SHA-256 verify, `PackageInstaller.Session` | `REQUEST_INSTALL_PACKAGES` or OTA in `play`; trusting push APK URLs |

## 2. Build Cache & Commenting Rules
- **Preserve caches**: Keep `PUB_CACHE`, `.dart_tool/`, `build/`, `android/.gradle/`, and `target/` (`RUSTC_WRAPPER=sccache`) warm; **NEVER** run `flutter clean` or `cargo clean` routinely.
- **Comments**: `///` dartdoc on public APIs (*when* to use); `// 1.` landmarks in >40L async flows; `// Why:` on FFI/platform quirks.

## 3. Verification Gate
```bash
flutter analyze && flutter test
# Rust: cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
# Dart: dart analyze --fatal-infos && dart test
# Icons: verify @mipmap/ic_launcher{,_round} in AndroidManifest.xml + <monochrome> in mipmap-anydpi-v26/
# Device (`papz-mobile`): papz-mobile apk-audit <apk> --ai && papz-mobile flutter-tree --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
