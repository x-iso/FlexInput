/// WGPU render pipeline for FlexInput 3D controller models.
/// Creates the render pipeline, bind group layouts, and GPU buffers (vertex + uniforms).

use std::sync::Arc;
use wgpu::{util::DeviceExt as _, *};

use crate::model::controller_wgsl;

/// Depth attachment format for the 3D controller pass. MUST match eframe's
/// `depth_buffer` setting in `app/src/main.rs` (32 bits → Depth32Float); egui's
/// shared render pass owns the actual depth texture at this format.
pub const CONTROLLER_DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;

// ── Uniforms layout ───────────────────────────────────────────────────────────
/// CPU-side uniform buffer. Must match WGSL struct exactly (208 bytes, 16-aligned).
#[repr(C)]
#[derive(bytemuck::Pod, bytemuck::Zeroable, Clone, Copy, Default)]
pub struct Uniforms {
    pub mvp: [[f32; 4]; 4],
    pub model: [[f32; 4]; 4],
    pub base_color: [f32; 4],
    pub glow_color: [f32; 4],
    pub glow: f32,
    /// Whole-model opacity (0..1) for the 2D composite (overlay transparency).
    pub global_alpha: f32,
    // WGSL uniform structs have 16-byte alignment; `glow`+`global_alpha` occupy
    // offsets 160..168, padded to 176 before the trailing vec4s. Keep the Rust
    // and WGSL layouts byte-identical or wgpu rejects the draw.
    pub _pad0: [f32; 2],
    /// Camera position in model space (`xyz`; `w` unused) — rim/contour glow +
    /// depth-aware transparency.
    pub cam_pos: [f32; 4],
    /// Model bounding sphere: `xyz` = centre, `w` = radius (depth fade range).
    pub center_radius: [f32; 4],
    /// Ghost styling, read by the fragment shader; all zero on a normal draw.
    /// `x` = outline strength (0 = solid fill, 1 = rim-only), `y` = hatch
    /// strength, `z` = hatch drift phase (radians), `w` = hatch frequency
    /// (pixels per dash cycle — per input class, so overlapping ghosts differ).
    pub fx: [f32; 4],
    /// Ghost contour, read by the fragment shader; all zero on a normal draw.
    /// `x` = pronounced-contour strength: a sharpened emissive ring on the
    /// silhouette of a FILLED ghost, so the fill variants stay legible without
    /// becoming the hollow `outline` style.
    pub fx2: [f32; 4],
    /// The light: `xyz` = direction from a surface point TOWARD the light, in
    /// model space (the shader normalizes it), `w` = power. The stock value is
    /// the direction this renderer had hardcoded, so nothing changes until the
    /// viewer is given another one.
    pub light: [f32; 4],
    /// Whole-model lighting: `x` = ambient floor, `y` = gloss - how much
    /// specular the material pass is allowed to add at all. `z`, `w` unused.
    pub light2: [f32; 4],
    /// This part's material: `x` = polish 0..1 (matte → mirror-smooth, which
    /// sets how wide and how bright its highlight is), `y` = detail strength
    /// 0..1 (how much of the part's texture reaches its colour), `z` = detail
    /// mode (0 = paint the artwork over the colour, 1 = print it as a shade of
    /// the colour). `w` = 1 on a lit surface, 0 on a ghost.
    pub mat: [f32; 4],
    /// The ink a printed mark is laid down in: `rgb` in 0..1, `w` = 0 to take the
    /// tone from the part instead (light ink on dark plastic, dark on light).
    /// Only the print pass reads it; a painted artwork carries its own colours.
    pub mark_tint: [f32; 4],
    /// The plane this part's artwork coordinates were projected onto: `xyz` = the
    /// way that plane faces, in the PART's local space, `w` = 1 when the part's
    /// UVs came from that projection and 0 when they came from the OBJ's own
    /// unwrap. See `texture::decal_uvs`: a projection flattens the whole mesh,
    /// so without this the artwork also arrives, mirrored, on the faces pointing
    /// the other way — which is how a printed glyph turns up on the back of a
    /// button. An artist's unwrap places its image face by face instead, so those
    /// parts leave this off.
    pub decal: [f32; 4],
}

impl Uniforms {
    /// Total size in bytes (320 = 16 * 20), matching the WGSL struct's
    /// 16-byte-aligned layout.
    pub const SIZE: usize = 320;

