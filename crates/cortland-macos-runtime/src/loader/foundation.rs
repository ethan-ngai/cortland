use super::*;

type Release = unsafe extern "C" fn(Pointer);

pub(super) fn string() -> Result<i32> {
    let cf = Library::load(c"libCoreFoundation.so")?;
    type Create = unsafe extern "C" fn(Pointer, *const c_char, u32) -> Pointer;
    type Length = unsafe extern "C" fn(Pointer) -> i64;
    // SAFETY: These are the Core Foundation C signatures. Use the default
    // allocator, a UTF-8 literal and release only the object we created.
    let valid = unsafe {
        let create = cf.function::<Create>(c"CFStringCreateWithCString")?;
        let length = cf.function::<Length>(c"CFStringGetLength")?;
        let release = cf.function::<Release>(c"CFRelease")?;
        let value = create(null_mut(), c"MyGo 原生核心".as_ptr(), 0x08000100);
        if value.is_null() {
            false
        } else {
            let len = length(value);
            release(value);
            len == 9
        }
    };
    emit(format_args!(
        r#"{{"coreFoundationStringVerified":{valid}}}"#
    ))?;
    Ok(i32::from(!valid))
}

pub(super) fn timezones() -> Result<i32> {
    let cf = Library::load(c"libCoreFoundation.so")?;
    type Create = unsafe extern "C" fn(Pointer, f64) -> Pointer;
    type Offset = unsafe extern "C" fn(Pointer, f64) -> f64;
    // SAFETY: These are the Core Foundation C signatures. Offset is queried
    // only on live zones returned by the same runtime.
    let valid = unsafe {
        let create = cf.function::<Create>(c"CFTimeZoneCreateWithTimeIntervalFromGMT")?;
        let offset = cf.function::<Offset>(c"CFTimeZoneGetSecondsFromGMT")?;
        let release = cf.function::<Release>(c"CFRelease")?;
        [-28800., 0., 28800.].into_iter().all(|expected| {
            let zone = create(null_mut(), expected);
            if zone.is_null() {
                return false;
            }
            let actual = offset(zone, 0.);
            release(zone);
            actual == expected
        })
    };
    emit(format_args!(
        r#"{{"coreFoundationTimeZonesVerified":{valid}}}"#
    ))?;
    Ok(i32::from(!valid))
}
