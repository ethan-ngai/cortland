//! Keep the trusted reply stream separate from all native library output.
#![allow(unsafe_code)]
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Write},
    sync::{Mutex, OnceLock},
};

static OUTPUT: OnceLock<Mutex<File>> = OnceLock::new();

#[cfg(unix)]
pub fn init() -> io::Result<()> {
    use std::os::fd::{AsFd, AsRawFd};
    let reply = io::stdout().as_fd().try_clone_to_owned()?;
    let null = File::options().write(true).open("/dev/null")?;
    for fd in [1, 2] {
        // SAFETY: null owns a valid fd and this is before loading the runtime or spawning threads.
        if unsafe { libc::dup2(null.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    OUTPUT.get_or_init(|| Mutex::new(File::from(reply)));
    Ok(())
}

#[cfg(windows)]
pub fn init() -> io::Result<()> {
    use std::os::windows::io::{AsHandle, IntoRawHandle};
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let reply = io::stdout().as_handle().try_clone_to_owned()?;
    for (fd, which) in [(1, STD_OUTPUT_HANDLE), (2, STD_ERROR_HANDLE)] {
        let null = File::options().write(true).open("NUL")?.into_raw_handle();
        // SAFETY: the process retains the NUL handle until exit. Redirect both
        // Win32 and CRT outputs before any SDK code can write to them.
        unsafe {
            if SetStdHandle(which, null) == 0 {
                return Err(io::Error::last_os_error());
            }
            let source = libc::open_osfhandle(null as isize, libc::O_WRONLY);
            if source < 0 || libc::dup2(source, fd) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    OUTPUT.get_or_init(|| Mutex::new(File::from(reply)));
    Ok(())
}

pub fn emit(value: impl Serialize) -> bool {
    emit_with(&mut Vec::new(), value)
}

/// Sends one complete line per write. The unbuffered pipe would otherwise
/// take a system call for every JSON token.
pub fn emit_with(line: &mut Vec<u8>, value: impl Serialize) -> bool {
    line.clear();
    if serde_json::to_writer(&mut *line, &value).is_err() {
        return false;
    }
    line.push(b'\n');
    let Some(mut out) = OUTPUT.get().and_then(|m| m.lock().ok()) else {
        return false;
    };
    out.write_all(line).is_ok()
}

/// The SDK retains background workers. Exit only this dedicated child
/// after flushing the final response, without running library destructors.
pub fn exit(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: no caller relies on this child running atexit handlers.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: target is the calling helper process only.
        unsafe {
            TerminateProcess(GetCurrentProcess(), code as u32);
        }
        std::process::exit(code)
    }
}
