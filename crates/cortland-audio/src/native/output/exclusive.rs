use super::*;

pub(super) fn requested(
    settings: &OutputDspSettings,
    channels: usize,
    quality: Option<AudioQuality>,
) -> bool {
    settings.exclusive_mode && channels == 2 && quality != Some(AudioQuality::DolbyAtmos)
}

fn unavailable() -> CoreError {
    CoreError::Playback("Exclusive output unavailable. Check the device, close other audio apps or disable exclusive mode.".into())
}

#[cfg(not(target_os = "windows"))]
pub(super) struct Device {
    // Stop all callbacks before releasing ownership.
    _stream: Stream,
    #[cfg(target_os = "macos")]
    _lease: mac::Lease,
}

#[cfg(not(target_os = "windows"))]
impl Device {
    pub(super) fn open(name: &str, rate: u32, queue: &Arc<PcmQueue>) -> CoreResult<Self> {
        // CPAL 0.16 maps card names to plughw (direct ALSA PCM). Its
        // built-in plugin routes can be shared and must never be used here.
        #[cfg(target_os = "linux")]
        if matches!(name, "default" | "pipewire" | "pulse" | "jack" | "oss") {
            return Err(CoreError::Playback(
                "Select an ALSA hardware card for exclusive mode.".into(),
            ));
        }
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return Err(unavailable());
        }
        let device = named_outputs().remove(name).ok_or_else(unavailable)?;
        #[cfg(target_os = "macos")]
        let lease = mac::Lease::acquire(name)?;
        let mut formats: Vec<_> = device
            .supported_output_configs()
            .map_err(|_| unavailable())?
            .filter(|config| config.channels() == 2)
            .filter_map(|config| config.try_with_sample_rate(SampleRate(rate)))
            .collect();
        formats.sort_by_key(|c| {
            (
                c.sample_format() != SampleFormat::F32,
                c.sample_format().sample_size() < 3,
            )
        });
        for format in formats {
            if let Ok(stream) = start_stream(&device, format, queue) {
                return Ok(Self {
                    _stream: stream,
                    #[cfg(target_os = "macos")]
                    _lease: lease,
                });
            }
        }
        Err(CoreError::Playback(format!(
            "Can't open exclusive stereo at {rate} Hz. Check the device or disable exclusive mode."
        )))
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use coreaudio::audio_unit::macos_helpers::{
        get_device_id_from_name, get_hogging_pid, toggle_hog_mode,
    };
    use std::sync::Mutex;

    // Hog mode is a process-wide toggle, not a reference-counted lock.
    static OWNERSHIP: Mutex<()> = Mutex::new(());
    pub(super) struct Lease(u32);

    impl Lease {
        pub(super) fn acquire(name: &str) -> CoreResult<Self> {
            let _lock = OWNERSHIP.lock().map_err(|_| unavailable())?;
            let id = get_device_id_from_name(name, false).ok_or_else(unavailable)?;
            change_owner(
                true,
                || get_hogging_pid(id).ok(),
                || toggle_hog_mode(id).ok(),
            )?;
            Ok(Self(id))
        }
    }

    fn change_owner(
        acquire: bool,
        owner: impl Fn() -> Option<i32>,
        toggle: impl Fn() -> Option<i32>,
    ) -> CoreResult<()> {
        let ours = std::process::id() as i32;
        let (from, to) = if acquire { (-1, ours) } else { (ours, -1) };
        if owner() != Some(from) {
            return Err(unavailable());
        }
        if toggle() != Some(to) {
            // The helper writes before querying. Undo a successful write if the read failed.
            if acquire && owner() == Some(ours) {
                toggle();
            }
            return Err(unavailable());
        }
        Ok(())
    }

    #[test]
    fn ownership_is_never_stolen_or_released_twice() {
        use std::cell::Cell;
        let ours = std::process::id() as i32;
        let pid = Cell::new(-1);
        let owner = || Some(pid.get());
        let toggle = || {
            pid.set(if pid.get() == -1 { ours } else { -1 });
            owner()
        };
        change_owner(true, owner, toggle).unwrap();
        assert!(change_owner(true, owner, toggle).is_err());
        assert_eq!(pid.get(), ours);
        change_owner(false, owner, toggle).unwrap();
        assert!(change_owner(false, owner, toggle).is_err());
        assert_eq!(pid.get(), -1);
        assert!(
            change_owner(true, owner, || {
                toggle();
                None
            })
            .is_err()
        );
        assert_eq!(pid.get(), -1);
        pid.set(ours + 1);
        assert!(change_owner(true, owner, toggle).is_err());
        assert!(change_owner(false, owner, toggle).is_err());
        assert_eq!(pid.get(), ours + 1);
    }

