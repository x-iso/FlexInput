//! egui_wgpu paint-callback integration for the 3D controller model viewer,
//! plus the runtime model loader/cache and device→model mapping.
//!
//! A [`MeshRenderState`] implements [`CallbackTrait`] so a controller model
//! renders inside an egui node body. The GPU pipeline and per-part buffers are
//! created lazily on the first `prepare()` (and rebuilt when the model changes),
//! then cached in the egui-wgpu `CallbackResources` across frames.
//!
//! The camera auto-frames the model from its bounds, so a model renders
//! regardless of its OBJ units. Orientation (a quaternion from the Gyro 3DOF
//! module's `Orientation` output) rotates the whole assembly about its centre.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use egui_wgpu::{Callback, CallbackResources, CallbackTrait};
use glam::{Mat4, Quat, Vec3};
use wgpu::{CommandEncoder, Queue};

use crate::canvas::remapper_icons::{skin_from_device_id, Skin};
use crate::model::pipeline::*;
use crate::model::part_transform;

// ── Loaded model (CPU side, cached) ───────────────────────────────────────────

/// A controller model prepared for rendering: per-part interleaved vertices +
/// precomputed transform, plus the assembly's bounding centre/radius (used to
/// frame the camera). Built once per model name and shared via `Arc`.
pub struct LoadedModel {
    pub name: String,
    pub parts: Vec<PartData>,
    /// Centre of the assembled model in model space (rotation pivot + look-at).
    pub center: Vec3,
    /// Bounding radius from `center` (camera distance is derived from this).
    pub radius: f32,
    /// The surface each finger dot moves on, mapping normalized touch input
    /// onto the model — `[touch_point1, touch_point2]`. A single-pad controller
    /// gives both the same pad (two fingers on one surface); a two-pad one
    /// (Steam Controller) gives each dot its own. `None` when the model has no
    /// touch area for that dot.
    pub touch_surfaces: [Option<TouchSurface>; 2],
    /// Part indices of `touch_point1` / `touch_point2` (the movable finger dots),
    /// or `None` when the model has no such part.
    pub touch_point_parts: [Option<usize>; 2],
}

/// A touchpad's surface in model space: finger dots rest at `center` and move
/// within `± half` on the pad's own X (width) and Z (depth) axes — the model's,
/// turned by `rot` for a tilted pad.
#[derive(Clone, Copy)]
pub struct TouchSurface {
    pub center: Vec3,
    /// Half-extents `(half_x, half_z)`.
    pub half: glam::Vec2,
    /// The pad's tilt (identity for a flat pad).
    pub rot: Quat,
}

/// Steam Controller grip-sense patches (`left_gripsense` / `right_gripsense`):
/// flat markers buried inside the grips. They draw only while their grip is
/// touched, as the x-ray ghost through the shell.
pub(crate) fn is_grip_sense(part: &str) -> bool {
    part.ends_with("gripsense")
}

/// A finger dot's opacity for how hard it presses (`pressure`, 0..1 over the
/// sensor's range): the pressure itself, floored so a touch too light to
/// register any still shows where the finger is, and solid only at the
/// sensor's full scale. Solid without a pressure reading. The pad's own click
/// highlight is half strength ([`PAD_CLICK_GLOW`]), so the dot, drawn over it,
/// reads at any pressure.
pub(crate) fn touch_dot_alpha(pressure: Option<f32>) -> f32 {
    const MIN: f32 = 0.2;
    pressure.map_or(1.0, |p| MIN + (1.0 - MIN) * p.clamp(0.0, 1.0))
}

/// How brightly a clicked touchpad lights: half, so the finger dot on it is
/// never lost in the pad's highlight.
pub(crate) const PAD_CLICK_GLOW: f32 = 0.5;

/// Live input state that animates the model: touch dots, stick tilt, trigger
/// pull and button presses. Built each frame from the resolved device's live
/// signals (see `controller3d_live` in the viewer).
#[derive(Clone)]
pub struct ControllerLive {
    /// Normalized `[0,1]` touch positions (x = left→right, y = top→bottom);
    /// `None` = that finger is up.
    pub touch: [Option<glam::Vec2>; 2],
    /// How hard each finger presses its pad, `0..1` over the sensor's whole
    /// range (not relative to where the pad clicks: the pad's own highlight
    /// shows the click), on a pad that senses it (the Steam Controller's): the
    /// dot's opacity follows it ([`touch_dot_alpha`]). `None` = no pressure
    /// sensed, a solid dot.
    pub touch_pressure: [Option<f32>; 2],
    /// Stick deflections, each component `-1..1`.
    pub left_stick: glam::Vec2,
    pub right_stick: glam::Vec2,
    /// Analog trigger pulls, `0..1`.
    pub left_trigger: f32,
    pub right_trigger: f32,
    /// Stick click (L3/R3) press amounts, `0..1` — the whole stick sinks and
    /// the cap highlights on press.
    pub left_stick_press: f32,
    pub right_stick_press: f32,
    /// Button press amounts keyed by the mesh part name (e.g. `"a_button"`,
    /// `"dpad_up"`, `"left_bumper"`), `0..1`.
    pub buttons: std::collections::HashMap<String, f32>,
    /// Live LED / lightbar colour (0..1 RGB) relayed onto the `Led` material
    /// group, when the device exposes it on the AutoMap bus. `None` = keep the
    /// group's scheme colour.
    pub led: Option<[f32; 3]>,
    /// Per-part highlight intensity (`0..1`, already time-smoothed with the
    /// node's tail-off) keyed by mesh part name — lights active inputs and fades
    /// them out. Empty = nothing highlighted.
    pub glow: std::collections::HashMap<String, f32>,
    /// Highlight colour (0..1 RGB) for active inputs — from the pinned item's
    /// style `accent` (or the default accent on the node body).
    pub highlight: [f32; 3],
    /// The accent's alpha (0..1), kept separate from [`Self::highlight`] because
    /// the highlight is a colour and the alpha is a setting: how far the
    /// highlight is allowed to bleed onto the part's original colour. It scales
    /// the visible glow AND the x-ray ghost's opacity, so one control fades both
    /// sides. 1 = the stock behaviour.
    pub highlight_alpha: f32,
    /// Momentary slide of the whole model from the pad's linear motion, in
    /// model radii along the renderer's world axes (see `c3d_motion_offset`).
    /// Zero = in place.
    pub offset: glam::Vec3,
    /// The faint glowing CONTOUR: the model's silhouette spread a few pixels
    /// outward in [`Self::highlight`], composited behind the model (the matte
    /// blit's ring taps). 0 = off, the canvas's stock picture; the mappings
    /// preview sets it so the pad reads against a bright game.
    pub contour_glow: f32,
    /// The viewer's X-ray setting: an active input shows through the shell
    /// once less than this share of its facing surface is in view, 0 = never.
    /// `None` = the stock [`GHOST_VIS_LOW`].
    pub xray_visible: Option<f32>,
    /// How an x-ray ghost is drawn — [`XrayStyle`]. Outlining (rather than
    /// filling) keeps each occluded input's own contour, so overlapping face
    /// buttons and a trigger beside a bumper stay separable.
    pub xray_style: XrayStyle,
    /// Per-material-group ghost colours ([`XrayColours`]). A group with no entry
    /// keeps the accent hue-rotated by its input class.
    pub xray_colors: XrayColours,
    /// Apply the per-group ghost colours to the **visible** highlight of those
    /// groups too, overriding [`Self::highlight`] for them.
    pub xray_colors_on_visible: bool,
    /// The ghost's opacity floor and ceiling across a part's activity.
    pub xray_opacity: XrayOpacity,
    /// The trigger pull's exponent for its highlight: `glow = pull^gamma`.
    /// Below 1 lifts small pulls (a tenth of a travel reads as a third), which
    /// is what a lever's first part matters most in; 1 = linear (the stock
    /// picture), above 1 softens the low end. Applied to the pull BEFORE the
    /// tail-off smoothing, so the visible glow, the x-ray ghost's opacity and
    /// the part's press animation all follow the same curve.
    pub trigger_gamma: f32,
    /// Animation clock, seconds, for the ghost hatch drift. A monotonic wall
    /// clock rather than a frame counter, so the drift runs at the same speed at
    /// any frame rate. 0 = frozen (a static hatch).
    ///
    /// f64, and wrapped before it reaches the shader: this is a
    /// seconds-since-startup counter in an overlay app that may run for days,
    /// and f32's spacing passes a frame's worth of drift (1/60 s) after about
    /// eleven and a half days, which would quantise the march to a stutter.
    pub fx_time: f64,
    /// The light this model is shaded by: the direction from a surface point
    /// TOWARD it, in model space, and its power. The defaults are the direction
    /// and strength the shader had hardcoded, so a viewer that sets nothing
    /// looks exactly as it did before there were lights to set.
    pub light_dir: [f32; 3],
    pub light_power: f32,
    /// The light every surface gets however it faces — what the shadow side of a
    /// pad is made of. Down flattens toward a silhouette, up lifts the whole
    /// picture toward flat colour.
    pub ambient: f32,
    /// How each material group is finished and printed, indexed like the
    /// scheme's colours: `gloss`/`polish`/`art`/`marks` per group, so the shell
    /// can be a polished glossy moulding while the grip strips stay matte rubber
    /// and the touchpad carries no artwork at all. The light stays whole-model
    /// — a pad is lit by one lamp, not one per part.
    pub finish: crate::model::material::Finishes,
}

/// How an x-ray ghost is drawn.
///
/// The ghost pass has no depth writes and draws far → near, so a filled ghost is
/// a flat silhouette: two occluded inputs that overlap on screen merge into one
/// shape and read as a single press. The `outline` styles fix that by hollowing
/// the fill; the `fill + contour` variants keep the body and burn a sharpened
/// emissive ring into its edge, which stays legible at a small node size where a
/// hollow contour becomes a hairline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XrayStyle {
    /// Fill the occluded part — the look before the outline effect existed.
    /// Restores it for a patch that wants the old picture.
    Solid,
    /// Keep only the part's silhouette (rim-lit contour), with a dim interior.
    Outline,
    /// Silhouette + a drifting screen-space hatch, its frequency and speed set
    /// by the input's class. The dashing is what marks a shape as "a ghost"
    /// rather than "a button at the back of the pad", and it keeps two
    /// overlapping ghosts separable when their class hues are close.
    OutlineHatch,
    /// Fill + the per-class hatch: the body of the old fill, striped so two
    /// ghosts of one class and two classes both read as dashing.
    FillHatch,
    /// Fill + the pronounced contour ring.
    FillContour,
    /// Fill + pronounced contour + hatch.
    FillContourHatch,
}

/// The default is the fullest outline effect, not [`XrayStyle::Solid`]: the
/// reason the setting exists at all is that a filled ghost turned two occluded
/// inputs into one blob. `Solid` remains one click away for a patch that wants
/// the old look.
impl Default for XrayStyle {
    fn default() -> Self {
        XrayStyle::OutlineHatch
    }
}

impl XrayStyle {
    /// Ghost outline strength 0..1 (the shader's `fx.x`).
    pub fn outline(self) -> f32 {
        match self {
            XrayStyle::Solid | XrayStyle::FillHatch | XrayStyle::FillContour | XrayStyle::FillContourHatch => 0.0,
            XrayStyle::Outline | XrayStyle::OutlineHatch => 1.0,
        }
    }
    /// Ghost hatch strength 0..1 (the shader's `fx.y`).
    pub fn hatch(self) -> f32 {
        match self {
            XrayStyle::OutlineHatch | XrayStyle::FillHatch | XrayStyle::FillContourHatch => 1.0,
            XrayStyle::Solid | XrayStyle::Outline | XrayStyle::FillContour => 0.0,
        }
    }
    /// Pronounced-contour strength 0..1 (the shader's `fx2.x`).
    pub fn contour(self) -> f32 {
        match self {
            XrayStyle::FillContour | XrayStyle::FillContourHatch => 1.0,
            _ => 0.0,
        }
    }
    /// The style a given part's ghost uses. A finger dot always ghosts FILLED:
    /// it is a small sphere, and the outline styles keep a fragment only where
    /// its normal turns edge-on, so seen from behind the pad its front-facing
    /// fragments (`rim ≈ 0`) drop to the outline's dim floor and the dot — the
    /// one mark saying WHERE the finger is — vanishes at exactly the moment its
    /// pad faces away. The pad's own ghost keeps the style and shows the shape.
    pub fn ghost_style(self, is_dot: bool) -> XrayStyle {
        if is_dot {
            XrayStyle::Solid
        } else {
            self
        }
    }
    /// Stable node param value (persisted in the patch).
    ///
    /// 0/1/2 are the three styles as they shipped in 0.18.3 and MUST NOT be
    /// renumbered: they are numbers in saved patches. The fill variants were
    /// added after and take 3..5, which is also why [`Self::ALL`] is in this
    /// order rather than grouped by fill-vs-outline.
    pub fn param(self) -> f64 {
        match self {
            XrayStyle::Solid => 0.0,
            XrayStyle::Outline => 1.0,
            XrayStyle::OutlineHatch => 2.0,
            XrayStyle::FillHatch => 3.0,
            XrayStyle::FillContour => 4.0,
            XrayStyle::FillContourHatch => 5.0,
        }
    }
    /// All styles, in the order the picker lists them and the order
    /// [`Self::param`] numbers them.
    pub const ALL: [XrayStyle; 6] = [
        XrayStyle::Solid,
        XrayStyle::Outline,
        XrayStyle::OutlineHatch,
        XrayStyle::FillHatch,
        XrayStyle::FillContour,
        XrayStyle::FillContourHatch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            XrayStyle::Solid => "fill",
            XrayStyle::Outline => "outline",
            XrayStyle::OutlineHatch => "outline + hatch",
            XrayStyle::FillHatch => "fill + hatch",
            XrayStyle::FillContour => "fill + contour",
            XrayStyle::FillContourHatch => "fill + contour + hatch",
        }
    }
}

/// Per-material-group x-ray ghost colours, as the viewer's node params / pin
/// override store them. A group with no entry falls back to the highlight accent
/// rotated by that group's input class ([`crate::model::material::ghost_hue_deg`]).
#[derive(Debug, Clone, Default)]
pub struct XrayColours {
    /// Which groups the user set a colour for.
    pub set: [bool; crate::model::material::N_GROUPS],
    /// Their colours, 0..1 RGB, indexed by group.
    pub colour: [[f32; 3]; crate::model::material::N_GROUPS],
}

impl XrayColours {
    /// The set colour for a material group, if any.
    pub fn get(&self, group: usize) -> Option<[f32; 3]> {
        self.set.get(group).copied().filter(|on| *on).map(|_| {
            self.colour
                .get(group)
                .copied()
                .unwrap_or([1.0, 0.6, 0.6])
        })
    }
}

/// The x-ray ghost's opacity floor and ceiling, over a part's activity
/// (`0..1` glow): the ghost's alpha is `min + (max - min) * activity`.
///
/// The floor is the point. With it at 0 the old behaviour, a trigger pulled a
/// tenth reads as a tenth of the ghost's alpha, which is nothing at a small node
/// size — the effect was barely visible on a light pull. A floor makes even the
/// lightest activity draw a ghost you can see, while the ceiling keeps the range
/// meaningful so a full pull still reads harder.
#[derive(Debug, Clone, Copy)]
pub struct XrayOpacity {
    pub min: f32,
    pub max: f32,
}

impl Default for XrayOpacity {
    /// A floor of 0.25 so a light trigger pull shows, and a ceiling of 0.60 —
    /// enough to read a full pull through the shell without the ghost turning
    /// into a solid blob. Both are user settings; the full 0..1 range is allowed.
    fn default() -> Self {
        XrayOpacity { min: 0.25, max: 0.60 }
    }
}

impl XrayOpacity {
    /// The ghost alpha for an activity level `glow` (0..1), clamped and ordered.
    ///
    /// The floor is the point: a trigger pulled a tenth used to draw a tenth of
    /// the alpha, which is nothing at a node's usual size. The floor rides a
    /// `fade` that runs to 0 as the input deactivates (below), so a press fades
    /// its ghost out clean rather than stepping to the floor and then cutting.
    pub fn alpha(self, glow: f32) -> f32 {
        let lo = self.min.clamp(0.0, 1.0);
        let hi = self.max.clamp(lo, 1.0);
        (lo + (hi - lo) * glow.clamp(0.0, 1.0)) * Self::fade(glow)
    }

