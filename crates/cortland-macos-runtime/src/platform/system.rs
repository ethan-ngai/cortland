use super::*;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Default)]
pub(super) struct SysInfo {
    uptime: i64,
    loads: [u64; 3],
    total_ram: u64,
    free_ram: u64,
    shared_ram: u64,
    buffer_ram: u64,
    total_swap: u64,
    free_swap: u64,
    processes: u16,
    padding: [u8; 6],
    total_high: u64,
    free_high: u64,
    memory_unit: u32,
    reserved: u32,
}
const _: () = assert!(size_of::<SysInfo>() == 112);

use mach2::{mach_init::mach_host_self, mach_port::mach_port_deallocate, traps::mach_task_self};

pub(super) unsafe extern "C" fn sysinfo(out: *mut SysInfo) -> i32 {
    if out.is_null() {
        return fail(libc::EFAULT);
    }
    let mut info = SysInfo {
        memory_unit: 1,
        ..Default::default()
    };
    let mut loads = [0.; 3];
    // SAFETY: Each query uses initialized local storage sized for its Darwin
    // output type. The guest supplies one writable Linux sysinfo record.
    unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut info.total_ram).cast(),
            &mut size_of::<u64>(),
            null_mut(),
            0,
        );
        let host = mach_host_self();
        let mut vm: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        if libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut vm).cast(), &mut count)
            == libc::KERN_SUCCESS
        {
            let pages = u64::from(vm.free_count) + u64::from(vm.inactive_count);
            info.free_ram = pages * libc::sysconf(libc::_SC_PAGESIZE).max(0) as u64;
        }
        mach_port_deallocate(mach_task_self(), host);
        let mut boot = libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        };
        if libc::sysctlbyname(
            c"kern.boottime".as_ptr(),
            (&raw mut boot).cast(),
            &mut size_of::<libc::timeval>(),
            null_mut(),
            0,
        ) == 0
        {
            info.uptime = libc::time(null_mut()) - boot.tv_sec;
        }
        libc::getloadavg(loads.as_mut_ptr(), 3);
        info.loads = loads.map(|load| (load * 65536.) as u64);
        out.write(info);
    }
    0
}

pub(super) unsafe extern "C" fn syscall(
    number: i64,
    a: usize,
    b: usize,
    _: usize,
    _: usize,
    _: usize,
    _: usize,
) -> i64 {
    match number {
        178 => {
            let mut id = 0;
            // SAFETY: A null thread selects the caller, and id is writable.
            unsafe { libc::pthread_threadid_np(0 as libc::pthread_t, &mut id) };
            id as i64
        }
        278 if b == 0 => 0,
        278 if a == 0 => i64::from(fail(libc::EFAULT)),
        278 => {
            // SAFETY: The SDK's getrandom call supplies b writable bytes.
            unsafe { libc::arc4random_buf(a as *mut c_void, b) };
            b as i64
        }
        _ => i64::from(unsupported()),
    }
}

fn milliseconds(timeout: libc::timespec) -> Option<i32> {
    if timeout.tv_sec < 0 || !(0..1_000_000_000).contains(&timeout.tv_nsec) {
        return None;
    }
    let ms = timeout
        .tv_sec
        .saturating_mul(1000)
        .saturating_add((timeout.tv_nsec + 999_999) / 1_000_000);
    Some(ms.min(i32::MAX.into()) as i32)
}

pub(super) unsafe extern "C" fn ppoll(
    fds: *mut libc::pollfd,
    n: libc::nfds_t,
    timeout: *const libc::timespec,
    mask: *const c_void,
) -> i32 {
    if !mask.is_null() {
        return unsupported();
    }
    // SAFETY: A non-null timeout points to one AArch64 timespec.
    let ms = match unsafe { timeout.as_ref() }.copied().map(milliseconds) {
        None => -1,
        Some(Some(ms)) => ms,
        Some(None) => return fail(libc::EINVAL),
    };
    // SAFETY: Guest supplies n pollfd records with the Darwin layout.
    unsafe {
        let rc = libc::poll(fds, n, ms);
        crate::locks::update_errno();
        rc
    }
}

pub(super) unsafe extern "C" fn event_read(fd: i32, value: *mut u64) -> i32 {
    // SAFETY: eventfd_read accepts one writable u64.
    let result = unsafe { libc::read(fd, value.cast(), 8) };
    event_result(result)
}

pub(super) extern "C" fn event_write(fd: i32, value: u64) -> i32 {
    // SAFETY: value remains live throughout the write.
    event_result(unsafe { libc::write(fd, (&raw const value).cast(), 8) })
}

fn event_result(bytes: isize) -> i32 {
    match bytes {
        8 => 0,
        -1 => {
            // SAFETY: Copies the calling thread's Darwin errno into the shim.
            unsafe { crate::locks::update_errno() };
            -1
        }
        _ => fail(libc::EIO),
    }
}

#[test]
fn rounds_poll_deadlines_up_without_wrapping() {
    let ms = |tv_sec, tv_nsec| milliseconds(libc::timespec { tv_sec, tv_nsec });
    assert_eq!(ms(1, 1), Some(1001));
    assert_eq!(ms(1, 1_000_000), Some(1001));
    assert_eq!(ms(0, 1_000_000_000), None);
    assert_eq!(ms(-1, 0), None);
    assert_eq!(ms(i64::MAX, 0), Some(i32::MAX));
}
