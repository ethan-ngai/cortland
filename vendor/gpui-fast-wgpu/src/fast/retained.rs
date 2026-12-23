//! Frames made from the last one, drawn whole only when most of them changed.
//!
//! [`crate::damage`] decides what to repaint and why the result is exact. The
//! base lives in a texture of its own, since a surface's textures come back
//! with undefined contents. Each frame then copies the base and draws what
//! lies above it.

use gpui::{Quad, Scene};

use crate::damage::{Glass, Retention, hash, intersects, outer};

const SHADER: &str = "
@group(0) @binding(0) var base: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_copy(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(base, vec2<i32>(position.xy), 0);
}

// The blend constant supplies the color.
@fragment
fn fs_clear() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
";

#[derive(Default)]
pub(crate) struct Retained {
    pub(crate) retention: Retention,
    target: Option<Base>,
}

/// The base and what draws it, for one size and format.
pub(crate) struct Base {
    pub(crate) view: wgpu::TextureView,
    pub(crate) group: wgpu::BindGroup,
    pub(crate) copy: wgpu::RenderPipeline,
    pub(crate) clear: wgpu::RenderPipeline,
    background: wgpu::Color,
}

impl Retained {
    /// Forgets the base, after an error may have kept a frame from the GPU.
    pub(crate) fn release(&mut self) {
        self.retention.forget();
        self.target = None;
    }

    /// Drops a base that does not fit the frame.
    pub(crate) fn fit(
        &mut self,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        background: wgpu::Color,
    ) {
        if self.target.as_ref().is_some_and(|base| {
            let texture = base.view.texture();
            (texture.width(), texture.height(), texture.format()) != (width, height, format)
                || base.background != background
        }) {
            self.release();
        }
    }

    pub(crate) fn base(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        background: wgpu::Color,
    ) -> &Base {
        self.target
            .get_or_insert_with(|| Base::new(device, size, format, background))
    }
}

impl Base {
    fn new(
        device: &wgpu::Device,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        background: wgpu::Color,
    ) -> Self {
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("retained_base"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("retained_base"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |label, entry_point, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::wgpu_renderer::DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let constant = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let copy = pipeline("base_copy", "fs_copy", None);
        let clear = pipeline(
            "base_clear",
            "fs_clear",
            Some(wgpu::BlendState {
                color: constant,
                alpha: constant,
            }),
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("retained_base"),
            layout: &copy.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            view,
            group,
            copy,
            clear,
            background,
        }
    }
}

/// Lists the glass quads that paint anything, for damage tracking.
pub(crate) fn find_glass(scene: &Scene, (width, height): (u32, u32)) -> Vec<Glass> {
    let mut found = Vec::new();
    if !scene
        .quads
        .iter()
        .any(|quad| super::glass::angle(quad).is_some())
    {
        return found;
    }
    let painted = |quad: &Quad| quad.bounds.intersect(&quad.content_mask.bounds);
    for batch in scene.batches() {
        let gpui::PrimitiveBatch::Quads(range) = batch else {
            continue;
        };
        for (run, glass) in super::glass::runs(&scene.quads, range) {
            if !glass {
                continue;
            }
            for index in run.clone() {
                let quad = &scene.quads[index];
                let region = super::glass::region(std::slice::from_ref(quad), width, height);
                let Some(reads) = region.map(|region| region.map(|edge| edge as i32)) else {
                    continue;
                };
                let unseen = scene.quads[run.start..index]
                    .iter()
                    .map(painted)
                    .filter(|painted| intersects(reads, outer(painted)))
                    .fold(0, |key, painted| hash(key, &painted, 0));
                found.push(Glass {
                    index,
                    reads,
                    scale: 0.,
                    unseen,
                });
            }
        }
    }
    found
}
