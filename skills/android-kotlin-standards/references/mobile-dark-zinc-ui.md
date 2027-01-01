# Mobile Dark Zinc UI Standard (Android Compose & Flutter)

Default visual design system for new mobile screens, edits, and app templates. Harmonizes OLED minimalism with `shadcn/ui` Dark Zinc neutrality and calm grouped inset lists.

## 1. Canonical Color Tokens (Strictly Neutral Zinc)

| Role | Hex | Usage |
| :--- | :--- | :--- |
| `Canvas` | `#000000` | True pitch-black OLED screen background (zero blue-slate tint) |
| `Surface` | `#09090B` | Secondary dark surface (`zinc-950`) |
| `Card` | `#121214` | `20dp` rounded single-level grouped inset container (`zinc-900`) |
| `Control` | `#1A1A1E` | Circular `38dp` icon buttons, status pills, subtle badges |
| `ButtonNeutral` | `#1E1E22` | Secondary/outlined action buttons (`Deny`, `Copy CLI`) |
| `SwitchOffTrack` | `#2A2A30` | Inactive toggle switch track |
| `BorderCard` | `#242428` | `1dp` outer hairline border on grouped cards (`zinc-800`) |
| `BorderDivider` | `#1F1F23` | `1dp` inset row separator (`16dp` horizontal inset) |
| `TextPrimary` | `#F4F4F5` | Primary labels, headlines, code tokens (`zinc-100`) |
| `TextSecondary` | `#A1A1AA` | Monochrome leading icons, supporting copy (`zinc-400`) |
| `TextMuted` | `#8E8E93` | Section headers, subtitles, chevrons, secondary metadata |
| `PrimaryBlue` | `#2563EB` | Primary filled CTA buttons |
| `AccentBlue` | `#3B82F6` | Active toggle switches, highlight borders, pairing codes |
| `SuccessEmerald` | `#4ADE80` | `8dp` active/connected status dot only |
| `DestructiveRed` | `#DC2626` | Emergency/destructive filled buttons (Kill Switch) |
| `DestructiveText` | `#F04A4A` | Destructive row actions (`Revoke`, `Remove`) |

**Hard bans:** Zero brown, zero yellow/amber, zero blue-slate backgrounds, zero drop shadows, zero nested cards inside cards.

## 2. Reusable Component Primitives (7 Patterns)

1. **`ZincTopBar` / `ZincCircleIconButton`:** Clean title + muted status subtitle with `8dp` dot; right-aligned `38dp` circular `#1A1A1E` icon buttons (`1dp` `#242428` border) for Settings, Back, Close, or Mode Switch.
2. **`ZincSectionHeader`:** Calm muted `15sp` Medium label (`lineHeight 20sp`) placed directly on `#000000` canvas above a grouped card, with optional right-aligned circular icon or `+ Add` action.
3. **`ZincGroupedCard`:** `20dp` rounded `#121214` surface + `1dp` `#242428` border. Rows inside are separated by `1dp` `#1F1F23` inset dividers (`16dp` horizontal padding). Never nest another card inside.
4. **`ZincRow` / `ZincValueRow`:** Single-level `>=48dp` touch row with optional `20dp` monochrome icon or `8dp` dot, crisp title + optional 1–2 line muted subtitle, and right-aligned value (`Google Sans Code` for machine tokens; tabular `Google Sans Flex` for counts/timestamps/versions), chevron (`>`), or overflow menu (`⋮`).
5. **`ZincToggleRow`:** Row title + crisp `#3B82F6` switch (`Color.White` thumb) + optional muted helper copy directly below.
6. **`ZincQrPairCard`:** Centered `#FFFFFF` rounded (`16dp`) QR frame (`12dp` quiet-zone padding) + centered spaced `#3B82F6` `30sp–32sp` Bold `Google Sans Code` pairing code + equal-width `>=48dp` non-wrapping secondary/primary action buttons (`15sp` SemiBold).
7. **`ZincSettingsScreen`:** Centered `Settings` title + circular `✕` close button, grouped `Security` card, and grouped `Updates & diagnostics` card (`Version`, `Check for updates`, `Copy debug info`, `Open source licenses`).

