//! Synchronous hardware decoding. All Core Foundation ownership stays here.
#![allow(unsafe_code)]

use super::{DecodeFailed, SampleTime, StreamConfig};
use cortland_core::traits::artwork_video_dimensions_supported;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFType, Type};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, CMTimeFlags,
    CMTimeRoundingMethod, CMVideoFormatDescriptionCreateFromHEVCParameterSets,
    CMVideoFormatDescriptionGetDimensions, kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetDataSize, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTSessionCopyProperty,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
    kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder,
};
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    time::Duration,
};

pub(super) struct Session {
    decoder: CFRetained<VTDecompressionSession>,
    format: CFRetained<CMFormatDescription>,
    scale: i32,
}

// SAFETY: Only the unique owner submits samples. No callbacks outlive a submission.
unsafe impl Send for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: No in-flight work remains. Both retained objects are still alive.
        unsafe { self.decoder.invalidate() };
    }
}

/// The pointer must be the +1 output of a Create or Copy call with this status.
unsafe fn created<T: Type>(status: i32, ptr: *mut T) -> Option<CFRetained<T>> {
    if status != 0 {
        return None;
    }
    // SAFETY: The caller transfers one owned reference on success.
    Some(unsafe { CFRetained::from_raw(NonNull::new(ptr)?) })
}

fn format(config: &StreamConfig<'_>) -> Option<CFRetained<CMFormatDescription>> {
    if config.timescale <= 0
        || !matches!(config.nal_length, 1 | 2 | 4)
        || config.parameter_sets.len() < 3
        || config.parameter_sets.iter().any(|set| set.is_empty())
    {
        return None;
    }
    let (pointers, lengths): (Vec<_>, Vec<_>) = config
        .parameter_sets
        .iter()
        .map(|set| (NonNull::from(*set).cast::<u8>(), set.len()))
        .unzip();
    let mut result = ptr::null();
    // SAFETY: The parallel, nonempty arrays borrow valid slices through this call.
    // Core Media reads the parameters and returns an owned format description.
    unsafe {
        let status = CMVideoFormatDescriptionCreateFromHEVCParameterSets(
            None,
            pointers.len(),
            NonNull::from(pointers.as_slice()).cast(),
            NonNull::from(lengths.as_slice()).cast(),
            config.nal_length.into(),
            None,
            NonNull::from(&mut result),
        );
        let format = created(status, result.cast_mut())?;
        let size = CMVideoFormatDescriptionGetDimensions(&format);
        let dimensions = (size.width.try_into().ok()?, size.height.try_into().ok()?);
        artwork_video_dimensions_supported(dimensions, config.max_dimensions).then_some(format)
    }
}

impl Session {
    pub(super) fn open(config: StreamConfig<'_>) -> Option<Self> {
        let format = format(&config)?;
        let callback = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(receive),
            decompressionOutputRefCon: ptr::null_mut(),
        };
        let bgra = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
        let mut decoder = ptr::null_mut();
        // SAFETY: Both framework keys are immutable. The dictionaries retain their
        // values and the session copies the callback record with no borrowed context.
        let decoder = unsafe {
            let spec = CFDictionary::from_slices(
                &[kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder],
                &[CFBoolean::new(true)],
            );
            let attributes =
                CFDictionary::from_slices(&[kCVPixelBufferPixelFormatTypeKey], &[&*bgra]);
            let status = VTDecompressionSession::create(
                None,
                &format,
                Some(spec.as_opaque()),
                Some(attributes.as_opaque()),
                &callback,
                NonNull::from(&mut decoder),
            );
            created(status, decoder)?
        };
        let session = Self {
            decoder,
            format,
            scale: config.timescale,
        };
        session.hardware_active().then_some(session)
    }

    fn hardware_active(&self) -> bool {
        let mut value = ptr::null_mut::<CFType>();
        // SAFETY: This is a live VTSession and the property output is a +1 CF object.
        let property = unsafe {
            let status = VTSessionCopyProperty(
                &self.decoder,
                kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
                None,
                (&raw mut value).cast(),
            );
            created(status, value)
        };
        property
            .as_deref()
            .and_then(CFType::downcast_ref::<CFBoolean>)
            .is_some_and(CFBoolean::as_bool)
    }

    fn sample(&self, bytes: &[u8], time: SampleTime) -> Option<CFRetained<CMSampleBuffer>> {
        let len = bytes.len();
        let mut data = ptr::null_mut();
        let mut sample = ptr::null_mut();
        // SAFETY: Core Media allocates the entire block. The source is readable
        // for len bytes and the single timing and size entries describe that block.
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
            if CMBlockBuffer::replace_data_bytes(NonNull::from(bytes).cast(), &data, 0, len) != 0 {
                return None;
            }
            let timing = CMSampleTimingInfo {
                duration: CMTime::new(time.duration.into(), self.scale),
                presentationTimeStamp: CMTime::new(time.presentation, self.scale),
                decodeTimeStamp: CMTime::new(time.decode, self.scale),
            };
            let status = CMSampleBuffer::create_ready(
                None,
                Some(&data),
                Some(&self.format),
                1,
                1,
                &timing,
                1,
                &len,
                NonNull::from(&mut sample),
            );
            created(status, sample)
        }
    }

    pub(super) fn decode(&mut self, bytes: &[u8], time: SampleTime) -> Option<Frame> {
        let sample = self.sample(bytes, time)?;
        let mut output: Option<Output> = None;
        let mut info = VTDecodeInfoFlags::empty();
        // SAFETY: One sample, with asynchronous and temporal processing disabled.
        // VideoToolbox completes the callback before returning to this stack frame.
        let status = unsafe {
            self.decoder.decode_frame(
                &sample,
                VTDecodeFrameFlags::empty(),
                (&raw mut output).cast(),
                &mut info,
            )
        };
        if status != 0 || info.contains(VTDecodeInfoFlags::FrameDropped) {
            return None;
        }
        let output = output?;
        let ticks = timestamp(output.duration, self.scale)?;
        if ticks <= 0 {
            return None;
        }
        Some(Frame {
            pixels: output.pixels,
            pts: timestamp(output.pts, self.scale)?,
            ticks,
            duration: Duration::from_secs_f64(ticks as f64 / f64::from(self.scale)),
        })
    }
}

