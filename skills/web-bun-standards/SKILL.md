---
name: web-bun-standards
description: >-
  Semantic HTML5, modern CSS/Tailwind v4, vanilla ES2025/TS, accessibility, and Bun/Biome rules.
  Trigger ONLY when editing HTML, CSS, JS/TS, or Bun frontend builds; skip for backend-only SQL/Rust/Python.
---

# `web-bun-standards` — Semantic HTML5, Modern CSS, JS/TS & Bun

**BLUF**: Favor native Web Platform primitives (`<dialog>`, Popover, `Intl`, View Transitions), semantic HTML5 + WCAG AA tokens, strict ES2025/TypeScript with `data-*` event delegation, and cached `bun` + `biome` builds.

## 1. Web Platform & Styling Matrix (`IF / THEN`)

| Need | Native / Standard Choice | Avoid |
| :--- | :--- | :--- |
| Modals, drawers, menus | Native `<dialog>` (`showModal()`) & `[popover]` API + Escape/focus trap + `inert` on closed offscreen panels | Heavy JS modal libraries or `div` overlays lacking focus management |
| Styling, viewport & tokens | Semantic CSS custom properties / Tailwind v4 `@theme` tokens; `100dvh` + `env(safe-area-inset-*)`; `@container` queries | Hardcoded hex utilities (`bg-[#...]`), mobile-clipping `100vh`, or compiled CSS direct edits |
| Touch, pointer & CWV | `>=44x44px` touch targets (WCAG 2.2 `24px` floor), `touch-action: manipulation`, `@media (hover: hover)` hover guards, explicit media `width`/`height` (`CLS <0.1`), `fetchpriority="high"` hero (see [references/ux-touch-and-cwv.md](references/ux-touch-and-cwv.md)) | Unpadded `16px` icon taps, sticky touch hover states, unsized images causing layout shifts, or `loading="lazy"` on LCP hero |
| Interactivity & forms | Delegated `data-*` ES module listeners (`addEventListener`); explicit `<label>`, `inputmode`, `autocomplete`, `aria-invalid` + `aria-describedby`, in-flight double-submit lock | Inline `onclick="..."` attributes, placeholder-only labels, or unguarded duplicate POSTs |
| Dynamic DOM insertion | `textContent`, `createElement`, or Sanitizer API | Unsanitized `innerHTML` with user/API strings (XSS) |
| Motion & polish | Gate transitions behind `@media (prefers-reduced-motion: no-preference)` | Continuous ambient looping animations |

## 2. Accessibility, Typography & Build Cache Rules
- **Accessibility**: Semantic landmarks (`<header>`, `<main>`, `<nav>`), `<button type="button">` for non-submit actions, explicit `<label>` or `aria-label` on every control, `aria-hidden="true"` on decorative SVGs, visible `:focus-visible` rings, ≥4.5:1 text & ≥3:1 control border contrast.
- **Typography**: `12px` (`0.75rem`) hard floor for badges/captions; `14px`+ for body copy; `font-variant-numeric: tabular-nums` on aligned counts/tables; monospace strictly for code/IPs/hashes/logs.
- **Build & Cache**: Use `bun install` (global CoW cache; preserve `node_modules/` and `bun.lock`); add terse `// Why:` comments on browser-quirk workarounds and `// 1.` landmarks in >40-line handlers.

## 3. Verification Gate
```bash
# Run project linter/build (Biome or ESLint/TSC + asset bundle):
biome check <changed_files> || bun run build
# For live UI changes, verify layout + 0 console/network errors in headless Playwright.
# For anti-template UI polish & recon-then-action Playwright steps, read references/ui-polish-and-testing.md.
```
