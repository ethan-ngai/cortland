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
    fontFamily: "'.AppleSystemUIFont', 'SF Pro Display', 'Inter', system-ui, sans-serif"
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
    fontFamily: "'.AppleSystemUIFont', 'SF Pro Text', 'Inter', system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: "400"
    lineHeight: "1.48"
    letterSpacing: "0em"
  monospace:
    fontFamily: "'.AppleSystemUIFont', 'SF Pro Text', 'Inter', system-ui, sans-serif"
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
- **Edge-to-Edge Continuous Atmosphere:** No opaque vertical dividing walls between the main stage and lyrics.
- **Floating Glass Sidebar (Left, `224px`):** Inset `10px` from the top, left, and bottom window edges (`rounded.lg`) so the album ambiance wraps gently around it. Traffic lights nest cleanly at top-left; no brand banner or SaaS footer pills.
- **Minimal Floating Toolbar:** Circular `<` back button on the left; compact `Share | ...` capsule and `Find in Album` pill on the right. Nothing else.
- **Main Stage + Pure Lyrics Companion:** Center hero (`236×236` cover art + details) over `44px` track rows with whisper-faint inset hairlines (`white 5%`) that dissolve into rounded `10px` glass hover pills; unobstructed right-hand Lyrics column (`340px`, toggled from the dock).
- **Signature Floating Now Playing Dock:** Compact `54px`-tall smoked Liquid Glass capsule (`max-w-[680px]`) hovering `18px` above the bottom edge with crisp minimal transport controls, `36×36` cover + two-line title/artist + continuous `2.5px` draggable scrub bar, and trailing lyrics/queue/continuous-volume controls.

## Elevation & Depth
- **Level 0:** Seamless full-bleed ambient album-art canvas.
- **Level 1:** Floating inset Liquid Glass sidebar (`elevation.md` + `1px` glass rim).
- **Level 2:** Cover artwork (`elevation.md` + subtle `1px` inner rim) and top floating toolbar pills (`elevation.sm`).
- **Level 3:** Floating Now Playing dock (`elevation.lg` + brighter top specular highlight) hovering effortlessly over scrolling tracks.

## Shapes & Corners
- **Floating Sidebar:** `rounded.lg` (`18px`).
- **Hero Artwork:** `rounded.md` (`14px`); pin & dock thumbnails `rounded.sm` (`6px`–`8px`).
- **Hover Track & Sidebar Rows:** `rounded.md` (`10px`–`12px`).
- **Floating Dock, Primary Play Pill, Search & Toolbar Controls:** `rounded.full`.

## Animation
- Restraint over spectacle: crisp Alcove-style hover/press feedback, smooth continuous slider dragging, and calm visual transitions when switching records. Respect Reduce Motion and Reduce Transparency preferences globally.

## Components
- **Primary Play Pill:** Clean high-contrast pill (`36px` tall, white fill with dark glyph/label in dark mode) flanked by two `36px` circular Liquid Glass icon buttons (`Shuffle`, `+`).
- **Continuous Sliders:** True continuous draggable hairline tracks (`2.5px`–`3px`) built on `gpui_base::Slider`—never segmented block bars.
- **Inline Audio Metadata:** Unboxed typographic `Dolby Atmos` and `Lossless` indicators sitting inline with genre and release year.
- **User Profile Row:** Quiet unboxed avatar + name anchored at the bottom of the floating sidebar.

## Rules
- Anchor every visual value in `cortland-ui::theme` to this document; never hard-code raw colors in views or components.
- Never use fake circular `BoxShadow` blobs for artwork or backgrounds; render smooth grain-dithered raster textures (`Arc<Image>`) for ambient washes and artwork.
- Never box active lyric lines or add header chrome to the lyrics column.
- Never clutter the sidebar or toolbar with demo switches, status dots, or SaaS pill tags.
- Use continuous draggable sliders for scrubbing and volume.
- Maintain uniform appearance across macOS, Windows, and Linux while respecting Reduce Transparency and Reduce Motion.
