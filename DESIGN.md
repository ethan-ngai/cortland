---
name: Cortland-LiquidGlass
description: Restrained, cross-platform hybrid of macOS Liquid Glass and Alcove's quiet dark-first precision, warmed by organic blurred album-artwork ambiance.

colors:
  brand:
    primary:
      light: "oklch(0.55 0.19 16)"
      dark: "oklch(0.72 0.16 16)"
    secondary:
      light: "oklch(0.46 0.10 20)"
      dark: "oklch(0.58 0.09 20)"
    accent:
      light: "oklch(0.50 0.16 18)"
      dark: "oklch(0.76 0.13 18)"
  neutral:
    background:
      light: "oklch(0.965 0.006 65)"
      dark: "oklch(0.115 0.006 260)"
    surface:
      light: "oklch(0.99 0.004 65 / 0.72)"
      dark: "oklch(0.18 0.008 260 / 0.56)"
    overlay:
      light: "oklch(0.99 0.004 65 / 0.84)"
      dark: "oklch(0.20 0.008 260 / 0.74)"
    border:
      light: "oklch(0.18 0.008 260 / 0.09)"
      dark: "oklch(1.0 0 0 / 0.10)"
    text:
      primary:
        light: "oklch(0.16 0.008 260)"
        dark: "oklch(0.95 0.004 260)"
      secondary:
        light: "oklch(0.45 0.008 260)"
        dark: "oklch(0.66 0.006 260)"
  semantic:
    info:
      light: "oklch(0.50 0.02 240)"
      dark: "oklch(0.70 0.02 240)"
    success:
      light: "oklch(0.55 0.14 155)"
      dark: "oklch(0.72 0.13 155)"
    warning:
      light: "oklch(0.64 0.15 75)"
      dark: "oklch(0.78 0.13 75)"
    error:
      light: "oklch(0.55 0.20 25)"
      dark: "oklch(0.68 0.18 25)"

typography:
  heading:
    fontFamily: "'Cal Sans Text', 'Cal Sans', '.AppleSystemUIFont', 'SF Pro Display', 'Inter', system-ui, sans-serif"
    h1:
      fontSize: "1.875rem"
      fontWeight: "700"
      lineHeight: "1.12"
      letterSpacing: "-0.025em"
    h2:
      fontSize: "1.25rem"
      fontWeight: "600"
      lineHeight: "1.20"
      letterSpacing: "-0.015em"
    h3:
      fontSize: "0.9375rem"
      fontWeight: "600"
      lineHeight: "1.30"
      letterSpacing: "-0.01em"
  body:
    fontFamily: "'Cal Sans Text', 'Cal Sans', '.AppleSystemUIFont', 'SF Pro Text', 'Inter', system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: "400"
    lineHeight: "1.48"
    letterSpacing: "0em"
  monospace:
    fontFamily: "'Cal Sans Text', 'Cal Sans', '.AppleSystemUIFont', 'SF Pro Text', 'Inter', system-ui, sans-serif"
    fontSize: "0.8125rem"
    fontWeight: "400"
    lineHeight: "1.40"
    letterSpacing: "0em"

rounded:
  sm: "6px"
  md: "12px"
  lg: "18px"
  full: "9999px"

spacing:
  xs: "4px"
  sm: "8px"
  md: "16px"
  lg: "24px"
  xl: "32px"
  xxl: "48px"

elevation:
  sm: "0 2px 10px oklch(0 0 0 / 0.18)"
  md: "0 12px 32px oklch(0 0 0 / 0.32)"
  lg: "0 22px 54px oklch(0 0 0 / 0.48)"
---

## Overview
Cortland is a quiet, intimate listening room: macOS Liquid Glass fused with Alcove's dark-first minimalism. Instead of Apple Music's flat corporate gray panels—or noisy dashboard badges and neon gradients—a single organic, film-grained ambient wash derived from the active album cover flows softly edge-to-edge behind a floating smoked-glass sidebar, an editorial album hero, an uncluttered track list, pure floating lyrics, and one signature Alcove-compact floating Now Playing capsule.

## Colors
- **Ambient Album Canvas:** Rendered as a smooth, grain-dithered raster texture derived from the active album artwork's dominant and secondary tones, tightly restrained in chroma so the room feels warmly colored by the record without ever washing out text contrast or creating hard circular spotlight blobs.
- **Harmonized Accent:** Artist name, active track state, progress fill, and open-lyrics glow adopt a contrast-clamped hue drawn from the active cover art—warm and cohesive rather than harsh unharmonized system blue.
- **Floating Liquid Glass:** Smoked translucent surfaces (`neutral.surface` for the floating sidebar rail and top pills; `neutral.overlay` for the floating Now Playing capsule) defined by a `1px` outer hairline (`neutral.border`) and a whisper-sharp top-edge specular rim (`white 18%` dark / `white 72%` light).
- **Zero Chrome Noise:** No status dots, no bordered metadata pills, no boxed lyric callouts, and no terminal monospace tags.

## Typography
- **Single Humanist Sans System:** Native system sans (`SF Pro` / `Inter` fallback) across the entire interface; numeric durations and track numbers use OpenType tabular numerals (`tnum`) in the same sans face so columns align without looking like a developer tool.
- **Editorial Hero:** Bold tight-tracked album title (`30px`) paired with a medium-weight artwork-harmonized artist line (`20px`) and a quiet inline metadata line (`Alternative · 2026 · Dolby Atmos · Lossless`).
- **Floating Lyrics:** Large, confident `24px`–`26px` bold lines (`1.26` line-height) with zero surrounding boxes or headers—active line at crisp `0.96` luminance, surrounding lines at `0.26`–`0.32`, warming to `0.62` on hover.

