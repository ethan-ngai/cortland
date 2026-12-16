//! AAPCS64 indirect returns for SDK methods with non-trivial C++ results.
#![allow(unsafe_code)]

use std::{arch::naked_asm, ffi::c_void};

/// # Safety
/// The method must accept one pointer and construct its result in the
/// caller-provided, properly aligned storage. The caller owns destruction.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn native_call_sret1(
    method: *const c_void,
    result: *mut c_void,
    argument: *mut c_void,
) {
    // SAFETY: Tail-call with the indirect result register set. No stack or
    // callee-saved registers change, so the method returns to our caller.
    naked_asm!("mov x16, x0", "mov x8, x1", "mov x0, x2", "br x16")
}

#[test]
fn passes_argument_and_indirect_return_separately() {
    #[repr(C)]
    struct Large([u64; 3]);

    unsafe extern "C" fn make(value: *const u64) -> Large {
        // SAFETY: The test supplies a live u64 for the duration of this call.
        Large([1, unsafe { *value }, 3])
    }

    let mut result = Large([0; 3]);
    let mut argument = 42_u64;
    // SAFETY: Large exceeds the register return limit. Both pointers refer
    // to distinct live objects matching the signature of make.
    unsafe {
        native_call_sret1(
            make as *const c_void,
            (&raw mut result).cast(),
            (&raw mut argument).cast(),
        );
    }
    assert_eq!(result.0, [1, 42, 3]);
}