fn timestamp(time: CMTime, scale: i32) -> Option<i64> {
    let flags = time.flags;
    if !flags.contains(CMTimeFlags::Valid) || flags.intersects(CMTimeFlags::ImpliedValueFlagsMask) {
        return None;
    }
    // SAFETY: The input is numeric and the session has a validated positive scale.
    Some(unsafe { time.convert_scale(scale, CMTimeRoundingMethod::Default) }.value)
}

struct Output {
    pixels: CFRetained<CVPixelBuffer>,
    pts: CMTime,
    duration: CMTime,
}

unsafe extern "C-unwind" fn receive(
    _: *mut c_void,
    context: *mut c_void,
    status: i32,
    flags: VTDecodeInfoFlags,
    image: *mut CVPixelBuffer,
    pts: CMTime,
    duration: CMTime,
) {
    if status != 0 || flags.contains(VTDecodeInfoFlags::FrameDropped) {
        return;
    }
    // SAFETY: The callback borrows a pixel buffer from VideoToolbox. Retain
    // it before returning and write only to the single synchronous output slot.
    unsafe {
        if let Some(image) = image.as_ref()
            && CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA
        {
            *context.cast::<Option<Output>>() = Some(Output {
                pixels: image.retain(),
                pts,
                duration,
            });
        }
    }
}

pub(super) struct Frame {
    pixels: CFRetained<CVPixelBuffer>,
    pub(super) pts: i64,
    pub(super) ticks: i64,
    duration: Duration,
}

// SAFETY: Retained, read-only buffers can move between threads. CPU access is locked.
unsafe impl Send for Frame {}

struct ReadLock<'a>(&'a CVPixelBuffer);

impl Drop for ReadLock<'_> {
    fn drop(&mut self) {
        // SAFETY: Constructed only after a successful matching read lock.
        unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags::ReadOnly) };
    }
}

impl super::super::Frame for Frame {
    fn dimensions(&self) -> (u32, u32) {
        (
            CVPixelBufferGetWidth(&self.pixels) as u32,
            CVPixelBufferGetHeight(&self.pixels) as u32,
        )
    }

    fn duration(&self) -> Duration {
        self.duration
    }

    fn write_bgra(&self, pixels: &mut [u8]) -> Result<(), DecodeFailed> {
        let buffer = &self.pixels;
        let row = CVPixelBufferGetWidth(buffer)
            .checked_mul(4)
            .ok_or(DecodeFailed)?;
        let height = CVPixelBufferGetHeight(buffer);
        if row == 0 || height == 0 || row.checked_mul(height) != Some(pixels.len()) {
            return Err(DecodeFailed);
        }
        // SAFETY: The retained BGRA buffer is locked for reading until the guard drops.
        if unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) } != 0 {
            return Err(DecodeFailed);
        }
        let _lock = ReadLock(buffer);
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
        let size = stride.checked_mul(height).ok_or(DecodeFailed)?;
        if base.is_null()
            || stride < row
            || size > CVPixelBufferGetDataSize(buffer)
            || size > isize::MAX as usize
        {
            return Err(DecodeFailed);
        }
        for (y, target) in pixels.chunks_exact_mut(row).enumerate() {
            // SAFETY: Checked dimensions and stride bound each row in the locked buffer.
            // Exclude padding, which may be uninitialized.
            let source = unsafe { std::slice::from_raw_parts(base.add(y * stride), row) };
            target.copy_from_slice(source);
        }
        Ok(())
    }
}
