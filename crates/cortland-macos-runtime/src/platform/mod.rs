//! Bionic platform symbols for the embedded Linux runtime.
#![allow(unsafe_code)]
mod records;
mod system;

use std::ffi::{c_char, c_void};

unsafe extern "C" {
    #[link_name = "_ZN4shim6bionic9set_errnoEi"]
    fn set_errno(error: i32);
    fn _tlv_atexit(destructor: unsafe extern "C" fn(*mut c_void), value: *mut c_void);
}

fn fail(error: i32) -> i32 {
    // SAFETY: set_errno updates the calling thread's Bionic and Darwin state.
    unsafe { set_errno(error) };
    -1
}

extern "C" fn unsupported() -> i32 {
    fail(38) // Linux ENOSYS
}

extern "C" fn unsupported_map() -> *mut c_void {
    unsupported();
    libc::MAP_FAILED
}

unsafe extern "C" fn memrchr(start: *const u8, byte: i32, len: usize) -> *const u8 {
    if len == 0 {
        return std::ptr::null();
    }
    // SAFETY: The guest supplies a readable range of len bytes.
    let bytes = unsafe { std::slice::from_raw_parts(start, len) };
    bytes
        .iter()
        .rposition(|&b| b == byte as u8)
        .map_or(std::ptr::null(), |i| start.wrapping_add(i))
}

unsafe extern "C" fn thread_exit(
    destructor: unsafe extern "C" fn(*mut c_void),
    value: *mut c_void,
    _: *mut c_void,
) -> i32 {
    // SAFETY: The runtime stays loaded through thread exit. Darwin invokes
    // the registered destructors on the same thread in reverse order.
    unsafe { _tlv_atexit(destructor, value) };
    0
}

extern "C" fn scope(_: *mut c_void, scope: i32) -> i32 {
    if scope == 0 { 0 } else { libc::ENOTSUP }
}

#[repr(C)]
struct ThreadAttr {
    flags: u32,
    stack: *mut c_void,
    stack_size: usize,
    guard: usize,
    policy: i32,
    priority: i32,
    private: [i64; 2],
}

unsafe extern "C" fn policy(attr: *const ThreadAttr, out: *mut i32) -> i32 {
    if attr.is_null() || out.is_null() {
        return libc::EINVAL;
    }
    // SAFETY: The caller supplies a Bionic pthread_attr_t and an int slot.
    unsafe { out.write((*attr).policy) };
    0
}

extern "C" fn sigmask(_: i32, _: *const u64, _: *mut u64) -> i32 {
    libc::ENOTSUP
}
extern "C" fn advise(_: i32, _: i64, _: i64, _: i32) -> i32 {
    0
}
extern "C" fn discard_log(_: i32, _: *const c_char, _: *mut c_void) {}

type Insert = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void);

#[unsafe(no_mangle)]
unsafe extern "C" fn cortland_platform_symbols(map: *mut c_void, insert: Insert) {
    for (name, value) in [
        (c"fcntl", crate::locks::android_fcntl as *const c_void),
        (c"abs", libc::abs as _),
        (c"sysinfo", system::sysinfo as _),
        (c"syscall", system::syscall as _),
        (c"eventfd_read", system::event_read as _),
        (c"eventfd_write", system::event_write as _),
        (c"timerfd_create", unsupported as _),
        (c"timerfd_settime", unsupported as _),
        (c"signalfd", unsupported as _),
        (c"mremap", unsupported_map as _),
        (c"ppoll", system::ppoll as _),
        (c"memrchr", memrchr as _),
        (c"__cxa_thread_atexit_impl", thread_exit as _),
        (c"getpwuid", records::by_id as _),
        (c"getpwnam", records::by_name as _),
        (c"readdir_r", records::readdir as _),
        (c"pthread_attr_setscope", scope as _),
        (c"pthread_attr_getschedpolicy", policy as _),
        (c"pthread_sigmask", sigmask as _),
        (c"posix_fadvise", advise as _),
        (c"vsyslog", discard_log as _),
    ] {
        // SAFETY: The loader owns the map and supplies the matching inserter.
        unsafe { insert(map, name.as_ptr(), value) };
    }
    for name in [
        c"labs",
        c"llabs",
        c"getprogname",
        c"getentropy",
        c"mkdtemp",
        c"mktemp",
        c"getopt_long",
        c"optarg",
        c"optind",
        c"optopt",
        c"opterr",
        c"strlcat",
        c"sigsuspend",
    ] {
        // SAFETY: Each name is static and Darwin owns the resolved symbols.
        unsafe {
            let value = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
            if !value.is_null() {
                insert(map, name.as_ptr(), value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_returns_last_matching_byte() {
        let bytes = b"ababa";
        // SAFETY: Both searches stay within bytes.
        unsafe {
            assert_eq!(memrchr(bytes.as_ptr(), 0x161, 5), bytes.as_ptr().add(4));
            assert!(memrchr(bytes.as_ptr(), 0x61, 0).is_null());
        }
    }

    #[test]
    fn runs_destructors_in_reverse_on_thread_exit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ORDER: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn record(value: *mut c_void) {
            ORDER.store(
                ORDER.load(Ordering::SeqCst) * 10 + value.addr(),
                Ordering::SeqCst,
            );
        }

        std::thread::spawn(|| {
            for id in 1..=3 {
                // SAFETY: Only the numerical argument is used and record
                // remains loaded until after the worker exits.
                unsafe {
                    thread_exit(
                        record,
                        std::ptr::without_provenance_mut(id),
                        std::ptr::null_mut(),
                    )
                };
            }
        })
        .join()
        .unwrap();
        assert_eq!(ORDER.load(Ordering::SeqCst), 321);
    }
}