    /// A deactivation fade: 1 through the part of the range where the input is
    /// "on" (a light pull and above), easing to 0 over the last sliver before
    /// the renderer stops drawing the ghost at all (`xg > 0.02`). Without it a
    /// floor makes a releasing part snap from `min` to gone; with it the ghost
    /// fades to invisible, like the visible highlight's own tail-off decay.
    fn fade(glow: f32) -> f32 {
        // Smoothstep(0.02, 0.16, glow): 0 at the draw cutoff, 1 by a light pull.
        let t = ((glow - 0.02) / 0.14).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

impl Default for ControllerLive {
    /// Hand-written rather than derived: `highlight_alpha` must default to
    /// 1.0 (an accent with no alpha cap = the stock look). A derived `Default`
    /// gives `0.0` for an `f32`, which would silently paint no highlight at all
    /// for every caller that builds a live state with `..Default::default()`
    /// (the gyro preview, the tests).
    fn default() -> Self {
        Self {
            touch: [None; 2],
            touch_pressure: [None; 2],
            left_stick: glam::Vec2::ZERO,
            right_stick: glam::Vec2::ZERO,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_stick_press: 0.0,
            right_stick_press: 0.0,
            buttons: Default::default(),
            led: None,
            glow: Default::default(),
            highlight: [0.0, 0.0, 0.0],
            highlight_alpha: 1.0,
            offset: glam::Vec3::ZERO,
            contour_glow: 0.0,
            xray_visible: None,
            xray_style: XrayStyle::default(),
            xray_colors: XrayColours::default(),
            xray_colors_on_visible: false,
            xray_opacity: XrayOpacity::default(),
            // A tenth of a pull reads as about a third of the glow, the point
            // of the setting. A caller that wants the linear picture sets 1.0.
            trigger_gamma: 0.5,
            fx_time: 0.0,
            // The shading this renderer had built into its shader: same light
            // direction, same 0.35 ambient, no specular and no artwork, so
            // existing patches draw exactly as they did.
            light_dir: [0.4, 0.8, 0.45],
            light_power: 1.0,
            ambient: 0.35,
            // The shading this renderer had built into its shader, every group
            // the same: no specular and no artwork, so existing patches draw
            // exactly as they did.
            finish: crate::model::material::Finish::ALL_BASE,
        }
    }
}

impl ControllerLive {
    /// The share of a part's facing surface below which it x-rays.
    fn xray_low(&self) -> f32 {
        self.xray_visible.unwrap_or(GHOST_VIS_LOW).clamp(0.0, 1.0)
    }

    /// Extra model-space transform for a part given its rest transform, or
    /// identity when the part isn't animated. Rotations pivot about the part's
    /// own placement so sticks/triggers hinge in place. Touch points are handled
    /// separately in `prepare` (they also change colour / visibility).
    ///
    /// `pub(crate)` for the same reason `prepare` is: anything that draws over
    /// the model (the mappings overlay's leader lines) has to place its anchor
    /// where the renderer actually put the part, pressed or not.
    pub(crate) fn part_xform(&self, name: &str, part_tf: &Mat4, height: f32) -> Mat4 {
        let n = name.to_ascii_lowercase();
        // Pivot = the part's placed origin (translation column of its transform).
        let pivot = part_tf.w_axis.truncate();
        let about = |r: Quat| {
            Mat4::from_translation(pivot) * Mat4::from_quat(r) * Mat4::from_translation(-pivot)
        };
        // Buttons: depress while held. Bumpers hinge back into the shell (+Z);
        // the rest indent into their top face (−Y). Travel is a fraction of the
        // button's own HEIGHT, so nothing can sink far enough to vanish into
        // the shell — the highlight glow carries most of the feedback anyway.
        //
        // Height rather than the horizontal footprint this used to scale by:
        // footprint barely varies between buttons (every DualSense button
        // measures 0.10-0.14, so `footprint * 0.12` saturated the clamp ceiling
        // for all of them and the scaling did nothing), while height spans 5x
        // over the same set. The shallow Create/Options pair at 0.027 was
        // sinking 43% of its own height against a face button's 27%.
        if let Some(&press) = self.buttons.get(n.as_str()) {
            if press <= 0.001 {
                return Mat4::IDENTITY;
            }
            if n.contains("bumper") {
                return Mat4::from_translation(Vec3::new(0.0, 0.0, 0.04 * press));
            }
            let travel = if height > 1e-4 {
                // 0.25 holds the face buttons at the depth they already had
                // (a_button: 0.045 height -> 0.0113, was 0.0120).
                (height * 0.25).clamp(0.002, 0.012)
            } else {
                0.012
            };
            return Mat4::from_translation(Vec3::new(0.0, -travel * press, 0.0));
        }
        // Sticks: the dome + cap + rim tilt together about the stick base, and
        // the whole assembly sinks on an L3/R3 click.
        let stick = if n == "left_stick" || n == "left_cap" || n == "left_ring" {
            Some((self.left_stick, self.left_stick_press))
        } else if n == "right_stick" || n == "right_cap" || n == "right_ring" {
            Some((self.right_stick, self.right_stick_press))
        } else {
            None
        };
        if let Some((v, press)) = stick {
            const MAX_TILT: f32 = 0.35; // radians at full deflection
            let r = Quat::from_rotation_x(-v.y * MAX_TILT) * Quat::from_rotation_z(-v.x * MAX_TILT);
            let sink = Mat4::from_translation(Vec3::new(0.0, -0.035 * press, 0.0));
            return sink * about(r);
        }
        // Triggers: rotate inward about the hinge (approximated at the part origin).
        let trig = if n == "left_trigger" {
            Some(self.left_trigger)
        } else if n == "right_trigger" {
            Some(self.right_trigger)
        } else {
            None
        };
        if let Some(t) = trig {
            return about(Quat::from_rotation_x(-0.4 * t));
        }
        Mat4::IDENTITY
    }
}

/// Per-part mesh data carried from model loading into the callback.
pub struct PartData {
    /// Part name (`.obj` stem, e.g. `"a_button"`) — used to dispatch animations.
    pub name: String,
    /// Interleaved `[pos.x, pos.y, pos.z, norm.x, norm.y, norm.z]`.
    pub vertices: Vec<f32>,
    /// Texture coordinates for the SAME corners, as `[u, v]` each. A separate
    /// array rather than a wider stride so the (pos, normal) indexing every
    /// other consumer here assumes stays as it is; the GPU binds it as a second
    /// vertex buffer.
    pub uvs: Vec<f32>,
    pub tri_count: usize,
    /// Static model-space transform (position + rotation from `info.txt`).
    pub transform: Mat4,
    /// Material group index (`MaterialGroup as usize`) — selects the part's
    /// colour from the viewer's per-group scheme.
    pub group: usize,
    /// Assembled-space centroid of the part's vertices — with `avg_normal`,
    /// estimates whether the part faces the camera (x-ray gating).
    pub centroid: Vec3,
    /// Assembled-space average outward normal (normalized; ZERO if degenerate).
    pub avg_normal: Vec3,
    /// Assembled-space vertical extent — scales the press travel so a button
    /// never sinks further than a fraction of its own height.
    pub height: f32,
    /// Evenly-strided `(position, normal)` samples in LOCAL space (the same
    /// space as `vertices`, i.e. before `transform`), capped at
    /// `VIS_SAMPLES_PER_PART`. The x-ray visibility test projects these against
    /// a depth prepass on the CPU; keeping them local means the exact same
    /// `model_m` the renderer builds for the part applies unchanged, animation
    /// included.
    pub samples: Vec<(Vec3, Vec3)>,
    /// A flat, one-sided marker (a finger's touch dot, a grip-sense patch): one
    /// plane, a single baked normal, no thickness. The visibility test normally
    /// culls samples whose normal faces away from the camera, because those
    /// describe a solid's far side. A flat marker seen edge-on-from-behind has
    /// ONLY away-facing samples — every one is culled, the fraction comes back
    /// `None` (unmeasurable), and the latch holds "visible", so it never ghosts
    /// from the back. Two-sided parts count every in-frame sample from both
    /// faces and let the depth test alone decide, which is what makes the dot
    /// read as hidden (and ghost) when its pad faces away.
    pub two_sided: bool,
}

/// How many surface points represent a part in the visibility test. The measure
/// is a ratio, so precision comes from spread rather than count — a couple of
/// hundred points put the sampling error well under the gap between the
/// hysteresis thresholds, and the whole model then costs a few thousand point
/// transforms per measurement.
const VIS_SAMPLES_PER_PART: usize = 192;

// ── Render target format ──────────────────────────────────────────────────────

/// The surface/target format eframe actually negotiated, captured once at app
/// startup from the `RenderState`. The controller pipeline must be built with
/// this exact format or wgpu rejects the draw ("Render pipeline targets are
/// incompatible with render pass"). Backends differ — DX12 gave `Bgra8Unorm`
/// here, not the sRGB variant we assumed — so we never hardcode it.
static TARGET_FORMAT: OnceLock<wgpu::TextureFormat> = OnceLock::new();

/// Record the render target format (call once, from `FlexInputApp::new`).
pub fn set_target_format(fmt: wgpu::TextureFormat) {
    let _ = TARGET_FORMAT.set(fmt);
}

/// The captured target format, defaulting to BGRA8 sRGB if it was never set
/// (e.g. a non-wgpu render backend), which is the common desktop surface.
fn target_format() -> wgpu::TextureFormat {
    TARGET_FORMAT
        .get()
        .copied()
        .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb)
}

/// Multisample count for the 3D viewer's edges, from Settings → Appearance
/// (`c3d_msaa`; see [`crate::settings::Msaa`]).
///
/// `1` is the old behaviour: the model is drawn straight into egui's own render
/// pass, whose attachments are single-sample, so a shell edge is a staircase of
/// whole pixels. Above 1 the model is instead rendered into a MULTISAMPLED
/// offscreen colour+depth pair which the pass resolves into a single-sample
/// image, and `paint` composites that image (the same route the widget matte
/// already used for a faded viewer). An edge covering 3 of 4 samples then reads
/// as 75% coverage instead of all-or-nothing — a smooth silhouette.
///
/// 4 is the level the WebGPU spec guarantees for both the colour format and
/// [`CONTROLLER_DEPTH_FORMAT`](crate::model::pipeline::CONTROLLER_DEPTH_FORMAT),
/// so no capability probe is needed; a driver that still dislikes it can be put
/// back to `1` from Settings without a restart.
static C3D_MSAA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(4);

/// Record the 3D viewer's edge smoothing (Settings, applied live: the pipeline
/// and the offscreen target rebuild themselves on the next frame).
pub fn set_msaa_samples(n: u32) {
    C3D_MSAA.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// The current smoothing level, snapped to a sample count wgpu accepts (a power
/// of two, 1 = off).
pub(crate) fn msaa_samples() -> u32 {
    match C3D_MSAA.load(std::sync::atomic::Ordering::Relaxed) {
        0 | 1 => 1,
        2 => 2,
        8 => 8,
        _ => 4,
    }
}

// ── Model cache + loader ──────────────────────────────────────────────────────

/// Process-wide cache of parsed models. `None` marks a name that failed to load
/// so we don't retry the disk read every frame.
static MODEL_CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<LoadedModel>>>>> = OnceLock::new();

fn model_cache() -> &'static Mutex<HashMap<String, Option<Arc<LoadedModel>>>> {
    MODEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Resolve the `app/assets/models` directory at runtime. Tries next to the exe
/// (shipped layout) and the working directory (dev / `cargo run` from the
/// workspace root); first existing wins.
pub fn models_base_dir() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join("assets").join("models"));
            // Walk up from the exe so `target/debug/flexinput.exe` (run
            // directly, not via `cargo run`) still finds the workspace's
            // `app/assets/models` two levels up.
            let mut anc = Some(dir);
            for _ in 0..5 {
                let Some(d) = anc else { break };
                cands.push(d.join("app").join("assets").join("models"));
                cands.push(d.join("assets").join("models"));
                anc = d.parent();
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join("app").join("assets").join("models"));
        cands.push(cwd.join("assets").join("models"));
    }
    cands.into_iter().find(|p| p.is_dir())
}

/// Optional user-provided models directory (global setting). Folders inside it
/// follow the same structure as the bundled ones (`<Name>/info.txt` + `.obj`s
/// + optional `colors.fxcol`); a same-named folder OVERRIDES the bundled model.
static USER_MODELS_DIR: OnceLock<std::sync::RwLock<Option<PathBuf>>> = OnceLock::new();

fn user_models_lock() -> &'static std::sync::RwLock<Option<PathBuf>> {
    USER_MODELS_DIR.get_or_init(|| std::sync::RwLock::new(None))
}

/// Set (or clear) the user models directory. Clears the model + scheme caches
/// so newly added models appear without an app restart.
pub fn set_user_models_dir(dir: Option<PathBuf>) {
    if let Ok(mut w) = user_models_lock().write() {
        *w = dir.filter(|d| d.is_dir());
    }
    if let Ok(mut c) = model_cache().lock() {
        c.clear();
    }
    crate::model::material::clear_scheme_cache();
}

pub(crate) fn user_models_dir() -> Option<PathBuf> {
    user_models_lock().read().ok()?.clone()
}

/// The on-disk folder a model's files live in, if it has one: the user models
/// directory first, then the dev assets folder. `None` when the model only
/// exists in the binary's embedded copy — which is where a shipped build's
/// models live, and nothing can be written into it. This is where a texture
/// added from the viewer goes, beside the `textures/` files the artwork lookup
/// already reads.
pub fn model_write_dir(model: &str) -> Option<PathBuf> {
    match model_src_for(model)? {
        ModelSrc::Dir(d) => Some(d),
        ModelSrc::Embedded => None,
    }
}

/// All model roots, user directory first (so user models override bundled).
fn model_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(u) = user_models_dir() {
        out.push(u);
    }
    if let Some(b) = models_base_dir() {
        out.push(b);
    }
    out
}

/// The whole `app/assets/models` tree embedded at COMPILE time — the binary
/// always carries the models it was built with (like the SVG assets). No
/// model names are hardcoded: whatever folders exist get bundled. On-disk
/// sources (user dir, then the dev assets folder) override the embedded copy,
/// so models stay editable during development without a rebuild... of assets.
static EMBEDDED_MODELS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../app/assets/models");

/// Where a model's files come from, in priority order: user dir → dev assets
/// on disk → embedded copy.
pub(crate) enum ModelSrc {
    Dir(PathBuf),
    Embedded,
}

/// Resolve the source tier for model `name`.
pub(crate) fn model_src_for(name: &str) -> Option<ModelSrc> {
    for d in model_dirs() {
        let p = d.join(name);
        if p.join("info.txt").is_file() {
            return Some(ModelSrc::Dir(p));
        }
    }
    if EMBEDDED_MODELS
        .get_file(format!("{name}/info.txt"))
        .is_some()
    {
        return Some(ModelSrc::Embedded);
    }
    None
}

/// Read a text file belonging to model `name` through the source tiers.
pub(crate) fn model_file(name: &str, file: &str) -> Option<String> {
    match model_src_for(name)? {
        ModelSrc::Dir(p) => std::fs::read_to_string(p.join(file)).ok(),
        ModelSrc::Embedded => EMBEDDED_MODELS
            .get_file(format!("{name}/{file}"))?
            .contents_utf8()
            .map(str::to_string),
    }
}

/// The same for a BINARY file. `model_file` goes through `read_to_string` and
/// `contents_utf8`, either of which quietly refuses a PNG rather than returning
/// it, so artwork has its own reader.
pub(crate) fn model_file_bytes(name: &str, file: &str) -> Option<Vec<u8>> {
    match model_src_for(name)? {
        ModelSrc::Dir(p) => std::fs::read(p.join(file)).ok(),
        ModelSrc::Embedded => EMBEDDED_MODELS
            .get_file(format!("{name}/{file}"))?
            .contents()
            .to_vec()
            .into(),
    }
}

/// Every image a model carries for the detail pass, as
/// `(path within the model folder, size, modified)`, tier by tier in the same
/// order [`model_src_for`] prefers, so the first match for a part wins.
///
/// Listing rather than probing one candidate at a time is deliberate: a model
/// has thirty-odd parts and each would otherwise ask for three files' metadata
/// every second. Two directory reads cover the lot, and a user dropping a
/// texture into the folder shows up on the next listing.
///
/// The embedded tier has no timestamps, so its entries carry their length and a
/// zero time: what changes an embedded texture is a new binary, and that changes
/// the length.
pub(crate) fn model_artwork_listing(model: &str) -> Vec<(String, u64, u64)> {
    const IMG: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "svg"];
    let is_img = |n: &str| {
        n.rsplit('.').next().is_some_and(|e| IMG.contains(&e.to_ascii_lowercase().as_str()))
    };
    // Names are folded to lower case so a `Top_Shell.PNG` next to a
    // `top_shell.obj` matches the way it does on a case-insensitive disk.
    let key = |sub: &str, name: &str| {
        if sub.is_empty() { name.to_ascii_lowercase() } else { format!("{sub}/{}", name.to_ascii_lowercase()) }
    };
    let mut out = Vec::new();
    for d in model_dirs() {
        let root = d.join(model);
        if !root.join("info.txt").is_file() {
            continue;
        }
        for sub in ["", "textures"] {
            let Ok(rd) = std::fs::read_dir(if sub.is_empty() { root.clone() } else { root.join(sub) }) else {
                continue;
            };
            for e in rd.flatten() {
                let Ok(meta) = e.metadata() else { continue };
                let name = e.file_name().to_string_lossy().to_string();
                if !meta.is_file() || !is_img(&name) {
                    continue;
                }
                let when = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push((key(sub, &name), meta.len(), when));
            }
        }
    }
    for sub in ["", "textures"] {
        let dir = if sub.is_empty() {
            EMBEDDED_MODELS.get_dir(model)
        } else {
            EMBEDDED_MODELS.get_dir(format!("{model}/{sub}"))
        };
        let Some(dir) = dir else { continue };
        for f in dir.files() {
            let name = f.path().file_name().and_then(|n| n.to_str()).unwrap_or("");
            if is_img(name) {
                out.push((key(sub, name), f.contents().len() as u64, 0));
            }
        }
    }
    out
}

/// Names of every controller model folder available (those containing an
/// `info.txt`), across the user + disk + embedded roots, sorted and
/// de-duplicated. Drives the node's model-override dropdown.
pub fn available_models() -> Vec<String> {
    let mut set = std::collections::BTreeSet::new();
    for base in model_dirs() {
        if let Ok(rd) = std::fs::read_dir(&base) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() && p.join("info.txt").is_file() {
                    if let Some(n) = e.file_name().to_str() {
                        set.insert(n.to_string());
                    }
                }
            }
        }
    }
    for d in EMBEDDED_MODELS.dirs() {
        let has_info = d
            .files()
            .any(|f| f.path().file_name().is_some_and(|n| n == "info.txt"));
        if has_info {
            if let Some(n) = d.path().file_name().and_then(|n| n.to_str()) {
                set.insert(n.to_string());
            }
        }
    }
    set.into_iter().collect()
}

/// Load a model by folder name, caching the result (including failures).
pub fn load_model_cached(name: &str) -> Option<Arc<LoadedModel>> {
    if name.is_empty() {
        return None;
    }
    if let Some(hit) = model_cache().lock().ok()?.get(name) {
        return hit.clone();
    }
    let loaded = build_loaded_model(name);
    if let Ok(mut c) = model_cache().lock() {
        c.insert(name.to_string(), loaded.clone());
    }
    loaded
}

