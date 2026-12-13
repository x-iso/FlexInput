//! The 3D viewer's WGSL must parse, validate, and agree byte-for-byte with the
//! Rust `Uniforms` struct that feeds it.
//!
//! Nothing at compile time or at run time checks that the two agree. The struct
//! is uploaded with `queue.write_buffer(.., uniforms.as_bytes())` and read as a
//! `@group(0) @binding(0) var<uniform>`, so a field added on one side only — or
//! a layout whose padding the other side doesn't have — leaves every field
//! after the divergence being read from the wrong offset: the model draws in
//! the wrong place, tinted with garbage, with no validation error. The Rust
//! struct carries a hand-written `_pad0` for exactly this reason, which is a
//! comment and two floats with no assertion behind them.
//!
//! The WGSL syntax check is the other half. The shader is `include_str!`'d, so
//! `cargo check` never compiles it; a typo fails at pipeline creation on the
//! first frame, which on the app's wgpu loss-recovery path reads as a device
//! reset rather than as a bad shader.
//!
//! Uses wgpu's `naga` re-export, available through wgpu-core, which the
//! DX12/Vulkan/Metal/GLES backend features this workspace enables pull in.

/// The WGSL source, exactly as the renderer embeds it.
const SHADER: &str = include_str!("../src/model/controller.wgsl");

/// Name of the uniform struct in the shader, matched against
/// `flexinput_ui::model::pipeline::Uniforms`.
const UNIFORM_TYPE: &str = "Uniforms";

/// The field names both sides must declare, in order — `Uniforms`'s fields
/// verbatim, `_pad0` included: the shader spells out its own padding so the
/// two structs read as the same list of members.
const FIELDS: &[&str] = &[
    "mvp",
    "model",
    "base_color",
    "glow_color",
    "glow",
    "global_alpha",
    "_pad0",
    "cam_pos",
    "center_radius",
    "fx",
    "fx2",
    "light",
    "light2",
    "mat",
    "mark_tint",
    "decal",
];

fn parse() -> wgpu::naga::Module {
    wgpu::naga::front::wgsl::parse_str(SHADER)
        .expect("the controller shader parses as WGSL")
}

/// Members of the shader's uniform struct as `(name, offset, size)`, plus the
/// struct's total size.
///
/// naga's WGSL front-end applies the spec's standard memory layout (§4.3.7)
/// when it builds the struct, so `offset` is the byte the field really sits at
/// in the buffer wgpu creates, and `span` the struct's size. The shader writes
/// no `@offset` annotations, so this is the layout the Rust `repr(C)` struct
/// must reproduce exactly.
fn uniform_layout(module: &wgpu::naga::Module) -> (Vec<(String, usize, usize)>, usize) {
    let mut layouter = wgpu::naga::proc::Layouter::default();
    let no_constants = wgpu::naga::Arena::new();
    let no_overrides = wgpu::naga::Arena::new();
    let no_globals = wgpu::naga::Arena::new();
    layouter
        .update(wgpu::naga::proc::GlobalCtx {
            types: &module.types,
            constants: &no_constants,
            overrides: &no_overrides,
            global_expressions: &no_globals,
        })
        .expect("the shader's types are layable");

    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some(UNIFORM_TYPE))
        .expect("`Uniforms` is declared in the shader");
    let wgpu::naga::TypeInner::Struct { ref members, span } = ty.inner else {
        panic!("`{UNIFORM_TYPE}` is a struct");
    };

    let out = members
        .iter()
        .map(|m| {
            let size = layouter[m.ty].size as usize;
            (m.name.clone().unwrap_or_default(), m.offset as usize, size)
        })
        .collect();
    (out, span as usize)
}

#[test]
fn the_shader_parses_and_validates() {
    let module = parse();
    let mut validator = wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .expect("the controller shader validates");
}

