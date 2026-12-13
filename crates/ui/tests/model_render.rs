//! What the 3D viewer's shading and artwork actually look like, on a real mesh.
//!
//! `ghost_render.rs` proves the x-ray pass's arithmetic from pixels; this proves
//! the other half — that a mark cut from an SVG lands where a button's UV puts
//! it, that a light the user moves lands where it should, and that gloss adds a
//! sheen that matte does not. Each is a judgement about an image, so the test
//! writes one out (`--ignored --nocapture` prints where) and checks the numbers
//! that any of them being wrong would break: artwork that never appears, a light
//! that leaves the picture alone, a gloss that adds nothing.
//!
//! The angles here are the viewer's, in the viewer's frame: elevation is off the
//! pad's own UP axis (90 = straight overhead), azimuth 0 is toward the camera,
//! and the camera sits at the default 25° pitch. Which is why the light and
//! gloss checks use the top SHELL rather than a button: a face button is a flat
//! cap and a short band, so a lamp has to be somewhere between the two normals
//! before anything lights at all, and the mirror direction for a highlight
//! exists on a button only at one exact angle. The shell is a broad curved
//! surface, so "overhead lights the top", "from behind lights nothing" and "a
//! gloss sheen sweeps a band" are all true over a real area of it.
//!
//! Ignored like the other GPU tests: it needs an adapter, and it writes a file.
//!
//! ```text
//! cargo test -p flexinput-ui --test model_render -- --ignored --nocapture
//! ```

use flexinput_ui::model::pipeline::{
    CONTROLLER_DEPTH_FORMAT, ControllerPipeline, PartBuffers, Uniforms,
};
use flexinput_ui::model::texture;
use glam::{Mat4, Vec3};

/// A whole multiple of 64, because a readback row must be a multiple of 256
/// bytes and a pixel is four of them.
const SIDE: u32 = 256;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A real bundled part's mesh, plus the framing that fills the frame with it.
/// The same bounding-sphere camera the viewer builds, at its default pitch.
struct Mesh {
    verts: Vec<f32>,
    uvs: Vec<f32>,
    mvp: [[f32; 4]; 4],
    center_radius: [f32; 4],
    cam: [f32; 4],
}

