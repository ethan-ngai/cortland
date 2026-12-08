//! Windows Spatial Sound 7.1.4 static bed. The rendering apartment owns all
//! Core Audio interfaces and the event on which Windows requests frames.

use std::{
    mem::{ManuallyDrop, size_of},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use cortland_core::{CoreError, CoreResult};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::{
            AudioCategory_Media, AudioObjectType, AudioObjectType_BackLeft,
            AudioObjectType_BackRight, AudioObjectType_FrontCenter, AudioObjectType_FrontLeft,
            AudioObjectType_FrontRight, AudioObjectType_LowFrequency, AudioObjectType_SideLeft,
            AudioObjectType_SideRight, AudioObjectType_TopBackLeft, AudioObjectType_TopBackRight,
            AudioObjectType_TopFrontLeft, AudioObjectType_TopFrontRight, IMMDeviceEnumerator,
            ISpatialAudioClient, ISpatialAudioObject, ISpatialAudioObjectRenderStream,
            MMDeviceEnumerator, SpatialAudioObjectRenderStreamActivationParams, WAVEFORMATEX,
            eMultimedia, eRender,
        },
        System::{
            Com::{
                BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
                StructuredStorage::{
                    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
                },
            },
            Threading::{CreateEventW, WaitForSingleObject},
            Variant::VT_BLOB,
        },
    },
    core::PCWSTR,
};

use super::{atmos::SPATIAL_BED_CHANNELS, output::PcmQueue};

const SPATIAL_RATE: u32 = 48_000;

// Order matches OpenJOC's named 7.1.4 layout, rather than the bit-mask order.
const OBJECTS: [AudioObjectType; SPATIAL_BED_CHANNELS.len()] = [
    AudioObjectType_FrontLeft,
    AudioObjectType_FrontRight,
    AudioObjectType_FrontCenter,
    AudioObjectType_LowFrequency,
    AudioObjectType_BackLeft,
    AudioObjectType_BackRight,
    AudioObjectType_SideLeft,
    AudioObjectType_SideRight,
    AudioObjectType_TopFrontLeft,
    AudioObjectType_TopFrontRight,
    AudioObjectType_TopBackLeft,
    AudioObjectType_TopBackRight,
];

pub(super) struct SpatialStream {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SpatialStream {
    pub(super) fn open(rate: u32, queue: Arc<PcmQueue>) -> CoreResult<Self> {
        if rate != SPATIAL_RATE {
            return Err(error("Windows Spatial Sound requires 48 kHz"));
        }
        let (ready, start) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker = thread::Builder::new()
            .name("cortland-windows-spatial".into())
            .spawn(move || {
                let (renderer, apartment) = match initialize() {
                    Ok(initialized) => initialized,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_ok() && renderer.run(&queue, &worker_stop).is_err() {
                    queue.report_failure();
                }
                // Release every COM object and its event before ending this apartment.
                drop(renderer);
                drop(apartment);
            })
            .map_err(|_| error("could not start the render worker"))?;
        let mut output = Self {
            stop,
            thread: Some(worker),
        };
        match start.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result.map(|()| output),
            Err(_) => {
                output.stop.store(true, Ordering::Release);
                output.thread.take();
                Err(error("render worker did not start"))
            }
        }
    }
}

impl Drop for SpatialStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: This object is constructed only after successful initialization
        // and is dropped on the same worker.
        unsafe { CoUninitialize() };
    }
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: This event is owned by this guard and released once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Renderer {
    stream: ISpatialAudioObjectRenderStream,
    event: Event,
    frame_capacity: usize,
}

pub(super) fn spatial_route() -> bool {
    // SAFETY: The audio worker owns this COM initialization and all handles.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return false;
        }
        let _apartment = Apartment;
        spatial_client().is_ok()
    }
}

fn spatial_client() -> CoreResult<(ISpatialAudioClient, i32, WAVEFORMATEX)> {
    // SAFETY: Callers initialize COM and keep the client on this thread.
    unsafe {
        let endpoints: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|_| error("could not enumerate audio devices"))?;
        let endpoint = endpoints
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|_| error("could not open the default playback device"))?;
        let client: ISpatialAudioClient = endpoint
            .Activate(CLSCTX_ALL, None)
            .map_err(|_| unavailable())?;
        let mask = OBJECTS.iter().fold(0, |mask, kind| mask | kind.0);
        let native = client
            .GetNativeStaticObjectTypeMask()
            .map_err(|_| unavailable())?;
        if native.0 & mask != mask {
            return Err(unavailable());
        }
        let format = WAVEFORMATEX {
            wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
            nChannels: 1,  // Each Windows spatial object receives a separate mono buffer.
            nSamplesPerSec: SPATIAL_RATE,
            nAvgBytesPerSec: SPATIAL_RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        client
            .IsAudioObjectFormatSupported(&format)
            .map_err(|_| unavailable())?;
        Ok((client, mask, format))
    }
}

