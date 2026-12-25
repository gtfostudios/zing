# UI Anti-Template Polish & Headless Browser Verification

Clean-room checklist covering two frequent AI failure modes: generic templated UIs and flaky browser testing.

## 1. Anti-Template Visual & Copy Checklist (New UIs / Landing Pages)
- **Avoid generic AI defaults** unless the brief explicitly requests them: identical rounded card grids with uniform shadows, tracked ALL-CAPS eyebrows above every heading, `WORD — fragment` labels, trailing `→` on button text, and scattershot fade-up animations on every section.
- **Line length & hierarchy**: Keep body prose under ~80 characters per line; spend boldness in one focal place instead of decorating every box.
- **Actionable, plain-language copy**: Use active verbs matching outcome (`"Publish"` → toast `"Published"`, not `"Submit"`). Keep error/empty states specific and directive (what happened + how to fix), never vague or apologetic.
- **Follow the host design system first**: When working inside an existing app with explicit tokens/components, the app's design system always overrides general aesthetic rules.

## 2. Playwright Recon-Then-Action & Server Lifecycle
- **Wait before inspecting**: On dynamic apps, wait for `networkidle` (or target readiness selector) before reading DOM or clicking — never assert against half-hydrated markup.
- **Inspect first, act second**: Capture a rendered screenshot or DOM snapshot to confirm real visible selectors (`role=`, `text=`, explicit IDs/labels) before writing interaction steps.
- **Black-box helper scripts**: When a repo ships a server-wrapper or Playwright audit script, run `<script> --help` first and invoke it directly instead of ingesting large script source into context.
- **Clean teardown**: Always close browser instances and stop ephemeral dev servers on exit (including error paths).
