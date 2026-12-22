//! The mappings preview: the pad's live wiring, drawn over the game.
//!
//! A transparent, click-through viewport with the connected pad's 3D model in
//! the middle and a chip for every input that is remapped RIGHT NOW - with the
//! layers that are on and the cards inside sub-patches included, because those
//! are exactly the cases a card view on the canvas hides. Each chip is joined
//! to the part it describes by a line, so the answer is spatial, not a list to
//! scan.
//!
//! ⭐ Everything drawn here is derived from the graph the processing thread is
//! running (through [`crate::mapping_routes`]) and the live signal map, not
//! from a second interpretation of the patch: a preview that guessed would be
//! believed. The model, its colours, its marks and its pose go through the
//! SAME calls the 3D Controller View's body makes, off the same node when the
//! patch has one - so the preview shows the pad the canvas shows, not a
//! second renderer that drifts from it.
//!
//! The backdrop is a radial wash: half-opaque at the centre, where the model
//! sits, fading to transparent at the screen edges, so the game shows through
//! everywhere the overlay has nothing to say.

use std::collections::HashMap;
use std::time::Duration;

use egui::epaint::{PathShape, RectShape};
use egui::viewport::ViewportId;
use egui::{
    Align2, Color32, CursorIcon, FontId, Frame, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Vec2, ViewportBuilder,
};
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use flexinput_core::Signal;
use glam::{Mat4, Quat, Vec3, Vec4};

use crate::app::FlexInputApp;
use crate::canvas::node::{Gradient, GradientKind, GradientStop, NodeData};
use crate::canvas::remapper_icons::{skin_from_device_id, Skin};
use crate::canvas::viewer::{
    c3d_apply_look, c3d_body_accent, c3d_calibrated, c3d_capacitive_glow, c3d_fx_time,
    c3d_motion_amount, c3d_motion_offset, c3d_trigger_gamma, c3d_xray_colors,
    c3d_xray_colors_visible, c3d_xray_opacity, c3d_xray_style, c3d_xray_visible,
    controller3d_devices_and_deadzone, controller3d_live, controller3d_physical_devices,
    controller3d_scheme, controller3d_style, paint_gradient_fill, pad_cals_now,
    paint_chord_chip_tinted, render_controller3d_core, render_gyro_preview_pinned,
    to_view_basis, AutomapGlowParent,
};
use crate::mapping_routes::{self, Dest, DestKind, PadMap};
use crate::model;
use crate::overlay;

/// The wash's ink. Every panel colour the overlay paints with is theme-derived
/// and assumes a dark surface behind it; this supplies one - at the centre.
const WASH: [u8; 3] = [8, 11, 17];

/// A leader line is drawn twice: a wide dark halo, then the colour on top, so
/// it reads over both the darkened centre and a bright game.
const LINE_W: f32 = 1.8;
const HALO_W: f32 = 4.6;
const HALO: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 165);

const COL_W: f32 = 336.0;
const GAP: f32 = 10.0;
const MAX_LINES: usize = 5;
// Sized for a pad read across a room (the TV case): a chip's input pill, its
// output lines and the caption all sit at comfortable reading sizes.
const CHIP_H: f32 = 30.0;
const LINE_H: f32 = 24.0;
const OUT_FONT: f32 = 15.0;
const TAG_FONT: f32 = 13.5;
const CAPTION_FONT: f32 = 15.0;

/// The accent at full brightness, saturation 85 %, hue kept: the style's
/// accent is tuned for widgets on panels, and a lit chip over a game wants
/// the pure hue. A gray accent (no saturation at all) has no hue to keep,
/// and stays as the theme set it.
fn lit_accent(c: Color32) -> Color32 {
    let (h, s, _) = to_hsv(c);
    if s < 0.05 {
        return c;
    }
    from_hsv(h, 0.85, 1.0, 255)
}

/// The lit accent's dark tone - the halo a fired line wears: the highlight's
/// own colour at a third of the brightness, not the black that reads as a
/// hole punched in the game.
fn dark_accent(c: Color32) -> Color32 {
    let (h, s, _) = to_hsv(c);
    from_hsv(h, s, 0.35, 165)
}

/// sRGB -> hue (0..360), saturation and value (0..1).
fn to_hsv(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let hue = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        ((g - b) / d).rem_euclid(6.0) * 60.0
    } else if (max - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    let sat = if max < 1e-5 { 0.0 } else { d / max };
    (hue, sat, max)
}

/// hue (0..360), saturation, value (0..1) -> colour.
fn from_hsv(h: f32, s: f32, v: f32, a: u8) -> Color32 {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgba_unmultiplied(
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
        a,
    )
}

/// The overlay's colours, read from the theme, so a chip is the inspector's
/// panel and not gray-on-nothing: every string is drawn on a plate.
#[derive(Clone, Copy)]
struct Skins {
    panel: Color32,
    edge: Color32,
    text: Color32,
    weak: Color32,
    accent: Color32,
}

impl Skins {
    fn of(ctx: &egui::Context) -> Self {
        let st = ctx.style();
        let v = &st.visuals;
        Self {
            // Like the Remapper cards: a dark plate, mostly opaque (the 15 %
            // lets the game through), and full-brightness glyphs and text over
            // it - theme panel fills read as gray on the game's own grays.
            panel: Color32::from_rgba_unmultiplied(27, 27, 27, 217),
            edge: v.widgets.noninteractive.bg_stroke.color,
            text: Color32::WHITE,
            weak: Color32::from_gray(190),
            accent: lit_accent(v.selection.bg_fill),
        }
    }

    /// A panel in the inspector's style: filled, rounded, edged.
    fn plate(&self, p: &egui::Painter, r: Rect, radius: f32, edge: Color32) {
        p.rect_filled(r, radius, self.panel);
        p.rect_stroke(r, radius, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    }
}

/// The backdrop: a radial wash - half-opaque where the model sits, gone at the
/// screen edges. Three stops, in the canvas's own gradient format (the same
/// painter the pinned elements fill with), and round however the screen isn't.
fn paint_wash(p: &egui::Painter, screen: Rect) {
    // The sampler blends stops premultiplied (as egui keeps colours), so the
    // ink goes in premultiplied: `a` is the stop's alpha.
    let a = |a: u8| {
        [
            (WASH[0] as u32 * a as u32 / 255) as u8,
            (WASH[1] as u32 * a as u32 / 255) as u8,
            (WASH[2] as u32 * a as u32 / 255) as u8,
            a,
        ]
    };
    let g = Gradient {
        kind: GradientKind::Radial,
        start: [0.5, 0.5],
        end: [1.0, 0.5],
        bias: 0.5,
        stops: vec![
            GradientStop { at: 0.0, color: a(200) },
            GradientStop { at: 0.5, color: a(90) },
            GradientStop { at: 1.0, color: [0, 0, 0, 0] },
        ],
    };
    // The shape's own colour is ignored by the fill; the wash's centre ink is
    // what it carries.
    let shape = Shape::Rect(RectShape::new(
        screen,
        0.0,
        Color32::from_rgba_premultiplied(WASH[0], WASH[1], WASH[2], 200),
        Stroke::NONE,
        StrokeKind::Inside,
    ));
    paint_gradient_fill(p, shape, screen, &g);
}

// ---------------------------------------------------------------------------
// Visibility (context state, like the info overlay's).
// ---------------------------------------------------------------------------

fn visible_id() -> Id {
    Id::from("fxi_mappings_visible")
}

/// Whether the preview is up.
pub fn overlay_visible(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(visible_id())).unwrap_or(false)
}

/// Show or hide it. The header button, the Home + D-pad Left gamepad chord,
/// Escape, and the viewport's own close request all come through here.
pub fn set_overlay_visible(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(visible_id(), on));
    ctx.request_repaint();
}

/// The header's toggle, in the Panic strip: the same kind of control ("stop,
/// and look at what the pad itself is doing").
pub fn render_overlay_toggle(ui: &mut egui::Ui, h: f32) {
    let ctx = ui.ctx().clone();
    let on = overlay_visible(&ctx);
    let label = if on { "Mappings: on" } else { "Mappings" };
    let mut btn =
        egui::Button::new(egui::RichText::new(label).size(crate::settings::ui_size(12.0)))
            .min_size(Vec2::new(84.0, h));
    // The theme's own accent: the clamped one is for the overlay's chips and
    // lines, where it must read against the pad's model.
    let accent = ui.visuals().selection.bg_fill;
    if on {
        btn = btn
            .fill(Color32::from_rgba_premultiplied(accent.r(), accent.g(), accent.b(), 60))
            .stroke(Stroke::new(1.0_f32, accent));
    }
    let resp = ui.add(btn).on_hover_text(
        "Show what every input on the pad is wired to right now - layers and sub-patches \
         included - over the game.\nHome + D-pad Left, and Escape to close. The pad's output \
         is held from the game while it is up.",
    );
    if resp.clicked() {
        set_overlay_visible(&ctx, !on);
    }
}

// ---------------------------------------------------------------------------
// The pad's viewer, and its pose.
// ---------------------------------------------------------------------------

/// The 3D Controller View on this pad's bus, if the patch has one: the node
/// whose input 0 traces back to `dev`. Everything about the model - its
/// scheme, its materials and marks, its camera, and the Orientation pin a
/// graph can wire to pose it - is that node's to say, so the preview asks it
/// rather than inventing defaults the canvas's own viewer would overrule.
fn find_viewer(snarl: &Snarl<NodeData>, dev: &str) -> Option<NodeId> {
    snarl.nodes_ids_data().find_map(|(id, n)| {
        if n.value.module_id != "display.controller3d" {
            return None;
        }
        let src = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()?;
        controller3d_physical_devices(snarl, src, None)
            .iter()
            .any(|(d, _)| d == dev)
            .then_some(id)
    })
}

/// The pad's bus wire feeding `node`'s Device input, for the skin and deadzone
/// traces the canvas's body runs.
fn bus_of(snarl: &Snarl<NodeData>, node: NodeId) -> Option<OutPinId> {
    snarl.in_pin(InPinId { node, input: 0 }).remotes.first().copied()
}

fn quat_from(v: Vec4) -> Option<Quat> {
    let q = Quat::from_xyzw(v.x, v.y, v.z, v.w);
    (q.length_squared() > 1e-6).then(|| to_view_basis(q.normalize()))
}

/// The integrated pose a 3DOF to 2D publishes for its Orientation output
/// (`last_out[5]`, the same value its own preview draws), in view basis. A
/// JSM publishes the same kind of quaternion on its trailing gyro-view slot
/// (`jsm_gyro_view_out`, the one its Tune panel's Gyro space visualiser
/// draws), so a patch whose gyro is JSM's own poses the model too.
fn dof_quat(snarl: &Snarl<NodeData>, dof: NodeId) -> Option<Quat> {
    let n = snarl.get_node(dof)?;
    let slot = if n.module_id == "module.jsm" {
        flexinput_engine::eval::jsm_gyro_view_out(n.outputs.len())
    } else {
        5
    };
    n.extra
        .last_out
        .get(slot)
        .copied()
        .flatten()
        .and_then(|s| match s {
            Signal::Vec4(v) => Some(v),
            _ => None,
        })
        .and_then(quat_from)
}

/// A 3DOF to 2D on this pad's bus, at any depth, and the pose it publishes.
///
/// ⭐ The walk is recursive with an explicit parent frame, and it reads
/// `last_out[5]` in the snarl that OWNS the module. A shared helper hands back
/// a node id from whichever snarl it found the module in, and node ids are
/// per-slab: looking an inner module up in the top canvas answers with some
/// unrelated node, so a patch whose 3DOF sits inside a sub-patch - the shape a
/// Sininput/adapter patch takes, where the mappings AND the gyro live in one -
/// reports no pose at all. The bus test is the canvas's own trace (an AutoMap
/// input popped back out through inlets to its physical source), so the module
/// found is the one the tick runs on this pad.
fn dof_on_bus(
    snarl: &Snarl<NodeData>,
    parents: Option<&AutomapGlowParent<'_>>,
    dev: &str,
) -> Option<Quat> {
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.module_id == "processing.gyro_3dof" || n.value.module_id == "module.jsm" {
            if let Some(src) = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()
            {
                let traced = controller3d_physical_devices(snarl, src, parents);
                if traced.iter().any(|(d, _)| d == dev) {
                    if let Some(q) = dof_quat(snarl, id) {
                        return Some(q);
                    }
                }
            }
        }
        if let Some(sp) = &n.value.subpatch {
            let frame = AutomapGlowParent { snarl, subpatch_node_id: id, prev: parents };
            if let Some(q) = dof_on_bus(&sp.snarl, Some(&frame), dev) {
                return Some(q);
            }
        }
    }
    None
}

/// The 3DOF to 2D on this pad's bus, paired with the snarl that OWNS it, at any
/// depth. The preview is drawn from that node's own params and published outputs
/// (its view, its aim, its pointers), so like the pose, it has to be read in the
/// snarl the module lives in - a node id means nothing in a slab it is not in.
fn find_dof<'a>(
    snarl: &'a Snarl<NodeData>,
    parents: Option<&AutomapGlowParent<'_>>,
    pops: &[Pop<'a>],
    dev: &str,
) -> Option<(&'a Snarl<NodeData>, NodeId, Vec<Pop<'a>>)> {
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.module_id == "processing.gyro_3dof" || n.value.module_id == "module.jsm" {
            if let Some(src) = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()
            {
                let traced = controller3d_physical_devices(snarl, src, parents);
                if traced.iter().any(|(d, _)| d == dev) {
                    return Some((snarl, id, pops.to_vec()));
                }
            }
        }
        if let Some(sp) = &n.value.subpatch {
            let frame = AutomapGlowParent { snarl, subpatch_node_id: id, prev: parents };
            let mut np = pops.to_vec();
            np.push(Pop { snarl, node: id });
            if let Some(found) = find_dof(&sp.snarl, Some(&frame), &np, dev) {
                return Some(found);
            }
        }
    }
    None
}

/// Where the gyro's outputs finally land, and the response curves on the way.
/// The pad's current orientation, the canvas 3D body's own cascade:
///
/// 1. the viewer's Orientation pin: an explicit wire always wins, so a graph
///    can pose the model from anything - which is the usual Orient-mode wiring,
///    the 3DOF's Orientation output into the viewer beside the bus.
/// 2. a 3DOF to 2D on this pad's bus, at any depth: it integrates a pose for
///    that output anyway, so the value arrives with no extra wire and is the
///    module's own integration - drift-corrected, scaled, reset-able - not a
///    second one to disagree with.
/// 3. a pad that publishes a fused pose on the bus pin `orientation` (a Joy-Con
///    2 does), read from the live signals.
///
/// `None` (the pad rests at the viewer's pitch) when the patch has none.
fn pad_pose(
    snarl: &Snarl<NodeData>,
    viewer: Option<NodeId>,
    signals: &HashMap<(String, String), Signal>,
    dev: &str,
) -> Option<Quat> {
    // 1. The Orientation pin (index 1), as the body reads it.
    if let Some(v) = viewer {
        if let Some(q) = snarl
            .get_node(v)
            .and_then(|n| n.extra.last_signals.get(1).copied().flatten())
            .and_then(|s| match s {
                Signal::Vec4(v) => Some(v),
                _ => None,
            })
            .and_then(quat_from)
        {
            return Some(q);
        }
    }
    // 2. A 3DOF feeding the pad's bus, top canvas and every sub-patch.
    if let Some(q) = dof_on_bus(snarl, None, dev) {
        return Some(q);
    }
    // 3. The device's own fused pose pin.
    signals
        .get(&(dev.to_string(), "orientation".to_string()))
        .and_then(|s| match s {
            Signal::Vec4(v) => Some(*v),
            _ => None,
        })
        .and_then(quat_from)
}

// ---------------------------------------------------------------------------
// The camera, mirroring `model::callback`'s `prepare` so the projected anchors
// land on the parts as the GPU paints them.
// ---------------------------------------------------------------------------

struct Proj {
    view_proj: Mat4,
    center: Vec3,
    orient: Quat,
    /// The motion cue's linear shift, in model space: the renderer slides the
    /// model by it, so the anchors and their lines must slide with it -
    /// rotation alone would leave the lines behind when the pad drifts.
    offset: Vec3,
    /// Unit vector from the model's centre to the camera: a part whose turned
    /// normal faces it is on the camera's side of the shell.
    cam_dir: Vec3,
    size: Vec2,
    origin: Pos2,
}

impl Proj {
    fn new(
        center: Vec3,
        radius: f32,
        orient: Quat,
        offset: Vec3,
        cam_pitch: f32,
        size: Vec2,
        origin: Pos2,
    ) -> Self {
        // The framing, the FOVs, the up axis and the near plane, as `prepare`
        // computes them - the shader draws clip = (proj * view) * model * pos
        // with `model` = the rotation about the model's centre, which is what
        // `project` below applies.
        let aspect = (size.x / size.y.max(1.0)).max(1e-3);
        let fov_y = 45f32.to_radians();
        let fov_x = 2.0 * ((fov_y * 0.5).tan() * aspect).atan();
        let limiting = fov_y.min(fov_x).max(1e-3);
        let dist = (radius / (limiting * 0.5).sin()) * 1.3;
        let near = (dist - radius).max(0.01);

        let proj = Mat4::perspective_infinite_rh(fov_y, aspect, near);
        let cp = cam_pitch.clamp(-1.4, 1.4);
        let eye = center + dist * Vec3::new(0.0, cp.sin(), cp.cos());
        let view = Mat4::look_at_rh(eye, center, Vec3::Y);

        Self { view_proj: proj * view, center, orient, offset, cam_dir: (eye - center).normalize(), size, origin }
    }

    /// Whether a part's (turned) face points at the camera. The x-ray pass
    /// ghosts what the shell hides; the leader line to a hidden part is drawn
    /// the same way - hatched and faded - so it reads as "behind", not as a
    /// line to nothing.
    fn facing(&self, n_world: Vec3) -> bool {
        n_world.dot(self.cam_dir) > 0.05
    }

    /// A part's assembled-space centroid, turned by the pose about the model's
    /// centre (exactly what the renderer's part matrices do), to screen points
    /// in the child viewport's own coordinates.
    fn project(&self, centroid: Vec3) -> Option<Pos2> {
        let p = self.orient * (centroid - self.center) + self.center + self.offset;
        let clip = self.view_proj * p.extend(1.0);
        (clip.w > 0.0).then(|| {
            let x = clip.x / clip.w;
            let y = clip.y / clip.w;
            Pos2::new(
                self.origin.x + (x * 0.5 + 0.5) * self.size.x,
                self.origin.y + (0.5 - y * 0.5) * self.size.y,
            )
        })
    }
}

/// The part a pin sits on. Part names are the `.obj` stems ("west_button",
/// "paddle1", "touchpad"), and pin ids are the bus names ("btn_west",
/// "btn_paddle_l1", "mouse_left") - they rhyme but do not match, so the join is
/// a table first, a stem heuristic second. `None` (a chip with no line) when
/// the model has nothing by that name.
/// Pin id -> the model parts that stand for it, in priority order (the first
/// name the model has wins).
const PART_ALIASES: &[(&str, &[&str])] = &[
    ("btn_paddle_l1", &["paddle1", "back_left"]),
    ("btn_paddle_l2", &["paddle2", "back_left_low"]),
    ("btn_paddle_r1", &["paddle3", "back_right"]),
    ("btn_paddle_r2", &["paddle4", "back_right_low"]),
    ("btn_lb", &["left_shoulder", "left_bumper"]),
    ("btn_rb", &["right_shoulder", "right_bumper"]),
    ("btn_lt_dig", &["left_trigger"]),
    ("btn_rt_dig", &["right_trigger"]),
    // SDL's names for the face buttons: the fork's models (a Steam Controller
    // included) name the parts a_button / b_button / x_button / y_button, and
    // the bus spells the controls btn_south / btn_east / btn_west / btn_north.
    ("btn_south", &["a_button", "south_button"]),
    ("btn_east", &["b_button", "east_button"]),
    ("btn_west", &["x_button", "west_button"]),
    ("btn_north", &["y_button", "north_button"]),
    // The Steam Controller's three-dot button: its own reports call it CAPTURE,
    // SDL puts the same control in Misc 1.
    ("btn_capture", &["misc1"]),
    ("left_trigger", &["left_trigger"]),
    ("right_trigger", &["right_trigger"]),
    ("btn_ls", &["left_stick_cap", "left_stick", "left_ring"]),
    ("btn_rs", &["right_stick_cap", "right_stick", "right_ring"]),
    ("left_stick", &["left_stick_cap", "left_stick", "left_ring"]),
    ("right_stick", &["right_stick_cap", "right_stick", "right_ring"]),
    ("left_stick_x", &["left_stick_cap", "left_stick", "left_ring"]),
    ("left_stick_y", &["left_stick_cap", "left_stick", "left_ring"]),
    ("right_stick_x", &["right_stick_cap", "right_stick", "right_ring"]),
    ("right_stick_y", &["right_stick_cap", "right_stick", "right_ring"]),
    ("mouse_left", &["touchpad"]),
    ("mouse_right", &["touchpad"]),
    ("mouse_middle", &["touchpad"]),
    ("btn_touchpad", &["touchpad"]),
    ("touch1_xy", &["touchpad"]),
    // The second touch field: on a two-pad controller (a Steam Controller) it
    // is the model's own right trackpad, the SDL fork's renamed `misc2`;
    // everywhere else it is the second finger on the one `touchpad`.
    ("touch2_xy", &["touchpad2", "touchpad"]),
    ("touch1_x", &["touchpad"]),
    ("touch1_y", &["touchpad"]),
    ("touch2_x", &["touchpad2", "touchpad"]),
    ("touch2_y", &["touchpad2", "touchpad"]),
    ("btn_start", &["start_button"]),
    ("btn_back", &["back_button", "select_button"]),
    ("btn_guide", &["guide_button"]),
    ("btn_misc1", &["misc1"]),
    ("btn_misc2", &["misc2"]),
    ("dpad_x", &["dpad_right", "dpad_left"]),
    ("dpad_y", &["dpad_down", "dpad_up"]),
];

fn part_for_pin<'a>(parts: &'a [model::callback::PartData], pin: &str) -> Option<&'a model::callback::PartData> {
    let n = pin.to_ascii_lowercase();
    // An alias list is priority-ordered: take the first name the model has, so
    // a Steam Controller's right trackpad anchors its own chip and a one-pad
    // model's second finger anchors the one pad.
    if let Some((_, names)) = PART_ALIASES.iter().find(|(p, _)| *p == n) {
        for name in *names {
            if let Some(p) = parts.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
                return Some(p);
            }
        }
    }
    let hit = |p: &model::callback::PartData| part_matches(&p.name.to_ascii_lowercase(), &n);
    let mut best: Option<&model::callback::PartData> = None;
    for p in parts {
        if !hit(p) {
            continue;
        }
        // The shortest matching name is the specific part, not a group of them.
        if best.is_none_or(|b| p.name.len() < b.name.len()) {
            best = Some(p);
        }
    }
    best
}

/// The name join, split out for testing: `q` is the part name (a `.obj` stem),
/// `n` the lowercased pin id.
fn part_matches(q: &str, n: &str) -> bool {
    let names: &[&str] = PART_ALIASES
        .iter()
        .find(|(p, _)| *p == n)
        .map(|(_, names)| *names)
        .unwrap_or(&[]);
    names.contains(&q)
        || q == n
        || q == format!("{n}_button")
        || q.trim_end_matches("_button") == n.strip_prefix("btn_").unwrap_or(n)
}

// ---------------------------------------------------------------------------
// Layout: the model's square, the two chip columns, the caption.
// ---------------------------------------------------------------------------

/// The square the model is painted in: centred between the two columns, with
/// the caption's row kept clear above it.
fn plate_rect(screen: Rect) -> Rect {
    let top = screen.min.y + GAP + 34.0;
    let avail = Rect::from_min_max(
        Pos2::new(screen.min.x + COL_W + GAP, top),
        Pos2::new(screen.max.x - COL_W - GAP, screen.max.y - GAP),
    );
    if !avail.is_positive() {
        return screen;
    }
    let d = avail.width().min(avail.height()).max(120.0);
    Rect::from_center_size(avail.center(), Vec2::splat(d))
}

/// The chip columns, one per side, full height.
fn columns(screen: Rect) -> (Rect, Rect) {
    let top = screen.min.y + GAP + 34.0;
    let bottom = screen.max.y - GAP;
    let w = (COL_W - GAP).max(80.0);
    (
        Rect::from_min_max(
            Pos2::new(screen.min.x + GAP, top),
            Pos2::new(screen.min.x + GAP + w, bottom),
        ),
        Rect::from_min_max(
            Pos2::new(screen.max.x - GAP - w, top),
            Pos2::new(screen.max.x - GAP, bottom),
        ),
    )
}

/// One chip line: its words, the colour they carry, and whether the words are a
/// pad pin (drawn as a mini pin chip in the OUTPUT device's glyphs, so a bus
/// that lands on a DS4 reads with Cross glyphs, not raw ids). `dev` marks a
/// virtual device whose canvas icon rides the line (a pass-through row).
#[derive(Debug, Clone, Default)]
struct OutLine {
    text: String,
    color: Option<Color32>,
    pin: bool,
    dev: Option<String>,
    /// A Macro port's icon: (icon key, embedded custom SVG). Drawn after the
    /// text, beside the device icon a pass-through line carries.
    icon: Option<(String, String)>,
    /// Where clicking this line points: the module (and card) that
    /// implements the binding it names, so a click on a gyro-widget row
    /// opens the editor where the setting lives.
    jump: Option<JumpRef>,
}

/// A line's jump address: the chain of node ids from the tab canvas to the
/// module that owns the binding, the card list (and card id) when the binding
/// is a mapping, and whether the ring belongs on the card's response-curve
/// section (a curve click on a card) rather than the card.
#[derive(Debug, Clone)]
struct JumpRef {
    path: Vec<usize>,
    scope: &'static str,
    cid: Option<String>,
    curve: bool,
}

/// The full click request: a `JumpRef` plus the digital-triggers bridge's
/// destination pin - a source-level setting no card list spells, which names
/// the analog trigger it drives.
#[derive(Debug, Clone)]
struct JumpRequest {
    path: Vec<usize>,
    scope: &'static str,
    cid: Option<String>,
    dest: Option<String>,
    curve: bool,
}

impl From<JumpRef> for JumpRequest {
    fn from(jr: JumpRef) -> Self {
        Self { path: jr.path, scope: jr.scope, cid: jr.cid, dest: None, curve: jr.curve }
    }
}

/// The card-rect channel's key for a ring: the card itself, or its
/// response-curve section (a curve click on the card).
pub(crate) fn jump_rect_cid(cid: &str, curve: bool) -> String {
    if curve { format!("{cid}~curve") } else { cid.to_string() }
}

/// A response curve as the chip shows it: the module's own shape, plus the
/// layer's coloured bend over it (`layers::curve_tint`, the same line the curve
/// graphs draw), previewed in a box where the mapping runs through it.
#[derive(Clone, Debug)]
struct CurveThumb {
    /// The node uid, to find the layer's curve tint for it.
    node: usize,
    pts: Vec<[f32; 2]>,
    biases: Vec<f32>,
    i0: f32,
    i1: f32,
    o0: f32,
    o1: f32,
    /// A mapping card's activation threshold, on the curve's OUTPUT (the
    /// card graph's dashed line). Wire-curve modules have none.
    threshold: Option<f32>,
    /// The module's live input range (`in_max`): the live dot normalizes the
    /// signal into the drawing by this, exactly as the module graph's channel
    /// dot does. Bipolar thumbs normalize by their -1..1 draw range.
    norm1: f32,
    /// The graph's Log/Exp scale (-1..1): the live dot's x rides the same
    /// scaled domain the curve is authored on, so the dot and the line agree.
    scale_t: f32,
    /// The module graph's own trail length (`trail_ms`, the graphs' standard
    /// 300 ms by default) - the live dot drags exactly the trail that graph
    /// shows, not a one-size value.
    trail_ms: u32,
    /// The graph's Abs switch: the dot normalizes |input| over the authored
    /// input range; signed curves map the raw input between in0..in1.
    absolute: bool,
    /// The dot's normalization range (`CurveView`'s in-axis): for a motion
    /// curve this is the unit's -1..1 of full scale, for a plain curve the
    /// authored `in_min..in_max`.
    in0: f32,
    in1: f32,
    /// The full path (from the top canvas) to the node this thumb was read
    /// from, so the live dot can be read off the node itself every frame.
    path: Vec<usize>,
    /// The dot rides THIS node's own input (`extra.last_signals[0]` - the
    /// calibrated, deadzoned value the module's graph shows), not the pin's
    /// raw signal. A card's entry-curve thumb is false: its dot is the
    /// caller's pin magnitude, as the card graph gates on the pin.
    live_from_node: bool,
    /// The card whose entry curve this is (`path` = the card's module,
    /// and the click rings that card's response-curve section). A wire
    /// curve module's thumb names no card: the click opens the module.
    card_cid: Option<String>,
}

/// The thumb read off a Response Curve module's params (read-only: a preview
/// never initialises a node it does not own). `None` for a curve the user has
/// never set: an untitled 0..1 identity is not a preview of anything, and a
/// chip full of invented diagonals is worse than no chip. Only a real, authored
/// curve earns a thumbnail.
fn curve_thumb(n: &NodeData, node: usize, path: Vec<usize>) -> Option<CurveThumb> {
    let pts: Vec<[f32; 2]> = n
        .params
        .get("points")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let a = p.as_array()?;
                    Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                })
                .collect()
        })?;
    if pts.len() < 2 {
        return None;
    }
    let biases = n
        .params
        .get("biases")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|b| b.as_f64().map(|f| f as f32)).collect())
        .unwrap_or_default();
    let f = |k: &str, d: f64| n.params.get(k).and_then(|v| v.as_f64()).unwrap_or(d) as f32;
    // The drawing domain and the dot's normalization, exactly as the module's
    // own graph lays them out (`CurveView`): the Abs switch, the Log/Exp
    // squeeze, and - for a curve picked on a motion pin - the unit's fraction
    // of full scale the graph draws, so a 500 deg/s curve previews on 500,
    // not on the sensor's raw range.
    let scale_t = f("scale_t", 0.0);
    let is_vec = n.module_id == "module.vec_response_curve";
    let absolute = is_vec || n.params.get("absolute").and_then(|v| v.as_bool()).unwrap_or(true);
    let view = crate::canvas::viewer::CurveView::resolve(
        Some(n),
        absolute,
        scale_t,
        [f("in_min", -1.0), f("in_max", 1.0), f("out_min", -1.0), f("out_max", 1.0)],
    );
    let (i0, i1, o0, o1) = (view.x_lo, view.x_hi, view.y_lo, view.y_hi);
    Some(CurveThumb {
        node,
        pts,
        biases,
        i0,
        i1,
        o0,
        o1,
        threshold: None,
        norm1: view.in_max.abs(),
        scale_t,
        trail_ms: f("trail_ms", 300.0).max(0.0) as u32,
        absolute,
        in0: view.in_min,
        in1: view.in_max,
        path,
        live_from_node: true,
    card_cid: None})
}

