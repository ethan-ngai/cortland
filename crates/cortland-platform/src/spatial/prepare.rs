//! Ask AVFoundation to prepare the codec for a local, metadata-only JOC asset.
//! No audio packets, license requests, private factories or queue interposition.
use super::{JOC_48KHZ, has_joc_decoder, joc_registered};
use mp4_demux::{
    Decode, TrackKind,
    boxes::SampleEntry,
    mux::{Fmp4SegmentMuxer, Sample},
};
use objc2::{
    MainThreadMarker,
    rc::{Retained, autoreleasepool},
};
use objc2_av_foundation::{AVPlayer, AVPlayerItem, AVPlayerItemStatus};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_foundation::{NSString, NSURL};
use std::{
    io::Write,
    time::{Duration, Instant},
};

fn initialization_segment() -> Option<Vec<u8>> {
    let mut muxer = Fmp4SegmentMuxer::new().ok()?;
    // The muxer learns the track format from a packet description. Keep
    // only ftyp and moov. No media segment is submitted or played.
    muxer
        .create_media_segment_metadata(&[Sample {
            track_kind: TrackKind::Audio,
            timescale: 48_000.try_into().ok()?,
            sample_entry: Some(SampleEntry::decode(JOC_48KHZ).ok()?.0),
            duration: 1536,
            keyframe: true,
            composition_time_offset: None,
            data_offset: 0,
            data_size: 4096,
        }])
        .ok()?;
    muxer.init_segment_bytes().ok()
}

/// A muted, metadata-only player scoped to the main thread. Keep this alive
/// while the application services its run loop. Dropping it cancels setup.
pub struct JocPreparation {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    _file: tempfile::NamedTempFile,
    started: Instant,
}

impl JocPreparation {
    /// No work is necessary if the decoder is already registered. Check
    /// `has_joc_decoder` before actual playback, even after preparation.
    pub fn start() -> Option<Self> {
        if !objc2::available!(macos = 12.0) || joc_registered() {
            return None;
        }
        let main = MainThreadMarker::new()?;
        let mut file = tempfile::Builder::new().suffix(".mp4").tempfile().ok()?;
        file.write_all(&initialization_segment()?).ok()?;
        autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(file.path().to_str()?));
            // SAFETY: The marker guarantees main-thread use. Both objects
            // and the private file remain owned until item detachment.
            let (item, player) = unsafe {
                let item = AVPlayerItem::playerItemWithURL(&url, main);
                let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
                player.setMuted(true);
                (item, player)
            };
            Some(Self {
                player,
                item,
                _file: file,
                started: Instant::now(),
            })
        })
    }

    pub fn pending(&self) -> bool {
        self.started.elapsed() < Duration::from_secs(1)
            && !joc_registered()
            // SAFETY: The retained item is queried on its owning main thread.
            && autoreleasepool(|_| unsafe { self.item.status() != AVPlayerItemStatus::Failed })
    }
}

impl Drop for JocPreparation {
    fn drop(&mut self) {
        // SAFETY: Detach the retained item before releasing its backing file.
        autoreleasepool(|_| unsafe { self.player.replaceCurrentItemWithPlayerItem(None) });
    }
}

/// For command-line players without an application event loop. Never pump a
/// nested run loop from an active UI callback.
pub fn prepare_joc_decoder() -> bool {
    if !objc2::available!(macos = 12.0) {
        return false;
    }
    if let Some(preparation) = JocPreparation::start() {
        while preparation.pending() {
            // SAFETY: Preparation can only start on the main thread, and
            // Core Foundation supplies the process-lifetime default mode.
            unsafe { CFRunLoop::run_in_mode(kCFRunLoopDefaultMode, 0.005, false) };
        }
    }
    has_joc_decoder()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_only_writes_codec_metadata() {
        let bytes = initialization_segment().unwrap();
        assert!(bytes.len() < 1024);
        assert!(
            bytes
                .windows(JOC_48KHZ.len())
                .any(|entry| entry == JOC_48KHZ)
        );
        assert_eq!(&bytes[4..8], b"ftyp");
        let offset = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[offset + 4..offset + 8], b"moov");
        let size = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(offset + size, bytes.len());
    }
}
