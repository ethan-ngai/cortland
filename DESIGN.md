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
      light: "oklch(0.99 0 0 / 0.72)"
      dark: "oklch(0.17 0 0 / 0.56)"
    overlay:
      light: "oklch(0.995 0.004 65 / 0.86)"
      dark: "oklch(0.19 0.018 16 / 0.76)"
    frosted:
      light: "oklch(0.995 0 0)"
      dark: "oklch(0.19 0 0)"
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
    favoriteHeart:
      light: "oklch(0.54 0.205 26)"
      dark: "oklch(0.72 0.205 24)"
    favoriteStar:
      light: "oklch(0.55 0.118 90)"
      dark: "oklch(0.86 0.155 94)"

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
  nowPlayingTitle:
    fontSize: "14px"
    fontWeight: "500"
    lineHeight: "16px"
  nowPlayingArtist:
    fontSize: "12.5px"
    fontWeight: "400"
    lineHeight: "14px"

rounded:
  sm: "6px"
  md: "12px"
  lg: "20px"
  dock: "37.5px"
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
Cortland is a quiet, intimate listening room: real-time Apple Liquid Glass fused with Alcove's dark-first minimalism. A native full-Retina GPU ambient gradient derived from the active album cover or artist portrait flows edge-to-edge behind a flush translucent sidebar, seamless floating Liquid Glass toolbar pills, an editorial album or artist hero, uncluttered track lists, pure floating lyrics, and one signature Alcove-compact floating Now Playing dock.

Use references to tune specific details such as spacing and hierarchy within Cortland's own visual language. Keep frequently used controls easy to scan, with compact text and generous glyphs. Start typography adjustments from the established size and tune in small increments.

## Colors
- **Native GPU Ambient Canvas:** Rendered as a full-Retina `155°` GPU `linear_gradient` sampled from the darkroom-graded top and bottom tones of the active album cover or artist portrait—silky smooth with native shader dithering, zero upscaled-PNG banding or block artifacts, and spring-crossfaded on every switch.
- **Search Results Canvas:** The full results page crossfades to a neutral slate palette. The search preview sits over the current page’s artwork colors.
- **Fixed Uniform UI Accent vs. Adaptive Atmosphere:** Interactive icons, sidebar accents, artist links, and active shuffle/save states use Cortland's fixed warm coral-rose default (`DEFAULT_ACCENT_RGB = [236, 128, 122]`, derived from *Angel*) so iconography stays consistent across the entire library. Play/pause glyphs and active-track row indicators remain neutral (`row_active`, preserving inset dividers and popularity dots), while the **ambient backdrop** and **6-bar Alcove-style animated waveform** (masked over each album's 2D blurred spatial cover gradient) adapt dynamically to the active record.
- **Crystal-Clear Liquid Glass with Luminance-Adaptive Readability:** Liquid Glass surfaces are optically clear over dark backdrops (no smoked dark tint) while applying a per-pixel **luminance-adaptive readability shoulder** in the GPU shader: dark pixels pass through untouched, while bright highlights underneath (`luma > 0.34` in dark mode, e.g. white album covers or bright studio walls) smoothly compress into a translucent mid-tone ceiling (`~0.51` luma) so white foreground text and icons remain legible everywhere (and symmetrically lift dark backdrops in light mode).
- **Zero Chrome Noise:** No status dots, no boxed lyric callouts, and no developer monospace badges. Explicit marks use a shared squircle with a 59% opaque neutral fill (`explicit_badge_fill`) and a rounded E cutout that shows the background. Use an opaque fill with Reduce Transparency. Place the badge after explicit song and album titles. Compact badges measure `0.625rem` with a `0.375rem` gap. In wrapping titles, place the `0.68em` badge inline with the last word, with a `0.38em` inset.

