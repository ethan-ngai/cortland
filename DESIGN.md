---
name: Cortland-LiquidGlass
description: Restrained, cross-platform hybrid of macOS Liquid Glass and Alcove's quiet dark-first precision, warmed by organic album-artwork and artist-portrait ambiance.

colors:
  brand:
    primary:
      light: "oklch(0.52 0.17 18)"
      dark: "oklch(0.75 0.14 18)"
    secondary:
      light: "oklch(0.46 0.10 20)"
      dark: "oklch(0.58 0.09 20)"
    accent:
      light: "oklch(0.42 0.15 18)"
      dark: "oklch(0.84 0.13 18)"
  neutral:
    background:
      light: "oklch(0.965 0.006 65)"
      dark: "oklch(0.115 0.006 260)"
    surface:
      light: "oklch(0.99 0.004 65 / 0.72)"
      dark: "oklch(0.17 0.016 16 / 0.56)"
    overlay:
      light: "oklch(0.995 0.004 65 / 0.86)"
      dark: "oklch(0.19 0.018 16 / 0.76)"
    border:
      light: "oklch(0.18 0.008 260 / 0.09)"
      dark: "oklch(1.0 0 0 / 0.10)"
    text:
      primary:
        light: "oklch(0.16 0.008 260)"
        dark: "oklch(0.95 0.004 260)"
      secondary:
        light: "oklch(0.45 0.008 260)"
        dark: "oklch(0.68 0.006 260)"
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
    fontFamily: "'Cortland Sans Display', 'Cortland Sans UI', '.AppleSystemUIFont', 'SF Pro Display', system-ui, sans-serif"
    h1:
      fontSize: "2.125rem"
      fontWeight: "600"
      lineHeight: "1.12"
      letterSpacing: "-0.015em"
    h2:
      fontSize: "1.375rem"
      fontWeight: "400"
      lineHeight: "1.22"
      letterSpacing: "-0.01em"
    h3:
      fontSize: "0.9375rem"
      fontWeight: "600"
      lineHeight: "1.30"
      letterSpacing: "0em"
  body:
    fontFamily: "'Cortland Sans UI', '.AppleSystemUIFont', 'SF Pro Text', system-ui, sans-serif"
    fontSize: "0.84375rem"
    fontWeight: "400"
    lineHeight: "1.48"
    letterSpacing: "0em"
  monospace:
    fontFamily: "'Cortland Sans UI', '.AppleSystemUIFont', 'SF Pro Text', system-ui, sans-serif"
    fontSize: "0.78125rem"
    fontWeight: "400"
    lineHeight: "1.40"
    letterSpacing: "0em"

rounded:
  sm: "6px"
  md: "12px"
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
  sm: "0 4px 14px oklch(0 0 0 / 0.22)"
  md: "0 12px 28px oklch(0 0 0 / 0.36)"
  lg: "0 18px 40px oklch(0 0 0 / 0.48)"
---

## Overview
Cortland is a quiet, intimate listening room: real-time Apple Liquid Glass fused with Alcove's dark-first minimalism. A native full-Retina GPU ambient gradient derived from the active album cover or artist portrait flows edge-to-edge behind a flush translucent sidebar, seamless floating Liquid Glass toolbar pills, an editorial album or artist hero, uncluttered track lists, pure floating lyrics, and one signature Alcove-compact floating Now Playing capsule.

## Colors
- **Native GPU Ambient Canvas:** Rendered as a full-Retina `155°` GPU `linear_gradient` sampled from the darkroom-graded top and bottom tones of the active album cover or artist portrait—silky smooth with native shader dithering, zero upscaled-PNG banding or block artifacts, and spring-crossfaded on every switch.
- **Fixed Uniform UI Accent vs. Adaptive Atmosphere:** Interactive icons, sidebar accents, artist links, favorite hearts, and active shuffle/save states use Cortland's fixed warm coral-rose default (`DEFAULT_ACCENT_RGB = [236, 128, 122]`, derived from *Angel*) so iconography stays consistent across the entire library. Play/pause glyphs and active-track row indicators remain neutral (`row_active`, preserving inset dividers and popularity dots), while the **ambient backdrop** and **6-bar Alcove-style animated waveform** (masked over each album's 2D blurred spatial cover gradient) adapt dynamically to the active record.
- **Crystal-Clear Liquid Glass with Luminance-Adaptive Readability:** Liquid Glass surfaces are optically clear over dark backdrops (no smoked dark tint) while applying a per-pixel **luminance-adaptive readability shoulder** in the GPU shader: dark pixels pass through untouched, while bright highlights underneath (`luma > 0.34` in dark mode, e.g. white album covers or bright studio walls) smoothly compress into a translucent mid-tone ceiling (`~0.51` luma) so white foreground text and icons remain legible everywhere (and symmetrically lift dark backdrops in light mode).
- **Zero Chrome Noise:** No status dots, no boxed lyric callouts, and no developer monospace badges. Explicit `"E"` marks use compact Apple-style rounded-square badges (`explicit_badge_bg` / `explicit_badge_fg`).

