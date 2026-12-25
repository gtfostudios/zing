---
name: swift-apple-standards
description: >-
  Swift 6 strict concurrency (@MainActor/Sendable), SwiftUI @Observable, Apple HIG 44pt targets, and Dynamic Type.
  Trigger ONLY when writing iOS/macOS Swift or SwiftUI (`.swift`, `Package.swift`); skip for Dart/Kotlin.
---

# `swift-apple-standards` — Swift 6 Concurrency, SwiftUI & Apple HIG

**BLUF**: Enforce Swift 6 compile-time data-race safety (`@MainActor` + `Sendable`), `@Observable` view models, Apple HIG `44x44pt` hit areas + `AX5` Dynamic Type scalability, native swipe-back gesture preservation, and incremental Xcode/SwiftPM build caches.

## 1. Concurrency, SwiftUI & HIG Matrix (`IF / THEN`)

| Domain | Required Apple / Swift 6 Standard | Forbidden |
| :--- | :--- | :--- |
| Concurrency & state | `@MainActor @Observable final class` for UI view models; `Sendable` value types (`struct`/`enum`) across `async`/`actor` boundaries; structured `.task(id:)` lifecycle auto-cancellation | Unisolated mutable classes mutated from background tasks; legacy `ObservableObject`/`@Published` in iOS 17+ targets; detached `Task.detached` without cancellation handling |
| Touch targets & gestures (HIG) | `>=44x44pt` tappable bounds (`.padding()` + `.contentShape(Rectangle())` on compact SF Symbols); preserve native `NavigationStack` interactive edge swipe-back gesture (see [references/hig-gestures-and-swift6.md](references/hig-gestures-and-swift6.md)) | Tight unpadded `<44pt` icon buttons; hiding navigation bar without preserving interactive pop gesture; overriding system left-edge swipe with conflicting horizontal drags |
| Safe areas, Dynamic Type & a11y | Semantic fonts (`.font(.body)`, `.headline`), `ViewThatFits` / flexible stacks surviving `AX1–AX5` scaling, `.safeAreaInset(edge: .bottom)` for floating CTAs, VoiceOver `.accessibilityLabel` + `.accessibilityElement(children: .combine)` | Hardcoded `.font(.system(size: ...))` without `@ScaledMetric`, fixed `frame(height:)` clipping scaled text, or `.ignoresSafeArea()` on interactive controls |
| Errors, memory & secrets | Typed `throws` / `Result`, `[weak self]` only in escaping long-lived closures, secrets in Keychain (`SecItemAdd`) | Force-unwrapping (`!`) runtime optionals/URLs/JSON or storing tokens in `UserDefaults` |

## 2. Build Cache & Commenting Discipline
- **Preserve caches**: Keep SwiftPM `.build/` and Xcode `DerivedData` warm; **NEVER** wipe `DerivedData` or run `swift package clean` routinely.
- **Comments**: Document actor-isolation hops, Objective-C/C interop ownership invariants, and `// 1.` stage landmarks in >40-line async workflows.

## 3. Verification Gate
```bash
# SwiftPM packages: swift build && swift test
# Xcode projects: xcodebuild -scheme <Scheme> -destination 'platform=iOS Simulator,name=iPhone 16' build test
# When installed: swiftlint --strict
swift test
```