#[test]
fn the_shader_declares_the_uniform_binding_the_buffers_write() {
    let module = parse();
    let var = module
        .global_variables
        .iter()
        .find(|(_, v)| v.space == wgpu::naga::AddressSpace::Uniform)
        .expect("the shader declares a uniform");
    assert_eq!(
        var.1.name.as_deref(),
        Some("uniforms"),
        "the renderer's bind group layout binds a buffer named `uniforms`"
    );
    assert_eq!(
        module
            .global_variables
            .iter()
            .filter(|(_, v)| v.space == wgpu::naga::AddressSpace::Uniform)
            .count(),
        1,
        "one uniform per bind group: every pipeline binds a single buffer"
    );
}

/// The size of the shader's uniform struct, from WGSL's own layout rules
/// (naga implements §4.3.7), compared against the Rust struct's.
#[test]
fn the_rust_uniforms_struct_is_the_shader_structs_size() {
    let module = parse();
    let (members, span) = uniform_layout(&module);

    // Measured, not written down: `Uniforms` is `repr(C)` + `bytemuck::Pod`, so
    // the struct's own size is the number of bytes `as_bytes()` writes.
    let rust_size = std::mem::size_of::<flexinput_ui::model::pipeline::Uniforms>();
    assert_eq!(
        rust_size,
        flexinput_ui::model::pipeline::Uniforms::SIZE,
        "`Uniforms::SIZE` (the documented layout) must track the struct itself"
    );
    // The binding is `as_entire_binding`, so a Rust struct smaller than the
    // shader's reads past its end, and a larger one only works because wgpu's
    // 256-byte minBindingSize rounding hides it — until a field lands in the
    // gap and starts reading zeros.
    assert_eq!(
        rust_size, span,
        "the Rust `Uniforms` is {rust_size} B, the WGSL `{UNIFORM_TYPE}` is {span} B"
    );
    assert!(!members.is_empty());
}

/// Field names and offsets, in order. The offsets are what must match for the
/// draw to be correct; the names are what make a divergence legible.
#[test]
fn the_uniform_fields_match_by_name_and_offset() {
    let module = parse();
    let (members, _span) = uniform_layout(&module);
    let names: Vec<&str> = members.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(
        names, FIELDS,
        "the shader and `Uniforms` must declare the same fields in the same order"
    );

    // Rust offsets of the same fields, from the compiler's own layout.
    use std::mem::offset_of;
    type U = flexinput_ui::model::pipeline::Uniforms;
    let rust_offsets: [(usize, &str); 16] = [
        (offset_of!(U, mvp), "mvp"),
        (offset_of!(U, model), "model"),
        (offset_of!(U, base_color), "base_color"),
        (offset_of!(U, glow_color), "glow_color"),
        (offset_of!(U, glow), "glow"),
        (offset_of!(U, global_alpha), "global_alpha"),
        (offset_of!(U, _pad0), "_pad0"),
        (offset_of!(U, cam_pos), "cam_pos"),
        (offset_of!(U, center_radius), "center_radius"),
        (offset_of!(U, fx), "fx"),
        (offset_of!(U, fx2), "fx2"),
        (offset_of!(U, light), "light"),
        (offset_of!(U, light2), "light2"),
        (offset_of!(U, mat), "mat"),
        (offset_of!(U, mark_tint), "mark_tint"),
        (offset_of!(U, decal), "decal"),
    ];

    for (name, shader_off, size) in &members {
        let Some((rust_off, _)) = rust_offsets.iter().find(|(_, n)| *n == name) else {
            panic!("`{name}` is in the shader struct but not in `Uniforms`");
        };
        assert_eq!(
            *shader_off, *rust_off,
            "`{name}` sits at byte {shader_off} in the shader, {rust_off} in Rust"
        );
        assert!(*size > 0, "`{name}` has no size");
    }
}

