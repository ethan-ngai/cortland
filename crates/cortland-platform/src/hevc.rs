#[cfg(target_os = "macos")]
#[path = "hevc/macos.rs"]
mod macos;

pub struct StreamConfig<'a> {
    pub parameter_sets: &'a [&'a [u8]],
    pub nal_length: u8,
    pub max_dimensions: (u32, u32),
    pub timescale: i32,
}

#[derive(Clone, Copy)]
pub struct SampleTime {
    pub decode: i64,
    pub presentation: i64,
    pub duration: u32,
}

#[derive(Debug)]
pub struct DecodeFailed;

pub trait Frame: Send {
    fn dimensions(&self) -> (u32, u32);
    fn duration(&self) -> std::time::Duration;
    fn write_bgra(&self, pixels: &mut [u8]) -> Result<(), DecodeFailed>;
}

pub trait Decoder: Send {
    fn submit(&mut self, sample: &[u8], time: SampleTime) -> Result<(), DecodeFailed>;
    fn next_frame(&mut self) -> Result<Option<Box<dyn Frame>>, DecodeFailed>;
    fn finish(&mut self) -> Result<(), DecodeFailed>;
}

/// Open the actual stream. An advertised codec alone cannot establish that a session is usable.
pub fn system_decoder(config: StreamConfig<'_>) -> Option<Box<dyn Decoder>> {
    #[cfg(target_os = "macos")]
    {
        macos::Decoder::new(config).map(|decoder| Box::new(decoder) as Box<dyn Decoder>)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = config;
        None
    }
}