/// The gate a mapping card carries: its own response curve (`curve`, the card
/// graph's line) and the activation `threshold` held on the curve's output.
/// A threshold with no curve is the common trigger shape - it previews as the
/// identity line with its gate drawn, because the card's graph shows exactly
/// that. No curve and no gate: the card shapes nothing.
fn card_gate(
    top: &Snarl<NodeData>,
    path: &[usize],
    c: &crate::mapping_routes::Card,
) -> (Option<CurveThumb>, Option<f32>) {
    let Some((snarl, node)) = resolve_snarl(top, path) else { return (None, None) };
    let Some(n) = snarl.get_node(node) else { return (None, None) };
    let entry = n
        .params
        .get(c.list)
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|e| {
                    c.cid.as_deref().is_some_and(|id| {
                        e.get(flexinput_core::layers::CARD_ID).and_then(|v| v.as_str())
                            == Some(id)
                    })
                })
                .or(arr.get(c.index))
        });
    let Some(entry) = entry else { return (None, None) };
    let threshold =
        entry.get("threshold").and_then(|v| v.as_f64()).map(|t| t.clamp(0.0, 1.0) as f32);
    let pts: Vec<[f32; 2]> = entry
        .get("curve")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let a = p.as_array()?;
                    Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                })
                .collect()
        })
        .unwrap_or_default();
    if pts.len() < 2 {
        // A gate with no curve: the identity line, with the gate on it.
        let pts = if threshold.is_some() {
            vec![[0.0, 0.0], [1.0, 1.0]]
        } else {
            return (None, None);
        };
        return (
            Some(CurveThumb {
                node: node.0,
                pts,
                biases: vec![],
                i0: 0.0,
                i1: 1.0,
                o0: 0.0,
                o1: 1.0,
                threshold,
                norm1: 1.0,
                scale_t: 0.0,
                trail_ms: 300,
                absolute: true,
                in0: -1.0,
                in1: 1.0,
                path: path.to_vec(),
                live_from_node: false,
            card_cid: c.cid.clone()}),
            threshold,
        );
    }
    (
        Some(CurveThumb {
            node: node.0,
            pts,
            biases: vec![],
            i0: 0.0,
            i1: 1.0,
            o0: 0.0,
            o1: 1.0,
            threshold,
            norm1: 1.0,
            scale_t: 0.0,
            trail_ms: 300,
            absolute: true,
            in0: -1.0,
            in1: 1.0,
            path: path.to_vec(),
            live_from_node: false,
        card_cid: c.cid.clone()}),
        threshold,
    )
}

fn paint_curve(
    p: &egui::Painter,
    ctx: &egui::Context,
    top: &Snarl<NodeData>,
    r: Rect,
    c: &CurveThumb,
    live: Option<f32>,
    src: &str,
) {
    // The Remapper card's own graph chrome, at thumbnail scale: the same box,
    // the same faint grid and identity diagonal, the curve sampled across the
    // range in the card's stroke, and a layer's bend over it in the layer's
    // colour - so the preview is a small version of the graph the card draws,
    // not an invented picture of it.
    let (bg, outline) = crate::canvas::viewer::graph_chrome(None);
    p.rect_filled(r, 2.0, bg);
    if let Some(st) = outline {
        p.rect_stroke(r, 2.0, st, StrokeKind::Inside);
    }
    let (grid_faint, grid_axis) = crate::canvas::viewer::graph_grid_colors(None);
    let gs = Stroke::new(0.5_f32, grid_faint);
    let sx = (c.i1 - c.i0).max(1e-3);
    let sy = (c.o1 - c.o0).max(1e-3);
    let map = |x: f32, y: f32| {
        Pos2::new(
            (r.min.x + (x - c.i0) / sx * r.width()).clamp(r.min.x, r.max.x),
            (r.max.y - (y - c.o0) / sy * r.height()).clamp(r.min.y, r.max.y),
        )
    };
    for k in 1..4 {
        let x = c.i0 + sx * k as f32 / 4.0;
        p.line_segment([map(x, c.o0), map(x, c.o1)], gs);
        let y = c.o0 + sy * k as f32 / 4.0;
        p.line_segment([map(c.i0, y), map(c.i1, y)], gs);
    }
    if c.i0 <= 0.0 && c.i1 >= 0.0 && c.o0 <= 0.0 && c.o1 >= 0.0 {
        let (lo, hi) = (c.i0.max(c.o0), c.i1.min(c.o1));
        p.line_segment([map(lo, lo), map(hi, hi)], Stroke::new(0.5_f32, grid_axis));
    }
    let steps = 60usize;
    let sampled = |pts: &[[f32; 2]], biases: &[f32]| -> Vec<Pos2> {
        (0..=steps)
            .map(|i| {
                let x = c.i0 + sx * i as f32 / steps as f32;
                map(x, flexinput_engine::sample_curve(pts, x, biases).clamp(c.o0, c.o1))
            })
            .collect()
    };
    for w in sampled(&c.pts, &c.biases).windows(2) {
        p.line_segment([w[0], w[1]], Stroke::new(1.5_f32, crate::settings::tinted_gray(200)));
    }
    // The layer's bend, keyed by the curve node's full path on the context the
    // canvas published tints on (the main one - the viewport's data is empty).
    // The live dot rides THIS shape: it is the curve the signal is running
    // along at the layer's level, not the patch's resting line.
    let bend = crate::layers::curve_tint_path(ctx, &c.path, &c.pts, &c.biases);
    if let Some((bpts, bbiases, col)) = &bend {
        p.add(Shape::line(sampled(bpts, bbiases), Stroke::new(2.0_f32, *col)));
    }
    // The card's activation threshold: the dashed line on the curve's OUTPUT,
    // in the card graph's orange.
    if let Some(th) = c.threshold {
        let y = th.clamp(c.o0, c.o1);
        let ln = [map(c.i0, y), map(c.i1, y)];
        for seg in dash_segments(&ln, 5.0, 4.0) {
            p.line_segment([seg[0], seg[1]], Stroke::new(1.2_f32, Color32::from_rgb(255, 170, 60)));
        }
    }
    // The live dot, riding the curve with the module graph's standard 300 ms
    // trail: graph-x is the signal's share of the curve's input range (the
    // magnitude the card gates on), the dot sits on the sampled curve, green
    // past the threshold line, blue under it.
    let at = |x: f32| match &bend {
        Some((bpts, bbiases, _)) => flexinput_engine::sample_curve(bpts, x, bbiases).clamp(c.o0, c.o1),
        None => flexinput_engine::sample_curve(&c.pts, x, &c.biases).clamp(c.o0, c.o1),
    };
    // A bus curve's dot rides the value the module itself sees on its input
    // (calibrated, deadzoned); a card's entry curve gates on the caller's pin.
    let Some(raw) = (if c.live_from_node { curve_live(top, c).or(live) } else { live }) else {
        return;
    };
    // The dot rides the same scaled domain the graph draws on: `scale_t` is
    // the graph's Log/Exp squeeze, and it maps the raw share of the input
    // range into graph x exactly as the module graph's channel dot does.
    let gx = if c.absolute {
        flexinput_engine::curve_scale((raw.abs() / c.norm1.max(1e-3)).clamp(0.0, 1.0), c.scale_t)
    } else {
        let n = ((raw - c.in0) / (c.in1 - c.in0).max(1e-3) * 2.0 - 1.0).clamp(-1.0, 1.0);
        n.signum() * flexinput_engine::curve_scale(n.abs(), c.scale_t)
    };
    let dur = std::time::Duration::from_millis(c.trail_ms.max(1) as u64);
    let now = std::time::Instant::now();
    type Trail = std::collections::VecDeque<(f32, std::time::Instant)>;
    let tid = egui::Id::new(("flexio_overlay_trail", c.node, src));
    let mut tr: Trail = ctx.data(|d| d.get_temp::<Trail>(tid).unwrap_or_default());
    tr.push_back((gx, now));
    while tr.len() > 120 {
        tr.pop_front();
    }
    while tr.front().is_some_and(|&(_, t)| now.duration_since(t) > dur) {
        tr.pop_front();
    }
    let snap: Vec<(f32, std::time::Instant)> = tr.iter().copied().collect();
    ctx.data_mut(|d| d.insert_temp(tid, tr));
    let head = Color32::from_rgb(90, 200, 255);
    for w in snap.windows(2) {
        let (x0, _) = w[0];
        let (x1, t1) = w[1];
        let age = now.duration_since(t1).as_secs_f32() / dur.as_secs_f32();
        let alpha = ((1.0 - age.clamp(0.0, 1.0)) * 220.0) as u8;
        let col = Color32::from_rgba_unmultiplied(head.r(), head.g(), head.b(), alpha);
        let n = ((x1 - x0).abs() / sx * 80.0).max(1.0) as usize;
        let mut prev = map(x0, at(x0));
        for i in 1..=n {
            let x = x0 + (x1 - x0) * i as f32 / n as f32;
            let next = map(x, at(x));
            p.line_segment([prev, next], Stroke::new(1.5_f32, col));
            prev = next;
        }
    }
    let gy = at(gx);
    let col = if c.threshold.is_some_and(|th| gy >= th) {
        Color32::from_rgb(110, 230, 130)
    } else {
        head
    };
    p.circle_filled(map(gx, gy), 3.0, col);
}

/// What a layer edits, a line each - the layer tooltip's rows, including the
/// card list it carries (the tooltip's own `describe` keeps to params; a layer
/// whose whole point IS a card needs to say so).
fn layer_rows(l: &crate::layers::Layer, prefix: &[usize], top: &Snarl<NodeData>) -> Vec<String> {
    l.settings
        .iter()
        .filter(|s| crate::layers::layered_key(&s.key))
        .map(|s| {
            let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
            let module = crate::layers::node_at(top, &path)
                .map_or_else(|| "(gone)".to_string(), |n| n.display_name.clone());
            if flexinput_core::layers::is_card_diff(&s.value) {
                let n = |k: &str| s.value.get(k).and_then(|v| v.as_array()).map_or(0, |a| a.len());
                format!(
                    "{module} › cards: {} changed, {} removed",
                    n(flexinput_core::layers::CARDS_CHANGED),
                    n(flexinput_core::layers::CARDS_REMOVED)
                )
            } else {
                format!("{module} › {}: {}", s.key, value_brief(&s.value))
            }
        })
        .collect()
}

fn value_brief(v: &serde_json::Value) -> String {
    if let Some(b) = v.as_bool() {
        return (if b { "on" } else { "off" }).to_string();
    }
    if let Some(f) = v.as_f64() {
        return format!("{f}");
    }
    if let Some(t) = v.as_str() {
        return t.to_string();
    }
    if let Some(a) = v.as_array() {
        return format!("{} pts", a.len());
    }
    "…".to_string()
}

/// The leader line's route: straight out of the chip's inner-edge centre for a
/// per-rank run, then a single angled segment onto the part as it sits on the
/// turned model. The run length staggers by rank so lines leaving one part (the
/// trigger pair) fan out instead of stacking.
fn route_pts(a: Pos2, rect: Rect, side: u8, rank: usize) -> Vec<Pos2> {
    // Leave the chip through the edge that FACES the model: a left-column
    // chip is joined at its right edge, a right-column chip at its left.
    let dir = if side == 0 { 1.0f32 } else { -1.0 };
    let edge = Pos2::new(
        if side == 0 { rect.max.x + 2.0 } else { rect.min.x - 2.0 },
        rect.center().y,
    );
    let run = 36.0 + (rank % 6) as f32 * 16.0;
    let knee = Pos2::new(edge.x + dir * run, edge.y);
    vec![a, knee, edge]
}

/// A polyline broken into dash segments: the hatching the line wears when it
/// runs behind the shell (the x-ray pass ghosts hidden highlights the same way).
fn dash_segments(pts: &[Pos2], dash: f32, gap: f32) -> Vec<[Pos2; 2]> {
    let mut segs = Vec::new();
    let mut travelled = 0.0f32;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = b - a;
        let len = d.length();
        if len < 1e-3 {
            continue;
        }
        let u = d / len;
        let mut t = 0.0f32;
        while t < len - 1e-3 {
            let cyc = (travelled + t) % (dash + gap);
            // How far left in the current dash (or gap) phase.
            let rem = if cyc < dash { dash - cyc } else { dash + gap - cyc };
            let step = rem.min(len - t);
            if cyc < dash && step > 0.5 {
                segs.push([a + u * t, a + u * (t + step)]);
            }
            t += step;
        }
        travelled += len;
    }
    segs
}

/// One sub-patch border the walk has come in through: the frame its outlet
/// pops back out to. A stack, outermost first - the outlet arm uses the
/// innermost (last) frame and shrinks the stack for the walk that pops.
/// The pose helpers keep the linked `AutomapGlowParent`; this stack exists
/// because a walk that STARTS deep inside a sub-patch (a card, the gyro) has
/// to be handed the frames from its own path, and a self-referential linked
/// list cannot be built that way.
#[derive(Clone, Copy)]
struct Pop<'a> {
    snarl: &'a Snarl<NodeData>,
    node: NodeId,
}

/// The frames from the top canvas down to the snarl a `path` lands in.
fn pops_to<'a>(top: &'a Snarl<NodeData>, path: &[usize]) -> Vec<Pop<'a>> {
    let mut pops = Vec::new();
    let mut cur = top;
    for &p in path.iter().take(path.len().saturating_sub(1)) {
        match cur.get_node(NodeId(p)).and_then(|n| n.subpatch.as_ref()) {
            Some(sp) => {
                pops.push(Pop { snarl: cur, node: NodeId(p) });
                cur = sp.snarl.as_ref();
            }
            None => break,
        }
    }
    pops
}

/// The accumulator of one chain walk: the layer registry that names activator
/// rows, the destinations and curve previews collected on the way, and whether
/// this is the gyro widget's walk (which names where things LAND - sinks, the
/// mouse, the RWS settings) rather than a chip's (which shows only the
/// mapping's own effects: a layer switch, a key action).
struct Walk<'a> {
    reg: &'a HashMap<String, LayerInfo>,
    rows: &'a mut Vec<OutLine>,
    curves: &'a mut Vec<CurveThumb>,
    widget: bool,
    /// Is the signal on the current wire the WHOLE bus (every pin's shared
    /// ride), or this pin's own private signal? Every pin's chain crosses
    /// every bus module, so "the chain passed through it" only means
    /// something for a signal that actually carries the pin: a wire off a
    /// Splitter's named take, a 3DOF's pose, an RWS's mouse, a vector
    /// result. Set per edge by [`bus_wire`].
    on_bus: bool,
}

/// Whether a virtual device's sink list carries the motion the gyro bus
/// needs. A sink that names no motion pins - a Virtual Xbox (no gyro, no
/// IMU) - takes no gyro pass-through, whatever the wires say; a sink with
/// no pin list at all (a bare test rig, an unknown device) is given the
/// benefit of the doubt.
fn sink_takes_motion(params: &HashMap<String, serde_json::Value>) -> bool {
    let Some(arr) = params.get("input_pin_ids").and_then(|v| v.as_array()) else {
        return true;
    };
    arr.iter().filter_map(|v| v.as_str()).any(|p| {
        p.starts_with("gyro") || p.starts_with("accel") || p.starts_with("imu") || p == "orientation"
    })
}

/// Does the wire leaving `node`'s output `out` carry the whole bus? An
/// AutoMap pin of a bus module (source, Remapper, Combiner, Collector, the
/// RWS's Map, a sub-patch border) is the shared ride. A Splitter's named
/// take is ONE pin's private wire - only its `automap_pass` carries the
/// rest of the bus. Anything not AutoMap-typed (a 3DOF's vectors, a mouse
/// move, a math result) carries the signal this chain turned into.
fn bus_wire(snarl: &Snarl<NodeData>, node: NodeId, out: usize) -> bool {
    let Some(n) = snarl.get_node(node) else { return true };
    if n.module_id == "module.automap_split" {
        let pid = n
            .params
            .get("output_pin_ids")
            .and_then(|v| v.as_array())
            .and_then(|a| a.get(out))
            .and_then(|v| v.as_str());
        return pid == Some(flexinput_core::touchzones::PASS_PIN_ID);
    }
    n.outputs
        .get(out)
        .is_some_and(|p| p.signal_type == flexinput_core::SignalType::AutoMap)
}

/// Where the gyro's outputs finally land, and the response curves on the way.
/// A pass-through chain (Combiner, Fork, Remapper, Response Curve, sub-patch
/// inlet) is walked to its ends; a 3D view is a picture, not a destination, so
/// it is skipped. The names are the ones that mean something held over a pad:
/// the virtual pad a native gyro lands on, the mouse and the RWS scale, keys.
/// Where the gyro's outputs finally land, and the response curves on the way.
/// A pass-through chain (Combiner, Fork, Remapper, Response Curve, sub-patch
/// inlet) is walked to its ends; a 3D view is a picture, not a destination, so
/// it is skipped. The names are the ones that mean something held over a pad:
/// the virtual pad a native gyro lands on, the mouse and the RWS scale, keys.
///
/// The third answer is the stick-rotation circle: `Some((deadzone, outer))`
/// when this gyro turns a stick (`GYRO_OUTPUT = *_ROTATION`) — a deflection
/// widget, which is what the hand watches, so the preview pane draws that
/// instead of the sphere. The side it turns is in the rows; the circle draws
/// the deflection itself off the node's trailing outputs.
type WidgetInfo = (Vec<OutLine>, Vec<CurveThumb>, Option<(f32, Option<f32>)>);

fn dof_targets(
    snarl: &Snarl<NodeData>,
    dof: NodeId,
    reg: &HashMap<String, LayerInfo>,
    pops: &[Pop<'_>],
) -> WidgetInfo {
    let mut rows = Vec::new();
    let mut curves = Vec::new();
    let mut stick: Option<(f32, Option<f32>)> = None;
    // The gyro's space, named first: the mode this 3DOF turns the pad's turns
    // with (Pointer/Steering and the axis family - the same pair the module's
    // body shows). A JSM's gyro needs no family/axis params: its space is
    // named by what it drives - the pointer, and the pads behind it.
    if let Some(n) = snarl.get_node(dof) {
        if n.module_id == "module.jsm" {
            // The JSM's config, compiled for DISPLAY only (the tick runs its own
            // copy; nothing here touches the mapping): the space the config aims
            // with, what the gyro drives, the RWS it runs at and the smoothing
            // on the rate - the settings the hand picked, the same rows the
            // RWS module's readout names.
            rows.push(OutLine { text: "Gyro: JSM".into(), color: None, pin: false, dev: None, icon: None , jump: None});
            let text = n
                .params
                .get("jsm_tabs")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    let at = n
                        .params
                        .get("jsm_active_tab")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let at = if at >= arr.len() { 0 } else { at };
                    arr.get(at)?.get("text")?.as_str().map(str::to_string)
                });
            if let Some(text) = text {
                let tabs: Vec<(String, String)> = n
                    .params
                    .get("jsm_tabs")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| {
                                Some((t.get("name")?.as_str()?.to_string(), t.get("text")?.as_str()?.to_string()))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let cfg = flexinput_engine::eval::jsm_compile(&text, &tabs);
                rows.push(OutLine {
                    text: format!("Gyro space: {}", jsm_space_name(cfg.motion.space)),
                    color: None,
                    pin: false,
                    dev: None,
                icon: None,
                jump: None});
                // What the gyro drives, in the glyph that pin rides.
                use flexinput_engine::eval::JsmGyroDest as D;
                let dest = match cfg.pad.gyro_dest {
                    D::Mouse => Some(OutLine { text: "mouse_move".into(), color: None, pin: true, dev: None, icon: None , jump: None}),
                    D::LeftStick => Some(OutLine { text: "left_stick".into(), color: None, pin: true, dev: None, icon: None , jump: None}),
                    D::RightStick => Some(OutLine { text: "right_stick".into(), color: None, pin: true, dev: None, icon: None , jump: None}),
                    D::LeftStickRotation => Some(OutLine { text: "rotates the left stick".into(), color: None, pin: false, dev: None, icon: None , jump: None}),
                    D::RightStickRotation => Some(OutLine { text: "rotates the right stick".into(), color: None, pin: false, dev: None, icon: None , jump: None}),
                    D::PsMotion => Some(OutLine { text: "PS Motion sensors".into(), color: None, pin: false, dev: None, icon: None , jump: None}),
                    D::Midi => Some(OutLine { text: "MIDI".into(), color: None, pin: false, dev: None, icon: None , jump: None}),
                };
                if let Some(d) = dest {
                    rows.push(d);
                }
                // `GYRO_OUTPUT = *_ROTATION`: the circle the module's own Tune
                // panel draws, with the settings that shape it. The gyro turns
                // a stick, not a pointer, so the deflection picture is the
                // relevant one, and it answers `Some` for the preview pane.
                if let Some((_, deadzone, outer)) = flexinput_engine::eval::jsm_rotation_of(&cfg) {
                    stick = Some((deadzone, outer));
                    let mut bits: Vec<String> = Vec::new();
                    if (deadzone - flexinput_engine::eval::STICK_ROT_DEADZONE_DEFAULT).abs() > 1e-3 {
                        bits.push(format!("deadzone {}", num(deadzone as f64)));
                    }
                    if cfg.pad.rotation_relative {
                        bits.push(format!("relative, returns in {} ms", num(cfg.pad.rotation_return as f64 * 1000.0)));
                    }
                    if cfg.pad.rotation_takeover {
                        bits.push(format!(
                            "takeover above {} deg/s past {}",
                            num(cfg.pad.rotation_takeover_speed as f64),
                            num(cfg.pad.rotation_outer as f64)
                        ));
                    }
                    if cfg.pad.rotation_smooth.abs() > 1e-3 {
                        bits.push(format!("stabilise {} ms", num(cfg.pad.rotation_smooth as f64 * 1000.0)));
                    }
                    for b in bits {
                        rows.push(OutLine { text: b, color: None, pin: false, dev: None, icon: None , jump: None});
                    }
                }
                // The RWS (GYRO_SENS): 0 in the settings means 1.0 - the scale
                // is IN USE at any value, so the row speaks even at 1, exactly
                // as the RWS module's does. A ramp prints its two ends.
                let sens = |v: f32| num(if v.abs() < 1e-3 { 1.0 } else { v as f64 });
                let (mn, mx) = (cfg.aim.min_sens, cfg.aim.max_sens);
                let line = if mn == mx {
                    format!("RWS scale {}", sens(mn.0))
                } else {
                    format!("RWS ramp {} → {}", sens(mn.0), sens(mx.0))
                };
                rows.push(OutLine { text: line, color: None, pin: false, dev: None, icon: None , jump: None});
                // JSM's own GYRO_SMOOTHING default (0.125 s): the row names the
                // smoothing only when the config moved it off the default.
                if (cfg.aim.smooth_time - 0.125).abs() > 1e-3 {
                    rows.push(OutLine {
                        text: format!("Smooth {} ms", num(cfg.aim.smooth_time as f64 * 1000.0)),
                        color: None,
                        pin: false,
                        dev: None,
                    icon: None,
                    jump: None});
                }
            }
        } else {
            let family = n.params.get("family").and_then(|v| v.as_str()).unwrap_or("pointer");
            let axis = n
                .params
                .get("axis")
                .or_else(|| n.params.get("mode"))
                .and_then(|v| v.as_str())
                .unwrap_or("pitch_yaw");
            rows.push(OutLine {
                text: format!(
                    "Gyro space: {} ({})",
                    crate::canvas::viewer::gyro_body::gyro_axis_label(axis),
                    if family == "steering" { "Steering" } else { "Pointer" }
                ),
                color: None,
                pin: false,
                dev: None,
            icon: None,
            jump: None});
        }
    }
    // Every row this module names - the space, the destination, the RWS it
    // runs at, the smoothing, the rotation settings - is a setting ON the
    // module: the click opens the module, where the ring lands.
    let jp = JumpRef { path: curve_path(pops, dof.0), scope: "", cid: None, curve: false };
    for r in rows.iter_mut() {
        if r.jump.is_none() {
            r.jump = Some(jp.clone());
        }
    }
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: true, on_bus: true };
    let nouts = snarl.get_node(dof).map(|n| n.outputs.len()).unwrap_or(0);
    for o in 0..nouts {
        walk_out(snarl, dof, o, 0, pops, "gyro_2d", &mut w);
    }
    (rows, curves, stick)
}

/// The JSM's gyro space named the way its config spells it, for the readout.
fn jsm_space_name(s: flexinput_engine::eval::JsmSpace) -> &'static str {
    use flexinput_engine::eval::JsmSpace as S;
    match s {
        S::Local => "Local",
        S::PlayerTurn => "Player turn",
        S::PlayerLean => "Player lean",
        S::WorldTurn => "World turn",
        S::WorldLean => "World lean",
        S::YawPlusRoll => "Yaw+Roll",
        S::Orient => "Orient",
    }
}

/// A number written the way the body writes it: whole, or to two places.
fn num(v: f64) -> String {
    // Snap the float dust a parameter carries (a card's 0.01 as a percent is
    // 0.9999999776) so a whole setting reads "1", not "1.00".
    let r = v.round();
    if (v - r).abs() < 1e-3 {
        format!("{r:.0}")
    } else {
        format!("{v:.2}")
    }
}

/// The RWS's settings - the sensitivity, the aim mode, the stick speed, the
/// V/H biases, source suppression, and (for a flick card) the flick's own
/// stick, output and feel. The scale and the stick aim sensitivity are shown
/// as set even at 1: they are IN USE - the hand picked them, and a chip that
/// hides the sensitivity the mapping runs at tells less than the module's
/// body does. The rest speak only when they leave their defaults.
fn rws_settings(params: &HashMap<String, serde_json::Value>, flick: bool) -> Vec<String> {
    let f = |k: &str| params.get(k).and_then(|v| v.as_f64());
    let s = |k: &str| params.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let mut out = Vec::new();
    out.push(format!("RWS scale {}", num(f("rws").unwrap_or(1.0))));
    if flick {
        if params.get("stick_aim_enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
            out.push(format!("Stick aim ×{}", num(f("stick_aim_rws").unwrap_or(1.0))));
        }
        if let Some(v) = f("stick_out_dps").filter(|x| (*x - 360.0).abs() > 1.0) {
            out.push(format!("Stick speed {} °/s", num(v)));
        }
        if let Some(v) = f("stick_vh_ratio").filter(|x| (*x - 1.0).abs() > 1e-3) {
            out.push(format!("Stick V/H {}", num(v)));
        }
        if let Some(v) = s("suppress_source").filter(|v| v != "off") {
            out.push(format!("Suppress source: {v}"));
        }
        // A flick that reaches nothing changes nothing (the builder stamps
        // `_rws_flick_out_wired`; the engine silences a flick the same way),
        // so its zone and speed are not this stick's settings.
        let flick_on = params
            .get("_rws_flick_out_wired")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || s("flick_output").is_some_and(|v| v == "both");
        if flick_on {
            // The card is ON the flick stick already (the chip's header names
            // it); only a non-mouse destination is news.
            if let Some(v) = s("flick_output").filter(|v| v != "mouse") {
                out.push(format!("Flick out · {v}"));
            }
            if let Some(v) = f("flick_deadzone").filter(|x| (*x - 0.85).abs() > 1e-3) {
                out.push(format!("Flick zone {}", num(v)));
            }
            if let Some(v) = f("flick_speed_ms").filter(|x| *x > 1.0) {
                out.push(format!("Flick speed {} ms", num(v)));
            }
        }
    }
    out
}

/// The card's own JSON entry (the mapping record): mode, timings, flags -
/// read by `cid` (what a layer cites) and by index.
/// A stick direction's own lighting: a JSM chip for `LUP = W` rides the bus's
/// one `left_stick` pin, and every direction's chip lights on any deflection
/// — all four lighting at once says nothing. This answers the way JSM's
/// analog read does (the eight sectors, a diagonal lighting both of its
/// directions, `analog.rs`): the deflection past the stick's deadzone in the
/// direction's cone. A display name that is not a direction of this pin
/// — a plain pin, a digital trigger's analog twin — adds nothing.
fn stick_dir_lit(signals: &HashMap<(String, String), Signal>, dev: &str, pin: &str, display: &str) -> bool {
    let dir = match display.strip_prefix(pin).and_then(|d| d.strip_prefix('_')) {
        Some(d) => d,
        None => return true,
    };
    let v = match signals.get(&(dev.to_string(), pin.to_string())) {
        Some(Signal::Vec2(v)) => *v,
        // A stick pin the pad does not report (a digital-only pad): nothing
        // to say, and the base test already spoke for the pin.
        _ => return true,
    };
    let (x, y) = (v.x, v.y);
    let (ax, ay) = (x.abs(), y.abs());
    if ax.max(ay) <= 0.0 {
        return false;
    }
    match dir {
        "up" => y > 0.5 * ax,
        "down" => y < -0.5 * ax,
        "left" => x < -0.5 * ay,
        "right" => x > 0.5 * ay,
        // A ring (any deflection) and every other name: the base test's word.
        _ => true,
    }
}

/// Whether a section's own gate is met: every pin of its chord active (the
/// analog ones past this mapping's threshold, on the curve that shapes them),
/// and every stick direction among its display names lit by its own cone.
fn sec_lit(sec: &Sec, signals: &HashMap<(String, String), Signal>, dev: &str) -> bool {
    sec.ins.iter().enumerate().all(|(i, p)| {
        pin_fired(signals, dev, p, sec.thr, sec.curve.as_ref())
            && sec.pins.get(i).is_some_and(|d| stick_dir_lit(signals, dev, p, d))
    })
}

fn card_entry<'a>(
    top: &'a Snarl<NodeData>,
    path: &[usize],
    c: &crate::mapping_routes::Card,
) -> Option<&'a serde_json::Map<String, serde_json::Value>> {
    let (snarl, node) = resolve_snarl(top, path)?;
    let n = snarl.get_node(node)?;
    n.params
        .get(c.list)
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|e| {
                    c.cid.as_deref().is_some_and(|id| {
                        e.get(flexinput_core::layers::CARD_ID).and_then(|v| v.as_str())
                            == Some(id)
                    })
                })
                .or(arr.get(c.index))
        })?
        .as_object()
}

/// What the card's entry sets beyond the plain press: the mode (beyond
/// "down"), a time gap, sustain, turbo - the card's own words for them.
fn entry_settings(e: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let mut out = Vec::new();
    let analog = e.get("mode").and_then(|v| v.as_str()) == Some("analog");
    if let Some(m) = e.get("mode").and_then(|v| v.as_str()).filter(|m| *m != "down") {
        out.push(format!("press · {m}"));
    }
    // The time gap gates FM/PWM emulation of an analog press on a digital
    // input. On a card running in Analog the signal is already analog - the
    // gap is read by nothing, and a stale 200 ms is not a setting.
    if !analog {
        if let Some(w) = e.get("window_ms").and_then(|v| v.as_f64()) {
            out.push(format!("time gap {} ms", num(w)));
        }
    }
    if e.get("sustain").and_then(|v| v.as_bool()).unwrap_or(false) {
        out.push("sustain".into());
    }
    if e.get("turbo").and_then(|v| v.as_bool()).unwrap_or(false) {
        out.push("turbo".into());
    }
    out
}