    /// Create default uniforms (identity matrices, white base color, no glow).
    pub fn default_uniform() -> Self {
        let identity = [[1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0]];
        Uniforms {
            mvp: identity,
            model: identity,
            base_color: [1.0, 1.0, 1.0, 1.0],
            glow_color: [1.0, 0.2, 0.2, 1.0],
            glow: 0.0,
            global_alpha: 1.0,
            _pad0: [0.0; 2],
            cam_pos: [0.0, 0.0, 1.0, 1.0], // w = widget composite alpha
            center_radius: [0.0, 0.0, 0.0, 1.0],
            fx: [0.0; 4],
            fx2: [0.0; 4],
            // The light and shading this shader had hardcoded before there were
            // uniforms for them: same direction, same 0.35 ambient, and gloss /
            // polish / detail all off, so a viewer that sets nothing looks
            // exactly as it did.
            light: [0.4, 0.8, 0.45, 1.0],
            light2: [0.35, 0.0, 0.0, 0.0],
            mat: [0.0; 4],
            mark_tint: [0.0; 4],
            // No projection: nothing is masked until a part is given one.
            decal: [0.0; 4],
        }
    }

    /// Serialize to raw bytes for wgpu buffer write.
    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

// ── Pipeline ──────────────────────────────────────────────────────────────────

/// The WGPU render pipelines for controller meshes (two depth-state variants
/// sharing one shader + layout). Created once per device, then reused.
pub struct ControllerPipeline {
    /// Normal opaque pass: depth test Less + depth writes on.
    ///
    /// `pub` (where its siblings are `pub(crate)`) so the ghost-styling tests in
    /// `tests/ghost_render.rs` can draw with it: all five pipelines share one
    /// shader, and they differ ONLY in depth state, so the fragment stage's
    /// `fx` behaviour is verified through this one.
    pub pipeline: RenderPipeline,
    /// X-ray pass for active-but-occluded inputs: depth test **Greater** (draw
    /// only where something already covers the part) + no depth writes — the
    /// classic "show through walls" trick.
    pub(crate) xray: RenderPipeline,
    /// Post-ghost re-draw of highlighted VISIBLE parts (LessEqual + bias, no
    /// depth write): reclaims their pixels from ghosts, so an x-ray ghost is
    /// allowed over a nearer ACTIVE input only when that input is itself
    /// obscured below the x-ray threshold. A visible active occluder keeps its
    /// surface; two active inputs obscured together both ghost and read.
    pub(crate) restore: RenderPipeline,
    /// Translucent-material pass (LessEqual, no depth write, premult blend):
    /// parts whose scheme alpha < 1, drawn far → near after the opaque set.
    pub(crate) translucent: RenderPipeline,
    /// Depth-only prepass for the per-part VISIBILITY measurement: lays the
    /// whole model's depth into a small offscreen target, which is then read
    /// back and tested against each part's surface samples on the CPU. No
    /// fragment stage / colour output.
    pub(crate) vis_prepass: RenderPipeline,
    pub(crate) bind_group_layout: BindGroupLayout,
    /// How every part's detail texture is read: trilinear, wrapping (a shell's
    /// UVs run past 0..1, and clamping smears the edge texels over the seam).
    pub(crate) sampler: Sampler,
    /// Bound for every part that has no artwork, so one bind-group layout serves
    /// both. Its `mat.y` is 0, so the sampled texel is never used.
    pub(crate) white: TextureView,
}

impl ControllerPipeline {
    /// Create a new pipeline from the WGPU device and surface texture format.
    /// `queue` is needed only to fill the 1×1 white every un-textured part binds.
    pub fn new(
        device: &Device,
        queue: &Queue,
        target_format: TextureFormat,
        sample_count: u32,
    ) -> Self {
        // Load shader module from embedded WGSL source.
        let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("controller"),
            source: wgpu::ShaderSource::Wgsl(controller_wgsl::SHADER.into()),
        });

