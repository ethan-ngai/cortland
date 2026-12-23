//! Real-time GPU Liquid Glass backdrop blur & Snell refraction pass for Metal.
//!
//! Any `Quad` tagged with `BackgroundTag::LinearGradient` and sentinel angle
//! `-7340..=-7331` triggers a lightweight GPU framebuffer blit + half-res separable
//! 13-tap Gaussian blur, then draws the glass surface with exact rounded-rect
//! SDF Snell refraction, chromatic dispersion, and two-sided specular rim over
//! the live blurred + sharp scene behind it.

use crate::damage::{Glass, History, Rect};
use crate::metal_renderer::{
    GlobalInputIndex, InstanceBindings, MetalRenderer, QuadInputIndex, build_pipeline_state,
};
use anyhow::{Context as _, Result};
use gpui::{Bounds, DevicePixels, Quad, ScaledPixels, Scene, Size};
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandEncoder, MTLDevice, MTLLibrary,
    MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRenderCommandEncoder,
    MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState, MTLScissorRect,
    MTLSize, MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage, MTLViewport,
};
use std::{mem, ops::Range, ptr};

#[path = "../../../glass_angle.rs"]
mod glass_angle;
use glass_angle::angle as glass_angle;

pub(crate) fn is_liquid_glass_quad(quad: &Quad) -> bool {
    glass_angle(quad).is_some()
}

fn is_tinted_glass_quad(quad: &Quad) -> bool {
    glass_angle(quad).is_some_and(|angle| angle < -7338.5)
}

fn is_scroll_glass(angle: f32) -> bool {
    -7338.5 < angle && angle < -7334.5
}

fn second_stop_position(quad: &Quad) -> f32 {
    // SAFETY: Background is repr(C). Its two repr(C) LinearColorStops start at
    // byte 28, with a percentage after each stop's Hsla color.
    unsafe {
        let base = (&raw const quad.background).cast::<u8>();
        base.add(28 + mem::size_of::<gpui::LinearColorStop>() + mem::size_of::<gpui::Hsla>())
            .cast::<f32>()
            .read()
    }
}

fn samples_sharp_backdrop(quad: &Quad, angle: f32) -> bool {
    if !is_scroll_glass(angle) {
        return angle >= -7338.5;
    }

    // In lg_glass_fragment, the second stop selects a synthesized clean edge.
    second_stop_position(quad) < 0.25
}

fn glass_sample_bounds(
    quads: &[Quad],
    viewport: Size<DevicePixels>,
    sharp: bool,
) -> Option<Bounds<ScaledPixels>> {
    let uv_inset = viewport.width.0.max(viewport.height.0) as f32 * 0.001;
    quads
        .iter()
        .filter_map(|quad| {
            let angle = glass_angle(quad)?;
            if angle < -7338.5 || (sharp && !samples_sharp_backdrop(quad, angle)) {
                return None;
            }
            let clipped = quad.bounds.intersect(&quad.content_mask.bounds);
            if clipped.is_empty() {
                return None;
            }
            if !is_scroll_glass(angle) {
                // Match lg_glass_fragment. The slab is at most 1.64 bezels
                // deep and the largest Snell slope is sqrt(1.59² - 1).
                // This also covers the 0.65-bezel reflection tap.
                let short = quad.bounds.size.width.0.min(quad.bounds.size.height.0);
                let bezel = (short * 0.38).clamp(18.0, 50.0);
                let reach = (bezel * 2.04).ceil();
                Some(clipped.dilate(ScaledPixels(reach + uv_inset)))
            } else if sharp {
                // Scroll glass can sample a point two pixels beyond its original edge.
                Some(quad.bounds.dilate(ScaledPixels(2.0)))
            } else {
                // Match the widening taps in lg_glass_fragment.
                Some(clipped.dilate(ScaledPixels(8.0)))
            }
        })
        .reduce(|left, right| left.union(&right))
}