fn build_loaded_model(name: &str) -> Option<Arc<LoadedModel>> {
    model_src_for(name)?; // no source at all → cache the failure
    let read = |f: &str| model_file(name, f);
    let model = crate::model::obj::load_controller_model_with(&read, name.to_string()).ok()?;

    let mut parts = Vec::with_capacity(model.parts.len());
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    // Bounding box of the touchpad mesh itself — the true surface the finger
    // dots must stay within (far more reliable than baked-in numbers).
    let mut pad_min = Vec3::splat(f32::INFINITY);
    let mut pad_max = Vec3::splat(f32::NEG_INFINITY);
    // Each dot's touch area as its info.txt block gives it (`None` without a
    // size), and where it rests.
    let mut touch_info: [Option<TouchSurface>; 2] = [None, None];
    let mut touch_rest: [Option<Vec3>; 2] = [None, None];
    let mut touch_point_parts: [Option<usize>; 2] = [None, None];
    for (idx, p) in model.parts.iter().enumerate() {
        let tf = part_transform(p.pos, p.rot);
        let lname = p.name.to_ascii_lowercase();
        let is_touchpad = lname == "touchpad" || lname.starts_with("touchpad");
        let v = &p.mesh.vertices;
        let mut i = 0;
        let mut pos_sum = Vec3::ZERO;
        let mut nrm_sum = Vec3::ZERO;
        let mut n_verts = 0u32;
        let mut p_min = Vec3::splat(f32::INFINITY);
        let mut p_max = Vec3::splat(f32::NEG_INFINITY);
        while i + 5 < v.len() {
            let world = tf.transform_point3(Vec3::new(v[i], v[i + 1], v[i + 2]));
            min = min.min(world);
            max = max.max(world);
            p_min = p_min.min(world);
            p_max = p_max.max(world);
            if is_touchpad {
                pad_min = pad_min.min(world);
                pad_max = pad_max.max(world);
            }
            pos_sum += world;
            nrm_sum += tf.transform_vector3(Vec3::new(v[i + 3], v[i + 4], v[i + 5]));
            n_verts += 1;
            i += 6;
        }
        // Vertical extent (assembled space, Y up) — scales the press travel so
        // the shallow menu buttons and the near-flat stick caps sink in
        // proportion to how tall they actually are.
        let height = if n_verts > 0 { p_max.y - p_min.y } else { 0.0 };
        let centroid = if n_verts > 0 { pos_sum / n_verts as f32 } else { Vec3::ZERO };
        let avg_normal = if nrm_sum.length_squared() > 1e-8 {
            nrm_sum.normalize()
        } else {
            Vec3::ZERO
        };
        // Record the movable touch-point dots and the touch area baked into
        // their info.txt blocks (see `touch_surfaces` below for which wins).
        if lname.starts_with("touch_point") {
            let slot = if lname.ends_with('2') { 1 } else { 0 };
            touch_point_parts[slot] = Some(idx);
            touch_rest[slot] = Some(p.pos);
            touch_info[slot] = p.extent.map(|half| TouchSurface { center: p.pos, half, rot: p.touch_rot });
        }
        // Surface samples for the x-ray visibility test: stride the vertex list
        // so the points spread over the whole part instead of clustering in
        // whichever region the exporter happened to emit first.
        let samples = {
            let n_v = v.len() / 6;
            let stride = (n_v / VIS_SAMPLES_PER_PART).max(1);
            (0..n_v)
                .step_by(stride)
                .take(VIS_SAMPLES_PER_PART)
                .map(|k| {
                    let b = k * 6;
                    (
                        Vec3::new(v[b], v[b + 1], v[b + 2]),
                        Vec3::new(v[b + 3], v[b + 4], v[b + 5]),
                    )
                })
                .collect()
        };
        parts.push(PartData {
            name: p.name.clone(),
            vertices: p.mesh.vertices.clone(),
            uvs: p.mesh.uvs.clone(),
            tri_count: p.mesh.tri_count,
            transform: tf,
            group: crate::model::material::group_for_part(&p.name) as usize,
            centroid,
            avg_normal,
            height,
            samples,
            two_sided: lname.starts_with("touch_point") || is_grip_sense(&p.name),
        });
    }

    // Two dots resting apart sit on two separate pads (Steam Controller: one
    // finger per pad), and only each dot's own info.txt block knows its pad's
    // size and tilt. Otherwise both fingers share one pad: prefer the measured
    // touchpad box, falling back to the info.txt extents.
    let two_pads = matches!(touch_rest, [Some(a), Some(b)] if a.distance(b) > 1e-3);
    let touch_surfaces = if two_pads {
        touch_info
    } else {
        let fallback = touch_info[0].or(touch_info[1]);
        let shared = if pad_min.x.is_finite() && pad_max.x.is_finite() {
            Some(TouchSurface {
                center: (pad_min + pad_max) * 0.5,
                half: glam::Vec2::new((pad_max.x - pad_min.x) * 0.5, (pad_max.z - pad_min.z) * 0.5),
                rot: fallback.map_or(Quat::IDENTITY, |s| s.rot),
            })
        } else {
            fallback
        };
        [shared, shared]
    };

    let (center, radius) = if min.x.is_finite() && max.x.is_finite() {
        let c = (min + max) * 0.5;
        ((c), (max - c).length().max(1e-3))
    } else {
        (Vec3::ZERO, 1.0)
    };

    Some(Arc::new(LoadedModel {
        name: name.to_string(),
        parts,
        center,
        radius,
        touch_surfaces,
        touch_point_parts,
    }))
}

/// Models for connected pads their device id doesn't identify, keyed by id.
/// An SDL pad's id names only its kind (`sdl:generic:<serial>`), so a Steam
/// Controller reads like any other generic pad; the app hands over each pad's
/// USB ids instead ([`note_device_models`]).
static DEVICE_MODELS: OnceLock<std::sync::RwLock<HashMap<String, &'static str>>> = OnceLock::new();

/// The model for a pad by its USB vendor / product id, where that's the only
/// way to tell it apart.
fn model_for_vid_pid(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        // Steam Controller (2nd gen, "Triton") and its dongles — the range
        // `automap::capacitive_misc_mask` knows its grips by.
        (0x28DE, 0x1302..=0x1305) => Some("Steam Controller"),
        _ => None,
    }
}

/// Record the connected pads' USB ids `(device id, vid, pid)` for
/// [`model_for_device`]. Called every frame with the current device list;
/// writes only when the result changes.
pub fn note_device_models<'a>(devices: impl IntoIterator<Item = (&'a str, u16, u16)>) {
    let lock = DEVICE_MODELS.get_or_init(Default::default);
    let fresh: Vec<(&str, &'static str)> = devices
        .into_iter()
        .filter_map(|(id, vid, pid)| model_for_vid_pid(vid, pid).map(|m| (id, m)))
        .collect();
    let unchanged = lock.read().is_ok_and(|known| {
        known.len() == fresh.len() && fresh.iter().all(|(id, m)| known.get(*id) == Some(m))
    });
    if !unchanged {
        if let Ok(mut known) = lock.write() {
            *known = fresh.into_iter().map(|(id, m)| (id.to_string(), m)).collect();
        }
    }
}

/// True for a connected pad its USB ids name as a Steam Controller. Its id reads
/// `sdl:generic:<serial>`, so nothing that goes by the id's slug can tell.
pub fn is_steam_controller(dev_id: &str) -> bool {
    DEVICE_MODELS
        .get()
        .and_then(|lock| lock.read().ok()?.get(dev_id).copied())
        == Some("Steam Controller")
}

/// The model a connected pad's USB ids actually name, or `None` when nothing
/// identifies it - which is exactly the case where [`model_for_device`] has to
/// guess a skin from the device id and lands on the Xbox pad. The mappings preview
/// asks so an unnamed pad can be drawn on a model that carries parts for every
/// input it publishes, instead of one that has to leave some of them unanchored.
pub fn noted_model(dev_id: &str) -> Option<&'static str> {
    DEVICE_MODELS
        .get()
        .and_then(|lock| lock.read().ok()?.get(dev_id).copied())
}

/// What a pin is called while a Steam Controller is connected: `(full, short)`,
/// for the pins it has names of its own for. Pickers and chips name a pin without
/// saying whose it is, so this goes by whether one is connected at all.
pub fn connected_pad_pin_names(pin: &str) -> Option<(&'static str, &'static str)> {
    let names = flexinput_core::automap::steam_controller_pin_names(pin)?;
    let connected = DEVICE_MODELS.get()?.read().ok()?.values().any(|m| *m == "Steam Controller");
    connected.then_some(names)
}

/// Best-guess model folder for a connected device id, used when the node's
/// model override is left on "auto". Falls back to any available model when the
/// preferred one isn't present.
pub fn model_for_device(dev_id: &str) -> String {
    let noted = DEVICE_MODELS
        .get()
        .and_then(|lock| lock.read().ok()?.get(dev_id).copied());
    if let Some(want) = noted {
        return pick_available(want);
    }
    // A Joy-Con half before the skin: its id names no "switch" at all
    // (`jc2:joycon2_l:<address>`, `sdl:joycon_l:<serial>`), so it fell
    // through to the Xbox model.
    use crate::canvas::remapper_icons::{joycon_half, JoyConHalf};
    let want = match joycon_half(dev_id) {
        Some(JoyConHalf::Left) => "Left Joycon",
        Some(JoyConHalf::Right) => "Right Joycon",
        // joycond's pair is both halves as one pad.
        None if crate::canvas::remapper_icons::phys_pad_slug(dev_id) == Some("joycon_pair") => "Joycon Grip",
        None => match skin_from_device_id(dev_id) {
            Skin::Playstation => "DualSense",
            Skin::SwitchPro => "Switch Pro",
            _ => "Xbox One",
        },
    };
    pick_available(want)
}

/// The model for everything behind a bus, top port first: both Joy-Con
/// halves combined are the Grip; anything else is its top device's model.
pub fn model_for_devices(dev_ids: &[String]) -> Option<String> {
    use crate::canvas::remapper_icons::{joycon_half, JoyConHalf};
    let halves: Vec<_> = dev_ids.iter().filter_map(|d| joycon_half(d)).collect();
    if halves.contains(&JoyConHalf::Left) && halves.contains(&JoyConHalf::Right) {
        return Some(pick_available("Joycon Grip"));
    }
    dev_ids.first().map(|d| model_for_device(d))
}

/// The model drawn for a pad nothing names - nothing wired, or a trace that can't reach
/// it: the Xbox pad, as a device the skin can't place gets (`model_for_device`). It was
/// whichever model sorted first, the DualSense.
pub fn default_model() -> String {
    pick_available("Xbox One")
}

fn pick_available(want: &str) -> String {
    let avail = available_models();
    if avail.iter().any(|m| m == want) {
        want.to_string()
    } else {
        avail.into_iter().next().unwrap_or_else(|| want.to_string())
    }
}

// ── Render callback ───────────────────────────────────────────────────────────

/// Marks which model the cached GPU buffers belong to, so buffers are rebuilt
/// when the node switches models.
/// Per-viewer GPU buffers, keyed by [`MeshRenderState::instance`].
///
/// ⭐ **`CallbackResources` is a type-map shared by EVERY callback in a frame**,
/// so a single `Vec<PartBuffers>` slot is one set of buffers for the whole
/// application. Two 3D viewers on screen together each wrote their orientation
/// into those same per-part uniforms during `prepare`, and both then painted
/// from whichever prepared last — so both showed one viewer's pose, and panning
/// one off-screen "fixed" the other.
///
/// The model name is kept per instance too: two viewers showing DIFFERENT
/// models previously thrashed the shared slot, rebuilding every frame.
#[derive(Default)]
struct ModelBuffers(HashMap<u64, InstanceBuffers>);

struct InstanceBuffers {
    model: String,
    /// The artwork fingerprint these parts' bind groups point at: a part's
    /// texture is bound into its bind group, so a new artwork plan means these
    /// buffers are rebuilt.
    artwork: u64,
    parts: Vec<PartBuffers>,
}

/// The sample count the cached [`ControllerPipeline`] was built for. The setting
/// can change while the app runs, and a pipeline may only draw into attachments
/// of its own sample count, so a different number means the pipeline AND every
/// buffer built against its bind-group layouts are dropped and rebuilt.
struct PipelineSamples(u32);

/// A complete 3D mesh render callback built from a loaded model + orientation.
pub struct MeshRenderState {
    /// Stable per-viewer id — see [`ModelBuffers`].
    pub instance: u64,
    pub model: Arc<LoadedModel>,
    /// Whole-assembly orientation (from gyro quaternion integration).
    pub orientation: Quat,
    /// The node's FULL intended rect in egui points. Camera aspect + framing use
    /// this, so the model keeps the size it would have if fully on-screen.
    pub full_rect: egui::Rect,
    /// The VISIBLE sub-rect actually painted into (full ∩ clip). Rendering into
    /// this sub-region with the full-rect projection makes the model CROP at the
    /// frame edge (like any other UI element) instead of shrinking to fit. Equal
    /// to `full_rect` when the node is entirely on-screen.
    pub vis_rect: egui::Rect,
    /// Per-group base colours (linear-ish 0..1 RGBA — alpha < 1 renders the
    /// group as translucent plastic), indexed by `PartData.group`.
    pub scheme: [[f32; 4]; crate::model::material::N_GROUPS],
    /// Whole-model opacity (0..1) for the 2D composite (overlay transparency).
    pub global_alpha: f32,
    /// Camera elevation above the horizontal, in radians (0 = level/front view,
    /// larger = more overhead). Set from the viewer's `cam_pitch` param.
    pub cam_pitch: f32,
    /// Live input state: touch dots, stick tilt, trigger pull, button presses.
    pub live: ControllerLive,
    /// Widget composite alpha (0..1): fades the whole rendered controller as a
    /// 2D image (overlay style), independent of `global_alpha` see-through.
    pub composite: f32,
    /// Shared render pipeline — created lazily on first prepare().
    pub pipeline: Option<Arc<ControllerPipeline>>,
}

/// X-ray draw lists, computed in `prepare` and consumed in `paint` via the
/// shared `CallbackResources` (the same single-model slot the GPU buffers
/// use). `ghosts` are the off-view active parts in painter's order (farthest
/// first — the ghost pass has no depth writes). `translucent` are the parts
/// whose material alpha < 1, excluded from the opaque pass and drawn far→near
/// with blending (depth-tested, no writes). `dots` are the touched finger
/// dots, drawn last of all with blending: a dot is see-through by its press,
/// so it composites over its pad, over any ghost, and once only (a second
/// draw would thicken it).
///
/// Ghosts draw OVER the parts in front of them, active ones included, and a
/// `restore` pass re-draws the active parts that are measurably IN VIEW after
/// the ghosts, so the two rules balance: a hidden input's ghost is allowed
/// across a nearer active input's pixels (both read, which is what the effect
/// is for), while an occluder you can actually see keeps its own highlight
/// clean and is not painted over by a ghost that was never entitled to it.
/// The SHELL is never restored — it is not active, and ghosting through inert
/// plastic is the effect's whole point.
#[derive(Default)]
struct XrayOrder {
    ghosts: Vec<usize>,
    /// Active parts measured as IN VIEW, re-drawn after the ghosts to reclaim
    /// their own pixels (see the type's doc comment).
    restore: Vec<usize>,
    translucent: Vec<usize>,
    dots: Vec<usize>,
}

impl XrayOrder {
    /// Which parts the opaque pass skips: the translucent ones and the dots.
    fn drawn_late(&self, n: usize) -> Vec<bool> {
        let mut v = vec![false; n];
        for &i in self.translucent.iter().chain(&self.dots) {
            if let Some(s) = v.get_mut(i) {
                *s = true;
            }
        }
        v
    }
}

/// Offscreen target for the widget matte: when composite alpha < 1 the
/// controller renders into this texture in `prepare`, and `paint` composites
/// the finished 2D image at the matte alpha (a true image fade — no
/// see-through layering artifacts).
///
/// With edge smoothing on (`msaa > 1`) the same target is also the model's only
/// route to the screen, multisampled: the pass writes `msaa` samples per pixel
/// and resolves them into `color_view`, which is what `paint` samples. With it
/// off there is no multisampled attachment at all, and `color_view` is both.
struct MatteTarget {
    /// The single-sample image the blit samples: the resolve target, or the
    /// attachment itself when there is no MSAA.
    color_view: wgpu::TextureView,
    /// The multisampled colour attachment, `None` when `msaa == 1`.
    ms_color_view: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
    size: (u32, u32),
    /// The sample count `size` was built for: changing it rebuilds the target.
    msaa: u32,
    alpha_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Whether this frame's `paint` should composite from the matte target.
struct MatteActive(bool);

/// The artwork this model's parts are drawn with, resolved and uploaded once and
/// then kept until the settings or the model's image files move.
///
/// A part's texture sits in its BIND GROUP, so any change here rebuilds that
/// part's GPU buffers too. That is rare — a file dropped into the model's
/// folder, the detail pass switched on — and a rebuild is a few hundred
/// kilobytes, so the frame path pays nothing for the option.
struct ArtworkSet {
    /// Per part, in `LoadedModel::parts` order: the uploaded artwork (`None`
    /// draws the part plain), and whether it is PRINTED — inked in a tone of the
    /// part's own colour, the way an input mark is — rather than PAINTED with the
    /// artwork's own colours.
    parts: Vec<(Option<Arc<crate::model::texture::Artwork>>, bool)>,
    /// A fingerprint of everything this was built from: the model, the settings
    /// that choose artwork, and the model's image files.
    fingerprint: u64,
    /// The settings half on its own, so flipping a switch rebuilds at once while
    /// the disk is only re-read on the slower clock.
    settings: u64,
    /// When the files were last listed, so the probe runs about once a second
    /// rather than sixty times.
    looked: std::time::Instant,
}

#[derive(Default)]
struct InstanceArtwork(HashMap<u64, Arc<ArtworkSet>>);

/// Uploaded artwork by key, shared across every viewer: one pad's shell texture
/// on two canvases is one texture, and a glyph is one texture for every part of
/// that family. A `None` entry is an artwork that failed to load, so a broken
/// file is not decoded again every second.
#[derive(Default)]
struct ArtworkCache(HashMap<String, Option<Arc<crate::model::texture::Artwork>>>);

/// How much of a texture the model is drawn with is a uniform, so only turning
/// the pass off or on belongs in the plan's fingerprint: which groups want
/// artwork at all, and which of those are allowed the family's marks. The
/// amounts (gloss, polish, how much artwork) are uniforms, read every frame,
/// and never rebuild anything.
fn artwork_settings(model: &str, finish: &crate::model::material::Finishes) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    model.hash(&mut h);
    for f in finish.iter() {
        (f.art > 0.001).hash(&mut h);
        f.marks.hash(&mut h);
    }
    h.finish()
}

