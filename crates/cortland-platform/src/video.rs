#[cfg(target_os = "macos")]
#[path = "video/macos.rs"]
mod macos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// Presented with the BT.601 limited-range matrix that OpenH264 applies.
    Avc,
    Hevc,
}

pub struct StreamConfig<'a> {
    pub codec: Codec,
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
    /// Scale to `size` and write tightly packed rows.
    fn write_bgra(&self, size: (u32, u32), pixels: &mut [u8]) -> Result<(), DecodeFailed>;
}

pub trait Decoder: Send {
    fn submit(&mut self, sample: &[u8], time: SampleTime) -> Result<(), DecodeFailed>;
    fn next_frame(&mut self) -> Result<Option<Box<dyn Frame>>, DecodeFailed>;
    fn finish(&mut self) -> Result<(), DecodeFailed>;
}

/// Start the system decoder service, which takes about 100 ms the first time in a process.
/// Call it off the main thread while the first stream downloads.
pub fn prepare() {
    #[cfg(target_os = "macos")]
    {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(macos::prepare);
    }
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
