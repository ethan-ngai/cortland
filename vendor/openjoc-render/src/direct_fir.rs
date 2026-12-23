//! Adjacent-output SIMD for the current-input interior of the static FIR.
//!
//! Each lane is a separate output sample, initialized with the preceding
//! sources' accumulated output. Tap order and gain/multiply/add rounding stay
//! identical to the scalar loop. History, prefix, and remainder stay scalar.

use crate::{BinauralRegisteredSource, OutputChannel};

/// Advances over complete SIMD groups, or leaves `offset` unchanged when this
/// machine has no supported accelerator. Errors retain sample-then-ear order.
pub(crate) fn accumulate_interior(
    source: &BinauralRegisteredSource,
    samples: &[f64],
    left: &mut [f64],
    right: &mut [f64],
    offset: usize,
) -> Result<usize, (OutputChannel, usize)> {
    #[cfg(target_arch = "aarch64")]
    if samples.len() - offset >= 4 {
        return accumulate_aarch64_unrolled(source, samples, left, right, offset);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if samples.len() - offset >= 4 && std::is_x86_feature_detected!("avx") {
        // SAFETY: AVX and OS support were detected above. The helper checks all
        // slice/bounds invariants before its first raw-pointer operation.
        #[allow(unsafe_code)]
        return unsafe { accumulate_avx(source, samples, left, right, offset) };
    }
    // Other architectures retain the original scalar implementation.
    let _ = (source, samples, left, right);
    Ok(offset)
}

// Keep the four output samples independent while exposing enough instruction
// level parallelism for AArch64 without changing the arithmetic graph. Each
// lane starts from its existing accumulator and visits every tap in ascending
// order; gain multiplication, tap multiplication, and addition remain
// separate operations. This is deliberately safe Rust; non-AArch64 targets
// retain the existing scalar fallback.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
fn accumulate_aarch64_unrolled(
    source: &BinauralRegisteredSource,
    samples: &[f64],
    left: &mut [f64],
    right: &mut [f64],
    mut offset: usize,
) -> Result<usize, (OutputChannel, usize)> {
    let tap_count = source.left_taps.len();
    assert!(tap_count > 0);
    assert_eq!(tap_count, source.right_taps.len());
    assert_eq!(samples.len(), left.len());
    assert_eq!(samples.len(), right.len());
    assert!(offset >= tap_count - 1 && offset <= samples.len());
    let gain = source.definition.gain;
    while samples.len() - offset >= 4 {
        let mut left_0 = left[offset];
        let mut right_0 = right[offset];
        let mut left_1 = left[offset + 1];
        let mut right_1 = right[offset + 1];
        let mut left_2 = left[offset + 2];
        let mut right_2 = right[offset + 2];
        let mut left_3 = left[offset + 3];
        let mut right_3 = right[offset + 3];
        for tap_index in 0..tap_count {
            let left_tap = source.left_taps[tap_index];
            let right_tap = source.right_taps[tap_index];

            let input_0 = samples[offset - tap_index] * gain;
            left_0 += input_0 * left_tap;
            right_0 += input_0 * right_tap;

            let input_1 = samples[offset - tap_index + 1] * gain;
            left_1 += input_1 * left_tap;
            right_1 += input_1 * right_tap;

            let input_2 = samples[offset - tap_index + 2] * gain;
            left_2 += input_2 * left_tap;
            right_2 += input_2 * right_tap;

            let input_3 = samples[offset - tap_index + 3] * gain;
            left_3 += input_3 * left_tap;
            right_3 += input_3 * right_tap;
        }
        left[offset] = left_0;
        right[offset] = right_0;
        left[offset + 1] = left_1;
        right[offset + 1] = right_1;
        left[offset + 2] = left_2;
        right[offset + 2] = right_2;
        left[offset + 3] = left_3;
        right[offset + 3] = right_3;
        for lane in 0..4 {
            if !left[offset + lane].is_finite() {
                return Err((OutputChannel::Left, offset + lane));
            }
            if !right[offset + lane].is_finite() {
                return Err((OutputChannel::Right, offset + lane));
            }
        }
        offset += 4;
    }
    Ok(offset)
}

/// Accumulates complete groups of eight outputs from the start of a block.
///
/// `source.window` places the gained history directly before the gained block,
/// so samples that reach back into history use the same loop as the interior.
/// Every output keeps its own accumulator and visits taps in ascending order.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
pub(crate) fn accumulate_window(
    source: &mut BinauralRegisteredSource,
    samples: &[f64],
    left: &mut [f64],
    right: &mut [f64],
) -> Result<usize, (OutputChannel, usize)> {
    const LANES: usize = 8;
    let gain = source.definition.gain;
    source.window.clear();
    source.window.extend_from_slice(&source.history);
    source
        .window
        .extend(samples.iter().map(|sample| sample * gain));
    let (left, _) = left.as_chunks_mut::<LANES>();
    let (right, _) = right.as_chunks_mut::<LANES>();
    let taps = source.left_taps.iter().zip(&source.right_taps);
    let reach = source.history.len() + LANES;
    for (group, (left, right)) in left.iter_mut().zip(right).enumerate() {
        let start = group * LANES;
        let inputs = source.window[start..start + reach]
            .array_windows::<LANES>()
            .rev();
        let (mut left_acc, mut right_acc) = (*left, *right);
        for (input, (&left_tap, &right_tap)) in inputs.zip(taps.clone()) {
            for lane in 0..LANES {
                left_acc[lane] += input[lane] * left_tap;
                right_acc[lane] += input[lane] * right_tap;
            }
        }
        (*left, *right) = (left_acc, right_acc);
        for lane in 0..LANES {
            if !left_acc[lane].is_finite() {
                return Err((OutputChannel::Left, start + lane));
            }
            if !right_acc[lane].is_finite() {
                return Err((OutputChannel::Right, start + lane));
            }
        }
    }
    Ok(samples.len() / LANES * LANES)
}

// This is the only unsafe DSP boundary. No global CPU target flags, FMA,
// horizontal reductions, alignment assumptions, or floating-point mode changes.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[allow(unsafe_code)]
#[target_feature(enable = "avx")]
unsafe fn accumulate_avx(
    source: &BinauralRegisteredSource,
    samples: &[f64],
    left: &mut [f64],
    right: &mut [f64],
    mut offset: usize,
) -> Result<usize, (OutputChannel, usize)> {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::{
        _mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_storeu_pd,
    };
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::{
        _mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_storeu_pd,
    };

    let tap_count = source.left_taps.len();
    assert!(tap_count > 0);
    assert_eq!(tap_count, source.right_taps.len());
    assert_eq!(samples.len(), left.len());
    assert_eq!(samples.len(), right.len());
    assert!(offset >= tap_count - 1 && offset <= samples.len());
    let gain = _mm256_set1_pd(source.definition.gain);
    while samples.len() - offset >= 4 {
        // SAFETY: offset + 3 < every output length. loadu/storeu accept any
        // alignment; the distinct mutable slices cannot alias each other/input.
        let (mut left_acc, mut right_acc) = unsafe {
            (
                _mm256_loadu_pd(left.as_ptr().add(offset)),
                _mm256_loadu_pd(right.as_ptr().add(offset)),
            )
        };
        for tap_index in 0..tap_count {
            // SAFETY: offset >= tap_count - 1 >= tap_index, and the last
            // loaded lane is offset - tap_index + 3 <= offset + 3 < len.
            let input = unsafe { _mm256_loadu_pd(samples.as_ptr().add(offset - tap_index)) };
            let input = _mm256_mul_pd(input, gain);
            left_acc = _mm256_add_pd(
                left_acc,
                _mm256_mul_pd(input, _mm256_set1_pd(source.left_taps[tap_index])),
            );
            right_acc = _mm256_add_pd(
                right_acc,
                _mm256_mul_pd(input, _mm256_set1_pd(source.right_taps[tap_index])),
            );
        }
        // SAFETY: the same four in-bounds output elements loaded above.
        unsafe {
            _mm256_storeu_pd(left.as_mut_ptr().add(offset), left_acc);
            _mm256_storeu_pd(right.as_mut_ptr().add(offset), right_acc);
        }
        // Computing later lanes ahead is unobservable: public numeric failure
        // clears both output slices, leaves histories intact, and requires reset.
        for lane in 0..4 {
            if !left[offset + lane].is_finite() {
                return Err((OutputChannel::Left, offset + lane));
            }
            if !right[offset + lane].is_finite() {
                return Err((OutputChannel::Right, offset + lane));
            }
        }
        offset += 4;
    }
    Ok(offset)
}