/// How far inside the artwork a printed mark's own projection stays: the
/// margin on each side that keeps a mark off the texture's edge (and therefore
/// off whatever tiling an edge could reach). The glyphs land inset in their own
/// box already, so this only has to absorb a part's side walls, which project
/// into the same footprint as its face.
const MARK_PAD: f32 = 0.06;

/// The settings plus every image the model carries: a changed length or
/// timestamp is a texture the user edited in place, which is the only way to
/// notice without watching the disk every frame.
fn artwork_fingerprint(
    model: &str,
    finish: &crate::model::material::Finishes,
    listing: &[(String, u64, u64)],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    artwork_settings(model, finish).hash(&mut h);
    for (name, len, when) in listing {
        name.hash(&mut h);
        len.hash(&mut h);
        when.hash(&mut h);
    }
    h.finish()
}

/// Decode, rasterize and upload one artwork: a file from the model's folder, or
/// the pad family's own mark for a part, cut from the same SVG the mapping cards
/// draw, or a legend word set in type. `g` is the group the part belongs to,
/// which is what sizes a legend word (`material::legend_size`): a shoulder's
/// lettering and a paddle's are not the same shape of problem.
fn load_artwork(
    device: &wgpu::Device,
    queue: &Queue,
    model: &str,
    label: &str,
    name: &str,
    g: crate::model::material::MaterialGroup,
) -> Option<Arc<crate::model::texture::Artwork>> {
    let (w, h, rgba) = if name.starts_with("glyph:") || name.starts_with("text:") {
        crate::model::texture::raster_family_mark(model, name, g)?
    } else if name.ends_with(".svg") {
        // A vector the user put in the folder: rasterized whole, never cut or
        // recovered — the drawing's own alpha is the mark when it prints, and its
        // own colours when it paints.
        let bytes = model_file_bytes(model, name)?;
        crate::model::texture::raster_svg(&bytes, 512)?
    } else {
        let bytes = model_file_bytes(model, name)?;
        crate::model::texture::decode_image(&bytes)?
    };
    Some(Arc::new(crate::model::texture::upload(device, queue, label, &rgba, w, h)?))
}

/// Resolve which artwork each part of `model` draws with, uploading what is new,
/// and hand back the set this frame binds. Called once a frame, but it re-lists
/// the model's files at most once a second and uploads each image at most once
/// per device, so the cost is a hash of a short list.
fn prepare_artwork(
    res: &mut CallbackResources,
    device: &wgpu::Device,
    queue: &Queue,
    model: &LoadedModel,
    instance: u64,
    finish: &crate::model::material::Finishes,
) -> Arc<ArtworkSet> {
    use std::time::{Duration, Instant};
    let detail_on = finish.iter().any(|f| f.art > 0.001);
    let settings = artwork_settings(&model.name, finish);
    if res.get::<InstanceArtwork>().is_none() {
        res.insert(InstanceArtwork::default());
    }
    let slot = res.get_mut::<InstanceArtwork>().expect("just inserted");
    if !detail_on {
        // The detail pass is off: nothing is listed, rasterized, uploaded or
        // bound, and every part draws with its plain colour.
        let off = Arc::new(ArtworkSet {
            parts: Vec::new(),
            fingerprint: 0,
            settings,
            looked: Instant::now(),
        });
        slot.0.insert(instance, off.clone());
        return off;
    }
    // The cheap way out: the settings are the same and the files were looked at
    // a moment ago, so the plan still stands and no directory is touched.
    if let Some(cur) = slot.0.get(&instance) {
        if cur.settings == settings && cur.looked.elapsed() < Duration::from_secs(1) {
            return cur.clone();
        }
    }
    let listing = model_artwork_listing(&model.name);
    let fingerprint = artwork_fingerprint(&model.name, finish, &listing);
    if let Some(cur) = slot.0.get(&instance) {
        if cur.fingerprint == fingerprint {
            // Same files, same settings: only the clock moved. Keep the plan and
            // its textures, and note when we last looked.
            let kept = Arc::new(ArtworkSet {
                parts: cur.parts.clone(),
                fingerprint,
                settings,
                looked: Instant::now(),
            });
            slot.0.insert(instance, kept.clone());
            return kept;
        }
    }
    if res.get::<ArtworkCache>().is_none() {
        res.insert(ArtworkCache::default());
    }
    let cache = res.get_mut::<ArtworkCache>().expect("just inserted");
    let mut parts = Vec::with_capacity(model.parts.len());
    for p in model.parts.iter() {
        let group = crate::model::material::MaterialGroup::from_index(p.group);
        let gkey = group.key();
        let lname = p.name.to_ascii_lowercase();
        // A group with no artwork wants none: its part binds the blank, and
        // nothing is listed against it, decoded for it or uploaded for it.
        let f = finish[p.group.min(crate::model::material::N_GROUPS - 1)];
        if f.art <= 0.001 {
            parts.push((None, false));
            continue;
        }
        // What reaches the part, in the order the choices are made:
        //
        // 1. A file named for the PART or its GROUP paints it — that is what the
        //    folder is for, and it wins over everything below, because putting a
        //    texture on a part is how a user says "this part, this picture".
        // 2. Otherwise, if the group prints at all: a file named `<part>@mark` /
        //    `<group>@mark` PRINTS it — the artwork read as a shape in the print's
        //    ink, which is how a sticker or a glyph of one's own lands on a button
        //    without hiding the plastic under it — and failing that, the pad
        //    family's own mark for that part, where a real pad carries one: a
        //    drawing where it has a drawing, a printed word where it has a word
        //    (`LB`, `SL`, `L4`).
        let mut picked: Option<(String, bool)> = None;
        let found = |stem: &str| {
            ["png", "jpg", "jpeg", "webp", "bmp", "svg"]
                .iter()
                .find(|e| listing.iter().any(|(n, _, _)| *n == format!("{stem}.{e}")))
                .map(|e| format!("{stem}.{e}"))
        };
        for stem in [
            format!("textures/{lname}"),
            format!("textures/{gkey}"),
            lname.clone(),
        ] {
            if let Some(hit) = found(&stem) {
                picked = Some((hit, false));
                break;
            }
        }
        if picked.is_none() && f.marks {
            for stem in [
                format!("textures/{lname}@mark"),
                format!("textures/{gkey}@mark"),
            ] {
                if let Some(hit) = found(&stem) {
                    picked = Some((hit, true));
                    break;
                }
            }
        }
        if picked.is_none() && f.marks {
            picked = crate::model::texture::builtin_mark_key(&model.name, &p.name, &p.vertices)
                .map(|key| (key, true));
        }
        // Whether the source prints or paints rides along with the key, and is
        // read out once here because the plan stores it beside the texture.
        let print = picked.as_ref().is_some_and(|(_, pr)| *pr);
        let art = picked.and_then(|(name, _printed)| {
            let key = format!("{}/{name}", model.name);
            if let Some(hit) = cache.0.get(&key) {
                return hit.clone();
            }
            let up = load_artwork(device, queue, &model.name, &key, &name, group);
            cache.0.insert(key, up.clone());
            up
        });
        parts.push((art, print));
    }
    let set = Arc::new(ArtworkSet {
        parts,
        fingerprint,
        settings,
        looked: Instant::now(),
    });
    res.get_mut::<InstanceArtwork>()
        .expect("inserted above")
        .0
        .insert(instance, set.clone());
    set
}

/// ⭐ Everything `prepare` hands to `paint`, and the visibility measurement,
/// PER VIEWER INSTANCE — for the same reason as [`ModelBuffers`].
///
/// egui runs every callback's `prepare` before any `paint`, and these used to be
/// single slots in the shared type-map: with two 3D viewers on screen, both
/// painted the x-ray ghost list (and matte image) of whichever prepared last,
/// and both fed one depth measurement — so one viewer ghosted its inputs by
/// the OTHER's pose. Two viewers showing different models (a Joy-Con half and
/// a grip) even rebuilt the shared measurement every frame, so it never
/// finished. A raw-orientation viewer beside a 3DOF-fed one showed exactly that.
#[derive(Default)]
struct PerInstance {
    frame: HashMap<u64, (MatteActive, XrayOrder)>,
    matte: HashMap<u64, MatteTarget>,
    vis: HashMap<u64, VisMeasure>,
}

/// Ghost-gate threshold on the measured `visible / total` sample ratio. The
/// X-ray ghost gating with hysteresis (kills the strobe when a part sits at the
/// edge of occlusion): an active part ENTERS x-ray only once its smoothed
/// visibility falls below LOW, and LEAVES it once back above LOW + BAND.
///
/// The measured fraction counts only CAMERA-FACING surface samples, so a fully
/// unobstructed part reads ≈ 1.0 and the numbers mean what the spec says
/// literally: by default ghost below half the part's facing surface visible,
/// un-ghost once back over ~57%. (The older occlusion-query measure counted
/// front and back faces alike and so topped out near 0.5.)
///
/// LOW is the viewer's X-ray setting (`xray_visible`, [`ControllerLive::xray_visible`]);
/// this is its stock value. It was 5%, which a part that only peeks out past
/// the shell — a Steam Controller's lower back buttons — never got under, so
/// pressed it read as barely lit at a small size; half was found to read
/// better. Higher is safe: a ghost draws only where the part is covered, so
/// ghosting a part that is mostly in view adds nothing over its visible
/// surface. 0 turns x-ray off.
pub(crate) const GHOST_VIS_LOW: f32 = 0.5;
const GHOST_VIS_BAND: f32 = 0.07;

/// Consecutive readbacks that must agree before a part's ghost state flips.
///
/// This replaces the EMA the measurement used to smooth: an exponential average
/// approaches its target geometrically, so with both thresholds down near zero,
/// falling from "visible" (≈1.0) to below 0.05 took about seven readbacks while
/// rising from "hidden" (≈0.0) past 0.12 took exactly one. Un-ghosting was
/// instant and re-ghosting visibly dragged. A streak counter costs the same
/// delay in both directions by construction.
///
/// One readback (~65 ms, the measurement cadence itself) is the floor, and
/// testing put two at ~130 ms still reading as laggy. Rejecting outliers is
/// left entirely to the hysteresis band above, which is the right place for it:
/// the measurement is deterministic given a pose, so a lone contrary reading is
/// a real measurement of a real transient pose rather than noise to filter, and
/// it still has to clear the band to flip anything.
const GHOST_DEBOUNCE: u8 = 1;

/// Fewest camera-facing samples an object needs before its visibility fraction
/// is worth believing.
///
/// The fraction's denominator is however many samples face the camera and land
/// in frame, and that shrinks to nothing as a part turns away — so the estimate
/// gets noisier exactly as it approaches being unmeasurable. Below this the
/// verdict is "don't know", and the latch holds whatever it had.
const VIS_MIN_SAMPLES: u32 = 8;

/// Advance one part's ghost latch with a freshly measured visibility fraction.
///
/// `ghosted` is the latched state the renderer reads; `streak` counts how many
/// consecutive readbacks have disagreed with it. Hysteresis picks the bar
/// (harder to leave x-ray than to enter it: in under `low`, out over
/// `low + GHOST_VIS_BAND`) and the streak supplies the delay. `low` 0 never
/// ghosts, and lets go of anything ghosted.
fn update_ghost_latch(frac: Option<f32>, low: f32, ghosted: &mut bool, streak: &mut u8) {
    if low <= 0.0 {
        *ghosted = false;
        *streak = 0;
        return;
    }
    // No usable measurement: hold. Treating absence as "visible" would invert
    // the verdict at the exact moment a part is least visible.
    let Some(frac) = frac else {
        *streak = 0;
        return;
    };
    let want = if *ghosted {
        frac < low + GHOST_VIS_BAND
    } else {
        frac < low
    };
    if want == *ghosted {
        *streak = 0; // agreement resets the run
        return;
    }
    *streak += 1;
    if *streak >= GHOST_DEBOUNCE {
        *ghosted = want;
        *streak = 0;
    }
}

/// Async-readback state for the visibility measurement.
#[derive(Clone, Copy, PartialEq)]
enum VisMapState {
    /// No measurement in flight — record one this frame.
    Idle,
    /// Depth prepass copied to the staging buffer in THIS frame's encoder, which
    /// hasn't gone out yet. `finish_prepare` - after every callback's `prepare`,
    /// before egui submits - makes it [`Self::Copied`]. A second callback for the
    /// same instance in the frame finds it here and leaves it: mapping the buffer
    /// with the copy into it still unsubmitted is a wgpu validation error ("buffer
    /// is still mapped") that took the app down.
    Recorded,
    /// Depth prepass copied to the staging buffer (submits with egui's frame);
    /// map it next frame.
    Copied,
    /// `map_async` registered; waiting for the device poll to complete it.
    Mapping,
    /// Staging buffer mapped — read the counts, then back to `Idle`.
    Ready,
}

/// Side of the offscreen visibility target, in pixels. The measure is a ratio
/// of sample counts, so it is resolution-independent; this only has to be fine
/// enough that a small part still covers several pixels. 256 keeps the readback
/// at 256 KB and its row pitch (1024 B) already a multiple of wgpu's 256-byte
/// `bytes_per_row` alignment, so no padding arithmetic is needed.
const VIS_RES: u32 = 256;

/// Everything the CPU-side visibility test needs from the frame whose depth
/// prepass is being read back.
struct VisPose {
    /// View-projection at record time (`crop * proj * view`).
    view_proj: Mat4,
    /// Per-part model matrix at record time — the animated `model_m` the
    /// renderer used, so a depressed button is tested where it was drawn.
    part_model: Vec<Mat4>,
    /// Camera position, for the camera-facing test.
    cam: Vec3,
    /// Depth tolerance in NDC units, derived from the projection rather than
    /// guessed: the depth delta a small world-space step toward the camera
    /// produces near the model centre. A part's own samples sit exactly on the
    /// surface the prepass recorded, so they need only survive float rounding,
    /// while anything genuinely behind the shell is further away by far more
    /// than this.
    depth_eps: f32,
}

/// `(unobstructed, camera-facing-and-in-frame)` sample counts for one part,
/// judged against `depth` — the prepass image, row-major and `VIS_RES` square.
///
/// Raw counts rather than a ratio, because parts are judged in occlusion
/// GROUPS and the group's verdict has to weigh each mesh by how much surface it
/// actually presents. See `object_visibility_fractions`.
fn part_visibility_counts(
    part: &PartData,
    model: Mat4,
    pose: &VisPose,
    depth: &[f32],
) -> (u32, u32) {
    let res = VIS_RES as usize;
    let mvp = pose.view_proj * model;
    let (mut visible, mut total) = (0u32, 0u32);
    for (p_local, n_local) in &part.samples {
        let world = model.transform_point3(*p_local);
        // Away-facing samples describe the part's far side, which its own body
        // hides wherever the camera stands. Counting them would peg every
        // fraction near one half and make the thresholds meaningless. A flat
        // one-sided marker has no far side to spare (`two_sided`), so it counts
        // them and the depth test below decides.
        if !part.two_sided && model.transform_vector3(*n_local).dot(pose.cam - world) <= 0.0 {
            continue;
        }
        let clip = mvp * p_local.extend(1.0);
        if clip.w <= 1e-6 {
            continue; // at or behind the eye
        }
        let ndc = clip.truncate() / clip.w;
        if !(-1.0..=1.0).contains(&ndc.x) || !(-1.0..=1.0).contains(&ndc.y) {
            continue; // outside the frame
        }
        total += 1;
        let px = (((ndc.x * 0.5 + 0.5) * res as f32) as usize).min(res - 1);
        // NDC y points up; the depth image's rows run down.
        let py = (((0.5 - ndc.y * 0.5) * res as f32) as usize).min(res - 1);
        if ndc.z <= depth[py * res + px] + pose.depth_eps {
            visible += 1;
        }
    }
    (visible, total)
}

/// Visibility fraction per part, aggregated over its occlusion OBJECT (`obj`,
/// from `material::xray_object_for_part`).
///
/// Parts sharing an id — a stick's dome, cap and rim — are judged as ONE solid,
/// so the cap covering its own dome leaves cap+rim visible and the stick never
/// ghosts itself; only the whole assembly going behind the shell drops below
/// threshold. Everything else gets a unique id and measures alone.
///
/// The group's counts are SUMMED, not its fractions averaged. Averaging lets a
/// mesh that measured nothing at all (turned away, off-screen — reported as
/// fully visible, since there is no facing surface to reveal) count as an equal
/// vote against the meshes that did measure, and a stick rotated away from the
/// camera always has such a mesh. Summing weighs each mesh by the surface it
/// actually presents, so an unmeasurable one contributes nothing either way.
///
/// An object with too little facing surface in frame to judge reports `None`
/// and the caller holds its previous verdict. Deliberately NOT "fully visible":
/// a part rotating out of view loses facing samples as it goes, so a 1.0 there
/// would un-ghost it at the moment it is least visible — which reads as flicker.
///
/// The fail-safe lives in the latch's initial state instead. An object never
/// measured is not ghosted, so a measurement that stops producing data leaves
/// the model rendering normally rather than turning every input to glass the
/// way a silently-dead occlusion query did.
fn object_visibility_fractions(
    parts: &[PartData],
    obj: &[u32],
    pose: &VisPose,
    depth: &[f32],
) -> Vec<Option<f32>> {
    let key_of = |i: usize| obj.get(i).copied().unwrap_or(i as u32);
    let mut sums: std::collections::HashMap<u32, (u32, u32)> = std::collections::HashMap::new();
    for (i, part) in parts.iter().enumerate() {
        let model = pose.part_model.get(i).copied().unwrap_or(Mat4::IDENTITY);
        let (vis, tot) = part_visibility_counts(part, model, pose, depth);
        let e = sums.entry(key_of(i)).or_insert((0, 0));
        e.0 += vis;
        e.1 += tot;
    }
    (0..parts.len())
        .map(|i| match sums.get(&key_of(i)).copied().unwrap_or((0, 0)) {
            (vis, tot) if tot >= VIS_MIN_SAMPLES => Some(vis as f32 / tot as f32),
            _ => None,
        })
        .collect()
}

