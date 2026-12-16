//! Public AVFoundation sample-buffer output. Session state lives on one audio worker.
#![allow(unsafe_code)]

mod flush;
mod prepare;
mod progress;
pub use prepare::{JocPreparation, prepare_joc_decoder};
mod route;
pub use route::spatial_route;

use crate::media_buffer::{block, created};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_av_foundation::{
    AVAudioSpatializationFormats, AVQueuedSampleBufferRendering,
    AVQueuedSampleBufferRenderingStatus, AVSampleBufferAudioRenderer,
    AVSampleBufferRenderSynchronizer,
};
use objc2_core_audio_types::AudioStreamPacketDescription;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescription,
    CMAudioFormatDescriptionCreateFromBigEndianSoundDescriptionBlockBuffer,
    CMAudioSampleBufferCreateReadyWithPacketDescriptions, CMSampleBuffer, CMSetAttachment, CMTime,
    CMTimeFlags, CMTimeRoundingMethod, kCMAttachmentMode_ShouldPropagate,
    kCMSampleBufferAttachmentKey_TrimDurationAtEnd,
    kCMSampleBufferAttachmentKey_TrimDurationAtStart, kCMSoundDescriptionFlavor_ISOFamily,
};
use std::ptr::{self, NonNull};

/// ISO audio sample entry for 48 kHz, 1024 kb/s 5.1 + JOC, with a dec3 box.
pub const JOC_48KHZ: &[u8] = b"\x00\x00\x00\x33ec-3\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\x06\0\x10\0\0\0\0\xbb\x80\0\0\0\0\0\x0fdec3\x20\0\x20\x0f\0\x01\x01";

const JOC_FORMAT: u32 = u32::from_be_bytes(*b"ec+3");

/// An EC-3 decoder alone can discard object metadata. Check for the JOC
/// component before selecting native output, without registering private codecs.
pub fn has_joc_decoder() -> bool {
    joc_registered() && audio_format(JOC_48KHZ).is_some_and(|format| decodes_joc(&format))
}