fn dualsense_part(part: &str) -> Mesh {
    let text = std::fs::read_to_string(format!(
        "{}/../../app/assets/models/DualSense/{part}.obj",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("the bundled DualSense's part");
    let mesh = flexinput_ui::model::parse_obj(&text).expect("the bundled part parses");
    assert!(!mesh.uvs.is_empty(), "{part}: the bundled OBJ carries no UVs to print on");

    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for v in mesh.vertices.chunks_exact(6) {
        let p = Vec3::new(v[0], v[1], v[2]);
        min = min.min(p);
        max = max.max(p);
    }
    let center = (min + max) * 0.5;
    let radius = (max - min).length() * 0.5;
    let fov = 45f32.to_radians();
    let dist = radius / (fov * 0.5).sin() * 1.4;
    let pitch = 25f32.to_radians();
    let cam = center + Vec3::new(0.0, dist * pitch.sin(), dist * pitch.cos());
    let view_proj = Mat4::perspective_infinite_rh(fov, 1.0, (dist - radius).max(0.01))
        * Mat4::look_at_rh(cam, center, Vec3::Y);
    Mesh {
        verts: mesh.vertices,
        uvs: mesh.uvs,
        mvp: view_proj.to_cols_array_2d(),
        center_radius: [center.x, center.y, center.z, radius],
        cam: [cam.x, cam.y, cam.z, 1.0],
    }
}

impl Mesh {
    /// The same mesh framed from another angle: azimuth and elevation in degrees
    /// off the pad's own up axis, the way `the_whole_pad_printed` aims it.
    ///
    /// Parts do not all face the way the pad does — a Steam Controller's rear
    /// paddles point out and down, a button's underside points away from its
    /// face — so checking where a mark landed (or that it stayed off the far
    /// side) means pointing the camera at the face in question.
    fn aimed(&self, az: f32, el: f32) -> Mesh {
        let [cx, cy, cz, radius] = self.center_radius;
        let center = Vec3::new(cx, cy, cz);
        let fov = 45f32.to_radians();
        let dist = radius / (fov * 0.5).sin() * 1.4;
        // Kept off the poles: the up vector has to stay off the view axis, the
        // same way the viewer clamps its pitch.
        let (az, el) = (az.to_radians(), el.to_radians());
        let cam = center + dist * Vec3::new(az.sin() * el.cos(), el.sin(), az.cos() * el.cos());
        let view_proj = Mat4::perspective_infinite_rh(fov, 1.0, (dist - radius).max(0.01))
            * Mat4::look_at_rh(cam, center, Vec3::Y);
        Mesh {
            verts: self.verts.clone(),
            uvs: self.uvs.clone(),
            mvp: view_proj.to_cols_array_2d(),
            center_radius: self.center_radius,
            cam: [cam.x, cam.y, cam.z, 1.0],
        }
    }
}

/// How a part is drawn in one tile: its plastic, its light and its finish.
struct Look {
    base: [f32; 4],
    /// Azimuth and elevation in degrees, and the light's power.
    az: f32,
    el: f32,
    power: f32,
    ambient: f32,
    gloss: f32,
    polish: f32,
    /// The part's artwork: which mark to print it with, or none.
    glyph: Option<&'static [u8]>,
    detail: f32,
    /// The ink a printed mark is laid down in (rgb, and a flag: 0 = a tone of the
    /// part). Mirrors `Uniforms::mark_tint`.
    mark_col: [f32; 4],
    /// The highlight/emissive the frame loop hands a part — for the LED strip, the
    /// device's own lightbar colour. Mirrors `Uniforms::glow`/`glow_color`.
    glow: f32,
    glow_col: [f32; 4],
}

impl Look {
    /// The stock picture: the light the shader used to hardcode, flat shading,
    /// no artwork.
    fn stock(base: [f32; 4]) -> Self {
        Self {
            base,
            az: 41.6,
            el: 53.1,
            power: 1.0,
            ambient: 0.35,
            gloss: 0.0,
            polish: 0.45,
            glyph: None,
            detail: 0.0,
            mark_col: [0.0; 4],
            glow: 0.0,
            glow_col: [0.0; 4],
        }
    }

    fn light(&self) -> [f32; 4] {
        let (az, el) = (self.az.to_radians(), self.el.to_radians());
        [el.cos() * az.sin(), el.sin(), el.cos() * az.cos(), self.power]
    }
}

/// One drawing, returned as RGBA8 row-major. `None` = no adapter on this machine.
fn render(m: &Mesh, look: &Look) -> Option<(u32, u32, Vec<u8>)> {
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

    let pipeline = ControllerPipeline::new(&device, &queue, FORMAT, 1);

    // The artwork through the renderer's own path: cut the mark from its vector,
    // build the mip chain, upload.
    let art = look
        .glyph
        .and_then(|svg| {
            let (w, h, rgba) = texture::raster_mark(svg, 256)?;
            texture::upload(&device, &queue, "mr_art", &rgba, w, h)
        });

    // A printed mark rides the same projection the live viewer gives it, and the
    // plane that projection was made along travels with it (`Uniforms::decal`).
    let decal;
    let projected = look.glyph.is_some();
    let uvs = if projected {
        decal = texture::decal_uvs(&m.verts, 0.06);
        &decal[..]
    } else {
        &m.uvs[..]
    };
    let u = Uniforms {
        mvp: m.mvp,
        model: Mat4::IDENTITY.to_cols_array_2d(),
        base_color: look.base,
        glow_color: look.glow_col,
        glow: look.glow,
        global_alpha: 1.0,
        _pad0: [0.0; 2],
        cam_pos: m.cam,
        center_radius: m.center_radius,
        fx: [0.0; 4],
        fx2: [0.0; 4],
        light: look.light(),
        light2: [look.ambient, look.gloss, 0.0, 0.0],
        // Print mode (z = 1): the mark's shape inked in a tone of the plastic.
        mat: [look.polish, look.detail, 1.0, 1.0],
        mark_tint: look.mark_col,
        decal: if projected {
            texture::decal_plane(&m.verts)
        } else {
            [0.0; 4]
        },
    };
    let parts = PartBuffers::new(
        &device,
        &pipeline,
        &m.verts,
        uvs,
        art.as_ref().map(|a| a.view()),
        &u,
    );
    parts.update_uniforms(&queue, &u);

    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mr_color"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mr_depth"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CONTROLLER_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mr_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color.create_view(&Default::default()),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    // Transparent black, not `Color::TRANSPARENT`... either way,
                    // but NOT `Color::BLACK`, whose alpha 1.0 would pin the
                    // channel at 1 everywhere and hide what the blend did.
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
                view: &depth.create_view(&Default::default()),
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
        parts.draw(&mut pass);
    }

    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mr_staging"),
        size: (SIDE * SIDE * 4) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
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
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: Some(SIDE),
            },
        },
        wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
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
    // A picture of every tile this draws, for the eye to check: the numeric
    // assertions say the mark is there and steady, but only a look at the image
    // says whether it reads as a mark rather than as noise.
    if look.glyph.is_some() {
        let mut pm = tiny_skia::Pixmap::new(SIDE, SIDE).expect("a pixmap");
        for (o, px) in pm.pixels_mut().iter_mut().zip(out.chunks_exact(4)) {
            *o = tiny_skia::PremultipliedColorU8::from_rgba(px[0], px[1], px[2], px[3]).unwrap();
        }
        let dbg = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mr_mark_debug.png");
        pm.save_png(&dbg).expect("the debug saves");
        println!("wrote {}", dbg.display());
    }
    Some((SIDE, SIDE, out))
}

/// What a frame says: how much of it the part covers, and how its lit pixels
/// agree with each other.
///
/// `spread` is the number that tells the shading stories — an overhead lamp
/// lights a curved top and leaves its sides in shade, and artwork adds ink, all
/// of which show up as the lit pixels disagreeing. `mean` and `brightest` catch
/// the other way a light can be wrong: a lamp from behind the pad leaves the
/// whole part dark, which is a change in level rather than in contrast.
#[derive(Debug)]
struct Picture {
    covers: f32,
    mean: f32,
    spread: f32,
    brightest: f32,
}

fn picture(rgba: &[u8]) -> Picture {
    let mut painted = 0usize;
    let mut lum: Vec<f32> = Vec::new();
    for px in rgba.chunks_exact(4) {
        if px[3] > 8 {
            painted += 1;
            lum.push(0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32);
        }
    }
    let covers = painted as f32 / (SIDE as usize * SIDE as usize) as f32;
    if lum.is_empty() {
        return Picture { covers, mean: 0.0, spread: 0.0, brightest: 0.0 };
    }
    let mean = lum.iter().sum::<f32>() / lum.len() as f32;
    let spread = (lum.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / lum.len() as f32).sqrt();
    let brightest = lum.iter().fold(0.0f32, |a, b| a.max(*b));
    Picture { covers, mean, spread, brightest }
}

