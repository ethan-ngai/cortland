use cortland_core::traits::UHD_ARTWORK_VIDEO_SIZE;
use mp4_demux::{
    BoxType,
    boxes::{HvccBox, UnknownBox},
};
use rust_h265::{DecodeLimits, Decoder, Frame, parse_nal};
use yuv::{YuvError, YuvPlanarImage, YuvRange, YuvStandardMatrix, i010_to_bgra, yuv420_to_bgra};

use super::take_nal;

pub(super) struct Hevc {
    pub(super) decoder: Decoder,
    length_size: usize,
    pub(super) color: HevcColor,
}

impl Hevc {
    pub(super) fn new(config: &HvccBox, boxes: &[UnknownBox], fullscreen: bool) -> Option<Self> {
        if config.chroma_format_idc.get() != 1
            || !matches!(config.bit_depth_luma_minus8.get(), 0 | 2)
            || config.bit_depth_luma_minus8 != config.bit_depth_chroma_minus8
        {
            return None;
        }

        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let limits = DecodeLimits {
            // Allow coded rows above the 2160-line conformance window.
            max_picture_pixels: u64::from(UHD_ARTWORK_VIDEO_SIZE.0) * 2176,
            ..DecodeLimits::default()
        };
        let mut decoder = Decoder::with_limits(limits)
            .with_display_order()
            .with_threads(threads.min(if fullscreen { 4 } else { 2 }));
        for nal in config.nalu_arrays.iter().flat_map(|array| &array.nalus) {
            decoder.decode_nal(&parse_nal(nal)?).ok()?;
        }

        // Apple's SDR renditions use limited-range BT.709 unless tagged otherwise.
        let color = boxes
            .iter()
            .find(|entry| entry.box_type == BoxType::Normal(*b"colr"))
            .map(|entry| entry.payload.as_slice());
        let (color_range, color_matrix) = match color {
            Some(
                [
                    b'n',
                    b'c',
                    b'l',
                    b'x',
                    _,
                    _,
                    _,
                    _,
                    matrix_hi,
                    matrix_lo,
                    flags,
                    ..,
                ],
            ) => {
                let range = if flags & 0x80 != 0 {
                    YuvRange::Full
                } else {
                    YuvRange::Limited
                };
                let matrix = match u16::from_be_bytes([*matrix_hi, *matrix_lo]) {
                    5 | 6 => YuvStandardMatrix::Bt601,
                    9 => YuvStandardMatrix::Bt2020,
                    _ => YuvStandardMatrix::Bt709,
                };
                (range, matrix)
            }
            _ => (YuvRange::Limited, YuvStandardMatrix::Bt709),
        };
        Some(Self {
            decoder,
            length_size: usize::from(config.length_size_minus_one.get()) + 1,
            color: HevcColor {
                range: color_range,
                matrix: color_matrix,
            },
        })
    }

    pub(super) fn decode(&mut self, mut sample: &[u8]) -> Option<()> {
        while !sample.is_empty() {
            let (nal, next) = take_nal(sample, self.length_size)?;
            self.decoder.decode_nal(&parse_nal(nal)?).ok()?;
            sample = next;
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct HevcColor {
    range: YuvRange,
    matrix: YuvStandardMatrix,
}

impl HevcColor {
    pub(super) fn write_bgra(self, frame: &Frame, target: &mut [u8]) -> Result<(), YuvError> {
        let (width, height) = (frame.width, frame.height);
        let stride = width.div_ceil(2);
        match (&frame.y, &frame.u, &frame.v) {
            (
                rust_h265::PixelData::U8(y),
                rust_h265::PixelData::U8(u),
                rust_h265::PixelData::U8(v),
            ) => yuv420_to_bgra(
                &YuvPlanarImage {
                    y_plane: y,
                    y_stride: width,
                    u_plane: u,
                    u_stride: stride,
                    v_plane: v,
                    v_stride: stride,
                    width,
                    height,
                },
                target,
                width * 4,
                self.range,
                self.matrix,
            ),
            (
                rust_h265::PixelData::U16(y),
                rust_h265::PixelData::U16(u),
                rust_h265::PixelData::U16(v),
            ) if frame.bit_depth == 10 => i010_to_bgra(
                &YuvPlanarImage {
                    y_plane: y,
                    y_stride: width,
                    u_plane: u,
                    u_stride: stride,
                    v_plane: v,
                    v_stride: stride,
                    width,
                    height,
                },
                target,
                width * 4,
                self.range,
                self.matrix,
            ),
            _ => Err(YuvError::ImageDimensionsNotMatch),
        }
    }
}
