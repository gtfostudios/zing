# Jetpack Compose UI, Insets, Predictive Back & Touch Ergonomics

Read on demand when building or auditing Android UI screens, navigation transitions, gestures, or accessibility.

---

## 1. Android 15/16 Enforced Edge-to-Edge & Window Insets
- Call `enableEdgeToEdge()` in `ComponentActivity.onCreate()` before `setContent`.
- Pass `Scaffold` `innerPadding` down to root screen containers; never discard `innerPadding` with `@Suppress("UnusedMaterial3ScaffoldPaddingParameter")`.
- Draw scrolling lists *behind* translucent gesture bars by passing insets via `contentPadding` (never clip the outer `LazyColumn` above the nav bar):
  ```kotlin
  LazyColumn(
      contentPadding = WindowInsets.navigationBars.asPaddingValues()
  ) {
      items(rows, key = { it.id }, contentType = { it.kind }) { row -> ... }
  }
  ```
- Apply `.imePadding()` on bottom message composers / form bars so software keyboards push inputs smoothly without hiding the submit CTA.

## 2. Touch Targets, Spacing & System-Gesture Exclusion
- **Minimum interactive target**: `48x48dp` (`Modifier.minimumInteractiveComponentSize()`) with `>=8dp` spacing between adjacent targets.
- **Edge gesture collision guard**: Never place horizontal drag handles, carousels without edge padding, or small icon buttons flush against the left/right `24dp` system-back gesture zones or bottom gesture bar.
- **Button & list hierarchy**: Max `1` high-emphasis `Button` per screen/dialog; use `FilledTonalButton` for secondary actions and M3 tonal surfaces (`surface` -> `surfaceContainerLow` -> `surfaceContainerHigh`) instead of dark-on-dark borders. Set `maxLines = 1, overflow = TextOverflow.Ellipsis` on button labels to survive large font scaling (`200%` sp).

## 3. Predictive Back & Accessibility (`TalkBack`)
- Enable `android:enableOnBackInvokedCallback="true"` in `AndroidManifest.xml`.
- Prefer `Navigation-Compose` (`2.8+`) or `PredictiveBackHandler` for custom sheet/drawer dismissals so swipe-back previews animate smoothly; avoid unconditional `BackHandler(enabled = true)` when no modal/dirty state is active.
- Group composite rows (avatar + title + subtitle + trailing switch) with `Modifier.semantics(mergeDescendants = true)` and `Role.Switch` / `Role.Button` so TalkBack announces one coherent item instead of four disconnected fragments.