/// The DualSense's A button, printed with its Cross in the three settings that
/// matter, written out where a human can look at it.
#[test]
#[ignore]
fn a_real_button_in_each_setting() {
    let m = dualsense_part("a_button");
    // The mark the model's own family prints on that part — the same lookup the
    // viewer does, so the test cannot drift from what the app draws.
    let cross = texture::glyph_svg("DualSense", "a_button");
    assert!(cross.is_some(), "a DualSense's A button should carry a mark");

    let plastic = [0.16, 0.16, 0.17, 1.0];
    let tiles = [
        ("plain flat plastic", {
            let mut l = Look::stock(plastic);
            l.polish = 0.45;
            l
        }),
        ("printed with its mark", {
            let mut l = Look::stock(plastic);
            l.glyph = cross;
            l.detail = 1.0;
            l
        }),
        ("printed and glossy", {
            let mut l = Look::stock(plastic);
            l.glyph = cross;
            l.detail = 1.0;
            // Aimed where the cap mirrors the camera into the eye, which is the
            // only angle at which a flat-topped button can catch a highlight.
            l.az = 180.0;
            l.el = 25.0;
            l.ambient = 0.5;
            l.gloss = 0.9;
            l.polish = 0.85;
            l
        }),
        ("printed, light raked low", {
            let mut l = Look::stock(plastic);
            l.glyph = cross;
            l.detail = 1.0;
            l.az = 100.0;
            l.el = 8.0;
            l.power = 1.3;
            l
        }),
    ];

    let mut sheet = tiny_skia::Pixmap::new(SIDE * 2, SIDE * 2).expect("a sheet");
    sheet.fill(tiny_skia::Color::from_rgba8(24, 24, 26, 255));
    for (i, t) in tiles.iter().enumerate() {
        let (name, look) = (t.0, &t.1);
        let Some((w, h, rgba)) = render(&m, look) else {
            eprintln!("no GPU adapter: no picture, nothing checked");
            return;
        };
        let p = picture(&rgba);
        println!(
            "{name}: {:.3} of the frame, mean {:.1}, spread {:.1}, brightest {:.1}",
            p.covers, p.mean, p.spread, p.brightest
        );
        assert!(p.covers > 0.05, "{name}: the part covers almost nothing ({:.3})", p.covers);

        let mut pm = tiny_skia::Pixmap::new(w, h).expect("a tile");
        pm.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 0));
        for (out, px) in pm.pixels_mut().iter_mut().zip(rgba.chunks_exact(4)) {
            // The readback is already premultiplied (the shader writes
            // premultiplied over a transparent clear), which is exactly what
            // `PremultipliedColorU8` wants.
            *out = tiny_skia::PremultipliedColorU8::from_rgba(px[0], px[1], px[2], px[3])
                // Only rejects a colour whose channels exceed its alpha, which a
                // premultiplied readback by construction never does.
                .unwrap_or(tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
        }
        sheet.draw_pixmap(
            (i % 2) as i32 * SIDE as i32,
            (i / 2) as i32 * SIDE as i32,
            pm.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::default(),
            None,
        );
    }

    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/model_render.png");
    sheet.save_png(&out).expect("the sheet saves");
    println!("wrote {}", out.display());
}

/// The LED strip's relay has to reach the screen. The frame loop carries the
/// device's lightbar colour onto that part two ways - added into its plastic, and
/// as an emissive glow - and the glow is what makes a grey strip read as a lit
/// bar. A uniform reshuffle that leaves `glow`/`glow_color` unread shows up as the
/// strip staying the palette's grey whatever the pad is doing, so the channels are
/// measured rather than the picture trusted.
#[test]
#[ignore]
fn the_emissive_glow_lights_the_strip() {
    let m = dualsense_part("extra");
    // The bundled palette's strip colour for a DualSense, unlit; then the same
    // plastic with a full red bar relayed onto it - the albedo mix and emissive
    // lift the relay uses, with the additive half left OUT so what is measured is
    // the glow term itself.
    let grey = 64.0 / 255.0;
    let bare = Look::stock([grey, grey, grey, 1.0]);
    let mut relayed = Look::stock([grey, grey, grey, 1.0]);
    relayed.glow = 0.85;
    relayed.glow_col = [1.0, 0.0, 0.0, 1.0];

    let (Some((_, _, off)), Some((_, _, on))) = (render(&m, &bare), render(&m, &relayed)) else {
        eprintln!("no adapter: the glow cannot be measured on this machine");
        return;
    };
    let mean = |rgba: &[u8], ch: usize| -> f32 {
        let (mut sum, mut n) = (0f64, 0usize);
        for px in rgba.chunks_exact(4) {
            if px[3] > 8 {
                sum += px[ch] as f64;
                n += 1;
            }
        }
        if n == 0 {
            0.0
        } else {
            (sum / n as f64) as f32
        }
    };
    assert!(mean(&off, 0) > 1.0, "the strip drew nothing at all");
    println!(
        "strip unlit r{:.0} g{:.0} b{:.0} -> red bar r{:.0} g{:.0} b{:.0}",
        mean(&off, 0),
        mean(&off, 1),
        mean(&off, 2),
        mean(&on, 0),
        mean(&on, 1),
        mean(&on, 2),
    );
    // The bar's red lands, and the other channels give way to it: the glow is a mix
    // toward the bar's colour rather than an addition on top of it.
    assert!(mean(&on, 0) > mean(&off, 0) + 20.0, "the glow never lit the strip");
    assert!(
        mean(&on, 2) < mean(&on, 0) - 30.0,
        "the strip stayed the plastic's own grey"
    );
}

