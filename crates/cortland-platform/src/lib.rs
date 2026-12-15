#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod activity;
pub mod hevc;
#[cfg(target_os = "macos")]
pub mod macos_window;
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
