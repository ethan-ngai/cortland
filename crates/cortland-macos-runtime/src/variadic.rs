//! Linux AAPCS64 to Darwin arm64 variadic calls. The wrapper only receives
//! native, trusted SDK call frames. The format parser never dereferences them.
#![allow(unsafe_code)]
use super::formats::{Layout, MAX, Slot};
use std::{
    arch::naked_asm,
    ffi::{CStr, c_char, c_int, c_void},
};

type Text = *const c_char;
type Args = *mut c_void;
type File = *mut libc::FILE;

unsafe extern "C" {
    fn vsnprintf(dst: *mut c_char, cap: usize, fmt: Text, args: Args) -> c_int;
    fn vsprintf(dst: *mut c_char, fmt: Text, args: Args) -> c_int;
    fn vprintf(fmt: Text, args: Args) -> c_int;
    fn vsscanf(src: Text, fmt: Text, args: Args) -> c_int;
    fn vfprintf(file: File, fmt: Text, args: Args) -> c_int;
    fn vasprintf(dst: *mut *mut c_char, fmt: Text, args: Args) -> c_int;
    fn vdprintf(fd: c_int, fmt: Text, args: Args) -> c_int;
    fn vswprintf(dst: *mut i32, cap: usize, fmt: *const i32, args: Args) -> c_int;
    fn vfscanf(file: File, fmt: Text, args: Args) -> c_int;
    fn vscanf(fmt: Text, args: Args) -> c_int;
}

#[repr(C)]
struct GuestFile {
    // Pinned libc-shim's LP64 FILE prefix, through its Darwin FILE pointer.
    cursor: *const u8,
    read: i32,
    write: i32,
    flags: i32,
    fd: i32,
    wrapped: File,
}
const _: () = assert!(std::mem::offset_of!(GuestFile, wrapped) == 24);

#[repr(C)]
#[derive(Clone, Copy)]
struct GuestVa {
    stack: *const u8,
    words: *const u8,
    floats: *const u8,
    word_offset: i32,
    float_offset: i32,
}

#[repr(C, align(16))]
struct Frame {
    words: [usize; 8],
    floats: [[u64; 2]; 8],
    stack: *const u8,
}
const _: () = assert!(std::mem::offset_of!(Frame, stack) == 192 && size_of::<GuestVa>() == 32);

impl Frame {
    fn arguments(&self, fixed: i32) -> GuestVa {
        GuestVa {
            stack: self.stack,
            words: self.words.as_ptr_range().end.cast(),
            floats: self.floats.as_ptr_range().end.cast(),
            word_offset: (fixed - 8) * 8,
            float_offset: -128,
        }
    }
}

impl GuestVa {
    unsafe fn pack(mut self, layout: &Layout) -> Option<[u64; MAX]> {
        let mut out = [0; MAX];
        for (dest, slot) in out.iter_mut().zip(layout.slots()) {
            let location = match slot {
                Slot::Float if self.float_offset < 0 => {
                    if self.floats.is_null()
                        || self.float_offset < -128
                        || self.float_offset % 16 != 0
                    {
                        return None;
                    }
                    let addr = self.floats.wrapping_offset(self.float_offset as isize);
                    self.float_offset += 16;
                    addr
                }
                Slot::Word if self.word_offset < 0 => {
                    if self.words.is_null() || self.word_offset < -64 || self.word_offset % 8 != 0 {
                        return None;
                    }
                    let addr = self.words.wrapping_offset(self.word_offset as isize);
                    self.word_offset += 8;
                    addr
                }
                _ => {
                    if self.stack.is_null() {
                        return None;
                    }
                    let addr = self.stack.wrapping_add(self.stack.align_offset(8));
                    self.stack = addr.wrapping_add(8);
                    addr
                }
            };
            // SAFETY: the ABI caller supplies slots for the exact format's
            // promoted arguments. Only the low word of each FP slot is used.
            *dest = unsafe { location.cast::<u64>().read_unaligned() };
        }
        Some(out)
    }
}

fn error(code: c_int) -> c_int {
    // SAFETY: __error returns writable thread-local storage.
    unsafe {
        *libc::__error() = code;
    }
    -1
}

