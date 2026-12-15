//! Pin an existing top-level window without reparenting or replacing it.
#[cfg(target_os = "macos")]
pub use crate::macos_window::set_pinned;

#[cfg(any(target_os = "windows", target_os = "linux"))]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub fn set_pinned(window: &impl HasWindowHandle, pinned: bool) -> bool {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        },
    };
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let level = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: The GPUI window owns the borrowed HWND for the duration of this call.
    unsafe {
        SetWindowPos(
            HWND(handle.hwnd.get() as *mut _),
            Some(level),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .is_ok()
    }
}

#[cfg(target_os = "linux")]
pub fn set_pinned(window: &impl HasWindowHandle, pinned: bool) -> bool {
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    // Wayland's xdg_toplevel has no always-on-top request. Leave stacking to the compositor.
    let RawWindowHandle::Xcb(handle) = handle.as_raw() else {
        return false;
    };
    request_above(handle.window.get(), pinned).unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn request_above(window: u32, pinned: bool) -> Result<bool, Box<dyn std::error::Error>> {
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};
    let (conn, _) = x11rb::connect(None)?;
    let root = conn.query_tree(window)?.reply()?.root;
    let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above = conn
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
        .reply()?
        .atom;
    let supported = conn.intern_atom(false, b"_NET_SUPPORTED")?.reply()?.atom;
    let capabilities = conn
        .get_property(false, root, supported, AtomEnum::ATOM, 0, 4096)?
        .reply()?;
    if !capabilities
        .value32()
        .is_some_and(|mut atoms| atoms.any(|atom| atom == above))
    {
        return Ok(false);
    }
    let event = ClientMessageEvent::new(32, window, state, [u32::from(pinned), above, 0, 1, 0]);
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
        event,
    )?
    .check()?;
    Ok(true)
}