/// Per-part visibility measurement: is this input in the camera's line of
/// sight, or hidden behind the controller body?
///
/// The GPU renders a depth prepass of the whole model into a small offscreen
/// target; that depth image is read back and every part's surface samples are
/// tested against it on the CPU. A sample counts toward the total if it faces
/// the camera and lands inside the frame, and counts as visible if its own
/// depth is no further than the depth already recorded at that pixel — i.e.
/// nothing else got there first. The ratio is the REAL visibility fraction,
/// part-vs-part occlusion included, and drives the "<10% visible → x-ray
/// ghost" rule.
///
/// This deliberately does NOT use occlusion queries, which is what the pass
/// originally did. They ask the driver the same question far more cheaply, but
/// when a driver stops answering it returns zero samples rather than an error —
/// indistinguishable at the call site from "completely hidden", so every input
/// silently ghosts forever. That happened on AMD across both DX12 and Vulkan
/// (see `tests/occlusion_query.rs`). Projecting points against a depth image
/// costs a readback and a few thousand transforms per measurement, and it
/// behaves identically on every backend.
///
/// Readback is async (~3 frames behind, invisible at highlight timescales).
struct VisMeasure {
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    n_parts: usize,
    staging: wgpu::Buffer,
    /// Camera + per-part transforms captured when the prepass was RECORDED.
    /// The readback lands frames later, by which time the live matrices have
    /// moved on; testing against the current pose would compare sample
    /// positions to a depth image of a different one.
    pose: Arc<Mutex<Option<VisPose>>>,
    state: Arc<Mutex<VisMapState>>,
    /// Latest raw `visible / total` per part index (empty until the first
    /// readback completes). Feeds the latch below.
    fractions: Arc<Mutex<Vec<f32>>>,
    /// Latched "hidden" per part: true = currently x-ray-ghosted. Hysteresis on
    /// `fractions` plus the `streak` debounce keeps a part at the edge of
    /// occlusion from strobing.
    ghost: Arc<Mutex<Vec<bool>>>,
    /// Consecutive readbacks disagreeing with `ghost`, per part — see
    /// [`update_ghost_latch`].
    streak: Arc<Mutex<Vec<u8>>>,
    /// Occlusion object id per part (`material::xray_object_for_part`). Parts
    /// sharing an id (the three-mesh sticks) are judged as ONE solid: their
    /// visible/total counts are summed before the fraction + latch, so a cap
    /// covering its own dome never ghosts the stick. Length == `n_parts`.
    obj: Vec<u32>,
    /// Model the samples and `obj` ids were built for — the buffers rebuild on
    /// a model swap and this must follow, or parts get judged against another
    /// controller's geometry.
    model: String,
    /// Consecutive frames spent in `Mapping` — the map_async callback only
    /// fires on device maintenance, and if it's ever lost the machine would
    /// wedge and the ghost gating would keep judging visibility from a STALE
    /// pose (x-ray firing for a camera angle the model left long ago). The
    /// watchdog cancels and restarts the readback instead.
    stalled_frames: std::sync::atomic::AtomicU32,
}

/// This frame's per-instance slots, created on first use.
fn per_instance(res: &mut CallbackResources) -> &mut PerInstance {
    if res.get::<PerInstance>().is_none() {
        res.insert(PerInstance::default());
    }
    res.get_mut::<PerInstance>().expect("just inserted")
}

impl CallbackTrait for MeshRenderState {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &Queue,
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // ── Pipeline (once) ──────────────────────────────────────────────
        // Rebuilt when the edge-smoothing setting changes: the part buffers' bind
        // groups belong to the pipeline that made them, and every attachment the
        // model draws into has to carry that pipeline's sample count, so the
        // three of them turn over together.
        let msaa = msaa_samples();
        let stale = callback_resources
            .get::<PipelineSamples>()
            .is_some_and(|s| s.0 != msaa);
        if stale {
            callback_resources.remove::<ModelBuffers>();
            if let Some(p) = callback_resources.get_mut::<PerInstance>() {
                p.matte.clear();
                p.vis.clear();
                p.frame.clear();
            }
        }
        let pipeline = match callback_resources.get::<Arc<ControllerPipeline>>() {
            Some(p) if !stale => p.clone(),
            _ => {
                // Use the format eframe actually negotiated (captured at
                // startup). Hardcoding it desyncs from the render pass on
                // backends whose surface isn't sRGB (e.g. DX12 → Bgra8Unorm).
                // The sample count is the model's own smoothing level: it has to
                // match the offscreen target the model is rendered into (below),
                // and egui's single-sample pass when smoothing is off.
                let pipeline = Arc::new(ControllerPipeline::new(
                    device,
                    queue,
                    target_format(),
                    msaa,
                ));
                callback_resources.insert(pipeline.clone());
                callback_resources.insert(PipelineSamples(msaa));
                pipeline
            }
        };

        // ── Detail artwork (per part) ──────────────────────────────────
        // Resolved BEFORE the part buffers, because a part's texture is bound
        // into its bind group: the plan's fingerprint is what says whether those
        // buffers have to be rebuilt. Off, it costs nothing at all.
        let artwork = prepare_artwork(
            callback_resources,
            device,
            queue,
            &self.model,
            self.instance,
            &self.live.finish,
        );

        // ── Per-part GPU buffers, PER VIEWER (rebuilt when its model changes) ──
        if callback_resources.get::<ModelBuffers>().is_none() {
            callback_resources.insert(ModelBuffers::default());
        }
        let need_rebuild = callback_resources
            .get::<ModelBuffers>()
            .and_then(|m| m.0.get(&self.instance))
            .map(|b| b.model != self.model.name || b.artwork != artwork.fingerprint)
            .unwrap_or(true);
        if need_rebuild {
            let defaults = Uniforms::default_uniform();
            let parts: Vec<PartBuffers> = self
                .model
                .parts
                .iter()
                .enumerate()
                .map(|(i, pd)| {
                    // A printed mark rides its own projection rather than the
                    // OBJ's unwrap (`texture::decal_uvs` says why); a painted
                    // file texture keeps the coordinates the artist drew for it,
                    // UNLESS that unwrap stacks the whole image on every face,
                    // which paints the picture on all of them at once (`texture::
                    // unwrap_stacks`), or the part has no coordinates at all.
                    let printed = artwork.parts.get(i).is_some_and(|(_, pr)| *pr);
                    let decal;
                    let projected = printed || pd.uvs.is_empty()
                        || crate::model::texture::unwrap_stacks(&pd.uvs);
                    let uvs = if projected {
                        decal = crate::model::texture::decal_uvs(&pd.vertices, MARK_PAD);
                        &decal[..]
                    } else {
                        &pd.uvs[..]
                    };
                    let mut b = PartBuffers::new(
                        device,
                        &pipeline,
                        &pd.vertices,
                        uvs,
                        // A part with no artwork binds the pipeline's blank and
                        // gets a detail strength of 0, so the texel is never read.
                        artwork.parts.get(i).and_then(|(a, _)| a.as_ref()).map(|a| a.view()),
                        &defaults,
                    );
                    // The projection flattened the mesh, so the artwork it places
                    // lands on both its sides: tell the shader which way the plane
                    // faces or a glyph prints mirrored on the back of the button.
                    b.decal = if projected {
                        crate::model::texture::decal_plane(&pd.vertices)
                    } else {
                        [0.0; 4]
                    };
                    b
                })
                .collect();
            if let Some(m) = callback_resources.get_mut::<ModelBuffers>() {
                m.0.insert(
                    self.instance,
                    InstanceBuffers {
                        model: self.model.name.clone(),
                        artwork: artwork.fingerprint,
                        parts,
                    },
                );
            }
        }

        let gpu_parts = match callback_resources
            .get::<ModelBuffers>()
            .and_then(|m| m.0.get(&self.instance))
        {
            Some(b) => b.parts.as_slice(),
            None => return Vec::new(),
        };
        if gpu_parts.is_empty() {
            return Vec::new();
        }

        // ── Camera: frame the model's bounding sphere ──────────────────────
        // Aspect + framing use the FULL intended rect, so the model keeps a
        // stable size regardless of how much is currently visible.
        let fw = self.full_rect.width().max(1.0);
        let fh = self.full_rect.height().max(1.0);
        let aspect = (fw / fh).max(1e-3);

        let fov_y: f32 = 45.0_f32.to_radians();
        // The limiting FOV is the smaller of vertical/horizontal, so the model
        // fits a tall OR wide node body without clipping.
        let fov_x = 2.0 * ((fov_y * 0.5).tan() * aspect).atan();
        let limiting = fov_y.min(fov_x).max(1e-3);

        let center = self.model.center;
        let radius = self.model.radius;
        let dist = (radius / (limiting * 0.5).sin()) * 1.3; // 1.3 = breathing room
        let near = (dist - radius).max(0.01);
        let proj = Mat4::perspective_infinite_rh(fov_y, aspect, near);

        // Camera orbits the model centre at `cam_pitch` above the horizontal
        // (0 = level/front, larger = more overhead). Clamped below 90° so the
        // up-vector never becomes parallel to the view direction.
        let pitch = self.cam_pitch.clamp(-1.4, 1.4);
        let cam = center + dist * Vec3::new(0.0, pitch.sin(), pitch.cos());
        let view = Mat4::look_at_rh(cam, center, Vec3::Y);

        // Crop matrix: we paint into `vis_rect` (the visible sub-rect), but the
        // projection above is framed for `full_rect`. Map the full-rect render so
        // that only the `vis_rect` sub-region fills the viewport — i.e. the model
        // CROPS at the frame edge at full size, instead of shrinking to fit.
        // Fractions come from vis-within-full (both in the SAME egui-point space,
        // so the snarl's pan/zoom layer transform cancels out — no screen coords
        // needed). Identity when the node is fully visible.
        let fx0 = ((self.vis_rect.min.x - self.full_rect.min.x) / fw).clamp(0.0, 1.0);
        let fx1 = ((self.vis_rect.max.x - self.full_rect.min.x) / fw).clamp(0.0, 1.0);
        let fy0 = ((self.vis_rect.min.y - self.full_rect.min.y) / fh).clamp(0.0, 1.0);
        let fy1 = ((self.vis_rect.max.y - self.full_rect.min.y) / fh).clamp(0.0, 1.0);
        let hx = (fx1 - fx0).max(1e-4);
        let hy = (fy1 - fy0).max(1e-4);
        // Affine on clip coords (clip'.x = sx*clip.x + tx*clip.w): zoom the
        // visible band [2fx0-1, 2fx1-1] → [-1, 1]; y is pixel-down / NDC-up so
        // its band is [1-2fy1, 1-2fy0] → [-1, 1].
        let sx = 1.0 / hx;
        let tx = -(fx0 + fx1 - 1.0) / hx;
        let sy = 1.0 / hy;
        let ty = (fy0 + fy1 - 1.0) / hy;
        let crop = Mat4::from_cols(
            glam::Vec4::new(sx, 0.0, 0.0, 0.0),
            glam::Vec4::new(0.0, sy, 0.0, 0.0),
            glam::Vec4::new(0.0, 0.0, 1.0, 0.0),
            glam::Vec4::new(tx, ty, 0.0, 1.0),
        );

        // The shader computes clip = mvp * model * pos, so `mvp` is view-proj
        // ONLY — the per-part model matrix carries the object transform.
        let view_proj = crop * proj * view;

        // Orientation rotates the whole assembly about its centre; the motion
        // cue then slides it (world axes, so a push right goes right on screen
        // however the pad is turned).
        let slide = self.live.offset * radius;
        let orient = Mat4::from_translation(center + slide)
            * Mat4::from_quat(self.orientation)
            * Mat4::from_translation(-center);