## Typography
- **Cal Sans (`Cortland Sans Display` / `Cortland Sans UI`):** Cal Sans v2.020 with `GEOM=60`, `SHRP=100`, `YTAS=755`, and `ital=0` across all faces. Display uses `opsz=32` and UI uses `opsz=24`. Both use `wght=400/485/585/680` and Cal Sans’s default OpenType shaping so the geometry setting governs letterforms. Track indices, durations, and dock timestamps use tabular numerals (`tnum`).
- **Editorial Album & Artist Heroes:** Album titles at `26px–34px` semibold paired with clickable coral-accent artist links (`17.5px–22px`) and inline metadata (`Alternative · 2026 · Dolby Atmos · Lossless`). Artist page names step up to `44px–52px` bold display with tight `-0.025em` tracking.
- **Album footer:** Align muted metadata with the track list. Place the Apple Digital Master mark on its own line when present, with a small gap before the release date, song count and runtime, and copyright. Use compact `0.8125rem` type and let long copyright lines wrap.
- **Stable-Layout Floating Lyrics:** Confident `24px–26px` bold active lines (`0.96` luminance) with smaller inactive lines (`0.22–0.32` luminance, warming on hover) sized without reflowing or shifting neighboring lines, ending with quiet songwriter credits (`Written by ...`).
- **Lyrics empty state:** Center a muted `2rem` outline lyrics glyph above the status message.
- **Songwriter credits:** Float compact, regular-weight text directly on the ambient canvas. Adjust its tone as the canvas changes.

