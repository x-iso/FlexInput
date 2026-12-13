// controller.wgsl — Shader for FlexInput 3D Controller Model Viewer
// Flat-shaded meshes with Lambertian diffuse lighting from a settable light,
// a Blinn-Phong highlight for polished plastics, a per-part detail texture,
// a shading-preserving highlight glow with rim/contour emphasis, and
// depth-aware transparency.

struct Uniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    glow_color: vec4<f32>,
    glow: f32,
    global_alpha: f32, // whole-model opacity for the 2D composite
    _pad0: vec2<f32>,  // padding to 16-byte alignment (uniforms must be 16-aligned)
    cam_pos: vec4<f32>,       // xyz = camera position in model space
    center_radius: vec4<f32>, // xyz = model centre, w = bounding radius
    // Ghost styling, 0 on every normal draw:
    //   x = outline strength (0 = solid fill, 1 = silhouette ring only)
    //   y = hatch strength (0 = off, 1 = full dashes)
    //   z = hatch drift phase, radians (animates the dashes)
    //   w = hatch frequency (per-class, so overlapping ghosts differ)
    fx: vec4<f32>,
    // Ghost contour (fill variants), 0 on every other draw:
    //   x = pronounced-contour strength: a sharpened emissive ring burned into
    //       the filled silhouette's edge, so a fill variant keeps its shape
    //       legible without becoming the `outline` style's hollow contour
    fx2: vec4<f32>,
    // The light: xyz = direction from a surface point TOWARD the light, in
    // model space; w = power (scales the diffuse and the highlight together).
    light: vec4<f32>,
    // Whole-model lighting: x = ambient floor, y = gloss (how much specular is
    // allowed at all; 0 = the flat shading this viewer shipped with).
    light2: vec4<f32>,
    // This part's material: x = polish 0..1 (matte → mirror-smooth: sets the
    // highlight's width and strength), y = detail strength 0..1, z = detail
    // mode (0 = paint the artwork over the colour, 1 = print it as a shade of
    // the colour), w = 1 on a lit surface, 0 on a ghost (which is emissive
    // through the shell and must stay flat).
    mat: vec4<f32>,
    // The ink a printed mark is laid down in: rgb in 0..1, w = 0 to take the tone
    // from the part instead (light ink on dark plastic, dark ink on light).
    // Only the print pass reads it - a painted artwork carries its own colours.
    mark_tint: vec4<f32>,
    // The plane this part's artwork coordinates were projected onto: xyz = the way
    // that plane faces, in the part's LOCAL space, w = 1 when the projection made
    // the coordinates and 0 when the OBJ's own unwrap did. A projection flattens
    // the whole mesh, so the faces pointing the other way would otherwise get the
    // artwork too - mirrored, on the back of the button.
    decal: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