fn texture_scissor(
    bounds: Bounds<ScaledPixels>,
    viewport: Size<DevicePixels>,
    width: usize,
    height: usize,
) -> Option<MTLScissorRect> {
    let scale_x = width as f32 / viewport.width.0.max(1) as f32;
    let scale_y = height as f32 / viewport.height.0.max(1) as f32;
    let x = ((bounds.origin.x.0 * scale_x).floor() as usize)
        .saturating_sub(1)
        .min(width);
    let y = ((bounds.origin.y.0 * scale_y).floor() as usize)
        .saturating_sub(1)
        .min(height);
    let right = ((bounds.right().0 * scale_x).ceil() as usize)
        .saturating_add(1)
        .min(width);
    let bottom = ((bounds.bottom().0 * scale_y).ceil() as usize)
        .saturating_add(1)
        .min(height);
    if x >= right || y >= bottom {
        return None;
    }

    Some(MTLScissorRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

// For widely separated lenses, avoid copying the framebuffer between them.
// Render-only targets also need the blur kernel's source, so retain the union there.
fn sharp_snapshot_regions(
    quads: &[Quad],
    viewport: Size<DevicePixels>,
    width: usize,
    height: usize,
    union: MTLScissorRect,
) -> Option<([MTLScissorRect; 8], usize)> {
    if !(2..=8).contains(&quads.len()) {
        return None;
    }
    let mut tiles = [union; 8];
    let mut count = 0;
    let mut area = 0;
    for quad in quads {
        if let Some(tile) = glass_sample_bounds(std::slice::from_ref(quad), viewport, true)
            .and_then(|bounds| texture_scissor(bounds, viewport, width, height))
        {
            tiles[count] = tile;
            count += 1;
            area += tile.width * tile.height;
        }
    }
    (count > 1 && area * 2 <= union.width * union.height).then_some((tiles, count))
}

fn glass_blur_scissors(
    quads: &[Quad],
    viewport: Size<DevicePixels>,
    width: usize,
    height: usize,
) -> Option<(MTLScissorRect, MTLScissorRect)> {
    let bounds = glass_sample_bounds(quads, viewport, false)?;
    let vertical = texture_scissor(bounds, viewport, width, height)?;
    // The viewport and texture UVs stay unchanged. Allow bilinear taps and
    // the vertical pass's 5.54-texel kernel beyond the final scissor.
    let x = vertical.x.saturating_sub(1);
    let y = vertical.y.saturating_sub(7);
    let horizontal = MTLScissorRect {
        x,
        y,
        width: (vertical.x + vertical.width + 1).min(width) - x,
        height: (vertical.y + vertical.height + 7).min(height) - y,
    };
    Some((horizontal, vertical))
}

type BlurScissors = (MTLScissorRect, MTLScissorRect);

fn glass_blur_regions(
    quads: &[Quad],
    viewport: Size<DevicePixels>,
    width: usize,
    height: usize,
    union: BlurScissors,
) -> Option<([BlurScissors; 16], usize)> {
    if !(2..=16).contains(&quads.len()) {
        return None;
    }
    // Each pane keeps its original kernel padding and viewport UVs. Overlap writes identical texels.
    let area = |rect: MTLScissorRect| rect.width * rect.height;
    let mut regions = [union; 16];
    let mut count = 0;
    let mut covered = 0;
    for quad in quads {
        if let Some((horizontal, vertical)) =
            glass_blur_scissors(std::slice::from_ref(quad), viewport, width, height)
        {
            regions[count] = (horizontal, vertical);
            count += 1;
            covered += area(horizontal) + area(vertical);
        }
    }
    let total = area(union.0) + area(union.1);
    let saved = total.saturating_sub(covered);
    // Each extra draw should skip enough blur texels to pay for its setup.
    (count > 1 && saved >= total.div_ceil(4) && saved >= (count - 1) * 4_096)
        .then_some((regions, count))
}

type Extent = (usize, usize);

fn half(extent: Extent) -> Extent {
    ((extent.0 / 2).max(1), (extent.1 / 2).max(1))
}

/// The sizes the wide blur passes through, from the half-size blur down.
/// Each pass reduces one axis, and the last pair blurs at 1/8 size.
fn diffuse_extents((w, h): Extent) -> [Extent; 7] {
    let [half, quarter, eighth] = [2, 4, 8].map(|n| ((w / n).max(1), (h / n).max(1)));
    [
        half,
        (quarter.0, half.1),
        quarter,
        (eighth.0, quarter.1),
        eighth,
        eighth,
        eighth,
    ]
}

/// The pixels of the frame that painting a glass quad may sample.
fn sampled_region(quad: &Quad, viewport: Size<DevicePixels>, scale: f32) -> Option<Rect> {
    let angle = glass_angle(quad)?;
    let full = (
        viewport.width.0.max(1) as usize,
        viewport.height.0.max(1) as usize,
    );
    let quads = std::slice::from_ref(quad);
    let vertical = if angle < -7338.5 {
        diffuse_blur_scissors(quads, viewport, &diffuse_extents(full), scale)?.0
    } else {
        glass_blur_scissors(quads, viewport, half(full).0, half(full).1)?.1
    };
    let horizontal = blur_source_scissor(vertical, half(full), half(full), false, 1.0);
    let blurred = blur_source_scissor(horizontal, half(full), full, true, 1.0);
    let rect =
        |r: MTLScissorRect| [r.x, r.y, r.x + r.width, r.y + r.height].map(|edge| edge as i32);
    let sharp = glass_sample_bounds(quads, viewport, true)
        .and_then(|bounds| texture_scissor(bounds, viewport, full.0, full.1));
    Some(sharp.map_or(rect(blurred), |sharp| {
        crate::damage::union(rect(blurred), rect(sharp))
    }))
}

/// Lists the glass quads that paint anything, for damage tracking.
pub(crate) fn find_glass(scene: &gpui::Scene, viewport: Size<DevicePixels>) -> Vec<Glass> {
    let mut found = Vec::new();
    if !scene.quads.iter().any(is_liquid_glass_quad) {
        return found;
    }
    for batch in scene.batches() {
        let gpui::PrimitiveBatch::Quads(range) = batch else {
            continue;
        };
        let mut start = range.start;
        for run in
            scene.quads[range].chunk_by(|a, b| is_liquid_glass_quad(a) == is_liquid_glass_quad(b))
        {
            let scale = diffuse_scale(run).unwrap_or(0.0);
            for (offset, quad) in run.iter().enumerate() {
                let Some(reads) = sampled_region(quad, viewport, scale) else {
                    continue;
                };
                let unseen = run[..offset]
                    .iter()
                    .map(|other| other.bounds.intersect(&other.content_mask.bounds))
                    .filter(|painted| {
                        crate::damage::intersects(reads, crate::damage::outer(painted))
                    })
                    .fold(0, |key, painted| crate::damage::hash(key, &painted, 0));
                found.push(Glass {
                    index: start + offset,
                    reads,
                    // Only tinted glass shows the wide blur.
                    scale: if is_tinted_glass_quad(quad) {
                        scale
                    } else {
                        0.0
                    },
                    unseen,
                });
            }
            start += run.len();
        }
    }
    found
}

/// The scale of a run's wide blur, if any of it needs one.
fn diffuse_scale(quads: &[Quad]) -> Option<f32> {
    quads
        .iter()
        .find(|quad| is_tinted_glass_quad(quad))
        .map(second_stop_position)
}

/// Include bilinear support and retain the original UV mapping through downsampling.
fn blur_source_scissor(
    output: MTLScissorRect,
    (dst_w, dst_h): Extent,
    (w, h): Extent,
    horizontal: bool,
    sample_step: f32,
) -> MTLScissorRect {
    let kernel_pad = (5.54 * sample_step).ceil() as usize + 1;
    let (pad_x, pad_y) = if horizontal {
        (kernel_pad, 1)
    } else {
        (1, kernel_pad)
    };
    let x = (output.x * w / dst_w).saturating_sub(pad_x);
    let y = (output.y * h / dst_h).saturating_sub(pad_y);
    let right = (((output.x + output.width) * w).div_ceil(dst_w) + pad_x).min(w);
    let bottom = (((output.y + output.height) * h).div_ceil(dst_h) + pad_y).min(h);
    MTLScissorRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    }
}

// Widen the final pair at 1/8 resolution while keeping the half-res glass sharp.
fn diffuse_sample_step(pass: usize, display_scale: f32) -> f32 {
    let scale = display_scale / 3.0;
    if pass >= 4 { 1.18 * scale } else { scale }
}

fn diffuse_blur_scissors(
    quads: &[Quad],
    viewport: Size<DevicePixels>,
    chain: &[Extent; 7],
    display_scale: f32,
) -> Option<(MTLScissorRect, [MTLScissorRect; 6])> {
    // Tinted glass samples from within 0.35 times the ordinary
    // refraction reach of 102 px, with the same viewport UV clamp.
    let reach = ScaledPixels(36. + viewport.width.0.max(viewport.height.0) as f32 * 0.001);
    let bounds = quads
        .iter()
        .filter(|quad| is_tinted_glass_quad(quad))
        .map(|quad| quad.bounds.intersect(&quad.content_mask.bounds))
        .filter(|bounds| !bounds.is_empty())
        .reduce(|left, right| left.union(&right))?
        .dilate(reach);
    let mut sampled = texture_scissor(bounds, viewport, chain[6].0, chain[6].1)?;
    let mut scissors = [sampled; 6];
    for (index, textures) in chain.windows(2).enumerate().rev() {
        scissors[index] = sampled;
        sampled = blur_source_scissor(
            sampled,
            textures[1],
            textures[0],
            index % 2 == 0,
            diffuse_sample_step(index, display_scale),
        );
    }
    if let Some(ordinary) = glass_sample_bounds(quads, viewport, false)
        .and_then(|bounds| texture_scissor(bounds, viewport, chain[0].0, chain[0].1))
    {
        let x = sampled.x.min(ordinary.x);
        let y = sampled.y.min(ordinary.y);
        let right = (sampled.x + sampled.width).max(ordinary.x + ordinary.width);
        let bottom = (sampled.y + sampled.height).max(ordinary.y + ordinary.height);
        sampled = MTLScissorRect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        };
    }
    Some((sampled, scissors))
}