## Layout & Spacing
- **Edge-to-Edge Continuous Atmosphere:** No opaque vertical dividing walls between the main stage and companion panel.
- **Flush Full-Height Sidebar (Left, `184px–224px`):** Anchor a neutral translucent wash and `1px` hairline to the window edge. The ambient canvas supplies the visible hue. The collapsed rail centers its icon-only controls.
- **Seamless Window Chrome:** Float Back and Share/More over the full-height stage. On macOS, place native traffic lights in the continuous top-left canvas with a spring-driven sidebar tint and divider fade as the rail collapses and expands. Keep that area free of a visible titlebar or glass bubble.
- **Progressive Scroll-Edge Blur** fades overflowing content into its local surface at the top, bottom, left, and right of every scroll viewport. Soften text and image detail first, then blend the remaining color into the local surface. Once detail is fully softened, exclude the obscured content from pointer hit testing for hover and presses while allowing scroll gestures. Never hard-clip scrolling content at a visible edge. Use the shared scroll-edge component for stages, shelves, sidebars, settings, sheets, and popovers. Show the fade only where more content can scroll into view, and clear it at the scroll limit. Keep the bottom fade shallower than the top in full-height scroll surfaces. Stages use `58px` at the top and `42px` at the bottom. Lyrics use `54px` at the top and `52px` at the bottom. The docked queue uses `54px` at the top and `38px` at the bottom. The fullscreen queue scales both fades with its padding, capped at `42px` at the top and `30px` at the bottom. Use shorter fades in compact surfaces. Browse shelf viewports reach both edges of the stage. Headings and paging controls align with the page gutter, as do the first and last cards of overflowing shelves at their respective scroll limits. Use a color fade on renderers without backdrop blur.
- **Artist Page — Atmospheric Editorial Portrait Stage:** Replaces Apple Music's disconnected floating circular headshot with an asymmetric, edge-feathered editorial portrait hero. The artist's studio portrait sits cleanly framed on the right/upper stage with wide analytical alpha feathering along its left and bottom edges so it melts organically into the portrait-derived ambient canvas—allowing the artist name, optional `"Upcoming Concerts"` glass pill, and primary `Play` / `i` / Favorite Liquid Glass actions to anchor effortlessly on the left with high contrast, while the portrait's warm tones refract live behind the top-right toolbar pills. Below the hero: a two-column split of **Latest Release** (squircle cover + release date + track count + `+` glass button) and **Top Songs** (2-column × 3-row spring-animated compact song rows with horizontal paging), followed by full-width **Albums** and **Singles & EPs** squircle shelves.
- **Upcoming Concerts:** Fade in the artist’s calendar pill and shared shelf together. Both the pill and shelf heading open the full listing, even when the preview fits. Use three dates per column, with a coral month over a tabular day, city above venue, and weekday above local time. In the schedule, pair a circular portrait with the title and artist link. Group dates by venue-local month and year, use the weekday above each day, and align times to the trailing edge. Keep rows on the ambient canvas with inset hairlines. Preserve the original listing text when date information is incomplete.
- **Artist wordmarks** crossfade from the left-aligned name into a mark up to 1.88 times the display type size and 42rem wide. Preserve the original colors and give the diffuse contrast shadow room to fade beyond the mark. Reserve the portrait for pages whose wide artwork is absent or unavailable. Start the wordmark as soon as the header identifies it. Reduce Motion swaps the title immediately.
- **Wide artist artwork:** As source artwork gets taller from 16:9 to square, give the photo more height before the bottom blur and move the title down with it. Cap the extra height at 150 logical pixels on large displays. Keep square and portrait photos top-aligned and concentrate shading behind the title. Progressively soften the lower edge into the same aligned color spill as fullscreen lyrics. Keep artwork sharp against the right window border. Fade both artwork and spill at the right edge in sync with the Lyrics or Queue panel as it opens and closes. Sample the spill and stage gradient from the visible crop of each displayed frame. Motion artwork loops silently over its preview. With Reduce Motion, show the still.
- **Fullscreen Now Playing:** Let landscape artwork feather across its right and bottom edges into a cover-aligned spill and a soft window-wide gradient. Draw both from the displayed artwork frame. Keep the portrait cover sharp at the top and sides with a bottom-only fade. Extend desktop fullscreen lyrics to the top and bottom of the window. Use the shared companion scroll fades for overflowing lyrics. Give the desktop transport room to span its column and grow its controls with screen height. Use the still with Reduce Motion and the theme surface when ambient backdrop is disabled.
  - Let the sharp cover fill the top-left of a height-bounded composition. When transport and a readable companion fit side by side, place the controls below the cover so they clear its edges. As vertical space runs out, center a compact player beside the companion. When the columns run out of width, use a portrait player with consistent side gutters and controls inside the display safe area. Let the cover fill the width when it fits, with the title near its bottom fade. Keep the controls anchored across Artwork, Lyrics, and Queue. Use a prominent play and skip row, a full-width volume row, and a separate row for shuffle, repeat, and companion toggles. With a companion open, put a sharp thumbnail beside the title and keep the active lyric near the center of the reading area. On short, wide screens, share one row between volume and companion toggles. With the companion closed, expand the cover and center the controls in the available space beside or below it. Give lyrics a wider reading measure than the queue. Hold the reading column steady as it opens and match scroll fades to the visible artwork spill.
  - Grow fullscreen typography gradually with logical screen height. Use extra width to fit more words per line and bound text growth so the transport and queue stay readable. Apply the listener’s lyric text-size preference on top of this scale.
- **Personal mixes:** Use 3:4 portrait artwork with a three-line caption over a lower contrast scrim. Loop the portrait artwork silently while the card is mostly visible. With Reduce Motion, show its still frame.
- **Signature Floating Now Playing Dock:** `76px`-tall Liquid Glass surface with nearly semicircular ends (`rounded.dock`, `37.5px`) and `420px–700px` responsive width, hovering `18px` above the bottom edge. Tight outer insets give the transport and utility controls room to flank the flexible track and scrub area. The artist line aligns with the bottom of the `36×36` squircle artwork, above a continuous hairline scrub bar with medium-weight tabular timestamps. Use opaque neutral gray for the artist and timestamps. The glass interior compresses backdrop tones that approach the foreground, preserving artwork hue and the specular rim. Play/pause and skip glyphs are `24.5px–27px` and `20.5px–22.5px`. Lyrics, queue, and volume glyphs are `18.5px`.
  - Center a small upward chevron on the dock’s horizontal centerline with a `0.25rem` top inset. Reserve its hit area above the track details. Reveal it on dock hover and open the fullscreen player on one click.
