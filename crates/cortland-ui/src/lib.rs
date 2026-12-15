pub mod app;
pub mod artwork;
pub mod assets;
pub mod components;
mod labels;
pub use labels::sign_in;
pub mod liquid_glass_optics;
mod metadata;
mod shape;
pub mod theme;
pub mod views;

pub use app::{CortlandApp, MusicVideoHost, MusicVideoPlayback, MusicVideoSource, SavedPage};
pub use assets::{CortlandAssets, register_fonts};
pub use components::loading_indicator::loading_indicator;
pub use theme::{AppearanceMode, CortlandTheme};

/// A visible player can share the screen with a focused app. GPUI pauses
/// frame delivery for hidden windows independently of its focus throttle.
pub fn player_window_options(defaults: gpui_kit::WindowOptions) -> gpui_kit::WindowOptions {
    gpui_kit::WindowOptions {
        inactive_frame_interval: None,
        ..defaults
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    #[test]
    fn player_frame_policy_preserves_power_and_thermal_limits() {
        let defaults = gpui_kit::WindowOptions::default();
        let options = super::player_window_options(Default::default());
        assert_eq!(options.inactive_frame_interval, None);
        assert_eq!(
            options.low_power_frame_interval,
            defaults.low_power_frame_interval
        );
        assert_eq!(
            options.thermal_frame_interval,
            defaults.thermal_frame_interval
        );
    }

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    /// Structural guard enforcing AGENTS.md's Motion & Interaction Invariant:
    /// interactive elements must use spring-driven hover/state animations rather
    /// than raw instant `.hover(...)` styling (unless explicitly annotated `// motion-ok:`).
    #[test]
    fn no_unanimated_raw_hover_styles() {
        let relative = Path::new("src");
        let fallback = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let src_dir = if relative.join("lib.rs").is_file() {
            relative
        } else {
            &fallback
        };
        let mut files = Vec::new();
        collect_rs_files(src_dir, &mut files);
        assert!(!files.is_empty(), "could not find Cortland UI sources");

        let mut violations = Vec::new();
        for path in files {
            if path.file_name().and_then(|s| s.to_str()) == Some("lib.rs") {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let lines: Vec<&str> = content.lines().collect();
            for (idx, line) in lines.iter().enumerate() {
                if line.contains(".hover(") {
                    let prev_ok = idx > 0 && lines[idx - 1].contains("motion-ok:");
                    let same_ok = line.contains("motion-ok:");
                    if !prev_ok && !same_ok {
                        violations.push(format!("{}:{}: {}", path.display(), idx + 1, line.trim()));
                    }
                }
            }
        }

        assert!(
            violations.is_empty(),
            "Found un-animated raw `.hover(` calls (use spring primitives or annotate `// motion-ok:`):\n{}",
            violations.join("\n")
        );
    }
}