pub(crate) struct LiquidGlassState {
    blur_h_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    blur_v_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    glass_pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    snapshot_tex: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    blur_a_tex: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    blur_b_tex: Option<Retained<ProtocolObject<dyn MTLTexture>>>,
    diffuse_tex: Option<[Retained<ProtocolObject<dyn MTLTexture>>; 5]>,
}

impl LiquidGlassState {
    pub(crate) fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
    ) -> Result<Self> {
        let blur_h_pipeline = build_post_pipeline(
            device,
            library,
            "lg_blur_h",
            "lg_fullscreen_vertex",
            "lg_blur_h_fragment",
            MTLPixelFormat::BGRA8Unorm,
            false,
        )?;
        let blur_v_pipeline = build_post_pipeline(
            device,
            library,
            "lg_blur_v",
            "lg_fullscreen_vertex",
            "lg_blur_v_fragment",
            MTLPixelFormat::BGRA8Unorm,
            false,
        )?;
        let glass_pipeline = build_pipeline_state(
            device,
            library,
            "liquid_glass",
            "quad_vertex",
            "lg_glass_fragment",
            MTLPixelFormat::BGRA8Unorm,
            true,
        )?;

        Ok(Self {
            blur_h_pipeline,
            blur_v_pipeline,
            glass_pipeline,
            snapshot_tex: None,
            blur_a_tex: None,
            blur_b_tex: None,
            diffuse_tex: None,
        })
    }

    pub(crate) fn release_targets(&mut self) {
        self.snapshot_tex = None;
        self.blur_a_tex = None;
        self.blur_b_tex = None;
        self.diffuse_tex = None;
    }

    fn ensure_textures(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        target: &ProtocolObject<dyn MTLTexture>,
        needs_snapshot: bool,
        needs_diffuse_blur: bool,
    ) -> Result<()> {
        let (w, h, format) = (target.width(), target.height(), target.pixelFormat());
        let (half_w, half_h) = half((w, h));

        if needs_snapshot
            && self
                .snapshot_tex
                .as_ref()
                .is_none_or(|t| t.width() != w || t.height() != h || t.pixelFormat() != format)
        {
            self.snapshot_tex = Some(create_private_texture(device, w, h, format)?);
        }
        if self.blur_a_tex.as_ref().is_none_or(|t| {
            t.width() != half_w || t.height() != half_h || t.pixelFormat() != format
        }) {
            let horizontal = create_private_texture(device, half_w, half_h, format)?;
            let vertical = create_private_texture(device, half_w, half_h, format)?;
            self.blur_a_tex = Some(horizontal);
            self.blur_b_tex = Some(vertical);
            self.diffuse_tex = None;
        }
        if needs_diffuse_blur && self.diffuse_tex.is_none() {
            let [_, a, b, c, d, e, _] = diffuse_extents((w, h));
            let create = |(w, h)| create_private_texture(device, w, h, format);
            self.diffuse_tex = Some([create(a)?, create(b)?, create(c)?, create(d)?, create(e)?]);
        }
        Ok(())
    }
}