## Layout & Spacing
- **Edge-to-Edge Continuous Atmosphere:** No opaque vertical dividing walls between the main stage and lyrics; switching records smoothly spring-crossfades the real Gaussian-blurred album cover backdrop.
- **Flush Full-Height Sidebar (Left, `224px`):** Anchored flush to the window edge with a subtle smoked translucent wash over the album ambiance and a `1px` vertical hairline edge—no floating card container. Traffic lights nest cleanly at top-left; no brand banner or SaaS footer pills.
- **Minimal Floating Toolbar:** Circular `<` back button on the left; compact `Share | ...` capsule and `Find in Album` pill on the right. Nothing else.
- **Main Stage + Pure Lyrics Companion:** Center hero (`236×236` real cover art + details) over `44px` track rows with whisper-faint inset hairlines (`white 5.5%`) that dissolve into rounded `10px` glass hover pills; unobstructed right-hand Lyrics column (`344px`, spring-sliding open/closed from the dock).
- **Signature Floating Now Playing Dock:** Compact `56px`-tall smoked Liquid Glass capsule (`max-w-[680px]`) hovering `18px` above the bottom edge with sculpted filled media glyphs, `36×36` cover + two-line title/artist + continuous `2.5px` draggable scrub bar, and trailing lyrics/queue/continuous-volume controls.

## Elevation & Depth
- **Level 0:** Seamless full-bleed Gaussian-blurred album-art canvas.
- **Level 1:** Flush full-height translucent sidebar with hairline divider.
- **Level 2:** Cover artwork (`elevation.md` + subtle `1px` inner rim) and interactive Liquid Glass toolbar/hero pills (`elevation.sm`).
- **Level 3:** Floating Now Playing dock (`elevation.lg` + dynamic Fresnel rim refraction) hovering effortlessly over scrolling tracks.

## Shapes & Corners
- **Hero Artwork:** `rounded.md` (`14px`); pin & dock thumbnails `rounded.sm` (`5px`–`7px`).
- **Hover Track & Sidebar Rows:** `rounded.md` (`9px`–`10px`).
- **Floating Dock, Primary Play Pill, Search & Toolbar Controls:** `rounded.full`.

## Animation
- **Faithful Liquid Glass Optical & Interactive Model:**
  - **Optics (`liquid_glass_optics`):** Exact rounded-rect SDF with wide-epsilon gradient and medial-axis confidence fade, superellipse (`p = 4`) squircle bevel, exact Snell's law tangent-difference refraction (`n = 1.5`, outward backdrop sampling, C1 inner fade), calibrated subtle chromatic dispersion (`0.018`), mirrored edge band, per-pixel adaptive tone-mapped tinting, and a narrow lit bevel under fixed studio key light `L = (-0.35, -0.94)` with key lobe `pow(6.0)`, opposite counter-lobe `pow(9.6) * 0.35`, outermost `2px` edge rim (`0.07` floor), and Schlick Fresnel (`F0 = 0.04`).
  - **Interactive Motion (`LiquidGlass`):** Fixed layout slot (zero sibling jitter); press scales smoothly to `1.04` (`spring(damping = 0.55, stiffness = 900)`) and releases to `1.00` (`spring(damping = 0.72, stiffness = 700)`); subtle velocity-driven gel flexibility (`<= 6%`) during active drag (`spring(damping = 0.60, stiffness = 500)`); calibrated `+0.06` Gaussian internal illumination (`σ = min(w, h)`) tracking pointer during press and freezing while fading out (`260ms`) on release.
- **Spring Physics Everywhere:** Tactile press springs on icon controls, favorite heart pop, sidebar Pins expand/collapse, Lyrics/Queue slide, active lyric focus motion, and ambient blurred-cover crossfade—all respecting Reduce Motion (disables scale/bounce/gel while retaining 50% touch glow).

## Components
- **Primary Play Pill:** High-contrast Liquid Glass pill (`38px` tall) with sculpted filled Play/Pause glyph flanked by `38px` circular Liquid Glass `Shuffle` and `+`/`Check` controls.
- **Continuous Sliders:** True continuous draggable hairline tracks (`2.5px`–`3px`) built on `gpui_base::Slider`.
- **Inline Audio Metadata:** Unboxed typographic `Dolby Atmos` (double-D glyph) and `Lossless` (overlapping wave glyph) sitting inline with genre and release year.
- **Track Favorite Heart:** Filled harmonized-accent heart with spring pop when favorited; hollow outline heart visible only on row hover; completely hidden at rest when not favorited.
- **User Profile Row:** Quiet unboxed avatar + name anchored at the bottom of the flush sidebar.

## Rules
- Anchor every visual value in `cortland-ui::theme` to this document; never hard-code raw colors in views or components.
- Derive ambient backdrops by Gaussian-blurring the real album cover artwork with subtle film grain rather than geometric CSS blobs.
- Keep the sidebar flush and full-height with no floating card wrapper.
- Use sculpted filled media glyphs and authentic Dolby Atmos / Lossless marks from `CortlandAssets` rather than generic thin wireframes.
- Show filled hearts when favorited, hollow hearts on row hover, and nothing on non-hover.
- Animate all Liquid Glass surfaces with cursor-pull spring physics and light-bending optics, honoring Reduce Transparency and Reduce Motion.
