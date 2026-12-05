---
name: Cortland-AtmosphericLiquidGlass
description: Uniform cross-platform hybrid of Apple Liquid Glass and Alcove's tactile minimalism, warmed by living ambient album-artwork color washes.

colors:
  brand:
    primary:
      light: "oklch(0.56 0.21 15)"
      dark: "oklch(0.68 0.19 15)"
    secondary:
      light: "oklch(0.48 0.12 20)"
      dark: "oklch(0.58 0.11 20)"
    accent:
      light: "oklch(0.58 0.19 18)"
      dark: "oklch(0.73 0.16 18)"
  neutral:
    background:
      light: "oklch(0.965 0.006 60)"
      dark: "oklch(0.145 0.008 260)"
    surface:
      light: "oklch(0.99 0.004 60 / 0.72)"
      dark: "oklch(0.21 0.010 260 / 0.62)"
    overlay:
      light: "oklch(0.985 0.006 60 / 0.80)"
      dark: "oklch(0.24 0.012 260 / 0.72)"
    border:
      light: "oklch(0.20 0.01 260 / 0.10)"
      dark: "oklch(0.98 0.005 260 / 0.13)"
    text:
      primary:
        light: "oklch(0.18 0.012 260)"
        dark: "oklch(0.94 0.006 260)"
      secondary:
        light: "oklch(0.46 0.012 260)"
        dark: "oklch(0.68 0.010 260)"
  semantic:
    info:
      light: "oklch(0.52 0.03 240)"
      dark: "oklch(0.72 0.03 240)"
    success:
      light: "oklch(0.56 0.15 155)"
      dark: "oklch(0.72 0.14 155)"
    warning:
      light: "oklch(0.64 0.16 75)"
      dark: "oklch(0.78 0.14 75)"
    error:
      light: "oklch(0.56 0.21 25)"
      dark: "oklch(0.68 0.19 25)"

typography:
  heading:
    fontFamily: "'SF Pro Display', 'Inter', system-ui, -apple-system, sans-serif"
    h1:
      fontSize: "2.0rem"
      fontWeight: "700"
      lineHeight: "1.12"
      letterSpacing: "-0.025em"
    h2:
      fontSize: "1.35rem"
      fontWeight: "600"
      lineHeight: "1.20"
      letterSpacing: "-0.015em"
    h3:
      fontSize: "1.05rem"
      fontWeight: "600"
      lineHeight: "1.28"
      letterSpacing: "-0.01em"
  body:
    fontFamily: "'SF Pro Text', 'Inter', system-ui, -apple-system, sans-serif"
    fontSize: "0.875rem"
    fontWeight: "400"
    lineHeight: "1.50"
    letterSpacing: "0em"
  monospace:
    fontFamily: "'JetBrains Mono', 'SF Mono', ui-monospace, monospace"
    fontSize: "0.75rem"
    fontWeight: "500"
    lineHeight: "1.40"
    letterSpacing: "0.01em"

rounded:
  sm: "8px"
  md: "14px"
  lg: "20px"
  full: "9999px"

spacing:
  xs: "4px"
  sm: "8px"
  md: "16px"
  lg: "24px"
  xl: "32px"
  xxl: "48px"

elevation:
  sm: "0 2px 10px oklch(0 0 0 / 0.16)"
  md: "0 10px 30px oklch(0 0 0 / 0.28)"
  lg: "0 20px 52px oklch(0 0 0 / 0.44)"
---

## Overview
Cortland's visual language is **Atmospheric Liquid Glass** — combining Apple Liquid Glass's luminous, curved translucency with Alcove's tight, tactile, dark-first minimalism, while rejecting the flat corporate gray slabs of default desktop music players.

Every album or playlist breathes into the workspace: Cortland extracts a dominant and secondary hue from the active artwork and casts a soft, low-chroma ambient wash across the hero backdrop and synced-lyrics pane. Chrome stays whisper-quiet, uniform across macOS, Windows, and Linux, and lets the artwork and typography carry the emotional tone.

## Colors
- **Ambient Album Wash (Dynamic Layer):** Extracted in OKLCH from the current album/playlist artwork (clamped to gentle chroma `<= 0.08` in dark mode and `<= 0.05` in light mode so legibility never degrades). Blended as a soft radial glow behind the hero artwork and a subtle tint into the lyrics pane.
- **Primary / Accent:** Default Cortland crimson (`brand.primary`) when no artwork is active. When viewing or playing an album/playlist, `brand.accent` shifts harmonically toward the artwork's vibrant tone (with contrast clamping) to tint the artist name, active track marker, scrub progress, and active sidebar highlight—avoiding harsh unharmonized system blue.
- **Background:** Deep, slightly cool obsidian in dark mode (`neutral.background.dark`) and warm alabaster in light mode (`neutral.background.light`), acting as the quiet canvas beneath the ambient wash.
- **Surface & Overlay (Liquid Glass Tiers):**
  - `glass.sidebar`: Soft translucent rail separated by a hairline inner edge rather than a heavy solid divider.
  - `glass.pill`: Floating glass capsules (top navigation controls, search field, circular Shuffle / `+` controls) using `neutral.surface` with a luminous `1px` specular top-edge rim (`oklch(1 0 0 / 0.22)` in dark, `oklch(1 0 0 / 0.70)` in light).
  - `glass.dock`: The floating bottom Now Playing pill uses `neutral.overlay` with stronger rim contrast and `elevation.lg` so it hovers decisively above scrolling track lists.
- **Text:** `text.primary` for album titles, track titles, and active lyric lines; `text.secondary` for editorial notes, durations, metadata badges, and upcoming/past lyric lines.