fn walk_out(
    snarl: &Snarl<NodeData>,
    node: NodeId,
    out: usize,
    depth: u32,
    pops: &[Pop<'_>],
    pin: &str,
    w: &mut Walk<'_>,
) {
    if depth > 12 {
        return;
    }
    // Every row a walk step emits names the module it landed on: the click
    // jumps the editor there (`pops` + the node spell its chain).
    let push = |rows: &mut Vec<OutLine>, text: String, color: Option<Color32>, pin: bool, node: usize| {
        if !rows.iter().any(|l| l.text == text) {
            rows.push(OutLine {
                text,
                color,
                pin,
                dev: None,
                icon: None,
                jump: Some(JumpRef {
                    path: curve_path(pops, node),
                    scope: "",
                    cid: None,
                    curve: false,
                }),
            });
        }
    };
    // What the wire this step travels: the shared bus (every pin's ride),
    // or this pin's own private signal. The answer gates what the targets
    // below are willing to say about it.
    let shared = w.on_bus && bus_wire(snarl, node, out);
    let prev = std::mem::replace(&mut w.on_bus, shared);
    for c in snarl.out_pin(OutPinId { node, output: out }).remotes {
        let Some(t) = snarl.get_node(c.node) else { continue };
        match t.module_id.as_str() {
            // A 3D view, a vectorscope: a picture, not a destination.
            d if d.starts_with("display.") => {}
            // An envelope, a response curve of any kind, a math node, a
            // Selector, a Combiner, a Collector: shapes on the way, not
            // ends. The chain's answer is what the signal LANDS on - the
            // layer an activator switches, the pad a sink carries, the
            // mouse a flick drives - so every module that is not one of
            // the named ends below (or a curve to preview) is walked
            // straight through, all its outputs. Naming every shaper id
            // would strand the next one the patch invents; the default is
            // to follow the wire.
            "module.automap_response_curve" | "module.vec_response_curve"
            | "module.automap_twoway_response_curve" => {
                // A curve on the bus with `am_curve_pin` shapes that one pin;
                // preview it on this chain only when this chain's pin IS that
                // pin. A pure wire curve (Vec2 In→Out, no named pin) shapes
                // the signal flowing through it - which is this pin's own
                // signal only off a private wire; a bus ride crosses every
                // wire curve on the patch, and a trigger chip previewing the
                // gyro's curve is a lie.
                let named = t.params.get("am_curve_pin").and_then(|v| v.as_str());
                if named.is_none_or(|p| p == pin) && (named.is_some() || !shared) {
                    if let Some(th) = curve_thumb(t, c.node.0, curve_path(pops, c.node.0)) {
                        if !w.curves.iter().any(|x| x.node == th.node) {
                            w.curves.push(th);
                        }
                    }
                }
                for o in 0..t.outputs.len() {
                    walk_out(snarl, c.node, o, depth + 1, pops, pin, w);
                }
            }
            "subpatch" => {
                // Enter through the inlet this wire feeds and keep walking, with
                // the frame that lets the outlet pop back out here.
                let Some(sp) = &t.subpatch else { continue };
                let inlet = sp.snarl.nodes_ids_data().find(|(_, n)| {
                    n.value.module_id == "subpatch.inlet"
                        && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                            == Some(c.input as u64)
                });
                if let Some((iid, _)) = inlet {
                    let mut np = pops.to_vec();
                    np.push(Pop { snarl, node: c.node });
                    let nouts = sp.snarl.get_node(iid).map(|n| n.outputs.len()).unwrap_or(0);
                    for o in 0..nouts {
                        walk_out(&sp.snarl, iid, o, depth + 1, &np, pin, w);
                    }
                }
            }
            // The sub-patch's outlet pops the walk back OUT to the enclosing
            // canvas, onto the sub-patch node's own output pin - the chain of a
            // bus that enters a sub-patch and leaves it again (the usual shape)
            // has to finish at the sink outside, not dead-end at "Outlet".
            "subpatch.outlet" => {
                let Some(p) = pops.last() else { continue };
                let po = t.params.get("pin_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                walk_out(p.snarl, p.node, po, depth + 1, &pops[..pops.len() - 1], pin, w);
            }
            // The activator's rows ARE the destination: which layer, and how.
            "module.layer_activator" => {
                for row in flexinput_core::layers::rows_from_params(&t.params) {
                    match w.reg.get(&row.id) {
                        Some(info) => push(
                            w.rows,
                            format!("◈ {} · {}", info.label, row.action.verb()),
                            Some(info.color),
                            false,
                            c.node.0,
                        ),
                        None => push(
                            w.rows,
                            format!("◈ {} · {}", row.id, row.action.verb()),
                            None,
                            false,
                            c.node.0,
                        ),
                    }
                }
            }
            "device.sink" => {
                // A chip never names the pad the bus lands on: that ride is
                // every pin's, and a hand-wire to a Collector often carries
                // a pin the sink's own list cannot take at all (a digital
                // trigger into a keyboard & mouse). Only the gyro readout
                // asks where things LAND - and only where a gyro can: a
                // virtual keyboard & mouse carries keys and pointer motion,
                // and a pad with no motion sensors (a Virtual Xbox) takes no
                // gyro bus. The row says "Pass-through → Virtual" plus the
                // device's own canvas icon, the name a human reads.
                if w.widget {
                    let id = t.params.get("device_id").and_then(|v| v.as_str()).unwrap_or("pad");
                    let low = id.to_ascii_lowercase();
                    if !(low.contains("keymouse") || low.contains("keyboard") || low.contains("kbm"))
                        && sink_takes_motion(&t.params)
                    {
                        let line = OutLine {
                            text: "Pass-through → Virtual".into(),
                            color: None,
                            pin: false,
                            dev: Some(id.to_string()),
                            icon: None,
                            jump: Some(JumpRef {
                                path: curve_path(pops, c.node.0),
                                scope: "",
                                cid: None,
                                curve: false,
                            }),
                        };
                        if !w.rows.iter().any(|l| l.dev == line.dev) {
                            w.rows.push(line);
                        }
                    }
                }
            }
            // The RWS: the widget names the mouse as an output icon and the
            // sensitivity the hand set. A chip's chain passes through silently -
            // the RWS is not where the pin's mapping lands, and the bus
            // riding Device→Map is every pin's ride, not this pin's mouse.
            "processing.rws" => {
                // The RWS turns a signal into pointer motion in exactly
                // two ways: the stick on its Flick input (flicked, stick-
                // aimed) and the gyro rate on its Rotation input. An
                // unwired Flick reads the `flick_stick` stick off the bus
                // (the builder stamps the name it resolves to), so that
                // one pin's chip is the stick's; every other pin riding
                // the whole-bus Device input is every pin's ride, not
                // this pin's mouse. The settings that do it are the
                // mapping's own.
                let stick = t
                    .params
                    .get("_rws_flick_stick")
                    .and_then(|v| v.as_str())
                    .or_else(|| t.params.get("flick_stick").and_then(|v| v.as_str()))
                    .unwrap_or("right_stick");
                let flick = c.input == 1 || (c.input != 0 && stick == pin);
                if w.widget {
                    push(w.rows, "mouse_move".into(), None, true, c.node.0);
                    for p in rws_settings(&t.params, false) {
                        push(w.rows, p, None, false, c.node.0);
                    }
                } else if flick || c.input == 0 {
                    push(w.rows, "mouse_move".into(), None, true, c.node.0);
                    for p in rws_settings(&t.params, flick) {
                        push(w.rows, p, None, false, c.node.0);
                    }
                }
                for o in 0..t.outputs.len() {
                    // A bus ride continues on the Map output only: the mouse
                    // outputs carry the flick stick's (and the Rotation
                    // gyro's) pointer motion, and every pin's chain passing
                    // through the Device port would otherwise pick up that
                    // signal's curves and sinks as its own.
                    if shared && !flick && c.input != 0 {
                        let bus_out = t
                            .outputs
                            .get(o)
                            .is_some_and(|p| p.signal_type == flexinput_core::SignalType::AutoMap);
                        if !bus_out {
                            continue;
                        }
                    }
                    walk_out(snarl, c.node, o, depth + 1, pops, pin, w);
                }
            }
            // A Splitter is a de-mux: the tracked pin leaves on the output
            // that bears its name; everything else rides `automap_pass`.
            // Walking all its outputs would flood every chip with every
            // other pin's private wire.
            "module.automap_split" => {
                let ids = t.params.get("output_pin_ids").and_then(|v| v.as_array());
                let o = ids
                    .and_then(|a| a.iter().position(|p| p.as_str() == Some(pin)))
                    .unwrap_or(0);
                walk_out(snarl, c.node, o, depth + 1, pops, pin, w);
            }
            "module.map_action" => {
                push(w.rows, "Keys / mouse / midi · mapped".into(), None, false, c.node.0)
            }
            _ => {
                for o in 0..t.outputs.len() {
                    // A bus ride continues only on the module's own bus
                    // output: its typed outputs (a 3DOF's pose, a JSM's
                    // movement, a lean's vectors) carry the signal that
                    // pin is made of, and that pin reaches them on a
                    // private wire, not on every pin's ride.
                    if shared
                        && !t
                            .outputs
                            .get(o)
                            .is_some_and(|p| p.signal_type == flexinput_core::SignalType::AutoMap)
                    {
                        continue;
                    }
                    walk_out(snarl, c.node, o, depth + 1, pops, pin, w);
                }
            }
        }
    }
    w.on_bus = prev;
}

/// The snarl a module lives in, resolved through its `path` (the chain of node
/// ids from the top canvas down), and the node itself. Card paths arrive namespaced
/// by the evaluator's convention; the walk resolves them the same way.
fn resolve_snarl<'a>(
    top: &'a Snarl<NodeData>,
    path: &[usize],
) -> Option<(&'a Snarl<NodeData>, NodeId)> {
    let mut cur = top;
    for (i, &p) in path.iter().enumerate() {
        if i + 1 == path.len() {
            return Some((cur, NodeId(p)));
        }
        cur = cur.get_node(NodeId(p))?.subpatch.as_ref()?.snarl.as_ref();
    }
    None
}

/// Where a card's output travels: from its module, through every shaper on the
/// way (envelopes, curves, combiners, sub-patch borders), to the ends that mean
/// something - the layer an envelope switches, the pad a bus lands on, the
/// mouse a flick drives. The chip lists these beside the card's own `out` pins,
/// so an LT that runs an envelope into a layer's activator says so.
fn card_chain(
    top: &Snarl<NodeData>,
    path: &[usize],
    reg: &HashMap<String, LayerInfo>,
    spout: Option<usize>,
    pin: &str,
    list: &str,
) -> (Vec<OutLine>, Vec<CurveThumb>) {
    let mut rows = Vec::new();
    let mut curves = Vec::new();
    let Some((snarl, node)) = resolve_snarl(top, path) else { return (rows, curves) };
    // A card whose start node IS a response curve previews its own shape: it
    // sits at the head of the chain, so the walk below never passes over it.
    if let Some(n) = snarl.get_node(node) {
        if n.module_id.contains("response_curve")
            && n.params.get("am_curve_pin").and_then(|v| v.as_str()).is_none_or(|p| p == pin)
        {
            if let Some(th) = curve_thumb(n, node.0, path.to_vec()) {
                curves.push(th);
            }
        }
        // The RWS flick card: the pin named in `flick_stick` becomes the
        // mouse through this module. The chip's header already draws the
        // mouse-move glyph, so the card's own statement is its settings.
        if list == "flick_stick" {
            for p in rws_settings(&n.params, true) {
                rows.push(OutLine {
                    text: p,
                    color: None,
                    pin: false,
                    dev: None,
                    icon: None,
                    jump: Some(JumpRef { path: path.to_vec(), scope: "", cid: None, curve: false }),
                });
            }
        }
    }
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: false, on_bus: true };
    // The chain starts deep in the graph: hand the walk the sub-patch borders
    // it came through, so its outlet pops back out to the sink outside.
    let pops = pops_to(top, path);
    let outs: Vec<usize> = match spout {
        // A Splitter card walks the one wire that carries this pin.
        Some(s) => vec![s],
        None => (0..snarl.get_node(node).map(|n| n.outputs.len()).unwrap_or(0)).collect(),
    };
    for o in outs {
        walk_out(snarl, node, o, 0, &pops, pin, &mut w);
    }
    (rows, curves)
}

/// A card aimed at a Macro port (`macro:{id}`) is not a wire: it publishes to
/// that port's namespace, and the Macro Output module - wherever it sits,
/// declaring the port by its random token - reads the port back on its own
/// output and drives whatever that output is wired to. The chip follows that
/// wire, so a macro that switches a layer, maps keys or moves the mouse says
/// so on the card that fires it.
fn macro_chain(
    top: &Snarl<NodeData>,
    port: &str,
    reg: &HashMap<String, LayerInfo>,
) -> (Vec<OutLine>, Vec<CurveThumb>) {
    fn find<'a>(
        snarl: &'a Snarl<NodeData>,
        pops: &mut Vec<Pop<'a>>,
        want: &str,
    ) -> Option<(&'a Snarl<NodeData>, NodeId, usize)> {
        for (id, n) in snarl.nodes_ids_data() {
            if n.value.module_id == "module.macro" {
                let at = n
                    .value
                    .params
                    .get("output_pin_ids")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.iter().position(|p| p.as_str() == Some(want)));
                if let Some(i) = at {
                    return Some((snarl, id, i));
                }
            }
            if let Some(sp) = &n.value.subpatch {
                pops.push(Pop { snarl, node: id });
                match find(&sp.snarl, pops, want) {
                    Some(f) => return Some(f),
                    None => {
                        pops.pop();
                    }
                }
            }
        }
        None
    }
    let want = flexinput_core::macros::macro_pin_id(port);
    let mut pops = Vec::new();
    let Some((snarl, id, o)) = find(top, &mut pops, &want) else {
        return (Vec::new(), Vec::new());
    };
    let mut rows = Vec::new();
    let mut curves = Vec::new();
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: false, on_bus: true };
    walk_out(snarl, id, o, 0, &pops, &want, &mut w);
    (rows, curves)
}

/// One mapping shown on a chip: the card's own chord of inputs, where the
/// pin lands (its `out`s plus the effects the chain turns up - a layer it
/// switches, a key action, the mouse move of a flick), the settings that
/// card carries (press mode, time gap, sustain, turbo, its activation
/// gate), and the response curve that shapes THIS pin. A chip stacks one
/// section per mapping sharing the input, split by a rule, each showing
/// only its own settings. A digital trigger's mapping rides the analog
/// trigger's chip, marked `digital`.
#[derive(Clone)]
struct Sec {
    /// The pins the header draws (the analog trigger, for a digital section).
    pins: Vec<String>,
    /// The pins that light it - the card's own inputs, digital included.
    ins: Vec<String>,
    digital: bool,
    lines: Vec<OutLine>,
    curve: Option<CurveThumb>,
    thr: Option<f32>,
    /// The card's live input magnitude, re-read every frame (calibrated, the
    /// way the card graph's own dot reads it); the chip's raw pin magnitude
    /// is the fallback.
    live: Option<f32>,
    /// The chain of node ids - tab canvas down to the module - of the card
    /// that made this section, its card list, and the card's own id. A chip
    /// click jumps the editor to it and rings that card.
    path: Vec<usize>,
    list: &'static str,
    cid: Option<String>,
    fired: bool,
}

/// The section whose band the point falls in - the click's jump target, so a
/// trigger chip with several mappings (RT's mouse click and RT's layer
/// activation) jumps to the one under the pointer, not always the first. The
/// flag says whether the point is on that section's curve thumb: a click on
/// the curve opens the response curve, not the card.
fn sec_hit(c: &Chip, at: Pos2) -> Option<(usize, bool)> {
    if !c.rect.is_positive() || !c.rect.contains(at) {
        return None;
    }
    let mut y = c.rect.min.y + 6.0;
    let n = c.secs.len();
    for (i, sec) in c.secs.iter().enumerate() {
        if i > 0 {
            y += 6.0;
        }
        // The curve thumb's band, as `paint_chip` lays it: after the header
        // and the stacked lines, 2 px in, 52 tall.
        let curve_top = y + 8.0 + CHIP_H + 4.0 + LINE_H * sec_lines(sec) as f32 + 2.0;
        let on_curve = sec.curve.is_some() && at.y >= curve_top && at.y <= curve_top + 52.0;
        // The last band runs to the plate's edge, so a click in the bottom
        // padding still lands on the last mapping.
        if i + 1 == n || at.y < y + sec_h(sec) {
            return Some((i, on_curve));
        }
        y += sec_h(sec);
    }
    None
}

/// One input, and every mapping wired off it.
#[derive(Clone)]
struct Chip {
    pin: String,
    fired: bool,
    secs: Vec<Sec>,
    anchor: Option<Pos2>,
    rect: Rect,
    side: u8,
    /// The chip's place in its column, for the stagger of its line's flare.
    rank: usize,
    /// The part's face points away from the camera: the line through the model
    /// to it is drawn hatched and faded, the x-ray's own treatment of what the
    /// shell hides.
    hidden: bool,
}

/// The body rows a section shows: the first rides the header (after the
/// arrow), the rest stack below, capped so one mapping cannot tower the chip.
fn sec_lines(s: &Sec) -> usize {
    s.lines.len().saturating_sub(1).min(MAX_LINES - 1)
}

fn sec_h(s: &Sec) -> f32 {
    let curve = if s.curve.is_some() { 58.0 } else { 0.0 };
    8.0 + CHIP_H + 4.0 + LINE_H * sec_lines(s) as f32 + curve + 6.0
}

impl Chip {
    fn height(&self) -> f32 {
        self.secs.iter().map(sec_h).sum::<f32>()
            + 12.0
            + 10.0 * self.secs.len().saturating_sub(1) as f32
    }
}

/// Every remapped pin. A pin wired to several things at once gets one chip
/// with one section per mapping, split by a rule: each section spells its
/// own "input -> effect" in its header (the card's whole chord, as glyphs),
/// its own settings (press mode, time gap, sustain, turbo, gate) and its own
/// response curve - the curve that shapes THIS pin, not every curve the bus
/// happens to pass. The chain walk adds only the mapping's effects (a layer
/// it switches, keys it maps); the bus's final sink is not news per pin. A
/// digital trigger rides its analog trigger's chip as a section marked
/// "digital"; a section that lands nowhere (a dead-end tap) is no mapping
/// at all and stays off, and a pin left with no sections gets no chip.
fn build_chips(
    map: &PadMap,
    signals: &HashMap<(String, String), Signal>,
    reg: &HashMap<String, LayerInfo>,
    top: &Snarl<NodeData>,
) -> Vec<Chip> {
    // A digital trigger is the same finger as its analog pull: its routes ride
    // the analog trigger's chip, each as a section marked "digital".
    fn dig_base(pin: &str) -> Option<&'static str> {
        match pin {
            "btn_lt_dig" => Some("left_trigger"),
            "btn_rt_dig" => Some("right_trigger"),
            _ => None,
        }
    }
    // Every mapping of a physical touchpad - the touch, the press, the
    // swipes, a zone card - shares that pad's chip, as sections under
    // separators. `touch1_*` / `btn_touchpad` is the pad (its first finger,
    // and on a two-pad controller its LEFT pad); `touch2_*` /
    // `btn_touchpad2` (SDL's `btn_misc2`) is the second finger - the same
    // touchpad - on a pad with one, and the RIGHT pad on a Steam Controller,
    // which says so with the `__touch_pads` signal.
    fn touch_base(pin: &str, two_pads: bool) -> Option<&'static str> {
        if pin.starts_with("touch2") || pin == "btn_touchpad2" || pin == "btn_misc2" {
            Some(if two_pads { "touch2_xy" } else { "touch1_xy" })
        } else if pin.starts_with("touch1")
            || pin == "btn_touchpad"
            || pin.starts_with("touchpad_")
            || pin.starts_with("touch_")
        {
            Some("touch1_xy")
        } else {
            None
        }
    }
    let two_pads = signals
        .contains_key(&(map.dev.clone(), flexinput_core::automap::TOUCH_PADS_PIN.to_string()));
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (ri, r) in map.routes.iter().enumerate() {
        if r.cards.is_empty() {
            continue;
        }
        let key = dig_base(&r.pin)
            .map(str::to_string)
            .or_else(|| touch_base(&r.pin, two_pads).map(str::to_string))
            .unwrap_or_else(|| r.pin.clone());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, rs)) => rs.push(ri),
            None => groups.push((key, vec![ri])),
        }
    }
    let mut chips: Vec<Chip> = Vec::new();
    for (key, rs) in groups {
        let mut secs: Vec<Sec> = Vec::new();
        for ri in rs {
            let r = &map.routes[ri];
            let digital = dig_base(&r.pin).is_some();
            for &ci in &r.cards {
                let Some(c) = map.cards.get(ci) else { continue };
            let mut lines: Vec<OutLine> = Vec::new();
            let push_line = |lines: &mut Vec<OutLine>, line: OutLine| {
                if !lines.iter().any(|x| x.text == line.text) {
                    lines.push(line);
                }
            };
            // The card's own destinations.
            for o in &c.outs {
                push_line(&mut lines, out_line(o, reg));
            }
            // A flick card's destination is the mouse move itself.
            if c.list == "flick_stick" {
                push_line(
                    &mut lines,
                    OutLine { text: "mouse_move".into(), color: None, pin: true, dev: None, icon: None , jump: None},
                );
            }
            // stick→gyro: the stick's rotation lands on the gyro - the game's
            // own aim, injected onto the Map bus at Gyro Scale. No chain: the
            // effect rides the bus every pin shares, and the walk's mouse
            // lines belong to the flick, not here.
            if c.list == "stick_gyro" {
                push_line(
                    &mut lines,
                    OutLine { text: "gyro".into(), color: None, pin: true, dev: None, icon: None , jump: None},
                );
                if let Some((snarl, node)) = resolve_snarl(top, &c.path) {
                    if let Some(n) = snarl.get_node(node) {
                        if let Some(v) = n
                            .params
                            .get("gyro_scale")
                            .and_then(|v| v.as_f64())
                            .filter(|x| (*x - 1.0).abs() > 1e-3)
                        {
                            push_line(
                                &mut lines,
                                OutLine {
                                    text: format!("gyro scale {}", num(v)),
                                    color: None,
                                    pin: false,
                                    dev: None,
                                    icon: None,
                                jump: None},
                            );
                        }
                    }
                }
            }
            // The chain's effects (layer activations, key actions) and, for a
            // flick card, the Mouse line and the RWS's non-default settings.
            let (chain, ccurves) = if c.list == "stick_gyro" {
                (Vec::new(), Vec::new())
            } else {
                card_chain(top, &c.path, reg, c.spout, &r.pin, c.list)
            };
            for line in chain {
                push_line(&mut lines, line);
            }
            // A card aimed at a Macro port publishes to that module, not to a
            // wire: follow the Macro Output's own wires, so a macro that
            // switches a layer lands on this card as the layer's row.
            for o in &c.outs {
                if let Some(port) = flexinput_core::macros::parse_macro_pin(&o.id) {
                    for line in macro_chain(top, port, reg).0 {
                        push_line(&mut lines, line);
                    }
                }
            }
            // The curve shaping this pin: the card's own, the bus curve that
            // names it, else a wire curve the signal crosses on its way.
            let (cardc, cthr) = card_gate(top, &c.path, c);
            let curve = cardc
                .or_else(|| wire_curve(top, &c.path, &r.pin))
                .or_else(|| ccurves.first().cloned());
            if let Some(t) = cthr {
                push_line(
                    &mut lines,
                    OutLine {
                        text: format!("⚑ activation gate {} %", num(t as f64 * 100.0)),
                        color: None,
                        pin: false,
                        dev: None,
                    icon: None,
                    jump: None},
                );
            }
            // The card's press mode, timings and flags - its own words.
            if let Some(e) = card_entry(top, &c.path, c) {
                for t in entry_settings(e) {
                    push_line(
                        &mut lines,
                        OutLine { text: t, color: None, pin: false, dev: None, icon: None , jump: None},
                    );
                }
            }
            // The layer that owns this card, and what it edits.
            if let Some(id) = &c.layer {
                if let Some(info) = reg.get(id) {
                    push_line(
                        &mut lines,
                        OutLine {
                            text: format!("◈ {}", info.label),
                            color: Some(info.color),
                            pin: false,
                            dev: None,
                        icon: None,
                        jump: None},
                    );
                    for s in &info.rows {
                        push_line(
                            &mut lines,
                            OutLine {
                                text: s.clone(),
                                color: Some(info.color),
                                pin: false,
                                dev: None,
                            icon: None,
                            jump: None},
                        );
                    }
                }
            }
            // The section lights on its own gate: every pin of its chord
            // active, the analog ones past this mapping's threshold, a stick
            // direction by its own cone. The display names pair with the pins
            // they show (`LUP = W`: the `left_stick` pin, the `left_stick_up`
            // glyph, the up cone's answer).
            let src_disp = if digital {
                vec![key.clone()]
            } else if !c.src.is_empty() {
                c.src.clone()
            } else {
                c.ins.clone()
            };
            let fired = c
                .ins
                .iter()
                .enumerate()
                .all(|(i, p)| {
                    pin_fired(signals, &map.dev, p, cthr, curve.as_ref())
                        && src_disp.get(i).is_some_and(|d| stick_dir_lit(signals, &map.dev, p, d))
                });
            secs.push(Sec {
                // The header draws the card's display names when it has them
                // (a JSM stick direction, the `left_stick_up` glyph, off the
                // bus's one `left_stick` pin); the chord that FIRES is `ins`.
                pins: src_disp,
                ins: c.ins.clone(),
                digital,
                lines,
                curve,
                thr: cthr,
                live: None,
                path: c.path.clone(),
                list: c.list,
                cid: c.cid.clone(),
                fired,
            });
            }
        }
        // A shaper card (a bus curve that names this pin) carries no effect of
        // its own - it is a setting of the mapping beside it, not a second
        // mapping. Fold its curve into the neighbour's block instead of
        // stacking a header-only section.
        let mut merged: Vec<Sec> = Vec::new();
        let mut pending: Option<Sec> = None;
        for s in secs {
            if s.lines.is_empty() {
                if let Some(prev) = merged.last_mut() {
                    if prev.curve.is_none() {
                        prev.curve = s.curve;
                    }
                    continue;
                }
                pending = Some(s);
                continue;
            }
            let mut s = s;
            if let Some(p) = pending.take() {
                if s.curve.is_none() {
                    s.curve = p.curve;
                }
            }
            merged.push(s);
        }
        if let Some(p) = pending {
            if let Some(last) = merged.last_mut() {
                if last.curve.is_none() {
                    last.curve = p.curve;
                }
            } else {
                merged.push(p);
            }
        }
        // Sections of the same input that run to the same effect are one
        // mapping seen twice - a curve card and the RWS card beside it both
        // say `right stick -> mouse`. Fuse them: one block, the union of the
        // effects and settings, the curve of whichever carries one.
        let mut fused: Vec<Sec> = Vec::new();
        for s in merged {
            let fuse = fused.last().is_some_and(|p: &Sec| {
                p.pins == s.pins
                    && !p.lines.is_empty()
                    && !s.lines.is_empty()
                    && p.lines[0].text == s.lines[0].text
                    && p.lines[0].pin == s.lines[0].pin
                    && p.lines[0].dev == s.lines[0].dev
            });
            if fuse {
                let p = fused.last_mut().unwrap();
                for l in s.lines {
                    if !p.lines.iter().any(|x| x.text == l.text && x.dev == l.dev) {
                        p.lines.push(l);
                    }
                }
                if p.curve.is_none() {
                    p.curve = s.curve;
                }
                p.fired |= s.fired;
                continue;
            }
            fused.push(s);
        }
        // A section that lands nowhere and shapes nothing is not a mapping:
        // a digital trigger tapped off into a logic module that drives nothing
        // stays off the chip, and a pin left with no section is unmapped.
        let secs: Vec<Sec> = fused.into_iter().filter(|s| !s.lines.is_empty() || s.curve.is_some()).collect();
        if secs.is_empty() {
            continue;
        }
        let fired = secs.iter().any(|s| s.fired);
        chips.push(Chip {
            pin: key,
            fired,
            secs,
            anchor: None,
            rect: Rect::NOTHING,
            side: 0,
            rank: 0,
            hidden: false,
        });
    }
    chips
}

/// The response curve on the card's own bus that names this pin
/// (`am_curve_pin`): the triggers' curve, the right stick's curve, the
/// gyro's - the shape the module applies to this very pin, so it is the one
/// the pin's chip previews. A pure wire curve (a Vec2 In→Out curve) shapes
/// the signal flowing through it and is collected by the walk instead.
fn wire_curve(top: &Snarl<NodeData>, path: &[usize], pin: &str) -> Option<CurveThumb> {
    let (snarl, _) = resolve_snarl(top, path)?;
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.params.get("am_curve_pin").and_then(|v| v.as_str()) == Some(pin) {
            let mut cp = path[..path.len().saturating_sub(1)].to_vec();
            cp.push(id.0);
            if let Some(th) = curve_thumb(&n.value, id.0, cp) {
                return Some(th);
            }
        }
    }
    None
}

