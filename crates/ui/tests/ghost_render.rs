//! The 3D viewer's ghost styling, drawn on a real GPU.
//!
//! `shader_layout.rs` proves the WGSL and the Rust `Uniforms` agree on paper.
//! It cannot prove the fragment stage does what the outline effect is for,
//! because the failures that matter are runtime ones: a bind group whose buffer
//! is smaller than the pipeline's uniform, `fx` read at the wrong offset, a
//! style that kills the ghost entirely. Each lands as a validation error on the
//! viewer's first frame, or as a picture where every ghost is invisible — and
//! `cargo check` sees neither, because it never compiles an `include_str!`'d
//! shader.
//!
//! So this draws with the production pipeline and the production per-part
//! buffers (`ControllerPipeline` + `PartBuffers` — the code the renderer uses,
//! with two quads standing in for a mesh) and reads the pixels back:
//!
//! * `fx = 0` draws the ghost solid: the stock look, unchanged.
//! * An outline strength keeps the **edge-on** surface at full alpha and drops
//!   the **front-facing** interior. That is the mechanism the effect exists for:
//!   a ghost that is a contour, so two of them that overlap stay two shapes.
//! * A hatch strength modulates the fill in a screen-space stripe, and the drift
//!   phase reaches that stripe.
//! * The class hue arrives at the colour stage, so the fields before `fx` are
//!   not shifted by the field added after them.
//!
//! Ignored by default — these need a real adapter, following
//! `tests/occlusion_query.rs`. Run explicitly:
//!
//! ```text
//! cargo test -p flexinput-ui --test ghost_render -- --ignored --nocapture
//! ```

use flexinput_ui::model::pipeline::{CONTROLLER_DEPTH_FORMAT, ControllerPipeline, PartBuffers, Uniforms};

const RES: u32 = 256;
/// Linear 8-bit target, so the readback is the shader's own numbers with no
/// transfer-function round trip.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The ghost's alpha as the renderer builds it: `0.9 * xg` at full highlight.
const GHOST_A: f32 = 0.9;
/// A 45° hatch of this period, for the stripe tests.
const FREQ: f32 = 8.0;

/// The front quad's half-extent in NDC: covers pixels 64..192.
const QUAD_H: f32 = 0.5;
/// The quad's z. With the identity `mvp`, NDC z = world z, and wgpu's depth
/// range is `[0, 1]`: a negative z is CLIPPED, so both surfaces sit above zero
/// and the strip is the nearer one for the `Less` compare.
const QUAD_Z: f32 = 0.5;
/// The edge-on strip's NDC x and half-width (≈2.5 px each side).
const STRIP_X: f32 = 0.3;
const STRIP_W: f32 = 0.02;
/// The strip's z, nearer the camera than the quad and, with the ±0.1 spread
/// below, wholly inside `[0, 1]`.
const STRIP_Z: f32 = 0.25;
/// The strip's NDC y half-extent, deliberately taller than the quad's 0.5, so
/// a row exists where the strip is the only thing drawing.
const STRIP_HY: f32 = 0.9;

/// Where the strip lands in framebuffer pixels: NDC x 0.3 → 166 (it spans
/// 0.28..0.32 → pixels 164..168).
const STRIP_PX: u32 = 166;
/// A row where ONLY the strip draws: the quad spans NDC y -0.5..0.5 (pixels
/// 64..192) and the strip spans -0.9..0.9 (pixels 13..235), so row 30 — NDC y
/// ≈ 0.77 — is inside the strip and outside the quad.
///
/// Sampling the strip at its middle would measure a ghost blended OVER the quad
/// behind it, whose alpha is `0.9 + 0.9·0.1 = 0.99` — correct behaviour, but not
/// the single-fragment number the assertions want.
const STRIP_ROW: u32 = 30;
/// The quad's centre pixel (interior, rim 0).
const CENTER: (u32, u32) = (128, 128);
/// x range inside the quad, inset off its antialiased edges.
const SPAN: (u32, u32) = (72, 184);