pub(crate) fn create_private_texture(
    device: &ProtocolObject<dyn MTLDevice>,
    w: usize,
    h: usize,
    format: MTLPixelFormat,
) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
    let desc = MTLTextureDescriptor::new();
    // SAFETY: width/height are >= 1 and BGRA8Unorm supports ShaderRead | RenderTarget.
    unsafe {
        desc.setWidth(w);
        desc.setHeight(h);
    }
    desc.setPixelFormat(format);
    desc.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
    device
        .newTextureWithDescriptor(&desc)
        .context("allocating Liquid Glass backdrop texture")
}

pub(crate) fn build_post_pipeline(
    device: &ProtocolObject<dyn MTLDevice>,
    library: &ProtocolObject<dyn MTLLibrary>,
    label: &str,
    vertex_fn_name: &str,
    fragment_fn_name: &str,
    pixel_format: MTLPixelFormat,
    beside_depth: bool,
) -> Result<Retained<ProtocolObject<dyn MTLRenderPipelineState>>> {
    let vertex_fn = library
        .newFunctionWithName(&NSString::from_str(vertex_fn_name))
        .with_context(|| format!("locating vertex function {vertex_fn_name}"))?;
    let fragment_fn = library
        .newFunctionWithName(&NSString::from_str(fragment_fn_name))
        .with_context(|| format!("locating fragment function {fragment_fn_name}"))?;

    let descriptor = MTLRenderPipelineDescriptor::new();
    descriptor.setLabel(Some(&NSString::from_str(label)));
    descriptor.setVertexFunction(Some(vertex_fn.as_ref()));
    descriptor.setFragmentFunction(Some(fragment_fn.as_ref()));
    // SAFETY: Index zero is within the pipeline's color attachment array.
    let color_attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) };
    color_attachment.setPixelFormat(pixel_format);
    color_attachment.setBlendingEnabled(false);
    if beside_depth {
        descriptor.setDepthAttachmentPixelFormat(MTLPixelFormat::Depth32Float);
    }

    device
        .newRenderPipelineStateWithDescriptor_error(&descriptor)
        .with_context(|| format!("creating {label} render pipeline"))
}

