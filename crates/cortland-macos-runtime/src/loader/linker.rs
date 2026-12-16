//! Build guest library tables in Rust. Only the external linker's STL
//! containers are adapted on the C++ side.
use super::*;
use std::collections::BTreeMap;

#[repr(C)]
struct Symbol {
    name: *const c_char,
    address: *const c_void,
}

#[derive(Default)]
struct Symbols(BTreeMap<CString, *const c_void>);

unsafe extern "C" {
    fn linker_start(
        ctx: Pointer,
        append: unsafe extern "C" fn(Pointer, *const c_char, *const c_void),
    );
    fn linker_publish(name: *const c_char, symbols: *const Symbol, count: usize);
    fn __loader_android_update_LD_LIBRARY_PATH(dir: *const c_char);
    fn ldexp(value: f64, exponent: i32) -> f64;
}

impl Symbols {
    fn insert(&mut self, name: &CStr, address: *const c_void) {
        self.0.insert(name.to_owned(), address);
    }

    fn publish(&self, library: &CStr) {
        let entries: Vec<_> = self
            .0
            .iter()
            .map(|(name, &address)| Symbol {
                name: name.as_ptr(),
                address,
            })
            .collect();
        // SAFETY: The linker copies names and pointers during this call.
        unsafe { linker_publish(library.as_ptr(), entries.as_ptr(), entries.len()) };
    }

    unsafe extern "C" fn append(ctx: Pointer, name: *const c_char, address: *const c_void) {
        // SAFETY: linker_start invokes this synchronously with the caller's
        // table and the shim's live nul-terminated name.
        unsafe { (*ctx.cast::<Self>()).insert(CStr::from_ptr(name), address) };
    }

    fn resolve(&mut self, handle: Pointer, names: &[&CStr]) {
        for name in names {
            // SAFETY: Only handles retained for process lifetime are passed.
            let p = unsafe { libc::dlsym(handle, name.as_ptr()) };
            if !p.is_null() {
                self.insert(name, p);
            }
        }
    }
}

// As in the guest host, libraries live until process exit. The helper never
// runs guest-wide finalizers or forwards SDK log buffers.
extern "C" fn finalize(_: Pointer) {}
extern "C" fn at_exit(_: Pointer, _: Pointer, _: Pointer) -> i32 {
    0
}
extern "C" fn abort() -> ! {
    std::process::abort()
}
extern "C" fn dns(_: u32, _: Pointer, _: i32, _: Pointer) {}
extern "C" fn discard() -> i32 {
    0
}
extern "C" fn finite(x: f64) -> i32 {
    x.is_finite().into()
}
extern "C" fn finite_float(x: f32) -> i32 {
    x.is_finite().into()
}
extern "C" fn nan(x: f64) -> i32 {
    x.is_nan().into()
}
extern "C" fn nan_float(x: f32) -> i32 {
    x.is_nan().into()
}
extern "C" fn normal(x: f64) -> i32 {
    x.is_normal().into()
}

fn libc_symbols() -> Symbols {
    let mut symbols = Symbols::default();
    for (name, value) in [
        (c"malloc", libc::malloc as *const c_void),
        (c"free", libc::free as _),
        (c"memset", libc::memset as _),
        (c"memmove", libc::memmove as _),
        (c"__cxa_finalize", finalize as _),
        (c"__cxa_atexit", at_exit as _),
        (c"__assert2", abort as _),
        (c"__isfinite", finite as _),
        (c"__isfinitef", finite_float as _),
        (c"__isfinitel", finite as _),
        (c"__isnanf", nan_float as _),
        (c"__isnanl", nan as _),
        (c"isnanf", nan_float as _),
        (c"__isnormal", normal as _),
        (c"__isnormall", normal as _),
        (c"ldexp", ldexp as _),
        (c"isxdigit", libc::isxdigit as _),
    ] {
        symbols.insert(name, value);
    }
    // SAFETY: The callback exclusively accesses symbols until start returns.
    unsafe { linker_start((&raw mut symbols).cast(), Symbols::append) };
    symbols.insert(c"__libc_init", abort as _);
    symbols.insert(c"_resolv_set_nameservers_for_net", dns as _);
    crate::variadic::symbols(|name, address| symbols.insert(name, address));
    crate::platform::symbols(|name, address| symbols.insert(name, address));
    symbols.insert(c"flock", libc::flock as _);
    symbols
}