/// The full top-canvas path to a node living in the snarl a walk reached at
/// `pops`: the sub-patch nodes down the chain, then the node's own index.
fn curve_path(pops: &[Pop<'_>], node: usize) -> Vec<usize> {
    let mut p: Vec<usize> = pops.iter().map(|f| f.node.0).collect();
    p.push(node);
    p
}

/// The value a curve module's graph puts its live dot on: the signal on the
/// module's own input (`extra.last_signals[0]`) - calibrated, deadzoned,
/// exactly what the module sees and shapes, not the raw pin off the device.
fn curve_live(top: &Snarl<NodeData>, th: &CurveThumb) -> Option<f32> {
    let (snarl, id) = resolve_snarl(top, &th.path)?;
    snarl
        .get_node(id)?
        .extra
        .last_signals
        .first()?
        .as_ref()
        .map(|s| match s {
            Signal::Float(f) => *f,
            Signal::Bool(b) => f32::from(*b),
            Signal::Int(i) => *i as f32,
            Signal::Vec2(v) => v.length(),
            Signal::Vec4(v) => v.length(),
        })
}

/// Split the chips between the columns and place them top-down, dropping what
/// no longer fits.
///
/// ⭐ Side follows the part: a chip joins the column on the side its input is on
/// as the pad is currently turned, and within a column the chips go in anchor
/// order top-to-bottom - the part at the top feeds the top chip - so the leader
/// lines cannot cross. (Sorting by name is what made them cross.)
///
/// The side keeps what it was within a few pixels of the centre line: a pad
/// held at neutral turns its parts a hair each side of it, and a bare sign
/// test made those chips - the centre buttons first - flicker between columns.
fn layout_chips(
    chips: &mut [Chip],
    left: Rect,
    right: Rect,
    center_x: f32,
    dev: &str,
    ctx: &egui::Context,
) {
    for (i, c) in chips.iter_mut().enumerate() {
        c.side = match c.anchor {
            Some(a) => {
                let score = a.x - center_x;
                let key = egui::Id::new(("chip_side", dev, c.pin.clone()));
                let prev = ctx.data(|d| d.get_temp::<u8>(key));
                let side = match prev {
                    Some(p) if score.abs() < 8.0 => p,
                    _ => (score >= 0.0) as u8,
                };
                ctx.data_mut(|d| d.insert_temp(key, side));
                side
            }
            // A chip with no anchor (no part by that name) alternates sides.
            None => (i % 2) as u8,
        };
    }
    for side in 0..2u8 {
        let col = if side == 0 { left } else { right };
        let mut idx: Vec<usize> = (0..chips.len()).filter(|i| chips[*i].side == side).collect();
        idx.sort_by_key(|i| (chips[*i].anchor.map_or(i64::MIN, |a| (a.y * 100.0) as i64), *i));
        let mut y = col.min.y;
        for (rank, i) in idx.iter().enumerate() {
            let h = chips[*i].height();
            if y + h > col.max.y {
                chips[*i].rect = Rect::NOTHING;
                continue;
            }
            chips[*i].rect = Rect::from_min_size(Pos2::new(col.min.x, y), Vec2::new(col.width(), h));
            chips[*i].rank = rank;
            y += h + 10.0;
        }
    }
}

// ---------------------------------------------------------------------------
// Painting.
// ---------------------------------------------------------------------------

/// A layer as the chip shows it: the editor's label and tint, and each value it
/// edits as its own row (the layer tooltip's lines, via [`crate::layers::describe`]).
struct LayerInfo {
    label: String,
    color: Color32,
    rows: Vec<String>,
}

/// The patch's layers, by id: what a card's `layer:…` destination resolves to.
/// The engine names a layer by a hex id on the wire; only the patch's own layer
/// list has the name, the icon and the tint the layer editor shows, so the chip
/// asks it - a chip reading "◈ 6c61a3ae" says nothing, "◈ 🎯 Aim · Hold" says
/// what the button does.
fn layer_registry(
    layers: &[crate::layers::Layer],
    snarl: &Snarl<NodeData>,
) -> HashMap<String, LayerInfo> {
    let mut out = HashMap::new();
    for (scope, _place, index, l) in crate::layers::all_layers(layers, snarl) {
        out.entry(l.id.clone()).or_insert_with(|| LayerInfo {
            label: crate::layers::layer_label(l),
            color: crate::layers::layer_color(l, index),
            rows: layer_rows(l, scope.prefix(), snarl),
        });
    }
    out
}

/// One `out` pin as the chip words it: a pad pin stays a pin, a layer switch
/// becomes its icon, its name, the action and the layer's tint, a MIDI note its
/// tail, a mouse output its axis. Never a raw pin id, and never a bare layer id.
fn out_line(d: &Dest, reg: &HashMap<String, LayerInfo>) -> OutLine {
    match d.kind {
        DestKind::Pad => OutLine { text: d.id.clone(), color: None, pin: true, dev: None, icon: None , jump: None},
        DestKind::Midi => {
            OutLine { text: format!("♪ {}", midi_tail(&d.id)), color: None, pin: false, dev: None, icon: None , jump: None}
        }
        DestKind::Layer => match flexinput_core::layers::parse_layer_pin(&d.id) {
            Some((id, action)) => match reg.get(id) {
                Some(info) => OutLine {
                    text: format!("◈ {} · {}", info.label, action.verb()),
                    color: Some(info.color),
                    pin: false,
                    dev: None,
                icon: None,
                jump: None},
                None => OutLine {
                    text: format!("◈ {id} · {}", action.verb()),
                    color: None,
                    pin: false,
                    dev: None,
                icon: None,
                jump: None},
            },
            None => OutLine {
                text: format!("◈ {}", layer_tail(&d.id)),
                color: None,
                pin: false,
                dev: None,
            icon: None,
            jump: None},
        },
        DestKind::Macro => {
            // A Macro port lands on a name and an icon, not the random token
            // a card wires to: the app publishes every defined port each
            // frame (name, icon key, embedded custom SVG), and the chip asks
            // it - "macro:1f3a9c2b" says nothing, "⇄ Ping" says what fires.
            match crate::macro_icons::registry_entry(&d.id) {
                Some(e) if !e.name.is_empty() => OutLine {
                    text: format!("⇄ {}", e.name),
                    color: None,
                    pin: false,
                    dev: None,
                    icon: Some((e.icon, e.icon_svg)),
                jump: None},
                _ => OutLine {
                    text: format!("⇄ {}", macro_tail(&d.id)),
                    color: None,
                    pin: false,
                    dev: None,
                    icon: None,
                jump: None},
            }
        }
        DestKind::Mouse => OutLine {
            text: format!("↦ {}", mouse_tail(&d.id)),
            color: None,
            pin: false,
            dev: None,
        icon: None,
        jump: None},
        DestKind::Other => OutLine { text: d.id.clone(), color: None, pin: false, dev: None, icon: None , jump: None},
    }
}

fn midi_tail(id: &str) -> &str {
    id.split(':').next_back().unwrap_or(id)
}

fn layer_tail(id: &str) -> String {
    id.strip_prefix("layer:").unwrap_or(id).to_string()
}

fn mouse_tail(id: &str) -> &str {
    id.split(':').next_back().unwrap_or(id)
}

fn macro_tail(id: &str) -> String {
    id.strip_prefix("macro:").unwrap_or(id).to_string()
}

/// Where an effect line sits: the glyph box a pin output rides in, and the
/// text baseline everything else lands on.
struct At {
    glyph_top: Pos2,
    glyph_h: f32,
    text_at: Pos2,
    max_chars: usize,
}

/// One effect line: a pad output rides as the pin's own glyph in the OUTPUT
/// device's skin (a bus landing on a DS4 shows Cross, not "btn_south"), the
/// bus's own names resolved through `bus_glyph_pin` (a mouse move rides the
/// mouse glyph), anything else as text. `lit` (the mapping firing) wears the
/// accent, so the destination lights as the input does - what's being sent
/// shows at a glance.
fn paint_effect(p: &egui::Painter, ctx: &egui::Context, o: &OutLine, at: &At, out_skin: Skin, s: &Skins, lit: bool) {
    let col = o.color.unwrap_or(if lit { s.accent } else { s.text });
    if o.pin {
        if matches!(o.text.as_str(), "gyro" | "gyro_2d") {
            // The gyro destination - stick→gyro, a gyro-bound mapping - rides
            // the app's own gyro glyph, the one the widget header wears.
            paint_svg(p, ctx, GYRO_SVG, at.glyph_top, at.glyph_h, col);
        } else {
            paint_chord_chip_tinted(
                p,
                ctx,
                at.glyph_top,
                at.glyph_h,
                crate::canvas::remapper_icons::bus_glyph_pin(&o.text),
                out_skin,
                col,
            );
        }
    } else {
        let g = p.layout_no_wrap(truncate(&o.text, at.max_chars), FontId::proportional(OUT_FONT), col);
        // Left-aligned on the row; a Macro port's icon and a virtual device's
        // canvas icon ride the line's end, so a pass-through reads
        // "Pass-through → Virtual" plus the pad's own picture, and a macro
        // reads "⇄ Ping" plus its icon.
        p.galley(at.text_at - Vec2::Y * g.size().y * 0.5, g.clone(), col);
        let mut ix = at.text_at.x + g.size().x + 6.0;
        if let Some(id) = &o.dev {
            if let Some(svg) = dev_svg(id) {
                let sz = (at.glyph_h * 0.75).min(18.0);
                paint_svg(
                    p,
                    ctx,
                    svg,
                    Pos2::new(ix, at.text_at.y - sz * 0.5),
                    sz,
                    col,
                );
                ix += sz + 6.0;
            }
        }
        if let Some((key, svg)) = &o.icon {
            if !key.is_empty() || !svg.is_empty() {
                let sz = (at.glyph_h * 0.75).min(18.0);
                if let Some(tex) =
                    crate::macro_icons::macro_port_icon_texture(ctx, key, svg, sz)
                {
                    p.image(
                        tex.id(),
                        Rect::from_min_size(Pos2::new(ix, at.text_at.y - sz * 0.5), Vec2::splat(sz)),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        col,
                    );
                }
            }
        }
    }
}

/// A chip's two glyph families and the context its curves' layer bends are
/// read from: the pad the input is drawn on, the pad the output lands on (a
/// bus arriving at a virtual DS4 shows Cross), and the context the canvas
/// published its layer tints on (the main one - the viewport's own data is
/// empty, and a bend read there is a bend never seen).
#[derive(Clone, Copy)]
struct ChipSkins<'a> {
    pad: Skin,
    out: Skin,
    tint: &'a egui::Context,
}

fn paint_chip(
    ctx: &egui::Context,
    p: &egui::Painter,
    c: &Chip,
    skins: ChipSkins,
    s: &Skins,
    live: Option<f32>,
    top: &Snarl<NodeData>,
) {
    let skin = skins.pad;
    let out_skin = skins.out;
    if !c.rect.is_positive() {
        return;
    }
    let edge = if c.fired { s.accent } else { s.edge };
    s.plate(p, c.rect, 10.0, edge);

    let pad = 10.0;
    let x = c.rect.min.x + pad;
    let right = c.rect.max.x - pad;
    let mut y = c.rect.min.y + 6.0;

    for (n, sec) in c.secs.iter().enumerate() {
        if n > 0 {
            p.line_segment(
                [Pos2::new(x, y), Pos2::new(right, y)],
                Stroke::new(1.0_f32, s.edge),
            );
            y += 6.0;
        }
        // The header row: this mapping's own chord, as glyphs, an arrow, and
        // its first effect - lit by this mapping's own gate.
        let tint = if sec.fired { s.accent } else { s.text };
        let mut hx = x;
        for (k, pin) in sec.pins.iter().take(4).enumerate() {
            if k > 0 {
                p.text(
                    Pos2::new(hx + 2.0, y + CHIP_H * 0.5),
                    Align2::LEFT_CENTER,
                    "+",
                    FontId::proportional(OUT_FONT),
                    tint,
                );
                hx += 12.0;
            }
            let w = paint_chord_chip_tinted(p, ctx, Pos2::new(hx, y), CHIP_H, pin, skin, tint);
            hx += w + 4.0;
        }
        // A digital trigger's mapping, on the analog trigger's chip: the
        // trigger's own glyph, and the word that says which half of it.
        if sec.digital {
            // Left-aligned beside the glyph: centring the word on the row's
            // next pixel slid it under the icon.
            let dg = p.layout_no_wrap("digital".to_string(), FontId::proportional(TAG_FONT), tint);
            p.galley(
                Pos2::new(hx + 2.0, y + CHIP_H * 0.5) - Vec2::Y * dg.size().y * 0.5,
                dg.clone(),
                tint,
            );
            hx += dg.size().x + 8.0;
        }
        if !sec.lines.is_empty() {
            let ag = p.layout_no_wrap("→".to_string(), FontId::proportional(OUT_FONT + 3.0), s.text);
            // The arrow's own galley is wider than the glyph, so centring it
            // on the run-in point left it touching the input icon with a gap
            // twice that before the output. Centre it a fixed 7 px clear of
            // each side: pin edge → 7 → arrow → 7 → effect.
            p.galley(
                Pos2::new(hx + 3.0 + ag.size().x * 0.5, y + CHIP_H * 0.5) - ag.size() * 0.5,
                ag.clone(),
                s.text,
            );
            hx += ag.size().x + 10.0;
            let chars = ((right - hx) / (OUT_FONT * 0.55)).max(6.0) as usize;
            paint_effect(
                p,
                ctx,
                &sec.lines[0],
                &At {
                    glyph_top: Pos2::new(hx, y + (CHIP_H - CHIP_H * 0.8) * 0.5),
                    glyph_h: CHIP_H * 0.8,
                    text_at: Pos2::new(hx, y + CHIP_H * 0.5),
                    max_chars: chars,
                },
                out_skin,
                s,
                sec.fired,
            );
        }
        y += CHIP_H + 4.0;

        for o in sec.lines.iter().skip(1).take(MAX_LINES - 1) {
            paint_effect(
                p,
                ctx,
                o,
                &At {
                    glyph_top: Pos2::new(x, y + 1.0),
                    glyph_h: CHIP_H * 0.8,
                    text_at: Pos2::new(x, y + LINE_H * 0.5),
                    max_chars: 44,
                },
                out_skin,
                s,
                sec.fired,
            );
            y += LINE_H;
        }
        if sec.lines.len() > MAX_LINES {
            p.text(
                Pos2::new(right, y + LINE_H * 0.5 - 2.0),
                Align2::RIGHT_CENTER,
                format!("+{}", sec.lines.len() - MAX_LINES),
                FontId::proportional(13.0),
                s.weak,
            );
        }
        if let Some(th) = &sec.curve {
            y += 2.0;
            let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(right - x, 52.0));
            paint_curve(p, skins.tint, top, r, th, sec.live.or(live), &c.pin);
            y += 52.0 + 4.0;
        }
        y += 6.0;
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The leader line: straight out of the chip's inner-edge centre, then one
/// angled segment onto the part wherever the turned model has it. Haloed solid
/// over the open screen; a part facing away from the camera wears the x-ray's
/// own treatment - hatched and faded - so the line reads as "behind the shell",
/// not as a line to nothing.
fn paint_line(p: &egui::Painter, c: &Chip, s: &Skins) {
    let (Some(a), true) = (c.anchor, c.rect.is_positive()) else { return };
    let pts = route_pts(a, c.rect, c.side, c.rank);
    let base = if c.fired { s.accent } else { s.text };
    if c.hidden {
        let col = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 110);
        for seg in dash_segments(&pts, 6.0, 5.0) {
            p.add(Shape::Path(PathShape::line(vec![seg[0], seg[1]], Stroke::new(LINE_W, col))));
        }
        p.circle_filled(a, 2.2, col);
        return;
    }
    p.add(Shape::Path(PathShape::line(pts.clone(), Stroke::new(HALO_W, if c.fired { dark_accent(base) } else { HALO }))));
    p.add(Shape::Path(PathShape::line(pts, Stroke::new(LINE_W, base))));
    p.circle_filled(a, 2.8, base);
}

/// The header strip: what is being previewed, and how much of it.
fn paint_caption(p: &egui::Painter, screen: Rect, text: &str, s: &Skins) {
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(CAPTION_FONT), s.text);
    let pad = Vec2::new(11.0, 7.0);
    let r = Rect::from_center_size(
        Pos2::new(screen.center().x, screen.min.y + GAP + 16.0),
        galley.size() + pad * 2.0,
    );
    s.plate(p, r, 8.0, s.edge);
    p.galley(r.min + pad, galley, s.text);
}

// ---------------------------------------------------------------------------
// The frame.
// ---------------------------------------------------------------------------

/// A borderless, transparent, click-through viewport covering the monitor the
/// overlay is assigned to - the info overlay's recipe, without its layout.
fn screen_builder(ctx: &egui::Context, title: &str) -> ViewportBuilder {
    let (pos, size) = crate::monitors::overlay_geometry(ctx);
    ViewportBuilder::default()
        .with_app_id(crate::APP_ID)
        .with_title(title)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_mouse_passthrough(true)
        .with_active(false)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_position(pos)
        .with_inner_size(size)
}

/// A one-line notice, for the cases with nothing to draw.
fn paint_message(ctx: &egui::Context, body: &str, fps: u32) {
    let id = ViewportId::from_hash_of("fxi_mappings");
    ctx.show_viewport_immediate(id, screen_builder(ctx, "FlexInput — Mappings"), |vctx, _class| {
        let _ = crate::monitors::keep_overlay_on_monitor(vctx);
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(vctx, |ui| {
                let s = Skins::of(vctx);
                let screen = ui.max_rect();
                let p = ui.painter();
                paint_wash(p, screen);
                paint_caption(p, screen, "Mappings", &s);
                let g = p.layout_no_wrap(body.to_string(), FontId::proportional(14.0), s.weak);
                let r = Rect::from_center_size(screen.center(), g.size() + Vec2::splat(40.0));
                s.plate(p, r, 10.0, s.edge);
                p.galley(r.center() - g.size() * 0.5, g, s.text);
            });
        if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            set_overlay_visible(vctx, false);
        }
    });
    ctx.request_repaint_after(Duration::from_secs_f32(1.0 / fps.max(5) as f32));
}

fn passthrough_id() -> Id {
    Id::from("fxi_mappings_passthrough")
}

fn topo_id() -> Id {
    Id::from("fxi_mappings_topo")
}

/// A chip click's request, handed to the main window: the tab, and the chain
/// of node ids from its canvas down to the module the mapping lives on.
pub(crate) fn jump_id() -> Id {
    Id::from("fxi_mappings_jump")
}

/// The chips' rects as the last paint pass left them, for the hit-test.
fn chips_rects_id() -> Id {
    Id::from("fxi_mappings_chip_rects")
}

/// The gyro widget plate's rect as the last paint pass left it. The viewport
/// is click-through, so the passthrough gate must know this rect too, or a
/// click over a row passes straight through the overlay into the game.
fn widget_rects_id() -> Id {
    Id::from("fxi_mappings_widget_rects")
}

/// The graph, layers and params a chip's sections are read from - and the
/// answer they produced. Everything is owned (no borrows), so it rides
/// egui's context data between frames; the entry is only rebuilt when
/// the stored copies stop matching what the overlay reads now.
#[derive(Clone)]
struct TopoCache {
    live: std::sync::Arc<flexinput_engine::ProcessingGraph>,
    active: std::sync::Arc<Vec<(String, f32)>>,
    layers: Vec<crate::layers::Layer>,
    params_fp: u64,
    dev: String,
    chips: Vec<Chip>,
    widget: Option<WidgetInfo>,
    lean: Vec<LeanRow>,
    total: usize,
    out_dev: Option<String>,
}

/// One lean mapping the gyro widget lists in its right column: which way the
/// pad leans and the outputs it drives (drawn as glyphs).
#[derive(Clone, Default)]
struct LeanRow {
    dir: String,
    outs: Vec<OutLine>,
}

/// The area mapper's lean zones are mappings the model's tilt performs: the
/// widget shows them beside the gyro's outputs, icons first, when the patch
/// has any.
fn lean_rows(map: &PadMap, reg: &HashMap<String, LayerInfo>) -> Vec<LeanRow> {
    let mut out = Vec::new();
    for c in &map.cards {
        let dir = match c.list {
            "lean_left" => "L",
            "lean_right" => "R",
            _ => continue,
        };
        let mut outs: Vec<OutLine> = Vec::new();
        for o in &c.outs {
            let mut l = out_line(o, reg);
            // The lean row is a mapping: its card, in the list this pad's
            // lean zones publish to.
            l.jump = Some(JumpRef {
                path: c.path.clone(),
                scope: c.list,
                cid: c.cid.clone(),
                curve: false,
            });
            if !outs.iter().any(|x| x.text == l.text) {
                outs.push(l);
            }
        }
        if outs.is_empty() {
            continue;
        }
        out.push(LeanRow { dir: dir.to_string(), outs });
    }
    out
}

/// The Gyro to Stick Rotation module on this pad's bus, paired with the snarl
/// that owns it, at any depth — the SAME trace `find_dof` runs (its input 0 is
/// the bus; the module reads the stick and the gyro off it and republishes the
/// turned stick). When it exists the gyro widget is its readout: a gyro turned
/// to a stick is a deflection, and the module's circle — thumb's stick, the
/// gyro's stick, the arc — is the picture that answers the hand, in place of
/// any sphere on the bus.
fn find_rot<'a>(
    snarl: &'a Snarl<NodeData>,
    parents: Option<&AutomapGlowParent<'_>>,
    pops: &[Pop<'a>],
    dev: &str,
) -> Option<(&'a Snarl<NodeData>, NodeId, Vec<Pop<'a>>)> {
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.module_id == "module.stick_rotation" {
            if let Some(src) = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()
            {
                let traced = controller3d_physical_devices(snarl, src, parents);
                if traced.iter().any(|(d, _)| d == dev) {
                    return Some((snarl, id, pops.to_vec()));
                }
            }
        }
        if let Some(sp) = &n.value.subpatch {
            let frame = AutomapGlowParent { snarl, subpatch_node_id: id, prev: parents };
            let mut np = pops.to_vec();
            np.push(Pop { snarl, node: id });
            if let Some(found) = find_rot(&sp.snarl, Some(&frame), &np, dev) {
                return Some(found);
            }
        }
    }
    None
}

/// The widget as the Gyro to Stick Rotation module runs it: the stick it
/// turns, named in the header's glyph, and the settings that shape the turn
/// — the sens (degrees of stick turn per degree of pad), the inversion, the
/// deadzone, the stabiliser, the takeover, the relative return — each spoke
/// only as it leaves the module's defaults, beside the walking outputs the
/// turned stick lands on. The third answer names the circle: deadzone and
/// takeover's outer zone, the same pair the module's body draws.
fn rot_targets(
    snarl: &Snarl<NodeData>,
    id: NodeId,
    reg: &HashMap<String, LayerInfo>,
    pops: &[Pop<'_>],
) -> WidgetInfo {
    let mut rows: Vec<OutLine> = Vec::new();
    let mut curves: Vec<CurveThumb> = Vec::new();
    let Some(n) = snarl.get_node(id) else { return (rows, curves, None) };
    let p = |k: &str| n.params.get(k).and_then(|v| v.as_f64());
    let b = |k: &str| n.params.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let text = |text: String| OutLine {
        text,
        color: None,
        pin: false,
        dev: None,
        icon: None,
        jump: Some(JumpRef { path: curve_path(pops, id.0), scope: "", cid: None, curve: false }),
    };
    rows.push(text("Gyro: Gyro to Stick Rotation".into()));
    let stick = n
        .params
        .get("rot_stick")
        .and_then(|v| v.as_str())
        .unwrap_or("right_stick")
        .to_string();
    let side = stick.strip_suffix("_stick").unwrap_or(&stick).to_string();
    rows.push(text(format!("turns the {side} stick")));
    // The stick's own glyph, in the header, beside the gyro's.
    rows.push(OutLine { text: stick.clone(), color: None, pin: true, dev: None, icon: None , jump: None});
    if let Some(v) = p("rot_sens").filter(|x| (*x - 1.0).abs() > 1e-3) {
        rows.push(text(format!("sens {}", num(v))));
    }
    if b("rot_invert") {
        rows.push(text("inverted".into()));
    }
    let dz = p("rot_deadzone").unwrap_or(0.2);
    if (dz - 0.2).abs() > 1e-3 {
        rows.push(text(format!("deadzone {}", num(dz))));
    }
    if let Some(v) = p("rot_smooth_ms").filter(|x| x.abs() > 1e-3) {
        rows.push(text(format!("stabilise {} ms", num(v))));
    }
    if b("rot_relative") {
        rows.push(text(format!("relative, returns in {} ms", num(p("rot_return_ms").unwrap_or(250.0)))));
    }
    let outer = b("rot_takeover").then(|| p("rot_outer").unwrap_or(0.9));
    if let Some(o) = outer {
        rows.push(text(format!("takeover above {} deg/s past {}", num(p("rot_takeover_dps").unwrap_or(10.0)), num(o))));
    }
    // And where the turned stick lands: the module republishes it on the bus,
    // so the walk speaks the sinks it rides to.
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: true, on_bus: true };
    for o in 0..n.outputs.len() {
        walk_out(snarl, id, o, 0, pops, "gyro_2d", &mut w);
    }
    (rows, curves, Some((dz as f32, outer.map(|v| v as f32))))
}

/// The RWS Aim module on this pad's bus, when it has its hands on the gyro.
///
/// A native gyro needs no module to be aimed with: the pad's own gyro rides
/// the bus to the game, and an RWS sitting on that bus reshapes it —
/// `gyro_scale`, Real World Scale, the vertical bias, the stick's turn
/// injected onto it, the aim. There is no orientation for such a config to
/// preview (no 3DOF, no JSM, no rotation module: nothing integrates an aim),
/// so the widget shows the settings and curves that are applied and skips
/// the sphere.
fn find_rws<'a>(
    snarl: &'a Snarl<NodeData>,
    parents: Option<&AutomapGlowParent<'_>>,
    pops: &[Pop<'a>],
    dev: &str,
) -> Option<(&'a Snarl<NodeData>, NodeId, Vec<Pop<'a>>)> {
    let shapes_gyro = |n: &NodeData| {
        let p = |k: &str, d: f64| n.params.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
        (p("gyro_scale", 1.0) - 1.0).abs() > 1e-3
            || (p("rws", 1.0) - 1.0).abs() > 1e-3
            || (p("gyro_vh_ratio", 1.0) - 1.0).abs() > 1e-3
            || n.params.get("stick_gyro").and_then(|v| v.as_bool()).unwrap_or(false)
            || n.params.get("stick_aim_enabled").and_then(|v| v.as_bool()).unwrap_or(false)
    };
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.module_id == "processing.rws" && shapes_gyro(&n.value) {
            if let Some(src) = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()
            {
                let traced = controller3d_physical_devices(snarl, src, parents);
                if traced.iter().any(|(d, _)| d == dev) {
                    return Some((snarl, id, pops.to_vec()));
                }
            }
        }
        if let Some(sp) = &n.value.subpatch {
            let frame = AutomapGlowParent { snarl, subpatch_node_id: id, prev: parents };
            let mut np = pops.to_vec();
            np.push(Pop { snarl, node: id });
            if let Some(found) = find_rws(&sp.snarl, Some(&frame), &np, dev) {
                return Some(found);
            }
        }
    }
    None
}

/// The widget as a native gyro carried through an RWS: no sphere, no circle -
/// nothing integrates an aim here. What the hand deserves is the truth of
/// what is applied to its gyro: the gains, the aim, the stick's turn, and
/// every response curve that shapes it on the way out to the game.
fn rws_targets(
    snarl: &Snarl<NodeData>,
    id: NodeId,
    reg: &HashMap<String, LayerInfo>,
    pops: &[Pop<'_>],
) -> WidgetInfo {
    let mut rows: Vec<OutLine> = Vec::new();
    let mut curves: Vec<CurveThumb> = Vec::new();
    let Some(n) = snarl.get_node(id) else { return (rows, curves, None) };
    let p = |k: &str, d: f64| n.params.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
    let b = |k: &str| n.params.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let text = |text: String| OutLine {
        text,
        color: None,
        pin: false,
        dev: None,
        icon: None,
        jump: Some(JumpRef { path: curve_path(pops, id.0), scope: "", cid: None, curve: false }),
    };
    rows.push(text(if b("stick_aim_enabled") { "Gyro: RWS Aim".into() } else { "Gyro: RWS".into() }));
    if b("stick_aim_enabled") {
        rows.push(text(format!("stick aim, rws {}", num(p("stick_aim_rws", 1.0)))));
    }
    if (p("gyro_scale", 1.0) - 1.0).abs() > 1e-3 {
        rows.push(text(format!("gyro scale {}", num(p("gyro_scale", 1.0)))));
    }
    if (p("rws", 1.0) - 1.0).abs() > 1e-3 {
        rows.push(text(format!("real world scale {}", num(p("rws", 1.0)))));
    }
    if (p("gyro_vh_ratio", 1.0) - 1.0).abs() > 1e-3 {
        rows.push(text(format!("gyro V/H {}", num(p("gyro_vh_ratio", 1.0)))));
    }
    if b("stick_gyro") {
        rows.push(text("stick turn rides the gyro".into()));
    }
    // Where the reshaped gyro lands, and every curve on the way: the RWS
    // republishes the bus, so the walk speaks the sinks and shapes it rides.
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: true, on_bus: true };
    for o in 0..n.outputs.len() {
        walk_out(snarl, id, o, 0, pops, "gyro_2d", &mut w);
    }
    (rows, curves, None)
}

/// The native gyro's pins on the bus, by every name the automap stamps them:
/// the scalars (a generic pad's `gyro_x/y/z`), and the vector gyro a Steam
/// Controller publishes (`gyro`, `gyro_2d`) - the curve builder stamps the
/// pin's own name, so the vector form must count as gyro shaping too.
const GYRO_SHAPE_PINS: [&str; 5] = ["gyro", "gyro_2d", "gyro_x", "gyro_y", "gyro_z"];

/// Which gyro axis a curve on the bus shapes: the automap names it
/// (`am_curve_pin`); a pure wire curve is named by the Splitter take that
/// feeds it (its `output_pin_ids` - the de-muxed pin on that one wire).
fn gyro_pin_of_curve(snarl: &Snarl<NodeData>, id: NodeId, n: &NodeData) -> Option<&'static str> {
    if let Some(p) = n.params.get("am_curve_pin").and_then(|v| v.as_str()) {
        return GYRO_SHAPE_PINS.iter().find(|g| **g == p).copied();
    }
    let src = snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()?;
    let s = snarl.get_node(src.node)?;
    let names = s.params.get("output_pin_ids").and_then(|v| v.as_array())?;
    let name = names.get(src.output)?.as_str()?;
    GYRO_SHAPE_PINS.iter().find(|g| **g == name).copied()
}

/// A response curve the patch has laid on this pad's native gyro, at any
/// depth: the gyro needs no module to aim with, and a curve on its axes is
/// applied processing the preview has to say - with nothing integrating an
/// aim, there is no orientation to draw, so the widget is rows and curve
/// alone.
fn find_gyro_shape<'a>(
    snarl: &'a Snarl<NodeData>,
    parents: Option<&AutomapGlowParent<'_>>,
    pops: &[Pop<'a>],
    dev: &str,
) -> Option<(&'a Snarl<NodeData>, NodeId, &'static str, Vec<Pop<'a>>)> {
    for (id, n) in snarl.nodes_ids_data() {
        if n.value.module_id.contains("response_curve") {
            if let Some(pin) = gyro_pin_of_curve(snarl, id, &n.value) {
                if let Some(src) =
                    snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first().copied()
                {
                    let traced = controller3d_physical_devices(snarl, src, parents);
                    if traced.iter().any(|(d, _)| d == dev) {
                        return Some((snarl, id, pin, pops.to_vec()));
                    }
                }
            }
        }
        if let Some(sp) = &n.value.subpatch {
            let frame = AutomapGlowParent { snarl, subpatch_node_id: id, prev: parents };
            let mut np = pops.to_vec();
            np.push(Pop { snarl, node: id });
            if let Some(found) = find_gyro_shape(&sp.snarl, Some(&frame), &np, dev) {
                return Some(found);
            }
        }
    }
    None
}

