---
name: android-kotlin-standards
description: >-
  Native Android Kotlin, Compose, Dark Zinc UI, StateFlow, Gradle, and JNI. Trigger ONLY for
  existing Kotlin apps or Android-only OS surfaces; new mobile apps default to
  `flutter-dart-standards` (Flutter + Rust).
---

# `android-kotlin-standards` — Native Android (Kotlin & Jetpack Compose)

**BLUF**: **New mobile apps default to Flutter + Rust (`flutter-dart-standards`)** to avoid maintaining duplicate native codebases. Use native Kotlin/Jetpack Compose only for existing Kotlin repos or Android-only OS surfaces (Android Auto, Android TV, deep `ForegroundService`/StrongBox daemons), using **Mobile Dark Zinc** UI, `StateFlow` ViewModels, cached Gradle KTS builds, panic-guarded Rust/C++ JNI, and verified release signing.

## 1. Architecture, UI & Gesture Matrix (`IF / THEN`)

| Concern | Required Android Standard | Forbidden |
| :--- | :--- | :--- |
| New mobile app (default) | Scaffold in **Flutter + Rust (`flutter-dart-standards`)** for one shared UI + Rust core across platforms; use Kotlin/Compose only for existing Kotlin repos or Android-only OS surfaces | Starting a greenfield cross-platform mobile app as separate native Kotlin + Swift codebases |
| UI & state | Stateless `@Composable` hoisting events (`onAction`) up and collecting `StateFlow` via `collectAsStateWithLifecycle()`; stable `LazyColumn` `key = { it.id }` + `contentType` | Passing `ViewModel` or `Context` into leaf composables; `GlobalScope` coroutines; unkeyed dynamic lists |
| Visual system (default) | **Mobile Dark Zinc** OLED standard ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` grouped cards + `1dp` `#242428` borders, `#1F1F23` inset dividers, `#2563EB`/`#3B82F6` primary & switches, `#4ADE80` status dots, `#DC2626` destructive only, non-wrapping `>=46dp` buttons | Nested cards inside cards; blue-slate canvas tints; brown/yellow/amber accents; wrapping action button text |
| Edge-to-edge, insets & predictive back (SDK 35+) | `enableEdgeToEdge()` in `onCreate()`, `Scaffold` `innerPadding`, `WindowInsets.safeDrawing` / `.imePadding()`, `LazyColumn(contentPadding = WindowInsets.navigationBars.asPaddingValues())`, `android:enableOnBackInvokedCallback="true"` (see [references/compose-ui-gestures-insets.md](references/compose-ui-gestures-insets.md)) | Hardcoded status/nav bar heights; clipping lists above translucent nav bars; unconditional `BackHandler(true)` breaking predictive-back swipe previews |
| Touch targets, gestures & a11y | `>=48x48dp` interactive bounds (`Modifier.minimumInteractiveComponentSize()`, `>=8dp` target gap); keep horizontal drag targets clear of left/right system-back gesture edges; `semantics(mergeDescendants = true)` on composite rows | Sub-`48dp` unpadded icon taps; buttons flush under bottom gesture bar; missing `contentDescription` on actionable icons |
| Background / network / DB | `viewModelScope` + `Dispatchers.IO` repositories; Room (`WAL` + explicit `Migration(a,b)`); WorkManager / ForegroundService for deferrable or ongoing work | Main-thread disk/network I/O or `fallbackToDestructiveMigration()` in production |
| Native Rust / C++ JNI (`jniLibs`) | Load `.so` once in singleton initializer; keep JNI methods non-blocking on UI thread; match ABI filters (`arm64-v8a`, `armeabi-v7a`, `x86_64`) | Uncaught native panics/exceptions crossing JNI boundary |
| TV or Car surfaces detected | Also load `android-tv-standards` (`leanback`) or `android-auto-standards` (`MediaLibraryService` / `CarAppService`) | Using touch-only gestures on TV or unconstrained layouts in Car UI |

## 2. Day-1 Gradle Build Cache & Signing Safety
- **Gradle cache**: Set `org.gradle.caching=true`, `org.gradle.parallel=true`, and tuned `org.gradle.jvmargs` in `gradle.properties`; pass `--build-cache --daemon` and **NEVER** run `./gradlew clean` routinely.
- **Signing & secrets**: Keep `*.jks` keystores and `keystore.properties` outside git and out of remote build syncs; verify release APKs with `apksigner verify --print-certs` so OTA updates never hit signature mismatches.
- **Comments**: Document Android API-level workarounds (`// API 34+ foreground service type requirement`) and `// 1.` landmarks in >40-line coroutine flows.

## 3. Verification Gate
```bash
./gradlew assembleDebug lintDebug testDebugUnitTest --build-cache
# When papz-mobile is installed and a dev phone/emulator is online (see `papz-mobile` skill):
# papz-mobile install <apk> --grant-permissions --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
