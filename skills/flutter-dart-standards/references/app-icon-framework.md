# Mobile App Icon & Logo Framework (Android, Auto, TV, Play Store & iOS)

Canonical launcher icon, themed icon, banner, and store artwork standard for native Android and opt-in Flutter mobile apps. Generate rich bespoke artwork from a transparent RGBA foreground master (e.g. Nano Banana 3 cutout pipeline) and pack every density deterministically.

## 1. Core Mandate & Forbidden Placeholders

- **ALWAYS** separate the full-bleed **background** layer from a transparent RGBA **foreground** mark and a pure-white **monochrome** silhouette.
- **ALWAYS** replace default Flutter (`F` emblem) and Android Studio template icons during initial app scaffolding—never defer icons to a late polish pass.
- **NEVER** ship bare hand-coded `ic_launcher_vector.xml` placeholders, flat single-shape geometric stand-ins, or legacy `mipmap-*/ic_launcher.png` files without `mipmap-anydpi-v26/` Adaptive Icon XMLs.
- **NEVER** bake rounded corners, drop shadows, circular frames, or outer borders into background layers, Play Store icons, or iOS icons—each OS applies its own dynamic mask.

## 2. Complete Platform & Density Matrix

| Surface | Target Files / Dimensions | Alpha & Safe-Zone Rules |
| :--- | :--- | :--- |
| **Android Adaptive Icon (API 26+)** | `res/mipmap-anydpi-v26/ic_launcher.xml` & `ic_launcher_round.xml` referencing `@drawable/ic_launcher_background`, `@drawable/ic_launcher_foreground`, `@drawable/ic_launcher_monochrome` | `108dp × 108dp` (`432×432 px` xxxhdpi) canvas; `72dp` (`288 px`) visible viewport; keep all critical foreground artwork inside the **`66–72 dp` (`264–288 px`) center safe circle** (default **`62%` = `268 px`**) so circle, squircle, and teardrop masks never clip |
| **Android Background Layer** | `res/drawable/ic_launcher_background.xml` (`108dp × 108dp` vector solid or `<aapt:attr>` linear gradient) | **Full-bleed** edge-to-edge dark/brand fill (`0..108`), zero baked borders or margins |
| **Android Foreground Layer** | `res/drawable-xxxhdpi/ic_launcher_foreground.png` (`432×432` RGBA `PNG32`) | Transparent outer canvas (corner alpha `0`), trimmed emblem centered in `268×268 px` (`62%`) safe box |
| **Android 13+ Themed (`<monochrome>`)** | `res/drawable-xxxhdpi/ic_launcher_monochrome.png` (`432×432` RGBA `PNG32`) declared via `<monochrome>` in BOTH `ic_launcher.xml` & `ic_launcher_round.xml` | Pure `#FFFFFF` silhouette preserving the exact foreground alpha mask so Material You wallpaper theming renders crisp monochrome icons |
| **Android Manifest Binding** | `AndroidManifest.xml` `<application>` | MUST declare BOTH `android:icon="@mipmap/ic_launcher"` AND `android:roundIcon="@mipmap/ic_launcher_round"` with concise `android:label` |
| **Android Legacy Fallbacks** | `res/mipmap-{mdpi,hdpi,xhdpi,xxhdpi,xxxhdpi}/` (`48, 72, 96, 144, 192 px`) | Ship BOTH full-bleed opaque `ic_launcher.png` (`PNG24`) AND circular-masked transparent-corner `ic_launcher_round.png` (`PNG32`) |
| **Flavor Distinction (`play` vs `beta`)** | `src/play/res/` (canonical brand palette) vs `src/beta/res/` or `src/internal/res/` | Give `beta`/`internal` flavors a distinct background gradient tint or subtle visual variant so side-by-side installs are unmistakable without crowding the `66dp` safe circle |
| **Android Auto (Coolwalk)** | Uses app Adaptive Icon + `24dp` monochrome notification/status vectors | Coolwalk crops launcher icons to a **circle**—full-bleed Adaptive background + `66–72dp` safe foreground prevents the stark white ring wrapper; notification/status icons must be flat `#FFFFFF` monochrome vectors on transparent |
| **Android TV / Google TV** | Adaptive Icon (`mipmap-anydpi-v26`) + `android:banner="@drawable/tv_banner"` (`drawable-xhdpi/tv_banner.png` `320×180`, `drawable-xxxhdpi/tv_banner.png` `640×360`) | Google TV *"Your Apps"* tiles render circular Adaptive Icons (design mark natively for a circle, never a wide 16:9 box inside a circle); Leanback `tv_banner.png` MUST be **opaque 24-bit full-bleed 16:9 PNG** (zero alpha, zero outer margin, bold 10-foot-readable emblem + name) |
| **Google Play Store** | Hi-res store icon (`512×512` `PNG24`) | **Opaque 24-bit full-bleed** (zero alpha, zero pre-rounded corners or drop shadows; Play applies its own `20%` radius mask) |
| **iOS / iPadOS (iOS 18+)** | `AppIcon-1024.png` (Light), `AppIcon-Dark-1024.png` (Dark), `AppIcon-Tinted-1024.png` (Tinted) in `AppIcon.appiconset` (`1024×1024` `PNG24`) | **Opaque 24-bit full-bleed** (zero alpha; iOS applies superellipse mask): Light uses full brand gradient, Dark uses deep neutral dark backdrop (`#0C0C0E`–`#050507`), Tinted uses grayscale luminance over `#000000` for system tinting |