        let tp = self.model.touch_point_parts;
        let surfs = self.model.touch_surfaces;
        // The style accent's alpha is the user's cap on how far the highlight
        // bleeds into the original colour: the shader's glow is a mix toward the
        // accent, so scaling the mix amount by the alpha leaves an alpha-0 accent
        // painting nothing and an alpha-1 accent behaving as it always did. The
        // same cap scales the ghost's alpha (below), so a faded accent fades
        // BOTH sides, not just the visible one.
        let hl = self.live.highlight;
        let hl_cap = self.live.highlight_alpha.clamp(0.0, 1.0);
        let hl4 = [hl[0], hl[1], hl[2], 1.0];
        let sty = self.live.xray_style;
        // The colour a group's ghost draws in: a colour the user picked for the
        // group, else the highlight rotated by the group's input class (a
        // trigger against a bumper at opposite hues). This is the ONE definition
        // of "the x-ray colour", shared by the ghost and — when the viewer asks
        // for it — by the visible highlight of the same group, so switching
        // `xray as highlights` on makes a pressed trigger in plain view wear the
        // very colour its ghost has. Non-input groups (shell, LED, mic) have no
        // class hue to rotate, so they keep the highlight unchanged.
        let xray_tint = |g: usize| -> [f32; 3] {
            self.live.xray_colors.get(g).unwrap_or_else(|| {
                let group = crate::model::material::MaterialGroup::from_index(g);
                crate::model::material::hue_rotate(
                    hl,
                    crate::model::material::ghost_hue_deg(
                        crate::model::material::InputClass::for_group(group),
                        group,
                    ),
                )
            })
        };
        // The per-group x-ray colours, applied to the VISIBLE highlight of the
        // same groups when the viewer asks for it.
        let vis_tint = |g: usize| -> Option<[f32; 3]> {
            self.live.xray_colors_on_visible.then(|| xray_tint(g))
        };
        let cam_pos4 = [cam.x, cam.y, cam.z, 1.0]; // w unused (matte is a blit pass)
        // Latest measured per-part visibility (occlusion queries, ~3 frames
        // behind). Missing data (first frames / new model) = fully visible,
        // so nothing ghosts until real measurements arrive.
        // Latched per-part "hidden" flags (smoothing + hysteresis applied at
        // readback) — an active part that's hidden shows the x-ray ghost.
        let ghost_hidden: Vec<bool> = callback_resources
            .get::<PerInstance>()
            .and_then(|p| p.vis.get(&self.instance))
            .and_then(|v| v.ghost.lock().ok().map(|g| g.clone()))
            .unwrap_or_default();
        let center_radius4 = [center.x, center.y, center.z, radius];
        let mut ghosts: Vec<(usize, f32)> = Vec::new(); // (part idx, camera distance)
        // Parts with a translucent material (scheme alpha < 1): excluded from
        // the opaque pass and re-drawn sorted far→near with blending.
        let mut translucent: Vec<(usize, f32)> = Vec::new();
        // Touched finger dots: drawn last, blended (see `XrayOrder::dots`).
        let mut dots: Vec<usize> = Vec::new();
        // Active parts measured in view: re-drawn over the ghosts (see
        // `XrayOrder::restore`).
        let mut restore: Vec<usize> = Vec::new();
        // Per-part model matrices, in draw order — handed to the visibility
        // measurement below so it tests the pose that was actually rendered.
        let mut part_model: Vec<Mat4> = Vec::with_capacity(gpu_parts.len());
        for (i, gpu_part) in gpu_parts.iter().enumerate() {
            let part = self.model.parts.get(i);
            let part_tf = part.map(|p| p.transform).unwrap_or(Mat4::IDENTITY);
            let g = part.map(|p| p.group).unwrap_or(0);
            let base = self.scheme.get(g).copied().unwrap_or([0.5, 0.5, 0.5, 1.0]);
            let name = part.map(|p| p.name.as_str()).unwrap_or("");

            // Touch-point dots: hidden when the finger is up; otherwise slid to
            // the mapped position on the touchpad surface and highlighted.
            let touch_slot = if Some(i) == tp[0] {
                Some(0)
            } else if Some(i) == tp[1] {
                Some(1)
            } else {
                None
            };
            let (model_m, base_color, glow_color, glow) = match touch_slot {
                Some(k) => match (self.live.touch[k], surfs[k]) {
                    (Some(uv), Some(s)) => {
                        // `uv` is already normalized [0,1] (x: left→right,
                        // y: top→bottom). Map onto this dot's pad, pulled in
                        // ~10% so a full-scale touch stays on the pad. If Y still
                        // reads inverted, negate the `dz` term.
                        const PAD_INSET: f32 = 0.9;
                        let dx = (uv.x * 2.0 - 1.0) * s.half.x * PAD_INSET;
                        let dz = (uv.y * 2.0 - 1.0) * s.half.y * PAD_INSET;
                        // Slide in the pad's own plane: tilt about the dot's
                        // rest point (a no-op on a flat pad), then offset.
                        let rest = part_tf.w_axis.truncate();
                        let m = orient
                            * Mat4::from_translation(rest)
                            * Mat4::from_quat(s.rot)
                            * Mat4::from_translation(Vec3::new(dx, 0.0, dz))
                            * Mat4::from_translation(-rest)
                            * part_tf;
                        let a = touch_dot_alpha(self.live.touch_pressure[k]);
                        // A dot is a highlight, so the accent's alpha caps it too.
                        (m, [hl[0], hl[1], hl[2], a], hl4, 0.6 * hl_cap)
                    }
                    // Hidden: collapse to a zero-area point (draws nothing).
                    _ => (Mat4::from_scale(Vec3::splat(0.0)), [0.0; 4], [0.0; 4], 0.0),
                },
                // An untouched grip-sense patch draws nothing either.
                None if is_grip_sense(name) && self.live.glow.get(name).is_none_or(|g| *g <= 0.02) => {
                    (Mat4::from_scale(Vec3::splat(0.0)), base, hl4, 0.0)
                }
                None => {
                    // Animate presses/tilts/pulls via the part's extra transform.
                    let fp = part.map(|p| p.height).unwrap_or(0.0);
                    let model_m = orient * self.live.part_xform(name, &part_tf, fp) * part_tf;
                    // Relay the live LED colour onto the LED-strip group (emissive).
                    let is_led = g == crate::model::material::MaterialGroup::Led as usize;
                    match (is_led, self.live.led) {
                        // The live LED blends ADDITIVELY into the base strip
                        // colour (cloudy grey plastic lit from within), so an
                        // unlit relay (0,0,0) shows the base colour — not black.
                        // The accent's alpha cap deliberately does NOT touch
                        // this: it is the device's own lightbar colour, not a
                        // highlight the user's accent owns.
                        (true, Some(c)) => {
                            let b = [
                                (base[0] + c[0]).min(1.0),
                                (base[1] + c[1]).min(1.0),
                                (base[2] + c[2]).min(1.0),
                            ];
                            let inten = c[0].max(c[1]).max(c[2]).clamp(0.0, 1.0);
                            (
                                model_m,
                                [b[0], b[1], b[2], base[3]],
                                [c[0], c[1], c[2], 1.0],
                                0.85 * inten,
                            )
                        }
                        _ => {
                            // Highlight active inputs (albedo shifts toward the
                            // style accent; shading is preserved in the shader).
                            // The accent's alpha caps how far that shift goes.
                            //
                            // `g` is the shadowed group index here (the
                            // `part_xform`/LED arms above read it the same way);
                            // the activity is its own binding so the two never
                            // trade places.
                            let amt = self.live.glow.get(name).copied().unwrap_or(0.0);
                            // With the per-class colours applied to the visible
                            // side, a group that has one highlights in it.
                            let tint = match vis_tint(g) {
                                Some(c) => [c[0], c[1], c[2], 1.0],
                                None => hl4,
                            };
                            (model_m, base, tint, amt * hl_cap)
                        }
                    }
                }
            };
            let uniforms = Uniforms {
                mvp: view_proj.to_cols_array_2d(),
                model: model_m.to_cols_array_2d(),
                base_color,
                glow_color,
                glow,
                global_alpha: self.global_alpha,
                _pad0: [0.0; 2],
                cam_pos: cam_pos4,
                center_radius: center_radius4,
                fx: [0.0; 4],
                fx2: [0.0; 4],
                light: [
                    self.live.light_dir[0],
                    self.live.light_dir[1],
                    self.live.light_dir[2],
                    self.live.light_power,
                ],
                light2: [
                    self.live.ambient,
                    self.live.finish[g.min(crate::model::material::N_GROUPS - 1)].gloss,
                    0.0,
                    0.0,
                ],
                mat: {
                    // Only a part whose group wants artwork, and actually has
                    // it, gets a detail strength; the rest cost one bound texel
                    // and no blending.
                    let f = self.live.finish[g.min(crate::model::material::N_GROUPS - 1)];
                    let has_art = artwork.parts.get(i).is_some_and(|(a, _)| a.is_some());
                    [
                        f.polish.clamp(0.0, 1.0),
                        if has_art { f.art.clamp(0.0, 1.0) } else { 0.0 },
                        if artwork.parts.get(i).is_some_and(|(_, print)| *print) { 1.0 } else { 0.0 },
                        1.0,
                    ]
                },
                // The ink a printed mark takes. A group that never chose one
                // carries a zero flag, and the shader picks a tone of the part.
                mark_tint: {
                    let f = self.live.finish[g.min(crate::model::material::N_GROUPS - 1)];
                    [
                        f.mark_col[0].clamp(0.0, 1.0),
                        f.mark_col[1].clamp(0.0, 1.0),
                        f.mark_col[2].clamp(0.0, 1.0),
                        if f.mark_col[3] > 0.0 { 1.0 } else { 0.0 },
                    ]
                },
                // Which side of the part a projected mark belongs to, carried on
                // the buffers (it is a property of the mesh, not of the settings).
                decal: gpu_part.decal,
            };
            gpu_part.update_uniforms(queue, &uniforms);
            // Same matrix the draw uses, kept for the visibility test so its
            // sample points land exactly where the part is actually rendered.
            part_model.push(model_m);

            // X-ray ghost: an ACTIVE part that is measurably out of view —
            // under ~10% of its facing surface visible per the depth-prepass
            // measurement (real per-pixel occlusion, so a camera-facing
            // d-pad hidden behind the trigger counts as hidden) — is re-drawn
            // where OCCLUDED (depth Greater) as a strong accent ghost. Parts
            // that are meaningfully visible keep only the normal highlight.
            let xg = match touch_slot {
                // Touch dots aren't in the glow map (it's keyed by button/stick
                // pins) — an active finger counts as highlighted at its dot's
                // opacity, so a dot on an away-facing touchpad ghosts like any
                // other input.
                Some(k) => {
                    if self.live.touch[k].is_some() {
                        base_color[3]
                    } else {
                        0.0
                    }
                }
                None => part
                    .map(|p| self.live.glow.get(&p.name).copied().unwrap_or(0.0))
                    .unwrap_or(0.0),
            };
            // A dot measures two-sided (see `PartData::two_sided`): turned away
            // from the camera, its samples sit behind the pad's body and the
            // fraction goes to 0, so it ghosts like any other input.
            let ghosted = xg > 0.02 && ghost_hidden.get(i).copied().unwrap_or(false);
            // An ACTIVE part the measurement says is in view gets its pixels
            // back after the ghost pass. This is what puts the x-ray threshold
            // in charge of ghosting through an active occluder: an occluder
            // that is visible at all (above the threshold) keeps its own
            // highlight clean, so a ghost only paints over a nearer active
            // input once that input is itself obscured enough to ghost — the
            // case where both pressed inputs have to share the screen.
            //
            // Only opaque parts qualify. The reclaim runs on depth, and the
            // pass that draws a translucent part never writes depth, so it has
            // no surface to reclaim (and a second blended draw over its own
            // pixels would only darken them). Dots are drawn last, blended,
            // once, and need no reclaiming.
            if xg > 0.02 && !ghosted && touch_slot.is_none() && base_color[3] >= 0.999 {
                restore.push(i);
            }
            if xg > 0.02 {
                // The dot draws last, blended over its pad and any ghost, once.
                // An active visible part needs no re-draw: ghosts are drawn over
                // nearer active inputs on purpose (see `XrayOrder`), so both read.
                if touch_slot.is_some() {
                    dots.push(i);
                }
            }
            let dist = part
                .map(|p| {
                    let c = self.orientation * (p.centroid - center) + center + slide;
                    (cam - c).length()
                })
                .unwrap_or(0.0);
            if touch_slot.is_none() && base_color[3] < 0.999 {
                translucent.push((i, dist));
            }
            if ghosted {
                // Class-styled ghost. A ghost draws only where the part is
                // COVERED, so every stylistic cue has to live in the fragment:
                // there is no depth ordering among ghosts (no depth writes), and
                // once a part is fully hidden the shell's own colour is all that
                // was behind it. So the cues are hue (which class), contour
                // (which shape) and dashing (that it IS a ghost, and which of two
                // overlapping ghosts is which).
                let group = crate::model::material::group_for_part(name);
                let class = crate::model::material::InputClass::for_group(group);
                // A finger dot ghosts FILLED, whatever the style (see
                // `XrayStyle::ghost_style`): a small sphere has no silhouette to
                // keep, and the outline styles cut its ghost to the dim floor.
                let sty_ghost = sty.ghost_style(touch_slot.is_some());
                // The ghost colour, the same one the visible side uses when the
                // toggle is on: a picked colour, else the accent rotated by the
                // class (the 0.18.3 behaviour).
                let tint = xray_tint(g);
                // The opacity floor is the point of the min/max range: a trigger
                // pulled a tenth used to draw a tenth of the ghost's alpha, which
                // at a small node size is nothing. `alpha` fades to 0 as the part
                // deactivates, so a release fades the ghost out.
                let alpha = self.live.xray_opacity.alpha(xg) * hl_cap;
                let ghost = Uniforms {
                    mvp: view_proj.to_cols_array_2d(),
                    model: model_m.to_cols_array_2d(),
                    // Full emissive so it cuts through the shell colour instead
                    // of blending dirty.
                    base_color: [tint[0], tint[1], tint[2], alpha],
                    glow_color: [tint[0], tint[1], tint[2], 1.0],
                    glow: 0.85,
                    global_alpha: 1.0,
                    _pad0: [0.0; 2],
                    cam_pos: cam_pos4,
                    center_radius: center_radius4,
                    fx: [
                        sty_ghost.outline(),
                        sty_ghost.hatch(),
                        // Drift phase, per class speed. Wrapped into one turn in
                        // f64 first: `fx_time` is seconds since startup and
                        // unbounded, so the value that reaches the shader's f32
                        // is always small.
                        if sty_ghost.hatch() > 0.0 {
                            let period = f64::from(class.hatch_speed().max(0.05));
                            let turns = self.live.fx_time.rem_euclid(period) / period;
                            (turns * std::f64::consts::TAU) as f32
                        } else {
                            0.0
                        },
                        class.hatch_freq_px(),
                    ],
                    fx2: [sty_ghost.contour(), 0.0, 0.0, 0.0],
                    // The same light, but a ghost is emissive seen through the
                    // shell: no specular, no artwork, and `mat.w` 0 says so in
                    // the shader, which is what keeps an occluded part's ghost
                    // the flat class colour the effect is built on.
                    light: [
                        self.live.light_dir[0],
                        self.live.light_dir[1],
                        self.live.light_dir[2],
                        self.live.light_power,
                    ],
                    // No gloss on a ghost: `mat.w` is 0, which zeroes the
                    // highlight in the shader, so the slot carries nothing a
                    // ghost could read.
                    light2: [self.live.ambient, 0.0, 0.0, 0.0],
                    mat: [0.0; 4],
                    mark_tint: [0.0; 4],
                    // A ghost has no artwork at all (`mat` is zero), so the plane
                    // is irrelevant; leaving it off also keeps the ghost drawing
                    // every face it is given.
                    decal: [0.0; 4],
                };
                gpu_part.update_xray_uniforms(queue, &ghost);
                ghosts.push((i, dist));
            }
        }
        // Painter's order for the ghost + translucent passes: far → near.
        ghosts.sort_by(|a, b| b.1.total_cmp(&a.1));
        translucent.sort_by(|a, b| b.1.total_cmp(&a.1));
        let order = XrayOrder {
            ghosts: ghosts.into_iter().map(|(i, _)| i).collect(),
            restore,
            translucent: translucent.into_iter().map(|(i, _)| i).collect(),
            dots,
        };

        // ── Widget matte (composite alpha) ──────────────────────────
        // Render the whole controller into an offscreen texture now; `paint`
        // composites the finished image at the matte alpha. Skipped entirely
        // (direct draw) when fully opaque. Mutable resource setup happens
        // FIRST (ends the `gpu_parts` borrow), then the pass re-borrows.
        //
        // With edge smoothing on this is the ONLY route to the screen even at a
        // full matte alpha: the direct draw lands in egui's single-sample pass,
        // where no amount of samples on our side could soften an edge. The
        // contour glow rides the same offscreen image (its alpha is the
        // silhouette the blit spreads outward), so it forces the matte too.
        let use_matte = self.composite < 0.999 || msaa > 1 || self.live.contour_glow > 0.0;
        if use_matte {
            if callback_resources.get::<Arc<BlitPipeline>>().is_none() {
                // The blit runs in egui's own pass, which is single-sample
                // whatever the model's smoothing level is.
                let b = Arc::new(BlitPipeline::new(device, target_format(), 1));
                callback_resources.insert(b);
            }
            let blit = callback_resources
                .get::<Arc<BlitPipeline>>()
                .expect("just inserted")
                .clone();
            let ppp = screen_descriptor.pixels_per_point;
            let w = ((self.vis_rect.width() * ppp).round() as u32).max(1);
            let h = ((self.vis_rect.height() * ppp).round() as u32).max(1);
            let rebuild = callback_resources
                .get::<PerInstance>()
                .and_then(|p| p.matte.get(&self.instance))
                .map(|m| m.size != (w, h) || m.msaa != msaa)
                .unwrap_or(true);
            if rebuild {
                let mk_tex = |label: &str, format, usage, samples| {
                    device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: w,
                            height: h,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                };
                let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
                let sampled = attach | wgpu::TextureUsages::TEXTURE_BINDING;
                // ⭐ The anti-aliasing. The model draws into a MULTISAMPLED colour
                // + depth pair; the pass resolves that into the single-sample
                // `c3d_matte_resolve`, and the blit samples the resolved image.
                // A silhouette edge that covered 3 of 4 samples reads as 75%
                // coverage instead of snapping to one pixel or the next. The
                // multisampled image is never sampled and its samples are spent
                // on the resolve, so it binds for nothing and stores nothing.
                let color = mk_tex(
                    "c3d_matte_color",
                    target_format(),
                    if msaa > 1 { attach } else { sampled },
                    msaa,
                );
                let resolved = (msaa > 1)
                    .then(|| mk_tex("c3d_matte_resolve", target_format(), sampled, 1));
                let depth = mk_tex(
                    "c3d_matte_depth",
                    crate::model::pipeline::CONTROLLER_DEPTH_FORMAT,
                    attach,
                    msaa,
                );
                let color_view = resolved
                    .as_ref()
                    .unwrap_or(&color)
                    .create_view(&Default::default());
                let ms_color_view =
                    (msaa > 1).then(|| color.create_view(&Default::default()));
                let depth_view = depth.create_view(&Default::default());
                let alpha_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("c3d_matte_alpha"),
                    // [alpha, glow strength, ring radius (uv), _, glow rgb, _]
                    size: 32,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("c3d_matte_bg"),
                    layout: &blit.bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&color_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&blit.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: alpha_buf.as_entire_binding(),
                        },
                    ],
                });
                per_instance(callback_resources).matte.insert(self.instance, MatteTarget {
                    color_view,
                    ms_color_view,
                    depth_view,
                    size: (w, h),
                    msaa,
                    alpha_buf,
                    bind_group,
                });
            }
            // Immutable phase: re-borrow the parts + target and record the pass.
            let gpu_parts = match callback_resources
                .get::<ModelBuffers>()
                .and_then(|m| m.0.get(&self.instance))
            {
                Some(b) => b.parts.as_slice(),
                None => return Vec::new(),
            };
            if let Some(mt) = callback_resources.get::<PerInstance>().and_then(|p| p.matte.get(&self.instance)) {
                let glow = self.live.contour_glow.clamp(0.0, 1.0);
                let rad = if glow > 0.0 { 4.0 / (mt.size.0.max(1) as f32) } else { 0.0 };
                // White, not the accent: a contour that reads on any game's
                // colours, and tints nothing of its own.
                queue.write_buffer(
                    &mt.alpha_buf,
                    0,
                    bytemuck::bytes_of(&[
                        self.composite.clamp(0.0, 1.0),
                        glow,
                        rad,
                        0.0,
                        1.0,
                        1.0,
                        1.0,
                        1.0,
                    ]),
                );
                let mut pass = _egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("c3d_matte_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        // Multisampled attachment + single-sample resolve when
                        // smoothing is on; the plain image when it is not.
                        view: mt.ms_color_view.as_ref().unwrap_or(&mt.color_view),
                        resolve_target: mt
                            .ms_color_view
                            .as_ref()
                            .map(|_| &mt.color_view),
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            // The samples exist only to be resolved; storing them
                            // costs a full extra image write per frame.
                            store: if mt.ms_color_view.is_some() {
                                wgpu::StoreOp::Discard
                            } else {
                                wgpu::StoreOp::Store
                            },
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &mt.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                draw_model(&mut pass, &pipeline, gpu_parts, &order);
            }
        }
        // ── Visibility measurement (depth prepass + CPU sample test) ───────
        // One measurement in flight at a time: record → (egui submits) → map →
        // read → record again. Runs at a fraction of the frame rate, which is
        // plenty — visibility changes with orientation, not per frame.
        let n_parts = self.model.parts.len();
        let vis_rebuild = callback_resources
            .get::<PerInstance>()
            .and_then(|p| p.vis.get(&self.instance))
            .map(|v| v.n_parts != n_parts || v.model != self.model.name)
            .unwrap_or(true);
        if vis_rebuild && n_parts > 0 {
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("c3d_vis_depth"),
                size: wgpu::Extent3d {
                    width: VIS_RES,
                    height: VIS_RES,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::model::pipeline::CONTROLLER_DEPTH_FORMAT,
                // COPY_SRC: the depth image itself is the measurement, so it
                // has to come back to the CPU.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("c3d_vis_staging"),
                size: (VIS_RES * VIS_RES * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            per_instance(callback_resources).vis.insert(self.instance, VisMeasure {
                depth_view: depth.create_view(&Default::default()),
                depth_tex: depth,
                n_parts,
                staging,
                model: self.model.name.clone(),
                pose: Arc::new(Mutex::new(None)),
                state: Arc::new(Mutex::new(VisMapState::Idle)),
                fractions: Arc::new(Mutex::new(Vec::new())),
                ghost: Arc::new(Mutex::new(Vec::new())),
                streak: Arc::new(Mutex::new(Vec::new())),
                obj: self
                    .model
                    .parts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| crate::model::material::xray_object_for_part(&p.name, i))
                    .collect(),
                stalled_frames: std::sync::atomic::AtomicU32::new(0),
            });
        }
        if n_parts > 0 {
            // Immutable phase: advance the readback state machine / record.
            let gpu_parts = match callback_resources
                .get::<ModelBuffers>()
                .and_then(|m| m.0.get(&self.instance))
            {
                Some(b) => b.parts.as_slice(),
                None => return Vec::new(),
            };
            if let Some(vm) = callback_resources.get::<PerInstance>().and_then(|p| p.vis.get(&self.instance)) {
                let st = *vm.state.lock().unwrap();
                match st {
                    VisMapState::Ready => {
                        // The pose is only missing if a model swap landed
                        // between record and readback — the depth image then
                        // belongs to different geometry, so drop it.
                        if let Some(pose) = vm.pose.lock().unwrap().take() {
                            let data = vm.staging.slice(..).get_mapped_range();
                            let depth: &[f32] = bytemuck::cast_slice(&data);
                            let measured = object_visibility_fractions(
                                &self.model.parts,
                                &vm.obj,
                                &pose,
                                depth,
                            );
                            let mut fr = vm.fractions.lock().unwrap();
                            let mut gh = vm.ghost.lock().unwrap();
                            let mut st = vm.streak.lock().unwrap();
                            fr.resize(vm.n_parts, 1.0);
                            gh.resize(vm.n_parts, false);
                            st.resize(vm.n_parts, 0);
                            for i in 0..vm.n_parts {
                                let m = measured.get(i).copied().flatten();
                                // Keep the last believable reading for anything
                                // reading `fractions`; the latch is told the
                                // truth, absence included.
                                if let Some(f) = m {
                                    fr[i] = f;
                                }
                                update_ghost_latch(m, self.live.xray_low(), &mut gh[i], &mut st[i]);
                            }
                        }
                        vm.staging.unmap();
                        *vm.state.lock().unwrap() = VisMapState::Idle;
                    }
                    VisMapState::Copied => {
                        // Mark Mapping BEFORE registering, so a synchronous
                        // completion can't be overwritten.
                        *vm.state.lock().unwrap() = VisMapState::Mapping;
                        vm.stalled_frames.store(0, std::sync::atomic::Ordering::Relaxed);
                        let state = vm.state.clone();
                        vm.staging.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                            let mut s = state.lock().unwrap();
                            *s = if res.is_ok() { VisMapState::Ready } else { VisMapState::Idle };
                        });
                    }
                    VisMapState::Mapping => {
                        // The callback only runs on device maintenance — pump
                        // it explicitly so the readback can't depend on the
                        // frame loop happening to poll for us.
                        let _ = device.poll(wgpu::PollType::Poll);
                        // Watchdog: a lost callback would freeze the fractions
                        // at a stale pose forever (x-ray judged from a camera
                        // angle the model left minutes ago). Cancel + restart.
                        let stalled = vm.stalled_frames
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if stalled > 180 {
                            vm.staging.unmap(); // cancels the pending map_async
                            *vm.state.lock().unwrap() = VisMapState::Idle;
                            vm.stalled_frames.store(0, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    VisMapState::Idle => {
                        // Depth prepass: the whole model into the small target.
                        {
                            let mut pass =
                                _egui_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                    label: Some("c3d_vis_prepass"),
                                    color_attachments: &[],
                                    depth_stencil_attachment: Some(
                                        wgpu::RenderPassDepthStencilAttachment {
                                            view: &vm.depth_view,
                                            depth_ops: Some(wgpu::Operations {
                                                load: wgpu::LoadOp::Clear(1.0),
                                                store: wgpu::StoreOp::Store,
                                            }),
                                            stencil_ops: None,
                                        },
                                    ),
                                    timestamp_writes: None,
                                    occlusion_query_set: None,
                                });
                            pass.set_pipeline(&pipeline.vis_prepass);
                            for gpu_part in gpu_parts {
                                gpu_part.draw(&mut pass);
                            }
                        }
                        // Pull the finished depth image back for the CPU test.
                        _egui_encoder.copy_texture_to_buffer(
                            wgpu::TexelCopyTextureInfo {
                                texture: &vm.depth_tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::DepthOnly,
                            },
                            wgpu::TexelCopyBufferInfo {
                                buffer: &vm.staging,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    // VIS_RES * 4 bytes: already 256-aligned.
                                    bytes_per_row: Some(VIS_RES * 4),
                                    rows_per_image: Some(VIS_RES),
                                },
                            },
                            wgpu::Extent3d {
                                width: VIS_RES,
                                height: VIS_RES,
                                depth_or_array_layers: 1,
                            },
                        );
                        // Freeze the pose this image was rendered from — the
                        // readback lands frames later against moved matrices.
                        let toward_cam = (cam - center).normalize_or_zero();
                        let d0 = view_proj.project_point3(center).z;
                        let d1 = view_proj.project_point3(center + toward_cam * radius * 0.02).z;
                        *vm.pose.lock().unwrap() = Some(VisPose {
                            view_proj,
                            part_model: part_model.clone(),
                            cam,
                            depth_eps: (d0 - d1).abs().max(1e-6),
                        });
                        *vm.state.lock().unwrap() = VisMapState::Recorded;
                    }
                    // Recorded by another callback for this instance this frame.
                    VisMapState::Recorded => {}
                }
            }
        }

        per_instance(callback_resources).frame.insert(self.instance, (MatteActive(use_matte), order));

        Vec::new() // write_buffer is immediate; no command buffers to submit
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &Queue,
        _egui_encoder: &mut CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // Every prepare of the frame is done: a copy recorded in it goes out with
        // this frame's encoder, so next frame may map the buffer.
        if let Some(vm) = callback_resources.get::<PerInstance>().and_then(|p| p.vis.get(&self.instance)) {
            let mut st = vm.state.lock().unwrap();
            if *st == VisMapState::Recorded {
                *st = VisMapState::Copied;
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        let pipeline = match callback_resources.get::<Arc<ControllerPipeline>>() {
            Some(p) => p.clone(),
            None => return,
        };
        let gpu_parts = match callback_resources
            .get::<ModelBuffers>()
            .and_then(|m| m.0.get(&self.instance))
        {
            Some(b) => b.parts.as_slice(),
            None => return,
        };

        let vp = info.viewport;
        if !vp.is_finite() || vp.width() <= 0.0 || vp.height() <= 0.0 {
            return;
        }

        // Offscreen path: `prepare` already rendered the controller into the
        // matte target, whether for the composite fade or for edge smoothing;
        // composite that image and stop.
        let per = callback_resources.get::<PerInstance>();
        let frame = per.and_then(|p| p.frame.get(&self.instance));
        if frame.is_some_and(|(m, _)| m.0) {
            if let (Some(blit), Some(mt)) = (
                callback_resources.get::<Arc<BlitPipeline>>(),
                per.and_then(|p| p.matte.get(&self.instance)),
            ) {
                render_pass.set_pipeline(&blit.pipeline);
                render_pass.set_bind_group(0, &mt.bind_group, &[]);
                render_pass.draw(0..3, 0..1);
                return;
            }
        }

        // Drawing the parts here is only safe single-sample. With smoothing on,
        // the cached pipeline is multisampled and egui's pass is not, so wgpu
        // would reject it — and `prepare` rendered them offscreen regardless, so
        // a missing target costs a frame, not the effect.
        if msaa_samples() > 1 {
            return;
        }
        // No draw lists yet (no `prepare` this frame): every part, opaque.
        let none = XrayOrder::default();
        let order = frame.map_or(&none, |(_, xo)| xo);
        draw_model(render_pass, &pipeline, gpu_parts, order);
    }
}

