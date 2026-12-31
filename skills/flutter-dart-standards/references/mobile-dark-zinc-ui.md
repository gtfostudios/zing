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
| `TextPrimary` | `#F4F4F5` | Primary labels, headlines, monospace values (`zinc-100`) |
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
2. **`ZincSectionHeader`:** Calm muted `14sp` label placed directly on `#000000` canvas above a grouped card, with optional right-aligned circular icon or `+ Add` action.
3. **`ZincGroupedCard`:** `20dp` rounded `#121214` surface + `1dp` `#242428` border. Rows inside are separated by `1dp` `#1F1F23` inset dividers (`16dp` horizontal padding). Never nest another card inside.
4. **`ZincRow` / `ZincValueRow`:** Single-level `>=48dp` touch row with optional `20dp` monochrome icon or `8dp` dot, crisp title + optional 1–2 line muted subtitle, and right-aligned value (`monospace` for IPs/ports/versions), chevron (`>`), or overflow menu (`⋮`).
5. **`ZincToggleRow`:** Row title + crisp `#3B82F6` switch (`Color.White` thumb) + optional muted helper copy directly below.
6. **`ZincQrPairCard`:** Centered `#FFFFFF` rounded (`16dp`) QR frame (`12dp` quiet-zone padding) + centered spaced `#3B82F6` monospace code + equal-width `46dp` non-wrapping secondary/primary action buttons.
7. **`ZincSettingsScreen`:** Centered `Settings` title + circular `✕` close button, grouped `Security` card, and grouped `Updates & diagnostics` card (`Version`, `Check for updates`, `Copy debug info`, `Open source licenses`).

## 3. Ergonomics & Typography Rules
- **Action buttons:** `>=46dp` height, `12dp` corner radius, `maxLines = 1`, `softWrap = false` — button labels never wrap onto two lines.
- **Metadata isolation:** Use monospace (`FontFamily.Monospace`) strictly for IPs, ports, TLS pins, versions, CIDRs, and pairing codes; keep UI prose in clean sans-serif.
- **Edge-to-edge:** Call `enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(TRANSPARENT))` so system bars blend seamlessly into `#000000`.
