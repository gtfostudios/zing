---
name: android-tv-standards
description: >-
  10-foot UI, D-pad focus, Leanback manifest/banner, overscan, and typography standards for Android TV / Google TV.
  Trigger ONLY for Android TV / Google TV UI, Leanback, or D-pad work; never load for phone-only or web tasks.
---

# `android-tv-standards` — Android TV & Google TV (10-Foot UI & D-Pad)

**BLUF**: Design every TV screen for 10-foot viewing and 100% D-pad/remote operation: explicit Leanback manifest + `320x180` banner, high-contrast focus indicators, deterministic focus restoration, and zero touch-only traps.

## 1. Manifest & Hardware Compatibility (Mandatory)
- Declare `<uses-feature android:name="android.software.leanback" android:required="false" />` (`true` for TV-only APKs) and `<uses-feature android:name="android.hardware.touchscreen" android:required="false" />` (alongside `camera`, `location`, `telephony`, `microphone` `required="false"` if referenced).
- Provide an `xhdpi` `320x180dp` `android:banner="@drawable/tv_banner"` on `<application>` (or `<activity>`) and a `android.intent.category.LEANBACK_LAUNCHER` intent filter.

## 2. D-Pad Focus & 10-Foot Layout Rules (`ALWAYS / NEVER`)
- **ALWAYS** render an unmistakable focus state on every interactive element (≥2–3dp high-contrast focus border + subtle scale/surface lift via `androidx.tv.material3` or `onFocusChanged`) visible from 3 meters away.
- **ALWAYS** supply stable keys (`key = { it.id }`) on `LazyRow`/`LazyColumn` rows, pair `.focusGroup().focusRestorer { fallback }` on custom nav rails/toolbars so returning to a row restores the last focused item, and restore focus to the triggering element when closing dialogs/drawers (see [references/compose-tv-focus.md](references/compose-tv-focus.md)).
- **ALWAYS** respect TV overscan-safe padding (`48dp` horizontal, `27dp` vertical) and a **`14sp` typography minimum** (`16sp`–`18sp` body, `24sp`+ section headers, max 2–3 concise lines).
- **ALWAYS** handle hardware remote keys cleanly (`KEYCODE_DPAD_*`, `KEYCODE_DPAD_CENTER`/`ENTER`, long-press context menus, `KEYCODE_BACK`, `KEYCODE_MEDIA_PLAY_PAUSE` via `MediaSession`) and release `FLAG_KEEP_SCREEN_ON` on pause so OLED screensavers engage.
- **NEVER** ship swipe-only actions, hover-only tooltips, multi-button card interiors that trap directional D-pad focus, small icon-only targets without clear focus rings, or `WebView`/scrollable text traps.

## 3. Verification Gate
- Test complete screen traversal on an Android TV emulator or physical TV via `adb shell input keyevent` (`19` Up, `20` Down, `21` Left, `22` Right, `23` Center, `4` Back) confirming zero dead-end focus traps.