/// Record the model's draws into `pass`, in the order [`XrayOrder`] lays out.
/// The opaque parts first; then the translucent materials, far → near over
/// the opaque depth. Then the x-ray pass re-draws active off-view parts where
/// they are OCCLUDED (depth Greater) as accent ghosts, far → near. The ghosts
/// go over anything in front of them, active inputs included — 0.18.3 re-drew
/// the highlighted VISIBLE parts after the ghosts (a `restore` pass) so a
/// ghost never covered a nearer highlighted input, and that read as an active
/// stick swallowing an active face button behind it. The finger dots go last,
/// blended over their pads and any ghost; the depth test still hides a dot on
/// an away-facing pad, which shows as its ghost alone.
fn draw_model(pass: &mut wgpu::RenderPass<'_>, pipeline: &ControllerPipeline, parts: &[PartBuffers], order: &XrayOrder) {
    fn each<'a>(parts: &'a [PartBuffers], list: &'a [usize]) -> impl Iterator<Item = &'a PartBuffers> + 'a {
        list.iter().filter_map(move |&i| parts.get(i))
    }
    pass.set_pipeline(&pipeline.pipeline);
    for (part, late) in parts.iter().zip(order.drawn_late(parts.len())) {
        if !late {
            part.draw(pass);
        }
    }
    if !order.translucent.is_empty() {
        pass.set_pipeline(&pipeline.translucent);
        for part in each(parts, &order.translucent) {
            part.draw(pass);
        }
    }
    if !order.ghosts.is_empty() {
        pass.set_pipeline(&pipeline.xray);
        for part in each(parts, &order.ghosts) {
            part.draw_xray(pass);
        }
        if !order.restore.is_empty() {
            // The visible active parts reclaim their pixels from the ghosts, using
            // the uniforms the opaque pass set (same colour, same highlight).
            pass.set_pipeline(&pipeline.restore);
            for part in each(parts, &order.restore) {
                part.draw(pass);
            }
        }
    }
    if !order.dots.is_empty() {
        pass.set_pipeline(&pipeline.translucent);
        for part in each(parts, &order.dots) {
            part.draw(pass);
        }
    }
}

// ── Public paint API ──────────────────────────────────────────────────────────

/// Paint a controller `model` at `orientation`, tinted by `tint`, into
/// `vis_rect` while framing the camera for `full_rect` (so the model crops at
/// the frame edge rather than shrinking when partly scrolled off). Pass
/// `vis_rect == full_rect` when fully visible.
///
/// This does NOT allocate layout space — the caller reserves its own rect first
/// (matching the pinned-render pattern), so the same function serves the node
/// body and pinned/overlay instances. Model data is shared (`Arc`); GPU buffers
/// are cached across frames in the callback resources.
pub fn paint_controller_model(
    ui: &egui::Ui,
    instance: u64,
    vis_rect: egui::Rect,
    full_rect: egui::Rect,
    model: Arc<LoadedModel>,
    orientation: Quat,
    scheme: [[f32; 4]; crate::model::material::N_GROUPS],
    global_alpha: f32,
    cam_pitch: f32,
    live: ControllerLive,
    composite: f32,
) {
    let state = MeshRenderState {
        instance,
        model,
        orientation,
        full_rect,
        vis_rect,
        scheme,
        global_alpha,
        cam_pitch,
        live,
        composite,
        pipeline: None,
    };
    let paint_callback = Callback::new_paint_callback(vis_rect, state);
    ui.painter_at(vis_rect)
        .add(egui::epaint::Shape::Callback(paint_callback));
}

#[cfg(test)]
mod msaa_tests {
    use super::{msaa_samples, set_msaa_samples};

    /// wgpu accepts only a power-of-two sample count, in a texture AND in every
    /// pipeline that draws into it, so the setting can never be allowed to hand it
    /// a 3 or a 6: the mismatch is a validation error at draw time, not something
    /// a user could read a fix from.
    #[test]
    fn the_smoothing_level_snaps_to_a_sample_count() {
        let was = msaa_samples();
        for (asked, got) in [
            (0u32, 1u32),
            (1, 1),
            (2, 2),
            (3, 4),
            (4, 4),
            (5, 4),
            (6, 4),
            (7, 4),
            (8, 8),
            (16, 4),
        ] {
            set_msaa_samples(asked);
            assert_eq!(msaa_samples(), got, "{asked} samples asked for");
        }
        set_msaa_samples(was);
    }
}

#[cfg(test)]
mod vis_tests {
    use super::*;

    /// A flat 1×1 quad in the z=0 plane facing +Z, sampled on an 8×8 grid.
    fn facing_quad(flip_normals: bool) -> PartData {
        let n = if flip_normals { -Vec3::Z } else { Vec3::Z };
        let mut samples = Vec::new();
        for iy in 0..8 {
            for ix in 0..8 {
                let x = -0.5 + ix as f32 / 7.0;
                let y = -0.5 + iy as f32 / 7.0;
                samples.push((Vec3::new(x, y, 0.0), n));
            }
        }
        PartData {
            name: "quad".into(),
            vertices: Vec::new(),
            // These tests read `samples` for the occlusion measure, never the
            // mesh, so there are no UVs to keep in step with it.
            uvs: Vec::new(),
            tri_count: 0,
            transform: Mat4::IDENTITY,
            group: 0,
            centroid: Vec3::ZERO,
            avg_normal: n,
            height: 1.0,
            samples,
            two_sided: false,
        }
    }

    /// Camera on +Z looking at the origin — the quad faces it head on.
    fn pose(part_model: Mat4) -> VisPose {
        let cam = Vec3::new(0.0, 0.0, 3.0);
        let view = Mat4::look_at_rh(cam, Vec3::ZERO, Vec3::Y);
        let view_proj = Mat4::perspective_infinite_rh(45.0_f32.to_radians(), 1.0, 0.1) * view;
        // Same derivation as the renderer: the depth delta of a small step
        // toward the camera near the model centre.
        let d0 = view_proj.project_point3(Vec3::ZERO).z;
        let d1 = view_proj.project_point3(Vec3::Z * 0.01).z;
        VisPose {
            view_proj,
            part_model: vec![part_model],
            cam,
            depth_eps: (d0 - d1).abs().max(1e-6),
        }
    }

    /// The depth image a prepass of this part alone would produce: each sample's
    /// own depth at the pixel it lands on, far plane everywhere else.
    fn self_depth(part: &PartData, pose: &VisPose) -> Vec<f32> {
        let res = VIS_RES as usize;
        let mut depth = vec![1.0f32; res * res];
        let mvp = pose.view_proj * pose.part_model[0];
        for (p, _) in &part.samples {
            let clip = mvp * p.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            let px = (((ndc.x * 0.5 + 0.5) * res as f32) as usize).min(res - 1);
            let py = (((0.5 - ndc.y * 0.5) * res as f32) as usize).min(res - 1);
            depth[py * res + px] = depth[py * res + px].min(ndc.z);
        }
        depth
    }

    /// A finger dot ghosts filled in every style: the outline styles keep only
    /// edge-on fragments, and a small sphere seen through the pad from behind
    /// presents none, so the dot — the mark saying where the finger is — would
    /// disappear exactly when the pad faces away.
    #[test]
    fn a_touch_dot_always_ghosts_filled() {
        for sty in XrayStyle::ALL {
            assert_eq!(sty.ghost_style(true), XrayStyle::Solid, "{sty:?} ghosts a dot filled");
            assert_eq!(sty.ghost_style(false), sty, "a pad keeps the chosen style");
        }
    }

    #[test]
    fn unobstructed_part_reads_fully_visible() {
        let part = facing_quad(false);
        let pose = pose(Mat4::IDENTITY);
        let depth = self_depth(&part, &pose);
        let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
        assert_eq!(f[0], Some(1.0), "a part alone in front of the camera is fully visible");
    }

    #[test]
    fn part_behind_a_nearer_surface_reads_hidden() {
        let part = facing_quad(false);
        let pose = pose(Mat4::IDENTITY);
        // Something solid much closer to the camera covers the whole frame.
        let depth = vec![0.0f32; (VIS_RES * VIS_RES) as usize];
        let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
        assert_eq!(f[0], Some(0.0), "fully covered part must read as hidden");
        assert!(f[0].unwrap() < GHOST_VIS_LOW, "and must cross the ghost threshold");
    }

    #[test]
    fn half_covered_part_reads_about_half() {
        let part = facing_quad(false);
        let pose = pose(Mat4::IDENTITY);
        let res = VIS_RES as usize;
        let mut depth = self_depth(&part, &pose);
        // Occlude the right half of the frame.
        for y in 0..res {
            for x in res / 2..res {
                depth[y * res + x] = 0.0;
            }
        }
        let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
        assert!(
            (f[0].unwrap() - 0.5).abs() < 0.1,
            "half-occluded part should read near 0.5, got {:?}",
            f[0]
        );
    }

    #[test]
    fn part_outside_the_frame_is_unmeasurable() {
        let part = facing_quad(false);
        // Push it far to the side: nothing projects inside the viewport.
        let pose = pose(Mat4::from_translation(Vec3::new(50.0, 0.0, 0.0)));
        let depth = vec![0.0f32; (VIS_RES * VIS_RES) as usize];
        let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
        assert_eq!(f[0], None, "nothing in frame is not a visibility reading");
    }

    #[test]
    fn part_turned_away_is_unmeasurable() {
        // Every sample faces away, so none counts toward the total. That is an
        // absence of evidence, not evidence of visibility.
        let part = facing_quad(true);
        let pose = pose(Mat4::IDENTITY);
        let depth = vec![0.0f32; (VIS_RES * VIS_RES) as usize];
        let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
        assert_eq!(f[0], None);
    }

    /// The fail-safe that the old blanket 1.0 was reaching for, in its proper
    /// place: a part never successfully measured is not ghosted, so if the
    /// measurement stops producing data the model just renders normally.
    #[test]
    fn an_object_never_measured_is_not_ghosted() {
        let (mut ghosted, mut streak) = (false, 0u8);
        for _ in 0..50 {
            update_ghost_latch(None, GHOST_VIS_LOW, &mut ghosted, &mut streak);
        }
        assert!(!ghosted, "no measurement must leave the model rendering normally");
    }

    /// The stick regression: a multi-mesh occlusion object whose meshes are all
    /// hidden, but where one presents no camera-facing surface at all and so
    /// measures nothing. Its "nothing to reveal -> visible" default must not
    /// vote against the meshes that did measure — averaging the two fractions
    /// gives 0.5, and the stick then never ghosts however far it rotates away.
    #[test]
    fn an_unmeasurable_mesh_does_not_rescue_its_hidden_group() {
        let hidden = facing_quad(false); // faces the camera, fully covered below
        let turned_away = facing_quad(true); // no facing samples: measures nothing
        let parts = [hidden, turned_away];
        let pose = VisPose {
            part_model: vec![Mat4::IDENTITY; 2],
            ..pose(Mat4::IDENTITY)
        };
        let depth = vec![0.0f32; (VIS_RES * VIS_RES) as usize];

        // Both meshes in ONE object, the way a stick's dome/cap/rim are.
        let grouped = object_visibility_fractions(&parts, &[7, 7], &pose, &depth);
        assert_eq!(
            grouped[0], Some(0.0),
            "group is entirely hidden; the mesh that measured nothing must not lift it"
        );
        assert!(grouped[0].unwrap() < GHOST_VIS_LOW, "so the stick actually ghosts");

        // The same meshes as independent objects: the turned-away one still
        // reads visible alone, since there is genuinely nothing to x-ray.
        let separate = object_visibility_fractions(&parts, &[0, 1], &pose, &depth);
        assert_eq!(separate[0], Some(0.0));
        assert_eq!(separate[1], None, "a mesh with no facing surface has no reading");
    }