- **Stable Layout During Interaction:** Reserve room for shelf arrows. Opening or closing lyrics may change available width. Keep artist shelves vertically anchored through the transition.

## Elevation & Depth
- **Level 0:** Seamless full-bleed native GPU ambient gradient canvas.
- **Level 1:** Flush full-height translucent sidebar with `1px` hairline divider and progressive top/bottom scroll-edge blur.
- **Level 2:** Continuous squircle artwork (`elevation.md`), interactive Liquid Glass toolbar/hero pills (`elevation.sm`), and editorial/bio Liquid Glass sheets.
- **Level 3:** Floating Now Playing dock (`elevation.lg` + real-time GPU refraction) hovering over scrolling tracks and artist shelves.

## Shapes & Corners
- **App-wide:** Use continuous squircles for softened rectangles, including cards, sheets, row states, controls, badges, tooltips, and onboarding. Fills, borders, shadows, clips, and glass refraction share a `p = 4.6` superellipse profile that eases to a circular arc as opposing corners meet. The GPUI `rounded` values specify corner extent. Use square edges for flush layout boundaries.
- **Album & Playlist Artwork:** Pre-masked into a **true continuous Apple squircle** (`p = 4.6` superellipse, `16%` corner radius) with no outline across hero covers, album shelves, song rows, sidebar pins, and the Now Playing dock.
- **Artist Portraits:** Use the shared circular artwork treatment for artist rows, cards, recommendation headings, menus, and bio sheets. Use edge-feathered artwork for the artist page’s editorial hero.
- Clip animated album covers to the same squircle in the renderer. Fade in the loop quickly over the static cover once a frame is ready.
- Fill artwork frames edge to edge while preserving image proportions. Trim baked letterboxing before cropping to the frame. Size station artwork in cover shelves and compact rows to its visible aspect ratio at the shared artwork height.
- **Album and Playlist Card Play:** Large clickable cards reveal a circular clear Liquid Glass play control at the lower-right of the artwork on hover or play-button focus. The glass stays visible while held and springs back on release.
- **Hover Track, Song & Sidebar Rows:** `rounded.md` (`9px–10px`).
- **Editorial Sheets:** Continuous squircle (`rounded.lg`, `20px`).
- **Music Action Icons:** Match Apple Music conventions across menus, buttons, and gestures. Use the play marker at the top of the list for Play Next and at the bottom for Play After or Add to Queue. Use a list with a plus badge for Add to Playlist and a plain plus for Add to Library. Use the Favorite icon selected in Appearance across favorite controls and Favorite Songs. Render each action through its shared Cortland glyph.
- **Application Menu Bar:** Use the macOS system menu and an in-window row on Windows and Linux. Float compact labels and caption controls on the continuous ambient canvas. Fade the sidebar tint and divider in below the menu. Use neutral pill highlights and match dropdown surfaces to Cortland’s settings controls. Let the Linux compositor provide window buttons when it supplies decorations. Use F10 to focus the row and Escape to return focus. Hide the row in the fullscreen player.
- **Item Context Menus:** Use Tinted Liquid Glass with a `1.625rem` corner extent capped at a quarter of the shorter side and a `0.625rem` horizontal and `0.375rem` vertical inset. Fit the panel to the widest row up to `20rem`. Truncate longer labels and subtitles with an ellipsis. Set labels in Cortland Sans UI Regular at `0.8125rem`, with `1.875rem` rows and leading `1rem` action icons. Group playback and queue shortcuts at the top, and favorites, recommendation feedback, and sharing at the bottom. Use `2rem`-high icon bars with tooltips and accessible labels for every action, including disabled ones. Use subtle `1px` dividers with `0.25rem` of space on both sides. Show `1.25rem` destination artwork in navigation, playlist, and Play After rows. Show the entity name as a `0.6875rem` secondary-text subtitle in `2.5rem` Play After, Move After, Go to Album, and Go to Artist rows. Open the playlist submenu with a `0.25rem` gap beside its trigger and flip sides near the window edge. Use red for destructive actions and mute disabled actions. Open immediately from local item metadata.
- **Search Results:** Use continuous squircle cards for Top Results and inset dividers between song rows.
- **Browse Cover Tiles:** Scale the shared shelf card size by `1.1` within the available width. Set titles at `0.7865rem` and subtitles at `0.6881875rem`, with a `0.0625rem` gap between them.
- **Song Cards:** Use the compact song-row typography for artwork captions. Place the artist directly below the title and show the shared explicit badge alongside explicit titles.
- **Playlists:** Show only the title below the artwork on tiles for playlists the listener owns. Sample the stage backdrop from the playlist cover. Use the song’s album cover in the track row and Now Playing. Share the tight title and subtitle spacing across song rows and center the text slightly below the artwork midpoint. Place the artist below the title and collapse the album column when space is tight.
- **Primary Play Pill & Toolbar Controls:** `rounded.full`.
- **Global Search:** Use a Liquid Glass pill for the field. Round the preview with up to `5rem` corners and a `1rem` content inset. Indicate focus with the field’s icon and caret. Center the icon on the collapsed rail.

