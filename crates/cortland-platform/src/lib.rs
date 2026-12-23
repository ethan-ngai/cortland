#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod activity;
#[cfg(target_os = "macos")]
pub mod macos_window;
#[cfg(target_os = "macos")]
mod media_buffer;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod media_session;
#[cfg(target_os = "macos")]
pub mod music_video;
#[cfg(target_os = "macos")]
#[path = "share/macos.rs"]
pub mod share;
#[cfg(target_os = "windows")]
#[path = "share/windows.rs"]
pub mod share;
#[cfg(target_os = "macos")]
pub mod spatial;
pub mod video;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod window_level;
#[cfg(target_os = "windows")]
pub mod windows_shell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPlatform {
    MacOs,
    Windows,
    Linux,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub platform: TargetPlatform,
    pub supports_native_backdrop: bool,
    pub supports_system_media_controls: bool,
}

/// Open only the browser authorization host bound by this process.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub fn open_authorization_browser(port: u16) -> std::io::Result<()> {
    open::that_detached(format!("http://127.0.0.1:{port}/"))
}

/// Use one language preference for metadata and lyric translations, independently
/// of the subscriber's storefront.
pub fn preferred_locale() -> String {
    std::env::var("CORTLAND_LOCALE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(sys_locale::get_locale)
        .map(|tag| tag.trim().replace('_', "-"))
        .filter(|tag| !tag.is_empty())
        .unwrap_or_else(|| "en-US".into())
}

pub fn current_capabilities() -> PlatformCapabilities {
    #[cfg(target_os = "macos")]
    {
        PlatformCapabilities {
            platform: TargetPlatform::MacOs,
            supports_native_backdrop: true,
            supports_system_media_controls: true,
        }
    }
    #[cfg(target_os = "windows")]
    {
        PlatformCapabilities {
            platform: TargetPlatform::Windows,
            supports_native_backdrop: true,
            supports_system_media_controls: true,
        }
    }
    #[cfg(target_os = "linux")]
    {
        PlatformCapabilities {
            platform: TargetPlatform::Linux,
            supports_native_backdrop: false,
            supports_system_media_controls: true,
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        PlatformCapabilities {
            platform: TargetPlatform::Other,
            supports_native_backdrop: false,
            supports_system_media_controls: false,
        }
    }
}
