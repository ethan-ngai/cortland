//! Frames made from the last one, drawn whole only when most of them changed.
//!
//! [`crate::damage`] decides what to repaint and why the result is exact. The
//! base lives in a texture of its own, since Core Animation does not promise
//! what a drawable holds when it hands it out again. Each frame then samples
//! the base once per pixel and draws what lies above it.

use std::{
    mem, ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, Result};
use gpui::{DevicePixels, Scene, Size};
use objc2::{rc::Retained as Rc, runtime::ProtocolObject};
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVMetalTexture;
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLDepthStencilDescriptor,
    MTLDepthStencilState, MTLDevice, MTLLibrary, MTLLoadAction, MTLPixelFormat, MTLPrimitiveType,
    MTLRenderCommandEncoder, MTLRenderPipelineState, MTLScissorRect, MTLTexture, MTLViewport,
};

use super::liquid_glass::{
    build_post_pipeline, create_private_texture, find_glass, is_liquid_glass_quad,
};
use crate::{
    damage::{Portion, Rect, Repaint, Retention},
    metal_renderer::{
        InstanceBindings, InstanceBufferWriter, MetalRenderer, new_command_encoder_for_texture,
    },
};

/// Frames without new glass before its buffers are freed.
const GLASS_IDLE_FRAMES: u32 = 240;

type Texture = ProtocolObject<dyn MTLTexture>;
type Encoder = ProtocolObject<dyn MTLRenderCommandEncoder>;

pub(crate) fn scissor([left, top, right, bottom]: Rect) -> MTLScissorRect {
    MTLScissorRect {
        x: left as usize,
        y: top as usize,
        width: (right - left) as usize,
        height: (bottom - top) as usize,
    }
}

pub(crate) struct Retained {
    copy: Rc<ProtocolObject<dyn MTLRenderPipelineState>>,
    clear: Rc<ProtocolObject<dyn MTLRenderPipelineState>>,
    no_depth: Rc<ProtocolObject<dyn MTLDepthStencilState>>,
    retention: Retention,
    base: Option<Rc<Texture>>,
    clear_alpha: f64,
    frames_without_glass: u32,
    /// Set when the GPU abandoned a frame, which may have been repainting the base.
    lost: Arc<AtomicBool>,
}

impl Retained {
    pub(crate) fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        library: &ProtocolObject<dyn MTLLibrary>,
    ) -> Result<Self> {
        let pipeline = |label, fragment| {
            build_post_pipeline(
                device,
                library,
                label,
                "lg_fullscreen_vertex",
                fragment,
                MTLPixelFormat::BGRA8Unorm,
                true,
            )
        };
        Ok(Self {
            copy: pipeline("base_copy", "base_copy_fragment")?,
            clear: pipeline("base_clear", "base_clear_fragment")?,
            // The default descriptor passes every fragment and writes nothing.
            no_depth: device
                .newDepthStencilStateWithDescriptor(&MTLDepthStencilDescriptor::new())
                .context("creating depth stencil state")?,
            retention: Retention::default(),
            base: None,
            clear_alpha: 0.,
            frames_without_glass: 0,
            lost: Arc::default(),
        })
    }

    pub(crate) fn release(&mut self) {
        self.retention.forget();
        self.base = None;
    }

    pub(crate) fn lost(&self) -> Arc<AtomicBool> {
        self.lost.clone()
    }
}

fn fill(encoder: &Encoder, pipeline: &ProtocolObject<dyn MTLRenderPipelineState>) {
    encoder.setRenderPipelineState(pipeline);
    // SAFETY: The vertex shader makes the triangle from its vertex index.
    unsafe { encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3) };
}

