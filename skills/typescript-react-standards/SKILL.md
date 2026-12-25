---
name: typescript-react-standards
description: >-
  React 19, Next.js/Vite SPA components, Server Actions, strict TypeScript, and Core Web Vitals.
  Trigger ONLY when building React/Next.js/Vue/Svelte component UIs (`.tsx`/`.jsx`); skip for vanilla HTML or backend code.
---

# `typescript-react-standards` — React 19, Next.js/SPA & Strict TypeScript

**BLUF**: Favor Server Components / Actions or declarative query caches over `useEffect` waterfalls, compute derived state during render, enforce strict TypeScript (`noUncheckedIndexedAccess`), guarantee WCAG 2.2 touch/keyboard ergonomics, and preserve incremental bundler caches.

## 1. Component, State & UX Matrix (`IF / THEN`)

| Concern | Modern Standard | Anti-Pattern / Slop (Forbidden) |
| :--- | :--- | :--- |
| Data fetching & mutations | Server Components (`async` RSC) + `useActionState` / Server Actions, or TanStack Query / SWR with request deduping & cancellation | `useEffect(() => { fetch(...) }, [])` client waterfalls without abort/race guards |
| Derived state & transitions | Compute derived values inline during render; wrap non-urgent expensive filter/tab updates in `useTransition` (`INP <200ms`); stable domain `key={item.id}` | Syncing props/state via `useEffect` + `setState` double-renders; array index keys on reorderable/mutable lists |
| Strict TypeScript | Discriminated union states (`status: 'idle' \| 'loading' \| 'ok' \| 'error'`), `unknown` narrowed via Zod/type-guards, `satisfies` | `any`, unchecked `as SomeType` assertions on raw API JSON, or boolean flag soup |
| Touch, keyboard & WCAG 2.2 | Semantic `<button type="button">`, `<dialog>`, `useId()` form label bindings, `>=44x44px` mobile hit targets (WCAG 2.2 `24px` floor), `@media (hover: hover)` hover guards, `:focus-visible` rings (see [references/rsc-a11y-and-cwv.md](references/rsc-a11y-and-cwv.md)) | `<div onClick>` lacking keyboard/role semantics, unpadded `16px` icon buttons, `100vh` mobile viewport clipping (use `100dvh`), or `dangerouslySetInnerHTML` on untrusted strings |
| Core Web Vitals (`LCP` / `CLS`) | Explicit media `width`/`height` or `aspect-ratio` (`CLS <0.1`), `priority` / `fetchpriority="high"` on LCP hero, self-hosted `next/font`, `prefers-reduced-motion` gate | Unsized images/banners shifting layout after hydration or `loading="lazy"` on hero media |

## 2. Build Cache & Commenting Discipline
- **Preserve caches**: Keep `node_modules/`, `.next/cache/`, `.turbo/`, and Vite caches warm; **NEVER** `rm -rf node_modules` or wipe `.next` routinely.
- **Comments**: Document client/server serialization boundaries (`'use client'` leaf placement *Why*), browser/hydration workarounds, and `// 1.` stage landmarks in >40-line action handlers.

## 3. Verification Gate
```bash
# Run project typecheck + linter + test gate (pnpm / npm / bun / yarn):
npx tsc --noEmit && npm run lint
```