fn identify() -> [[f32; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// A quad in the XY plane at z = 0 with normal +Z. From a camera on +Z it faces
/// the camera head on: `facing` is 1, `rim` is 0, so an outline style drops it
/// to the shader's floor.
fn front_quad() -> Vec<f32> {
    quad(
        [
            [-QUAD_H, -QUAD_H, QUAD_Z],
            [QUAD_H, -QUAD_H, QUAD_Z],
            [QUAD_H, QUAD_H, QUAD_Z],
            [-QUAD_H, QUAD_H, QUAD_Z],
        ],
        [0.0, 0.0, 1.0],
    )
}

/// A narrow strip in the YZ plane, normal +X — seen edge-on, so `facing` ≈ 0.1
/// and `rim` ≈ 0.81, which an outline style keeps at full strength. That is the
/// silhouette the effect is meant to preserve.
fn edge_quad() -> Vec<f32> {
    quad(
        [
            [STRIP_X - STRIP_W, -STRIP_HY, STRIP_Z - 0.1],
            [STRIP_X + STRIP_W, -STRIP_HY, STRIP_Z - 0.1],
            [STRIP_X + STRIP_W, STRIP_HY, STRIP_Z + 0.1],
            [STRIP_X - STRIP_W, STRIP_HY, STRIP_Z + 0.1],
        ],
        [1.0, 0.0, 0.0],
    )
}

fn quad(p: [[f32; 3]; 4], n: [f32; 3]) -> Vec<f32> {
    let mut v = Vec::new();
    for tri in [[0, 1, 2], [0, 2, 3]] {
        for i in tri {
            v.extend_from_slice(&p[i]);
            v.extend_from_slice(&n);
        }
    }
    v
}

/// Uniforms as the renderer's ghost branch builds them, `fx`/`fx2` set by the
/// caller. The camera is at +Z, where the front quad's `facing` is 1.
fn ghost_uniforms(tint: [f32; 3], fx: [f32; 4], fx2: [f32; 4]) -> Uniforms {
    Uniforms {
        // Identity, so NDC x/y are the vertex x/y and the pixel arithmetic above
        // is readable.
        mvp: identify(),
        model: identify(),
        base_color: [tint[0], tint[1], tint[2], GHOST_A],
        glow_color: [tint[0], tint[1], tint[2], 1.0],
        glow: 0.85,
        global_alpha: 1.0,
        _pad0: [0.0; 2],
        cam_pos: [0.0, 0.0, 2.0, 1.0],
        center_radius: [0.0, 0.0, 0.0, 1.0],
        fx,
        fx2,
        // A ghost is emissive through the shell, so the light and the material
        // are present but switched off: `mat.w` 0 is what keeps the specular and
        // the artwork out of the ghost pass, exactly as the renderer sets it.
        light: [0.4, 0.8, 0.45, 1.0],
        light2: [0.35, 0.0, 0.0, 0.0],
        mat: [0.0; 4],
        mark_tint: [0.0; 4],
        // No projected artwork in the ghost pass, so no plane to mask by.
        decal: [0.0; 4],
    }
}

/// One frame: draw both quads with the production pipeline at `fx`/`fx2`,
/// returning the target as RGBA8 row-major. `None` = no adapter on this machine.
fn render(fx: [f32; 4], fx2: [f32; 4], tint: [f32; 3]) -> Option<Vec<u8>> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }))
    .ok()?;
    println!("  adapter: {}", adapter.get_info().name);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;

    // The production pipelines and per-part buffers, both seeded from the same
    // uniform value: a Rust struct that outgrew the buffer would show up here
    // as an `fx` the shader never sees.
    let pipeline = ControllerPipeline::new(&device, &queue, FORMAT, 1);
    let u = ghost_uniforms(tint, fx, fx2);
    let front = PartBuffers::new(&device, &pipeline, &front_quad(), &[], None, &u);
    let edge = PartBuffers::new(&device, &pipeline, &edge_quad(), &[], None, &u);
    front.update_uniforms(&queue, &u);
    edge.update_uniforms(&queue, &u);

    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gr_color"),
        size: wgpu::Extent3d { width: RES, height: RES, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = color.create_view(&Default::default());
    // Depth at the format the app's own pass uses, cleared to 1.0 per frame.
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gr_depth"),
        size: wgpu::Extent3d { width: RES, height: RES, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CONTROLLER_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth.create_view(&Default::default());

    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gr_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Transparent black, NOT `Color::BLACK` — that constant
                    // carries alpha 1.0, and blending a premultiplied fragment
                    // over an opaque black clear leaves the alpha channel pinned
                    // at 1 everywhere.
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipeline.pipeline);
        front.draw(&mut pass);
        edge.draw(&mut pass);
    }
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("gr_staging"),
        size: (RES * RES * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(RES * 4),
                rows_per_image: Some(RES),
            },
        },
        wgpu::Extent3d { width: RES, height: RES, depth_or_array_layers: 1 },
    );
    queue.submit(Some(enc.finish()));

    let (tx, rx) = std::sync::mpsc::channel();
    staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll");
    rx.recv().expect("map callback").expect("buffer map");
    let out = staging.slice(..).get_mapped_range().to_vec();
    staging.unmap();
    Some(out)
}

