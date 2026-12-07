# AGENTS.md

## Git & Workflow
- Use conventional commits (`feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`) with optional crate scopes (e.g. `feat(ui): ...`, `fix(audio): ...`).
- Work on `dev` or short-lived feature branches branched from `dev`. Do not commit or push directly to `main`; merge `dev` into `main` via pull requests for releases.
- Commit finished work to `dev` before handing it back. Use separate conventional commits by domain and leave ongoing work uncommitted.
- Recent commits may be squashed or replaced only to fold away work that was undone or superseded. Preserve prior commits for incremental improvements.
- Local git hooks live in `.githooks/` (enforcing Conventional Commits, blocking direct commits/pushes to `main`, blocking secret files, and checking `cargo fmt`). Developers enable them once via `./scripts/setup-hooks.sh`.
- Never commit secrets, `.env` files, Apple Developer `.p8` keys, or user auth tokens.

## Architecture & Platform Boundaries
- **Language & Build:** Rust (2024 edition, Cargo workspace, `resolver = "3"`).
- **UI Framework:** `gpui-kit` with the `gpui-fast` feature enabled.
- **Cross-Platform Uniformity:** Cortland uses a single uniform visual language across macOS, Windows, and Linux (and future mobile/web) rather than diverging into separate OS aesthetics.
- **Crate Boundaries:**
  - `crates/cortland-core` — Platform-agnostic domain models, playback state machine, album-palette types, settings, and core traits (`CatalogProvider`, `PlaybackEngine`, `TokenProvider`, `SecretStore`). Must never depend on GPUI or OS-specific crates so web (`wasm32`) and mobile can share it.
  - `crates/cortland-apple` — Apple Music API client (catalog, library, search, word-synced TTML lyrics, auth token handling via `TokenProvider`). Platform-agnostic.
  - `crates/cortland-audio` — `PlaybackEngine` backends, including the FairPlay helper (`wrapper-lite`) client for Lossless (ALAC) and Dolby Atmos (EC-3/JOC), plus an in-memory/mock backend for UI development and tests.
  - `crates/cortland-platform` — OS-specific integrations strictly gated with `#[cfg(target_os = "...")]` (system media controls: Now Playing / SMTC / MPRIS, keychain/credential storage, optional native backdrop hooks).
  - `crates/cortland-ui` — Shared GPUI (`gpui-fast`) + GPUI Kit design system, components, and views.
  - `apps/cortland-desktop` — Thin native desktop entry point for macOS, Windows, and Linux.
- `unsafe` code is denied workspace-wide and may only be allowed locally in narrow FFI/platform bridge modules with explicit `// SAFETY:` comments.

## Design System & Styling
- Anchor every UI decision to [DESIGN.md](./DESIGN.md) at the repository root.
- Aesthetic target: **Atmospheric Liquid Glass** — a uniform hybrid of Apple Liquid Glass and Alcove's crisp, tactile minimalism, warmed with ambient album-artwork color washes so the app feels personal rather than corporate.
- Read all colors, glass materials, radii, spacing, and typography from `cortland-ui::theme` semantic tokens; do not hard-code hex/RGB literals in views or components.
- Prefer GPUI `rem`-based spacing helpers over raw `px(...)` except for hairline specular borders and exact chrome dimensions.
- Respect Reduce Transparency and Reduce Motion preferences.

## Motion & Interaction Invariant
- **Every user interaction and every visible state change must be animated** via calibrated `gpui_kit::base::spring` transitions (respecting `Reduce Motion`). Never leave interactive controls, list updates, tab switches, panel toggles, or icon state changes as instant hard cuts.
- **Use shared spring primitives** (`LiquidGlass`, `SpringIconButton`, `PlayPauseButton`, `VolumeIconButton`, `HairlineSlider`, `SpringNavRow`, `SpringTrackRow`, `SpringQueueRow`) rather than raw static `.hover(...)` styling or un-animated conditional swaps.
- **Key dynamic list springs by stable domain ID** (e.g. `("queue-y", track.id)`), never by list index, so items smoothly glide to their new slots when lists reorder or advance.
- **Structural enforcement:** `cortland_ui::tests::no_unanimated_raw_hover_styles` runs as part of `cargo test --workspace` and rejects new raw `.hover(` calls in `crates/cortland-ui/src` unless explicitly justified with `// motion-ok:`.

## Verification Commands
Run before finishing any code change:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
