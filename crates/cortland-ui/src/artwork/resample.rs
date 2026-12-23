//! Resizing for 8-bit artwork. Weights, summation order and rounding follow
//! `image::imageops::resize`, so the pixels match it exactly.

use super::FilterType;
use image::{DynamicImage, ImageBuffer, Pixel};
use std::ops::Range;

/// A rectangle inside the source as `(x, y, width, height)`.
pub(super) type Crop = (u32, u32, u32, u32);

pub(super) fn resize_exact(
    source: &DynamicImage,
    size: (u32, u32),
    filter: FilterType,
) -> DynamicImage {
    match source {
        DynamicImage::ImageRgb8(rgb) => resize(rgb, size, filter).into(),
        DynamicImage::ImageRgba8(rgba) => resize(rgba, size, filter).into(),
        _ => source.resize_exact(size.0, size.1, filter),
    }
}

pub(super) fn resize<P: Pixel<Subpixel = u8> + 'static>(
    source: &ImageBuffer<P, Vec<u8>>,
    size: (u32, u32),
    filter: FilterType,
) -> ImageBuffer<P, Vec<u8>> {
    let (width, height) = source.dimensions();
    resize_crop(source, (0, 0, width, height), size, filter)
}

pub(super) fn resize_crop<P: Pixel<Subpixel = u8> + 'static>(
    source: &ImageBuffer<P, Vec<u8>>,
    crop: Crop,
    (width, height): (u32, u32),
    filter: FilterType,
) -> ImageBuffer<P, Vec<u8>> {
    if crop == (0, 0, width, height) && source.dimensions() == (width, height) {
        return source.clone();
    }
    let stride = source.width() as usize;
    let kernel = match filter {
        FilterType::Triangle => Some((triangle as fn(f32) -> f32, 1.)),
        FilterType::CatmullRom => Some((catmull_rom as fn(f32) -> f32, 2.)),
        _ => None,
    };
    let empty = [crop.2, crop.3, width, height].contains(&0);
    let pixels = match (kernel, P::CHANNEL_COUNT) {
        (Some(kernel), 3) if !empty => {
            resample::<3>(source.as_raw(), stride, crop, (width, height), kernel)
        }
        (Some(kernel), 4) if !empty => {
            resample::<4>(source.as_raw(), stride, crop, (width, height), kernel)
        }
        _ => {
            let (x, y, w, h) = crop;
            let view = image::imageops::crop_imm(source, x, y, w, h);
            return image::imageops::resize(&*view, width, height, filter);
        }
    };
    ImageBuffer::from_raw(width, height, pixels).expect("resized buffer matches dimensions")
}

/// Picks the source pixel under each output center without blending.
pub(super) fn nearest(source: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    let index = |output: u32, from: u32, to: u32| {
        let center = (output as f32 + 0.5) * (from as f32 / to as f32);
        (center.floor() as u32).min(from - 1)
    };
    let columns: Vec<_> = (0..width)
        .map(|x| index(x, source.width(), width) as usize)
        .collect();
    let stride = source.width() as usize;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let start = index(y, source.height(), height) as usize * stride;
        let row = &source.as_raw().as_chunks::<4>().0[start..start + stride];
        pixels.extend(columns.iter().flat_map(|&x| row[x]));
    }
    image::RgbaImage::from_raw(width, height, pixels).expect("sampled buffer matches dimensions")
}

fn triangle(x: f32) -> f32 {
    if x.abs() < 1. { 1. - x.abs() } else { 0. }
}

fn catmull_rom(x: f32) -> f32 {
    let (b, c) = (0_f32, 0.5_f32);
    let a = x.abs();
    let k = if a < 1. {
        (12. - 9. * b - 6. * c) * a.powi(3) + (-18. + 12. * b + 6. * c) * a.powi(2) + (6. - 2. * b)
    } else if a < 2. {
        (-b - 6. * c) * a.powi(3)
            + (6. * b + 30. * c) * a.powi(2)
            + (-12. * b - 48. * c) * a
            + (8. * b + 24. * c)
    } else {
        0.
    };
    k / 6.
}

/// The source samples and normalized weights behind each output along one axis.
struct Axis {
    spans: Vec<(usize, Range<usize>)>,
    weights: Vec<f32>,
}