/// `(r, g, b, a)` at a pixel, 0..1.
fn px(img: &[u8], x: u32, y: u32) -> [f32; 4] {
    let i = ((y * RES + x) * 4) as usize;
    [
        img[i] as f32 / 255.0,
        img[i + 1] as f32 / 255.0,
        img[i + 2] as f32 / 255.0,
        img[i + 3] as f32 / 255.0,
    ]
}

/// Alpha across the quad, along the row through its centre.
fn row(img: &[u8]) -> Vec<f32> {
    (SPAN.0..SPAN.1).map(|x| px(img, x, CENTER.1)[3]).collect()
}

#[test]
#[ignore]
fn fx_zero_draws_the_ghost_solid() {
    let Some(img) = render([0.0; 4], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    // Blended premultiplied over a transparent clear, so the alpha read back IS
    // the fragment's alpha. A solid ghost is at full alpha everywhere, and this
    // is the assertion that the stock path is the old path.
    for (x, y, what) in [
        (CENTER.0, CENTER.1, "front-facing interior"),
        (STRIP_PX, STRIP_ROW, "edge-on silhouette"),
    ] {
        let p = px(&img, x, y);
        assert!(
            (p[3] - GHOST_A).abs() < 0.03,
            "{what} at ({x},{y}) has alpha {}, expected the solid ghost's {GHOST_A}: {p:?}",
            p[3]
        );
        assert!(p[0] > 0.5 && p[1] < 0.2, "{what} lost the tint: {p:?}");
    }
}

/// The field as an ASCII alpha map: `#` over 0.95, `+` over 0.5, `.` over 0.05.
/// Not an assertion — a dump for when a sample point stops landing where the
/// constants above say it does, which is what these tests' first drafts got
/// wrong (the strip's y band equalled the quad's, so `STRIP_ROW` hit nothing).
#[test]
#[ignore]
fn dump_the_alpha_field() {
    let Some(img) = render([0.0; 4], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    for y in (0..RES).step_by(16) {
        let line: String = (0..RES)
            .step_by(4)
            .map(|x| {
                let a = px(&img, x, y)[3];
                if a > 0.95 { '#' } else if a > 0.5 { '+' } else if a > 0.05 { '.' } else { ' ' }
            })
            .collect();
        println!("y={y:3} |{line}|");
    }
}

#[test]
#[ignore]
fn outline_keeps_the_silhouette_and_drops_the_interior() {
    let Some(img) = render([1.0, 0.0, 0.0, FREQ], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    let c = px(&img, CENTER.0, CENTER.1);
    let s = px(&img, STRIP_PX, STRIP_PX);
    // The front-facing surface has rim 0, so an outline keeps only the 0.12
    // floor the shader sets; the edge-on strip has rim ≈ 0.81 and stays whole.
    assert!(
        c[3] < 0.20,
        "the front-facing interior should recede to the outline floor, alpha {}",
        c[3]
    );
    assert!(
        (s[3] - GHOST_A).abs() < 0.03,
        "the silhouette must keep the ghost's full alpha, got {s:?}"
    );
    assert!(
        s[3] - c[3] > 0.6,
        "the contour is the whole effect: silhouette {} vs interior {}",
        s[3],
        c[3]
    );
}

#[test]
#[ignore]
fn hatch_stripes_the_fill() {
    let Some(img) = render([0.0, 1.0, 0.0, FREQ], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    // A 45° stripe crosses the quad, so along a row the alpha must rise and
    // fall. A ghost that ignored `fx.y` would be flat at {GHOST_A}.
    let alphas = row(&img);
    let lo = alphas.iter().cloned().fold(f32::INFINITY, f32::min);
    let hi = alphas.iter().cloned().fold(0.0f32, f32::max);
    assert!(
        hi > 0.85,
        "the dash's bright part must reach the full ghost alpha, got {hi}"
    );
    assert!(
        lo < 0.5,
        "the dash's dark part must fall, got {lo} (a solid ghost is {GHOST_A})"
    );
    assert!(hi - lo > 0.3, "the stripe must modulate the fill: {lo} .. {hi}");
}

#[test]
#[ignore]
fn a_drift_phase_moves_the_stripe() {
    // The drift is what tells two overlapping ghosts of the same spacing apart,
    // so the phase has to reach the pattern at all.
    let Some(a) = render([0.0, 1.0, 0.0, FREQ], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    // Half a period = π of the shader's phase slot.
    let Some(b) = render([0.0, 1.0, std::f32::consts::PI, FREQ], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    let ra = row(&a);
    let rb = row(&b);
    let d: f32 = ra.iter().zip(&rb).map(|(x, y)| (x - y).abs()).sum::<f32>()
        / ra.len() as f32;
    assert!(
        d > 0.05,
        "a half-period drift changed the ghost by an average of {d:.3} — the \
         phase is not reaching the shader"
    );
}

#[test]
#[ignore]
fn the_class_hue_arrives() {
    // A trigger's ghost and a bumper's are the same shape through the same code
    // path; only the colours differ. Those sit BEFORE `fx` in the struct, so
    // this is also the check that adding a field after them did not shift what
    // the pipeline reads — a shifted read shows up here as the wrong colour, and
    // in the app as a white or garbage ghost.
    let Some(red) = render([1.0, 0.0, 0.0, FREQ], [0.0; 4], [1.0, 0.1, 0.1]) else {
        println!("  no adapter — skipped");
        return;
    };
    let Some(blue) = render([1.0, 0.0, 0.0, FREQ], [0.0; 4], [0.1, 0.1, 1.0]) else {
        println!("  no adapter — skipped");
        return;
    };
    let r = px(&red, STRIP_PX, STRIP_PX);
    let b = px(&blue, STRIP_PX, STRIP_PX);
    assert!(r[0] > 0.5 && r[2] < 0.2, "a red tint came out {r:?}");
    assert!(b[2] > 0.5 && b[0] < 0.2, "a blue tint came out {b:?}");
    assert!(
        (r[0] - b[0]).abs() > 0.4 && (r[2] - b[2]).abs() > 0.4,
        "the two classes must read apart: {r:?} vs {b:?}"
    );
}

/// The pronounced contour (`fx2.x`): an ADDITIVE ring that brightens only where
/// the surface turns edge-on, leaving the front-facing fill untouched and the
/// alpha alone — a fill ghost keeps its body and its shape, and gets a glowing
/// edge. Isolating it from the shader's built-in rim glow means comparing the
/// SAME pixel with `fx2` off and on.
#[test]
#[ignore]
fn the_contour_brightens_the_edge_and_not_the_fill() {
    // A DIM, unsaturated tint: the strip's base rim glow saturates a bright
    // channel to 1.0 in the 8-bit target, and an additive ring cannot brighten a
    // channel that is already maxed (the clip is the shader's own behaviour at a
    // strong contour). Green is the mid channel here, and the mid channel of the
    // base is what the ring's brightening is measured on.
    let tint = [0.15, 0.30, 0.25];
    let Some(off) = render([0.0; 4], [0.0; 4], tint) else {
        println!("  no adapter — skipped");
        return;
    };
    let Some(on) = render([0.0; 4], [1.0, 0.0, 0.0, 0.0], tint) else {
        println!("  no adapter — skipped");
        return;
    };
    let strip_off = px(&off, STRIP_PX, STRIP_ROW);
    let strip_on = px(&on, STRIP_PX, STRIP_ROW);
    let fill_off = px(&off, CENTER.0, CENTER.1);
    let fill_on = px(&on, CENTER.0, CENTER.1);
    // The strip sits out on the silhouette (rim ≈ 0.81), where the contour's
    // broad band is at full strength and its tight core is rim³. That has to be
    // a clear step, not a nudge: the first cut of this effect squared `rim` once
    // and the ring vanished on a filled ghost, which is exactly what the fill +
    // contour style is for. Require a brightening a user would call visible.
    assert!(
        strip_on[1] - strip_off[1] > 0.20,
        "the contour must BRIGHTEN the edge-on strip hard, not just move it: \
         {strip_off:?} → {strip_on:?}"
    );
    // The front-facing fill (rim 0) must be untouched, and the alpha everywhere
    // too — a contour that eats the fill is the `outline` style, not this one.
    assert!(
        (fill_on[1] - fill_off[1]).abs() < 0.03,
        "the contour must not touch the fill: {fill_off:?} → {fill_on:?}"
    );
    for (a, b, what) in [
        (strip_off[3], strip_on[3], "strip"),
        (fill_off[3], fill_on[3], "fill"),
    ] {
        assert!(
            (a - b).abs() < 0.02,
            "the contour is colour only; {what}'s alpha went {a} → {b}"
        );
    }
}