    /// Grouping must weigh meshes by the surface they present, not one vote
    /// each: a large visible mesh should outweigh a small hidden one.
    #[test]
    fn group_fraction_weighs_meshes_by_presented_surface() {
        let big = facing_quad(false);
        // Far fewer samples, so it presents far less surface to the camera.
        let small = PartData {
            samples: big.samples.iter().take(6).copied().collect(),
            ..facing_quad(false)
        };
        let parts = [big, small];
        let pose = VisPose {
            part_model: vec![Mat4::IDENTITY; 2],
            ..pose(Mat4::IDENTITY)
        };
        // Depth showing the big mesh, with the small mesh's pixels covered.
        let res = VIS_RES as usize;
        let mut depth = self_depth(&parts[0], &pose);
        for (p, _) in &parts[1].samples {
            let clip = pose.view_proj * p.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            let px = (((ndc.x * 0.5 + 0.5) * res as f32) as usize).min(res - 1);
            let py = (((0.5 - ndc.y * 0.5) * res as f32) as usize).min(res - 1);
            depth[py * res + px] = -1.0; // something much nearer
        }
        let f = object_visibility_fractions(&parts, &[3, 3], &pose, &depth);
        assert!(
            f[0].unwrap() > 0.8,
            "group dominated by its large visible mesh should read visible, got {:?}",
            f[0]
        );
        assert!(f[0].unwrap() < 1.0, "the covered mesh must still count against it");
    }

    /// Readbacks needed for the latch to flip, feeding it a steady `frac`.
    fn readbacks_to_flip(from_ghosted: bool, frac: f32) -> u32 {
        let (mut ghosted, mut streak) = (from_ghosted, 0u8);
        for n in 1..100 {
            update_ghost_latch(Some(frac), GHOST_VIS_LOW, &mut ghosted, &mut streak);
            if ghosted != from_ghosted {
                return n;
            }
        }
        panic!("latch never flipped from {from_ghosted} at frac {frac}");
    }

    /// Entering and leaving x-ray must cost the same delay. The EMA this
    /// replaced converged geometrically toward its target, so with both
    /// thresholds near zero it fell from 1.0 to under 0.05 in about seven
    /// readbacks but rose from 0.0 past 0.12 in one — un-ghosting looked
    /// seamless while re-ghosting visibly dragged.
    #[test]
    fn ghost_latch_is_symmetric_in_both_directions() {
        let to_ghost = readbacks_to_flip(false, 0.0); // fully hidden
        let to_clear = readbacks_to_flip(true, 1.0); // fully visible
        assert_eq!(to_ghost, to_clear, "x-ray must engage as fast as it clears");
        assert_eq!(to_ghost, GHOST_DEBOUNCE as u32);
    }

    /// A reading inside the hysteresis band cannot flip the latch however often
    /// it repeats — with GHOST_DEBOUNCE at 1 the band is the ONLY thing
    /// standing between a contrary measurement and a state change, so this is
    /// the property that keeps a part at the edge of occlusion from strobing.
    #[test]
    fn a_reading_in_the_band_never_flips_a_visible_part() {
        let (mut ghosted, mut streak) = (false, 0u8);
        let band = |t: f32| GHOST_VIS_LOW + GHOST_VIS_BAND * t;
        for frac in [1.0, band(0.4), 1.0, band(0.1), band(0.9), 1.0] {
            update_ghost_latch(Some(frac), GHOST_VIS_LOW, &mut ghosted, &mut streak);
            assert!(!ghosted, "only a reading under LOW may engage x-ray");
        }
    }

    /// The band between the thresholds exists so a part hovering at the edge of
    /// occlusion holds whatever state it is in instead of strobing.
    #[test]
    fn ghost_latch_holds_inside_the_hysteresis_band() {
        let mid = GHOST_VIS_LOW + GHOST_VIS_BAND * 0.5;
        for start in [false, true] {
            let (mut ghosted, mut streak) = (start, 0u8);
            for _ in 0..20 {
                update_ghost_latch(Some(mid), GHOST_VIS_LOW, &mut ghosted, &mut streak);
            }
            assert_eq!(ghosted, start, "edge-of-occlusion part must hold its state");
        }
    }

    /// The self-occlusion guard, but for parts AWAY from the model centre.
    ///
    /// `depth_eps` is derived once, from a small step toward the camera at the
    /// centre — and depth is non-linear, so the NDC delta that step produces is
    /// not the delta the same step produces nearer or further away. If the
    /// tolerance is too tight out at the model's edges, a part's own recorded
    /// surface starts reading as an occluder of itself, which shows up as x-ray
    /// flickering on the outlying parts (triggers, bumpers) rather than a clean
    /// verdict either way.
    #[test]
    fn an_offset_part_never_occludes_itself() {
        for dx in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
            for dz in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
                let part = facing_quad(false);
                let m = Mat4::from_translation(Vec3::new(dx, 0.0, dz));
                let pose = pose(m);
                let depth = self_depth(&part, &pose);
                let f = object_visibility_fractions(
                    std::slice::from_ref(&part), &[0], &pose, &depth,
                );
                assert_eq!(
                    f[0], Some(1.0),
                    "part offset ({dx}, {dz}) reads as occluding itself                      — depth epsilon too tight away from the centre",
                );
            }
        }
    }

    /// A flat, single-sided marker (a finger's dot: one plane, one baked normal,
    /// 17 vertices) has NO camera-facing sample once its surface turns away, so
    /// a facing-culled measurement returns "unmeasurable" and the latch holds
    /// "visible" forever — the dot never ghosts from the back, which is exactly
    /// when its pad faces away. `two_sided` counts the samples from both faces
    /// and lets the depth test decide, and the verdict must land on hidden.
    #[test]
    fn a_flat_marker_turned_away_still_measures_as_hidden() {
        let mut dot = facing_quad(false);
        dot.two_sided = true;
        // Past edge-on: every normal faces away from the camera.
        let pose = pose(Mat4::from_rotation_x(150.0_f32.to_radians()));
        let res = VIS_RES as usize;
        // Something nearer covers the whole frame (the pad's body).
        let depth = vec![0.0f32; res * res];

        // The control: a SOLID part (facing-culled) turned the same way has no
        // facing samples, measures nothing, and holds its old verdict.
        let solid = facing_quad(false);
        let f_solid = object_visibility_fractions(std::slice::from_ref(&solid), &[0], &pose, &depth);
        assert_eq!(f_solid[0], None, "a turned-away solid measures nothing");

        // The dot, same geometry, measured two-sided: it reports, and reports
        // hidden — 0.0, well under the ghost threshold.
        let f_dot = object_visibility_fractions(std::slice::from_ref(&dot), &[0], &pose, &depth);
        assert_eq!(f_dot[0], Some(0.0), "a two-sided marker reads hidden from the back");
        assert!(f_dot[0].unwrap() < GHOST_VIS_LOW, "and crosses the ghost threshold");
    }

    /// A hidden part rotating out of the camera's view must not pop back to
    /// "visible" as its last camera-facing sample disappears.
    ///
    /// The fraction is `visible / facing-and-in-frame`. As a part turns away
    /// that denominator shrinks, so the estimate gets noisier on fewer and
    /// fewer samples, and at zero it hits the "nothing to reveal" fail-safe of
    /// 1.0 — inverting the verdict at the exact moment the part is LEAST
    /// visible. Sweeping the part past edge-on reproduces it.
    #[test]
    fn a_part_turning_away_does_not_flip_to_visible() {
        let mut flips = 0;
        let mut prev: Option<bool> = None;
        let (mut ghosted, mut streak) = (true, 0u8);
        // Rotate from face-on toward edge-on and past it.
        for step in 0..=40 {
            let deg = 60.0 + step as f32 * 1.0; // 60° … 100°, crossing edge-on
            let part = facing_quad(false);
            let pose = pose(Mat4::from_rotation_y(deg.to_radians()));
            // Something nearer covers everything: the part IS hidden throughout.
            let depth = vec![0.0f32; (VIS_RES * VIS_RES) as usize];
            let f = object_visibility_fractions(
                std::slice::from_ref(&part), &[0], &pose, &depth,
            );
            update_ghost_latch(f[0], GHOST_VIS_LOW, &mut ghosted, &mut streak);
            if prev.is_some_and(|p| p != ghosted) {
                flips += 1;
            }
            prev = Some(ghosted);
        }
        assert_eq!(
            flips, 0,
            "x-ray flipped {flips}x while the part stayed hidden and merely              turned away — the sample count fell through the fail-safe",
        );
    }

    #[test]
    fn a_part_never_occludes_itself() {
        // The prepass contains this part's own depth, and the renderer animates
        // it with the very same matrix the test uses. Rotating it must not make
        // its own recorded surface read as an occluder.
        for deg in [0.0f32, 15.0, 30.0, 45.0, 60.0] {
            let part = facing_quad(false);
            let m = Mat4::from_rotation_y(deg.to_radians());
            let pose = pose(m);
            let depth = self_depth(&part, &pose);
            let f = object_visibility_fractions(std::slice::from_ref(&part), &[0], &pose, &depth);
            assert_eq!(f[0], Some(1.0), "self-occlusion at {deg}° — depth epsilon too tight");
        }
    }
}

#[cfg(test)]
mod touch_dot_tests {
    use super::*;

    /// A dot is as opaque as its finger presses, never vanishing on a touch too
    /// light to sense; without a pressure reading it is solid.
    #[test]
    fn a_dot_shows_its_pressure_as_opacity() {
        assert_eq!(touch_dot_alpha(None), 1.0, "no pressure sensed: solid");
        assert_eq!(touch_dot_alpha(Some(1.0)), 1.0, "at the sensor's full scale: solid");
        let light = touch_dot_alpha(Some(0.0));
        assert!(light > 0.0 && light < 0.5, "a touch without pressure still shows: {light}");
        assert!(touch_dot_alpha(Some(0.5)) > light && touch_dot_alpha(Some(0.5)) < 1.0);
        assert_eq!(touch_dot_alpha(Some(2.0)), 1.0);
        assert_eq!(touch_dot_alpha(Some(-1.0)), light);
    }

    /// The dots leave the opaque pass with the translucent parts, to be drawn
    /// once, last. (Nothing re-draws over the ghosts: an active part in front
    /// lets a hidden active part's ghost blend over it, so both read.)
    #[test]
    fn dots_are_drawn_late() {
        let order = XrayOrder { translucent: vec![1], dots: vec![3], ghosts: vec![2], ..Default::default() };
        assert_eq!(order.drawn_late(5), vec![false, true, false, true, false]);
    }

    /// The X-ray setting moves where a part starts showing through: a back
    /// button peeking out at 8% stays solid at the old 5% and x-rays at the
    /// stock half, and 0 lets go of a ghosted part.
    #[test]
    fn xray_threshold_is_the_setting() {
        let latch = |low: f32, start: bool, frac: f32| {
            let (mut ghosted, mut streak) = (start, 0u8);
            for _ in 0..4 {
                update_ghost_latch(Some(frac), low, &mut ghosted, &mut streak);
            }
            ghosted
        };
        assert!(!latch(0.05, false, 0.08), "at 5%: peeking out reads as in view");
        assert!(latch(GHOST_VIS_LOW, false, 0.08), "stock: it shows through");
        assert!(latch(0.3, true, 0.3 + GHOST_VIS_BAND * 0.5), "and holds inside the band");
        assert!(!latch(0.3, true, 0.3 + GHOST_VIS_BAND * 1.5), "leaving above it");
        assert!(!latch(0.0, true, 0.0), "0 = x-ray off, even fully hidden");
        let live = ControllerLive::default();
        assert_eq!(live.xray_low(), 0.5, "unset = stock: half");
        assert!(!latch(GHOST_VIS_LOW, false, 1.0), "a part in full view never ghosts");
    }
}

#[cfg(test)]
mod model_choice_tests {
    use super::*;

    /// Joy-Con 2 ids name no "switch", so they used to fall through to Xbox.
    /// One half is its own model; both halves behind a Combiner are the Grip.
    #[test]
    fn joycons_get_joycon_models_and_a_pair_is_the_grip() {
        assert_eq!(model_for_device("jc2:joycon2_l:da2d160f0169"), "Left Joycon");
        assert_eq!(model_for_device("sdl:joycon2_r:0"), "Right Joycon");
        let pair = ["jc2:joycon2_r:bb".to_string(), "jc2:joycon2_l:aa".to_string()];
        assert_eq!(model_for_devices(&pair).as_deref(), Some("Joycon Grip"));
        let mixed = ["gilrs:dualsense:0".to_string(), "jc2:joycon2_l:aa".to_string()];
        assert_eq!(model_for_devices(&mixed).as_deref(), Some("DualSense"), "else the top device's");
        assert_eq!(model_for_devices(&[]), None);
        // The original Joy-Con, read through SDL, is the same pair of halves.
        assert_eq!(model_for_device("sdl:joycon_l:98b6e9a1b2c3"), "Left Joycon");
        assert_eq!(model_for_device("sdl:joycon_r:98b6e9a1b2c4"), "Right Joycon");
        let pair = ["sdl:joycon_l:aa".to_string(), "sdl:joycon_r:bb".to_string()];
        assert_eq!(model_for_devices(&pair).as_deref(), Some("Joycon Grip"));
        // joycond's pair is one device that is both halves.
        assert_eq!(model_for_device("sdl:joycon_pair:i0"), "Joycon Grip");
    }

    /// A Steam Controller reaches SDL as `sdl:generic:<serial>`, an id that
    /// names nothing; its USB ids pick the model, and forgetting the pad
    /// forgets the pick.
    #[test]
    fn steam_controller_is_known_by_its_usb_ids() {
        let id = "sdl:generic:steamtestserial";
        note_device_models([(id, 0x28DE, 0x1302), ("sdl:generic:other", 0x045E, 0x0B12)]);
        assert_eq!(model_for_device(id), "Steam Controller");
        assert_eq!(model_for_device("sdl:generic:other"), "Xbox One");
        // Its analog triggers calibrate; another generic pad stays sticks-only.
        assert!(is_steam_controller(id));
        assert!(crate::panels::calibration::caps_for(id).triggers);
        assert!(!crate::panels::calibration::caps_for("sdl:generic:other").triggers);
        // Its sensors go by their own names, for as long as it is connected:
        // both the names its own reader publishes and the Misc slots SDL gives.
        assert_eq!(connected_pad_pin_names("btn_grip_l"), Some(("Grip sens L", "Grip L")));
        assert_eq!(connected_pad_pin_names("btn_cap_r"), Some(("Cap sens R", "Cap R")));
        assert_eq!(connected_pad_pin_names("btn_touchpad2"), Some(("Pad click R", "Pad R")));
        assert_eq!(connected_pad_pin_names("btn_misc5"), Some(("Grip sens L", "Grip L")));
        assert_eq!(connected_pad_pin_names("btn_misc2"), Some(("Pad click R", "Pad R")));
        assert_eq!(connected_pad_pin_names("btn_misc1"), None);
        assert_eq!(connected_pad_pin_names("btn_capture"), None, "Capture needs no other name");
        note_device_models([]);
        assert_eq!(model_for_device(id), "Xbox One");
        assert!(!is_steam_controller(id));
        assert_eq!(connected_pad_pin_names("btn_misc5"), None);
        assert_eq!(connected_pad_pin_names("btn_grip_l"), None);
    }

    /// The bundled Steam Controller loads under this viewer's part names, with
    /// one tilted touch surface per trackpad.
    #[test]
    fn steam_controller_model_has_a_surface_per_pad() {
        let m = load_model_cached("Steam Controller").expect("bundled model loads");
        let names: Vec<_> = m.parts.iter().map(|p| p.name.as_str()).collect();
        for want in ["a_button", "left_bumper", "left_stick", "left_cap", "touchpad", "touchpad2",
                     "paddle_l1", "paddle_r2", "misc1", "left_gripsense", "touch_point2"] {
            assert!(names.contains(&want), "missing {want} in {names:?}");
        }
        assert!(!names.contains(&"south_button"), "SDL names are translated");

        let [Some(l), Some(r)] = m.touch_surfaces else { panic!("a surface per pad") };
        assert!(l.center.x < -0.3 && r.center.x > 0.3, "left pad left, right pad right");
        assert!((l.half.x - 0.205).abs() < 1e-4, "half of the 0.41 width: {}", l.half.x);
        // Each pad faces up, tipped toward the player and out to its own side.
        let (lu, ru) = (l.rot * Vec3::Y, r.rot * Vec3::Y);
        assert!(lu.z > 0.2 && lu.x < 0.0 && ru.x > 0.0, "{lu} {ru}");
    }

    /// The Steam Controller's rear paddles print their word on the hand their
    /// mesh is actually on.
    ///
    /// SDL's numbers are no help to a reader: paddle1..4 run right-upper,
    /// left-upper, right-lower, left-lower, so keying a mark off the bare numbers
    /// (`paddle1` must be the left one, surely?) labels every paddle of a fork-
    /// layout model on the wrong hand. The loader translates the names once
    /// (`obj::SDL_PART_NAMES`), and the artwork is keyed off what comes out — so
    /// this checks the mark against the geometry, with the pad's own left handed
    /// to it by its left trackpad rather than assumed from an axis sign.
    #[test]
    fn steam_paddles_print_on_their_own_hand() {
        let m = load_model_cached("Steam Controller").expect("bundled model loads");
        let [Some(l), Some(r)] = m.touch_surfaces else { panic!("a surface per pad") };
        for (part, want) in [
            ("paddle_l1", "L4"),
            ("paddle_l2", "L5"),
            ("paddle_r1", "R4"),
            ("paddle_r2", "R5"),
        ] {
            let p = m.parts.iter().find(|p| p.name == part).expect(part);
            let pin = crate::model::material::icon_pin_for_part(part)
                .unwrap_or_else(|| panic!("{part} carries no mark"));
            let mark = crate::model::material::family_mark("Steam Controller", pin)
                .unwrap_or_else(|| panic!("{part} ({pin}) has no mark to print"));
            assert_eq!(mark, format!("text:{want}"), "{part} should print {want}");
            // Which hand the mesh is on: the part's own assembled-space centroid,
            // measured against the pad's trackpads rather than an assumed sign.
            let x = p.centroid.x;
            let nearer_left = (x - l.center.x).abs() < (x - r.center.x).abs();
            assert_eq!(
                nearer_left,
                want.starts_with('L'),
                "{part} prints {want}, but its mesh at x {:.2} sits on the other hand \
                 (left trackpad at {:.2}, right at {:.2})",
                x,
                l.center.x,
                r.center.x
            );
        }
    }
}