/// The light is a setting, not a constant: the same part under two lamps has to
/// give two different pictures.
///
/// Overhead the lamp lights the shell's whole top and leaves its sides in
/// shade, so the frame is bright and split across itself. From behind and low
/// there is no surface on the near half of the shell that faces the lamp at
/// all, so the frame goes nearly dark. A shader still reading a hardcoded
/// direction fails this on both counts.
#[test]
#[ignore]
fn a_moved_light_actually_moves_the_picture() {
    let m = dualsense_part("top_shell");
    let grey = [0.5, 0.5, 0.5, 1.0];
    let overhead = {
        let mut l = Look::stock(grey);
        l.az = 0.0;
        l.el = 90.0;
        l.ambient = 0.0;
        l
    };
    let behind = {
        let mut l = Look::stock(grey);
        l.az = -160.0;
        l.el = 6.0;
        l.ambient = 0.0;
        l
    };
    // Same geometry, same colour, no artwork: the only difference is where the
    // light is, so every difference below is the light doing its job.
    let a = picture(&render(&m, &overhead).expect("a render").2);
    let b = picture(&render(&m, &behind).expect("a render").2);
    println!(
        "overhead mean {:.1} spread {:.1} · behind mean {:.1} spread {:.1}",
        a.mean, a.spread, b.mean, b.spread
    );
    assert!(a.covers > 0.05 && b.covers > 0.05, "the shell has to fill both frames");
    // A lamp overhead lights the top; one from behind lights nothing.
    assert!(a.mean > b.mean + 30.0, "moving the lamp has to change the picture: {a:?} vs {b:?}");
    // And it has to split the part, not just brighten it evenly.
    assert!(a.spread > 20.0, "an overhead lamp should split the shell, got {:.1}", a.spread);
}

/// Gloss is the specular term, and `polish` is what decides its width, so a
/// glossy shell has to carry a bright band a matte one does not.
///
/// The lamp has to sit where the shell mirrors the camera, since a highlight
/// only exists on facets whose normal bisects the light and the eye: the camera
/// is 25° above the horizon, so az = 180 with the light low behind puts the
/// half-vector on the shell's flattest top. Low behind also makes the incidence
/// grazing, which is where this shader's Fresnel term lifts the sheen into
/// being — aimed head-on, plastic reflects almost nothing and a gloss setting
/// would move the picture by a unit or two no matter how it was wired. `gloss`
/// scales the whole term, so the matte render's specular is exactly zero by
/// construction and any sheen at all is the setting working.
#[test]
#[ignore]
fn gloss_adds_a_sheen_that_matte_does_not() {
    let m = dualsense_part("top_shell");
    let grey = [0.5, 0.5, 0.5, 1.0];
    let matte = {
        let mut l = Look::stock(grey);
        l.az = 180.0;
        l.el = 10.0;
        l.ambient = 0.25;
        l.polish = 0.3;
        l
    };
    let glossy = {
        let mut l = Look::stock(grey);
        l.az = 180.0;
        l.el = 10.0;
        l.ambient = 0.25;
        l.gloss = 0.9;
        l.polish = 0.7;
        l
    };
    let bare = picture(&render(&m, &matte).expect("a render").2);
    let sheen = picture(&render(&m, &glossy).expect("a render").2);
    println!(
        "matte mean {:.1} spread {:.1} brightest {:.1} · glossy mean {:.1} spread {:.1} brightest {:.1}",
        bare.mean, bare.spread, bare.brightest, sheen.mean, sheen.spread, sheen.brightest
    );
    // The highlight is a band, so it shows up first as the top of the range and
    // as the pixels disagreeing more, and only then as a slightly brighter part.
    assert!(
        sheen.brightest > bare.brightest + 15.0,
        "gloss has to add a sheen: brightest {bare:?} vs {sheen:?}"
    );
    assert!(sheen.spread > bare.spread, "a sheen also spreads the part out: {bare:?} vs {sheen:?}");
}