## Navigation & Playback

- Use the global search above Home as the search entry point. Clicking the field or pressing Cmd/Ctrl+F focuses it. Show a visible caret and preview suggestions and artwork matches as the query changes. Enter or the expanded magnifier opens the full results page.
- Place Back and Forward beside the sidebar toggle. Both restore the destination, submitted query, and page scroll position. Dim each arrow when its direction is unavailable.
- The sidebar springs between its expanded width and a 64px icon rail.
- Artist and search shelves share horizontal scrolling and paging. Keep the full section reachable by scrolling and show paging arrows only on overflow. When content exceeds two shelf widths, make the heading a link to the full section with a chevron. Tint the chevron on hover and keep the heading background clear.
- Home and detail pages share recommendation headings. Place a borderless squircle cover to the left of the album title and its muted “More Like” label. Use a circular artist portrait sized to the title line beside “[Artist] Fans Like.” On Home, the heading opens its album or artist. Align the chevron with the title.
- Horizontal swipes over a shelf stay with that shelf through momentum, including at its edges. Vertical swipes scroll the page.
- Music videos use 16:9 squircle artwork across shelves. In mixed shelves, widen video cards to match the height of adjacent square covers. In compact rows, keep the artwork height consistent across media types. Song and video tiles share the dimmed artwork and play, pause, and waveform transitions used in song rows.
- The album Shuffle action starts playback with shuffle enabled. The dock toggle changes the queue order without interrupting the current song.
- The outline favorite icon appears beside the title on dock hover and uses `text_secondary` until the favorite button is hovered. A favorited song keeps its filled icon visible. Apply feedback to the glyph on a clear background. A compact badge before the utility controls identifies active Dolby Atmos or Lossless playback.
- Center the clear Liquid Glass Cortland ribbon without its background in the full dock when no song is loaded. Crossfade it with the track content as a song loads, honoring Reduce Motion. Show artwork, metadata, scrubber, timestamps, and the playback-quality badge only for a loaded song.

## Playing Next

- Right-align the infinity toggle in the Playing Next heading. Draw and retract its diagonal slash as Autoplay switches off and on. Lead the Autoplay section heading with an infinity glyph. Put destructive trash icons at the trailing edge of sections with rows.
- Group the regular-weight source name with its artwork. Center the repeat count when the source runs out of upcoming rows. Repeat One shows the current song with a centered status below it. Center the empty-state message when there is no continuation.
- Use the same position springs, staggered reveals, and reorder gestures for Autoplay and upcoming rows. Keep Autoplay moves within its section.
- Open at Playing Next. Scroll upward through a short resisted spring to reveal the History heading and clear button below its artwork rows. History has no reorder controls. Reduce Motion scrolls directly.