/// The widget as the pad's own gyro reshaped on the bus - a response curve
/// on its axes, gains and all, with no module integrating an aim: no sphere,
/// no circle. What the hand deserves is the truth of what is applied: the
/// curve, the settings riding the way out, and where the reshaped gyro lands.
fn gyro_shape_targets(
    snarl: &Snarl<NodeData>,
    id: NodeId,
    pin: &'static str,
    reg: &HashMap<String, LayerInfo>,
    pops: &[Pop<'_>],
) -> WidgetInfo {
    let mut rows: Vec<OutLine> = Vec::new();
    let mut curves: Vec<CurveThumb> = Vec::new();
    let Some(n) = snarl.get_node(id) else { return (rows, curves, None) };
    let text = |text: String| OutLine {
        text,
        color: None,
        pin: false,
        dev: None,
        icon: None,
        jump: Some(JumpRef { path: curve_path(pops, id.0), scope: "", cid: None, curve: false }),
    };
    let axis = match pin {
        "gyro" | "gyro_2d" => "XY".to_string(),
        _ => pin.strip_prefix("gyro_").unwrap_or(pin).to_uppercase(),
    };
    rows.push(text(format!("Gyro: response curve ({axis})")));
    // The curve sits at the head of the chain: it previews its own shape.
    if let Some(th) = curve_thumb(n, id.0, curve_path(pops, id.0)) {
        curves.push(th);
    }
    // And every shape and sink on the way out, spoken as the walk speaks them.
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: true, on_bus: true };
    for o in 0..n.outputs.len() {
        walk_out(snarl, id, o, 0, pops, pin, &mut w);
    }
    (rows, curves, None)
}

/// The Gyro's own icon for the widget header, from the shared asset.
const GYRO_SVG: &str = include_str!("../../../app/assets/general/shared_gyro.svg");

