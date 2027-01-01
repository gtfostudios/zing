---
name: android-kotlin-standards
description: >-
  Native Android Kotlin, Compose, Dark Zinc UI, StateFlow, Gradle, and JNI. Trigger ONLY for
  existing Kotlin apps or Android-only OS surfaces; new mobile apps default to
  `flutter-dart-standards` (Flutter + Rust).
---

# `android-kotlin-standards` — Native Android (Kotlin & Jetpack Compose)

**BLUF**: **New mobile apps default to Flutter + Rust (`flutter-dart-standards`)**. Use native Kotlin/Compose only for existing Kotlin repos or Android-only OS surfaces (Auto, TV, `ForegroundService`/StrongBox daemons), using **Mobile Dark Zinc** UI, Adaptive Icons, `StateFlow` ViewModels, cached Gradle KTS, panic-guarded JNI, and verified release signing.

## 1. Architecture, UI & Gesture Matrix (`IF / THEN`)

| Concern | Required Android Standard | Forbidden |
| :--- | :--- | :--- |
| New mobile app (default) | **Flutter + Rust (`flutter-dart-standards`)** for shared UI + Rust core; Kotlin/Compose only for existing repos or Android-only OS surfaces | Greenfield cross-platform apps as separate Kotlin + Swift codebases |
| UI & state | Stateless `@Composable` hoisting `onAction` + collecting `StateFlow` via `collectAsStateWithLifecycle()`; stable `LazyColumn` `key = { it.id }` + `contentType` | Passing `ViewModel`/`Context` into leaf composables; `GlobalScope`; unkeyed dynamic lists |
| Visual system (default) | **Mobile Dark Zinc** OLED ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` cards, `#2563EB` primary/switches, non-wrapping `>=46dp` CTAs, **Section 5 Comfortable Compact Density** | Nested cards; blue-slate tints; brown/yellow/amber accents; wrapping CTA labels; `80dp` nav; stacked badges |
| App Icons & Logos | Adaptive Icon (`mipmap-anydpi-v26/ic_launcher{,_round}.xml` + `<monochrome>`) + transparent foreground (Nano Banana 3 cutout, `66–72dp` safe circle) + full-bleed bg + legacy/Play/Auto/TV packs ([references/app-icon-framework.md](references/app-icon-framework.md)) | Bare `ic_launcher_vector.xml` placeholders; legacy PNGs without Adaptive XML |
| Edge-to-edge & back (SDK 35+) | `enableEdgeToEdge()`, `Scaffold` `innerPadding`, `WindowInsets.safeDrawing` / `.imePadding()`, `android:enableOnBackInvokedCallback="true"` ([references/compose-ui-gestures-insets.md](references/compose-ui-gestures-insets.md)) | Hardcoded bar heights; nav-bar clipping; unconditional `BackHandler(true)` |
| Touch, gestures & a11y | `>=48x48dp` bounds (`minimumInteractiveComponentSize()`, `>=8dp` gap); keep horizontal drags clear of back edges; `semantics(mergeDescendants = true)` | Sub-`48dp` icons; buttons under gesture bar; missing `contentDescription` |
| Background / net / DB | `viewModelScope` + `Dispatchers.IO`; Room (`WAL` + explicit `Migration(a,b)`); WorkManager / ForegroundService | Main-thread disk/net I/O or `fallbackToDestructiveMigration()` in prod |
| Native Rust / C++ JNI (`jniLibs`) | Load `.so` once in singleton; keep JNI off UI thread; match ABIs (`arm64-v8a`, `armeabi-v7a`, `x86_64`) | Uncaught native panics/exceptions crossing JNI |
| Non-Play-Store OTA | 2-flavor (`beta`/`internal` vs `play` + CI `aapt2` guard); FCM (`type=app_update`) + `WorkManager` fallback -> tap downloads pinned `version.json`, verifies SHA-256, runs `PackageInstaller.Session` (optional Wi-Fi pre-download) | `REQUEST_INSTALL_PACKAGES` or OTA in `play`; trusting push APK URLs |
| TV or Car surfaces | Also load `android-tv-standards` (`leanback`) or `android-auto-standards` (`MediaLibraryService` / `CarAppService`) | Touch-only TV gestures; unconstrained Car UI |

## 2. Day-1 Gradle Build Cache & Signing Safety
- **Gradle cache**: Set `org.gradle.caching=true`, `org.gradle.parallel=true`, tuned `org.gradle.jvmargs` in `gradle.properties`; pass `--build-cache --daemon` and **NEVER** run `./gradlew clean` routinely.
- **Signing & secrets**: Keep `*.jks` and `keystore.properties` out of git and remote build syncs; verify APKs with `apksigner verify --print-certs`.
- **Comments**: Document API workarounds (`// API 34+ foreground service type requirement`) and `// 1.` landmarks in >40-line coroutine flows.

## 3. Verification Gate
```bash
./gradlew assembleDebug lintDebug testDebugUnitTest --build-cache
# Icons: verify @mipmap/ic_launcher{,_round} in AndroidManifest.xml + <monochrome> in mipmap-anydpi-v26/
# Live device/emulator (see `papz-mobile` skill): papz-mobile install <apk> --grant-permissions --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
