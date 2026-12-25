# Android for Cars — Design for Driving, Gestures & Play Review Checklist

Read on demand when building `MediaLibraryService`, `MessagingStyle`, or `CarAppService` screens for Android Auto and Android Automotive OS (AAOS).

---

## 1. Cognitive Load & `CarUxRestrictions`
- **2-Second Glance Rule**: Keep titles to 1–2 concise lines; never render auto-scrolling tickers, long paragraphs, or looping decorative animations while driving.
- **<=5-Step Task Cap**: Keep any task flow `<=5` template pushes (`2–3` target); query dynamic host list limits via `carContext.getCarService(ConstraintManager::class.java).getContentLimit(ConstraintManager.CONTENT_LIMIT_TYPE_LIST)` rather than hardcoding `6` items (limits vary by OEM head unit).
- **Parked vs. Driving Gating**: Wrap settings, login, or keyboard inputs in `ParkedOnlyOnClickListener.create { ... }` (or hand off to phone when `CarConnection` is projection mode). Never block driving flows behind a phone-unlock screen.

## 2. Touch Targets, One-Handed Gestures & Rotary Parity
- **Touch Target Floor**: `>=76x76dp` on AAOS / custom map action surfaces (`44x44dp` primary icon centered inside `76x76dp` hit box, zero overlapping z-layers).
- **One-Handed Gestures Only**: Every map pan/drag gesture must work single-handed while the other hand holds the steering wheel. Always pair map surfaces (`NavigationTemplate`, `PlaceListNavigationTemplate`) with explicit single-tap `+` / `-` `ActionStrip` zoom and recenter buttons — never require two-finger pinch-to-zoom.
- **Rotary & Steering-Wheel D-Pad Parity**: Many vehicles lack touchscreens; ensure every `Action`, `Row`, and `Header` action is reachable via rotary dial rotation, nudge, center click, and hardware Back.

## 3. Voice-First & Audio Focus Contract
- Support `android.media.action.MEDIA_PLAY_FROM_SEARCH` (including empty-query "play anything" fallback) in `MediaLibraryService` so Google Assistant voice commands start playback hands-free.
- Request `AUDIOFOCUS_GAIN` for media (`USAGE_MEDIA`) and `AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK` for short prompts (`USAGE_ASSISTANCE_NAVIGATION_GUIDANCE`); pause cleanly on `AUDIOFOCUS_LOSS`.