/// The pipelines name their entry points by string (`vs_main` / `fs_main`). A
/// rename parses fine and fails at pipeline creation.
#[test]
fn the_entry_points_the_pipelines_name_exist() {
    let module = parse();
    let names: Vec<&str> = module
        .entry_points
        .iter()
        .map(|ep| ep.name.as_str())
        .collect();
    assert!(
        names.contains(&"vs_main"),
        "vertex entry `vs_main` missing: {names:?}"
    );
    assert!(
        names.contains(&"fs_main"),
        "fragment entry `fs_main` missing: {names:?}"
    );
}

/// The shader's texture and sampler have to sit at the bindings the bind group
/// is built with (uniform 0, texture 1, sampler 2), and every part binds all
/// three - one with no artwork gets the 1x1 white. A binding moved on one side
/// only is a validation error at the first draw of every frame.
#[test]
fn the_detail_texture_sits_where_the_bind_group_puts_it() {
    let module = parse();
    let mut bound: Vec<(u32, String)> = module
        .global_variables
        .iter()
        // Sampled images and samplers live in naga's `Handle` space, not
        // `Function` (which is for local variables) or `Uniform`.
        .filter(|(_, v)| v.space == wgpu::naga::AddressSpace::Handle)
        .flat_map(|(_, v)| {
            let br = v.binding.as_ref()?;
            let kind = match module.types[v.ty].inner {
                wgpu::naga::TypeInner::Image { .. } => "texture",
                wgpu::naga::TypeInner::Sampler { .. } => "sampler",
                _ => return None,
            };
            Some((br.binding, format!("{}:{kind}", br.group)))
        })
        .collect();
    bound.sort();
    assert_eq!(
        bound,
        vec![
            (1, "0:texture".to_string()),
            (2, "0:sampler".to_string()),
        ],
        "the detail texture is binding 1 and the sampler binding 2 of group 0, \
         which is what the part bind groups are built with"
    );
}

/// The ghost outline and hatch are all in the fragment stage, and both read
/// things the vertex stage has to hand them. Naga's validator checks the types;
/// this checks the source, so removing an input fails with a message that names
/// the effect it breaks.
#[test]
fn the_ghost_effects_have_their_inputs() {
    // The hatch measures its own period on screen with fwidth(frag_pos.xy),
    // which needs the built-in position interpolated into the fragment stage.
    assert!(
        SHADER.contains("@builtin(position) frag_pos"),
        "the ghost hatch's antialiasing reads fwidth() of frag_pos"
    );
    assert!(SHADER.contains("fwidth("), "the ghost hatch is antialiased");
    assert!(SHADER.contains("uniforms.fx"), "the ghost styling is uniform-driven, not a second pipeline");
    // The x-ray pipeline draws with `Greater`, so the ghost's own depth bias
    // lives in the pipeline (pipeline.rs), not the shader — the shader must not
    // write gl_Position.z.
    assert!(
        !SHADER.contains("frag_pos.z ="),
        "the ghost pass is a depth-compare pipeline; biasing depth in the shader would move the ghost off the shell"
    );
}

/// `XrayStyle::Solid` must leave the fragment stage on its stock path, so the
/// default look of an existing patch is unchanged.
#[test]
fn the_stock_style_leaves_the_shader_alone() {
    use flexinput_ui::model::XrayStyle as S;
    assert_eq!(S::Solid.outline(), 0.0);
    assert_eq!(S::Solid.hatch(), 0.0);
    // Both effects are gated on `> 0.0` in the shader, so a zero in both slots
    // is what "stock" means; the styles must be the only source of a non-zero.
    assert_eq!(S::Outline.hatch(), 0.0, "outline alone must not hatch");
    assert_eq!(S::OutlineHatch.outline(), 1.0);
    // The param index is what lands in a saved patch: stable, and every entry
    // of ALL must round-trip through it.
    for (i, s) in S::ALL.iter().enumerate() {
        assert_eq!(s.param(), i as f64, "`ALL` order must match the param index");
    }
}
