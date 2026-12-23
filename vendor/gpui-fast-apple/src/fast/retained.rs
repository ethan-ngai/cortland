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
    damage::{Change, History, Rect},
    metal_renderer::{
        InstanceBindings, InstanceBufferWriter, MetalRenderer, new_command_encoder_for_texture,
    },
};

/// Whole frames drawn between comparisons once most of the window keeps
/// changing, as while scrolling.
const BUSY_FRAMES: u32 = 6;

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

/// Which of a scene's primitives a pass draws.
#[derive(Clone, Copy)]
pub(crate) enum Portion<'a> {
    All,
    /// What the base holds inside a rectangle.
    Base(&'a History, Rect),
    /// What is painted above the base.
    Over(&'a History),
}

pub(crate) struct Retained {
    copy: Rc<ProtocolObject<dyn MTLRenderPipelineState>>,
    clear: Rc<ProtocolObject<dyn MTLRenderPipelineState>>,
    no_depth: Rc<ProtocolObject<dyn MTLDepthStencilState>>,
    history: History,
    base: Option<Rc<Texture>>,
    /// Whether `base` holds the primitives in `history`.
    current: bool,
    /// Whether the last frame changed little.
    calm: bool,
    /// Whole frames in a row, and how many more to draw without comparing.
    busy: u32,
    skip: u32,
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
            history: History::default(),
            base: None,
            current: false,
            calm: false,
            busy: 0,
            skip: 0,
            clear_alpha: 0.,
            frames_without_glass: 0,
            lost: Arc::default(),
        })
    }

    pub(crate) fn release(&mut self) {
        self.history.forget();
        self.base = None;
        self.current = false;
        self.calm = false;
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
            retained.current = false;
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
        if retained.skip > 0 {
            retained.skip -= 1;
            self.note_glass(scene.quads.iter().any(is_liquid_glass_quad));
            return Ok(false);
        }
        let (atlas, device) = (&self.sprite_atlas, &self.device);
        let change = retained.history.update(
            scene,
            [width as u32, height as u32],
            &mut |id| {
                super::dynamic_textures::metal_texture(device, id)
                    .is_none()
                    .then(|| atlas.version(id))
            },
            |scene| find_glass(scene, viewport),
        );
        let whole = [0, 0, width as i32, height as i32];
        let was_calm = mem::replace(&mut retained.calm, change != Change::Whole);
        // One busy frame among calm ones still renews the base, so that input
        // slower than the display repaints once per change. In a longer run
        // the base would cost a copy that nothing uses.
        let damage = match change {
            Change::Rects(rects) if retained.current => rects,
            Change::Whole if !was_calm || !retained.history.known() => {
                retained.current = false;
                retained.busy += 1;
                // The next comparison needs one frame to compare against.
                if retained.busy.is_multiple_of(2) {
                    retained.skip = BUSY_FRAMES;
                    retained.history.forget();
                }
                self.note_glass(scene.quads.iter().any(is_liquid_glass_quad));
                return Ok(false);
            }
            _ => vec![whole],
        };
        retained.busy = 0;
        let renew = damage == [whole];
        let base = match &retained.base {
            Some(base) => base.clone(),
            None => {
                let base = create_private_texture(device, width, height, texture.pixelFormat())?;
                retained.base = Some(base.clone());
                base
            }
        };
        retained.current = false;
        let history = mem::take(&mut retained.history);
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
            &history,
            &damage,
            renew,
        );
        self.retained.history = history;
        self.retained.current = result.is_ok();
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
        history: &History,
        damage: &[Rect],
        renew: bool,
    ) -> Result<()> {
        let glass = damage
            .iter()
            .any(|rect| history.glass(*rect).next().is_some());
        self.note_glass(glass);
        if !damage.is_empty() {
            let (width, height) = (viewport.width.0, viewport.height.0);
            let depth = self.depth_texture_matching(base, glass)?;
            let load = if renew {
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
            for rect in damage {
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
                if !renew {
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
