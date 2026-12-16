//! Startup and runtime compatibility probes. Loaded objects live until the
//! helper exits. All symbol types here refer to the pinned guest libraries.
#![allow(unsafe_code)]
mod foundation;
mod linker;
mod storage;

use std::{
    ffi::{CStr, CString, OsStr, c_char, c_void},
    io::Write,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr::{NonNull, null, null_mut},
};

type Pointer = *mut c_void;
type Args = *mut *mut c_char;
type Result<T> = std::result::Result<T, &'static str>;

unsafe extern "C" {
    fn __loader_dlopen(path: *const c_char, flags: i32, caller: *const c_void) -> Pointer;
    fn __loader_dlsym(handle: Pointer, name: *const c_char, caller: *const c_void) -> Pointer;
    fn cortland_session(argc: i32, argv: Args, core: Pointer) -> i32;
}

#[derive(Clone, Copy)]
struct Library(NonNull<c_void>);

impl Library {
    fn load(name: &CStr) -> Result<Self> {
        // SAFETY: The embedded linker is initialized and consumes name now.
        let handle = unsafe { __loader_dlopen(name.as_ptr(), libc::RTLD_NOW, null()) };
        NonNull::new(handle)
            .map(Self)
            .ok_or("runtime library unavailable")
    }

    fn from_dir(dir: &Path, file: &CStr) -> Result<Self> {
        let path = dir.join(OsStr::from_bytes(file.to_bytes()));
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| "invalid path")?;
        Self::load(&name)
    }

    /// The caller must specify the symbol's actual function signature.
    unsafe fn function<T: Copy>(self, name: &CStr) -> Result<T> {
        const { assert!(size_of::<T>() == size_of::<Pointer>()) };
        // SAFETY: The handle stays loaded and name is a valid C string.
        let address = unsafe { __loader_dlsym(self.0.as_ptr(), name.as_ptr(), null()) };
        if address.is_null() {
            return Err("required runtime symbol unavailable");
        }
        // SAFETY: The caller guarantees the ABI and signature for this name.
        Ok(unsafe { std::mem::transmute_copy(&address) })
    }
}

fn emit(event: std::fmt::Arguments<'_>) -> Result<()> {
    writeln!(std::io::stdout().lock(), "{event}").map_err(|_| "output closed")
}

fn startup(dir: &Path) -> Result<()> {
    let math = Library::from_dir(dir, c"libm.so")?;
    // SAFETY: sin takes and returns an IEEE double in both ABIs.
    let value = unsafe { math.function::<unsafe extern "C" fn(f64) -> f64>(c"sin")?(0.5) };
    let correct = (value - 0.5_f64.sin()).abs() < 1e-12;
    emit(format_args!(
        r#"{{"androidARM64LibraryLoaded":true,"nativeFunctionCorrect":{correct},"result":{value:.16}}}"#
    ))?;
    let blocks = Library::from_dir(dir, c"libBlocksRuntime.so")?;
    // SAFETY: The guest Block runtime permits copying a null block.
    let valid = unsafe {
        blocks.function::<unsafe extern "C" fn(Pointer) -> Pointer>(c"_Block_copy")?(null_mut())
            .is_null()
    };
    emit(format_args!(
        r#"{{"blocksRuntimeLoaded":true,"nullBlockCopyCorrect":{valid}}}"#
    ))
}

fn run(args: &[*mut c_char], argv: Args) -> Result<i32> {
    let arg = |i| {
        args.get(i).map(|p: &*mut c_char| {
            // SAFETY: argv contains argc live C strings until main returns.
            unsafe { CStr::from_ptr(*p) }
        })
    };
    let Some(dir) = arg(1) else { return Ok(2) };
    let argc = args.len() as i32;
    let list_only = arg(2) == Some(c"--libc-symbols");
    linker::initialize(dir, list_only)?;
    if list_only {
        return Ok(0);
    }
    let dir = Path::new(OsStr::from_bytes(dir.to_bytes()));
    startup(dir)?;
    let Some(target) = arg(2) else { return Ok(0) };
    let core = Library::from_dir(dir, target)?;
    emit(format_args!(r#"{{"targetLibraryLoaded":true}}"#))?;
    let mode = arg(3).map(CStr::to_bytes);
    match mode {
        Some(b"--cf-string") => foundation::string(),
        Some(b"--cf-timezone") => foundation::timezones(),
        Some(b"--sqlite-test") => match arg(4) {
            Some(file) => storage::probe(file),
            None => Ok(2),
        },
        // SAFETY: All runtime libraries stay loaded for the SDK session.
        _ => Ok(unsafe { cortland_session(argc, argv, core.0.as_ptr()) }),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn cortland_main(argc: i32, argv: Args) -> i32 {
    if argc < 2 || argv.is_null() {
        return 2;
    }
    // SAFETY: The only caller is the process entry point with original argv.
    let args = unsafe { std::slice::from_raw_parts(argv, argc as usize) };
    run(args, argv).unwrap_or_else(|message| {
        let _ = writeln!(std::io::stderr().lock(), "{message}");
        1
    })
}
