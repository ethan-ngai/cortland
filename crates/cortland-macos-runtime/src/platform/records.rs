use super::*;
use std::{cell::Cell, ptr::null_mut};

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct GuestPasswd {
    name: *mut c_char,
    password: *mut c_char,
    uid: u32,
    gid: u32,
    gecos: *mut c_char,
    dir: *mut c_char,
    shell: *mut c_char,
}

thread_local! {
    static RECORD: Cell<std::mem::MaybeUninit<GuestPasswd>> = const { Cell::new(std::mem::MaybeUninit::uninit()) };
    static BUFFER: Cell<[c_char; 8192]> = const { Cell::new([0; 8192]) };
}

fn lookup(
    query: impl FnOnce(*mut libc::passwd, *mut c_char, usize, *mut *mut libc::passwd) -> i32,
) -> *mut GuestPasswd {
    let mut record = std::mem::MaybeUninit::uninit();
    let mut found = null_mut();
    let rc = BUFFER.with(|buf| query(record.as_mut_ptr(), buf.as_ptr().cast(), 8192, &mut found));
    if rc != 0 {
        // SAFETY: Translate the Darwin error returned by the reentrant lookup.
        unsafe {
            *libc::__error() = rc;
            crate::locks::update_errno();
        }
        return null_mut();
    }
    if found.is_null() {
        return null_mut();
    }
    // SAFETY: Success and a non-null result guarantee an initialized record.
    // Strings refer to BUFFER until the next lookup on this same thread.
    let p = unsafe { record.assume_init() };
    RECORD.with(|entry| {
        entry.set(std::mem::MaybeUninit::new(GuestPasswd {
            name: p.pw_name,
            password: p.pw_passwd,
            uid: p.pw_uid,
            gid: p.pw_gid,
            gecos: p.pw_gecos,
            dir: p.pw_dir,
            shell: p.pw_shell,
        }));
        entry.as_ptr().cast()
    })
}

pub(super) extern "C" fn by_id(id: u32) -> *mut GuestPasswd {
    // SAFETY: lookup provides writable storage for all output arguments.
    lookup(|p, buf, len, out| unsafe { libc::getpwuid_r(id, p, buf, len, out) })
}

pub(super) unsafe extern "C" fn by_name(name: *const c_char) -> *mut GuestPasswd {
    // SAFETY: The SDK passes a C string and lookup provides the output buffers.
    lookup(|p, buf, len, out| unsafe { libc::getpwnam_r(name, p, buf, len, out) })
}

#[repr(C)]
pub(super) struct DirEntry {
    inode: u64,
    offset: i64,
    len: u16,
    kind: u8,
    name: [c_char; 256],
}

unsafe extern "C" {
    #[link_name = "_ZN4shim7readdirEPNS_6bionic3DIRE"]
    fn shim_readdir(dir: *mut c_void) -> *const DirEntry;
}

pub(super) unsafe extern "C" fn readdir(
    dir: *mut c_void,
    entry: *mut DirEntry,
    out: *mut *mut DirEntry,
) -> i32 {
    // SAFETY: The shim owns dir. The caller supplies one output record and
    // a pointer slot. Copy before the next operation invalidates the entry.
    unsafe {
        *libc::__error() = 0;
        let source = shim_readdir(dir);
        if source.is_null() {
            out.write(null_mut());
            return *libc::__error();
        }
        source.copy_to(entry, 1);
        out.write(entry);
    }
    0
}
