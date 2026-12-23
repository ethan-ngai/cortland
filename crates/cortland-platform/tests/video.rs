#![cfg(target_os = "macos")]

use cortland_platform::video::{Codec, Decoder, SampleTime, StreamConfig, system_decoder};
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
#[ignore = "requires H.264 and HEVC hardware and ffmpeg with libx264 and libx265"]
fn hardware_frame_parity() {
    let sizes = [(322, 182), (1080, 1080), (2160, 2160)];
    for (codec, (width, height)) in [Codec::Hevc, Codec::Avc]
        .into_iter()
        .flat_map(|codec| sizes.map(|size| (codec, size)))
    {
        let (encoder, option, parameters, tag) = match codec {
            Codec::Hevc => (
                "libx265",
                "-x265-params",
                "pools=1:frame-threads=1:bframes=3:scenecut=0:log-level=error",
                "hvc1",
            ),
            Codec::Avc => (
                "libx264",
                "-x264-params",
                "threads=1:bframes=3:b-adapt=0:scenecut=0",
                "avc1",
            ),
        };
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
                encoder,
                "-pix_fmt",
                "yuv420p",
                "-preset",
                "ultrafast",
                option,
                parameters,
                "-tag:v",
                tag,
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
            if let Some(entry) = sample.sample_entry {
                let (sets, nal_length): (Vec<&[u8]>, _) = match entry {
                    SampleEntry::Hvc1(entry) => {
                        let hvcc = &entry.hvcc_box;
                        let sets = hvcc
                            .nalu_arrays
                            .iter()
                            .filter(|a| matches!(a.nal_unit_type.get(), 32..=34))
                            .flat_map(|a| a.nalus.iter().map(Vec::as_slice));
                        (sets.collect(), hvcc.length_size_minus_one.get() + 1)
                    }
                    SampleEntry::Avc1(entry) => {
                        let avcc = &entry.avcc_box;
                        let sets = avcc.sps_list.iter().chain(&avcc.pps_list);
                        (
                            sets.map(Vec::as_slice).collect(),
                            avcc.length_size_minus_one.get() + 1,
                        )
                    }
                    _ => panic!("unexpected sample entry"),
                };
                let config = |max_dimensions| StreamConfig {
                    codec,
                    parameter_sets: &sets,
                    nal_length,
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
        eprintln!(
            "{codec:?} {width}x{height} decode time per frame {:?}",
            elapsed / 12
        );
        assert!(reordered);
        assert_eq!(frames.len(), 12);
        // Retained frames must survive decoder teardown and thread transfer.
        let hash = std::thread::spawn(move || {
            let mut pixels = vec![0; (width * height * 4) as usize];
            let mut digest = Sha256::new();
            for frame in frames {
                assert_eq!(frame.dimensions(), (width, height));
                assert_eq!(frame.duration(), Duration::from_millis(40));
                assert!(frame.write_bgra((width, height), &mut pixels[1..]).is_err());
                frame.write_bgra((width, height), &mut pixels).unwrap();
                assert!(
                    pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| pixel[3] == 255)
                );
                digest.update(&pixels);
                let half = (width / 2, height / 2);
                let mut scaled = vec![0; (half.0 * half.1 * 4) as usize];
                frame.write_bgra(half, &mut scaled).unwrap();
                assert!(frame.write_bgra(half, &mut pixels).is_err());
                assert!(scaled.as_chunks::<4>().0.iter().any(|p| p[..3] != [0; 3]));
            }
            digest.finalize()
        })
        .join()
        .unwrap();
        eprintln!("{codec:?} {width}x{height} BGRA {hash:x}");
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
                codec: Codec::Hevc,
                parameter_sets,
                nal_length,
                timescale,
                max_dimensions: (1920, 1080),
            })
            .is_none()
        );
    }
}