## 3. Typography Standard (Offline Bundled Google Sans Pair)
- **UI Sans (`Google Sans Flex`):** Bundle `google_sans_flex.ttf` offline (SIL OFL-1.1, v6.000+) for all UI prose, headings, controls, and numeric metrics. Verified `fvar` axes are `opsz`, `wdth`, `wght`, `ROND`, `slnt`, and `SPAC` — lock `ROND=0` for crisp technical Dark Zinc geometry and tune `opsz` per type tier (do **not** pass `GRAD`; removed upstream in v5.000+).
- **Code / Machine Mono (`Google Sans Code`):** Bundle `google_sans_code.ttf` offline (SIL OFL-1.1, variable `wght` `300..800`, `MONO=1`) strictly for machine tokens: IPs, ports, TLS/SHA-256 pins, CIDRs, CLI commands, pairing codes, and `#ID`s.
- **Tabular numerals (`tnum`) in UI Sans:** Apply `fontFeatureSettings = "tnum"` (Compose) / `FontFeature.tabularFigures()` (Flutter) in `Google Sans Flex` for timestamps (`9h ago`), counts (`14/29 tasks`, `30 sealed keys`), and version subtitles (`v1.6.0 · Up to date`). Do **not** overuse monospace on human-readable timestamps, counts, or version strings.
- **Bundled wiring:** Ship `.ttf` assets offline (`res/font/` on Android; `assets/fonts/` + `pubspec.yaml` on Flutter) and wire `ZincTypography` into `MaterialTheme` (Compose `FontVariation.Settings` on API 26+) or `ThemeData` (Flutter `FontVariation`).
- **Hard ban:** Never use raw `FontFamily.Default` or `FontFamily.Monospace` (`Roboto` / `Droid Sans Mono`) in Mobile Dark Zinc Compose or Flutter apps.
- **14sp Readable Minimum Floor:** Every readable text element — subtitles, metadata, timestamps, task counts, status pills, filter chips, captions, and `Google Sans Code` machine tokens — MUST be `>=14sp`. Strictly ban `11sp`, `12sp`, and `13sp` body, metadata, caption, pill, or code text (only bottom navigation bar labels may drop to `13sp` if `14sp` clips horizontally on narrow screens).
- **Canonical lifted Mobile Dark Zinc type scale:**
  - Screen title: `28sp–30sp` Bold (`lineHeight 34–36sp`)
  - Sheet / modal title: `22sp–24sp` SemiBold (`lineHeight 28–30sp`)
  - Card / row title: `17sp` SemiBold/Medium (`lineHeight 23–24sp`)
  - Body prose: `15sp–16sp` Regular (`lineHeight 22–23sp`)
  - Action buttons (CTAs): `15sp` SemiBold (`maxLines = 1`, `softWrap = false`, height `>=48dp`)
  - Section headers (`Operations`, `Hosts`, `Security`): `15sp` Medium (`lineHeight 20sp`)
  - Metadata / subtitles / timestamps / pills / captions / `Google Sans Code` tokens: **`14sp` minimum** (`lineHeight 19–20sp`)
  - Display code (6-digit pairing code, vault countdown): `30sp–32sp` Bold `Google Sans Code`

## 4. Ergonomics & System Bars
- **Action buttons:** `>=48dp` height, `15sp` SemiBold, `12dp` corner radius, `maxLines = 1`, `softWrap = false` — button labels never wrap onto two lines.
- **Edge-to-edge:** Call `enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(TRANSPARENT))` so system bars blend seamlessly into `#000000`.

## 5. Vertical Density & Comfortable Compact Rhythm

Keep screens information-dense yet effortless to scan and tap — preserve the `14sp` readable minimum floor while trimming Material 3's vertical bloat via shared spacing tokens (`ZincSpacing`).

- **Chrome & Navigation:** `48–52dp` compact top bars; `64dp` bottom `NavigationBar` (never Material 3's bloated `80dp` default); `12–16dp` screen horizontal margins.
- **Section Rhythm:** `12–14dp` vertical gap between sections; `6dp` gap from `ZincSectionHeader` to its card (never `12–16dp`); compact `32–36dp` section headers with inline trailing actions.
- **Card & Row Density:** `14dp` horizontal / `10dp` vertical padding inside grouped cards; interactive 2-line rows `>=48dp` (`10dp` vertical pad, `2dp` title-to-subtitle gap), compact single-line rows `44–48dp`, and **data-table rows `38–40dp`** (`8dp` vertical cell pad, `14sp` single-line `Google Sans Code`, full-width tappable rows; `36dp` table header).
- **KPI / Metric Grids (`ZincMetricGrid`):** Pack read-only metrics into **3-column (or compact 2-column) grids** (`14sp` muted label, `2dp` gap, `16sp` SemiBold tabular value, `8–10dp` vertical cell pad, `~50dp` row height — ban giant `75–85dp` stacked metric rows).
- **Inline Actions over Full-Width Slabs:** Place secondary/maintenance actions (Refresh, Checkpoint, Filter) as compact trailing icon or pill actions on `ZincSectionHeader` rather than full-width `48dp` filled CTA slabs interrupting vertical flow. Reserve full-width `48dp` primary buttons for modal submits and empty-state CTAs.
- **Progressive Disclosure & Deduplication:** Never clutter rows or top bars with stacked security/mode badges (`SAFE`, `TLS 1.3`, `Open-Trust`); consolidate into a single interactive semantic **Shield icon** (`ZincSecurityShieldButton`) that opens a breakdown modal. Hide LAN/service Discovery sections completely when all discovered entries already match Saved items (surface live online dot + latency directly on the Saved card).
