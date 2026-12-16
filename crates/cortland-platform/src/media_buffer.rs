//! Shared Core Media ownership for audio and video samples.
#![allow(unsafe_code)]

use objc2_core_foundation::{CFRetained, Type};
use objc2_core_media::{CMBlockBuffer, kCMBlockBufferAssureMemoryNowFlag};
use std::ptr::{self, NonNull};

/// # Safety
/// The pointer must be the +1 output of a Create or Copy call with this status.
pub(crate) unsafe fn created<T: Type>(status: i32, ptr: *mut T) -> Result<CFRetained<T>, i32> {
    if status != 0 {
        return Err(status);
    }
    // SAFETY: The caller transfers one owned reference on success.
    Ok(unsafe { CFRetained::from_raw(NonNull::new(ptr).ok_or(-1)?) })
}

/// Core Media can retain the bytes after the caller reuses its packet.
pub(crate) fn block(bytes: &[u8]) -> Result<CFRetained<CMBlockBuffer>, i32> {
    let len = bytes.len();
    if len == 0 {
        return Err(-1);
    }
    let mut data = ptr::null_mut();
    // SAFETY: Allocate and initialize the entire block before publishing it.
    // The source slice is readable for len bytes throughout the copy.
    unsafe {
        let status = CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            len,
            None,
            ptr::null(),
            0,
            len,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut data),
        );
        let data = created(status, data)?;
        let status = CMBlockBuffer::replace_data_bytes(NonNull::from(bytes).cast(), &data, 0, len);
        if status != 0 {
            return Err(status);
        }
        Ok(data)
    }
}
