use super::*;

struct Codes {
    open: i32,
    write: i32,
    extended: i32,
}

fn check(lib: Library, path: &CStr, sql: &CStr) -> Result<Codes> {
    type Open = unsafe extern "C" fn(*const c_char, *mut Pointer) -> i32;
    type Exec =
        unsafe extern "C" fn(Pointer, *const c_char, Pointer, Pointer, *mut *mut c_char) -> i32;
    type Status = unsafe extern "C" fn(Pointer) -> i32;
    let mut db = null_mut();
    // SAFETY: Resolve the SQLite C API before opening the database. SQLite
    // may return an owned database even on failure. Always close it once.
    unsafe {
        let open = lib.function::<Open>(c"sqlite3_open")?;
        let exec = lib.function::<Exec>(c"sqlite3_exec")?;
        let extended = lib.function::<Status>(c"sqlite3_extended_errcode")?;
        let close = lib.function::<Status>(c"sqlite3_close")?;
        let mut codes = Codes {
            open: open(path.as_ptr(), &mut db),
            write: -1,
            extended: -1,
        };
        if !db.is_null() {
            if codes.open == 0 {
                codes.write = exec(db, sql.as_ptr(), null_mut(), null_mut(), null_mut());
            }
            codes.extended = extended(db);
            close(db);
        }
        Ok(codes)
    }
}

pub(super) fn probe(path: &CStr) -> Result<i32> {
    let lib = Library::load(c"libmediaplatform.so")?;
    let Codes { open, write, extended } = check(lib, path, c"CREATE TABLE IF NOT EXISTS compatibility_probe(value INTEGER); INSERT INTO compatibility_probe VALUES(42);")?;
    let passed = open == 0 && write == 0;
    emit(format_args!(
        r#"{{"sqliteProbe":true,"openCode":{open},"writeCode":{write},"extendedCode":{extended},"passed":{passed}}}"#
    ))?;
    Ok(i32::from(!passed))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn storage_check(handle: Pointer, directory: *const c_char) -> i32 {
    let Some(handle) = NonNull::new(handle) else {
        return -1;
    };
    if directory.is_null() {
        return -1;
    }
    // SAFETY: The session passes its live, nul-terminated profile path.
    let mut name = unsafe { CStr::from_ptr(directory) }.to_bytes().to_vec();
    name.extend_from_slice(b"/.storage-check-XXXXXX\0");
    // SAFETY: mkstemp replaces the final six Xs in our writable C string.
    let fd = unsafe { libc::mkstemp(name.as_mut_ptr().cast()) };
    if fd < 0 {
        return -1;
    }
    // SAFETY: mkstemp handed us sole ownership of the descriptor.
    unsafe { libc::close(fd) };
    let Ok(path) = CStr::from_bytes_with_nul(&name) else {
        return -1;
    };
    let result = check(Library(handle), path, c"CREATE TABLE storage_probe(value INTEGER); BEGIN IMMEDIATE; INSERT INTO storage_probe VALUES(42); COMMIT;");
    let _ = std::fs::remove_file(OsStr::from_bytes(path.to_bytes()));
    name.pop();
    name.extend_from_slice(b"-journal");
    let _ = std::fs::remove_file(OsStr::from_bytes(&name));
    match result {
        Ok(codes) if codes.open != 0 => codes.open,
        Ok(codes) if codes.write != 0 => codes.extended,
        Ok(_) => 0,
        Err(_) => -1,
    }
}