## Selection & Dragging

- One list owns the selection at a time. Tint selected rows with `accent_soft`. Merge neighboring selected rows into one shape with no seams, dividers or inner corners. Click plays, the platform modifier toggles and Shift extends. A drag, menu or shortcut on a selected row applies to the whole selection.
- Float the selection bar and the edit notice above the dock as clear glass pills. The bar shows the count, the full right-click menu and a clear button. Do not repeat menu actions in it. Give every reversible change an Undo in its notice, and record it in the one shared history so the shortcut reaches it too. The fullscreen player shows the notice at the top, clear of its controls and lyrics.
- Fade a pill and its glass together, faster out than in. When its label changes, resize the pill and fade in the new label.
- Lift a drag as a compact opaque chip with up to three stacked covers, the title, a count and the action a drop would take. Dim the rows it came from.
- Mark an insertion point with a 2px accent line and any other destination with an accent ring. Mark only places that would accept the drop, and dim playlists that would not. Prefer the innermost destination.
- Autoscroll near list edges. Open a playlist or the queue after a 700ms hold. Escape cancels without changes.
- Slide rows to their new places after a move. Reduce Motion places them directly.

## Animation
- **Lyrics:** Ordinary words rise about 0.085em on a shared baseline throughout the timing sweep. During a sustained note, letters rise and grow gradually in singing order, with a soft glow. Auto-follow settles the active lyric 70% up the viewport with a soft focus crossfade and a 16ms row stagger. Instrumental dots spring open in the lyric flow and collapse completely as vocals return. Reduce Motion removes lift and layout travel.
- **Album and playlist loading:** Wait 180 ms before showing the spinner. Fade newly loaded songs in quickly from top to bottom, preserving the positions of rows already visible. With Reduce Motion, show songs immediately.
- **Dock track details:** Cover, title, and artist crossfade independently when their displayed values change. Reduce Motion displays the current details immediately.
- **Dock controls:** Previous sends its glyph left and Next sends its glyph right, with a fresh copy arriving from behind in the same direction. Reduce Motion suppresses the swap. Use a compact gap between pause bars. Swiping up on sliders moves the thumb right and swiping down moves it left. Keep scroll momentum restrained and reset scrub momentum on track changes.
- **Playback Indicators:** Share playback indicators across song appearances by playback ID or recording code (ISRC). Keep each appearance's assigned artwork. When it has no artwork, prefer the recording's standard album cover. Dim current-song artwork through the full squircle mask, including its corners. Show the waveform while playing at rest and spring-crossfade to Pause on hover. Use the same play/pause transition for playback changes across song rows and transport controls.
- **Overlay Dismissal:** Start closing immediately and keep the exit lightweight so the stage and controls stay responsive. Use brief spring motion and keep dismissal work off the interaction path.
- **Context Menus:** Open from the trigger point. Prefer sides that fit and minimize overlap with visible companion content and playback controls. Keep submenus beside their trigger rows and shift them vertically into clear space. Put priority actions along the bottom when opening upward. Constrain both menu heights to the available space and scroll overflowing rows inside the menu. Dismiss on page scroll.
- **Motion & Interaction Invariant:** Every user interaction and every visible state change must animate via calibrated `gpui_kit::base::spring` transitions (structurally enforced by `no_unanimated_raw_hover_styles`), honoring `Reduce Motion` and `Reduce Transparency`. Dynamic lists (e.g., Playing Next queue) key springs by stable domain ID and reveal newly inserted items one-by-one as physical space opens.
- **Liquid Glass Icon Buttons:** The glass surface owns hover feedback for its icon buttons, including buttons inside layout wrappers. Keep icon size and background steady on hover. The Now Playing dock opts in to individual hover feedback.
- **Real-Time GPU Liquid Glass Optics**
  - **Framebuffer Snapshot & Light Frost** — Metal on macOS, Direct3D on Windows and wgpu on Linux sample the live UI behind glass and scroll edges. Metal uses a separable Gaussian blur. Direct3D and wgpu use a binomial filter with wider taps for menus. Keep scrolled text and covers softly recognizable. The optional `cortland-ui/baked-glass` feature uses cached artwork and color fades on renderers without framebuffer sampling.
  - **Tinted Glass:** Context menus diffuse underlying glyphs at a consistent scale across displays while preserving larger backdrop shapes. In dark mode, keep deep shadows neutral and let through warm and cool backdrop colors. Taper the narrow top glint around the shoulders, and keep the side edges quiet. Bend the backdrop inward through the bevel and draw nearby backdrop color into the narrow outer rim. In light mode, use a narrow top highlight with a faint outer ink hairline. The panel stays still while rows animate. Increase tint density with Reduce Transparency.
  - **Frosted Glass:** The search preview uses a light Gaussian backdrop blur that keeps underlying artwork recognizable, grayscale sampling, a neutral `glass_frosted` tint, and soft bevel lighting. Fade refraction to zero within 12 points of the edge so the interior samples the backdrop in place. Reserve the sharp edge highlight for clear glass.
  - **Convex Squircle Snell Refraction:** Squircle edge distance and normal with convex profile `h(t) = (1 - (1 - t)^4)^(1/4)` and **inward sampling (`base_uv - n * disp`)** using physical slab-height displacement so underlying text and artwork stretch and wrap realistically around curved edges and endcaps.
  - **Physical Optical Depth:** 3-channel Cauchy chromatic dispersion (`IOR = 1.43 / 1.50 / 1.59`), caustic light concentration along the inner bevel shoulder, Beer–Lambert path absorption, grazing-angle Fresnel environment bounce, `1.14×` optical vibrancy retention, and a crisp two-sided specular rim.
  - **Interactive Gel Motion:** Fixed outer layout slot (zero sibling jitter); press scales to `1.04` (`damping = 0.55`) and releases to `1.00` (`damping = 0.72`); smooth monotonic `tanh` drag elasticity; calibrated `+0.06` Gaussian internal touch glow tracking pointer during press and fading over `260ms` on release.

