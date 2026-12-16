#![cfg(target_os = "macos")]

use cortland_platform::hevc::{Decoder, SampleTime, StreamConfig, system_decoder};
use mp4_demux::{
    boxes::SampleEntry,
    demux::{DemuxError, Fmp4FileDemuxer, Input},
};
use sha2::{Digest, Sha256};
use std::{
    process::Command,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires HEVC hardware and ffmpeg with libx265"]
fn hardware_frame_parity() {
    for (width, height) in [(322, 182), (1080, 1080), (2160, 2160)] {
        // Exercise padded strides, temporal reordering and both artwork resolutions.
        let clip = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=size={width}x{height}:rate=25"),
                "-frames:v",
                "12",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-x265-params",
                "pools=1:frame-threads=1:bframes=3:scenecut=0:log-level=error",
                "-tag:v",
                "hvc1",
                "-movflags",
                "frag_keyframe+empty_moov+default_base_moof",
                "-f",
                "mp4",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(
            clip.status.success(),
            "{}",
            String::from_utf8_lossy(&clip.stderr)
        );
        let mut elapsed = Duration::ZERO;
        let mut demux = Fmp4FileDemuxer::new();
        let mut decoder: Option<Box<dyn Decoder>> = None;
        let mut frames = Vec::new();
        let mut last_pts = None;
        let mut reordered = false;
        loop {
            let sample = match demux.next_sample() {
                Ok(Some(sample)) => sample,
                Ok(None) => break,
                Err(DemuxError::InputRequired(input)) => {
                    let start = input.position as usize;
                    let rest = &clip.stdout[start..];
                    demux.handle_input(Input {
                        position: input.position,
                        data: &rest[..input.size.unwrap_or(rest.len()).min(rest.len())],
                    });
                    continue;
                }
                Err(error) => panic!("{error:?}"),
            };
            if let Some(SampleEntry::Hvc1(entry)) = sample.sample_entry {
                let hvcc = &entry.hvcc_box;
                let sets: Vec<_> = hvcc
                    .nalu_arrays
                    .iter()
                    .filter(|a| matches!(a.nal_unit_type.get(), 32..=34))
                    .flat_map(|a| a.nalus.iter().map(Vec::as_slice))
                    .collect();
                let config = |max_dimensions| StreamConfig {
                    parameter_sets: &sets,
                    nal_length: hvcc.length_size_minus_one.get() + 1,
                    timescale: sample.track.timescale.get() as i32,
                    max_dimensions,
                };
                assert!(system_decoder(config((width, height - 1))).is_none());
                decoder = system_decoder(config((width, height)));
            }
            let session = decoder.as_mut().expect("hardware decoder");
            let decode = sample.timestamp as i64;
            let presentation = decode + sample.composition_time_offset.unwrap_or(0);
            reordered |= last_pts.is_some_and(|pts| presentation < pts);
            last_pts = Some(presentation);
            let start = sample.data_offset as usize;
            let start_time = Instant::now();
            session
                .submit(
                    &clip.stdout[start..start + sample.data_size],
                    SampleTime {
                        decode,
                        presentation,
                        duration: sample.duration,
                    },
                )
                .unwrap();
            while let Some(frame) = session.next_frame().unwrap() {
                frames.push(frame);
            }
            elapsed += start_time.elapsed();
        }
        let mut session = decoder.unwrap();
        session.finish().unwrap();
        assert!(session.next_frame().unwrap().is_none());
        assert!(
            session
                .submit(
                    &[1],
                    SampleTime {
                        decode: 0,
                        presentation: 0,
                        duration: 1
                    }
                )
                .is_err()
        );
        drop(session);
        eprintln!("{width}x{height} decode time per frame {:?}", elapsed / 12);
        assert!(reordered);
        assert_eq!(frames.len(), 12);
        // Retained frames must survive decoder teardown and thread transfer.
        let hash = std::thread::spawn(move || {
            let mut pixels = vec![0; (width * height * 4) as usize];
            let mut digest = Sha256::new();
            for frame in frames {
                assert_eq!(frame.dimensions(), (width, height));
                assert_eq!(frame.duration(), Duration::from_millis(40));
                assert!(frame.write_bgra(&mut pixels[1..]).is_err());
                frame.write_bgra(&mut pixels).unwrap();
                assert!(
                    pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| pixel[3] == 255)
                );
                digest.update(&pixels);
            }
            digest.finalize()
        })
        .join()
        .unwrap();
        eprintln!("{width}x{height} BGRA {hash:x}");
    }
}

#[test]
fn invalid_configuration_declines_hardware_decoding() {
    let sets: &[&[u8]] = &[&[1], &[2], &[3]];
    for (nal_length, timescale, parameter_sets) in [
        (4, 0, sets),
        (3, 25, sets),
        (4, 25, &sets[..2]),
        (4, 25, &[&[][..], &[2], &[3]][..]),
    ] {
        assert!(
            system_decoder(StreamConfig {
                parameter_sets,
                nal_length,
                timescale,
                max_dimensions: (1920, 1080),
            })
            .is_none()
        );
    }
}