        // Single uniform buffer binding for MVP + model + colors, plus the
        // part's detail texture and the sampler that reads it. Every part binds
        // all three (a part with no artwork gets `white`).
        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("controller_uniforms"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        // One trilinear sampler shared by every part, and the 1×1 white that
        // stands in where a part has no texture. The model is drawn at anything
        // from a 96 px node to a pinned panel, so mipmapping is not a luxury:
        // without it a 512 px texture minifies into shimmering aliasing, which
        // multisampling of the GEOMETRY does nothing about.
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("controller_detail_sampler"),
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: FilterMode::Linear,
            ..Default::default()
        });
        // The white stands in for a part with no artwork, so one bind-group
        // layout serves every part. `create_texture_with_data` takes the raw
        // bytes and does the copy's row padding itself, which the 1×1 case needs
        // no special-casing around.
        let white_tex = device.create_texture_with_data(
            queue,
            &TextureDescriptor {
                label: Some("c3d_white_1x1"),
                size: Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::MipMajor,
            &[255, 255, 255, 255],
        );
        let white = white_tex.create_view(&TextureViewDescriptor::default());

        // Pipeline layout references the bind group layout.
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("controller_pipeline_layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        // Shared builder: the colour variants differ only in depth state.
        let build = |label: &str,
                     depth_write: bool,
                     depth_compare: CompareFunction,
                     bias_constant: i32| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &shader_module,
                    entry_point: Some("vs_main"),
                    // Two vertex buffers: (pos, normal) and the UVs that go with
                    // the same corners. Split rather than one 32-byte stride so
                    // every consumer of the (pos, normal) soup - the visibility
                    // samples above all - keeps its 6-float indexing.
                    buffers: &[
                        VertexBufferLayout {
                            array_stride: 24, // vec3<f32> pos + vec3<f32> normal = 6 * 4 bytes
                            step_mode: VertexStepMode::Vertex,
                            attributes: &vertex_buffer_layout(),
                        },
                        VertexBufferLayout {
                            array_stride: 8, // vec2<f32> uv
                            step_mode: VertexStepMode::Vertex,
                            attributes: &uv_buffer_layout(),
                        },
                    ],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &shader_module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(ColorTargetState {
                        format: target_format,
                        blend: Some(BlendState {
                            color: BlendComponent {
                                src_factor: BlendFactor::One,
                                dst_factor: BlendFactor::OneMinusSrcAlpha,
                                operation: BlendOperation::Add,
                            },
                            alpha: BlendComponent {
                                src_factor: BlendFactor::One,
                                dst_factor: BlendFactor::OneMinusSrcAlpha,
                                operation: BlendOperation::Add,
                            },
                        }),
                        write_mask: ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    // No backface culling: the OBJ winding order isn't guaranteed
                    // to match wgpu's default front-face. With the depth buffer
                    // below, occlusion is resolved per-fragment regardless of
                    // winding, so culling isn't needed for correctness.
                    cull_mode: None,
                    ..Default::default()
                },
                // Depth testing against egui's shared depth attachment (enabled
                // via eframe `depth_buffer: 32` → Depth32Float, cleared to 1.0
                // each frame). `perspective_infinite_rh` yields [0,1] depth with
                // near→0, so nearer fragments (smaller depth) win under `Less`.
                // egui's own UI draws with compare-Always so it's unaffected.
                depth_stencil: Some(DepthStencilState {
                    format: CONTROLLER_DEPTH_FORMAT,
                    depth_write_enabled: depth_write,
                    depth_compare,
                    stencil: StencilState::default(),
                    bias: DepthBiasState {
                        constant: bias_constant,
                        ..DepthBiasState::default()
                    },
                }),
                multisample: MultisampleState {
                    count: sample_count,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
                cache: None,
            })
        };

        let pipeline = build("controller_pipeline", true, CompareFunction::Less, 0);
        let xray = build("controller_pipeline_xray", false, CompareFunction::Greater, 0);
        // The restore pass draws with the SAME uniforms as the opaque pass, and
        // must reclaim exactly the pixels the opaque pass painted (same surface,
        // same depth). The opaque pass wrote that depth, so LessEqual lets the
        // part's own front face pass against its own values; the negative bias
        // (nearer) keeps it from losing to a ghost that won the Greater test.
        // No depth write: the depth buffer is left as the opaque pass set it.
        let restore = build("controller_pipeline_restore", false, CompareFunction::LessEqual, -2);
        // Translucent-material pass: depth-tested against the opaque parts but
        // never writing (parts are pre-sorted far → near by the caller).
        let translucent = build(
            "controller_pipeline_translucent",
            false,
            CompareFunction::LessEqual,
            0,
        );

        // Depth-only builder (no fragment stage) for the visibility queries.
        let build_depth = |label: &str, depth_write: bool, depth_compare: CompareFunction| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &shader_module,
                    entry_point: Some("vs_main"),
                    buffers: &[
                        VertexBufferLayout {
                            array_stride: 24,
                            step_mode: VertexStepMode::Vertex,
                            attributes: &vertex_buffer_layout(),
                        },
                        VertexBufferLayout {
                            array_stride: 8,
                            step_mode: VertexStepMode::Vertex,
                            attributes: &uv_buffer_layout(),
                        },
                    ],
                    compilation_options: Default::default(),
                },
                fragment: None,
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(DepthStencilState {
                    format: CONTROLLER_DEPTH_FORMAT,
                    depth_write_enabled: depth_write,
                    depth_compare,
                    stencil: StencilState::default(),
                    bias: DepthBiasState::default(),
                }),
                multisample: MultisampleState {
                    count: 1,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
                cache: None,
            })
        };
        // LessEqual (not Less): the prepass wrote this part's own depth, so its
        // visible front surface must still pass its own values.
        let vis_prepass = build_depth("c3d_vis_prepass", true, CompareFunction::Less);

        Self {
            pipeline,
            xray,
            restore,
            translucent,
            vis_prepass,
            bind_group_layout,
            sampler,
            white,
        }
    }
}