/// Every part of the assembled pad, printed the way the viewer prints it, at a
/// size a human can inspect.
///
/// The per-part tests above frame one mesh at a time, which is exactly what
/// hides a wrong UV: seen alone, a button cap whose unwrap is fine prints fine.
/// This draws the whole assembly — every `info.txt` part, its artwork picked the
/// same way `prepare_artwork` picks it, the viewer's own camera framing — and
/// prints what each part was given, so a mark landing on the wrong surface or
/// tiled across it is visible in one picture and diagnosable in one table.
#[test]
#[ignore]
fn the_whole_pad_printed() {
    // Settable so the same picture can be inspected at a node's size
    // (`PAD_SIDE=180`) and a pinned panel's (`PAD_SIDE=640`), and so any bundled
    // model can be checked (`MODEL="Steam Controller"`).
    let pad_side: u32 = std::env::var("PAD_SIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(640);
    let pad_side = (pad_side / 64).max(1) * 64;
    let pad_model = std::env::var("MODEL").unwrap_or_else(|_| "DualSense".into());
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../app/assets/models/{pad_model}"));

    struct Printed {
        name: String,
        verts: Vec<f32>,
        uvs: Vec<f32>,
        model: [[f32; 4]; 4],
        /// The artwork the viewer would print on this part, as its key
        /// (`glyph:btn_south`, `text:LB`) — the same choice `prepare_artwork`
        /// makes, through `material::family_mark`.
        mark: Option<String>,
    }
    // Loaded exactly the way the viewer loads it — which is NOT the way the folder
    // is spelled. `obj::SDL_PART_NAMES` renames a fork-layout model's parts as
    // they come in (`paddle1` → `paddle_r1`, `south_button` → `a_button`, …), and
    // the artwork is keyed off the names that come out the other side. Walking the
    // `.obj` files by hand instead draws marks the app never prints, and misses
    // the ones it does.
    let model = match flexinput_ui::model::load_controller_model(&dir) {
        Ok(m) => m,
        Err(e) => panic!("{pad_model} will not load: {e:?}"),
    };
    let mut parts: Vec<Printed> = Vec::new();

    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for p in &model.parts {
        let model_m = flexinput_ui::model::part_transform(p.pos, p.rot);
        for v in p.mesh.vertices.chunks_exact(6) {
            let q = model_m.transform_point3(Vec3::new(v[0], v[1], v[2]));
            min = min.min(q);
            max = max.max(q);
        }
        // The artwork the viewer would print on this part, as its key
        // (`glyph:btn_south`, `text:LB@0.53`) — the same choice `prepare_artwork`
        // makes, through `texture::builtin_mark_key`.
        let mark = texture::builtin_mark_key(&pad_model, &p.name, &p.mesh.vertices);
        parts.push(Printed {
            name: p.name.clone(),
            verts: p.mesh.vertices.clone(),
            uvs: p.mesh.uvs.clone(),
            model: model_m.to_cols_array_2d(),
            mark,
        });
    }

    // What the artwork is keyed off, per part: the unwrap's own bounds, so a
    // mark that tiles or lands off-face reads here before it reads in the PNG.
    // `at` and `wface` are the part's centre and its dominant facing AFTER the
    // model's `info.txt` transform — which part of the assembled pad is where, so
    // a view aimed at the wrong side of it reads in the table, not only in the
    // picture. `face` is the same facing in the mesh's own (pre-transform) space,
    // which is the space the decal projection is made in.
    println!("{:20} {:>14} {:>14}  mark", "part", "u", "v");
    for p in &parts {
        let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut c, mut d) = (f32::INFINITY, f32::NEG_INFINITY);
        for uv in p.uvs.chunks_exact(2) {
            a = a.min(uv[0]);
            b = b.max(uv[0]);
            c = c.min(uv[1]);
            d = d.max(uv[1]);
        }
        // The facing the decal projection will pick, and whether it degenerates
        // (a constant coordinate) — the failure a missing mark looks like.
        let acc = p
            .verts
            .chunks_exact(6)
            .fold(Vec3::ZERO, |s, v| s + Vec3::new(v[3], v[4], v[5]));
        let decal = texture::decal_uvs(&p.verts, 0.06);
        let flat = decal.iter().all(|x| *x == 0.5);
        // Where the part actually sits once the model places it, and which way it
        // points from there: the only way to tell a rear paddle from a front
        // button without guessing at the picture.
        let m = Mat4::from_cols_array_2d(&p.model);
        let n = p.verts.len() / 6;
        let at = (0..n)
            .map(|i| Vec3::new(p.verts[i * 6], p.verts[i * 6 + 1], p.verts[i * 6 + 2]))
            .fold(Vec3::ZERO, |s, v| s + v)
            / n as f32;
        let at = m.transform_point3(at);
        let wface = m.transform_vector3(acc).normalize_or_zero();
        // How the unwrap sits: the total area the part's triangles cover in the
        // texture (one whole texture is 1.0), and how many of them each cover a
        // large share of it. The second is the tell for an unwrap that stacks the
        // whole image on every face, which paints a file texture on all of them.
        let (area, big) = flexinput_ui::model::texture::uv_coverage(&p.uvs);
        println!(
            "{:<20} [{:>5.2},{:>5.2}] [{:>5.2},{:>5.2}]  face{:<8} at {:>5.2},{:>5.2},{:>5.2} wface{:<8} span {:>4.2}x{:>4.2} uv {:>6.1}x {:>3} {} {} {}",
            p.name,
            a,
            b,
            c,
            d,
            if acc.length_squared() > 1e-6 {
                format!(" {:>6.2}", acc.normalize())
            } else {
                "      none".to_string()
            },
            at.x,
            at.y,
            at.z,
            if wface.length_squared() > 1e-6 {
                format!(" {:>6.2}", wface)
            } else {
                "      none".to_string()
            },
            p.verts
                .chunks_exact(6)
                .map(|v| v[0])
                .fold((f32::INFINITY, f32::NEG_INFINITY), |m, x| (m.0.min(x), m.1.max(x)))
                .1
                - p.verts
                    .chunks_exact(6)
                    .map(|v| v[0])
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |m, x| (m.0.min(x), m.1.max(x)))
                    .0,
            p.verts
                .chunks_exact(6)
                .map(|v| v[2])
                .fold((f32::INFINITY, f32::NEG_INFINITY), |m, z| (m.0.min(z), m.1.max(z)))
                .1
                - p.verts
                    .chunks_exact(6)
                    .map(|v| v[2])
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |m, z| (m.0.min(z), m.1.max(z)))
                    .0,
            area,
            big,
            if flat { "DECAL FLAT " } else { "" },
            if flexinput_ui::model::texture::unwrap_stacks(&p.uvs) { "STACKS " } else { "" },
            p.mark.clone().unwrap_or_else(|| "-".to_string())
        );
    }

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
    }))
    .expect("an adapter");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("a device");
    let pipeline = ControllerPipeline::new(&device, &queue, FORMAT, 1);

    let center = (min + max) * 0.5;
    let radius = (max - min).length() * 0.5;
    let fov = 45f32.to_radians();
    let dist = radius / (fov * 0.5).sin() * 1.3;
    // `VIEW="az,el"` aims the camera anywhere around the pad, because the parts
    // a mark lands on do not all face the same way: the bumps and triggers point
    // back (az 180), a Steam Controller's rear paddles point out and down (az -90
    // or 90, el below the horizon), a Joy-Con's rails point straight out to the
    // side. Defaults to the usual three-quarter view from the front.
    let (az, el) = std::env::var("VIEW")
        .map(|s| {
            let mut n = s.split(',').map(|p| p.trim().parse::<f32>().unwrap_or(0.0));
            (n.next().unwrap_or(0.0), n.next().unwrap_or(25.0))
        })
        .unwrap_or((0.0, 25.0));
    let (az, el) = (az.to_radians(), el.to_radians());
    let cam = center
        + dist * Vec3::new(az.sin() * el.cos(), el.sin(), az.cos() * el.cos());
    // The camera's up, settable, because the viewer on screen is not always
    // level: a pinned viewer shows the pad through its live orientation, so the
    // back of a pad reaches the eye rolled — top edge up, front facing away —
    // which no `VIEW` alone can reach while `up` is pinned to +Y. `UP="0,0,-1"`
    // is that pose: looking at the pad's back with its trigger end at the top.
    let up = std::env::var("UP")
        .map(|s| {
            let mut n = s.split(',').map(|p| p.trim().parse::<f32>().unwrap_or(0.0));
            Vec3::new(n.next().unwrap_or(0.0), n.next().unwrap_or(1.0), n.next().unwrap_or(0.0))
        })
        .unwrap_or(Vec3::Y);
    let up = if up.length_squared() < 1e-6 { Vec3::Y } else { up.normalize() };
    let view_proj = Mat4::perspective_infinite_rh(fov, 1.0, (dist - radius).max(0.01))
        * Mat4::look_at_rh(cam, center, up);

    let grey = [0.32, 0.32, 0.34, 1.0];
    let bufs: Vec<PartBuffers> = parts
        .iter()
        .map(|p| {
            let art = p.mark.as_deref().and_then(|key| {
                let g = flexinput_ui::model::material::group_for_part(&p.name);
                let (w, h, rgba) = texture::raster_family_mark(&pad_model, key, g)?;
                texture::upload(&device, &queue, "pad_art", &rgba, w, h)
            });
            let projected = art.is_some();
            let decal = texture::decal_uvs(&p.verts, 0.06);
            let u = Uniforms {
                mvp: view_proj.to_cols_array_2d(),
                model: p.model,
                base_color: grey,
                glow_color: [1.0, 0.6, 0.2, 1.0],
                glow: 0.0,
                global_alpha: 1.0,
                _pad0: [0.0; 2],
                cam_pos: [cam.x, cam.y, cam.z, 1.0],
                center_radius: [center.x, center.y, center.z, radius],
                fx: [0.0; 4],
                fx2: [0.0; 4],
                light: [0.4, 0.8, 0.45, 1.0],
                light2: [0.35, 0.0, 0.0, 0.0],
                // Artwork on, printed: the way the viewer draws a mark.
                mat: [0.45, if art.is_some() { 1.0 } else { 0.0 }, 1.0, 1.0],
                mark_tint: [0.0; 4],
                // The plane the mark was flattened along, so it stays on the
                // side of the part it belongs to.
                decal: if projected {
                    texture::decal_plane(&p.verts)
                } else {
                    [0.0; 4]
                },
            };
            let b = PartBuffers::new(
                &device,
                &pipeline,
                &p.verts,
                if projected {
                    &decal[..]
                } else {
                    &p.uvs[..]
                },
                art.as_ref().map(|a| a.view()),
                &u,
            );
            b.update_uniforms(&queue, &u);
            b
        })
        .collect();

    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pad_color"),
        size: wgpu::Extent3d { width: pad_side, height: pad_side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pad_depth"),
        size: wgpu::Extent3d { width: pad_side, height: pad_side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CONTROLLER_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pad_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color.create_view(&Default::default()),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.08, g: 0.08, b: 0.09, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth.create_view(&Default::default()),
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
        for b in &bufs {
            b.draw(&mut pass);
        }
    }
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pad_staging"),
        size: (pad_side * pad_side * 4) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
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
                bytes_per_row: Some(pad_side * 4),
                rows_per_image: Some(pad_side),
            },
        },
        wgpu::Extent3d { width: pad_side, height: pad_side, depth_or_array_layers: 1 },
    );
    queue.submit(Some(enc.finish()));
    let (tx, rx) = std::sync::mpsc::channel();
    staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    rx.recv().expect("callback").expect("map");
    let raw = staging.slice(..).get_mapped_range().to_vec();
    staging.unmap();

    let mut pm = tiny_skia::Pixmap::new(pad_side, pad_side).expect("a pixmap");
    for (out, px) in pm.pixels_mut().iter_mut().zip(raw.chunks_exact(4)) {
        *out = tiny_skia::PremultipliedColorU8::from_rgba(px[0], px[1], px[2], px[3])
            .unwrap_or(tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/model_pad.png");
    pm.save_png(&out).expect("the pad saves");
    println!("wrote {}", out.display());

    // A zoom on the parts named by `ZOOM_PARTS` (default: the four face buttons),
    // found by projecting their centroids: at a pad-sized frame a mark is a dozen
    // pixels across, and whether it is a symbol or noise is the whole question.
    // The crop is computed from those parts, but the frame still draws the whole
    // assembly, so what lands in the crop is whatever the camera sees there —
    // which is why the table above says where every part is.
    let vp = view_proj;
    let targets: Vec<String> = std::env::var("ZOOM_PARTS")
        .unwrap_or_else(|_| "a_button,b_button,x_button,y_button".into())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut lo = (u32::MAX, u32::MAX);
    let mut hi = (0u32, 0u32);
    let mut seen: Vec<String> = Vec::new();
    for p in &parts {
        if !targets.iter().any(|t| *t == p.name) {
            continue;
        }
        seen.push(p.name.clone());
        let m = Mat4::from_cols_array_2d(&p.model);
        let n = p.verts.len() / 6;
        let c = (0..n)
            .map(|i| Vec3::new(p.verts[i * 6], p.verts[i * 6 + 1], p.verts[i * 6 + 2]))
            .fold(Vec3::ZERO, |a, b| a + b)
            / n as f32;
        let clip = vp * m.transform_point3(c).extend(1.0);
        let x = ((clip.x / clip.w * 0.5 + 0.5) * pad_side as f32) as i32;
        let y = ((1.0 - (clip.y / clip.w * 0.5 + 0.5)) * pad_side as f32) as i32;
        lo = (lo.0.min(x.max(0) as u32), lo.1.min(y.max(0) as u32));
        hi = (hi.0.max(x.max(0) as u32), hi.1.max(y.max(0) as u32));
    }
    let missing: Vec<&String> = targets.iter().filter(|t| !seen.contains(t)).collect();
    if !missing.is_empty() {
        // Naming a part this model does not have would otherwise zoom on an empty
        // corner of the frame and read as a missing mark.
        println!("ZOOM_PARTS not in {pad_model}: {missing:?}");
    }
    if seen.is_empty() {
        println!("no part matched ZOOM_PARTS, so no zoom was written");
        return;
    }
    let pad_px = 30u32;
    let (x0, y0) = (lo.0.saturating_sub(pad_px), lo.1.saturating_sub(pad_px));
    let w = (hi.0 - lo.0 + 2 * pad_px).min(pad_side - x0);
    let h = (hi.1 - lo.1 + 2 * pad_px).min(pad_side - y0);
    const ZOOM: u32 = 4;
    let mut zoom = tiny_skia::Pixmap::new(w * ZOOM, h * ZOOM).expect("a zoom");
    for (oy, out) in zoom.pixels_mut().chunks_exact_mut(w as usize * ZOOM as usize).enumerate() {
        for (ox, px) in out.iter_mut().enumerate() {
            let s = ((y0 + oy as u32 / ZOOM) * pad_side + x0 + ox as u32 / ZOOM) as usize * 4;
            *px = tiny_skia::PremultipliedColorU8::from_rgba(raw[s], raw[s + 1], raw[s + 2], raw[s + 3])
                .unwrap();
        }
    }
    let zout = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/model_zoom.png");
    zoom.save_png(&zout).expect("the zoom saves");
    println!("wrote {} (crop {x0},{y0} {w}x{h})", zout.display());
}

/// The mark has to reach the picture: printing a button with its glyph has to
/// look different from printing it with nothing.
#[test]
#[ignore]
fn printed_artwork_ink_the_part() {
    let m = dualsense_part("a_button");
    let glyph = texture::glyph_svg("DualSense", "a_button").expect("a mark for the part");
    let plain = {
        let mut l = Look::stock([0.16, 0.16, 0.17, 1.0]);
        l.ambient = 0.35;
        l
    };
    let inked = {
        let mut l = Look::stock([0.16, 0.16, 0.17, 1.0]);
        l.ambient = 0.35;
        l.glyph = Some(glyph);
        l.detail = 1.0;
        l
    };
    // On DARK plastic the ink has to come up lighter, which is what the print
    // mode is for: the mark is a shape, not a picture, and a black mark on a
    // black button would be nothing at all.
    let bare = picture(&render(&m, &plain).expect("a render").2);
    let mark = picture(&render(&m, &inked).expect("a render").2);
    println!(
        "plain covers {:.3}, spread {:.1} → {:.1} with the mark",
        bare.covers, bare.spread, mark.spread
    );
    assert!(mark.spread > bare.spread + 10.0, "the mark has to change the part: {bare:?} vs {mark:?}");
}

/// A printed mark stays on the side of the part it is printed on.
///
/// The projection that gives a mark its own coordinates flattens the whole mesh,
/// so a button cap's face and the same triangles seen from behind land on the same
/// texels. Nothing is backface-culled here (the winding order is not guaranteed
/// and the x-ray pass draws both sides), so orbiting the viewer below the pad used
/// to show the glyph on the inside of the button, mirrored — these caps are
/// one-sided skins with no underside of their own. That is what the shader's mask
/// is for: a print belongs to the outside of the face its plane points at.
#[test]
#[ignore]
fn a_printed_mark_stays_on_the_side_it_faces() {
    let m = dualsense_part("a_button");
    let cross = texture::glyph_svg("DualSense", "a_button").expect("a mark for the part");
    let plastic = [0.45, 0.45, 0.47, 1.0];

    // White ink on light plastic, so the difference between inked and bare is
    // unmistakable either way the picture comes out.
    let look = |glyph: Option<&'static [u8]>, el: f32| {
        let mut l = Look::stock(plastic);
        l.glyph = glyph;
        // Without artwork bound, detail has to stay 0: the pipeline's blank is
        // opaque white, and printing it would plate the whole part.
        l.detail = if glyph.is_some() { 1.0 } else { 0.0 };
        l.mark_col = [1.0, 1.0, 1.0, 1.0];
        // The lamp follows the camera, so whichever face is being looked at is
        // lit: the difference between the renderings is ink, not shading.
        l.az = 0.0;
        l.el = el;
        l.ambient = 0.35;
        l
    };

    let from_front = m.aimed(0.0, 60.0);
    let from_behind = m.aimed(0.0, -60.0);
    let inked_front = picture(&render(&from_front, &look(Some(cross), 60.0)).expect("front").2);
    let bare_front = picture(&render(&from_front, &look(None, 60.0)).expect("front bare").2);
    let inked_back = picture(&render(&from_behind, &look(Some(cross), -60.0)).expect("back").2);
    let bare_back = picture(&render(&from_behind, &look(None, -60.0)).expect("back bare").2);
    println!(
        "front: spread {:.1} bare {:.1} · back: spread {:.1} bare {:.1} (mean {:.1} vs {:.1})",
        inked_front.spread, bare_front.spread, inked_back.spread, bare_back.spread,
        inked_back.mean, bare_back.mean
    );
    assert!(inked_front.covers > 0.05 && inked_back.covers > 0.05, "the cap has to fill both frames");
    // From above the Cross is there, and it is what makes the face disagree.
    assert!(
        inked_front.spread > bare_front.spread + 10.0,
        "the mark has to print on the face it is meant for: {bare_front:?} vs {inked_front:?}"
    );
    // From below there is nothing to see but plastic.
    assert!(
        inked_back.spread < bare_back.spread + 3.0,
        "the underside must not carry the print: {bare_back:?} vs {inked_back:?}"
    );
    assert!(
        (inked_back.mean - bare_back.mean).abs() < 3.0,
        "nor brighten it: {bare_back:?} vs {inked_back:?}"
    );
}

