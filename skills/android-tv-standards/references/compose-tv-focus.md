# Compose for TV — Spatial D-Pad Focus, Carousels & Remote Ergonomics

Read on demand when building multi-row catalogs, sidebars, dialogs, or media players on Android TV / Google TV.

---

## 1. Carousel & Sidebar Focus Memory (`focusGroup` + `focusRestorer`)
- `LazyRow` / `LazyColumn` act as focus groups automatically when items supply stable keys (`items(list, key = { it.id })`).
- On custom non-lazy `Row`/`Column` navigation rails or button toolbars, pair `.focusGroup()` with `.focusRestorer { fallbackFocusRequester }` so navigating Down to content and pressing Up returns to the active tab rather than jumping to index `0`:
  ```kotlin
  val firstTab = remember { FocusRequester() }
  Row(
      modifier = Modifier
          .focusGroup()
          .focusRestorer { firstTab }
  ) { ... }
  ```
- Direct entry focus on composite cards using `Modifier.focusProperties { onEnter = { primaryCta.requestFocus() } }`.

## 2. Card Actions, Long-Press & Media Keys
- Prefer `androidx.tv.material3` (`StandardCardContainer`, `Surface(onClick = ...)`) for built-in 10-foot scale, glow, and pressed states (`collectIsFocusedAsState()`).
- Avoid cramming multiple tiny secondary action buttons inside a single catalog card (causes diagonal D-pad traps); trigger primary action on `DPAD_CENTER` click and open a modal options sheet on long-press (`onLongClick`).
- Hold `FLAG_KEEP_SCREEN_ON` only while video/audio is actively playing (release on pause/stop so OLED TVs enter ambient screensaver) and bind `MediaSession` so hardware Play/Pause/Fast-Forward/Rewind keys work globally.