// The part's detail artwork and the sampler that reads it. Every part binds
// both; one with no artwork gets a 1x1 white and a strength of 0.
@group(0) @binding(1) var detail_tex: texture_2d<f32>;
@group(0) @binding(2) var detail_samp: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct FragmentInput {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) base_color: vec4<f32>,
    @location(2) world_pos: vec3<f32>,
    @location(3) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> FragmentInput {
    let world_pos = uniforms.model * vec4<f32>(in.position, 1.0);
    let clip_pos = uniforms.mvp * world_pos;

    var out: FragmentInput;
    out.frag_pos = clip_pos;
    // Rotate normal by model (assumes no non-uniform scaling)
    out.world_normal = (uniforms.model * vec4<f32>(in.normal, 0.0)).xyz;
    out.base_color = uniforms.base_color;
    out.world_pos = world_pos.xyz;
    out.uv = in.uv;
    return out;
}

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    // The light, from the viewer's settings rather than a constant: the stock
    // uniform carries the direction and ambient this shader used to hardcode
    // (0.4, 0.8, 0.45 and 0.35), so a viewer that sets nothing looks as before.
    let light_dir = normalize(uniforms.light.xyz);
    let power = uniforms.light.w;
    let normal = normalize(in.world_normal);

    // Nothing is backface-culled (the OBJ winding order isn't guaranteed) and
    // some parts' normals come in backwards, which a single fixed light from
    // the front-top hides: whichever way a facet's normal points, the light was
    // roughly on its side. Move the light and that shows up as a black patch,
    // so shade whichever way the surface actually faces.
    let view_dir = normalize(uniforms.cam_pos.xyz - in.world_pos);
    let n = normal * select(-1.0, 1.0, dot(normal, view_dir) >= 0.0);

    // Lambertian diffuse. The glow blends the ALBEDO toward the highlight
    // colour before lighting (so highlighted parts keep their 3D shading),
    // with a small emissive lift on top so the glow reads as light.
    let ndotl = max(dot(n, light_dir), 0.0);
    let ambient = uniforms.light2.x;
    var albedo = mix(in.base_color.rgb, uniforms.glow_color.rgb, uniforms.glow);

    // ── Detail artwork ──
    // Read unconditionally: `textureSample` needs derivative information, and
    // pulling it into non-uniform control flow is the classic way to break a
    // shader on one backend and not another. A part with no artwork samples the
    // 1x1 white and discards it, at one texel fetch per fragment.
    let art = textureSample(detail_tex, detail_samp, in.uv);
    let detail = uniforms.mat.y * uniforms.mat.w;
    if (detail > 0.0) {
        // A mark belongs to the OUTSIDE of the part it is printed on, and a
        // projection alone cannot say which side that is. Two masks, because the
        // meshes fail in two different ways:
        //
        // * `plane` — the faces the mark's plane points at. Without it, the far
        //   side of a solid part (a paddle's inner face, a shell's inside skin)
        //   carries the same print, mirrored.
        // * `outside` — whether the surface we are shading faces the eye at all.
        //   Most of these meshes are one-sided skins: a button cap has no
        //   underside, so orbiting the viewer below the pad shows the back of the
        //   cap's own triangles, and the glyph reads as printing on the inside of
        //   the button. Nothing is backface-culled here (the winding order is not
        //   guaranteed, and the x-ray pass draws both sides), so this has to be
        //   decided per fragment.
        //
        // Both bands are soft, so a face the plane or the eye only grazes fades
        // out instead of leaving a hard seam, and a slightly domed cap keeps the
        // ink on the sloping edge of its own face.
        var inked = detail;
        if (uniforms.decal.w > 0.5) {
            let plane = normalize((uniforms.model * vec4<f32>(uniforms.decal.xyz, 0.0)).xyz);
            let on_plane = smoothstep(0.05, 0.30, dot(normal, plane));
            let seen_from_out = smoothstep(0.0, 0.15, dot(normal, view_dir));
            inked = detail * min(on_plane, seen_from_out);
        }
        if (uniforms.mat.z > 0.5) {
            // PRINT: the artwork's shape only, inked in a tone of the part's own
            // colour. This is what an input glyph cut from an SVG is: a white
            // disc with the letter knocked out of it, which painted literally
            // would plate the button face in white. Dark plastic takes a light
            // ink and light plastic a dark one, which is how the printing on a
            // real pad reads either way round - unless the material was given an
            // ink of its own, which is what `mark_tint` says.
            let lum = dot(albedo, vec3<f32>(0.299, 0.587, 0.114));
            let from_part = select(albedo * 0.42, albedo + vec3<f32>(0.34), lum < 0.34);
            let ink = mix(from_part, uniforms.mark_tint.rgb, uniforms.mark_tint.w);
            albedo = mix(albedo, ink, art.a * inked);
        } else {
            // PAINT: the artwork's own colours over the part's, wherever the
            // artwork covers (a shell texture, a sticker, a worn decal).
            albedo = mix(albedo, art.rgb, art.a * inked);
        }
    }

    var lit_color = (ambient + ndotl * power) * albedo
        + uniforms.glow_color.rgb * uniforms.glow * 0.22;

    // A Blinn-Phong highlight, sized by the part's polish and scaled by the
    // model's gloss. Plastic is a dielectric: head-on it reflects almost
    // nothing and at a graze a lot, which the Schlick term here stands in for -
    // without it, a glossy pad's highlight is a bright dot only where the light
    // happens to mirror into the eye, and the edges of a curved shell stay dead.
    //
    // The two amplitudes are a deal with the eye rather than with physics. A
    // single air-plastic interface really does reflect about 4% head-on, but the
    // shell of a pad is a moulding under a coating, and this lamp carries a
    // diffuse of roughly 1.0: at the true number, gloss at full tilt moves an
    // 8-bit output by ten-odd counts and the setting reads as nothing whatever
    // it is aimed at. So the floor is where a sheen becomes visible and the
    // graze stays well short of a mirror.
    let gloss = uniforms.light2.y * uniforms.mat.w;
    let polish = clamp(uniforms.mat.x, 0.0, 1.0);
    let half_dir = normalize(light_dir + view_dir);
    let align = dot(n, half_dir);
    let ndoth = max(align, 0.0);
    // Analytic antialiasing of the lobe. A highlight narrower than the pixel it
    // lands on cannot be sampled honestly: on a mesh this coarse every facet
    // either catches the mirror direction whole or misses it, and a polished
    // pad starts reading as the polygon soup its model file actually is.
    // `fwidth` says how fast the alignment turns per pixel, and 1.5/exp is
    // roughly the lobe's half width in `ndoth` — so the exponent is clamped to
    // whatever keeps that width at least a pixel across. Matte settings never
    // reach the clamp; only a hard-polished sheen on a coarse part does.
    let spec_exp = min(
        mix(6.0, 240.0, polish * polish),
        1.5 / max(fwidth(align), 1e-4),
    );
    let fresnel = mix(0.15, 0.6, pow(1.0 - max(dot(half_dir, view_dir), 0.0), 5.0));
    let spec = pow(ndoth, spec_exp) * mix(0.2, 1.0, polish) * fresnel * gloss * power;
    lit_color = lit_color + vec3<f32>(spec);

    // Rim / contour glow: fragments whose normal is near-perpendicular to the
    // view direction (the part's silhouette) get an extra emissive ring, so a
    // highlighted input has a glowing outline rather than a flat tint.
    let facing = abs(dot(normal, view_dir));
    let rim = pow(1.0 - clamp(facing, 0.0, 1.0), 2.0);
    lit_color = lit_color + uniforms.glow_color.rgb * rim * uniforms.glow * 0.9;

    // ── Pronounced contour (fill ghost variants; `fx2` is 0 on every other draw) ──
    //
    // A sharpened emissive ring hugging the silhouette, ADDITIVE, so a filled
    // ghost keeps its body and gains a hard bright edge. This is deliberately
    // not the `outline` style's alpha mask below: `outline` replaces the fill
    // with a contour, these variants put a contour ON the fill, which is what
    // reads at a small node size where a hollow contour is a hairline.
    //
    // `rim` is (1 - facing)², so it never leaves the part's own edge and the
    // fill variant's silhouette stays the shape the opaque pass drew. Two terms,
    // because a ring that reads on a filled body has to be BOTH wide and bright:
    // the raw `rim` is a broad shoulder and `rim³` a tight line on the edge, and
    // both are scaled well past the fill's own emissive lift (`glow * 0.22`) so
    // the contour is not lost in the body it sits on.
    if (uniforms.fx2.x > 0.0) {
        let band = smoothstep(0.15, 0.60, rim);
        let core = rim * rim * rim;
        lit_color = lit_color + uniforms.glow_color.rgb * (band * 0.7 + core * 1.6) * uniforms.fx2.x;
    }

    var a = clamp(uniforms.global_alpha, 0.0, 1.0) * in.base_color.a;

    // ── Ghost styling (x-ray pass only; `fx` is zero on every normal draw) ──
    //
    // The ghost pass has no depth writes and draws far → near, so a SOLID ghost
    // is a flat blob: two occluded inputs that overlap on screen merge into one
    // shape and read as a single press. Outlining instead of filling keeps each
    // ghost's own contour, which is what separates an occluded A from an
    // occluded B, and leaves the shell visible through the middle of the part.
    //
    // The rim term is the only silhouette signal available here: the geometry
    // is a non-indexed soup and the OBJ winding is not guaranteed (the pipeline
    // therefore culls nothing), so an expanded-hull / adjacency outline is not
    // an option.
    if (uniforms.fx.x > 0.0) {
        // `smoothstep` (not a hard step) for the fade: MSAA is off, so a hard
        // threshold on a per-fragment value stair-steps along the edge.
        let ring = smoothstep(0.12, 0.55, rim);
        // Keep a thin, dim interior so the ghost still reads as a body of the
        // right shape at a small node size, where a bare ring is only a few
        // fragments wide and a bare ring of an oblique part can be nothing.
        let body = mix(1.0, ring, uniforms.fx.x);
        a = a * max(body, 0.12);
    }
    if (uniforms.fx.y > 0.0) {
        // Screen-space marching dashes. A class-coded colour pair is only half
        // the answer for two fully occluded inputs — the dashing (frequency and
        // direction differ per class) plus its drift carry the "this is a ghost"
        // read and keep two overlapping ghosts separable even when their hues
        // are close. Screen-space is deliberate: it is view-independent, so the
        // pattern never changes as the pad turns.
        let uv = in.frag_pos.xy;
        let freq = max(uniforms.fx.w, 1.0);
        let s = uv.x * 0.7071 + uv.y * 0.7071; // along the 45° diagonal
        let wave = fract(s / freq + uniforms.fx.z * 0.15915); // / (2*pi)
        // Antialiased by the derivative of the cycle coordinate, which is exact
        // here: one pixel advances `wave` by fwidth(s)/freq.
        let w = max(fwidth(s) / freq, 1e-4) * 0.5;
        let dash = smoothstep(0.5 - w, 0.5 + w, wave);
        a = a * mix(1.0, 0.35 + 0.65 * dash, uniforms.fx.y);
    }

    // Model opacity: a clean uniform fade of every drawn surface (depth
    // testing still hides interior parts; the x-ray ghosts carry the
    // "active input behind the shell" job). The widget composite/matte fade
    // happens in a separate blit pass over the finished 2D render.
    // Premultiplied output: the pipeline blends src One / dst 1-srcA, so colour
    // must be pre-scaled by the (global) alpha for correct overlay transparency.
    return vec4<f32>(lit_color * a, a);
}
