# Apple HIG Gestures, Dynamic Type (`AX5`) & Swift 6 Actor Isolation

Read on demand when building SwiftUI navigation flows, custom gestures, accessibility layouts, or concurrent actors.

---

## 1. Touch Hitboxes, Edge Gestures & Haptics
- **Expand small SF Symbol buttons**: Visual icons may be `17pt`–`20pt`, but always apply `.frame(minWidth: 44, minHeight: 44)` + `.contentShape(Rectangle())` so transparent padding registers taps.
- **System gesture respect**: Never attach high-priority horizontal `DragGesture(minimumDistance: 0)` across the leading `24pt` screen edge inside `NavigationStack` (breaks iOS interactive back-swipe) or bottom home-indicator bar. Use `.simultaneousGesture` or inset custom scrubbers/carousels cleanly.
- **Keyboard & safe areas**: Anchor bottom action bars with `.safeAreaInset(edge: .bottom)` and dismiss keyboards smoothly via `.scrollDismissesKeyboard(.interactively)`.

## 2. Dynamic Type (`AX1–AX5`), Color & Reduced Motion
- Switch horizontal `HStack` rows (`Icon + Label + Spacer + Value`) to vertical `VStack(alignment: .leading)` when `@Environment(\.dynamicTypeSize.isAccessibilitySize)` is `true` (or wrap in `ViewThatFits`).
- Use semantic system colors (`.primary`, `.secondary`, `Color(.secondarySystemGroupedBackground)`) for automatic Light/Dark/Increased-Contrast adaptation, and gate spring/scale animations on `@Environment(\.accessibilityReduceMotion)`.

## 3. Swift 6 `@MainActor` & `.task` Cancellation
- Prefer SwiftUI's `.task(id: query)` modifier over `onAppear { Task { ... } }`: `.task` automatically cancels in-flight async work when the view disappears or `query` changes. Check `try Task.checkCancellation()` before committing expensive results.