unsafe fn invoke(
    fmt: Text,
    ap: *const GuestVa,
    scan: bool,
    call: impl FnOnce(Args) -> c_int,
) -> c_int {
    if fmt.is_null() || ap.is_null() {
        return error(libc::EINVAL);
    }
    // SAFETY: the C runtime supplies a live nul-terminated format and va_list.
    // Read an independent copy as the original may be reused by the caller.
    let (bytes, va) = unsafe { (CStr::from_ptr(fmt).to_bytes(), ap.read()) };
    // SAFETY: format and register save areas describe the same call.
    let Some(mut packed) =
        Layout::parse(bytes, scan).and_then(|layout| unsafe { va.pack(&layout) })
    else {
        return error(libc::EINVAL);
    };
    call(packed.as_mut_ptr().cast())
}

// Each exported function follows the guest libc declaration. All pointer
// arguments remain owned by the calling runtime for the duration of the call.
macro_rules! bridge {
    ($name:ident($($key:ident:$ty:ty),*) => $body:expr) => {
        // SAFETY: this name is bound only to the matching guest ABI in the loader.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name($($key:$ty),*)->c_int {
            // SAFETY: the caller supplies native C buffers and the corresponding
            // format. invoke keeps the translated stack slots alive through libc.
            unsafe { $body }
        }
    };
}
bridge!(guest_vsnprintf(dst: *mut c_char, cap: usize, fmt: Text, ap: *const GuestVa) =>
    invoke(fmt, ap, false, |args| vsnprintf(dst, cap, fmt, args)));
bridge!(guest_vsprintf(dst: *mut c_char, fmt: Text, ap: *const GuestVa) =>
    invoke(fmt, ap, false, |args| vsprintf(dst, fmt, args)));
bridge!(guest_vprintf(fmt: Text, ap: *const GuestVa) =>
    invoke(fmt, ap, false, |args| vprintf(fmt, args)));
bridge!(guest_vsscanf(src: Text, fmt: Text, ap: *const GuestVa) =>
    invoke(fmt, ap, true, |args| vsscanf(src, fmt, args)));
bridge!(guest_vasprintf(dst: *mut *mut c_char, fmt: Text, ap: *const GuestVa) =>
    invoke(fmt, ap, false, |args| vasprintf(dst, fmt, args)));
bridge!(guest_vfprintf(fp: *const GuestFile, fmt: Text, ap: *const GuestVa) =>
match fp.as_ref() {
    Some(f) if !f.wrapped.is_null() =>
        invoke(fmt, ap, false, |args| vfprintf(f.wrapped, fmt, args)),
    _ => error(libc::EINVAL),
});
bridge!(guest_vfscanf(fp: *const GuestFile, fmt: Text, ap: *const GuestVa) =>
match fp.as_ref() {
    Some(f) if !f.wrapped.is_null() =>
        invoke(fmt, ap, true, |args| vfscanf(f.wrapped, fmt, args)),
    _ => error(libc::EINVAL),
});
bridge!(guest___vsnprintf_chk(dst: *mut c_char, cap: usize, _flags: c_int, available: usize, fmt: Text, ap: *const GuestVa) =>
    if cap > available { error(libc::EOVERFLOW) } else { guest_vsnprintf(dst, cap, fmt, ap) });
bridge!(guest___vsprintf_chk(dst: *mut c_char, _flags: c_int, available: usize, fmt: Text, ap: *const GuestVa) =>
    guest_vsnprintf(dst, available, fmt, ap));

unsafe fn wide(frame: &Frame, va: GuestVa) -> c_int {
    let fmt = frame.words[2] as *const i32;
    if fmt.is_null() {
        return error(libc::EINVAL);
    }
    let mut narrow = Vec::new();
    loop {
        // SAFETY: swprintf receives a nul-terminated wchar_t format.
        let ch = unsafe { fmt.add(narrow.len()).read() };
        if ch == 0 {
            break;
        }
        narrow.push(u8::try_from(ch).ok().filter(u8::is_ascii).unwrap_or(b' '));
    }
    // SAFETY: only ASCII characters affect the conversion grammar. Pass
    // the unchanged wide format and its corresponding promoted arguments.
    let Some(mut slots) =
        Layout::parse(&narrow, false).and_then(|layout| unsafe { va.pack(&layout) })
    else {
        return error(libc::EINVAL);
    };
    // SAFETY: dst, capacity and format are the three fixed guest arguments.
    unsafe {
        vswprintf(
            frame.words[0] as *mut i32,
            frame.words[1],
            fmt,
            slots.as_mut_ptr().cast(),
        )
    }
}

