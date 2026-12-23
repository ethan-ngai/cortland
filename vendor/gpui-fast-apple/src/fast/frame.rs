// Modified by Longbridge for gpui-fast.
//! Metal frame encoding for retained tiles and nested rounded clips.
use super::{
    CFRetained, CVMetalTexture, DevicePixels, GlobalInputIndex, InstanceBindings,
    InstanceBufferWriter, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLLoadAction, MTLRenderCommandEncoder, MTLTexture, MTLViewport, MetalRenderer, PaintedPath,
    PrimitiveBatch, ProtocolObject, Result, Retained, Scene, Size, mem,
    new_command_encoder_for_texture, ptr, quad_depth, quad_depth_scale,
};
use crate::{
    damage::{MONOCHROME, NATIVE_VIEWS, PATHS, POLYCHROME, QUADS, SHADOWS, UNDERLINES},
    fast::retained::Portion,
};
use anyhow::Context as _;
use std::ops::Range;

impl MetalRenderer {
    pub(super) fn fast_frame(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &ProtocolObject<dyn MTLTexture>,
        viewport_size: Size<DevicePixels>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let command_queue = self.command_queue.clone();
        let command_buffer = command_queue
            .commandBuffer()
            .context("creating command buffer")?;
        let alpha = if self.opaque { 1. } else { 0. };
        crate::fast::dynamic_textures::encode_uploads(&command_buffer);
        let clear = MTLClearColor {
            red: 0.,
            green: 0.,
            blue: 0.,
            alpha,
        };
        if self.encode_retained_frame(
            scene,
            instance_bindings,
            writer,
            texture,
            viewport_size,
            &command_buffer,
            clear,
            surface_textures,
        )? {
            return Ok(command_buffer);
        }
        self.encode_fast_scene(
            scene,
            instance_bindings,
            writer,
            texture,
            viewport_size,
            &command_buffer,
            clear,
            surface_textures,
        )?;
        Ok(command_buffer)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_fast_scene(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        texture: &ProtocolObject<dyn MTLTexture>,
        viewport_size: Size<DevicePixels>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        clear: MTLClearColor,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
    ) -> Result<()> {
        // Liquid Glass resumes the main pass with the preceding depth values.
        let preserve_depth = scene
            .quads
            .iter()
            .any(crate::fast::liquid_glass::is_liquid_glass_quad);
        let depth_texture = self.depth_texture_matching(texture, preserve_depth)?;
        let mut encoder = new_command_encoder_for_texture(
            command_buffer,
            texture,
            &depth_texture,
            viewport_size,
            preserve_depth,
            MTLLoadAction::Clear,
            clear,
        )?;
        crate::fast::rounded_clip::default_mask(&encoder);
        let result = self.encode_fast_batches(
            scene,
            instance_bindings,
            writer,
            viewport_size,
            &mut encoder,
            &mut Vec::new(),
            surface_textures,
            None,
            Some((command_buffer, texture, &depth_texture)),
            Portion::All,
        );
        encoder.endEncoding();
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_fast_batches(
        &mut self,
        scene: &Scene,
        instance_bindings: &InstanceBindings,
        writer: &mut InstanceBufferWriter,
        viewport_size: Size<DevicePixels>,
        command_encoder: &mut Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>,
        clips: &mut Vec<crate::fast::rounded_clip::Clip>,
        surface_textures: &mut Vec<CFRetained<CVMetalTexture>>,
        parent_depth: Option<f64>,
        glass_target: Option<(
            &ProtocolObject<dyn MTLCommandBuffer>,
            &ProtocolObject<dyn MTLTexture>,
            &ProtocolObject<dyn MTLTexture>,
        )>,
        portion: Portion<'_>,
    ) -> Result<()> {
        self.fast_layers.note_composited(scene);
        let depth_scale = if parent_depth.is_some() {
            0.
        } else {
            quad_depth_scale(scene.quads.len())
        };
        // SAFETY: Metal copies both values, which match every vertex shader's
        // `GlobalInputIndex_ViewportSize` and `GlobalInputIndex_DepthScale` arguments.
        unsafe {
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&viewport_size).cast(),
                mem::size_of_val(&viewport_size),
                GlobalInputIndex::ViewportSize as usize,
            );
            command_encoder.setVertexBytes_length_atIndex(
                ptr::NonNull::from(&depth_scale).cast(),
                mem::size_of_val(&depth_scale),
                GlobalInputIndex::DepthScale as usize,
            );
        }

        if parent_depth.is_none() {
            let all = 0..scene.quads.len();
            let draw = |quads| self.draw_opaque_quads(quads, instance_bindings, command_encoder);
            match portion {
                Portion::All => draw(all),
                Portion::Base(history, rect) => {
                    // Glass can see the opaque quads above it.
                    if history.covers(rect) {
                        history.over(QUADS, all.clone()).for_each(draw);
                    }
                    history.base(QUADS, all, rect).for_each(draw);
                }
                Portion::Over(history) => history.over(QUADS, all).for_each(draw),
            }
        }
        command_encoder.setDepthStencilState(Some(&self.depth_test_state));

        let mut quad_cursor: u32 = 0;
        let mut path_tile_cursor = 0;
        let damage = match portion {
            Portion::Base(history, rect) => Some((history, rect)),
            _ => None,
        };
        let mut runs: Vec<Range<usize>> = Vec::new();
        for batch in scene.batches() {
            let (kind, range) = match &batch {
                PrimitiveBatch::Shadows(range) => (SHADOWS, range),
                PrimitiveBatch::Quads(range) => (QUADS, range),
                PrimitiveBatch::Paths(range) => (PATHS, range),
                PrimitiveBatch::Underlines(range) => (UNDERLINES, range),
                PrimitiveBatch::MonochromeSprites { range, .. } => (MONOCHROME, range),
                PrimitiveBatch::PolychromeSprites { range, .. } => (POLYCHROME, range),
                // Only whole frames hold video surfaces.
                PrimitiveBatch::Surfaces(range) | PrimitiveBatch::NativeViews(range) => {
                    (NATIVE_VIEWS, range)
                }
                PrimitiveBatch::SubpixelSprites { .. } => unreachable!(),
            };
            let all = range.clone();
            runs.clear();
            match portion {
                Portion::All => runs.push(all.clone()),
                Portion::Base(history, rect) => runs.extend(history.base(kind, all.clone(), rect)),
                Portion::Over(history) => runs.extend(history.over(kind, all.clone())),
            }
            if kind == QUADS {
                quad_cursor += all.len() as u32;
            }
            if kind == PATHS {
                // The buffer holds the tiles of every path, drawn or not.
                let mut next = all.start;
                let mut advance = |paths: Range<usize>| {
                    let tiles = scene.paths[paths].iter().map(PaintedPath::tile_count);
                    path_tile_cursor += tiles.sum::<usize>();
                    path_tile_cursor
                };
                for run in &mut runs {
                    let start = advance(next..run.start);
                    next = run.end;
                    *run = start..advance(run.clone());
                }
                advance(next..all.end);
            }
            if runs.is_empty() {
                continue;
            }
            // Quad shaders assign each quad its own depth.
            // In every other batch type, the depth is fixed to the position of the quad cursor.
            let (znear, zfar) = if let Some(depth) = parent_depth {
                (depth, depth)
            } else if matches!(&batch, PrimitiveBatch::Quads(_)) {
                (0.0, 1.0)
            } else {
                let depth = quad_depth(quad_cursor, depth_scale) as f64;
                (depth, depth)
            };
            command_encoder.setViewport(MTLViewport {
                originX: 0.0,
                originY: 0.0,
                width: i32::from(viewport_size.width) as f64,
                height: i32::from(viewport_size.height) as f64,
                znear,
                zfar,
            });

            for range in runs.drain(..) {
                match &batch {
                    PrimitiveBatch::Shadows(_) => {
                        self.draw_shadows(range, instance_bindings, command_encoder)
                    }
                    PrimitiveBatch::Quads(_) => {
                        if let Some((cmd_buf, target_tex, depth_tex)) = glass_target
                            && clips.is_empty()
                        {
                            crate::fast::liquid_glass::draw_quads_or_glass(
                                self,
                                scene,
                                range,
                                instance_bindings,
                                cmd_buf,
                                target_tex,
                                depth_tex,
                                viewport_size,
                                depth_scale,
                                damage,
                                command_encoder,
                            )?;
                        } else {
                            self.draw_quads(range, instance_bindings, command_encoder);
                        }
                    }
                    PrimitiveBatch::Paths(_) => {
                        self.draw_path_tiles(range, instance_bindings, command_encoder)
                    }
                    PrimitiveBatch::Underlines(_) => {
                        self.draw_underlines(range, instance_bindings, command_encoder)
                    }
                    PrimitiveBatch::MonochromeSprites { texture_id, .. } => self
                        .draw_monochrome_sprites(
                            *texture_id,
                            range,
                            instance_bindings,
                            command_encoder,
                        ),
                    PrimitiveBatch::PolychromeSprites { texture_id, .. } => {
                        if crate::fast::rounded_clip::draw_group(
                            self,
                            scene,
                            *texture_id,
                            range.clone(),
                            writer,
                            viewport_size,
                            command_encoder,
                            clips,
                            surface_textures,
                            znear,
                        )? {
                            // The nested scene used its own depth constants and tile runs.
                            unsafe {
                                command_encoder.setVertexBytes_length_atIndex(
                                    ptr::NonNull::from(&depth_scale).cast(),
                                    mem::size_of_val(&depth_scale),
                                    GlobalInputIndex::DepthScale as usize,
                                );
                            }
                            self.fast_layers.note_composited(scene);
                        } else {
                            self.draw_polychrome_sprites(
                                *texture_id,
                                range,
                                instance_bindings,
                                command_encoder,
                            );
                        }
                    }
                    PrimitiveBatch::Surfaces(_) => {
                        self.draw_surfaces(
                            &scene.surfaces[range.clone()],
                            range.start,
                            instance_bindings,
                            command_encoder,
                            surface_textures,
                        )?;
                    }
                    PrimitiveBatch::NativeViews(_) => {
                        self.draw_native_views(range, instance_bindings, command_encoder)
                    }
                    PrimitiveBatch::SubpixelSprites { .. } => unreachable!(),
                }
            }
        }

        Ok(())
    }
}
