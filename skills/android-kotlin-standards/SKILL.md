---
name: android-kotlin-standards
description: >-
  Default Android standard: Jetpack Compose, Kotlin, Rust JNI (16KB ELF), Mobile Dark Zinc UI,
  Adaptive Icons, StateFlow, Gradle. Trigger for Android apps; skip opt-in Flutter/web/PHP.
---

# `android-kotlin-standards` — Default Android (Jetpack Compose, Kotlin & Rust JNI)

**BLUF**: Default Android stack is **Jetpack Compose + Kotlin + Rust JNI** (thin `jni` JSON-envelope + `ByteArray` bridge on `Dispatchers.IO`, Android 15/16/17 16KB ELF alignment), **Mobile Dark Zinc** (**Section 5 Comfortable Compact**), monochrome Adaptive Icons, `StateFlow`, cached Gradle KTS, verified signing. Use `flutter-dart-standards` ONLY for opt-in cross-platform UI (iOS/Web/Desktop).

## 1. Architecture, UI & Gesture Matrix (`IF / THEN`)

| Concern | Required Android Standard | Forbidden |
| :--- | :--- | :--- |
| Default stack | **Jetpack Compose + Kotlin + Rust JNI** (phones, tablets, TV, Auto); `flutter-dart-standards` only for opt-in iOS/Web/Desktop UI | Defaulting Android apps to Flutter; duplicating Rust core logic in Kotlin |
| Rust JNI (`jniLibs`) | Singleton `.so`; thin `jni` crate `invoke(op, json)` + raw `ByteArray` `invokeBytes(op, bytes)`, single `std::panic::catch_unwind` barrier, Kotlin `GtfoRustBridge` strictly on `Dispatchers.IO` + cancel forwarding; Android 15/16/17 Play 16KB ELF (`-C link-arg=-Wl,-z,max-page-size=16384`) for `arm64-v8a`/`armeabi-v7a`/`x86_64` | Native panics crossing JNI; Main-thread JNI; 4KB-only `.so` failing 16KB checks |
| UI & state | Stateless `@Composable` hoisting `onAction`; `collectAsStateWithLifecycle()` on `StateFlow`; `LazyColumn` `key = { it.id }` + `contentType` | Passing `ViewModel`/`Context` into leaf composables; `GlobalScope`; unkeyed lists |
| Visual system | **Mobile Dark Zinc** OLED ([references/mobile-dark-zinc-ui.md](references/mobile-dark-zinc-ui.md)): `#000000` canvas, `#121214` `20dp` cards, `#2563EB` primary/switches, `>=46dp` single-line CTAs, **Section 5 Comfortable Compact Density** | Nested cards; drop shadows; blue-slate tints; brown/yellow/amber; wrapping CTAs; `80dp` nav; stacked badges |
| App Icons | Adaptive Icon (`mipmap-anydpi-v26/ic_launcher{,_round}.xml` + `<monochrome>`) + transparent fg (Nano Banana 3 cutout, `66–72dp` safe circle) + full-bleed bg + legacy/Play/Auto/TV ([references/app-icon-framework.md](references/app-icon-framework.md)) | `ic_launcher_vector.xml` placeholders; legacy PNGs without Adaptive XML |
| Edge-to-edge & back | `enableEdgeToEdge()`, `Scaffold` `innerPadding`, `WindowInsets.safeDrawing`/`.imePadding()`, `android:enableOnBackInvokedCallback="true"` ([references/compose-ui-gestures-insets.md](references/compose-ui-gestures-insets.md)) | Hardcoded bar heights; nav-bar clipping; unconditional `BackHandler(true)` |
| Touch & a11y | `>=48x48dp` (`minimumInteractiveComponentSize()`, `>=8dp` gap); clear horizontal drags from back edges; `semantics(mergeDescendants = true)` | Sub-`48dp` icons; gesture-bar overlap; missing `contentDescription` |
| Background & DB | `viewModelScope` + `Dispatchers.IO`; encrypted embedded DB or Room (`WAL` + explicit `Migration(a,b)`); WorkManager / ForegroundService | Main-thread I/O; `fallbackToDestructiveMigration()` in prod |
| Non-Play OTA | 2-flavor (`beta`/`internal` vs `play` + `aapt2` guard); FCM (`type=app_update`) + `WorkManager` -> pinned `version.json`, SHA-256 verify, `PackageInstaller.Session` | `REQUEST_INSTALL_PACKAGES` or OTA in `play`; trusting push APK URLs |
| TV / Car | Also load `android-tv-standards` (`leanback`) or `android-auto-standards` (`MediaLibraryService` / `CarAppService`) | Touch-only TV gestures; unconstrained Car UI |

## 2. Build Cache, Signing & Comments
- **Caches**: Set `org.gradle.caching=true`, `org.gradle.parallel=true`, `org.gradle.jvmargs`; pass `--build-cache --daemon`, keep `target/` (`RUSTC_WRAPPER=sccache`) warm; **NEVER** run `./gradlew clean` or `cargo clean` routinely.
- **Signing & comments**: Keep `*.jks`/`keystore.properties` out of git; verify via `apksigner verify --print-certs`; add `// SAFETY:` on JNI boundaries and `// 1.` landmarks in >40L flows.

## 3. Verification Gate
```bash
./gradlew assembleDebug lintDebug testDebugUnitTest --build-cache
# 16KB ELF (Play 15/16/17): papz-mobile apk-audit <apk> --ai && readelf -l app/src/main/jniLibs/arm64-v8a/lib*.so | grep -E "LOAD|Align"
# Icons: verify @mipmap/ic_launcher{,_round} in AndroidManifest.xml + <monochrome> in mipmap-anydpi-v26/
# Device (`papz-mobile`): papz-mobile install <apk> --grant-permissions --ai && papz-mobile shot -o /tmp/verify.webp --ai && papz-mobile audit --ai
```
