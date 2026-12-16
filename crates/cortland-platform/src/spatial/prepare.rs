//! Ask AVFoundation to prepare the codec for a local, metadata-only JOC asset.
//! No audio packets, license requests, private factories or queue interposition.
use super::{JOC_48KHZ, has_joc_decoder, joc_registered};
use mp4_demux::{
    Decode, TrackKind,
    boxes::SampleEntry,
    mux::{Fmp4SegmentMuxer, Sample},
};
use objc2::{MainThreadMarker, rc::autoreleasepool};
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

/// Run only at process startup, before the application event loop starts.
/// AVPlayer needs the main run loop to prepare its item. Registration is
/// OS-dependent. A worker must still check availability before routing audio.
pub fn prepare_joc_decoder() -> bool {
    if !objc2::available!(macos = 12.0) {
        return false;
    }
    if !joc_registered() {
        let Some(main) = MainThreadMarker::new() else {
            return false;
        };
        autoreleasepool(|_| prepare(main));
    }
    has_joc_decoder()
}

fn prepare(main: MainThreadMarker) -> Option<()> {
    let mut file = tempfile::Builder::new().suffix(".mp4").tempfile().ok()?;
    file.write_all(&initialization_segment()?).ok()?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(file.path().to_str()?));
    // SAFETY: The marker guarantees main-thread use. The local file lives
    // through item detachment, and the player never receives a play request.
    unsafe {
        let item = AVPlayerItem::playerItemWithURL(&url, main);
        let player = AVPlayer::playerWithPlayerItem(Some(&item), main);
        player.setMuted(true);
        let started = Instant::now();
        while !joc_registered()
            && item.status() != AVPlayerItemStatus::Failed
            && started.elapsed() < Duration::from_secs(1)
        {
            CFRunLoop::run_in_mode(kCFRunLoopDefaultMode, 0.005, false);
        }
        player.replaceCurrentItemWithPlayerItem(None);
    }
    Some(())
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