## Typography
- **Display (`h1`):** Tight-tracked bold sans for album and playlist titles; always left-aligned beside the cover artwork.
- **Artist & Section Headers (`h2`, `h3`):** Semibold, medium tracking; artist link uses the harmonized artwork accent color.
- **Lyrics Display:** Expressive `1.5rem`–`1.75rem` bold sans with `1.22` line height; active sung line sits at full `text.primary` with a soft glow, inactive lines step down to `0.34` opacity and brighten on hover for click-to-seek.
- **Technical Metadata (`monospace`):** Used for track durations, sample rates / bit depth (`24-bit / 192 kHz ALAC`), and codec badges (`Lossless`, `Dolby Atmos`) with tabular numerals so columns align cleanly.

## Layout & Spacing
- **Three-Zone Desktop Shell:**
  1. **Left Rail (220–248 px):** Floating translucent sidebar with primary destinations (`Home`, `New`, `Radio`), `Pins` (compact rounded thumbnails), `Library`, `Playlists`, and bottom profile pill.
  2. **Main Stage (Flexible center):** Top floating toolbar (back pill on left; share, overflow, and `Find in Playlist` glass pill on right), album/playlist hero (220–240 px square artwork with ambient drop glow, title, artist, audio quality metadata, editorial blurb, and Play / Shuffle / Add controls), followed by an airy track list.
  3. **Right Lyrics / Queue Companion (320–380 px, toggleable):** Tinted by the ambient album wash rather than a separate matte gray slab, keeping synced lyrics or Up Next close without feeling boxed in.
- **Floating Now Playing Dock:** Centered near the bottom edge of the Main Stage (floating `16px` above the window bottom) with artwork thumbnail, track/artist, transport controls, inline scrub bar, and trailing lyrics/queue/audio-quality/volume controls.
- **Breathing Room:** Pad containers strictly with `spacing` tokens (`lg` / `xl` around the hero, `md` between zones, `sm` inside pills). Keep vertical track rows generous (`44px`–`48px`) using soft rounded hover capsules instead of heavy horizontal rules between every song.

## Elevation & Depth
- Establish depth through **luminosity and hairline specular rims**, not heavy black outlines.
- **Level 0 (Canvas):** `neutral.background` + radial ambient album wash.
- **Level 1 (Sidebar & Lyrics Panel):** Subtle translucent tint with hairline separator (`neutral.border`).
- **Level 2 (Artwork Hero & Interactive Pills):** `elevation.sm`–`elevation.md` plus a crisp `1px` top-lit glass rim.
- **Level 3 (Floating Now Playing Dock & Popovers):** `elevation.lg` + `neutral.overlay` frosted fill + bright inner top highlight so it floats cleanly above scrolling tracks.

## Shapes & Corners
- **Artwork:** `rounded.md` (`14px`) for hero cover art with a subtle `1px` inner glass stroke so dark edges never melt into the canvas; `rounded.sm` (`8px`) for mini-player and pin thumbnails.
- **Track Rows & Sidebar Items:** `rounded.md` (`12px`–`14px`) pill-like highlight on hover/active state.
- **Floating Chrome & Action Controls:** `rounded.full` for the Play button, Shuffle/Add icon buttons, search bar, top toolbar pills, and the floating Now Playing dock.

## Animation
- **Alcove-Inspired Tactile Motion:** Fast, springy, zero-sluggishness feedback (`140ms`–`220ms` ease-out / spring curve).
- **Hover & Press:** Glass pills subtly brighten their fill and specular rim on hover and compress gently (`scale(0.98)`) on press.
- **Ambient Crossfade:** Changing albums or tracks smoothly crossfades the background ambient wash and adaptive accent hue (`350ms`–`500ms`) so transitions feel organic, never jarring.
- **Lyrics Focus:** Active lyric lines ease smoothly into full opacity and scroll gently to the upper-third focal zone.
- **Accessibility:** When Reduce Motion is active, replace spring/crossfade motion with instant state transitions. When Reduce Transparency is active, raise `surface` and `overlay` opacity to `>= 0.94` while preserving specular borders and subtle artwork tinting.

## Components
- **Primary Play Pill:** High-contrast pill (`text.primary` fill with inverted text in dark mode, or harmonized accent fill) with crisp play icon and subtle press scale; flanked by circular `glass.pill` Shuffle and Add buttons.
- **Track Row:** Borderless by default (subtle alternating or ultra-faint hairline only where needed). Hovering reveals a rounded glass row capsule and swaps the track number for a play glyph; the currently playing row displays a gentle animated equalizer glyph tinted with `brand.accent`.
- **Quality Badges:** Minimal inline monochrome capsules for `Dolby Atmos` and `Lossless` / `Hi-Res Lossless` with hover tooltips showing exact stream details (e.g. `ALAC · 24-bit / 96 kHz`).
- **Floating Glass Search / Filter Input:** `rounded.full` translucent pill with subtle border that brightens to `brand.accent` on focus.
- **Textless Icon Buttons:** Always provide concise tooltips and crisp focus rings.

## Rules
- Anchor every color, radius, spacing, and typography value in `cortland-ui::theme` to tokens in this document.
- Keep the visual appearance uniform across macOS, Windows, and Linux; use native backdrop APIs only to enhance translucency without diverging geometry or colors.
- Harmonize active accents and ambient backgrounds with the active artwork while enforcing WCAG AA text contrast on all readable text.
- Replace heavy horizontal track-row dividers with airy spacing and rounded hover pills.
- Provide hover, active, focus, empty, and loading states for every interactive control.
- Respect Reduce Transparency and Reduce Motion system preferences globally.
