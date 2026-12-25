# React 19 / Next.js Hydration, Accessibility & Core Web Vitals Reference

Read on demand when structuring Server/Client component boundaries, forms, modals, or performance-critical routes.

---

## 1. `'use client'` Leaf Placement & Zero-`useEffect` State Rules
- Push `'use client'` as far down the component tree as possible (wrap interactive buttons/inputs, keep page shells and data loaders as Server Components so bundle JS stays minimal).
- Never pass non-serializable values (class instances, functions other than Server Actions) across RSC -> Client props.
- Reserve `useEffect` strictly for synchronizing with external non-React systems (DOM measurements, WebSocket/MediaQuery subscriptions with cleanup teardown). Never use `useEffect` to transform data for rendering or handle user button clicks.

## 2. WCAG 2.2 Target Size, Focus Management & Forms
- Bind `<label htmlFor={id}>` and `aria-describedby={`${id}-err`}` with React `useId()` so SSR and client hydration IDs match deterministically without hydration mismatch errors.
- Expand compact icon actions (`16px`–`20px` SVGs with `aria-hidden="true"` and button `aria-label`) to `min-h-11 min-w-11` (`44x44px`) on mobile touch views and at least `24x24px` on dense desktop toolbars.
- Restore focus to the trigger button when closing dialogs/drawers and set `inert` on background content when building custom non-`<dialog>` drawers.

## 3. `LCP`, `CLS` & `INP` Guardrails
- Wrap independent slow data sections in `<Suspense fallback={<FixedHeightSkeleton />}>` matching final dimensions so streaming SSR produces `0.00` CLS.
- Keep click/keydown event handlers synchronous for urgent visual feedback and defer heavy filtering/sorting inside `startTransition(() => ...)`.