impl MetalRenderer {
    /// Draws the frame through the retained base. Returns `false` when so much
    /// changed that drawing straight into `texture` is cheaper.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_retained_frame(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &Texture,
        viewport: Size<DevicePixels>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        clear: MTLClearColor,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<bool> {
        let retained = &mut self.retained;
        if retained.lost.swap(false, Ordering::Relaxed) || retained.clear_alpha != clear.alpha {
            retained.retention.forget();
        }
        retained.clear_alpha = clear.alpha;
        let (width, height) = (texture.width(), texture.height());
        if retained
            .base
            .as_ref()
            .is_some_and(|base| (base.width(), base.height()) != (width, height))
        {
            retained.release();
        }
        let (atlas, device) = (&self.sprite_atlas, &self.device);
        let plan = retained.retention.plan(
            scene,
            [width as u32, height as u32],
            &mut |id| {
                super::dynamic_textures::metal_texture(device, id)
                    .is_none()
                    .then(|| atlas.version(id))
            },
            |scene| find_glass(scene, viewport),
        );
        let Some(repaint) = plan else {
            self.note_glass(scene.quads.iter().any(is_liquid_glass_quad));
            return Ok(false);
        };
        let base = match &retained.base {
            Some(base) => base.clone(),
            None => match create_private_texture(device, width, height, texture.pixelFormat()) {
                Ok(base) => retained.base.insert(base).clone(),
                Err(error) => {
                    retained.retention.repainted(repaint.history, false);
                    return Err(error);
                }
            },
        };
        let result = self.encode_base_and_over(
            scene,
            instance_bindings,
            writer,
            texture,
            &base,
            viewport,
            command_buffer,
            clear,
            surface_textures,
            &repaint,
        );
        self.retained
            .retention
            .repainted(repaint.history, result.is_ok());
        result.map(|()| true)
    }

    fn note_glass(&mut self, used: bool) {
        let frames = &mut self.retained.frames_without_glass;
        *frames = if used { 0 } else { frames.saturating_add(1) };
        if *frames == GLASS_IDLE_FRAMES {
            self.release_glass_targets();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_base_and_over(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &Texture,
        base: &Texture,
        viewport: Size<DevicePixels>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        clear: MTLClearColor,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        Repaint {
            history,
            rects,
            renew,
        }: &Repaint,
    ) -> Result<()> {
        let glass = rects
            .iter()
            .any(|rect| history.glass(*rect).next().is_some());
        self.note_glass(glass);
        if !rects.is_empty() {
            let (width, height) = (viewport.width.0, viewport.height.0);
            let depth = self.depth_texture_matching(base, glass)?;
            let load = if *renew {
                MTLLoadAction::Clear
            } else {
                MTLLoadAction::Load
            };
            let mut encoder = new_command_encoder_for_texture(
                command_buffer,
                base,
                &depth,
                viewport,
                glass,
                load,
                clear,
            )?;
            super::rounded_clip::default_mask(&encoder);
            for rect in rects {
                encoder.setScissorRect(scissor(*rect));
                // The last rectangle's batches left a viewport of a single depth.
                encoder.setViewport(MTLViewport {
                    originX: 0.,
                    originY: 0.,
                    width: width as f64,
                    height: height as f64,
                    znear: 0.,
                    zfar: 1.,
                });
                if !*renew {
                    let color = [clear.red, clear.green, clear.blue, clear.alpha].map(|c| c as f32);
                    encoder.setDepthStencilState(Some(&self.retained.no_depth));
                    // SAFETY: Metal copies the four floats the shader reads.
                    unsafe {
                        encoder.setFragmentBytes_length_atIndex(
                            ptr::NonNull::from(&color).cast(),
                            mem::size_of_val(&color),
                            0,
                        );
                    }
                    fill(&encoder, &self.retained.clear);
                }
                let result = self.encode_fast_batches(
                    scene,
                    instance_bindings,
                    writer,
                    viewport,
                    &mut encoder,
                    &mut Vec::new(),
                    surface_textures,
                    None,
                    Some((command_buffer, base, &depth)),
                    Portion::Base(history, *rect),
                );
                if result.is_err() {
                    encoder.endEncoding();
                    return result;
                }
            }
            encoder.endEncoding();
        }

        let depth = self.depth_texture_matching(texture, false)?;
        let mut encoder = new_command_encoder_for_texture(
            command_buffer,
            texture,
            &depth,
            viewport,
            false,
            MTLLoadAction::DontCare,
            clear,
        )?;
        super::rounded_clip::default_mask(&encoder);
        encoder.setDepthStencilState(Some(&self.retained.no_depth));
        // SAFETY: The base has the target's size, so the shader reads in bounds.
        unsafe { encoder.setFragmentTexture_atIndex(Some(base), 0) };
        fill(&encoder, &self.retained.copy);
        let result = self.encode_fast_batches(
            scene,
            instance_bindings,
            writer,
            viewport,
            &mut encoder,
            &mut Vec::new(),
            surface_textures,
            None,
            None,
            Portion::Over(history),
        );
        encoder.endEncoding();
        result
    }
}