/// …and a closed part's print does not wrap around onto its far face.
///
/// The other half of the same rule. The bundled caps are one-sided skins, so only
/// the "seen from outside" mask can keep their print off the back of the shell;
/// a part that really is closed has geometry on both sides, each of which faces
/// the eye in turn, and there it is the mark's own plane that decides which side
/// the ink belongs to. A plate whose mesh normals agree on its top face says it
/// plainly: printed on top, and the frame from underneath has to be as bare as
/// the same plate with no mark at all.
#[test]
#[ignore]
fn a_mark_does_not_wrap_onto_a_closed_parts_far_face() {
    // A 1 x 0.12 x 1 plate, closed on six sides. Its top face is tessellated 4x4
    // and its bottom is a single quad, because `face_axes` decides which way a
    // part faces from the mesh's own normals — and a plate with six equal faces
    // has no answer to give, their normals cancelling, so there would be no plane
    // to mask by at all.
    let (x, y, z) = (0.5f32, 0.06f32, 0.5f32);
    let mut verts: Vec<f32> = Vec::new();
    let mut tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3], n: [f32; 3]| {
        for p in [a, b, c] {
            verts.extend_from_slice(&[p[0], p[1], p[2], n[0], n[1], n[2]]);
        }
    };
    let g = 4usize;
    for j in 0..g {
        for i in 0..g {
            let u0 = -x + 2.0 * x * i as f32 / g as f32;
            let u1 = -x + 2.0 * x * (i + 1) as f32 / g as f32;
            let v0 = -z + 2.0 * z * j as f32 / g as f32;
            let v1 = -z + 2.0 * z * (j + 1) as f32 / g as f32;
            tri([u0, y, v0], [u0, y, v1], [u1, y, v1], [0.0, 1.0, 0.0]);
            tri([u0, y, v0], [u1, y, v1], [u1, y, v0], [0.0, 1.0, 0.0]);
        }
    }
    // The bottom (6 corners down against the grid's 96 up) and the four walls.
    tri([-x, -y, -z], [x, -y, -z], [x, -y, z], [0.0, -1.0, 0.0]);
    tri([-x, -y, -z], [x, -y, z], [-x, -y, z], [0.0, -1.0, 0.0]);
    let walls: [([f32; 3], [[f32; 3]; 4]); 4] = [
        ([-1.0, 0.0, 0.0], [[-x, -y, -z], [-x, -y, z], [-x, y, z], [-x, y, -z]]),
        ([1.0, 0.0, 0.0], [[x, -y, z], [x, -y, -z], [x, y, -z], [x, y, z]]),
        ([0.0, 0.0, -1.0], [[-x, -y, -z], [-x, y, -z], [x, y, -z], [x, -y, -z]]),
        ([0.0, 0.0, 1.0], [[x, -y, z], [x, y, z], [-x, y, z], [-x, -y, z]]),
    ];
    for (n, c) in walls {
        tri(c[0], c[1], c[2], n);
        tri(c[0], c[2], c[3], n);
    }
    assert_eq!(verts.len() % 6, 0);

    // The mesh agrees on its top face, which is the plane the mark is flattened
    // along — and therefore the face the ink belongs to.
    let plane = texture::decal_plane(&verts);
    assert_eq!(plane[3], 1.0, "the plate has a dominant face: {plane:?}");
    assert!(plane[1] > 0.9, "…and it is the +Y one: {plane:?}");

    // Framed the way the part tests frame a part, then aimed at each face in turn.
    let radius = Vec3::new(x, y, z).length();
    let plate = Mesh {
        verts,
        uvs: Vec::new(),
        mvp: Mat4::IDENTITY.to_cols_array_2d(),
        center_radius: [0.0, 0.0, 0.0, radius],
        cam: [0.0, 0.0, 1.0, 1.0],
    };

    let plastic = [0.45, 0.45, 0.47, 1.0];
    let look = |glyph: Option<&'static [u8]>, el: f32| {
        let mut l = Look::stock(plastic);
        l.glyph = glyph;
        l.detail = if glyph.is_some() { 1.0 } else { 0.0 };
        l.mark_col = [1.0, 1.0, 1.0, 1.0];
        // The lamp follows the camera, so the face being looked at is the lit one:
        // any difference between the frames is ink rather than shading.
        l.az = 0.0;
        l.el = el;
        l.ambient = 0.35;
        l
    };
    let mark = texture::glyph_svg("DualSense", "a_button");

    let above = plate.aimed(0.0, 60.0);
    let below = plate.aimed(0.0, -60.0);
    let inked_above = picture(&render(&above, &look(mark, 60.0)).expect("above").2);
    let bare_above = picture(&render(&above, &look(None, 60.0)).expect("above bare").2);
    let inked_below = picture(&render(&below, &look(mark, -60.0)).expect("below").2);
    let bare_below = picture(&render(&below, &look(None, -60.0)).expect("below bare").2);
    println!(
        "plate: above spread {:.1} bare {:.1} · below spread {:.1} bare {:.1}",
        inked_above.spread, bare_above.spread, inked_below.spread, bare_below.spread
    );
    assert!(
        inked_above.covers > 0.05 && inked_below.covers > 0.05,
        "the plate has to fill both frames"
    );
    // On the face the plane points at, the print is unmistakable …
    assert!(
        inked_above.spread > bare_above.spread + 10.0,
        "the plate's top face has to take the print: {bare_above:?} vs {inked_above:?}"
    );
    // … and on the far one, which faces the eye just as honestly from underneath,
    // there is no trace of it.
    assert!(
        inked_below.spread < bare_below.spread + 3.0,
        "the far face must not carry the print: {bare_below:?} vs {inked_below:?}"
    );
    assert!(
        (inked_below.mean - bare_below.mean).abs() < 3.0,
        "nor brighten it: {bare_below:?} vs {inked_below:?}"
    );
}
