---
name: flutter-dart-standards
description: >-
  Flutter 3.x & Dart 3 sealed classes, const widgets, state separation, CMake plugins, and build caches.
  Trigger ONLY when writing or building Flutter/Dart (`pubspec.yaml`, `.dart`); skip for native Kotlin/web.
---

# `flutter-dart-standards` — Flutter 3.x & Sound Dart 3 Engineering

**BLUF**: Use Dart 3 sound null-safety, `sealed` state hierarchies + exhaustive `switch`, `const` widget constructors, clean UI/controller/repository separation, warm `PUB_CACHE`/Gradle caches, and zero-issue `flutter analyze`.

## 1. Architecture & Performance Matrix (`IF / THEN`)

| Layer / Surface | Standard Practice | Avoid |
| :--- | :--- | :--- |
| State modeling | `sealed class` states + exhaustive `switch` expressions; immutable view models | Boolean flag soup (`isLoading` + `hasError` + `data != null`) |
| Widget tree & insets | `const` constructors; small extracted widgets; `ListView.builder` / `SliverList` with `ValueKey(item.id)`; granular `MediaQuery.sizeOf` / `viewPaddingOf` / `viewInsetsOf` + `SafeArea` | `MediaQuery.of(context)` full-screen keyboard rebuild storms; eager `.map().toList()` on large lists; fixed-height text boxes clipping `TextScaler` |
| Navigation, gestures & adaptive UI | `PopScope` (`onPopInvokedWithResult`, `canPop` true unless dirty); `GestureDetector(behavior: HitTestBehavior.opaque)`; `>=48x48` touch targets + `Semantics`; responsive `<600px` `NavigationBar` -> `>=600px` `NavigationRail` (see [references/ui-gestures-and-adaptive.md](references/ui-gestures-and-adaptive.md)); default dark mobile surfaces follow **Mobile Dark Zinc** (`#000000` canvas, `#121214` `20dp` grouped cards + `1dp` `#242428` borders, `#2563EB`/`#3B82F6` primary, zero nested cards or brown/yellow; see [references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)) | Deprecated `WillPopScope`; default `deferToChild` dead padding hitboxes; phone-only hardcoded widths on desktop/tablet; nested cards or wrapping CTA labels |
| Async & repositories | Repository pattern owning HTTP/SQLite/platform channels; cancel timers/streams in `dispose()`; check `context.mounted` after `await` | Direct HTTP/DB calls inside `Widget.build()` or `State` methods |
| Desktop / native plugins (`linux/`, `windows/`, `android/`) | Keep generated `ephemeral/` untracked; isolate FFI (`dart:ffi`) / `MethodChannel` calls behind typed Dart wrappers | Blocking the UI isolate with synchronous FFI or disk I/O (use `Isolate.run`) |

## 2. Build Cache & Commenting Rules
- **Preserve caches**: Keep `PUB_CACHE`, `.dart_tool/`, `build/`, and `android/.gradle/` warm; **NEVER** run `flutter clean` routinely.
- **Comments**: Use `///` dartdoc summaries on public widgets/controllers explaining *when* to use them; add `// 1.` stage landmarks in >40-line async workflows and `// Why:` notes on platform-specific quirks.

## 3. Verification Gate
```bash
flutter analyze && flutter test
# Pure Dart packages: dart analyze --fatal-infos && dart test
# When papz-mobile is installed and a dev phone/emulator is online (see `papz-mobile` skill):
# papz-mobile flutter-tree --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