unsafe extern "C" fn dispatch(frame: &Frame, kind: u32) -> c_int {
    let w = &frame.words;
    let fixed = match kind {
        0 | 8 => 3,
        2 | 10 => 1,
        3 => 5,
        _ => 2,
    };
    let va = frame.arguments(fixed);
    // SAFETY: each entry stub passes its constant discriminator and the
    // original argument registers, including all fixed C arguments.
    unsafe {
        match kind {
            0 => guest_vsnprintf(w[0] as _, w[1], w[2] as _, &va),
            1 => guest_vsprintf(w[0] as _, w[1] as _, &va),
            2 => guest_vprintf(w[0] as _, &va),
            3 => guest___vsnprintf_chk(w[0] as _, w[1], w[2] as _, w[3], w[4] as _, &va),
            4 => guest_vsscanf(w[0] as _, w[1] as _, &va),
            5 => guest_vfprintf(w[0] as _, w[1] as _, &va),
            6 => guest_vasprintf(w[0] as _, w[1] as _, &va),
            7 => invoke(w[1] as _, &va, false, |args| {
                vdprintf(w[0] as _, w[1] as _, args)
            }),
            8 => wide(frame, va),
            9 => guest_vfscanf(w[0] as _, w[1] as _, &va),
            10 => invoke(w[0] as _, &va, true, |args| vscanf(w[0] as _, args)),
            _ => error(libc::EINVAL),
        }
    }
}

// A normal Darwin variadic prologue cannot capture Linux's argument
// registers. Save them before the first Rust instruction can clobber them.
macro_rules! entry {
    ($name:ident, $kind:literal) => {
        // SAFETY: these exported entry points implement the guest AAPCS64
        // calling convention. dispatch sees a 16-byte aligned Frame.
        #[unsafe(naked)]
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name() -> c_int {
            naked_asm!(
                "sub sp, sp, #224",
                "stp x0, x1, [sp]",
                "stp x2, x3, [sp, #16]",
                "stp x4, x5, [sp, #32]",
                "stp x6, x7, [sp, #48]",
                "stp q0, q1, [sp, #64]",
                "stp q2, q3, [sp, #96]",
                "stp q4, q5, [sp, #128]",
                "stp q6, q7, [sp, #160]",
                "add x8, sp, #224",
                "str x8, [sp, #192]",
                "stp x29, x30, [sp, #208]",
                "mov x0, sp",
                "mov w1, #{kind}",
                "bl {dispatch}",
                "ldp x29, x30, [sp, #208]",
                "add sp, sp, #224",
                "ret",
                kind = const $kind, dispatch = sym dispatch,
            )
        }
    };
}
entry!(guest_snprintf, 0);
entry!(guest_sprintf, 1);
entry!(guest_printf, 2);
entry!(guest___snprintf_chk, 3);
entry!(guest_sscanf, 4);
entry!(guest_fprintf, 5);
entry!(guest_asprintf, 6);
entry!(guest_dprintf, 7);
entry!(guest_swprintf, 8);
entry!(guest_fscanf, 9);
entry!(guest_scanf, 10);

pub(super) fn symbols(mut insert: impl FnMut(&'static CStr, *const c_void)) {
    macro_rules! register {
        ($($name:literal => $function:ident),* $(,)?) => {
            $(insert($name, $function as *const c_void);)*
        }
    }
    register! {
        c"vsnprintf" => guest_vsnprintf,
        c"vsprintf" => guest_vsprintf,
        c"vprintf" => guest_vprintf,
        c"snprintf" => guest_snprintf,
        c"sprintf" => guest_sprintf,
        c"printf" => guest_printf,
        c"__snprintf_chk" => guest___snprintf_chk,
        c"__vsnprintf_chk" => guest___vsnprintf_chk,
        c"scanf" => guest_scanf,
        c"fscanf" => guest_fscanf,
        c"vfscanf" => guest_vfscanf,
        c"swprintf" => guest_swprintf,
        c"sscanf" => guest_sscanf,
        c"vsscanf" => guest_vsscanf,
        c"fprintf" => guest_fprintf,
        c"vfprintf" => guest_vfprintf,
        c"asprintf" => guest_asprintf,
        c"vasprintf" => guest_vasprintf,
        c"dprintf" => guest_dprintf,
        c"__vsprintf_chk" => guest___vsprintf_chk,
    }
}
