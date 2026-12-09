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
  - `crates/cortland-audio` — Rust `PlaybackEngine` backends for Lossless (ALAC) and Dolby Atmos (EC-3/JOC), plus an in-memory/mock backend for UI development and tests. Keep stream selection, fetching, decoding, and output in Rust. The upstream Apple binary runtime handles subscriber authorization and licensed sample decryption.
  - `crates/cortland-platform` — OS-specific integrations strictly gated with `#[cfg(target_os = "...")]` (system media controls: Now Playing / SMTC / MPRIS, keychain/credential storage, optional native backdrop hooks).
  - `crates/cortland-ui` — Shared GPUI (`gpui-fast`) + GPUI Kit design system, components, and views.
  - `apps/cortland-desktop` — Thin native desktop entry point for macOS, Windows, and Linux.
- `unsafe` code is denied workspace-wide and may only be allowed locally in narrow FFI/platform bridge modules with explicit `// SAFETY:` comments.

## Shared Primitives
- Before implementing or changing a behavior, search the workspace for existing implementations, primitives, and consumers. Reuse or extend the canonical implementation and check affected callers.
- Proactively extract the smallest shared primitive for reusable UI or behavior, even when it has a single caller today. Give shared mechanics, interaction state, and domain identity one owner. Keep feature-specific content and policy with the feature.

## Design System & Styling
- Anchor every UI decision to [DESIGN.md](./DESIGN.md) at the repository root.
- Aesthetic target: **Atmospheric Liquid Glass** — a uniform hybrid of Apple Liquid Glass and Alcove's crisp, tactile minimalism, warmed with ambient album-artwork color washes so the app feels personal rather than corporate.
- Read all colors, glass materials, radii, spacing, and typography from `cortland-ui::theme` semantic tokens; do not hard-code hex/RGB literals in views or components.
- Prefer GPUI `rem`-based spacing helpers over raw `px(...)` except for hairline specular borders and exact chrome dimensions.
- Respect Reduce Transparency and Reduce Motion preferences.

## Motion & Interaction Invariant

**Animate every user interaction and every visible state change**, including changes initiated by the app. Use shared motion primitives, honor Reduce Motion, and follow the [animation guidance in DESIGN.md](./DESIGN.md#animation).

## Verification Commands
- Keep `target/` for builds from the primary checkout. For temporary worktrees, archives, and probes, use one disposable Cargo target directory per task. Keep any `CARGO_BUILD_BUILD_DIR` override inside it and clean it up when the task ends, including after failed checks.
- Start temporary target directories empty. Copy out any results you need to keep before cleanup.

Run before finishing any code change:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