fn joc_registered() -> bool {
    use objc2_audio_toolbox::{
        AudioComponentDescription, AudioComponentFindNext, kAudioDecoderComponentType,
    };
    let decoder = AudioComponentDescription {
        componentType: kAudioDecoderComponentType,
        componentSubType: JOC_FORMAT,
        componentManufacturer: 0,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    // SAFETY: Null begins a search. AudioToolbox only reads this description.
    unsafe { !AudioComponentFindNext(ptr::null_mut(), NonNull::from(&decoder)).is_null() }
}

fn audio_format(description: &[u8]) -> Option<CFRetained<CMAudioFormatDescription>> {
    let data = block(description).ok()?;
    let mut format = ptr::null();
    // SAFETY: The block owns the full ISO sample entry. Core Media validates
    // the entry and transfers an owned audio description on success.
    unsafe {
        let status = CMAudioFormatDescriptionCreateFromBigEndianSoundDescriptionBlockBuffer(
            None,
            &data,
            Some(kCMSoundDescriptionFlavor_ISOFamily),
            NonNull::from(&mut format),
        );
        created(status, format.cast_mut()).ok()
    }
}

fn decodes_joc(format: &CMAudioFormatDescription) -> bool {
    // SAFETY: The returned list entry is borrowed only while the format is retained.
    unsafe { objc2_core_media::CMAudioFormatDescriptionGetRichestDecodableFormat(format).as_ref() }
        .is_some_and(|item| item.mASBD.mFormatID == JOC_FORMAT)
}

pub struct Renderer {
    flush: std::cell::OnceCell<flush::FlushObserver>,
    last_position: std::cell::Cell<i64>,
    progress: progress::ClockWatch,
    clock: Retained<AVSampleBufferRenderSynchronizer>,
    audio: Retained<AVSampleBufferAudioRenderer>,
    format: CFRetained<CMAudioFormatDescription>,
    rate: i32,
}

impl Renderer {
    pub fn open(description: &[u8], rate: i32, gain: f32) -> Option<Self> {
        if rate <= 0 || !objc2::available!(macos = 12.0) {
            return None;
        }
        let format = audio_format(description)?;
        // SAFETY: These objects are created, used and dropped on the same worker.
        // The newly created renderer has no previous synchronizer.
        autoreleasepool(|_| unsafe {
            let audio = AVSampleBufferAudioRenderer::new();
            audio.setVolume(gain);
            audio.setAllowedAudioSpatializationFormats(AVAudioSpatializationFormats::Multichannel);
            let clock = AVSampleBufferRenderSynchronizer::new();
            clock.setDelaysRateChangeUntilHasSufficientMediaData(false);
            clock.addRenderer(ProtocolObject::from_ref(&*audio));
            Some(Self {
                flush: std::cell::OnceCell::new(),
                last_position: std::cell::Cell::new(0),
                progress: progress::ClockWatch::default(),
                clock,
                audio,
                format,
                rate,
            })
        })
    }

    /// Core Media's selected decoder format. This cannot establish how
    /// objects are rendered by a particular output device.
    pub fn decodes_joc(&self) -> bool {
        decodes_joc(&self.format)
    }

    fn sample(
        &self,
        bytes: &[u8],
        frames: u32,
        pts: i64,
        trim_start: u32,
        trim_end: u32,
    ) -> Result<CFRetained<CMSampleBuffer>, i32> {
        if trim_start.saturating_add(trim_end) >= frames {
            return Err(-1);
        }
        let packet = AudioStreamPacketDescription {
            mStartOffset: 0,
            mVariableFramesInPacket: frames,
            mDataByteSize: bytes.len().try_into().map_err(|_| -1)?,
        };
        let data = block(bytes)?;
        let mut sample = ptr::null_mut();
        // SAFETY: The single packet spans the owned block and the session's
        // positive timescale applies to the timestamp and both trim intervals.
        unsafe {
            let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                None,
                &data,
                &self.format,
                1,
                CMTime::new(pts, self.rate),
                &packet,
                NonNull::from(&mut sample),
            );
            let sample = created(status, sample)?;
            for (frames, key) in [
                (trim_start, kCMSampleBufferAttachmentKey_TrimDurationAtStart),
                (trim_end, kCMSampleBufferAttachmentKey_TrimDurationAtEnd),
            ] {
                if frames > 0 {
                    let value = CMTime::new(frames.into(), self.rate)
                        .as_dictionary(None)
                        .ok_or(-1)?;
                    CMSetAttachment(
                        &sample,
                        key,
                        Some(&value),
                        kCMAttachmentMode_ShouldPropagate,
                    );
                }
            }
            Ok(sample)
        }
    }

    pub fn enqueue(
        &self,
        bytes: &[u8],
        frames: u32,
        pts: i64,
        trim_start: u32,
        trim_end: u32,
    ) -> Result<(), i32> {
        let sample = self.sample(bytes, frames, pts, trim_start, trim_end)?;
        // An empty renderer has nothing to lose during a route change.
        self.flush
            .get_or_init(|| flush::FlushObserver::new(&self.audio));
        // SAFETY: AVFoundation retains the complete sample for asynchronous playback.
        autoreleasepool(|_| unsafe { self.audio.enqueueSampleBuffer(&sample) });
        Ok(())
    }

    pub fn ready(&self) -> bool {
        // SAFETY: The renderer is live on this worker.
        autoreleasepool(|_| unsafe { self.audio.isReadyForMoreMediaData() })
    }

    pub fn position(&self) -> i64 {
        // SAFETY: The clock is live and the timescale was checked on open.
        let time = autoreleasepool(|_| unsafe {
            self.clock
                .currentTime()
                .convert_scale(self.rate, CMTimeRoundingMethod::RoundTowardZero)
        });
        let flags = time.flags;
        // The synchronizer can keep running through a route-induced flush.
        // Resume from the last observed media frame, never the empty clock.
        if flags.contains(CMTimeFlags::Valid)
            && !flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
            && !self.queue_was_flushed()
        {
            self.last_position.set(time.value);
        }
        self.last_position.get()
    }

    /// Poll during playback only. AVFoundation can report a healthy renderer
    /// with a full queue and a stopped clock. Retry once at the last frame.
    pub fn advancing(&self, queued_until: i64) -> bool {
        let frame = self.position();
        match self
            .progress
            .observe(frame, queued_until, std::time::Instant::now())
        {
            progress::Action::Wait => true,
            progress::Action::Restart => {
                self.update_rate(0., Some(frame));
                self.update_rate(1., Some(frame));
                true
            }
            progress::Action::Failed => false,
        }
    }

    pub fn set_rate(&self, speed: f32, position: Option<i64>) {
        self.progress.reset();
        self.update_rate(speed, position);
    }

    fn update_rate(&self, speed: f32, position: Option<i64>) {
        // SAFETY: The synchronized renderer remains attached and the optional
        // anchor uses the same positive timescale as the sample timestamps.
        autoreleasepool(|_| unsafe {
            if let Some(pts) = position {
                self.clock.setRate_time(speed, CMTime::new(pts, self.rate));
            } else {
                self.clock.setRate(speed);
            }
        });
    }

    pub fn set_gain(&self, gain: f32) {
        // SAFETY: The renderer is live on this worker.
        autoreleasepool(|_| unsafe { self.audio.setVolume(gain) });
    }

    /// Sticky until a full reset. A discarded queue cannot be reused merely
    /// because the synchronizer still reports a healthy playback rate.
    pub fn queue_was_flushed(&self) -> bool {
        self.flush
            .get()
            .is_some_and(flush::FlushObserver::discarded)
    }

    pub fn reset(&mut self, gain: f32) {
        self.last_position.set(0);
        self.flush.take();
        self.set_rate(0., Some(0));
        // SAFETY: The clock has stopped and the renderer has no pending producers.
        autoreleasepool(|_| unsafe { self.audio.flush() });
        self.set_gain(gain);
    }

    pub fn failure(&self) -> Option<i64> {
        // SAFETY: Both status and error belong to the worker's retained renderer.
        autoreleasepool(|_| unsafe {
            (self.audio.status() == AVQueuedSampleBufferRenderingStatus::Failed)
                .then(|| self.audio.error().map_or(-1, |error| error.code() as i64))
        })
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.set_rate(0., None);
        // SAFETY: Both objects outlive the final synchronous flush.
        autoreleasepool(|_| unsafe { self.audio.flush() });
    }
}