## Components
- **Loading indicator:** Use a thin ring with a rotating rounded arc and a muted track. Center page-level indicators in the viewport, outside the scroll flow. Keep inline indicators sized to their controls. With Reduce Motion, keep the arc still.
- **Tooltips:** Use short labels in borderless, opaque squircles with a `0.5rem` corner extent. Show the first after one second of hover. Choose placement from the control’s position. Prefer the inward side along the window edges, below controls in the upper third, and above controls elsewhere. Fade in gently in place and fade out quickly. When moving between triggers, start the new bubble at 25% opacity at its anchor and fade the surface and label in together. Reduce Motion applies every change immediately.
- **Primary Play Pill:** High-contrast solid pill (`38px` tall, `primary_button_bg` / `primary_button_fg`) with sculpted filled Play glyph flanked by `38px` circular Liquid Glass controls (`Shuffle`/`Save` on albums; `i` Info/Favorite on artist pages).
- **Continuous Sliders (`HairlineSlider`):** GPU-canvas hairline tracks (`2.5px–3px`) built on `gpui_base::Slider` with zero Taffy rounding jitter, spring hover thickening, and smooth thumb bloom. Precise scrolls use gentler steps, with extra damping after a gesture ends.
- **Animated Volume Icon (`VolumeIconButton`):** Rock-steady speaker cone with only the right-side acoustic waves or mute `X` sliding/fading in and out.
- **Album and Artist Links:** Opening an album from a song scrolls to that song, including through dock artwork, playlist album links, and song menus. Artist names open the artist. The dock song title opens its playback collection and scrolls to the song. Playlist song rows use tight title and artist spacing with separate artist and album links. Keep hover feedback and keyboard focus visible.
- **6-Bar Album Waveform (`AnimatedWaveform`):** Independent tall-swinging bars (`2.5pt` dot floor to `16.5pt` peaks) masked over the active album cover's 2D spatial color gradient. Over artwork, a soft, low-opacity shadow follows each bar to keep it legible over similar colors.
- **Favorite Icon:** Offer a star (default) and a heart in Appearance. Crossfade the selected shape. Filled stars stay yellow and filled hearts stay red. Outline icons stay neutral until the pointer enters the enabled control’s click target, then fade to their shape’s color. Track rows reveal the outline on row hover and use a spring pop when favorited.
- **Editorial & Artist Bio Sheets:** Use centered opaque sheets with a near-neutral gradient and a faint tint sampled from the relevant album cover or artist portrait. The card and scrim fade together on dismissal. Scroll long prose within the sheet and keep the close control visible. Preserve editorial emphasis and use the link accent for resolved catalog titles. Place all artist metadata below the imagery. A cake, music note, and map pin identify birth date, genre, and location without duplicate labels. Keep Top Songs on the artist page.
- **Settings Panel:** Quiet, flat, fully opaque two-pane sheet (`settings_surface` with zero gradients and zero transparency, `glass_dock_border`, soft elevation) over `sheet_scrim` with spring open/close transitions honoring `Reduce Motion` and `Reduce Transparency`. Reserve the coral brand accent exclusively for active `SettingsToggle` tracks and destructive/error states; keep navigation, segmented controls, selects, and badges quiet neutral.
  - **Left Rail:** Recessed neutral opaque rail (`settings_nav_bg`) separated by a `1px` `settings_card_border` hairline, containing a top search bar with `/` `SettingsKeycap` hint, grouped icon navigation (`SettingsNavItem` with neutral spring hover/active pill), and a pinned bottom account pill sharing the sidebar’s profile picture and name.
  - **Right Pane:** Sticky breadcrumb header using `display_font()`, an icon-only `Restore defaults` button with tooltip, and a `×` close button above scrollable `settings_section_header` headings and unboxed divider-separated setting rows (`1px` `row_divider` hairlines directly on `settings_surface`, no boxed cards).
  - **Row Controls (`settings_row` / `settings_row_rich`):** Left title + secondary description (with inline Dolby Atmos, Lossless, and Explicit `[E]` marks where applicable) paired with right-aligned spring-animated controls: `SettingsToggle` (thumb slide + `toggle_track_off` to `theme.accent` track interpolation with `Role::Switch`), `SettingsSegmented` (borderless neutral track with a flat, fixed-size selection pill. Slide on click or keyboard selection, follow a drag only after pointer travel, and keep label metrics constant), `SettingsSelect` (compact pill trigger opening a spring-animated anchored dropdown with flat opaque `settings_dropdown_bg` and neutral checkmarks), and `SettingsKeycap` (one borderless continuous squircle tile per key, grouped by chord).

## Rules
- Anchor every visual value in `cortland-ui::theme` to this document; never hard-code raw colors in views or components.
- Render browsing backdrops as native full-Retina GPU linear gradients derived from the active album cover or artist portrait. Fullscreen Now Playing uses a spatial color field with continuous GPU sampling.
- Use Clear Liquid Glass for controls, Tinted for context menus, and Frosted for search previews.
- Keep the sidebar flush and full-height with no floating card wrapper, and float top toolbars seamlessly over full-height scrollable stages with progressive scroll-edge blur.
- Pre-mask all album covers into true continuous Apple squircles (`p = 4.6`). Feather the artist page’s editorial hero artwork into the backdrop.
- Animate visible changes with calibrated springs keyed by stable domain IDs. Keep unchanged parts steady and honor `Reduce Transparency` and `Reduce Motion`.
