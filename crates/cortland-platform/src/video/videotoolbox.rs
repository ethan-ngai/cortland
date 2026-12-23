//! Synchronous hardware decoding. All Core Foundation ownership stays here.
#![allow(unsafe_code)]

use super::{super::Codec, DecodeFailed, SampleTime, StreamConfig};
use crate::media_buffer::{block, created};
use cortland_core::traits::artwork_video_dimensions_supported;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFType, Type};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime, CMTimeFlags,
    CMTimeRoundingMethod, CMVideoFormatDescriptionCreateFromH264ParameterSets,
    CMVideoFormatDescriptionCreateFromHEVCParameterSets, CMVideoFormatDescriptionGetDimensions,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetDataSize, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVImageBufferYCbCrMatrixKey, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelFormatType_32BGRA,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTPixelTransferSession, VTSessionCopyProperty,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
    kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder,
};
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) struct Session {
    decoder: CFRetained<VTDecompressionSession>,
    format: CFRetained<CMFormatDescription>,
    codec: Codec,
    scale: i32,
    converter: Arc<Mutex<Converter>>,
}

// SAFETY: Only the unique owner submits samples. No callbacks outlive a submission.
unsafe impl Send for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: No in-flight work remains. Both retained objects are still alive.
        unsafe { self.decoder.invalidate() };
    }
}

fn format(config: &StreamConfig<'_>) -> Option<CFRetained<CMFormatDescription>> {
    if config.timescale <= 0
        || !matches!(config.nal_length, 1 | 2 | 4)
        || config.parameter_sets.len() < if config.codec == Codec::Hevc { 3 } else { 2 }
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
        let count = pointers.len();
        let pointers = NonNull::from(pointers.as_slice()).cast();
        let lengths = NonNull::from(lengths.as_slice()).cast();
        let nal_length = config.nal_length.into();
        let output = NonNull::from(&mut result);
        let status = match config.codec {
            Codec::Avc => CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None, count, pointers, lengths, nal_length, output,
            ),
            Codec::Hevc => CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                None, count, pointers, lengths, nal_length, None, output,
            ),
        };
        let format = created(status, result.cast_mut()).ok()?;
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
        let mut decoder = ptr::null_mut();
        // SAFETY: Both framework keys are immutable. The dictionaries retain their
        // values and the session copies the callback record with no borrowed context.
        let decoder = unsafe {
            let spec = CFDictionary::from_slices(
                &[kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder],
                &[CFBoolean::new(true)],
            );
            // Frames stay in the decoder's own format until presentation picks a size.
            let status = VTDecompressionSession::create(
                None,
                &format,
                Some(spec.as_opaque()),
                None,
                &callback,
                NonNull::from(&mut decoder),
            );
            created(status, decoder).ok()?
        };
        let session = Self {
            decoder,
            format,
            codec: config.codec,
            scale: config.timescale,
            converter: Arc::new(Mutex::new(Converter::new()?)),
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
            created(status, value).ok()
        };
        property
            .as_deref()
            .and_then(CFType::downcast_ref::<CFBoolean>)
            .is_some_and(CFBoolean::as_bool)
    }

    fn sample(&self, bytes: &[u8], time: SampleTime) -> Option<CFRetained<CMSampleBuffer>> {
        let len = bytes.len();
        let data = block(bytes).ok()?;
        let mut sample = ptr::null_mut();
        // SAFETY: The single timing and size entries describe the retained data block.
        unsafe {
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
            created(status, sample).ok()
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
        if self.codec == Codec::Avc {
            // SAFETY: The key and its value are the matching immutable framework strings.
            unsafe {
                output.pixels.set_attachment(
                    kCVImageBufferYCbCrMatrixKey,
                    kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                    CVAttachmentMode::ShouldPropagate,
                );
            }
        }
        Some(Frame {
            pixels: output.pixels,
            converter: self.converter.clone(),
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
        if let Some(image) = image.as_ref() {
            *context.cast::<Option<Output>>() = Some(Output {
                pixels: image.retain(),
                pts,
                duration,
            });
        }
    }
}

/// Scales and converts decoded frames through one reused destination.
struct Converter {
    session: CFRetained<VTPixelTransferSession>,
    output: Option<CFRetained<CVPixelBuffer>>,
}

// SAFETY: The session and its destination are only reached through the owning mutex.
unsafe impl Send for Converter {}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: Transfers are synchronous, so none can be running here.
        unsafe { self.session.invalidate() };
    }
}

impl Converter {
    fn new() -> Option<Self> {
        let mut session = ptr::null_mut();
        // SAFETY: The output pointer is writable and receives a +1 session.
        let session = unsafe {
            let status = VTPixelTransferSession::create(None, NonNull::from(&mut session));
            created(status, session).ok()?
        };
        Some(Self {
            session,
            output: None,
        })
    }

    fn output(&mut self, (width, height): (usize, usize)) -> Result<&CVPixelBuffer, DecodeFailed> {
        let current = self.output.take().filter(|output| {
            CVPixelBufferGetWidth(output) == width && CVPixelBufferGetHeight(output) == height
        });
        let output = if let Some(output) = current {
            output
        } else {
            let mut output = ptr::null_mut();
            // SAFETY: The attributes hold an empty IOSurface dictionary under its framework
            // key. Core Video validates the dimensions and returns a +1 buffer.
            unsafe {
                let surface = CFDictionary::<CFType, CFType>::empty();
                let attributes = CFDictionary::from_slices(
                    &[kCVPixelBufferIOSurfacePropertiesKey],
                    &[surface.as_opaque()],
                );
                let status = CVPixelBufferCreate(
                    None,
                    width,
                    height,
                    kCVPixelFormatType_32BGRA,
                    Some(attributes.as_opaque()),
                    NonNull::from(&mut output),
                );
                created(status, output).map_err(|_| DecodeFailed)?
            }
        };
        Ok(self.output.insert(output))
    }
}

pub(super) struct Frame {
    pixels: CFRetained<CVPixelBuffer>,
    converter: Arc<Mutex<Converter>>,
    pub(super) pts: i64,
    pub(super) ticks: i64,
    duration: Duration,
}

// SAFETY: Retained, read-only buffers can move between threads.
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

    fn write_bgra(
        &self,
        (width, height): (u32, u32),
        pixels: &mut [u8],
    ) -> Result<(), DecodeFailed> {
        let (width, height) = (width as usize, height as usize);
        let row = width.checked_mul(4).ok_or(DecodeFailed)?;
        if row == 0 || height == 0 || row.checked_mul(height) != Some(pixels.len()) {
            return Err(DecodeFailed);
        }
        let mut converter = self.converter.lock().map_err(|_| DecodeFailed)?;
        let session = converter.session.clone();
        let buffer = converter.output((width, height))?;
        // SAFETY: Both buffers are live and no CPU lock is held. The transfer finishes
        // before it returns, and the mutex keeps the destination exclusive until then.
        if unsafe { session.transfer_image(&self.pixels, buffer) } != 0 {
            return Err(DecodeFailed);
        }
        // SAFETY: The BGRA buffer is locked for reading until the guard drops.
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