// ── Matte blit pipeline ───────────────────────────────────────────────────────

/// Fullscreen-triangle shader for the widget matte: samples the offscreen
/// controller render (premultiplied) and scales colour+alpha by the matte
/// factor — a true 2D fade of the finished image.
const BLIT_WGSL: &str = r#"
struct BlitUniforms {
    // x = matte alpha, y = contour glow strength, z = ring radius (uv);
    // rgb of the second vec4 = the glow's colour.
    alpha: vec4<f32>,
    glow: vec4<f32>,
};
@group(0) @binding(0) var t_src: texture_2d<f32>;
@group(0) @binding(1) var s_src: sampler;
@group(0) @binding(2) var<uniform> u: BlitUniforms;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VOut {
    // Fullscreen triangle: (0,0) (2,0) (0,2) in uv space.
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(t_src, s_src, in.uv, 0.0);
    let a = clamp(u.alpha.x, 0.0, 1.0);
    let g = clamp(u.alpha.y, 0.0, 1.0);
    if (g <= 0.0) { return c * a; }
    // The contour glow: the silhouette's alpha spread outward over a ring of
    // taps at two radii, minus the model's own pixels - a band of light that
    // fades away from the shape's edge and lands BEHIND the model (the model
    // pixels keep their own colour, the band only exists where they are not).
    var cov = 0.0;
    for (var i: i32 = 0; i < 12; i = i + 1) {
        let ang = f32(i) * 0.5236; // 2*pi/12
        let d = vec2<f32>(cos(ang), sin(ang)) * u.alpha.z;
        let s1 = textureSampleLevel(t_src, s_src, in.uv + d, 0.0).a;
        let s2 = textureSampleLevel(t_src, s_src, in.uv + d * 2.3, 0.0).a;
        cov = max(cov, s1 * 0.7 + s2 * 0.3);
    }
    let band = clamp(cov - c.a, 0.0, 1.0) * g;
    return c * a + vec4<f32>(u.glow.rgb, 1.0) * (band * a);
}
"#;

/// Pipeline that composites the offscreen controller render into the egui pass
/// at a matte alpha (the pinned widget's 2D fade). Depth is declared to match
/// the egui pass but never tested/written.
pub struct BlitPipeline {
    pub(crate) pipeline: RenderPipeline,
    pub(crate) bind_group_layout: BindGroupLayout,
    pub(crate) sampler: Sampler,
}

