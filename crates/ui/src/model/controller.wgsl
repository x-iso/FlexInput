// controller.wgsl — Shader for FlexInput 3D Controller Model Viewer
// Flat-shaded meshes with Lambertian diffuse lighting, a shading-preserving
// highlight glow with rim/contour emphasis, and depth-aware transparency.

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
    // Ghost contour (fill variants), 0 on every normal draw:
    //   x = pronounced-contour strength: a sharpened emissive ring burned into
    //       the filled silhouette's edge, so a fill variant keeps its shape
    //       legible without becoming the `outline` style's hollow contour
    fx2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct FragmentInput {
    @builtin(position) frag_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) base_color: vec4<f32>,
    @location(2) world_pos: vec3<f32>,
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
    return out;
}

@fragment
fn fs_main(in: FragmentInput) -> @location(0) vec4<f32> {
    // Fixed light direction in world space (normalized)
    let light_dir = normalize(vec3<f32>(0.4, 0.8, 0.45));
    let normal = normalize(in.world_normal);

    // Lambertian diffuse. The glow blends the ALBEDO toward the highlight
    // colour before lighting (so highlighted parts keep their 3D shading),
    // with a small emissive lift on top so the glow reads as light.
    let ndotl = max(dot(normal, light_dir), 0.0);
    let ambient = vec3<f32>(0.35);
    let albedo = mix(in.base_color.rgb, uniforms.glow_color.rgb, uniforms.glow);
    var lit_color = (ambient + ndotl) * albedo
        + uniforms.glow_color.rgb * uniforms.glow * 0.22;

    // Rim / contour glow: fragments whose normal is near-perpendicular to the
    // view direction (the part's silhouette) get an extra emissive ring, so a
    // highlighted input has a glowing outline rather than a flat tint.
    let view_dir = normalize(uniforms.cam_pos.xyz - in.world_pos);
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