## Typography
- **Tuned Humanist Sans (`Cortland Sans Display` / `Cortland Sans UI`):** Cal Sans v2.020 instantiated with straight, Apple-like stylistic sets (`ss02`, `ss05`, `ss07`, `ss08`, `ss13`, `ss14`, `ss16`, `ss19`, `ss20`, `cv20`); numeric track indices, durations, and dock timestamps use OpenType tabular numerals (`tnum`) in the same sans face so columns align cleanly.
- **Editorial Album & Artist Heroes:** Album titles at `26px–34px` semibold paired with clickable coral-accent artist links (`17.5px–22px`) and inline metadata (`Alternative · 2026 · Dolby Atmos · Lossless`). Artist page names step up to `44px–52px` bold display with tight `-0.025em` tracking.
- **Stable-Layout Floating Lyrics:** Confident `24px–26px` bold active lines (`0.96` luminance) with smaller inactive lines (`0.22–0.32` luminance, warming on hover) sized without reflowing or shifting neighboring lines, ending with quiet songwriter credits (`Written by ...`).

## Layout & Spacing
- **Edge-to-Edge Continuous Atmosphere:** No opaque vertical dividing walls between the main stage and companion panel.
- **Flush Full-Height Sidebar (Left, `184px–224px`):** Anchored flush to the window edge with a subtle translucent wash and `1px` vertical hairline edge—no floating card container. Traffic lights nest cleanly at top-left.
- **Seamless Floating Top Toolbar:** Floated `.absolute().top_0()` directly over full-height scrollable stages so artwork, portraits, and tracklists scroll and refract live right behind the `<` back button, `Share | ...` capsule, and search pill—eliminating any horizontal toolbar cutoff seam.
- **Progressive Scroll-Edge Blur:** Top (`58px`) and bottom (`92px`) GPU backdrop-blur + subtle atmosphere dissolve fades scrolling content smoothly into the window borders instead of hard-clipping.
- **Artist Page — Atmospheric Editorial Portrait Stage:** Replaces Apple Music's disconnected floating circular headshot with an asymmetric, edge-feathered editorial portrait hero. The artist's studio portrait sits cleanly framed on the right/upper stage with wide analytical alpha feathering along its left and bottom edges so it melts organically into the portrait-derived ambient canvas—allowing the artist name, optional `"Upcoming Concerts"` glass pill, and primary `Play` / `i` / `Star` Liquid Glass actions to anchor effortlessly on the left with high contrast, while the portrait's warm tones refract live behind the top-right toolbar pills. Below the hero: a two-column split of **Latest Release** (squircle cover + release date + track count + `+` glass button) and **Top Songs** (2-column × 3-row spring-animated compact song rows with horizontal paging), followed by a full-width **Albums** squircle shelf.
- **Signature Floating Now Playing Dock:** `68px`-tall Liquid Glass squircle (`rounded 20px`, `420px–700px` responsive width) hovering `18px` above the bottom edge with enlarged sculpted transport controls, `42×42` squircle artwork + title/artist stacked above a full-width continuous hairline scrub bar with tabular current/total timestamps (no album name), right-side-only animated volume waves/mute X, and lyrics/queue toggles.

## Elevation & Depth
- **Level 0:** Seamless full-bleed native GPU ambient gradient canvas.
- **Level 1:** Flush full-height translucent sidebar with `1px` hairline divider and progressive top/bottom scroll-edge blur.
- **Level 2:** Continuous squircle artwork (`elevation.md`), interactive Liquid Glass toolbar/hero pills (`elevation.sm`), and editorial/bio Liquid Glass sheets.
- **Level 3:** Floating Now Playing dock (`elevation.lg` + real-time GPU refraction) hovering over scrolling tracks and artist shelves.