fn initialize() -> CoreResult<(Renderer, Apartment)> {
    // SAFETY: This is a dedicated, previously uninitialized worker. All COM
    // handles are created and used here. Activation copies the borrowed
    // PROPVARIANT payload before returning.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| error("could not initialize the audio COM apartment"))?;
        let apartment = Apartment;
        let (client, mask, format) = spatial_client()?;
        let frame_capacity = client
            .GetMaxFrameCount(&format)
            .map_err(|_| error("could not determine the render period"))?
            as usize;
        if !(1..=48_000).contains(&frame_capacity) {
            return Err(error("invalid render period"));
        }
        let event = Event(
            CreateEventW(None, false, false, PCWSTR::null())
                .map_err(|_| error("could not create the render event"))?,
        );
        let mut params = SpatialAudioObjectRenderStreamActivationParams {
            ObjectFormat: &format,
            StaticObjectTypeMask: AudioObjectType(mask),
            Category: AudioCategory_Media,
            EventHandle: event.0,
            ..Default::default()
        };
        let activation = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB {
                            cbSize: size_of::<SpatialAudioObjectRenderStreamActivationParams>()
                                as u32,
                            pBlobData: ptr::from_mut(&mut params).cast(),
                        },
                    },
                }),
            },
        };
        let stream: ISpatialAudioObjectRenderStream = client
            .ActivateSpatialAudioStream(&activation)
            .map_err(|_| unavailable())?;
        stream.Start().map_err(|_| unavailable())?;
        Ok((
            Renderer {
                stream,
                event,
                frame_capacity,
            },
            apartment,
        ))
    }
}

impl Renderer {
    fn run(&self, queue: &PcmQueue, stop: &AtomicBool) -> CoreResult<()> {
        let channels = OBJECTS.len();
        let mut interleaved = vec![0f32; self.frame_capacity * channels];
        let mut objects = Vec::with_capacity(channels);
        let mut last_update = Instant::now();
        while !stop.load(Ordering::Acquire) {
            // SAFETY: The event remains owned while waiting. COM stays on the
            // initialized worker, including the balanced Begin/End updates.
            match unsafe { WaitForSingleObject(self.event.0, 100) } {
                WAIT_OBJECT_0 => last_update = Instant::now(),
                WAIT_TIMEOUT if last_update.elapsed() < Duration::from_secs(2) => continue,
                _ => return Err(error("render event wait failed")),
            }
            let mut dynamic = 0;
            let mut frames = 0;
            // SAFETY: Both output pointers are writable for the duration of the call.
            unsafe {
                self.stream
                    .BeginUpdatingAudioObjects(&mut dynamic, &mut frames)
            }
            .map_err(|_| error("could not begin an audio update"))?;
            let result = self.render(queue, &mut interleaved, &mut objects, frames as usize);
            // SAFETY: Begin succeeded on this thread and all buffer borrows have ended.
            let committed = unsafe { self.stream.EndUpdatingAudioObjects() };
            result?;
            committed.map_err(|_| error("could not commit an audio update"))?;
        }
        Ok(())
    }

    fn render(
        &self,
        queue: &PcmQueue,
        scratch: &mut [f32],
        objects: &mut Vec<ISpatialAudioObject>,
        frames: usize,
    ) -> CoreResult<()> {
        if frames > self.frame_capacity {
            return Err(error("render period exceeded the endpoint limit"));
        }
        if objects.is_empty() {
            for object in OBJECTS {
                // SAFETY: The static type is in the enabled mask and this is an active update.
                objects.push(
                    unsafe { self.stream.ActivateSpatialAudioObject(object) }
                        .map_err(|_| error("could not activate a speaker channel"))?,
                );
            }
        }
        if frames == 0 {
            return Ok(());
        }
        let channels = OBJECTS.len();
        let scratch = &mut scratch[..frames * channels];
        queue.render(scratch, channels);
        for (channel, object) in objects.iter().enumerate() {
            let mut buffer = ptr::null_mut();
            let mut length = 0;
            // SAFETY: The pointers are valid out parameters; the returned buffer is
            // local to this object and stays valid until EndUpdatingAudioObjects.
            unsafe { object.GetBuffer(&mut buffer, &mut length) }
                .map_err(|_| error("could not acquire an audio buffer"))?;
            let bytes = frames * size_of::<f32>();
            if buffer.is_null() || (length as usize) < bytes {
                return Err(error("incomplete audio buffer"));
            }
            // SAFETY: The endpoint supplied a writable buffer of at least this
            // length. No other reference to it is retained across updates.
            let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, bytes) };
            for (to, from) in buffer
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(scratch[channel..].iter().step_by(channels))
            {
                to.copy_from_slice(&from.to_le_bytes());
            }
        }
        Ok(())
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: This is the apartment that started the stream.
        let _ = unsafe { self.stream.Stop() };
    }
}

fn unavailable() -> CoreError {
    CoreError::Unavailable("A Windows Spatial Sound device with a 7.1.4 layout")
}

fn error(message: &str) -> CoreError {
    CoreError::Playback(format!("Windows Spatial Sound: {message}"))
}
