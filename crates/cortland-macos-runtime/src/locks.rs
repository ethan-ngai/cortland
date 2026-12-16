//! AArch64 Bionic and Darwin disagree on the layout of flock, the lock
//! constants and the file status flags. Keep the SDK's errno in sync too.
#![allow(unsafe_code)]
use std::ffi::{c_int, c_void};

#[derive(Clone, Copy)]
#[repr(C)]
struct GuestLock {
    kind: i16,
    whence: i16,
    start: i64,
    length: i64,
    pid: i32,
}

const _: () = assert!(size_of::<GuestLock>() == 32 && std::mem::offset_of!(GuestLock, start) == 8);
const TYPES: [i16; 3] = [libc::F_RDLCK, libc::F_WRLCK, libc::F_UNLCK];

impl GuestLock {
    fn to_host(self) -> Option<libc::flock> {
        Some(libc::flock {
            l_start: self.start,
            l_len: self.length,
            l_pid: self.pid,
            l_whence: self.whence,
            l_type: *TYPES.get(self.kind as usize)?,
        })
    }
    fn from_host(lock: libc::flock) -> Self {
        Self {
            kind: TYPES
                .iter()
                .position(|&kind| kind == lock.l_type)
                .map_or(-1, |index| index as i16),
            whence: lock.l_whence,
            start: lock.l_start,
            length: lock.l_len,
            pid: lock.l_pid,
        }
    }
}

fn guest_flags(flags: c_int) -> c_int {
    let mut out = flags & libc::O_ACCMODE;
    if flags & libc::O_APPEND != 0 {
        out |= 0o2000;
    }
    if flags & libc::O_NONBLOCK != 0 {
        out |= 0o4000;
    }
    out
}

// These are the C++ symbols of the pinned libc-shim. No C++ objects cross this ABI.
unsafe extern "C" {
    #[link_name = "_ZN4shim6bionic10sync_errnoEv"]
    fn sync_errno();
    #[link_name = "_ZN4shim6bionic12update_errnoEv"]
    pub(super) fn update_errno();
    #[link_name = "_ZN4shim6bionic25to_host_file_status_flagsENS0_17file_status_flagsE"]
    fn host_flags(flags: c_int) -> c_int;
}

fn fail(errno: i32) -> i32 {
    // SAFETY: Darwin returns the calling thread's errno storage.
    unsafe { *libc::__error() = errno };
    -1
}

unsafe fn lock(fd: c_int, command: c_int, arg: *mut c_void) -> c_int {
    if arg.is_null() {
        return fail(libc::EFAULT);
    }
    let ptr = arg.cast::<GuestLock>();
    // SAFETY: a guest lock operation passes one initialized Bionic flock.
    let Some(mut host) = unsafe { ptr.read_unaligned() }.to_host() else {
        return fail(libc::EINVAL);
    };
    // SAFETY: all three supported operations accept a pointer to a host flock.
    let result = unsafe { libc::fcntl(fd, command, &mut host as *mut libc::flock) };
    if result == 0 && command == libc::F_GETLK {
        // SAFETY: F_GETLK supplies a writable record, updated only on success.
        unsafe { ptr.write_unaligned(GuestLock::from_host(host)) };
    }
    result
}

// SAFETY: the host's file_lock_compat.h declares exactly this entry point.
#[unsafe(export_name = "_Z13android_fcntliiPv")]
pub(super) unsafe extern "C" fn android_fcntl(fd: c_int, cmd: c_int, arg: *mut c_void) -> c_int {
    let value = arg as isize as c_int;
    // SAFETY: use the argument type corresponding to each Darwin fcntl
    // operation. The wrapper owns the thread-local guest errno translation.
    unsafe {
        sync_errno();
        let result = match cmd {
            0 => libc::fcntl(fd, libc::F_DUPFD, value),
            1 => libc::fcntl(fd, libc::F_GETFD),
            2 => libc::fcntl(fd, libc::F_SETFD, value),
            3 => match libc::fcntl(fd, libc::F_GETFL) {
                -1 => -1,
                flags => guest_flags(flags),
            },
            4 => libc::fcntl(fd, libc::F_SETFL, host_flags(value)),
            5 => lock(fd, libc::F_GETLK, arg),
            6 => lock(fd, libc::F_SETLK, arg),
            7 => lock(fd, libc::F_SETLKW, arg),
            1030 => libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, value),
            _ => fail(libc::EINVAL),
        };
        update_errno();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translates_ranges_and_lock_types_without_truncation() {
        for kind in [-1, 0, 1, 2, 3] {
            let guest = GuestLock {
                kind,
                whence: 1,
                start: 1 << 40,
                length: -500,
                pid: 123,
            };
            if let Some(host) = guest.to_host() {
                let result = GuestLock::from_host(host);
                assert_eq!(
                    (
                        result.kind,
                        result.whence,
                        result.start,
                        result.length,
                        result.pid
                    ),
                    (kind, 1, 1 << 40, -500, 123)
                );
            } else {
                assert!(!(0..=2).contains(&kind));
            }
        }
    }
    #[test]
    fn status_flags_are_in_guest_numbering() {
        assert_eq!(
            guest_flags(libc::O_RDWR | libc::O_NONBLOCK | libc::O_APPEND),
            0o6002
        );
    }
}