pub(super) fn initialize(dir: &CStr, list_only: bool) -> Result<()> {
    let symbols = libc_symbols();
    if list_only {
        for name in symbols.0.keys() {
            emit(format_args!("{}", name.to_string_lossy()))?;
        }
        return Ok(());
    }
    symbols.publish(c"libc.so");
    let mut zlib = Symbols::default();
    // SAFETY: The system library is retained while the guest uses its exports.
    let z = unsafe { libc::dlopen(c"/usr/lib/libz.1.dylib".as_ptr(), libc::RTLD_NOW) };
    if z.is_null() {
        return Err("system zlib unavailable");
    }
    zlib.resolve(z, ZLIB_EXPORTS);
    zlib.publish(c"libz.so");
    let mut cpp = Symbols::default();
    cpp.resolve(
        libc::RTLD_DEFAULT,
        &[
            c"__cxa_guard_acquire",
            c"__cxa_guard_release",
            c"__cxa_guard_abort",
            c"__cxa_pure_virtual",
        ],
    );
    cpp.publish(c"libstdc++.so");
    let mut log = Symbols::default();
    for name in [
        c"__android_log_print",
        c"__android_log_write",
        c"__android_log_vprint",
        c"__android_log_buf_print",
        c"__android_log_buf_write",
        c"__android_log_assert",
    ] {
        log.insert(name, discard as _);
    }
    log.publish(c"liblog.so");
    for name in [c"libandroid.so", c"libOpenSLES.so"] {
        Symbols::default().publish(name);
    }
    // SAFETY: The directory argument remains live throughout main.
    unsafe { __loader_android_update_LD_LIBRARY_PATH(dir.as_ptr()) };
    Ok(())
}

// Native Core v0.2.0 z_symbols.inc, with optional system exports.
const ZLIB_EXPORTS: &[&CStr] = &[
    c"gzclose_w",
    c"uncompress",
    c"gzflush",
    c"inflateCopy",
    c"inflateUndermine",
    c"gz_error",
    c"deflate",
    c"gzungetc",
    c"gzseek64",
    c"deflateTune",
    c"gzgetc",
    c"inflateReset2",
    c"deflateResetKeep",
    c"_tr_flush_block",
    c"gzopen",
    c"zlibVersion",
    c"gzerror",
    c"deflateSetHeader",
    c"_length_code",
    c"inflate",
    c"gzdirect",
    c"gztell64",
    c"deflateSetDictionary",
    c"gzsetparams",
    c"inflate_fast",
    c"gzoffset64",
    c"zlibCompileFlags",
    c"gzclose_r",
    c"gztell",
    c"inflateSyncPoint",
    c"gzgetc_",
    c"inflateGetHeader",
    c"_tr_stored_block",
    c"inflateGetDictionary",
    c"gzclearerr",
    c"inflateInit_",
    c"deflateBound",
    c"deflateInit_",
    c"adler32",
    c"zcfree",
    c"inflateBackInit_",
    c"inflateMark",
    c"inflateBack",
    c"zError",
    c"crc32",
    c"gzseek",
    c"gzread",
    c"inflatePrime",
    c"gzputs",
    c"_tr_flush_bits",
    c"deflateInit2_",
    c"deflate_copyright",
    c"inflateResetKeep",
    c"gzdopen",
    c"inflateReset",
    c"_dist_code",
    c"deflateReset",
    c"gzopen64",
    c"inflateSync",
    c"deflatePrime",
    c"gzvprintf",
    c"compress2",
    c"gzclose",
    c"gzoffset",
    c"deflatePending",
    c"gzbuffer",
    c"z_errmsg",
    c"zcalloc",
    c"deflateCopy",
    c"crc32_combine",
    c"gzwrite",
    c"compressBound",
    c"gzputc",
    c"gzeof",
    c"inflate_copyright",
    c"adler32_combine",
    c"adler32_combine64",
    c"_tr_init",
    c"gzgets",
    c"deflateParams",
    c"compress",
    c"inflateSetDictionary",
    c"gzrewind",
    c"inflateEnd",
    c"crc32_combine64",
    c"inflateInit2_",
    c"inflateBackEnd",
    c"_tr_tally",
    c"deflateEnd",
    c"get_crc_table",
    c"inflate_table",
    c"gzprintf",
    c"_tr_align",
];