    impl Drop for Lease {
        fn drop(&mut self) {
            let _lock = OWNERSHIP.lock().unwrap_or_else(|err| err.into_inner());
            let _ = change_owner(
                false,
                || get_hogging_pid(self.0).ok(),
                || toggle_hog_mode(self.0).ok(),
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) struct Device {
    _stream: miniaudio::Device,
}

#[cfg(target_os = "windows")]
impl Device {
    pub(super) fn open(name: &str, rate: u32, queue: &Arc<PcmQueue>) -> CoreResult<Self> {
        use miniaudio::{Backend, Context, DeviceConfig, DeviceType, Format, ShareMode};
        let context = Context::new(&[Backend::Wasapi], None).map_err(|_| unavailable())?;
        let mut selected = None;
        context
            .with_playback_devices(|devices| {
                let mut matches = devices.iter().filter(|d| d.name() == name);
                if let Some(device) = matches.next()
                    && matches.next().is_none()
                {
                    selected = Some(device.id().clone());
                }
            })
            .map_err(|_| unavailable())?;
        let mut config = DeviceConfig::new(DeviceType::Playback);
        config.set_sample_rate(rate);
        let output = config.playback_mut();
        output.set_device_id(Some(selected.ok_or_else(unavailable)?));
        output.set_share_mode(ShareMode::Exclusive);
        output.set_format(Format::F32);
        output.set_channels(2);
        let render = queue.clone();
        config.set_data_callback(move |_, frames, _| {
            render.render(frames.as_samples_mut::<f32>(), 2)
        });
        let report = queue.clone();
        config.set_stop_callback(move |_| {
            if !report.paused.load(Ordering::Acquire) {
                report.report_failure();
            }
        });
        let stream = miniaudio::Device::new(Some(context), &config).map_err(|_| unavailable())?;
        if stream.playback().share_mode() != ShareMode::Exclusive {
            return Err(unavailable());
        }
        stream.start().map_err(|_| unavailable())?;
        Ok(Self { _stream: stream })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo(rate: u32) -> StreamFormat {
        StreamFormat {
            channels: 2,
            sample_rate: rate,
            duration: Duration::ZERO,
            quality: None,
        }
    }

    fn settings(name: &str) -> OutputDspSettings {
        OutputDspSettings {
            output_device: Some(name.into()),
            exclusive_mode: true,
            ..Default::default()
        }
    }

    #[test]
    fn exclusive_requires_a_named_device_and_bypasses_spatial_audio() {
        let options = OutputDspSettings {
            exclusive_mode: true,
            ..Default::default()
        };
        assert!(PcmOutput::open(stereo(44100), 100, &WorkerWake::default(), &options).is_err());
        assert!(!requested(&options, 2, Some(AudioQuality::DolbyAtmos)));
        assert!(!requested(&options, 12, None));
        assert!(!requested(&OutputDspSettings::default(), 2, None));
    }

    #[test]
    fn paused_restore_is_lazy_and_rejects_route_or_mode_changes() {
        let format = stereo(48000);
        let mut options = settings("disconnected");
        let mut output = PcmOutput::open(format, 0, &WorkerWake::default(), &options).unwrap();
        assert!(matches!(
            output._stream,
            PcmStream::Exclusive { device: None, .. }
        ));
        assert!(!output.is_reusable());
        assert!(output.matches_route(format, &options));
        options.output_device = Some("another".into());
        assert!(!output.matches_route(format, &options));
        options = settings("disconnected");
        options.exclusive_mode = false;
        assert!(!output.matches_route(format, &options));
        output.push(&[0.0; 16]).unwrap();
        output.pause().unwrap();
        assert_eq!(output.queued_frames(), 8);
    }

    #[test]
    #[ignore = "requires an idle output and its current rate in CORTLAND_EXCLUSIVE_DEVICE and CORTLAND_EXCLUSIVE_RATE"]
    fn exclusive_silent_device_cycle() {
        let name = std::env::var("CORTLAND_EXCLUSIVE_DEVICE").unwrap();
        let rate = std::env::var("CORTLAND_EXCLUSIVE_RATE")
            .unwrap()
            .parse()
            .unwrap();
        let options = settings(&name);
        let mut output =
            PcmOutput::open(stereo(rate), 0, &WorkerWake::default(), &options).unwrap();
        #[cfg(target_os = "macos")]
        let owner = || {
            use coreaudio::audio_unit::macos_helpers::*;
            get_hogging_pid(get_device_id_from_name(&name, false).unwrap()).unwrap()
        };
        for _ in 0..2 {
            #[cfg(target_os = "macos")]
            assert_eq!(owner(), -1);
            output.push(&[0.0; 1024]).unwrap();
            output.resume().unwrap();
            output.resume().unwrap();
            #[cfg(target_os = "macos")]
            {
                assert_eq!(owner(), std::process::id() as i32);
                assert!(mac::Lease::acquire(&name).is_err());
            }
            for _ in 0..100 {
                if output.queued_frames() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(output.queued_frames(), 0);
            output.pause().unwrap();
            #[cfg(target_os = "macos")]
            assert_eq!(owner(), -1);
        }
        output.resume().unwrap();
        drop(output);
        #[cfg(target_os = "macos")]
        assert_eq!(owner(), -1);
    }
}