## Shapes & Corners
- **All Album Artwork:** Pre-masked into a **true continuous Apple squircle** (`p = 4.6` superellipse, `16%` corner radius, subtle `1.5px` inner glass catchlight) across hero covers, album shelves, song rows, sidebar pins, and the Now Playing dock.
- **Hover Track, Song & Sidebar Rows:** `rounded.md` (`9px–10px`).
- **Floating Dock & Editorial Sheets:** Continuous squircle (`rounded.lg`, `20px`).
- **Primary Play Pill, Search & Toolbar Controls:** `rounded.full`.

## Animation
- **Motion & Interaction Invariant:** Every user interaction and every visible state change must animate via calibrated `gpui_kit::base::spring` transitions (structurally enforced by `no_unanimated_raw_hover_styles`), honoring `Reduce Motion` and `Reduce Transparency`. Dynamic lists (e.g., Playing Next queue) key springs by stable domain ID and reveal newly inserted items one-by-one as physical space opens.
- **Real-Time GPU Liquid Glass Optics (macOS Metal pass + cross-platform fallback):**
  - **Framebuffer Snapshot & Light Frost:** Captures live underlying UI and applies a light `~2.5pt` separable Gaussian blur so scrolled text and covers stay softly recognizable through the glass.
  - **Convex Squircle Snell Refraction:** Exact rounded-rect/squircle SDF with convex profile `h(t) = (1 - (1 - t)^4)^(1/4)` and **inward sampling (`base_uv - n * disp`)** using physical slab-height displacement so underlying text and artwork stretch and wrap realistically around curved edges and endcaps.
  - **Physical Optical Depth:** 3-channel Cauchy chromatic dispersion (`IOR = 1.43 / 1.50 / 1.59`), caustic light concentration along the inner bevel shoulder, Beer–Lambert path absorption, grazing-angle Fresnel environment bounce, `1.14×` optical vibrancy retention, and a crisp two-sided specular rim.
  - **Interactive Gel Motion:** Fixed outer layout slot (zero sibling jitter); press scales to `1.04` (`damping = 0.55`) and releases to `1.00` (`damping = 0.72`); smooth monotonic `tanh` drag elasticity; calibrated `+0.06` Gaussian internal touch glow tracking pointer during press and fading over `260ms` on release.

## Components
- **Primary Play Pill:** High-contrast solid pill (`38px` tall, `primary_button_bg` / `primary_button_fg`) with sculpted filled Play glyph flanked by `38px` circular Liquid Glass controls (`Shuffle`/`Save` on albums; `i` Info/`Star` Favorite on artist pages).
- **Continuous Sliders (`HairlineSlider`):** GPU-canvas hairline tracks (`2.5px–3px`) built on `gpui_base::Slider` with zero Taffy rounding jitter, spring hover thickening, and smooth thumb bloom.
- **Animated Volume Icon (`VolumeIconButton`):** Rock-steady speaker cone with only the right-side acoustic waves or mute `X` sliding/fading in and out.
- **6-Bar Album Waveform (`AnimatedWaveform`):** Independent tall-swinging bars (`2.5pt` dot floor to `16.5pt` peaks) masked over the active album cover's 2D spatial color gradient.
- **Track Favorite Heart:** Filled coral-accent heart with spring overshoot pop when favorited; hollow outline heart fading in smoothly on row hover; completely hidden at rest when not favorited.
- **Editorial & Artist Bio Sheets:** Centered Liquid Glass overlay sheets with two-column metadata/editorial layout, full release date/bio, and smooth backdrop scrim fade.

## Rules
- Anchor every visual value in `cortland-ui::theme` to this document; never hard-code raw colors in views or components.
- Render ambient backdrops as native full-Retina GPU linear gradients derived from the active album cover or artist portrait—never upscaled low-res raster textures or geometric CSS blobs.
- Keep Liquid Glass optically clear with light frost and inward convex Snell refraction—never dark-tinted smoked glass.
- Keep the sidebar flush and full-height with no floating card wrapper, and float top toolbars seamlessly over full-height scrollable stages with progressive scroll-edge blur.
- Pre-mask all album covers into true continuous Apple squircles (`p = 4.6`), and integrate artist portraits via edge-feathered atmospheric editorial framing rather than floating circular cutouts.
- Animate every interaction and visible state change with calibrated springs keyed by stable domain IDs, honoring `Reduce Transparency` and `Reduce Motion`.