impl Axis {
    fn new(from: u32, to: u32, (kernel, support): (fn(f32) -> f32, f32)) -> Self {
        let ratio = from as f32 / to as f32;
        let scale = if ratio < 1. { 1. } else { ratio };
        let support = support * scale;
        let mut weights = Vec::new();
        let spans = (0..to)
            .map(|output| {
                let center = (output as f32 + 0.5) * ratio;
                let first = ((center - support).floor() as i64).clamp(0, i64::from(from) - 1);
                let last = ((center + support).ceil() as i64).clamp(first + 1, i64::from(from));
                let center = center - 0.5;
                let start = weights.len();
                let mut sum = 0.;
                for index in first..last {
                    let weight = kernel((index as f32 - center) / scale);
                    weights.push(weight);
                    sum += weight;
                }
                for weight in &mut weights[start..] {
                    *weight /= sum;
                }
                (first as usize, start..weights.len())
            })
            .collect();
        Self { spans, weights }
    }

    fn iter(&self) -> impl Iterator<Item = (usize, &[f32])> {
        self.spans
            .iter()
            .map(|(first, range)| (*first, &self.weights[range.clone()]))
    }
}

fn resample<const C: usize>(
    source: &[u8],
    stride: usize,
    (x, y, width, height): Crop,
    (out_width, out_height): (u32, u32),
    kernel: (fn(f32) -> f32, f32),
) -> Vec<u8> {
    let columns = Axis::new(width, out_width, kernel);
    let rows = Axis::new(height, out_height, kernel);
    let samples = width as usize * C;
    let row = |index: usize| {
        let start = ((y as usize + index) * stride + x as usize) * C;
        &source[start..start + samples]
    };
    let out_stride = out_width as usize * C;
    let mut output = vec![0_u8; out_stride * out_height as usize];
    // Blend whole rows so the compiler can use vector lanes across columns.
    let mut blended = vec![0_f32; samples];
    for ((first, weights), out_row) in rows.iter().zip(output.chunks_exact_mut(out_stride)) {
        blended.fill(0.);
        let (groups, rest) = weights.as_chunks::<4>();
        for (group, &[w0, w1, w2, w3]) in groups.iter().enumerate() {
            let index = first + group * 4;
            let [a, b, c, d] = [0, 1, 2, 3].map(|offset| row(index + offset));
            for ((((sum, &a), &b), &c), &d) in blended.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                *sum = *sum
                    + f32::from(a) * w0
                    + f32::from(b) * w1
                    + f32::from(c) * w2
                    + f32::from(d) * w3;
            }
        }
        for (offset, &weight) in rest.iter().enumerate() {
            let source = row(first + groups.len() * 4 + offset);
            for (sum, &sample) in blended.iter_mut().zip(source) {
                *sum += f32::from(sample) * weight;
            }
        }
        let blended = blended.as_chunks::<C>().0;
        for ((first, weights), pixel) in columns.iter().zip(out_row.as_chunks_mut::<C>().0) {
            let mut sum = [0_f32; C];
            for (sample, &weight) in blended[first..].iter().zip(weights) {
                for channel in 0..C {
                    sum[channel] += sample[channel] * weight;
                }
            }
            *pixel = sum.map(|channel| channel.clamp(0., 255.).round() as u8);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops;

    fn noise(width: u32, height: u32) -> image::RgbaImage {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        image::RgbaImage::from_fn(width, height, |_, _| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            image::Rgba((state as u32).to_le_bytes())
        })
    }

    #[test]
    fn matches_the_image_crate_across_scales_and_filters() {
        for (from, to) in [
            ((97, 61), (24, 15)),
            ((40, 40), (40, 13)),
            ((31, 57), (64, 90)),
            ((1, 5), (7, 1)),
            ((200, 3), (3, 200)),
            ((33, 33), (33, 33)),
        ] {
            let rgba = noise(from.0, from.1);
            let rgb = DynamicImage::from(rgba.clone()).into_rgb8();
            for filter in [FilterType::Triangle, FilterType::CatmullRom] {
                assert_eq!(
                    resize(&rgba, to, filter),
                    imageops::resize(&rgba, to.0, to.1, filter)
                );
                assert_eq!(
                    resize(&rgb, to, filter),
                    imageops::resize(&rgb, to.0, to.1, filter)
                );
            }
            assert_eq!(
                nearest(&rgba, to.0, to.1),
                imageops::resize(&rgba, to.0, to.1, FilterType::Nearest)
            );
        }
    }

    #[test]
    fn crops_match_a_resized_copy_of_the_region() {
        let rgba = noise(90, 70);
        let region = imageops::crop_imm(&rgba, 11, 7, 60, 41).to_image();
        assert_eq!(
            resize_crop(&rgba, (11, 7, 60, 41), (24, 15), FilterType::Triangle),
            imageops::resize(&region, 24, 15, FilterType::Triangle)
        );
    }
}