fn encode_blur_pass(
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    pipeline: &ProtocolObject<dyn MTLRenderPipelineState>,
    src: &ProtocolObject<dyn MTLTexture>,
    dst: &ProtocolObject<dyn MTLTexture>,
    sample_step: f32,
    mut scissors: impl Iterator<Item = MTLScissorRect>,
) -> Result<()> {
    let desc = MTLRenderPassDescriptor::new();
    // SAFETY: Index zero is within the render pass color attachment array.
    let color = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    color.setTexture(Some(dst));
    color.setLoadAction(MTLLoadAction::DontCare);
    color.setStoreAction(MTLStoreAction::Store);

    let enc = command_buffer
        .renderCommandEncoderWithDescriptor(&desc)
        .context("creating Liquid Glass blur encoder")?;
    enc.setViewport(MTLViewport {
        originX: 0.0,
        originY: 0.0,
        width: dst.width() as f64,
        height: dst.height() as f64,
        znear: 0.0,
        zfar: 1.0,
    });
    enc.setRenderPipelineState(pipeline);
    // SAFETY: Texture and float bindings match the two blur shaders.
    unsafe {
        enc.setFragmentTexture_atIndex(Some(src), 0);
        enc.setFragmentBytes_length_atIndex(
            ptr::NonNull::from(&sample_step).cast(),
            mem::size_of_val(&sample_step),
            0,
        );
    }
    for scissor in std::iter::once(scissors.next()).chain(scissors.map(Some)) {
        if let Some(scissor) = scissor {
            enc.setScissorRect(scissor);
        }
        // SAFETY: The vertex shader creates the triangle from its vertex index.
        unsafe { enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
    }
    enc.endEncoding();
    Ok(())
}

fn reopen_main_encoder(
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    texture: &ProtocolObject<dyn MTLTexture>,
    depth_texture: &ProtocolObject<dyn MTLTexture>,
    viewport_size: Size<DevicePixels>,
    depth_scale: f32,
    depth_test_state: &ProtocolObject<dyn objc2_metal::MTLDepthStencilState>,
) -> Result<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> {
    let desc = MTLRenderPassDescriptor::new();
    // SAFETY: Index zero is within the render pass color attachment array.
    let color = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    color.setTexture(Some(texture));
    color.setLoadAction(MTLLoadAction::Load);
    color.setStoreAction(MTLStoreAction::Store);

    let depth = desc.depthAttachment();
    depth.setTexture(Some(depth_texture));
    depth.setLoadAction(MTLLoadAction::Load);
    depth.setStoreAction(MTLStoreAction::Store);

    let encoder = command_buffer
        .renderCommandEncoderWithDescriptor(&desc)
        .context("reopening main render encoder after Liquid Glass snapshot")?;
    crate::fast::rounded_clip::default_mask(&encoder);
    // SAFETY: Metal copies both values matching GlobalInputIndex slots.
    unsafe {
        encoder.setVertexBytes_length_atIndex(
            ptr::NonNull::from(&viewport_size).cast(),
            mem::size_of_val(&viewport_size),
            GlobalInputIndex::ViewportSize as usize,
        );
        encoder.setVertexBytes_length_atIndex(
            ptr::NonNull::from(&depth_scale).cast(),
            mem::size_of_val(&depth_scale),
            GlobalInputIndex::DepthScale as usize,
        );
    }
    encoder.setDepthStencilState(Some(depth_test_state));
    encoder.setViewport(MTLViewport {
        originX: 0.0,
        originY: 0.0,
        width: i32::from(viewport_size.width) as f64,
        height: i32::from(viewport_size.height) as f64,
        znear: 0.0,
        zfar: 1.0,
    });
    Ok(encoder)
}

/// Draws a quad batch, splitting out any Liquid Glass sentinel quads to run
/// a real-time GPU framebuffer snapshot + separable Gaussian blur + Snell
/// refraction pass before drawing them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_quads_or_glass(
    renderer: &mut MetalRenderer,
    scene: &Scene,
    range: Range<usize>,
    instance_bindings: &InstanceBindings,
    command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    texture: &ProtocolObject<dyn MTLTexture>,
    depth_texture: &ProtocolObject<dyn MTLTexture>,
    viewport_size: Size<DevicePixels>,
    depth_scale: f32,
    // Set while repainting one rectangle of the retained base.
    damage: Option<(&History, Rect)>,
    encoder: &mut Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>,
) -> Result<()> {
    let slice = &scene.quads[range.clone()];
    if !slice.iter().any(is_liquid_glass_quad) {
        renderer.draw_quads(range, instance_bindings, encoder);
        return Ok(());
    }

    let mut i = range.start;
    while i < range.end {
        let is_glass = is_liquid_glass_quad(&scene.quads[i]);
        let mut j = i + 1;
        while j < range.end && is_liquid_glass_quad(&scene.quads[j]) == is_glass {
            j += 1;
        }

        if !is_glass {
            renderer.draw_quads(i..j, instance_bindings, encoder);
        } else {
            // Glass the damage misses keeps its pixels. The damage holds all
            // that the rest of the run samples.
            let mut diffuse_scale = diffuse_scale(&scene.quads[i..j]);
            let touched: Vec<Quad>;
            let quads = match damage {
                None => &scene.quads[i..j],
                Some((history, rect)) => {
                    let glass = || history.glass(rect).filter(|g| (i..j).contains(&g.index));
                    diffuse_scale = glass().map(|glass| glass.scale).find(|scale| *scale != 0.0);
                    touched = glass().map(|glass| scene.quads[glass.index]).collect();
                    &touched
                }
            };
            if !quads
                .iter()
                .any(|quad| !quad.bounds.intersect(&quad.content_mask.bounds).is_empty())
            {
                i = j;
                continue;
            }

            // 1. End current render pass so all background primitives are flushed to `texture`.
            encoder.endEncoding();

            // 2. Ensure private snapshot & half-res blur textures match `texture`.
            let needs_diffuse_blur = diffuse_scale.is_some();
            let read_target = texture.usage().contains(MTLTextureUsage::ShaderRead);
            let needs_snapshot = !read_target
                || quads.iter().any(|quad| {
                    glass_angle(quad).is_some_and(|angle| samples_sharp_backdrop(quad, angle))
                });
            let glass = &mut renderer.liquid_glass;
            glass.ensure_textures(
                &renderer.device,
                texture,
                needs_snapshot,
                needs_diffuse_blur,
            )?;

            let snap = needs_snapshot.then(|| {
                glass
                    .snapshot_tex
                    .as_ref()
                    .expect("snapshot texture initialized")
                    .clone()
            });
            let blur_a = renderer
                .liquid_glass
                .blur_a_tex
                .as_ref()
                .expect("blur_a texture initialized")
                .clone();
            let blur_b = renderer
                .liquid_glass
                .blur_b_tex
                .as_ref()
                .expect("blur_b texture initialized")
                .clone();

            // The blur can read the framebuffer while it is detached from the color pass.
            // The snapshot supplies only the sharp samples needed during glass composition.
            if let Some(snap) = &snap {
                let blit = command_buffer
                    .blitCommandEncoder()
                    .context("creating Liquid Glass blit encoder")?;
                let (width, height) = (texture.width(), texture.height());
                let sample_bounds = if read_target {
                    glass_sample_bounds(quads, viewport_size, true)
                } else if needs_diffuse_blur {
                    // The wide kernel can read outside the ordinary panes' snapshot region.
                    None
                } else {
                    glass_sample_bounds(quads, viewport_size, false)
                        .map(|bounds| bounds.dilate(ScaledPixels(16.0)))
                };
                let region = sample_bounds
                    .and_then(|bounds| texture_scissor(bounds, viewport_size, width, height))
                    .unwrap_or(MTLScissorRect {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    });
                let split = if read_target {
                    sharp_snapshot_regions(quads, viewport_size, width, height, region)
                } else {
                    None
                };
                let regions = match &split {
                    Some((tiles, count)) => &tiles[..*count],
                    None => std::slice::from_ref(&region),
                };
                for region in regions {
                    let origin = MTLOrigin {
                        x: region.x,
                        y: region.y,
                        z: 0,
                    };
                    let copy_size = MTLSize {
                        width: region.width,
                        height: region.height,
                        depth: 1,
                    };
                    // SAFETY: Both textures share dimensions and pixel format.
                    unsafe {
                        blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                            texture, 0, 0, origin, copy_size, snap, 0, 0, origin,
                        );
                    }
                }
                blit.endEncoding();
            }

            // 4. Two-pass separable GPU Gaussian blur (half-res).
            let diffuse_chain = diffuse_scale.map(|display_scale| {
                let passes = renderer
                    .liquid_glass
                    .diffuse_tex
                    .as_ref()
                    .expect("diffuse textures initialized");
                (
                    [
                        &*blur_b,
                        &*passes[0],
                        &*passes[1],
                        &*passes[2],
                        &*passes[3],
                        &*passes[4],
                        &*passes[3],
                    ],
                    display_scale,
                )
            });
            let diffuse_scissors = diffuse_chain.as_ref().and_then(|(chain, scale)| {
                let extents = chain.map(|texture| (texture.width(), texture.height()));
                diffuse_blur_scissors(quads, viewport_size, &extents, *scale)
            });
            let half_size = (blur_b.width(), blur_b.height());
            // Tinted glass outside the window leaves the rest an ordinary blur.
            let scissors = if diffuse_scissors.is_some() {
                diffuse_scissors.map(|(vertical, _)| {
                    (
                        blur_source_scissor(vertical, half_size, half_size, false, 1.0),
                        vertical,
                    )
                })
            } else {
                glass_blur_scissors(quads, viewport_size, blur_b.width(), blur_b.height())
            };
            let regions = if diffuse_scissors.is_some() {
                None
            } else {
                scissors.and_then(|union| {
                    glass_blur_regions(quads, viewport_size, blur_b.width(), blur_b.height(), union)
                })
            };
            let regions = match &regions {
                Some((regions, count)) => &regions[..*count],
                None => scissors.as_slice(),
            };
            if !regions.is_empty() {
                encode_blur_pass(
                    command_buffer,
                    &renderer.liquid_glass.blur_h_pipeline,
                    if read_target {
                        texture
                    } else {
                        snap.as_deref().expect("render-only target uses a snapshot")
                    },
                    &blur_a,
                    1.0,
                    regions.iter().map(|&(horizontal, _)| horizontal),
                )?;
                encode_blur_pass(
                    command_buffer,
                    &renderer.liquid_glass.blur_v_pipeline,
                    &blur_a,
                    &blur_b,
                    1.0,
                    regions.iter().map(|&(_, vertical)| vertical),
                )?;
            }

            let glass = &renderer.liquid_glass;
            let diffuse = if let Some((chain, display_scale)) = diffuse_chain
                && let Some((_, diffuse_rects)) = diffuse_scissors
            {
                let axes = [&glass.blur_h_pipeline, &glass.blur_v_pipeline];
                for (index, (axis, textures)) in
                    axes.into_iter().cycle().zip(chain.windows(2)).enumerate()
                {
                    encode_blur_pass(
                        command_buffer,
                        axis,
                        textures[0],
                        textures[1],
                        diffuse_sample_step(index, display_scale),
                        std::iter::once(diffuse_rects[index]),
                    )?;
                }
                chain[6]
            } else {
                &blur_b
            };

            // 5. Reopen main render encoder preserving color & depth, then draw glass quads.
            *encoder = reopen_main_encoder(
                command_buffer,
                texture,
                depth_texture,
                viewport_size,
                depth_scale,
                &renderer.depth_test_state,
            )?;
            if let Some((_, rect)) = damage {
                encoder.setScissorRect(crate::fast::retained::scissor(rect));
            }
            encoder.setRenderPipelineState(&renderer.liquid_glass.glass_pipeline);
            // SAFETY: Buffer & texture bindings match `quad_vertex` and `lg_glass_fragment`.
            unsafe {
                encoder.setVertexBuffer_offset_atIndex(
                    Some(&instance_bindings.quads.buffer),
                    instance_bindings.quads.offset,
                    QuadInputIndex::Quads as usize,
                );
                encoder.setFragmentBuffer_offset_atIndex(
                    Some(&instance_bindings.quads.buffer),
                    instance_bindings.quads.offset,
                    QuadInputIndex::Quads as usize,
                );
                encoder.setFragmentBytes_length_atIndex(
                    ptr::NonNull::from(&viewport_size).cast(),
                    mem::size_of_val(&viewport_size),
                    1,
                );
                encoder.setFragmentTexture_atIndex(Some(snap.as_deref().unwrap_or(&blur_b)), 0);
                encoder.setFragmentTexture_atIndex(Some(&blur_b), 1);
                encoder.setFragmentTexture_atIndex(Some(diffuse), 2);
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    MTLPrimitiveType::TriangleStrip,
                    0,
                    4,
                    j - i,
                    i,
                );
            }
        }

        i = j;
    }

    Ok(())
}