/// Rasterize an embedded SVG through the shared icon cache and stamp it.
fn paint_svg(p: &egui::Painter, ctx: &egui::Context, svg: &str, at: Pos2, size: f32, tint: Color32) {
    if let Some(tex) = crate::macro_icons::macro_port_icon_texture(ctx, "", svg, size) {
        p.image(
            tex.id(),
            Rect::from_min_size(at, Vec2::splat(size)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
    }
}

/// The canvas device icon for a virtual device id, as SVG text.
fn dev_svg(id: &str) -> Option<&'static str> {
    use crate::canvas::remapper_icons::NodeIconSpec;
    let NodeIconSpec::Single(b) = crate::canvas::remapper_icons::device_node_icon_for_id(id)?;
    std::str::from_utf8(b).ok()
}

/// A fingerprint of the canvas the cards are read from: every node's module
/// and params, down through every sub-patch. The live values a node carries
/// (`extra.last_out`) churn every frame and are deliberately NOT hashed -
/// they change nothing about what the chips say.
fn params_fp(snarl: &Snarl<NodeData>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (id, n) in snarl.nodes_ids_data() {
        id.0.hash(&mut h);
        n.value.module_id.hash(&mut h);
        serde_json::to_string(&n.value.params).unwrap_or_default().hash(&mut h);
        if let Some(sp) = &n.value.subpatch {
            params_fp(&sp.snarl).hash(&mut h);
        }
    }
    h.finish()
}

/// The viewer's parent chain, built on the stack by recursion: `pops` frames
/// outermost-first, the innermost handed to `f` last, so a pinned preview can
/// trace the pad out through the sub-patch inlet to the device and draw that
/// pad's model and icon (a preview without the chain draws the first model
/// on disk).
fn with_glow_parents<R>(
    pops: &[Pop<'_>],
    i: usize,
    parent: Option<&AutomapGlowParent<'_>>,
    f: impl FnOnce(Option<&AutomapGlowParent<'_>>) -> R,
) -> R {
    if i >= pops.len() {
        return f(parent);
    }
    let frame =
        AutomapGlowParent { snarl: pops[i].snarl, subpatch_node_id: pops[i].node, prev: parent };
    with_glow_parents(pops, i + 1, Some(&frame), f)
}

fn esc_sync_id() -> Id {
    Id::from("fxi_mappings_esc_registered")
}

/// Keep the Escape global hotkey registered only while the preview is up. A
/// bare system-wide Escape grab would eat the key from every game the instant
/// the overlay opens, so the chord's key is filled in on the way up and taken
/// away on the way down; the listener polls the chord and registers /
/// unregisters itself.
pub fn sync_esc_hotkey(
    ctx: &egui::Context,
    esc: &std::sync::RwLock<crate::settings::PinShortcut>,
) {
    let on = overlay_visible(ctx);
    let was = ctx.data(|d| d.get_temp::<bool>(esc_sync_id())).unwrap_or(false);
    if was == on {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(esc_sync_id(), on));
    if let Ok(mut s) = esc.write() {
        s.key = on.then(|| "Escape".to_string());
    }
}

/// A stable id from a key and a device id (the tuple `Id::from` form is not
/// available in this egui).
fn str_id(key: &str, s: &str) -> Id {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    s.hash(&mut h);
    Id::new(h.finish())
}

fn orbit_id(dev: &str) -> Id {
    str_id("fxi_mappings_orbit", dev)
}

fn sel_id() -> Id {
    Id::from("fxi_mappings_sel")
}

fn auto_id() -> Id {
    Id::from("fxi_mappings_auto")
}

fn bar_id() -> Id {
    Id::from("fxi_mappings_bar")
}

/// The pin's live analog magnitude, in the units its curve is authored over
/// (0..1 for a pad axis): the x the live dot rides on a chip's curve.
fn pin_mag(signals: &HashMap<(String, String), Signal>, dev: &str, pin: &str) -> Option<f32> {
    if pin.starts_with("gyro") || pin.starts_with("accel") || pin == "orientation" {
        return None;
    }
    match signals.get(&(dev.to_string(), pin.to_string())) {
        Some(Signal::Float(f)) => Some(f.abs()),
        Some(Signal::Vec2(v)) => Some(v.length()),
        Some(Signal::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// A chip lit: a button at all, an analog pin past the mapping's OWN gate -
/// the card's threshold, held on the curve's output, so the shape the trigger's
/// curve gives the pull is what lights the chip, exactly as the card gates the
/// binding. Cards without a threshold keep the view's standing defaults.
fn pin_fired(
    signals: &HashMap<(String, String), Signal>,
    dev: &str,
    pin: &str,
    thr: Option<f32>,
    curve: Option<&CurveThumb>,
) -> bool {
    let def = if pin.contains("trigger") { 0.10 } else { 0.20 };
    match pin_mag(signals, dev, pin) {
        Some(m) if m > 0.0 => {
            let th = thr.unwrap_or(def);
            let shaped = curve
                .map(|c| flexinput_engine::sample_curve(&c.pts, m, &c.biases))
                .unwrap_or(m);
            shaped >= th
        }
        _ => false,
    }
}

/// The pad whose input was last used: buttons at all, sticks past 20 %,
/// triggers past 10 %; gyro, accelerometer and optical-sensor motion never
/// pick (a drifting pad must not steal the view). Checked in the candidate
/// list's order, so a pad already on screen wins a tie.
fn active_pad(signals: &HashMap<(String, String), Signal>, pads: &[String]) -> Option<String> {
    pads.iter().find(|d| {
        signals.iter().any(|((dev, pin), s)| {
            dev == *d
                && !pin.starts_with("gyro")
                && !pin.starts_with("accel")
                && !pin.starts_with("optical")
                && pin != "orientation"
                && match s {
                    Signal::Bool(b) => *b,
                    Signal::Float(f) => f.abs() > if pin.contains("trigger") { 0.10 } else { 0.2 },
                    Signal::Vec2(v) => v.length() > 0.2,
                    _ => false,
                }
        })
    })
    .cloned()
}

/// The header bar's stock size: the paint pass measures the caption and
/// resizes the real bar to it (see the draw site), so this is only the
/// fallback for a hit-test that runs before the first paint. Linux keeps the
/// pre-computed rect (the cursor poll needs it up front); the rest read the
/// rect the last paint recorded.
#[cfg(target_os = "linux")]
fn header_bar(screen: Rect) -> Rect {
    let bar_w = 560.0f32.min(screen.width() - 24.0);
    Rect::from_center_size(
        Pos2::new(screen.center().x, screen.min.y + GAP + 17.0),
        Vec2::new(bar_w, 34.0),
    )
}

/// Show the preview. Called from `App::update` every frame; returns without
/// touching a viewport while it is off.
pub fn show(app: &mut FlexInputApp, ctx: &egui::Context) {
    if !overlay_visible(ctx) {
        return;
    }
    // Escape closes. The viewport is click-through and unfocused (a game has
    // the focus), so the key arrives at this context, not the child's; the
    // global hotkey (see `sync_esc_hotkey`) covers the case where it does not.
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        set_overlay_visible(ctx, false);
        return;
    }

    let fps = app.overlay_fps();
    let pads = app.connected_pads();
    let names: HashMap<String, String> = app.connected_pad_names().into_iter().collect();
    let live = app.live_graph();
    let active = flexinput_engine::active_layer_levels();

    // The pads to offer: every CONNECTED pad this patch reads. A pad wired long
    // ago and left on the canvas is not in hand, and drawing it shows a model
    // that answers to nothing being pressed; two pads wired at once are both
    // candidates, and the view follows the hand.
    let mut cands: Vec<String> = Vec::new();
    for seen in mapping_routes::walk(&live) {
        if seen.node.module_id == "device.source" {
            if let Some(d) = seen.node.device_id.as_deref() {
                if pads.iter().any(|p| p == d) && !cands.iter().any(|c| c == d) {
                    cands.push(d.to_string());
                }
            }
        }
    }

    let tab_idx = app.overlay_tab_idx();
    let (tab, signals, _shortcut) = app.overlay_parts();
    let snarl = &tab.canvas.snarl;

    // The view follows the last pad used (buttons at all, sticks past 20 %,
    // triggers past 10 %; motion never picks), and the header's dropdown pins
    // the choice by hand - which outranks the follow until a new pad is
    // touched. Both live in context data, so they survive frames cheaply.
    let manual: Option<String> = ctx.data(|d| d.get_temp::<String>(sel_id()));
    let mut auto: Option<String> = ctx.data(|d| d.get_temp::<String>(auto_id()));
    if let Some(a) = active_pad(signals, &cands) {
        if auto.as_deref() != Some(a.as_str()) {
            auto = Some(a.clone());
            ctx.data_mut(|d| d.insert_temp(auto_id(), a));
        }
    }
    let valid = |d: &Option<String>| {
        d.clone().filter(|d| !d.is_empty() && cands.iter().any(|c| c == d))
    };
    let Some(dev) = valid(&manual).or_else(|| valid(&auto)).or_else(|| cands.first().cloned()) else {
        paint_message(ctx, "No connected pad this patch reads.", fps);
        return;
    };

    // The pad's own 3D view, when the patch has one: its model override, its
    // colours, its marks, its camera, its Orientation wire. Without one, the
    // same calls against a node that does not exist answer with the model's
    // own `colors.fxcol` and the module's stock values - the defaults a 3D
    // viewer shows a fresh model with.
    let viewer = find_viewer(snarl, &dev);
    let bus = viewer.and_then(|v| bus_of(snarl, v));
    let pose = pad_pose(snarl, viewer, signals, &dev);
    let dof = find_dof(snarl, None, &[], &dev);
    // When a Gyro to Stick Rotation module rides this pad's bus, it — not the
    // 3DOF's sphere — is the gyro's work: the pad model keeps posing from
    // `pad_pose` above (its own cascade, untouched by this pick), and the
    // widget shows the module's settings and its deflection circle.
    let dof = find_rot(snarl, None, &[], &dev).or(dof);
    // A native gyro the patch only reshapes (an RWS on the bus, no module
    // integrating an aim) has nothing to draw a sphere from: the widget shows
    // the applied gains and curves, and no preview pane.
    let rws = if dof.is_some() { None } else { find_rws(snarl, None, &[], &dev) };
    // The gyro reshaped by nothing but its own response curve: same - no
    // pane, and the card says the curve, the settings on the way, the landing.
    let shape = if dof.is_some() || rws.is_some() {
        None
    } else {
        find_gyro_shape(snarl, None, &[], &dev)
    };

    // The wiring walk and every chip's sections depend only on the graph, the
    // layers and the params - not on the signals. Walking every card's chain
    // and the whole bus each frame is this overlay's heavy CPU cost, so the
    // answer is cached and rebuilt only when that fingerprint moves; the live
    // signals light the sections and move the anchors every frame, which is
    // cheap. The gyro widget grows to fit what it has to say, and the plate
    // squares up above it.
    let fp = params_fp(snarl);
    let cached = ctx.data(|d| d.get_temp::<TopoCache>(topo_id()));
    let (mut chips, widget, lean, total, out_dev) = match cached.filter(|c| {
        c.live == live && c.active == active && c.layers == tab.canvas.layers && c.params_fp == fp && c.dev == dev
    }) {
        Some(c) => (c.chips, c.widget, c.lean, c.total, c.out_dev),
        None => {
            // The published snapshot is the canvas's build; the engine writes
            // the active layers over its own running copy every tick. Re-apply
            // the blend here, or a layer that adds, moves or removes a mapping
            // only shows up after a canvas edit rebuilt the snapshot.
            let blended = flexinput_engine::layer_applied_graph(&live, &active);
            let map = match mapping_routes::pad_map(&blended, &live, &active, &dev) {
                Some(m) => m,
                None => {
                    paint_message(ctx, "The pad is connected, but its bus is not in this patch.", fps);
                    return;
                }
            };
            // The layer registry (id -> label, tint, edited values) names the
            // activator rows and tints them, read once per rebuild.
            let reg = layer_registry(&tab.canvas.layers, snarl);
            let chips = build_chips(&map, signals, &reg, snarl);
            let widget = dof.as_ref().map(|(ds, di, pops)| {
                if ds.get_node(*di).is_some_and(|n| n.module_id == "module.stick_rotation") {
                    rot_targets(ds, *di, &reg, pops)
                } else {
                    dof_targets(ds, *di, &reg, pops)
                }
            }).or_else(|| rws.as_ref().map(|(ds, di, pops)| rws_targets(ds, *di, &reg, pops)))
                .or_else(|| {
                    shape
                        .as_ref()
                        .map(|(ds, di, pin, pops)| gyro_shape_targets(ds, *di, pin, &reg, pops))
                });
            let lean = lean_rows(&map, &reg);
            let total = map.routes.len();
            let out_dev = map.sinks.first().map(|s| s.device_id.clone());
            ctx.data_mut(|d| {
                d.insert_temp(
                    topo_id(),
                    TopoCache {
                        live: live.clone(),
                        active: active.clone(),
                        layers: tab.canvas.layers.clone(),
                        params_fp: fp,
                        dev: dev.clone(),
                        chips: chips.clone(),
                        widget: widget.clone(),
                        lean: lean.clone(),
                        total,
                        out_dev: out_dev.clone(),
                    },
                )
            });
            (chips, widget, lean, total, out_dev)
        }
    };
    // Each frame's lighting: every pin of a section's own chord active, the
    // analog ones past that mapping's gate, on the curve that shapes them.
    for c in chips.iter_mut() {
        for sec in c.secs.iter_mut() {
            sec.fired = sec_lit(sec, signals, &dev);
        }
        c.fired = c.secs.iter().any(|s| s.fired);
    }
    // The live value the widget's dot rides, off the 3DOF's own outputs.
    let raw = dof.as_ref().and_then(|(ds, di, _)| {
        ds.get_node(*di)
            .and_then(|n| n.extra.last_out.get(1))
            .and_then(|s| s.as_ref())
            .and_then(|s| match s {
                Signal::Float(f) => Some(f.abs()),
                Signal::Vec2(v) => Some(v.length()),
                _ => None,
            })
    })
    // A native gyro has no module publishing its rate: the pad's own gyro
    // pins are the live value, and the header lights off them. A vector gyro
    // pin (a Steam Controller's `gyro`) measures as its length.
    .or_else(|| {
        let mag = |s: &Signal| match s {
            Signal::Vec2(v) => v.length(),
            other => other.as_float().abs(),
        };
        let g = ["gyro", "gyro_2d", "gyro_x", "gyro_y", "gyro_z"]
            .iter()
            .filter_map(|p| signals.get(&(dev.clone(), p.to_string())).map(mag))
            .fold(0.0f32, f32::max);
        (g > 0.0).then_some(g)
    });
    let wgh = widget
        .as_ref()
        .map(|(rows, curves, _)| {
            let list = rows.iter().filter(|r| !r.pin).count().min(10) as f32;
            let ln = lean.len().min(10) as f32;
            // The card hugs its content: 10 pad, 30 header, 8, the rows, a
            // 10 bottom pad (the curve, when it has one, keeps its own 14 to
            // the plate's edge) - the same even inset the preview pane takes
            // down the left, so neither side of the card trails dead space.
            (58.0 + list.max(ln) * (LINE_H + 2.0) + if curves.is_empty() { 0.0 } else { 62.0 })
                .clamp(150.0, 560.0)
        })
        .unwrap_or(210.0);

    let traced: Vec<(String, [f32; 2])> = bus
        .map(|src| controller3d_physical_devices(snarl, src, None))
        .unwrap_or_default();
    let (devs, deadzone) = controller3d_devices_and_deadzone(traced);
    let devs: Vec<String> = if devs.is_empty() { vec![dev.clone()] } else { devs };

    // The model, the body's way: the node's override when it set one, else the
    // devices behind the bus. An unnamed pad (an adapter, a generic SDL pad)
    // is drawn on the Steam Controller: the model with a part for every input
    // such a pad publishes, so no chip is left without something to point at.
    let noted = model::noted_model(&dev);
    let override_name = viewer
        .and_then(|v| snarl.get_node(v))
        .and_then(|n| n.params.get("model"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let want = if !override_name.is_empty() && override_name != "auto" {
        override_name
    } else if noted.is_none()
        && model::available_models().iter().any(|m| m == "Steam Controller")
    {
        "Steam Controller".to_string()
    } else {
        model::model_for_devices(&devs).unwrap_or_else(model::default_model)
    };
    let resolved = model::load_model_cached(&want)
        .map(|m| m.name.clone())
        .unwrap_or_else(model::default_model);
    let loaded = model::load_model_cached(&resolved);

    let remapped = chips.len();
    let builder = screen_builder(ctx, "FlexInput — Mappings");
    let id = ViewportId::from_hash_of("fxi_mappings");
    let dev2 = dev.clone();

    ctx.show_viewport_immediate(id, builder, |vctx, _class| {
        let _ = crate::monitors::keep_overlay_on_monitor(vctx);

        let s = Skins::of(vctx);
        // The app's style (its accent especially) is set on the main context;
        // a fresh viewport context starts from the theme default, and a preview
        // lit in a darker blue than the user's accent is a preview that
        // disagrees with the canvas.
        vctx.set_style(ctx.style());
        let scr = vctx.content_rect();
        let mut plate = plate_rect(scr);
        // The plate yields its room to the grown gyro widget at the foot.
        let limit = scr.max.y - GAP - wgh;
        if plate.max.y > limit {
            let over = plate.max.y - limit;
            let d = (plate.width() - over).max(160.0);
            plate = Rect::from_center_size(plate.center() - Vec2::new(0.0, over * 0.5), Vec2::splat(d));
        }

        // Interactive over the model only: the rest of the screen stays
        // click-through, so the game keeps the mouse - and the interactive
        // square hugs the model, not the whole plate: presses near the
        // plate's edge, over the game, pass through. The header's width
        // answers its caption, so the hit-test reads the rect the paint pass
        // recorded last frame (the bar is static UI; a frame's lag is
        // invisible) and falls back to the stock width until then.
        let hit = Rect::from_center_size(
            plate.center(),
            Vec2::splat(plate.width().min(plate.height()) * 0.62),
        );
        // The chips are the third interactive region: a click jumps the editor
        // to the mapping. Their rects move with the model, so the hit-test
        // reads what the paint pass recorded last frame - one frame of lag on
        // a preview that repaints continuously.
        let chip_prev: Vec<[f32; 4]> = vctx.data(|d| d.get_temp(chips_rects_id())).unwrap_or_default();
        let chip_rects: Vec<Rect> = chip_prev
            .iter()
            .map(|r| Rect::from_min_size(Pos2::new(r[0], r[1]), Vec2::new(r[2], r[3])))
            .collect();
        // The gyro widget plate is clickable too (its rows, glyphs and curve
        // thumb jump the editor), so it joins the interactive regions - read
        // from what the paint pass recorded last frame, like the chips.
        let widget_prev: Vec<[f32; 4]> = vctx.data(|d| d.get_temp(widget_rects_id())).unwrap_or_default();
        let widget_rects: Vec<Rect> = widget_prev
            .iter()
            .map(|r| Rect::from_min_size(Pos2::new(r[0], r[1]), Vec2::new(r[2], r[3])))
            .collect();
        #[cfg(target_os = "linux")]
        {
            let bar_prev: Option<[f32; 4]> = vctx.data(|d| d.get_temp(bar_id()));
            let bar_r = bar_prev
                .map(|b| Rect::from_min_size(Pos2::new(b[0], b[1]), Vec2::new(b[2], b[3])))
                .unwrap_or_else(|| header_bar(vctx.content_rect()));
            let mut rects = vec![hit, bar_r];
            rects.extend(chip_rects.iter().copied());
            rects.extend(widget_rects.iter().copied());
            overlay::set_input_rects(vctx, Some(rects));
        }
        #[cfg(not(target_os = "linux"))]
        {
            let bar_prev: Option<[f32; 4]> = vctx.data(|d| d.get_temp(bar_id()));
            let bar_prev = bar_prev
                .map(|b| Rect::from_min_size(Pos2::new(b[0], b[1]), Vec2::new(b[2], b[3])));
            let interactive = match overlay::os_cursor_in_points(vctx) {
                // Can't read the cursor: stay click-through. A preview that
                // ate the game's mouse is worse than one you cannot turn.
                None => false,
                Some(c) => {
                    hit.expand(4.0).contains(c)
                        || bar_prev.is_some_and(|b| b.expand(3.0).contains(c))
                        || chip_rects.iter().any(|r| r.expand(2.0).contains(c))
                        || widget_rects.iter().any(|r| r.expand(2.0).contains(c))
                }
            };
            let applied: Option<bool> = vctx.data(|d| d.get_temp(passthrough_id()));
            if applied != Some(!interactive) {
                vctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(!interactive));
                if interactive {
                    vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                vctx.data_mut(|d| d.insert_temp(passthrough_id(), !interactive));
            }
        }

        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(vctx, |ui| {
                let screen = ui.max_rect();
                // `Painter` borrows the `Ui`; the renderer takes it mutably, so
                // paint through clones (a painter is an `Arc`'d context handle).
                let p = ui.painter().clone();

                paint_wash(&p, screen);

                // The header: a pad picker (several pads in one patch: the
                // view follows the hand, the dropdown overrules it) and the
                // status line. The second interactive region of the overlay.
                // The bar's width answers the caption's: the picker takes
                // 210 + gutters, the caption its galley's width, and the
                // plate squares up to what it has to say - never the other
                // way round, with the words running over the edge.
                let mode = if pose.is_some() { "gyro" } else { "drag to turn" };
                let g = p.layout_no_wrap(
                    format!("{remapped} of {total} inputs remapped  ·  {mode}  ·  Esc to close"),
                    FontId::proportional(CAPTION_FONT),
                    s.text,
                );
                let bar_w = (236.0 + g.size().x + 14.0).min(screen.width() - 24.0);
                let bar = Rect::from_center_size(
                    Pos2::new(screen.center().x, screen.min.y + GAP + 17.0),
                    Vec2::new(bar_w.max(240.0), 34.0),
                );
                s.plate(&p, bar, 8.0, s.edge);
                vctx.data_mut(|d| {
                    d.insert_temp(bar_id(), [bar.min.x, bar.min.y, bar.width(), bar.height()])
                });
                let mut cur = dev2.clone();
                let mut picked: Option<String> = None;
                {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(
                                bar.min + Vec2::new(8.0, 6.0),
                                Vec2::new(210.0, 22.0),
                            ))
                            .id_salt("fxi_pad_bar"),
                    );
                    let label = names.get(&cur).cloned().unwrap_or_else(|| cur.clone());
                    egui::ComboBox::from_id_salt("fxi_pad_combo")
                        .width(210.0)
                        .selected_text(truncate(&label, 24))
                        .show_ui(&mut child, |ui| {
                            for d in &cands {
                                let n = names.get(d).cloned().unwrap_or_else(|| d.clone());
                                if ui
                                    .selectable_value(&mut cur, d.clone(), truncate(&n, 32))
                                    .changed()
                                {
                                    picked = Some(d.clone());
                                }
                            }
                        });
                }
                if let Some(pd) = picked {
                    ctx.data_mut(|d| d.insert_temp(sel_id(), pd));
                    ctx.request_repaint();
                }

                // The drag orbits the pad about the camera's axes: horizontal
                // yaws it about the screen's vertical - the camera revolves
                // round the pad, pulling its BACK side into view as the hand
                // moves, not a roll of the screen plane - and vertical tips it
                // about the camera's right, over the top and under, unbounded
                // where a camera orbit would die at ±90°. Double-click puts
                // it back.
                let resp = ui.interact(
                    hit,
                    str_id("fxi_mappings_drag", &dev2),
                    Sense::click_and_drag(),
                );
                let mut orb = vctx
                    .data(|d| d.get_temp::<[f32; 2]>(orbit_id(&dev2)))
                    .unwrap_or([0.0, 0.0]);
                if resp.dragged() {
                    let dd = resp.drag_delta();
                    orb[0] += dd.x * 0.01;
                    orb[1] += dd.y * 0.01;
                }
                if resp.double_clicked() {
                    orb = [0.0, 0.0];
                }
                vctx.data_mut(|d| d.insert_temp(orbit_id(&dev2), orb));
                if resp.hovered() {
                    resp.on_hover_cursor(CursorIcon::Grab);
                }

                // The 3D body's own recipe, on the pad's viewer node when the
                // patch has one: style, scheme, live values with the pad's
                // glow, gamma, calibration, x-ray and look (its materials, its
                // marks), and the pose under the drag.
                let node = viewer.unwrap_or(NodeId(usize::MAX));
                let accent = c3d_body_accent(snarl, node);
                let (bg, outline, outline_w, accent) = controller3d_style(None, accent);
                let (scheme, alpha, pitch) = controller3d_scheme(snarl, node, &resolved);
                // The camera stays where the viewer's param puts it; the drag
                // is the model's, about the camera's axes (see above). The
                // camera's up is the model's Y axis and its right the X,
                // whatever the gyro pose, so the yaw reveals the back side.
                let cam_pitch = pitch;
                let spin =
                    Quat::from_rotation_y(orb[0]) * Quat::from_rotation_x(-orb[1]);
                let orient = match pose {
                    // The gyro's pose - already in view basis - orbited by
                    // the drag.
                    Some(q) => spin * q,
                    None => spin * Quat::from_rotation_x(pitch),
                };

                let tailoff = snarl
                    .get_node(node)
                    .and_then(|n| n.params.get("highlight_tailoff"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.25) as f32;
                let accent_rgb = [
                    accent[0] as f32 / 255.0,
                    accent[1] as f32 / 255.0,
                    accent[2] as f32 / 255.0,
                ];
                let cals = pad_cals_now(vctx);
                let mut l = controller3d_live(
                    signals,
                    &devs,
                    vctx,
                    node.0,
                    tailoff,
                    accent_rgb,
                    deadzone,
                    c3d_capacitive_glow(snarl, node),
                    c3d_trigger_gamma(snarl, node),
                    c3d_calibrated(snarl, node),
                    &cals,
                );
                l.highlight_alpha = accent[3] as f32 / 255.0;
                l.offset = c3d_motion_offset(
                    vctx,
                    node.0 as u64,
                    signals,
                    devs.first().map(String::as_str),
                    pose,
                    c3d_motion_amount(snarl, node),
                );
                l.xray_visible = c3d_xray_visible(snarl, node);
                l.xray_style = c3d_xray_style(snarl, node);
                l.xray_colors = c3d_xray_colors(snarl, node);
                l.xray_colors_on_visible = c3d_xray_colors_visible(snarl, node);
                l.xray_opacity = c3d_xray_opacity(snarl, node);
                c3d_apply_look(&mut l, snarl, node, &resolved);
                // The motion cue's linear shift, in hand before `l` moves into
                // the renderer: the anchors and their leader lines slide with
                // the model, not only turn with it.
                let motion_off = l.offset;
                // A preview always shows the pad's own marks: with a viewer
                // node in the patch, its `glyphs` switch says (mirrored above
                // by `c3d_apply_look`); without one, print them.
                if viewer.is_none() {
                    for f in l.finish.iter_mut() {
                        f.marks = true;
                    }
                }
                l.fx_time = c3d_fx_time(vctx);
                // A faint glowing CONTOUR: the model's offscreen silhouette
                // spread a few pixels past its own edge in white, composited
                // behind the model, so the pad reads against a bright game too.
                l.contour_glow = 0.4;

                // A distinct instance id from any canvas viewer (GPU callback
                // resources are shared by every callback in a frame).
                render_controller3d_core(
                    ui,
                    hash_id(&dev2),
                    plate,
                    &resolved,
                    orient,
                    bg,
                    outline,
                    outline_w,
                    scheme,
                    alpha,
                    cam_pitch,
                    l,
                    1.0,
                );

                // The chips: anchored through the same camera the renderer
                // uses, laid out by anchor, then painted - lines under, the
                // gyro widget over the lines that cross it, panels over all.
                // Each frame, the card dots ride the calibrated input the card
                // itself reads (the card graph's own rule), over every device
                // behind the bus.
                let cals = pad_cals_now(vctx);
                for c in chips.iter_mut() {
                    for sec in c.secs.iter_mut() {
                        sec.live =
                            crate::canvas::viewer::live_analog_in_mag(signals, &devs, &sec.ins, &cals);
                    }
                }
                if let Some(m) = loaded.as_ref() {
                    let proj =
                        Proj::new(m.center, m.radius, orient, motion_off, cam_pitch, plate.size(), plate.min);
                    for c in chips.iter_mut() {
                        let part = part_for_pin(&m.parts, &c.pin);
                        c.anchor = part.and_then(|part| proj.project(part.centroid));
                        c.hidden = part
                            .map(|part| !proj.facing(orient * part.avg_normal))
                            .unwrap_or(false);
                    }
                }
                let (lft, rgt) = columns(screen);
                layout_chips(&mut chips, lft, rgt, plate.center().x, &dev2, vctx);
                let rects: Vec<[f32; 4]> = chips
                    .iter()
                    .filter(|c| c.rect.is_positive())
                    .map(|c| [c.rect.min.x, c.rect.min.y, c.rect.width(), c.rect.height()])
                    .collect();
                vctx.data_mut(|d| d.insert_temp(chips_rects_id(), rects));
                for c in &chips {
                    paint_line(&p, c, &s);
                }
                // The gyro readout, at the foot of the screen where it cannot
                // obscure the model: the 3DOF module's own orientation view -
                // the preview its body draws, on the pad the module traces
                // through its sub-patch inlet (the parent chain, so the model
                // and icon are that pad's, not the first one on disk) - and
                // beside it a header saying [gyro] -> [output icons] (the
                // mouse, the pads it passes through to, comma-separated), the
                // gyro's space and the sensitivity the hand set, pass-throughs
                // named by their device's own icon, and a divided column of
                // lean mappings when the patch has any. The response curve
                // under the list rides the module's authored scale and its
                // live input, and halves its width beside the lean column.
                // Lines that cross the widget pass behind its plate.
                let skin = skin_from_device_id(&dev2);
                // Pad outputs are drawn in the glyphs of the device they land
                // on: a bus arriving at a virtual DS4 reads as Cross, not as
                // the string "btn_south".
                let out_skin = out_dev
                    .as_deref()
                    .map(skin_from_device_id)
                    .unwrap_or(skin);
                // The widget plate's clickable bindings: each row, header glyph, lean
                // line and curve thumb paints a rect; a click jumps the editor to the
                // module (or card) that implements what the line names.
                let mut widget_hits: Vec<(Rect, JumpRef)> = Vec::new();
                if let Some((rows, tcurves, stick)) = widget.as_ref() {
                    let gh = wgh;
                    let gw = 720.0f32.min(screen.width() - 24.0);
                    let gr = Rect::from_center_size(
                        Pos2::new(screen.center().x, screen.max.y - GAP - gh * 0.5),
                        Vec2::new(gw, gh),
                    );
                    s.plate(&p, gr, 14.0, s.edge);
                    // The sphere (or a rotation's deflection circle) takes the
                    // left pane when the widget has a module to read it from.
                    // A native gyro with only an RWS on its bus has no aim to
                    // preview: the rows stand alone, filling the card.
                    let cx = match dof.as_ref() {
                        None => gr.min.x + 16.0,
                        Some((ds, di, pops)) => {
                            let pv = Rect::from_min_size(
                                gr.min + Vec2::new(10.0, 10.0),
                                Vec2::new((gw * 0.42).min(300.0), gh - 20.0),
                            );
                            let is_jsm =
                                ds.get_node(*di).is_some_and(|n| n.module_id == "module.jsm");
                            with_glow_parents(pops, 0, None, |par| {
                        let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(pv), |ui| {
                            // The gyro turning a stick is a deflection, not an
                            // orientation: the module's own circle — thumb's
                            // stick, the gyro's stick, the arc between — is the
                            // picture that answers the hand, so it takes the
                            // sphere's place. Its settings ride the rows.
                            if let Some((dz, outer)) = *stick {
                                if let Some(n) = ds.get_node(*di) {
                                    // The JSM publishes its rotation circle's live
                                    // values on trailing outputs (past its pins);
                                    // the module's are its outputs from 0.
                                    let base = if n.module_id == "module.stick_rotation" {
                                        0
                                    } else {
                                        flexinput_engine::eval::jsm_rotation_out(n.outputs.len())
                                    };
                                    crate::canvas::viewer::paint_stick_rotation(
                                        ui,
                                        pv.size(),
                                        &n.extra.last_out,
                                        base,
                                        dz,
                                        outer,
                                    );
                                }
                            } else if is_jsm {
                                crate::canvas::viewer::jsm_gyro_preview_pinned(*di, ui, ds, pv.size(), par);
                            } else {
                                render_gyro_preview_pinned(*di, ui, ds, pv.size(), par, None);
                            }
                        });
                            });
                            pv.max.x + 18.0
                        }
                    };
                    // The header: the gyro's own icon, an arrow, and every
                    // output the gyro reaches as an icon, comma-separated.
                    let hy = gr.min.y + 10.0;
                    let isz = 30.0;
                    // The gyro's icon lights while the gyro is the one turning
                    // - a still pad reads a quiet header, as the chips read
                    // quiet inputs.
                    let lit = raw.is_some_and(|r| r > 0.05);
                    let hcol = if lit { s.accent } else { s.text };
                    let mut hx = cx;
                    paint_svg(&p, vctx, GYRO_SVG, Pos2::new(hx, hy + (LINE_H - isz) * 0.5), isz, hcol);
                    hx += isz + 6.0;
                    let ar = p.layout_no_wrap("→".to_string(), FontId::proportional(OUT_FONT), hcol);
                    // Same 7 px clear of both sides as the chips' arrows: the
                    // icon's edge is 6 px back from hx, so centre the glyph a
                    // half-galley + 1 px forward, and the run-on of 8 leaves 7.
                    p.galley(
                        Pos2::new(hx + 1.0 + ar.size().x * 0.5, hy + LINE_H * 0.5) - ar.size() * 0.5,
                        ar.clone(),
                        hcol,
                    );
                    hx += ar.size().x + 8.0;
                    for (k, o) in rows.iter().filter(|r| r.pin || r.dev.is_some()).take(5).enumerate() {
                        if k > 0 {
                            let cm = p.layout_no_wrap(",".to_string(), FontId::proportional(OUT_FONT), s.weak);
                            p.galley(Pos2::new(hx, hy + LINE_H * 0.5) - cm.size() * 0.5, cm.clone(), s.weak);
                            hx += cm.size().x + 6.0;
                        }
                        // The header glyph is a binding the module drives:
                        // clickable, like the rows below.
                        if let Some(jr) = o.jump.clone() {
                            widget_hits.push((
                                Rect::from_min_size(Pos2::new(hx, hy), Vec2::new(isz, isz)),
                                jr,
                            ));
                        }
                        if o.pin {
                            hx += paint_chord_chip_tinted(
                                &p,
                                vctx,
                                Pos2::new(hx, hy + (LINE_H - isz) * 0.5),
                                isz,
                                crate::canvas::remapper_icons::bus_glyph_pin(&o.text),
                                out_skin,
                                hcol,
                            ) + 4.0;
                        } else if let Some(id) = &o.dev {
                            if let Some(svg) = dev_svg(id) {
                                paint_svg(&p, vctx, svg, Pos2::new(hx, hy + (LINE_H - isz) * 0.5), isz, hcol);
                            }
                            hx += isz + 4.0;
                        }
                    }
                    // The list: the gyro's space and the RWS output; each
                    // pass-through row ends with the device's own icon, each
                    // Macro row with the port's.
                    // The row band's right edge: where the lean divider starts,
                    // so a row never covers the lean column beside it.
                    let row_right = if lean.is_empty() {
                        gr.max.x - 12.0
                    } else {
                        (gr.max.x - 176.0).max(cx + 220.0)
                    };
                    let mut ry = hy + isz + 8.0;
                    for o in rows.iter().filter(|r| !r.pin).take(10) {
                        if let Some(jr) = o.jump.clone() {
                            widget_hits.push((
                                Rect::from_min_size(
                                    Pos2::new(cx, ry),
                                    Vec2::new(row_right - cx, LINE_H),
                                ),
                                jr,
                            ));
                        }
                        let g = p.layout_no_wrap(
                            truncate(&o.text, 40),
                            FontId::proportional(OUT_FONT),
                            o.color.unwrap_or(s.text),
                        );
                        let tw = g.size().x;
                        p.galley(Pos2::new(cx, ry + LINE_H * 0.5) - g.size() * 0.5 * Vec2::Y, g, o.color.unwrap_or(s.text));
                        let mut ix = cx + tw + 8.0;
                        if let Some(id) = &o.dev {
                            if let Some(svg) = dev_svg(id) {
                                paint_svg(&p, vctx, svg, Pos2::new(ix, ry + (LINE_H - 18.0) * 0.5), 18.0, s.text);
                                ix += 26.0;
                            }
                        }
                        if let Some((key, svg)) = &o.icon {
                            if !key.is_empty() || !svg.is_empty() {
                                if let Some(tex) =
                                    crate::macro_icons::macro_port_icon_texture(vctx, key, svg, 18.0)
                                {
                                    p.image(
                                        tex.id(),
                                        Rect::from_min_size(
                                            Pos2::new(ix, ry + (LINE_H - 18.0) * 0.5),
                                            Vec2::splat(18.0),
                                        ),
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        s.text,
                                    );
                                }
                            }
                        }
                        ry += LINE_H + 2.0;
                    }
                    // The lean column, divided off when the patch has lean
                    // mappings; the curve gives up its width beside it.
                    let lean_on = !lean.is_empty();
                    let col_right =
                        if lean_on { (gr.max.x - 176.0).max(cx + 220.0) } else { gr.max.x - 12.0 };
                    if lean_on {
                        let lx = col_right + 16.0;
                        p.line_segment(
                            [Pos2::new(col_right, gr.min.y + 10.0), Pos2::new(col_right, gr.max.y - 10.0)],
                            Stroke::new(1.0_f32, s.edge),
                        );
                        p.text(
                            Pos2::new(lx, gr.min.y + 14.0),
                            Align2::LEFT_TOP,
                            "Lean",
                            FontId::proportional(TAG_FONT),
                            s.weak,
                        );
                        let mut ly = gr.min.y + 40.0;
                        for lr in lean.iter().take(10) {
                            if let Some(jr) = lr.outs.first().and_then(|o| o.jump.clone()) {
                                widget_hits.push((
                                    Rect::from_min_size(
                                        Pos2::new(lx, ly),
                                        Vec2::new(gr.max.x - 12.0 - lx, LINE_H),
                                    ),
                                    jr,
                                ));
                            }
                            let g = p.layout_no_wrap(
                                format!("lean {}", lr.dir),
                                FontId::proportional(OUT_FONT),
                                s.text,
                            );
                            let tw = g.size().x;
                            p.galley(Pos2::new(lx, ly + LINE_H * 0.5) - g.size() * 0.5 * Vec2::Y, g, s.text);
                            let mut gx = lx + tw + 8.0;
                            for gl in lr.outs.iter().take(4) {
                                gx += paint_chord_chip_tinted(
                                    &p,
                                    vctx,
                                    Pos2::new(gx, ly + (LINE_H - 18.0) * 0.5),
                                    18.0,
                                    crate::canvas::remapper_icons::bus_glyph_pin(&gl.text),
                                    out_skin,
                                    s.text,
                                )
                                    + 4.0;
                            }
                            ly += LINE_H + 2.0;
                        }
                    }
                    // One curve, not a row of them: the X and Y branches of a
                    // gyro bus usually carry the same shape twice, and the
                    // answer the hand needs is the one a layer bends.
                    let one = tcurves
                        .iter()
                        .find(|t| {
                            crate::layers::curve_tint_path(ctx, &t.path, &t.pts, &t.biases).is_some()
                        })
                        .or_else(|| tcurves.first());
                    if let Some(th) = one {
                        let w = (col_right - cx - 12.0).clamp(140.0, 340.0);
                        let r = Rect::from_min_size(Pos2::new(cx, gr.max.y - 64.0), Vec2::new(w, 50.0));
                        widget_hits.push((
                            r,
                            JumpRef {
                                path: th.path.clone(),
                                scope: "",
                                cid: None,
                                // The click asks for the CURVE: the flag lets
                                // an Easy landing rank the graph element above
                                // the module's other pinned rows.
                                curve: true,
                            },
                        ));
                        paint_curve(&p, ctx, snarl, r, th, raw, "gyro_out");
                    }
                    // The plate is interactive: hand the passthrough gate the
                    // card's rect (its rows, glyphs and thumb all live inside),
                    // as the chips hand over theirs.
                    vctx.data_mut(|d| {
                        d.insert_temp(
                            widget_rects_id(),
                            vec![[gr.min.x, gr.min.y, gr.width(), gr.height()]],
                        )
                    });
                } else {
                    vctx.data_mut(|d| d.insert_temp(widget_rects_id(), Vec::<[f32; 4]>::new()));
                }
                for c in &chips {
                    let live = pin_mag(signals, &dev2, &c.pin);
                    paint_chip(vctx, &p, c, ChipSkins { pad: skin, out: out_skin, tint: ctx }, &s, live, snarl);
                }
                // The chips are clickable: a click closes the preview and asks
                // the main window to open the editor where the mapping lives -
                // the screen Layout where the module is pinned there, the
                // canvas (sub-patch editors included) otherwise.
                let mut jump: Option<JumpRequest> = None;
                for c in chips.iter() {
                    if c.rect.is_positive() {
                        let resp = ui.interact(c.rect, str_id("fxi_mappings_chip", &c.pin), Sense::click());
                        let clicked = resp.clicked();
                        // Read before resp moves into the hover builders.
                        let at = resp.interact_pointer_pos();
                        if resp.hovered() {
                            resp.on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Open this mapping in the editor");
                        } else {
                            drop(resp);
                        }
                        if clicked {
                            // The section under the click, not always the first:
                            // a trigger chip stacks its mappings, and each
                            // section carries the address of ITS card.
                            let at = at.unwrap_or(c.rect.center());
                            let hit = sec_hit(c, at);
                            let sec = hit
                                .and_then(|(i, _)| c.secs.get(i))
                                .or_else(|| c.secs.first());
                            // A click on the curve thumb opens the curve: the
                            // card's entry curve rings that card's response-
                            // curve section; a wire curve module's thumb lands
                            // on the module.
                            if let Some((_, true)) = hit {
                                if let Some(sec) = sec {
                                    if let Some(th) = sec.curve.as_ref() {
                                        jump = Some(JumpRequest {
                                            path: th.path.clone(),
                                            scope: if th.card_cid.is_some() { sec.list } else { "" },
                                            cid: th.card_cid.clone(),
                                            dest: None,
                                            // The click asks for the curve,
                                            // whether it rides a card section
                                            // or a wire module: the flag lets
                                            // both landings ring the graph.
                                            curve: true,
                                        });
                                    }
                                }
                            }
                            if jump.is_none() {
                            if let Some(s) = sec {
                                // Only real card lists publish card rects;
                                // other shapers ring the module/item.
                                let scope = match s.list {
                                    "mappings" | "zone_maps" | "lean_left" | "lean_right" => s.list,
                                    _ => "",
                                };
                                // The digital-triggers bridge names no card -
                                // it is a source-level setting - so it carries
                                // the analog pin it drives, and the Easy layout
                                // rings the card that runs that pin.
                                let dest = (s.list == "digital_triggers")
                                    .then(|| {
                                        s.lines.iter().find(|l| l.pin).map(|l| l.text.clone())
                                    })
                                    .flatten();
                                jump = Some(JumpRequest {
                                    path: s.path.clone(),
                                    scope,
                                    cid: s.cid.clone(),
                                    dest,
                                    curve: false,
                                });
                            }
                            }
                        }
                    }
                }
                // The gyro widget's bindings: every row, glyph, lean line and
                // curve thumb the plate painted carries the address of the
                // module (or card) that implements it.
                for (i, (r, jr)) in widget_hits.iter().enumerate() {
                    if !r.is_positive() {
                        continue;
                    }
                    let resp = ui.interact(*r, str_id("fxi_widget_hit", &i.to_string()), Sense::click());
                    let clicked = resp.clicked();
                    if resp.hovered() {
                        resp.on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Open this binding in the editor");
                    } else {
                        drop(resp);
                    }
                    if clicked && jump.is_none() {
                        jump = Some(JumpRequest::from(jr.clone()));
                    }
                }
                if let Some(j) = jump {
                    ctx.data_mut(|d| d.insert_temp(
                        jump_id(),
                        (tab_idx, j.path, j.scope, j.cid, j.dest, j.curve),
                    ));
                    set_overlay_visible(ctx, false);
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                }

                p.galley(Pos2::new(bar.min.x + 236.0, bar.center().y) - g.size() * 0.5 * Vec2::Y, g, s.text);
            });

        if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            set_overlay_visible(vctx, false);
        }
    });

    ctx.request_repaint_after(Duration::from_secs_f32(1.0 / fps.max(5) as f32));
}

/// A stable per-view instance id for the GPU callback (shared type-map: two
/// viewers with the same id overwrite each other's buffers).
fn hash_id(dev: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dev.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1920.0, 1080.0))
    }

    fn chip(pin: &str, outs: usize, fired: bool) -> Chip {
        Chip {
            pin: pin.to_string(),
            fired,
            secs: vec![Sec {
                pins: vec![pin.to_string()],
                ins: vec![pin.to_string()],
                digital: false,
                lines: (0..outs)
                    .map(|i| OutLine { text: format!("out{i}"), color: None, pin: true, dev: None, icon: None , jump: None})
                    .collect(),
                curve: None,
                thr: None,
                live: None,
                path: vec![0],
                list: "mappings",
                cid: None,
                fired,
            }],
            anchor: None,
            rect: Rect::NOTHING,
            side: 0,
            rank: 0,
            hidden: false,
        }
    }

    /// A trigger chip stacks its mappings: RT's mouse click above RT's layer
    /// activation. The click jumps from the section under the pointer - the
    /// row touched - not always the top one.
    #[test]
    fn a_chip_click_lands_on_the_section_under_the_pointer() {
        let mut c = chip("right_trigger", 1, false);
        c.secs[0].cid = Some("mouse_click".to_string());
        c.secs.push(Sec {
            pins: vec!["right_trigger".to_string()],
            ins: vec!["right_trigger_digital".to_string()],
            digital: true,
            lines: vec![OutLine {
                text: "layer:aim".to_string(),
                color: None,
                pin: false,
                dev: None,
                icon: None,
            jump: None}],
            curve: None,
            thr: None,
            live: None,
            path: vec![3],
            list: "mappings",
            cid: Some("layer_hold".to_string()),
            fired: false,
        });
        c.rect = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(240.0, c.height()));
        let h0 = sec_h(&c.secs[0]);
        let mid0 = Pos2::new(200.0, c.rect.min.y + 6.0 + h0 * 0.5);
        assert_eq!(sec_hit(&c, mid0), Some((0, false)), "the first mapping's band");
        // Past the divider (6.0) lies the second section's band.
        let mid1 =
            Pos2::new(200.0, c.rect.min.y + 6.0 + h0 + 6.0 + sec_h(&c.secs[1]) * 0.5);
        assert_eq!(sec_hit(&c, mid1), Some((1, false)), "the layer activation under the click");
        assert_eq!(sec_hit(&c, Pos2::new(10.0, 10.0)), None, "outside the plate hits nothing");
    }

    #[test]
    fn the_plate_is_a_square_between_the_columns() {
        let plate = plate_rect(screen());
        let (l, r) = columns(screen());
        assert!(plate.width() > 100.0);
        assert!((plate.width() - plate.height()).abs() < 0.01);
        // No column overlaps the plate, and neither reaches the screen edge.
        assert!(r.min.x >= plate.max.x - 0.01);
        assert!(l.max.x <= plate.min.x + 0.01);
        assert!(l.min.x > screen().min.x && r.max.x < screen().max.x);
    }

    #[test]
    fn chips_split_between_the_columns_and_overflow_is_dropped() {
        let (l, r) = columns(screen());
        let ctx = egui::Context::default();
        let mut chips: Vec<Chip> = (0..80).map(|i| chip(&format!("pin{i}"), 1, false)).collect();
        layout_chips(&mut chips, l, r, 960.0, "dev", &ctx);
        let placed = chips.iter().filter(|c| c.rect.is_positive()).count();
        assert!(placed > 0 && placed < chips.len(), "{placed} of {}", chips.len());
        for c in chips.iter().filter(|c| c.rect.is_positive()) {
            let col = if c.side == 0 { l } else { r };
            assert!(c.rect.width() <= col.width() + 0.01);
            assert!(c.rect.max.y <= col.max.y + 0.01);
        }
    }

    /// ⭐ The complaint this answers: lines that pointed "generally to the
    /// right" and crossed. The side follows the part as the pad is turned, and
    /// within a column the chips stack in anchor order - top part feeds the top
    /// chip - so the leader lines cannot cross.
    #[test]
    fn chips_join_the_side_their_part_faces_and_stack_in_anchor_order() {
        let (l, r) = columns(screen());
        let mut chips = vec![chip("lo", 1, false), chip("hi", 1, false), chip("left", 1, false)];
        chips[0].anchor = Some(Pos2::new(1400.0, 900.0));
        chips[1].anchor = Some(Pos2::new(1300.0, 100.0));
        chips[2].anchor = Some(Pos2::new(500.0, 500.0));
        let ctx = egui::Context::default();
        layout_chips(&mut chips, l, r, 960.0, "dev", &ctx);
        assert_eq!(chips[2].side, 0, "the part on the left feeds the left column");
        assert_eq!(chips[0].side, 1);
        assert_eq!(chips[1].side, 1);
        assert!(chips[0].rect.is_positive() && chips[1].rect.is_positive());
        assert!(
            chips[1].rect.min.y < chips[0].rect.min.y,
            "top part feeds the top chip"
        );
        assert!(chips[2].rect.max.x <= l.max.x + 0.01);
        assert!(chips[0].rect.min.x >= r.min.x - 0.01);
    }

    #[test]
    fn a_taller_chip_needs_more_room_than_a_shorter_one() {
        let short = chip("a", 1, false).height();
        let tall = chip("a", 3, false).height();
        assert!(tall > short);
    }

    fn node(
        module_id: &str,
        auto_in: bool,
        auto_out: bool,
        params: serde_json::Value,
    ) -> NodeData {
        let pin = |name: &str| {
            flexinput_core::PinDescriptor::new(name, flexinput_core::SignalType::AutoMap)
        };
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: "test".to_string(),
            inputs: auto_in.then(|| pin("in")).into_iter().collect(),
            outputs: auto_out.then(|| pin("out")).into_iter().collect(),
            params: params
                .as_object()
                .expect("an object of params")
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    /// ⭐ The user's case for the gyro: the 3DOF sits on the pad's bus INSIDE a
    /// sub-patch. The shared trace helper returns a node id from the snarl it
    /// found the module in, and ids are per-slab, so reading the pose out of
    /// the top canvas answers with an unrelated node - a Sininput-shaped patch
    /// (mappings and gyro inside one sub-patch) rotates nothing. The pose has
    /// to be read in the snarl that owns the module.
    #[test]
    fn a_gyro_inside_a_sub_patch_poses_the_model() {
        use flexinput_core::SubPatchPin;
        let dev = "gilrs:test:0";
        let at = Pos2::ZERO;
        let q = Quat::from_rotation_z(0.7);

        // Inner: inlet → 3DOF (publishing a pose on output 5) → outlet.
        let mut inner = Snarl::<NodeData>::new();
        let inlet = inner.insert_node(at, node("subpatch.inlet", false, true, serde_json::json!({ "pin_index": 0 })));
        let mut dof = node("processing.gyro_3dof", true, true, serde_json::json!({}));
        dof.extra.last_out = vec![None; 6];
        dof.extra.last_out[5] = Some(Signal::Vec4(q.to_array().into()));
        let dof = inner.insert_node(at, dof);
        let outlet = inner.insert_node(at, node("subpatch.outlet", true, false, serde_json::json!({ "pin_index": 0 })));
        inner.connect(OutPinId { node: inlet, output: 0 }, InPinId { node: dof, input: 0 });
        inner.connect(OutPinId { node: dof, output: 0 }, InPinId { node: outlet, input: 0 });

        // Top: the pad's source feeds the sub-patch.
        let mut s = Snarl::<NodeData>::new();
        let source = s.insert_node(
            at,
            node("device.source", false, true, serde_json::json!({ "device_id": dev })),
        );
        let mut sp = node("subpatch", true, true, serde_json::json!({}));
        sp.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            pins_in: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            pins_out: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            ..Default::default()
        }));
        let sub = s.insert_node(at, sp);
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: sub, input: 0 });

        let pose = pad_pose(&s, None, &HashMap::new(), dev).expect("the buried 3DOF's published pose");
        // View basis, and the same rotation (quats agree up to sign, so the dot
        // is compared in absolute value).
        let d = pose.dot(to_view_basis(q)).abs();
        assert!(d > 0.9999, "the pose is the module's own, in view basis: dot {d}");
        assert!(pad_pose(&s, None, &HashMap::new(), "gilrs:other:0").is_none(), "a different pad has no pose");
    }

    /// The usual shape of a patch that maps everything inside a sub-patch:
    /// the chain starts deep and pops back out at the outlet to reach the
    /// sink outside. The walk gets its frames from the card's own path.
    #[test]
    fn a_card_inside_a_sub_patch_pops_out_to_the_sink_outside() {
        use flexinput_core::SubPatchPin;
        let mut inner = Snarl::<NodeData>::new();
        let dof = inner.insert_node(at(), node("processing.gyro_3dof", true, true, serde_json::json!({})));
        let outlet =
            inner.insert_node(at(), node("subpatch.outlet", true, false, serde_json::json!({ "pin_index": 0 })));
        inner.connect(OutPinId { node: dof, output: 0 }, InPinId { node: outlet, input: 0 });

        let mut top = Snarl::<NodeData>::new();
        let mut sp = node("subpatch", true, true, serde_json::json!({}));
        sp.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            pins_in: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            pins_out: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            ..Default::default()
        }));
        let sub = top.insert_node(at(), sp);
        let sink =
            top.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        top.connect(OutPinId { node: sub, output: 0 }, InPinId { node: sink, input: 0 });

        let pops = pops_to(&top, &[sub.0, dof.0]);
        let (rows, _, _) = dof_targets(
            &top.get_node(sub).unwrap().subpatch.as_ref().unwrap().snarl,
            dof,
            &HashMap::new(),
            &pops,
        );
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(
            texts.contains(&"Pass-through → Virtual"),
            "the chain pops out of the sub-patch to the sink outside: {texts:?}"
        );
    }

    /// The Splitter is a de-mux: a card on one of its taken pins walks the one
    /// wire that carries that pin, not every output the splitter has.
    #[test]
    fn a_splitter_card_walks_only_its_pins_wire() {
        let mut s = Snarl::<NodeData>::new();
        let mut reg = HashMap::new();
        reg.insert("aim".to_string(), LayerInfo { label: "🎯 Aim".into(), color: Color32::from_rgb(9, 9, 9), rows: vec![] });
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut sp = node(
            "module.automap_split",
            true,
            false,
            serde_json::json!({ "output_pin_ids": ["automap_pass", "btn_lb", "btn_south"] }),
        );
        sp.outputs = (0..3)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let sp = s.insert_node(at(), sp);
        // The pass output carries the rest of the bus to a key mapping; the
        // `btn_lb` output - the card's pin - runs to a layer activator.
        let keys = s.insert_node(at(), node("module.map_action", true, false, serde_json::json!({})));
        let act = s.insert_node(
            at(),
            node(
                "module.layer_activator",
                true,
                false,
                serde_json::json!({ "layer_rows": [{ "id": "aim", "action": "toggle" }] }),
            ),
        );
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: sp, input: 0 });
        s.connect(OutPinId { node: sp, output: 0 }, InPinId { node: keys, input: 0 });
        s.connect(OutPinId { node: sp, output: 1 }, InPinId { node: act, input: 0 });
        let rows = card_chain(&s, &[sp.0], &reg, Some(1), "btn_lb", "output_pin_ids").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"◈ 🎯 Aim · Toggle"), "the pin's own wire: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("mapped")), "the pass output carries other pins: {texts:?}");
    }

    /// The RWS `Device` input carries the whole bus through to Map: a pin
    /// riding it has not become the mouse - only a signal entering on
    /// Rotation / Flick has.
    #[test]
    fn a_bus_riding_the_rws_device_input_is_not_the_mouse() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut rws = node("processing.rws", false, false, serde_json::json!({ "rws": 22.0 }));
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: rws, input: 3 });
        s.connect(OutPinId { node: rws, output: 3 }, InPinId { node: sink, input: 0 });
        let rows = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_lb", "mappings").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(rows.is_empty(), "a bus riding through the RWS to a sink is not news on a chip: {texts:?}");
    }

    /// A trigger card with a threshold and no curve: the chip shows the gate
    /// (the identity line with its threshold, exactly the card graph) and
    /// lights at the gate, not at a standing 10 %.
    #[test]
    fn a_threshold_only_card_shows_its_gate_and_lights_at_it() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let card = s.insert_node(
            at(),
            node(
                "module.remapper",
                true,
                true,
                serde_json::json!({
                    "mappings": [{ "id": "0703f393", "in": ["left_trigger"], "out": ["mouse_right"], "threshold": 0.01 }]
                }),
            ),
        );
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["left_trigger".into()],
            sinks: vec![],
            cards: vec![Card {
                node: card.0,
                path: vec![card.0],
                list: "mappings",
                index: 0,
                cid: Some("0703f393".into()),
                ins: vec!["left_trigger".into()],
                src: vec![],
                outs: vec![Dest { kind: DestKind::Mouse, id: "mouse:right:x".into() }],
                layer: None,
                spout: None,
            }],
            routes: vec![Route { pin: "left_trigger".into(), default: None, cards: vec![0] }],
        };
        let mut sig = HashMap::new();
        sig.insert(("d".to_string(), "left_trigger".to_string()), Signal::Float(0.05));
        let chips = build_chips(&map, &sig, &HashMap::new(), &s);
        let sec = &chips[0].secs[0];
        assert!(chips[0].fired, "5 % clears a 1 % gate");
        assert!(sec.fired, "and the section lights by its own gate");
        assert!(sec.lines.iter().any(|o| o.text == "⚑ activation gate 1 %"), "{:?}", sec.lines);
        let th = sec.curve.as_ref().expect("identity line with its gate");
        assert_eq!(th.threshold, Some(0.01));
        assert_eq!(th.pts.len(), 2);

        sig.insert(("d".to_string(), "left_trigger".to_string()), Signal::Float(0.005));
        let chips = build_chips(&map, &sig, &HashMap::new(), &s);
        assert!(!chips[0].secs[0].fired, "0.5 % is under the gate");
    }

    /// The right stick, shaped by its named bus curve and flicked to the
    /// mouse by an RWS, reads as ONE block: `right_stick -> mouse-move glyph`,
    /// the RWS's non-default settings under it, and its own curve previewed.
    /// The shaper card (a curve, no effects) is not a second section, and the
    /// chip says nothing about the sink behind it.
    #[test]
    fn a_flick_stick_card_names_the_mouse_it_makes() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "right_stick", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        let mut rws = node(
            "processing.rws",
            false,
            false,
            serde_json::json!({
                "rws": 22.0,
                "flick_stick": "right_stick",
                "stick_aim_enabled": true,
                "stick_aim_rws": 3.0
            }),
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: rws, input: 3 });
        s.connect(OutPinId { node: rws, output: 0 }, InPinId { node: sink, input: 0 });
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["right_stick".into()],
            sinks: vec![],
            cards: vec![
                Card {
                    node: curve.0,
                    path: vec![curve.0],
                    list: "am_curve_pin",
                    index: 0,
                    cid: None,
                    ins: vec!["right_stick".into()],
                    src: vec![],
                    outs: vec![],
                    layer: None,
                    spout: None,
                },
                Card {
                    node: rws.0,
                    path: vec![rws.0],
                    list: "flick_stick",
                    index: 0,
                    cid: None,
                    ins: vec!["right_stick".into()],
                    src: vec![],
                    outs: vec![],
                    layer: None,
                    spout: None,
                },
            ],
            routes: vec![Route { pin: "right_stick".into(), default: None, cards: vec![0, 1] }],
        };
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &s);
        assert_eq!(chips.len(), 1);
        let chip = &chips[0];
        assert_eq!(chip.secs.len(), 1, "the shaper folds into the mapping's block");
        let sec = &chip.secs[0];
        assert_eq!(sec.lines[0].text, "mouse_move", "header effect is the mouse-move glyph");
        assert!(sec.lines[0].pin, "drawn as a glyph, not text");
        let texts: Vec<&str> = sec.lines.iter().map(|o| o.text.as_str()).collect();
        for want in ["RWS scale 22", "Stick aim ×3"] {
            assert!(texts.iter().any(|t| t.contains(want)), "missing {want}: {texts:?}");
        }
        assert!(!texts.iter().any(|t| t.contains("Gyro")), "the gyro's scale is not this stick's news: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("pass-through")), "chips stay silent about sinks: {texts:?}");
        let th = sec.curve.as_ref().expect("the stick's own curve previews");
        assert_eq!(th.pts.len(), 3);
    }

    /// A "stick→gyro" card names the gyro as its destination - the shared
    /// gyro glyph, in the chip header's effect slot - and its own Gyro Scale
    /// when it leaves the default. The chain is silent: the effect rides the
    /// Map bus, the ride every pin shares.
    #[test]
    fn a_stick_gyro_card_names_the_gyro_it_drives() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let mut rws = node(
            "processing.rws",
            true,
            true,
            serde_json::json!({ "stick_gyro": true, "gyro_scale": 2.0 }),
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["right_stick".into()],
            sinks: vec![],
            cards: vec![Card {
                node: rws.0,
                path: vec![rws.0],
                list: "stick_gyro",
                index: 0,
                cid: None,
                ins: vec!["right_stick".into()],
                src: vec![],
                outs: vec![],
                layer: None,
                spout: None,
            }],
            routes: vec![Route { pin: "right_stick".into(), default: None, cards: vec![0] }],
        };
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &s);
        assert_eq!(chips.len(), 1);
        let sec = &chips[0].secs[0];
        assert_eq!(sec.lines[0].text, "gyro", "the gyro is the destination");
        assert!(sec.lines[0].pin, "drawn as the gyro glyph, not text");
        let texts: Vec<&str> = sec.lines.iter().map(|o| o.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("gyro scale 2")), "the gain in use: {texts:?}");
        assert_eq!(sec.path, vec![rws.0], "the chip click knows where the card lives");
    }

    /// RWS Aim without a flick card is still a destination: a chain that runs
    /// through an RWS turned on for Stick aim lands on the mouse, and the
    /// settings that do it ride the block.
    #[test]
    fn a_chain_through_rws_aim_lands_on_the_mouse() {
        let mut s = Snarl::<NodeData>::new();
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "right_stick", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        let rws = s.insert_node(
            at(),
            {
                let mut n = node(
                    "processing.rws",
                    true,
                    true,
                    serde_json::json!({ "stick_aim_enabled": true, "stick_aim_rws": 2.0 }),
                );
                n.inputs = (0..4)
                    .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
                    .collect();
                n
            },
        );
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: rws, input: 3 });
        let rows = card_chain(&s, &[curve.0], &HashMap::new(), None, "right_stick", "am_curve_pin").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"mouse_move"), "aim's mouse is the destination: {texts:?}");
        assert!(texts.iter().any(|t| t.contains("Stick aim ×2")), "{texts:?}");
        // A stick that is not this module's flick's, riding the same Device
        // input, is the shared bus ride: silent.
        let rows = card_chain(&s, &[curve.0], &HashMap::new(), None, "left_stick", "am_curve_pin").0;
        assert!(rows.is_empty(), "a pin that is not the flick stick's stays silent: {rows:?}");
        // The Flick input, wired: whatever pin rides that wire IS the flick
        // stick, and its chain lands on the mouse.
        let mut s2 = Snarl::<NodeData>::new();
        let curve2 = s2.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "left_stick", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        let mut rws2 = node(
            "processing.rws",
            true,
            true,
            serde_json::json!({ "rws": 5.0, "flick_stick": "right_stick", "flick_output": "both" }),
        );
        rws2.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws2 = s2.insert_node(at(), rws2);
        s2.connect(OutPinId { node: curve2, output: 0 }, InPinId { node: rws2, input: 1 });
        let rows = card_chain(&s2, &[curve2.0], &HashMap::new(), None, "left_stick", "am_curve_pin").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"mouse_move"), "the Flick port is the stick's: {texts:?}");
        assert!(texts.iter().any(|t| t.contains("Flick out · both")), "{texts:?}");
    }

    /// The pad a chain finally lands on is NOT a chip destination - not even
    /// through a Collector. The ride is every pin's, and a hand-wired
    /// collector input often carries a pin the sink cannot take at all (a
    /// digital trigger into a keyboard & mouse). Only the gyro readout names
    /// landing pads, where the gyro bus is the subject.
    #[test]
    fn the_sink_behind_a_collector_is_not_a_chip_destination() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        // The pin leaves the bus on a Splitter take and that private wire
        // feeds the collector's named port: still no device row on the chip.
        let mut split = node(
            "module.automap_split",
            true,
            true,
            serde_json::json!({ "output_pin_ids": ["automap_pass", "btn_south"] }),
        );
        split.outputs = (0..2)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let split = s.insert_node(at(), split);
        let mut collect = node("module.automap_collect", true, true, serde_json::json!({}));
        collect.inputs = (0..2)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let collect = s.insert_node(at(), collect);
        let kbm = s.insert_node(
            at(),
            node("device.sink", true, false, serde_json::json!({ "device_id": "virtual.keymouse:1" })),
        );
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: split, input: 0 });
        s.connect(OutPinId { node: split, output: 1 }, InPinId { node: collect, input: 1 });
        s.connect(OutPinId { node: collect, output: 0 }, InPinId { node: kbm, input: 0 });
        let rows = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_south", "mappings").0;
        assert!(rows.is_empty(), "the chip says what the mapping does, not where the bus lands: {rows:?}");
        // The bus entering the collector's AutoMap port: also silent.
        let mut s3 = Snarl::<NodeData>::new();
        let remap3 = s3.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut collect3 = node("module.automap_collect", true, true, serde_json::json!({}));
        collect3.inputs = (0..2)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let collect3 = s3.insert_node(at(), collect3);
        let kbm3 =
            s3.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "virtual.keymouse:1" })));
        s3.connect(OutPinId { node: remap3, output: 0 }, InPinId { node: collect3, input: 1 });
        s3.connect(OutPinId { node: collect3, output: 0 }, InPinId { node: kbm3, input: 0 });
        let rows = card_chain(&s3, &[remap3.0], &HashMap::new(), None, "btn_south", "mappings").0;
        assert!(rows.is_empty(), "the bus ride into a named port is not news: {rows:?}");
    }

    /// The pure wire curve - a Vec2 In→Out response curve with no named pin
    /// - shapes the signal flowing through it. A private signal flowing
    /// through previews on its chip; a whole-bus ride crossing it does not,
    /// or every trigger chip would preview the gyro's curve.
    #[test]
    fn a_wire_curve_previews_only_on_the_private_signal_it_shapes() {
        let pts = serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]] });
        // The bus crossing a wire curve: no preview for a pin riding it.
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let curve = s.insert_node(at(), node("module.automap_response_curve", true, true, pts.clone()));
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: curve, input: 0 });
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: sink, input: 0 });
        let (_, curves) = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_south", "mappings");
        assert!(curves.is_empty(), "a bus ride crossing the curve is not its signal: {curves:?}");
        // The pin's private wire crossing the same curve: it previews.
        let mut s2 = Snarl::<NodeData>::new();
        let remap2 = s2.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut split = node(
            "module.automap_split",
            true,
            true,
            serde_json::json!({ "output_pin_ids": ["automap_pass", "btn_south"] }),
        );
        split.outputs = (0..2)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let split = s2.insert_node(at(), split);
        let curve2 = s2.insert_node(at(), node("module.automap_response_curve", true, true, pts));
        let sink2 = s2.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s2.connect(OutPinId { node: remap2, output: 0 }, InPinId { node: split, input: 0 });
        s2.connect(OutPinId { node: split, output: 1 }, InPinId { node: curve2, input: 0 });
        s2.connect(OutPinId { node: curve2, output: 0 }, InPinId { node: sink2, input: 0 });
        let (_, curves) = card_chain(&s2, &[remap2.0], &HashMap::new(), None, "btn_south", "mappings");
        assert_eq!(curves.len(), 1, "the private wire previews the curve it crosses: {curves:?}");
    }

    /// The tab-2 shape: the RWS's mouse output runs through wire curves and
    /// a Collector to a virtual device. That chain belongs to the flick
    /// stick - its curves and its device are the stick's chip's news. Every
    /// other pin rides the Device input and the Map bus output only, and
    /// picks up none of it.
    #[test]
    fn the_rws_mouse_wire_belongs_to_the_flick_stick_not_the_bus() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut rws = node(
            "processing.rws",
            true,
            true,
            serde_json::json!({ "stick_aim_enabled": true, "stick_aim_rws": 2.0 }),
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = vec![
            flexinput_core::PinDescriptor::new("mouse", flexinput_core::SignalType::Vec2),
            flexinput_core::PinDescriptor::new("map", flexinput_core::SignalType::AutoMap),
        ];
        let rws = s.insert_node(at(), rws);
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]] }),
            ),
        );
        let mut collect = node("module.automap_collect", true, true, serde_json::json!({}));
        collect.inputs = (0..2)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let collect = s.insert_node(at(), collect);
        let sink = s.insert_node(
            at(),
            node("device.sink", true, false, serde_json::json!({ "device_id": "virtual.xinput:1" })),
        );
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: rws, input: 3 });
        s.connect(OutPinId { node: rws, output: 0 }, InPinId { node: curve, input: 0 });
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: collect, input: 1 });
        s.connect(OutPinId { node: collect, output: 0 }, InPinId { node: sink, input: 0 });
        // A button riding the Device input: no mouse, no curve, no device.
        let (rows, curves) = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_lb", "mappings");
        assert!(rows.is_empty(), "the ride stops at the bus: {rows:?}");
        assert!(curves.is_empty(), "the mouse's curves are not the button's: {curves:?}");
        // The aim's stick: the mouse and its curve are this pin's chain.
        // The device behind the collector is not named on the chip - the
        // chip says what the mapping DOES (pointer motion at this scale).
        let (rows, curves) = card_chain(&s, &[remap.0], &HashMap::new(), None, "right_stick", "mappings");
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"mouse_move"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("Stick aim ×2")), "{texts:?}");
        assert_eq!(curves.len(), 1, "the wire curve on its own signal: {curves:?}");
        assert!(
            rows.iter().all(|r| r.dev.is_none()),
            "the chip never names the landing pad: {rows:?}"
        );
    }

    /// A digital trigger's mapping, on the analog trigger's chip: the
    /// trigger's own glyph, and the word that says which half of it.
    ///
    /// The gyro rate entering the RWS on its Rotation input IS the mouse
    /// (that is what the module turns), and the RWS's own scale is its
    /// setting - the stick-only rows (aim, flick) are not its news.
    #[test]
    fn the_gyro_rate_entering_the_rws_lands_on_the_mouse_with_the_scale() {
        let mut s = Snarl::<NodeData>::new();
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "gyro_2d", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        let mut rws = node(
            "processing.rws",
            true,
            true,
            serde_json::json!({ "rws": 22.0, "stick_aim_enabled": true, "stick_aim_rws": 3.0, "flick_stick": "right_stick" }),
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: rws, input: 0 });
        let rows = card_chain(&s, &[curve.0], &HashMap::new(), None, "gyro_2d", "am_curve_pin").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"mouse_move"), "the gyro rate becomes pointer motion: {texts:?}");
        assert!(texts.iter().any(|t| t.contains("RWS scale 22")), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("Stick aim")), "the stick's rows are not the gyro's: {texts:?}");
    }

    /// Every mapping of a physical touchpad - a zone card, the click, the
    /// swipes - rides one chip. On a pad with two touchpads of its own (a
    /// Steam Controller, saying so with `__touch_pads`) the right pad keeps
    /// its own chip, and its second touch field stays on it.
    #[test]
    fn every_touchpad_mapping_shares_the_pads_chip() {
        use crate::mapping_routes::{Card, Dest, DestKind, Route};
        let mut s = Snarl::<NodeData>::new();
        let am = s.insert_node(at(), node("module.area_mapper", true, true, serde_json::json!({})));
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let card = |node: usize, list: &'static str, index: usize, ins: &str, out: &str| Card {
            node,
            path: vec![node],
            list,
            index,
            cid: None,
            ins: vec![ins.into()],
            src: vec![],
            outs: vec![Dest { kind: DestKind::Pad, id: out.into() }],
            layer: None,
            spout: None,
        };
        let mk = |two_pads: bool| {
            let map = PadMap {
                dev: "d".into(),
                pins: vec!["touch1_xy".into(), "touch2_xy".into(), "btn_touchpad".into()],
                sinks: vec![],
                cards: vec![
                    card(am.0, "zone_maps", 0, "touch1_xy", "left_stick"),
                    card(am.0, "zone_maps", 1, "touch2_xy", "btn_south"),
                    card(remap.0, "mappings", 0, "btn_touchpad", "btn_north"),
                ],
                routes: vec![
                    Route { pin: "touch1_xy".into(), default: None, cards: vec![0] },
                    Route { pin: "touch2_xy".into(), default: None, cards: vec![1] },
                    Route { pin: "btn_touchpad".into(), default: None, cards: vec![2] },
                ],
            };
            let mut sigs = HashMap::new();
            if two_pads {
                sigs.insert(
                    ("d".to_string(), flexinput_core::automap::TOUCH_PADS_PIN.to_string()),
                    Signal::Float(2.0),
                );
            }
            (map, sigs)
        };
        // One physical touchpad: the touch, the second finger's touch and the
        // click are the same finger's pad - one chip, three sections.
        let (map, sigs) = mk(false);
        let chips = build_chips(&map, &sigs, &HashMap::new(), &s);
        assert_eq!(chips.len(), 1, "one pad, one chip");
        assert_eq!(chips[0].pin, "touch1_xy");
        assert_eq!(chips[0].secs.len(), 3, "every mapping of the pad");
        // Two physical pads: the right pad keeps its own chip; the click
        // belongs to the left's.
        let (map, sigs) = mk(true);
        let chips = build_chips(&map, &sigs, &HashMap::new(), &s);
        assert_eq!(chips.len(), 2, "two pads, two chips");
        let right = chips.iter().find(|c| c.pin == "touch2_xy").expect("the right pad's own chip");
        assert_eq!(right.secs.len(), 1, "only the second field's zone card");
        let left = chips.iter().find(|c| c.pin == "touch1_xy").expect("the left pad's chip");
        assert_eq!(left.secs.len(), 2, "the first field's zone card and the click");
    }

    /// The digital trigger is the same finger as its analog pull: its routes
    /// ride the analog trigger's chip, as a section marked digital - and a
    /// digital tap that lands nowhere is no mapping at all, so it stays off
    /// the chip, and a trigger left with nothing it drives gets no chip.
    #[test]
    fn a_digital_trigger_rides_the_analog_triggers_chip() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut split = node(
            "module.automap_split",
            true,
            true,
            serde_json::json!({ "output_pin_ids": ["automap_pass", "left_trigger", "btn_lt_dig"] }),
        );
        split.params.insert("_automap_device_id".into(), serde_json::json!("d"));
        let split = s.insert_node(at(), split);
        // The digital take lands: it drives a pad pin.
        let land = s.insert_node(at(), node("module.map_action", true, false, serde_json::json!({})));
        s.connect(OutPinId { node: split, output: 2 }, InPinId { node: land, input: 0 });
        // The analog take goes to a 3D view: a picture, not a destination.
        let view = s.insert_node(at(), node("display.oscilloscope", true, false, serde_json::json!({})));
        s.connect(OutPinId { node: split, output: 1 }, InPinId { node: view, input: 0 });
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["left_trigger".into(), "btn_lt_dig".into()],
            sinks: vec![],
            cards: vec![
                Card {
                    node: remap.0,
                    path: vec![remap.0],
                    list: "mappings",
                    index: 0,
                    cid: None,
                    ins: vec!["left_trigger".into()],
                    src: vec![],
                    outs: vec![Dest { kind: DestKind::Pad, id: "mouse_left".into() }],
                    layer: None,
                    spout: None,
                },
                Card {
                    node: split.0,
                    path: vec![split.0],
                    list: "output_pin_ids",
                    index: 2,
                    cid: None,
                    ins: vec!["btn_lt_dig".into()],
                    src: vec![],
                    outs: vec![],
                    layer: None,
                    spout: Some(2),
                },
                Card {
                    node: split.0,
                    path: vec![split.0],
                    list: "output_pin_ids",
                    index: 1,
                    cid: None,
                    ins: vec!["left_trigger".into()],
                    src: vec![],
                    outs: vec![],
                    layer: None,
                    spout: Some(1),
                },
            ],
            routes: vec![
                Route { pin: "left_trigger".into(), default: None, cards: vec![0, 2] },
                Route { pin: "btn_lt_dig".into(), default: None, cards: vec![1] },
            ],
        };
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &s);
        assert_eq!(chips.len(), 1, "the digital pull rides the analog trigger's chip");
        let chip = &chips[0];
        assert_eq!(chip.pin, "left_trigger");
        assert_eq!(chip.secs.len(), 2, "one block per mapping");
        assert!(!chip.secs[0].digital);
        assert!(chip.secs[1].digital, "the second is the digital take");
        assert_eq!(chip.secs[1].pins, vec!["left_trigger".to_string()], "drawn on the trigger's own glyph");
        assert!(chip.secs[1].lines.iter().any(|o| o.text == "Keys / mouse / midi · mapped"), "it lands: {:?}", chip.secs[1].lines);
    }

    /// A bus curve's live dot rides the value the MODULE sees on its input
    /// (`last_signals[0]` - calibrated, deadzoned), not the raw pin, and is
    /// read from the node through its full path from the top canvas.
    #[test]
    fn the_live_dot_rides_the_value_the_module_sees() {
        let mut s = Snarl::<NodeData>::new();
        let src = s.insert_node(at(), node("device.source", false, true, serde_json::json!({})));
        let mut n = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]], "in_max": 500.0 }),
        );
        n.extra.last_signals = vec![Some(Signal::Float(250.0))];
        let curve = s.insert_node(at(), n);
        s.connect(OutPinId { node: src, output: 0 }, InPinId { node: curve, input: 0 });
        let th = curve_thumb(s.get_node(curve).unwrap(), curve.0, vec![curve.0]).unwrap();
        assert!(th.live_from_node, "a module curve reads its own input");
        assert_eq!(curve_live(&s, &th), Some(250.0), "the dot sits at half of the module's 500");
        // A card's entry curve is not live-from-node: its dot is the pin.
        let c = crate::mapping_routes::Card {
            node: src.0,
            path: vec![src.0],
            list: "mappings",
            index: 0,
            cid: None,
            ins: vec![],
            src: vec![],
            outs: vec![],
            layer: None,
            spout: None,
        };
        assert!(card_gate(&s, &[src.0], &c).0.is_none(), "no entry curve, no thumb");
    }

    /// The gyro readout names the pads the gyro passes through to - and only
    /// pads that can carry it. A virtual keyboard & mouse carries keys and
    /// pointer motion, never a gyro bus; a virtual Xbox has no gyro and no
    /// IMU in its pin list, so the gyro does not land there either. A pad
    /// whose list carries motion pins stays.
    #[test]
    fn the_widget_pass_through_skips_the_keyboard_mouse() {
        let mut s = Snarl::<NodeData>::new();
        let dof = s.insert_node(at(), node("processing.gyro_3dof", true, true, serde_json::json!({})));
        let pad = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.ds4:1",
                    "input_pin_ids": ["btn_south", "left_stick", "gyro_2d", "orientation"]
                }),
            ),
        );
        let xbox = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.xinput:1",
                    "input_pin_ids": ["btn_south", "left_stick", "right_stick"]
                }),
            ),
        );
        let kbm = s.insert_node(
            at(),
            node("device.sink", true, false, serde_json::json!({ "device_id": "virtual.keymouse:1" })),
        );
        for sink in [pad, xbox, kbm] {
            s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: sink, input: 0 });
        }
        let (rows, _, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let devs: Vec<String> = rows.iter().filter_map(|r| r.dev.clone()).collect();
        assert_eq!(devs, vec!["virtual.ds4:1".to_string()], "the gyro passes through to pads that have it: {devs:?}");
    }

    /// The area mapper's lean zones are mappings the tilt performs: the widget
    /// lists them in a divided column, outputs as glyphs, only when present.
    #[test]
    fn lean_mappings_line_the_widget_column() {
        use crate::mapping_routes::{Card, Dest, DestKind, Route};
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["left_stick".into()],
            sinks: vec![],
            cards: vec![
                Card {
                    node: 1,
                    path: vec![1],
                    list: "lean_left",
                    index: 0,
                    cid: None,
                    ins: vec!["left_stick".into()],
                    src: vec![],
                    outs: vec![Dest { kind: DestKind::Pad, id: "btn_south".into() }],
                    layer: None,
                    spout: None,
                },
                Card {
                    node: 2,
                    path: vec![2],
                    list: "mappings",
                    index: 0,
                    cid: None,
                    ins: vec!["left_stick".into()],
                    src: vec![],
                    outs: vec![Dest { kind: DestKind::Pad, id: "btn_north".into() }],
                    layer: None,
                    spout: None,
                },
            ],
            routes: vec![Route { pin: "left_stick".into(), default: None, cards: vec![0, 1] }],
        };
        let lean = lean_rows(&map, &HashMap::new());
        assert_eq!(lean.len(), 1, "only the lean card");
        assert_eq!(lean[0].dir, "L");
        assert_eq!(lean[0].outs[0].text, "btn_south");
        assert!(lean[0].outs[0].pin, "drawn as a glyph");
    }

    /// A digital trigger wired into a logic module that drives nothing is not
    /// mapped: the section is dropped, and a trigger whose only take dead-
    /// ends gets no chip at all.
    #[test]
    fn a_digital_take_that_lands_nowhere_is_not_a_mapping() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let mut split = node(
            "module.automap_split",
            true,
            true,
            serde_json::json!({ "output_pin_ids": ["automap_pass", "btn_lt_dig"] }),
        );
        split.params.insert("_automap_device_id".into(), serde_json::json!("d"));
        let split = s.insert_node(at(), split);
        // The take feeds a math node that wires to nothing: it drives nothing.
        let logic = s.insert_node(at(), node("module.math", true, true, serde_json::json!({})));
        s.connect(OutPinId { node: split, output: 1 }, InPinId { node: logic, input: 0 });
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["btn_lt_dig".into()],
            sinks: vec![],
            cards: vec![Card {
                node: split.0,
                path: vec![split.0],
                list: "output_pin_ids",
                index: 1,
                cid: None,
                ins: vec!["btn_lt_dig".into()],
                src: vec![],
                outs: vec![],
                layer: None,
                spout: Some(1),
            }],
            routes: vec![Route { pin: "btn_lt_dig".into(), default: None, cards: vec![0] }],
        };
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &s);
        assert!(chips.is_empty(), "a dead-end tap is unmapped: {} chips", chips.len());
    }

    /// The gyro widget names the RWS's output - the mouse and the sensitivity
    /// the hand set (Real World Scale) - and nothing of the stick's modes or
    /// calibration: those are the stick's own card's news, and the calibrated
    /// constants are the calibration screen's, not a readout's.
    #[test]
    fn the_widget_names_the_rws_settings_that_apply() {
        let mut s = Snarl::<NodeData>::new();
        let dof = s.insert_node(at(), node("processing.gyro_3dof", true, true, serde_json::json!({})));
        let mut rws = node(
            "processing.rws",
            false,
            false,
            serde_json::json!({
                "rws": 22.0,
                "stick_aim_enabled": true,
                "stick_aim_rws": 3.0,
                "stick_out_dps": 500.0,
                "stick_vh_ratio": 0.8,
                "gyro_scale": 0.4
            }),
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: rws, input: 0 });
        let (rows, _, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        for want in ["mouse_move", "RWS scale 22"] {
            assert!(texts.iter().any(|t| t.contains(want)), "missing {want} in {texts:?}");
        }
        assert!(
            !texts.iter().any(|t| t.contains("Mouse · RWS")),
            "the mouse is named once, as the header's icon: {texts:?}"
        );
        for ban in ["Stick aim", "Stick speed", "Stick V/H", "Gyro scale"] {
            assert!(!texts.iter().any(|t| t.contains(ban)), "{ban} is not the widget's news: {texts:?}");
        }
    }

    /// The scale and the aim sensitivity are IN USE at any value - a mapping
    /// running at 1:1 says so, exactly as the module's body shows it. The
    /// rows that speak only off their defaults (speed, biases) stay quiet.
    #[test]
    fn the_rws_shows_the_scale_and_aim_it_runs_at_even_at_one() {
        let params: HashMap<String, serde_json::Value> =
            serde_json::json!({ "rws": 1.0, "stick_aim_enabled": true })
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
        let chip = rws_settings(&params, true);
        assert!(chip.contains(&"RWS scale 1".to_string()), "{chip:?}");
        assert!(chip.contains(&"Stick aim ×1".to_string()), "{chip:?}");
        let w = rws_settings(&params, false);
        assert!(w.contains(&"RWS scale 1".to_string()), "{w:?}");
        assert!(!w.iter().any(|t| t.contains("Stick aim")), "the stick rows are not the widget's: {w:?}");
    }

    /// A bus curve that shapes a NAMED pin (`am_curve_pin`) previews only on
    /// that pin's chips - not on every chain the bus happens to pass, and not
    /// on digital pins at all.
    #[test]
    fn a_named_bus_curve_previews_only_on_its_own_pin() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "right_stick", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: curve, input: 0 });
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: sink, input: 0 });
        // The chain for the right stick crosses the curve: it previews.
        let (_, curves) = card_chain(&s, &[remap.0], &HashMap::new(), None, "right_stick", "mappings");
        assert_eq!(curves.len(), 1, "its own curve: {curves:?}");
        // The chain for a button crosses the same wire - the curve shapes
        // nothing of it: no preview.
        let (_, curves) = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_lb", "mappings");
        assert!(curves.is_empty(), "not this pin's curve: {curves:?}");
    }

    /// A card whose head IS a response curve previews its own shape: the
    /// walk starts at the curve, so it never walks over it.
    #[test]
    fn the_head_curve_of_a_card_previews_itself() {
        let mut s = Snarl::<NodeData>::new();
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]], "am_curve_pin": "left_stick" }),
            ),
        );
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: sink, input: 0 });
        let (_, curves) = card_chain(&s, &[curve.0], &HashMap::new(), None, "left_stick", "am_curve_pin");
        assert_eq!(curves.len(), 1, "its own shape, at the head: {curves:?}");
        assert_eq!(curves[0].pts.len(), 3);
    }

    #[test]
    fn a_layer_switch_is_named_tinted_and_a_pad_pin_is_bare() {
        let tint = Color32::from_rgb(1, 2, 3);
        let mut reg = HashMap::new();
        reg.insert(
            "aim".to_string(),
            LayerInfo { label: "🎯 Aim".into(), color: tint, rows: vec![] },
        );
        let l = out_line(&Dest { kind: DestKind::Layer, id: "layer:aim_toggle".into() }, &reg);
        // The layer's name and what it does, in the layer's colour - not its id.
        assert_eq!(l.text, "◈ 🎯 Aim · Toggle");
        assert_eq!(l.color, Some(tint));
        let pad = out_line(&Dest { kind: DestKind::Pad, id: "btn_south".into() }, &reg);
        assert_eq!(pad.text, "btn_south");
        assert!(pad.color.is_none());
    }

    #[test]
    fn truncate_keeps_the_string_short_and_marks_it() {
        assert_eq!(truncate("abc", 5), "abc");
        let t = truncate("abcdefghijklmnopqrstuvwxyz", 6);
        assert_eq!(t.chars().count(), 6);
        assert!(t.ends_with('\u{2026}'));
    }

    #[test]
    fn an_id_is_stable_and_keyed_by_device() {
        assert_eq!(orbit_id("xinput:0"), orbit_id("xinput:0"));
        assert_ne!(orbit_id("xinput:0"), orbit_id("xinput:1"));
        assert_eq!(hash_id("a"), hash_id("a"));
        assert_ne!(hash_id("a"), hash_id("b"));
    }

    /// The complaint: the line ended off the tooltip and broke at the wrong
    /// point. It must leave the chip's inner-edge CENTRE, run straight, and
    /// angle to the part only at the end of that run.
    #[test]
    fn the_line_runs_straight_from_the_chip_edge_then_angles_to_the_part() {
        let rect = Rect::from_min_max(Pos2::new(10.0, 100.0), Pos2::new(310.0, 180.0));
        let pts = route_pts(Pos2::new(900.0, 500.0), rect, 0, 0);
        assert_eq!(pts.len(), 3);
        // Last point: the left chip's RIGHT edge - the side facing the model.
        assert!((pts[2].x - 312.0).abs() < 0.01, "{pts:?}");
        assert!((pts[2].y - rect.center().y).abs() < 0.01);
        // The run out of the chip is horizontal.
        assert!((pts[1].y - pts[2].y).abs() < 0.01);
        // Rank staggers the run, so lines from one part fan out.
        let pts2 = route_pts(Pos2::new(900.0, 500.0), rect, 0, 2);
        assert!(pts2[1].x > pts[1].x + 15.0, "{:?} vs {:?}", pts2[1], pts[1]);
        // A right-column chip joins at its left edge, run out to the left.
        let pts3 = route_pts(Pos2::new(100.0, 500.0), rect, 1, 0);
        assert!((pts3[2].x - 8.0).abs() < 0.01, "{pts3:?}");
        assert!(pts3[1].x < pts3[2].x, "the knee sits out toward the model: {pts3:?}");
    }

    #[test]
    fn dash_segments_cover_the_line_in_short_broken_cuts() {
        let pts = vec![Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0)];
        let segs = dash_segments(&pts, 6.0, 5.0);
        assert!(segs.len() >= 8 && segs.len() <= 11, "{} segs", segs.len());
        for s in &segs {
            assert!(s[0].distance(s[1]) <= 6.01);
        }
        // First cut starts at the line's start.
        assert!((segs[0][0].x - 0.0).abs() < 0.01);
    }

    /// A JSM on this pad's bus is a gyro too: the widget names its space,
    /// the pointer it aims, and the virtual pads that can carry the gyro -
    /// and the model turns on the pose the module publishes on its
    /// gyro-view slot.
    #[test]
    fn the_gyro_widget_follows_a_jsm_on_the_bus() {
        let dev = "gilrs:test:0";
        let mut s = Snarl::<NodeData>::new();
        let source = s.insert_node(
            at(),
            node("device.source", false, true, serde_json::json!({ "device_id": dev })),
        );
        let mut jsm = node(
            "module.jsm",
            true,
            true,
            serde_json::json!({
                "jsm_active_tab": 0,
                "jsm_tabs": [{ "name": "default", "text": "GYRO_SENS = 4\nGYRO_SMOOTH_TIME = 0.03\n" }]
            }),
        );
        // The published pose: identity at index `jsm_gyro_view_out(1)`.
        jsm.extra.last_out = vec![None; 10];
        jsm.extra.last_out[9] = Some(Signal::Vec4(glam::Quat::IDENTITY.to_array().into()));
        let jsm = s.insert_node(at(), jsm);
        let pad = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.hm.dualsense:1",
                    "input_pin_ids": ["btn_south", "gyro_2d", "orientation"]
                }),
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: jsm, input: 0 });
        s.connect(OutPinId { node: jsm, output: 0 }, InPinId { node: pad, input: 0 });
        // The pose trace: the module is on this pad's bus.
        let q = dof_on_bus(&s, None, dev).expect("the JSM's published pose");
        assert!(q.dot(to_view_basis(glam::Quat::IDENTITY)).abs() > 0.9999, "identity pose");
        assert!(dof_on_bus(&s, None, "gilrs:other:0").is_none(), "another pad's bus has no JSM");
        // The widget: its space and settings (from the config, display-only),
        // the pointer it aims, the pad behind it.
        let (rows, curves, _) = dof_targets(&s, jsm, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Gyro: JSM"), "{texts:?}");
        assert!(texts.contains(&"Gyro space: Local"), "{texts:?}");
        assert!(texts.contains(&"RWS scale 4"), "the sens the config runs at: {texts:?}");
        assert!(texts.contains(&"Smooth 30 ms"), "{texts:?}");
        assert!(texts.contains(&"mouse_move"), "{texts:?}");
        assert!(
            texts.contains(&"Pass-through → Virtual"),
            "the gyro lands on the pad that carries it: {texts:?}"
        );
        assert!(curves.is_empty(), "the JSM's sens curve is not a shape thumb");
    }

    /// A JSM whose gyro turns a stick is a deflection, not an orientation: the
    /// widget names the stick it turns, the RWS that scales the turn, and the
    /// rotation's own settings — and answers with the circle, so the preview
    /// pane draws the module's deflection circle in place of the sphere.
    #[test]
    fn the_gyro_widget_turns_to_the_circle_for_a_stick_rotation() {
        let dev = "gilrs:test:0";
        let mut s = Snarl::<NodeData>::new();
        let source = s.insert_node(
            at(),
            node("device.source", false, true, serde_json::json!({ "device_id": dev })),
        );
        let jsm = s.insert_node(
            at(),
            node(
                "module.jsm",
                true,
                true,
                serde_json::json!({
                    "jsm_active_tab": 0,
                    "jsm_tabs": [{ "name": "default", "text": "GYRO_OUTPUT = LEFT_STICK_ROTATION\nGYRO_SENS = 3\nGYRO_STICK_ROTATION_DEADZONE = 0.4\nGYRO_STICK_ROTATION_TAKEOVER = ON\n" }]
                }),
            ),
        );
        let sink = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.hm.dualsense:1",
                    "input_pin_ids": ["btn_south", "gyro_2d", "orientation"]
                }),
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: jsm, input: 0 });
        s.connect(OutPinId { node: jsm, output: 0 }, InPinId { node: sink, input: 0 });
        let (rows, _curves, stick) = dof_targets(&s, jsm, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"rotates the left stick"), "{texts:?}");
        assert!(texts.contains(&"RWS scale 3"), "the sens scales the turn: {texts:?}");
        assert!(texts.contains(&"deadzone 0.40"), "the deadzone the config sets: {texts:?}");
        assert!(
            texts.contains(&"takeover above 10 deg/s past 0.90"),
            "the takeover the config turned on: {texts:?}"
        );
        assert_eq!(stick, Some((0.4, Some(0.9))), "the circle replaces the sphere");
    }

    /// A Gyro to Stick Rotation module on the bus is the gyro's work, even
    /// beside a 3DOF used for the model alone: the widget becomes the
    /// module's readout — the stick it turns, the sens, the deadzone, the
    /// takeover — and answers with the circle, so the pane draws the
    /// deflection in place of the sphere.
    #[test]
    fn the_widget_shows_the_stick_rotation_module_on_the_bus() {
        let dev = "gilrs:test:0";
        let mut s = Snarl::<NodeData>::new();
        let source = s.insert_node(
            at(),
            node("device.source", false, true, serde_json::json!({ "device_id": dev })),
        );
        // The 3DOF rides the bus first (its pose poses the model); the
        // rotation module does the mapping. The widget must follow the module.
        let mut dof = node("processing.gyro_3dof", true, true, serde_json::json!({}));
        dof.extra.last_out = vec![Some(Signal::Vec4(glam::Quat::IDENTITY.to_array().into())); 6];
        let dof = s.insert_node(at(), dof);
        let rot = s.insert_node(
            at(),
            node(
                "module.stick_rotation",
                true,
                true,
                serde_json::json!({
                    "rot_stick": "left_stick",
                    "rot_sens": 2.0,
                    "rot_deadzone": 0.5,
                    "rot_takeover": true,
                    "rot_outer": 0.7,
                }),
            ),
        );
        let sink = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.hm.dualsense:1",
                    "input_pin_ids": ["left_stick", "gyro_2d", "orientation"]
                }),
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: dof, input: 0 });
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: rot, input: 0 });
        s.connect(OutPinId { node: rot, output: 0 }, InPinId { node: sink, input: 0 });
        // The presenter: the module outranks the 3DOF for the widget (the
        // model's pose is the `pad_pose` cascade's business, not this one).
        assert_eq!(find_rot(&s, None, &[], dev).map(|(_, id, _)| id), Some(rot), "the module is on the bus");
        let (rows, _curves, stick) = rot_targets(&s, rot, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Gyro: Gyro to Stick Rotation"), "{texts:?}");
        assert!(texts.contains(&"turns the left stick"), "{texts:?}");
        assert!(texts.contains(&"sens 2"), "{texts:?}");
        assert!(texts.contains(&"deadzone 0.50"), "{texts:?}");
        assert!(
            texts.contains(&"takeover above 10 deg/s past 0.70"),
            "{texts:?}"
        );
        assert!(
            rows.iter().any(|r| r.pin && r.text == "left_stick"),
            "the turned stick rides the header as a glyph: {texts:?}"
        );
        assert_eq!(stick, Some((0.5, Some(0.7))), "the circle, not the sphere");
    }

    /// The pad's own gyro, shaped on the bus by a response curve the automap
    /// laid on its axes - the Steam Controller's vector form, `gyro` (the
    /// scalars `gyro_x/y/z` count too): nothing integrates an aim, so the
    /// widget draws no sphere - it says what is applied (the curve, the RWS
    /// the gyro rides through on its way, at its scale) and where the
    /// reshaped gyro lands.
    #[test]
    fn the_gyro_widget_shows_a_curve_on_the_native_gyro() {
        let dev = "gilrs:test:0";
        let mut s = Snarl::<NodeData>::new();
        let source = s.insert_node(
            at(),
            node("device.source", false, true, serde_json::json!({ "device_id": dev })),
        );
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "am_curve_pin": "gyro", "points": [[0.0, 0.0], [0.5, 0.3], [1.0, 1.0]] }),
            ),
        );
        // An RWS on the way, at its defaults: a passthrough, and the widget
        // says the scale it runs at all - it is IN use.
        let mut rws = node("processing.rws", false, false, serde_json::json!({}));
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        let sink = s.insert_node(
            at(),
            node(
                "device.sink",
                true,
                false,
                serde_json::json!({
                    "device_id": "virtual.hm.dualsense:1",
                    "input_pin_ids": ["btn_south", "gyro_2d", "orientation"]
                }),
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: curve, input: 0 });
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: rws, input: 0 });
        s.connect(OutPinId { node: rws, output: 0 }, InPinId { node: sink, input: 0 });
        // The finder: the curve is on this pad's gyro; nothing on another's.
        assert_eq!(
            find_gyro_shape(&s, None, &[], dev).map(|(_, id, pin, _)| (id, pin)),
            Some((curve, "gyro")),
        );
        assert!(find_gyro_shape(&s, None, &[], "gilrs:other:0").is_none());
        // The presenter: the curve, the gains on the way, the landing - and
        // no pane (nothing integrates an aim).
        let (rows, curves, stick) = gyro_shape_targets(&s, curve, "gyro", &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Gyro: response curve (XY)"), "{texts:?}");
        assert!(texts.contains(&"RWS scale 1"), "the RWS on the way: {texts:?}");
        assert!(texts.contains(&"Pass-through → Virtual"), "where the reshaped gyro lands: {texts:?}");
        assert!(rows.iter().any(|r| r.pin && r.text == "mouse_move"), "the mouse the gyro drives: {texts:?}");
        assert!(stick.is_none(), "no sphere, no circle");
        assert!(!curves.is_empty(), "the applied curve previews");
    }

    /// A card aimed at a Macro port names the port the canvas names it -
    /// the display registry's name and icon, not the random token the wire
    /// carries - and the card follows what the macro DOES: the Macro
    /// Output's own output, walked, is the layer it switches.
    #[test]
    fn a_macro_destination_names_the_port_and_follows_what_it_does() {
        use crate::macro_icons::{publish_registry, MacroDisplayEntry};
        publish_registry(std::sync::Arc::new(vec![MacroDisplayEntry {
            pin: "macro:7f3a".into(),
            name: "Ping".into(),
            icon: "gyro".into(),
            icon_svg: String::new(),
            signal_type: flexinput_core::SignalType::Bool,
            tint: None,
        }]));
        let l = out_line(&Dest { kind: DestKind::Macro, id: "macro:7f3a".into() }, &HashMap::new());
        assert_eq!(l.text, "⇄ Ping", "the port's name, not its id");
        assert_eq!(l.icon.as_ref().map(|(k, _)| k.as_str()), Some("gyro"));
        // An unnamed port (not in the registry) says its tail, not the raw pin.
        let u = out_line(&Dest { kind: DestKind::Macro, id: "macro:zz99".into() }, &HashMap::new());
        assert_eq!(u.text, "⇄ zz99");

        // The macro's own wires, walked: a Macro Output whose port the card
        // targets, feeding a layer's activator.
        let mut s = Snarl::<NodeData>::new();
        let mac = s.insert_node(
            at(),
            node(
                "module.macro",
                true,
                true,
                serde_json::json!({
                    "macro_ports": [{ "id": "7f3a", "name": "Ping", "icon": "gyro", "type": "bool" }],
                    "output_pin_ids": ["macro:7f3a"],
                }),
            ),
        );
        let act = s.insert_node(
            at(),
            node(
                "module.layer_activator",
                true,
                false,
                serde_json::json!({ "layer_rows": [{ "id": "aim", "action": "toggle" }] }),
            ),
        );
        s.connect(OutPinId { node: mac, output: 0 }, InPinId { node: act, input: 0 });
        let mut reg = HashMap::new();
        reg.insert(
            "aim".to_string(),
            LayerInfo { label: "🎯 Aim".into(), color: Color32::RED, rows: vec![] },
        );
        let (rows, _c) = macro_chain(&s, "7f3a", &reg);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"◈ 🎯 Aim · Toggle"), "the macro lands on the layer it switches: {texts:?}");
        // A port no module declares walks nowhere.
        assert!(macro_chain(&s, "nope", &reg).0.is_empty());
    }

    /// A stick direction's chip lights in its own cone, not on any
    /// deflection: the eight sectors as JSM's analog read has them, a
    /// diagonal lighting both of its directions.
    #[test]
    fn a_stick_direction_lights_only_in_its_cone() {
        let mut signals = HashMap::new();
        let set = |signals: &mut HashMap<(String, String), Signal>, v: glam::Vec2| {
            signals.insert(("pad".to_string(), "left_stick".to_string()), Signal::Vec2(v));
        };
        set(&mut signals, glam::Vec2::new(0.0, 0.8));
        assert!(stick_dir_lit(&signals, "pad", "left_stick", "left_stick_up"), "straight up");
        assert!(!stick_dir_lit(&signals, "pad", "left_stick", "left_stick_right"), "not right");
        assert!(!stick_dir_lit(&signals, "pad", "left_stick", "left_stick_down"), "not down");
        // The diagonal lights both of its directions, as JSM's sectors do.
        set(&mut signals, glam::Vec2::new(0.7, 0.7));
        assert!(stick_dir_lit(&signals, "pad", "left_stick", "left_stick_up"), "up-right: up");
        assert!(stick_dir_lit(&signals, "pad", "left_stick", "left_stick_right"), "up-right: right");
        assert!(!stick_dir_lit(&signals, "pad", "left_stick", "left_stick_left"), "up-right: not left");
        // Dead centre lights nothing; a ring (any deflection) lights on any;
        // a display name that is the pin itself, and a pin the pad does not
        // report, answer with the base test's word.
        set(&mut signals, glam::Vec2::ZERO);
        assert!(!stick_dir_lit(&signals, "pad", "left_stick", "left_stick_up"), "centre");
        set(&mut signals, glam::Vec2::new(0.7, 0.7));
        assert!(stick_dir_lit(&signals, "pad", "left_stick", "left_stick_ring"), "ring: any");
        assert!(stick_dir_lit(&signals, "pad", "left_stick", "left_stick"), "the pin's own name");
        assert!(stick_dir_lit(&signals, "pad", "right_stick", "right_stick_up"), "unreported pin");
        assert!(stick_dir_lit(&signals, "pad", "btn_south", "btn_south"), "not a stick at all");
    }

    /// The card-list a layer carries is the whole point of a layer whose chip
    /// says "Hold" - so the chip's rows must include it, where the tooltip's
    /// `describe` (params only) would show nothing.
    #[test]
    fn a_layer_row_names_the_module_and_the_card_change() {
        let mut top = Snarl::<NodeData>::new();
        let _remap = top.insert_node(
            Pos2::ZERO,
            {
                let mut n = node("module.remapper", true, true, serde_json::json!({}));
                n.display_name = "Remapper".into();
                n
            },
        );
        let l = crate::layers::Layer {
            id: "6c61a3ae".into(),
            name: "Layer 1".into(),
            settings: vec![crate::layers::LayerSetting {
                path: vec![0],
                key: "mappings".into(),
                value: serde_json::json!({
                    flexinput_core::layers::CARDS_CHANGED: [{ "id": "x", "in": ["a"], "out": ["b"] }],
                    flexinput_core::layers::CARDS_REMOVED: [],
                }),
                base: None,
            }],
            ..Default::default()
        };
        let rows = layer_rows(&l, &[], &top);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0], "Remapper › cards: 1 changed, 0 removed");
    }

    /// The gyro's destinations, named by where they LAND: a native bus that
    /// reaches a virtual pad is the pad; X/Y through RWS is the mouse, at the
    /// RWS scale; the Response Curve on the way is collected as a preview, not
    /// as a destination.
    #[test]
    fn the_gyro_targets_name_where_the_outputs_land() {
        let mut s = Snarl::<NodeData>::new();
        let mut dof = node("processing.gyro_3dof", true, true, serde_json::json!({}));
        // The module's real layout: its 2D output is a vector, not a bus -
        // the widget walks the gyro's own signal, not every pin's ride.
        dof.outputs = vec![
            flexinput_core::PinDescriptor::new("out", flexinput_core::SignalType::Vec2),
        ];
        let dof = s.insert_node(at(), dof);
        let rws = s.insert_node(at(), node("processing.rws", true, true, serde_json::json!({ "scale": 100.0 })));
        let curve = s.insert_node(
            at(),
            node(
                "module.automap_response_curve",
                true,
                true,
                serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]] }),
            ),
        );
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: rws, input: 0 });
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: curve, input: 0 });
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: sink, input: 0 });

        let (rows, curves, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(
            texts.contains(&"Gyro space: Pitch+Yaw (Pointer)"),
            "the module's own space, named: {texts:?}"
        );
        assert!(texts.contains(&"mouse_move"), "the mouse is an output icon: {texts:?}");
        assert!(texts.contains(&"Pass-through → Virtual"), "{texts:?}");
        assert_eq!(curves.len(), 1, "the curve on the way is a preview, not a destination");
        assert_eq!(curves[0].pts.len(), 3);
    }

    /// The RWS row names the sensitivity, not the calibration constant: `rws`
    /// is the number the hand set; `scale` is the per-device dots-per-degree
    /// the calibration window measures.
    #[test]
    fn the_rws_row_shows_the_sensitivity_not_the_calibration() {
        let mut s = Snarl::<NodeData>::new();
        let dof = s.insert_node(at(), node("processing.gyro_3dof", true, true, serde_json::json!({})));
        let rws = s.insert_node(at(), node("processing.rws", true, true, serde_json::json!({ "scale": 11.0, "rws": 22.0 })));
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: rws, input: 0 });
        let (rows, _, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"RWS scale 22"), "{texts:?}");
    }

    /// The 3DOF to 2D is not where a mapping lands - it is how the pad's turns
    /// become pointer motion on the way to where they land. The gyro widget
    /// must name the RWS and the sinks behind it, not the module, and a chip's
    /// chain stays silent about the ride.
    #[test]
    fn a_chain_through_the_3dof_lands_on_the_sinks_behind_it() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let mut dof = node("processing.gyro_3dof", true, true, serde_json::json!({}));
        dof.outputs = (0..7)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let dof = s.insert_node(at(), dof);
        let mut rws = node("processing.rws", false, false, serde_json::json!({ "rws": 22.0 }));
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at(), rws);
        let sink = s.insert_node(at(), node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: dof, input: 0 });
        s.connect(OutPinId { node: dof, output: 0 }, InPinId { node: rws, input: 3 });
        s.connect(OutPinId { node: rws, output: 3 }, InPinId { node: sink, input: 0 });
        // The widget: the gyro lands on the mouse (at the set sensitivity)
        // and the pad behind it.
        let (rows, _, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Pass-through → Virtual"), "the bus leaves the RWS and lands on the pad behind it: {texts:?}");
        assert!(texts.contains(&"RWS scale 22"), "{texts:?}");
        assert!(texts.contains(&"mouse_move"), "the mouse is an output icon: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("3DOF")), "the module is a way through: {texts:?}");
        // A chip's chain: the ride is not news.
        let rows = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_lb", "mappings").0;
        assert!(rows.is_empty(), "no sinks, no mouse rows on a chip: {rows:?}");
    }

    /// A trigger's curve lives on the card, not on the wires: the entry's
    /// `curve` and its `threshold` preview on the chip - the card graph's own
    /// picture, activation line and all.
    #[test]
    fn a_card_curve_with_its_threshold_previews_on_the_chip() {
        use crate::mapping_routes::{Card, Route};
        let mut s = Snarl::<NodeData>::new();
        let card = s.insert_node(
            at(),
            node(
                "module.remapper",
                true,
                true,
                serde_json::json!({
                    "mappings": [{
                        "id": "c1",
                        "in": ["left_trigger"],
                        "out": ["mouse_left"],
                        "curve": [[0.0, 0.0], [0.5, 0.2], [1.0, 1.0]],
                        "threshold": 0.6
                    }]
                }),
            ),
        );
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["left_trigger".into()],
            sinks: vec![],
            cards: vec![Card {
                node: card.0,
                path: vec![card.0],
                list: "mappings",
                index: 0,
                cid: Some("c1".into()),
                ins: vec!["left_trigger".into()],
                src: vec![],
                outs: vec![Dest { kind: DestKind::Mouse, id: "mouse:left:x".into() }],
                layer: None,
                spout: None,
            }],
            routes: vec![Route { pin: "left_trigger".into(), default: None, cards: vec![0] }],
        };
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &s);
        let th = chips[0].secs[0].curve.clone().expect("the card's own curve previews");
        assert_eq!(th.pts.len(), 3);
        assert_eq!(th.threshold, Some(0.6));
        assert!(th.absolute && th.i0 == 0.0 && th.i1 == 1.0, "a card curve is a 0..1 magnitude curve");
    }

    /// The chip lights on the mapping's own gate: the curve's SHAPED output
    /// against the threshold line - not a global percentage.
    #[test]
    fn the_chip_lights_on_the_mapping_s_own_gate() {
        let dev = "d";
        let mut sig = HashMap::new();
        sig.insert((dev.to_string(), "left_trigger".to_string()), Signal::Float(0.5));
        // A curve that halves the pull: 0.5 in, 0.25 out - under a 0.6 gate.
        let thumb = CurveThumb {
            node: 0,
            pts: vec![[0.0, 0.0], [1.0, 0.5]],
            biases: vec![],
            i0: 0.0,
            i1: 1.0,
            o0: 0.0,
            o1: 1.0,
            threshold: Some(0.6),
            norm1: 1.0,
            scale_t: 0.0,
            trail_ms: 300,
            absolute: true,
            in0: -1.0,
            in1: 1.0,
            path: vec![0],
            live_from_node: false,
        card_cid: None};
        assert!(!pin_fired(&sig, dev, "left_trigger", Some(0.6), Some(&thumb)), "the gate is on the shaped output");
        assert!(pin_fired(&sig, dev, "left_trigger", Some(0.2), Some(&thumb)), "0.25 clears a 0.2 gate");

        let mut sig2 = HashMap::new();
        sig2.insert((dev.to_string(), "left_stick".to_string()), Signal::Vec2(glam::Vec2::new(0.15, 0.0)));
        assert!(!pin_fired(&sig2, dev, "left_stick", None, None), "15 % of a stick is drift");
        assert!(pin_fired(&sig2, dev, "left_stick", Some(0.1), None), "a mapping gating at 10 % lights at 15 %");
    }

    /// Previews sit on the scale the module's graph draws on: the Abs switch
    /// decides (absolute curves on 0..1, signed ones on -1..1 - the module's
    /// own rule, read through `CurveView`), and a motion pick's view range
    /// normalizes to a fraction of full scale.
    #[test]
    fn a_curve_preview_sits_on_its_authored_scale() {
        let n = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]] }),
        );
        let th = curve_thumb(&n, 1, vec![1]).unwrap();
        assert!(th.absolute, "the graph's Abs switch, not the points, drives the domain");
        assert_eq!((th.i0, th.i1), (0.0, 1.0), "absolute scale");

        let n = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[-1.0, -1.0], [0.0, 0.0], [1.0, 1.0]], "absolute": false }),
        );
        let th = curve_thumb(&n, 1, vec![1]).unwrap();
        assert!(!th.absolute);
        assert_eq!((th.i0, th.i1), (-1.0, 1.0));
    }

    fn at() -> Pos2 {
        Pos2::ZERO
    }

    /// The complaint: "LT is mapped to an envelope, which activates a Layer of
    /// the sub-patch - this is not shown on the tooltip". The chain from the
    /// card's module through the envelope to the layer activator has to land on
    /// the chip as the LAYER, named and tinted - not as the bare pin the card
    /// pokes.
    #[test]
    fn a_card_through_an_envelope_names_the_layer_it_switches() {
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at(), node("module.remapper", true, true, serde_json::json!({})));
        let env = s.insert_node(at(), node("generator.envelope", true, true, serde_json::json!({})));
        let act = s.insert_node(
            at(),
            node(
                "module.layer_activator",
                true,
                false,
                serde_json::json!({ "layer_rows": [{ "id": "aim", "action": "toggle" }] }),
            ),
        );
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: env, input: 0 });
        s.connect(OutPinId { node: env, output: 0 }, InPinId { node: act, input: 0 });
        let tint = Color32::from_rgb(9, 9, 9);
        let mut reg = HashMap::new();
        reg.insert("aim".to_string(), LayerInfo { label: "🎯 Aim".into(), color: tint, rows: vec![] });

        let rows = card_chain(&s, &[remap.0], &reg, None, "btn_lb", "mappings").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"◈ 🎯 Aim · Toggle"), "{texts:?}");
        assert_eq!(rows.iter().find(|r| r.text.contains("Aim")).unwrap().color, Some(tint));
    }

    /// The usual shape of a sub-patched bus: a card feeds a sub-patch, the bus
    /// runs through it, and the outlet carries it back OUT to a sink on the top
    /// canvas. The chain has to pop back through the border and finish at the
    /// sink - not dead-end at the outlet's display name.
    #[test]
    fn a_chain_pops_back_out_through_a_sub_patch_outlet() {
        use flexinput_core::SubPatchPin;
        let at = Pos2::ZERO;

        // Inner: inlet → outlet, the bus passing straight through.
        let mut inner = Snarl::<NodeData>::new();
        let inlet = inner.insert_node(at, node("subpatch.inlet", false, true, serde_json::json!({ "pin_index": 0 })));
        let outlet = inner.insert_node(at, node("subpatch.outlet", true, false, serde_json::json!({ "pin_index": 0 })));
        inner.connect(OutPinId { node: inlet, output: 0 }, InPinId { node: outlet, input: 0 });

        // Top: a card feeds the sub-patch; the sub-patch's output feeds the sink.
        let mut s = Snarl::<NodeData>::new();
        let remap = s.insert_node(at, node("module.remapper", true, true, serde_json::json!({})));
        let mut sp = node("subpatch", true, true, serde_json::json!({}));
        sp.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            pins_in: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            pins_out: vec![SubPatchPin {
                name: "bus".into(),
                signal_type: flexinput_core::SignalType::AutoMap,
            }],
            ..Default::default()
        }));
        let sub = s.insert_node(at, sp);
        let sink = s.insert_node(at, node("device.sink", true, false, serde_json::json!({ "device_id": "vpad" })));
        s.connect(OutPinId { node: remap, output: 0 }, InPinId { node: sub, input: 0 });
        s.connect(OutPinId { node: sub, output: 0 }, InPinId { node: sink, input: 0 });

        let rows = card_chain(&s, &[remap.0], &HashMap::new(), None, "btn_lb", "mappings").0;
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(!texts.iter().any(|t| t.contains("outlet")), "no dead-end at the border: {texts:?}");
    }

    /// A four-pin chord: the detail (the outputs) rides the FIRST pin's chip;
    /// every other pin of the chord just says "in chord with" and names the
    /// others - spelled once, not four times over.
    #[test]
    fn a_chord_shows_its_detail_once_and_names_the_rest_their_partners() {
        use crate::mapping_routes::{Card, Route};
        let map = PadMap {
            dev: "d".into(),
            pins: vec!["btn_lb".into(), "btn_south".into()],
            sinks: vec![],
            cards: vec![Card {
                node: 0,
                path: vec![0],
                list: "mappings",
                index: 0,
                cid: None,
                ins: vec!["btn_lb".into(), "btn_south".into()],
                src: vec![],
                outs: vec![Dest { kind: DestKind::Pad, id: "btn_north".into() }],
                layer: None,
                spout: None,
            }],
            routes: vec![
                Route { pin: "btn_lb".into(), default: None, cards: vec![0] },
                Route { pin: "btn_south".into(), default: None, cards: vec![0] },
            ],
        };
        let top = Snarl::<NodeData>::new();
        let chips = build_chips(&map, &HashMap::new(), &HashMap::new(), &top);
        assert_eq!(chips.len(), 2);
        let lb = chips.iter().find(|c| c.pin == "btn_lb").unwrap();
        let south = chips.iter().find(|c| c.pin == "btn_south").unwrap();
        assert_eq!(lb.secs.len(), 1, "one mapping, one section");
        assert_eq!(
            lb.secs[0].pins,
            vec!["btn_lb".to_string(), "btn_south".to_string()],
            "the section header spells its whole chord"
        );
        assert!(lb.secs[0].lines.iter().any(|o| o.text == "btn_north"), "and its effect: {:?}", lb.secs[0].lines);
        assert!(
            south.secs[0].lines.iter().any(|o| o.text == "btn_north"),
            "every pin of the chord shows the mapping it is part of"
        );
    }

    /// The switch thresholds: a button lights, a stick only past 20 %,
    /// a trigger only past 10 %, gyro never - drift must not steal the view.
    #[test]
    fn the_view_follows_deliberate_input_not_drift() {
        let dev = "gilrs:p:0";
        let mut sig = HashMap::new();
        sig.insert((dev.to_string(), "btn_south".to_string()), Signal::Bool(true));
        sig.insert((dev.to_string(), "left_stick".to_string()), Signal::Vec2(glam::Vec2::new(0.15, 0.0)));
        sig.insert((dev.to_string(), "left_trigger".to_string()), Signal::Float(0.15));
        sig.insert((dev.to_string(), "gyro_x".to_string()), Signal::Float(9.0));
        assert!(pin_fired(&sig, dev, "btn_south", None, None));
        assert!(!pin_fired(&sig, dev, "left_stick", None, None), "15 % is drift");
        assert!(pin_fired(&sig, dev, "left_trigger", None, None), "15 % of a trigger is a pull");
        assert!(!pin_fired(&sig, dev, "gyro_x", None, None), "motion never picks");
        assert_eq!(active_pad(&sig, &[dev.to_string()]).as_deref(), Some(dev));

        // A drifting pad (gyro only) does not pick at all.
        let mut drift = HashMap::new();
        drift.insert((dev.to_string(), "accel_z".to_string()), Signal::Float(1.0));
        drift.insert((dev.to_string(), "left_stick".to_string()), Signal::Vec2(glam::Vec2::new(0.1, 0.0)));
        assert_eq!(active_pad(&drift, &[dev.to_string()]), None);
    }

    /// An untouched Response Curve (no authored points) earns no thumbnail: a
    /// chip full of invented identity diagonals is what the user called
    /// "random static curve".
    #[test]
    fn an_unauthored_curve_gets_no_thumbnail() {
        let bare = node("module.automap_response_curve", true, true, serde_json::json!({}));
        assert!(curve_thumb(&bare, 0, vec![0]).is_none());
        let authored = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]] }),
        );
        let th = curve_thumb(&authored, 0, vec![0]).expect("authored");
        assert_eq!(th.pts.len(), 3);
    }

    /// Pins and parts rhyme but do not match: "btn_paddle_l1" is part
    /// "paddle1", "mouse_left" is the "touchpad". The join is a table, not
    /// hope. The SDL-fork models (a Steam Controller) name the face buttons
    /// a/b/x/y_button while the bus spells them south/east/west/north, and
    /// the three-dot button is `btn_capture` on the part `misc1`.
    #[test]
    fn pins_find_their_parts_through_the_alias_table() {
        for (pin, part) in [
            ("btn_paddle_l1", "paddle1"),
            ("btn_paddle_r2", "paddle4"),
            ("mouse_left", "touchpad"),
            ("mouse_right", "touchpad"),
            ("btn_lb", "left_shoulder"),
            ("btn_rb", "right_shoulder"),
            ("btn_west", "west_button"),
            ("btn_south", "a_button"),
            ("btn_east", "b_button"),
            ("btn_north", "y_button"),
            ("btn_capture", "misc1"),
            ("btn_lt_dig", "left_trigger"),
            ("btn_ls", "left_stick_cap"),
            ("btn_start", "start_button"),
        ] {
            assert!(part_matches(part, pin), "{pin} should join {part}");
        }
        assert!(!part_matches("gyro_2d", "orientation"), "no part for a pin the shell has no key for");
        assert!(!part_matches("left_trigger", "gyro_2d"));
    }

    /// The lit accent: the style's hue at full brightness and 85 % saturation
    /// (the theme's accent is tuned for panels, not for a chip over a game);
    /// the fired line's halo is the same hue at a third of the brightness -
    /// a dark tone of the highlight, not the black that reads as a hole.
    #[test]
    fn the_lit_accent_is_the_pure_hue_and_the_halo_its_dark_tone() {
        let a = lit_accent(Color32::from_rgb(0, 0, 255));
        assert_eq!(a, Color32::from_rgb(38, 38, 255), "{a:?}");
        // A gray accent has no hue to keep: it stays as themed.
        assert_eq!(lit_accent(Color32::from_gray(120)), Color32::from_gray(120));
        let h = dark_accent(a);
        assert!(h.b() > 40 && h.b() < 110 && h.r() < 30, "dark blue, not black: {h:?}");
        assert_eq!(h.a(), 165);
    }
}
