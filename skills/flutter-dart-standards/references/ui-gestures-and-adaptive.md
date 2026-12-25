# Flutter 3.x UI, Predictive Back, Gesture Hit-Testing & Adaptive Input

Read on demand when building Flutter screens, gesture handlers, responsive desktop/tablet layouts, or accessibility semantics.

---

## 1. Predictive Back & Scoped `MediaQuery` Selectors
- **Predictive Back (`PopScope`)**: Never use deprecated `WillPopScope`. Keep `canPop: true` whenever no unsaved/modal guard is active so Android 15/16 predictive-back swipe animations run natively; toggle `canPop: !_isDirty` dynamically and handle `onPopInvokedWithResult: (didPop, result) { if (didPop) return; ... }`.
- **Granular `MediaQuery` reads**: Never call `MediaQuery.of(context)` inside screen/widget `build()` (forces full subtree rebuilds on every keyboard animation frame). Read narrow selectors only: `MediaQuery.sizeOf(context)`, `MediaQuery.viewPaddingOf(context)`, `MediaQuery.viewInsetsOf(context)`, `MediaQuery.accessibleNavigationOf(context)`.

## 2. Gesture Physics, Touch Targets & Accessibility
- **Hit-test dead-zone prevention**: `GestureDetector` defaults to `HitTestBehavior.deferToChild`, making transparent padding untappable. Set `behavior: HitTestBehavior.opaque` on custom padded rows, icon targets, and dismiss barriers.
- **Touch floor & text scaling**: Guarantee `>=48x48` logical-pixel hit bounds on all mobile controls (`>=8` spacing), wrap custom canvas/icon controls in `Semantics(button: true, label: ...)`, and avoid fixed `height:` containers around `Text` so `TextScaler` accessibility sizes wrap cleanly instead of overflowing.

## 3. Adaptive Mobile + Desktop Ergonomics
- Switch between mobile `NavigationBar` (`<600px`) and tablet/desktop `NavigationRail` (`>=600px`) via `LayoutBuilder` / `MediaQuery.sizeOf(context)`.
- Use `.adaptive` constructors (`Switch.adaptive`, `Slider.adaptive`, `CircularProgressIndicator.adaptive`) and provide hover states, `MouseRegion(cursor: SystemMouseCursors.click)`, `Shortcuts`/`Actions` keyboard bindings, and visible `Scrollbar`s on desktop/web targets.