/// Apply the requested scheduling class to this playback worker.
pub fn set_thread_qos(interactive: bool) {
    use dispatch2::DispatchQoS;
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
    }
    let class = if interactive {
        DispatchQoS::UserInteractive
    } else {
        DispatchQoS::UserInitiated
    };
    // SAFETY: This takes no pointers and changes only the calling thread.
    unsafe { pthread_set_qos_class_self_np(class.0, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_media::CMAudioFormatDescriptionGetRichestDecodableFormat;
    use std::time::{Duration, Instant};

    #[test]
    fn rejects_invalid_rate_or_description() {
        assert!(Renderer::open(JOC_48KHZ, 0, 0.).is_none());
        assert!(Renderer::open(&[], 48000, 0.).is_none());
        assert!(Renderer::open(b"not a sample entry", 48000, 0.).is_none());
    }

    #[test]
    fn sample_retains_packet_and_timing_after_renderer_teardown() {
        let bytes = [0x5a; 4096];
        let sample = {
            let renderer = Renderer::open(JOC_48KHZ, 48000, 0.).unwrap();
            for (frames, start, end) in [(0, 0, 0), (1536, 1024, 512), (1536, u32::MAX, 1)] {
                assert!(renderer.sample(&bytes, frames, 0, start, end).is_err());
            }
            let mut packet = bytes.to_vec();
            let sample = renderer.sample(&packet, 1536, -128, 128, 64).unwrap();
            packet.fill(0);
            sample
        };

        let mut copied = [0u8; 4096];
        // SAFETY: The sample retains its data and format. The destination is
        // writable for the entire requested range and does not alias the block.
        let status = unsafe {
            let data = sample.data_buffer().unwrap();
            data.copy_data_bytes(0, copied.len(), NonNull::from(&mut copied).cast())
        };
        assert_eq!(status, 0);
        assert!(copied == bytes);
        check_trim(&sample);
    }

    fn check_trim(sample: &CMSampleBuffer) {
        // SAFETY: Timing properties are read on the owned immutable audio sample.
        let (start, duration) = unsafe {
            (
                sample.output_presentation_time_stamp(),
                sample.output_duration(),
            )
        };
        assert_eq!({ start.value }, 0);
        assert_eq!(duration.value * 48000, 1344 * i64::from(duration.timescale));
    }

    #[test]
    #[ignore = "requires a macOS audio output and CORTLAND_TEST_JOC pointing to OpenJOC timestamps.ec3"]
    fn muted_joc_renderer_cycle() {
        let packets = std::fs::read(std::env::var_os("CORTLAND_TEST_JOC").unwrap()).unwrap();
        assert_eq!(packets.len(), 6 * 4096);
        let mut renderer = Renderer::open(JOC_48KHZ, 48000, 0.).unwrap();
        // SAFETY: The renderer retains the audio format throughout this query.
        let richest =
            unsafe { CMAudioFormatDescriptionGetRichestDecodableFormat(&renderer.format).as_ref() }
                .unwrap();
        eprintln!(
            "spatial route = {}, richest decoder = {}",
            spatial_route(),
            String::from_utf8_lossy(&richest.mASBD.mFormatID.to_be_bytes())
        );
        let first = renderer
            .sample(&packets[..4096], 1536, -128, 128, 64)
            .unwrap();
        check_trim(&first);
        assert!(renderer.ready());
        for (index, packet) in packets
            .as_chunks::<4096>()
            .0
            .iter()
            .cycle()
            .take(24)
            .enumerate()
        {
            renderer
                .enqueue(packet, 1536, index as i64 * 1536, 0, 0)
                .unwrap();
        }
        let started = Instant::now();
        renderer.set_rate(1., Some(0));
        while renderer.position() < 4800 {
            assert!(!renderer.queue_was_flushed(), "automatic queue flush");
            assert_eq!(renderer.failure(), None);
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "renderer stalled"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!(
            "clock reached 100 ms after {:?}, JOC decoder registered = {}",
            started.elapsed(),
            has_joc_decoder()
        );
        renderer.set_rate(0., None);
        assert_eq!(renderer.failure(), None);
        let paused = renderer.position();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(renderer.position(), paused);
        renderer.reset(0.);
        assert_eq!(renderer.position(), 0);
        assert_eq!(renderer.failure(), None);
    }
}
