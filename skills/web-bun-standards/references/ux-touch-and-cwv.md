# Web UX, Touch/Pointer Hygiene, Forms & Core Web Vitals

Read on demand when building interactive HTML/CSS/JS interfaces, responsive mobile/desktop layouts, forms, or media-heavy pages.

---

## 1. Pointer, Touch & Viewport Ergonomics (WCAG 2.2)
- **Target sizes**: Enforce `>=44x44px` touch hit areas on primary mobile controls (hard WCAG 2.2 AA minimum `24x24px` with spacing; expand tight `16px`–`20px` icons via padding or `::before` hit area) and `touch-action: manipulation` to remove double-tap delay.
- **Sticky-hover prevention**: Gate hover-only visual shifts behind `@media (hover: hover) and (pointer: fine)` so touch taps never leave stuck hover highlights, while keeping `:focus-visible` outlines unconditional for keyboard users.
- **Mobile viewport units**: Use `min-height: 100dvh` (dynamic viewport height) and `env(safe-area-inset-bottom)` on sticky bottom bars — never `100vh`, which clips bottom CTAs behind mobile browser toolbars.

## 2. Core Web Vitals (`LCP`, `CLS`, `INP`)
- **Zero `CLS` (<0.1)**: Declare explicit `width` and `height` (or CSS `aspect-ratio`) on every `<img>`, `<video>`, and skeleton slot; reserve banner/toast space rather than shifting top-of-page content after load.
- **Fast `LCP` (<2.5s)**: Add `fetchpriority="high"` (and never `loading="lazy"`) on the single above-the-fold hero image; apply `loading="lazy" decoding="async"` on below-the-fold media.
- **Responsive `INP` (<200ms)**: Keep click/input handlers under `50ms`; debounce search/filter recalculations, batch DOM writes inside `DocumentFragment`, and mark closed offscreen drawers with `inert` so tab focus cannot escape into hidden nodes.

## 3. Accessible Form & Async Mutation UX
- Pair every `<input>`/`<select>`/`<textarea>` with an explicit `<label for="...">`, appropriate `type` / `inputmode` (`numeric`, `email`, `tel`) + `autocomplete` token, and bind validation messages via `aria-invalid="true"` + `aria-describedby`.
- Guard async form submissions against double-clicks (`aria-busy="true"` / disabled submit while in-flight, restoring interactive state in `finally`).