impl BlitPipeline {
    pub fn new(device: &Device, target_format: TextureFormat, sample_count: u32) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("c3d_blit"),
            source: ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("c3d_blit_bgl"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("c3d_blit_layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("c3d_blit_pipeline"),
            layout: Some(&layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(ColorTargetState {
                    format: target_format,
                    blend: Some(BlendState {
                        color: BlendComponent {
                            src_factor: BlendFactor::One,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                        alpha: BlendComponent {
                            src_factor: BlendFactor::One,
                            dst_factor: BlendFactor::OneMinusSrcAlpha,
                            operation: BlendOperation::Add,
                        },
                    }),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: CONTROLLER_DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: CompareFunction::Always,
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: sample_count,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("c3d_blit_sampler"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            bind_group_layout,
            sampler,
        }
    }
}

/// Vertex buffer attribute layout matching the WGSL vertex shader.
fn vertex_buffer_layout() -> [VertexAttribute; 2] {
    [
        VertexAttribute {
            format: VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0, // position
        },
        VertexAttribute {
            format: VertexFormat::Float32x3,
            offset: 12,
            shader_location: 1, // normal
        },
    ]
}

/// The second vertex buffer: the same corners' texture coordinates.
fn uv_buffer_layout() -> [VertexAttribute; 1] {
    [VertexAttribute {
        format: VertexFormat::Float32x2,
        offset: 0,
        shader_location: 2, // uv
    }]
}

// ── Per-part GPU buffers ──────────────────────────────────────────────────────

/// GPU-side buffers for a single controller part (one mesh). Each part carries
/// TWO uniform sets: the main draw and the x-ray ghost draw (active-but-occluded
/// inputs re-drawn through the shell with their own colour/alpha).
#[derive(Clone)]
pub struct PartBuffers {
    pub(crate) vertex_buf: Buffer,
    /// Texture coordinates for the same corners, as `vec2` per vertex.
    uv_buf: Buffer,
    pub(crate) vert_count: u32,
    uniform_buf: Arc<Buffer>,
    bind_group: BindGroup,
    xray_uniform_buf: Arc<Buffer>,
    xray_bind_group: BindGroup,
    /// The plane `uvs` were projected onto, as `Uniforms::decal`. Zero (no
    /// projection) when they came from the OBJ's unwrap. Whoever built the
    /// projection sets this; the frame loop copies it into every draw's uniforms,
    /// because a projected artwork has to be masked to the faces it belongs to.
    pub decal: [f32; 4],
}

impl PartBuffers {
    /// Create GPU buffers from interleaved vertex data.
    /// `vertices` must have length divisible by 6 (vec3 pos + vec3 normal per
    /// vertex); `uvs` is two floats per corner of it, and a part whose OBJ had
    /// none can pass an empty slice (it gets a centred UV). `texture` is this
    /// part's artwork, or `None` to bind the pipeline's blank.
    pub fn new(
        device: &Device,
        pipeline: &ControllerPipeline,
        vertices: &[f32],
        uvs: &[f32],
        texture: Option<&TextureView>,
        uniforms: &Uniforms,
    ) -> Self {
        assert_eq!(vertices.len() % 6, 0);
        let vert_count = (vertices.len() / 6) as u32;
        let texture = texture.unwrap_or(&pipeline.white);

        // Upload vertex data to GPU.
        let vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("controller_vertex_buffer"),
            contents: bytemuck::cast_slice(vertices),
            usage: BufferUsages::VERTEX,
        });

        // The UV buffer has to exist and be big enough even for a mesh the OBJ
        // gave no texture coordinates to, because every pipeline here declares
        // the second vertex buffer. All-zero UVs sample one texel of whatever is
        // bound, and such a part gets a detail strength of 0 besides.
        let uv_buf = if uvs.len() == vertices.len() / 3 {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("controller_uv_buffer"),
                contents: bytemuck::cast_slice(uvs),
                usage: BufferUsages::VERTEX,
            })
        } else {
            device.create_buffer(&BufferDescriptor {
                label: Some("controller_uv_buffer_zeros"),
                size: (vert_count * 8) as u64,
                usage: BufferUsages::VERTEX,
                mapped_at_creation: false,
            })
        };

        // Main + x-ray uniform buffers with matching bind groups.
        let mk = |label: &str| -> (Arc<Buffer>, BindGroup) {
            let buf = Arc::new(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: uniforms.as_bytes(),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            }));
            let bg = device.create_bind_group(&BindGroupDescriptor {
                label: Some(label),
                layout: &pipeline.bind_group_layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::TextureView(texture),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::Sampler(&pipeline.sampler),
                    },
                ],
            });
            (buf, bg)
        };
        let (uniform_buf, bind_group) = mk("controller_part_uniforms");
        let (xray_uniform_buf, xray_bind_group) = mk("controller_part_xray_uniforms");

        Self {
            vertex_buf,
            uv_buf,
            vert_count,
            uniform_buf,
            bind_group,
            xray_uniform_buf,
            xray_bind_group,
            // Carried, not uploaded: the caller's `uniforms` already say what the
            // first draw reads, and every later draw is built by the frame loop.
            decal: [0.0; 4],
        }
    }

    /// Update the uniform buffer with new transform/color data.
    pub fn update_uniforms(&self, queue: &Queue, uniforms: &Uniforms) {
        queue.write_buffer(&self.uniform_buf, 0, uniforms.as_bytes());
    }

    /// Update the x-ray-pass uniform buffer (ghost colour/alpha for this part).
    pub fn update_xray_uniforms(&self, queue: &Queue, uniforms: &Uniforms) {
        queue.write_buffer(&self.xray_uniform_buf, 0, uniforms.as_bytes());
    }

    /// Draw this part into the render pass.
    pub fn draw(&self, pass: &mut RenderPass<'_>) {
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
        pass.set_vertex_buffer(1, self.uv_buf.slice(..));
        pass.draw(0..self.vert_count, 0..1);
    }

    /// Draw this part with its x-ray uniforms (caller sets the xray pipeline).
    pub fn draw_xray(&self, pass: &mut RenderPass<'_>) {
        pass.set_bind_group(0, &self.xray_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
        pass.set_vertex_buffer(1, self.uv_buf.slice(..));
        pass.draw(0..self.vert_count, 0..1);
    }
}
