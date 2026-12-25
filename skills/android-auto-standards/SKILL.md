---
name: android-auto-standards
description: >-
  Android Auto Media3 MediaLibraryService, MessagingStyle notifications, Car App Library, and DHU rules.
  Trigger ONLY when editing Android Auto manifests, car services, or car templates; skip for phone-only/web work.
---

# `android-auto-standards` — Android Auto (Audio, Messaging & Car Templates)

**BLUF**: Use Google's driver-distraction-compliant car surfaces (`MediaLibraryService` for audio, `MessagingStyle` + `RemoteInput` for chat, or Car App Library templates for navigation/IoT/parking) — never project custom phone UI onto the car head unit.

## 1. Category Routing Matrix (`IF / THEN`)

| App Category | Required Android Auto Integration | Manifest Metadata |
| :--- | :--- | :--- |
| **Audio / Radio / Podcasts / Stories** | Media3 `MediaLibraryService` (`onGetLibraryRoot`, shallow ≤2–3 level browse tree, artwork URIs, `onSearch` / voice `playFromSearch` intent support, playback resumption) | `com.google.android.gms.car.application` XML (`<automotiveApp><uses name="media"/></automotiveApp>`) |
| **Chat / Messaging** | `NotificationCompat.MessagingStyle` + `Person` sender + `CarAppExtender` / `RemoteInput` Reply & Mark-as-Read `PendingIntent` (`BroadcastReceiver` updating unread state immediately) | `<automotiveApp><uses name="notification"/></automotiveApp>` |
| **IoT / Parking / Navigation / POI** | `androidx.car.app:app` `CarAppService` + `Session` + standard templates (`ListTemplate`, `GridTemplate`, `PaneTemplate`, `MessageTemplate`; query `ConstraintManager` host caps dynamically) | `androidx.car.app.CarAppService` intent filter + `<uses name="..."/>` |
| **Driving UX, gestures & Play review** | Read [references/design-for-driving.md](references/design-for-driving.md) for `CarUxRestrictions`, `>=76x76dp` AAOS targets, 1-handed map controls, and rotary dial parity | Custom non-template phone views or multi-touch-only controls |

## 2. Driver Safety, Gesture & Reliability Guardrails (`ALWAYS / NEVER`)
- **ALWAYS** enforce the **2-second glance rule** and **`<=5`-step task flow cap** (`2–3` target), gate keyboard/login/config actions behind `ParkedOnlyOnClickListener`, and support rotary knob + steering-wheel D-pad traversal alongside `>=76x76dp` touch targets.
- **ALWAYS** keep gestures strictly **one-handed** (provide single-tap `+`/`-` zoom and recenter buttons on map templates; never require two-finger pinch-to-zoom while driving).
- **ALWAYS** handle offline/tunnel drops gracefully with cached browse trees or concise `MessageTemplate` error states + 1-tap Retry, and support empty-query `MEDIA_PLAY_FROM_SEARCH` voice fallback.
- **ALWAYS** respect audio focus (`AudioAttributes` usage `USAGE_MEDIA` vs `USAGE_ASSISTANCE_NAVIGATION_GUIDANCE` ducking) and Bluetooth/head-unit hardware Next/Prev/Play/Pause keys.
- **NEVER** block `onGetChildren` / `onGetScreen` on main thread, require phone unlock while driving, render looping animations, or hardcode list caps instead of querying `ConstraintManager`.

## 3. Verification Gate
- Run `./gradlew assembleDebug lintDebug --build-cache` and verify browse/voice/reply flows in the **Android Auto Desktop Head Unit (`desktop-head-unit` / DHU)** over ADB forward (`adb forward tcp:5277 tcp:5277`).