## 3. Adaptive Icon XML Template

Place identical Adaptive Icon XML in BOTH `res/mipmap-anydpi-v26/ic_launcher.xml` and `res/mipmap-anydpi-v26/ic_launcher_round.xml`:

```xml
<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />
</adaptive-icon>
```

## 4. Master Artwork & Automated Packing Workflow

1. **Generate Master**: Render a single bold, centered emblem on a flat solid `#FFFFFF` backdrop with generous outer margin (no text, no border, no frame, no baked rounded square).
2. **Transparent Cutout**: Remove the studio backdrop to true RGBA transparency (`corner_alpha == 0`, clean anti-aliased silhouette, zero halo on `#14161f` dark preview).
3. **Deterministic Packing**: Feed the transparent master + background gradient hex pair (`--bg-top`, `--bg-bottom`) into your icon packer (`pack_app_icons.sh` or equivalent ImageMagick 7 script) targeting `android/app/src/main/res` (Flutter) or `app/src/main/res` (Kotlin), plus optional `--play-store`, `--ios-out`, and `--tv-banner` outputs.
4. **Flavor Override (When Shipping Sideloaded Beta)**: Run a second pack pass with a distinct beta background palette into `src/beta/res` so testers never confuse `beta` and `play` builds.

## 5. Pre-Merge Verification Gate

Before considering app scaffolding or icon work done, verify every item passes:

- `AndroidManifest.xml` declares both `android:icon="@mipmap/ic_launcher"` and `android:roundIcon="@mipmap/ic_launcher_round"`.
- Both `mipmap-anydpi-v26/ic_launcher.xml` and `mipmap-anydpi-v26/ic_launcher_round.xml` exist and declare `<background>`, `<foreground>`, and `<monochrome>`.
- `drawable-xxxhdpi/ic_launcher_foreground.png` is `432×432` RGBA with transparent corners and artwork centered inside `66–72dp` (`~62%`).
- `drawable-xxxhdpi/ic_launcher_monochrome.png` is `432×432` RGBA pure `#FFFFFF` alpha silhouette.
- All 5 legacy densities (`mdpi`, `hdpi`, `xhdpi`, `xxhdpi`, `xxxhdpi`) ship both `ic_launcher.png` (opaque) and `ic_launcher_round.png` (circular-masked).
- Any `tv_banner.png`, Play Store `512×512`, and iOS `1024×1024` outputs are strictly opaque 24-bit PNGs (zero alpha channel).
