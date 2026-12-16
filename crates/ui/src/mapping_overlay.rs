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
            accent: v.selection.bg_fill,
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
    let accent = Skins::of(&ctx).accent;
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
/// (`last_out[5]`, the same value its own preview draws), in view basis.
fn dof_quat(snarl: &Snarl<NodeData>, dof: NodeId) -> Option<Quat> {
    snarl
        .get_node(dof)
        .and_then(|n| n.extra.last_out.get(5).copied().flatten())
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
        if n.value.module_id == "processing.gyro_3dof" {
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
        if n.value.module_id == "processing.gyro_3dof" {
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
fn part_for_pin<'a>(parts: &'a [model::callback::PartData], pin: &str) -> Option<&'a model::callback::PartData> {
    let n = pin.to_ascii_lowercase();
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
    const ALIASES: &[(&str, &[&str])] = &[
        ("btn_paddle_l1", &["paddle1", "back_left"]),
        ("btn_paddle_l2", &["paddle2", "back_left_low"]),
        ("btn_paddle_r1", &["paddle3", "back_right"]),
        ("btn_paddle_r2", &["paddle4", "back_right_low"]),
        ("btn_lb", &["left_shoulder", "left_bumper"]),
        ("btn_rb", &["right_shoulder", "right_bumper"]),
        ("btn_lt_dig", &["left_trigger"]),
        ("btn_rt_dig", &["right_trigger"]),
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
        ("touch2_xy", &["touchpad"]),
        ("touch1_x", &["touchpad"]),
        ("touch1_y", &["touchpad"]),
        ("touch2_x", &["touchpad"]),
        ("touch2_y", &["touchpad"]),
        ("btn_start", &["start_button"]),
        ("btn_back", &["back_button", "select_button"]),
        ("btn_guide", &["guide_button"]),
        ("btn_misc1", &["misc1"]),
        ("btn_misc2", &["misc2"]),
        ("dpad_x", &["dpad_right", "dpad_left"]),
        ("dpad_y", &["dpad_down", "dpad_up"]),
    ];
    let names: &[&str] = ALIASES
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
/// that lands on a DS4 reads with Cross glyphs, not raw ids).
#[derive(Debug, Clone)]
struct OutLine {
    text: String,
    color: Option<Color32>,
    pin: bool,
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
    /// The curve runs on signed inputs (authored points below 0), so the thumb
    /// shows -1..1; everything else previews on the absolute 0..1 the cards
    /// draw on.
    bipolar: bool,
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
}

/// The thumb read off a Response Curve module's params (read-only: a preview
/// never initialises a node it does not own). `None` for a curve the user has
/// never set: an untitled 0..1 identity is not a preview of anything, and a
/// chip full of invented diagonals is worse than no chip. Only a real, authored
/// curve earns a thumbnail.
fn curve_thumb(n: &NodeData, node: usize) -> Option<CurveThumb> {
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
    // A curve authored with points below zero is bipolar (the graph's own
    // reading); anything else previews in absolute 0..1 - drawing a unipolar
    // curve on the module's -1..1 range params squashes it into a corner and
    // reads as a flat line.
    let bipolar = pts.iter().any(|p| p[0] < 0.0 || p[1] < 0.0);
    let (n0, n1) = (f("in_min", -1.0), f("in_max", 1.0));
    let (i0, i1, o0, o1) = if bipolar {
        (n0, n1, f("out_min", -1.0), f("out_max", 1.0))
    } else {
        (0.0, 1.0, 0.0, 1.0)
    };
    Some(CurveThumb {
        node,
        pts,
        biases,
        i0,
        i1,
        o0,
        o1,
        bipolar,
        threshold: None,
        norm1: n1,
        scale_t: f("scale_t", 0.0),
        trail_ms: f("trail_ms", 300.0).max(0.0) as u32,
    })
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
                bipolar: false,
                threshold,
                norm1: 1.0,
                scale_t: 0.0,
                trail_ms: 300,
            }),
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
            bipolar: false,
            threshold,
            norm1: 1.0,
            scale_t: 0.0,
            trail_ms: 300,
        }),
        threshold,
    )
}

fn paint_curve(
    p: &egui::Painter,
    ctx: &egui::Context,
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
    if let Some((bpts, bbiases, col)) = crate::layers::curve_tint(ctx, c.node, &c.pts, &c.biases) {
        p.add(Shape::line(sampled(&bpts, &bbiases), Stroke::new(2.0_f32, col)));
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
    let at = |x: f32| flexinput_engine::sample_curve(&c.pts, x, &c.biases).clamp(c.o0, c.o1);
    let Some(raw) = live else { return };
    // The dot rides the same scaled domain the graph draws on: `scale_t` is
    // the graph's Log/Exp squeeze, and it maps the raw share of the input
    // range into graph x exactly as the module graph's channel dot does.
    let gx = if c.bipolar {
        let n = ((raw - c.i0) / sx * 2.0 - 1.0).clamp(-1.0, 1.0);
        n.signum() * flexinput_engine::curve_scale(n.abs(), c.scale_t)
    } else {
        flexinput_engine::curve_scale(
            (raw.abs() / c.norm1.max(1e-3)).clamp(0.0, 1.0),
            c.scale_t,
        )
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
}

/// Where the gyro's outputs finally land, and the response curves on the way.
/// A pass-through chain (Combiner, Fork, Remapper, Response Curve, sub-patch
/// inlet) is walked to its ends; a 3D view is a picture, not a destination, so
/// it is skipped. The names are the ones that mean something held over a pad:
/// the virtual pad a native gyro lands on, the mouse and the RWS scale, keys.
fn dof_targets(
    snarl: &Snarl<NodeData>,
    dof: NodeId,
    reg: &HashMap<String, LayerInfo>,
    pops: &[Pop<'_>],
) -> (Vec<OutLine>, Vec<CurveThumb>) {
    let mut rows = Vec::new();
    let mut curves = Vec::new();
    // The gyro's space, named first: the mode this 3DOF turns the pad's turns
    // with (Pointer/Steering and the axis family - the same pair the module's
    // body shows).
    if let Some(n) = snarl.get_node(dof) {
        let family = n.params.get("family").and_then(|v| v.as_str()).unwrap_or("pointer");
        let axis = n
            .params
            .get("axis")
            .or_else(|| n.params.get("mode"))
            .and_then(|v| v.as_str())
            .unwrap_or("pitch_yaw");
        rows.push(OutLine {
            text: format!(
                "Space · {} · {}",
                if family == "steering" { "Steering" } else { "Pointer" },
                crate::canvas::viewer::gyro_body::gyro_axis_label(axis)
            ),
            color: None,
            pin: false,
        });
    }
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: true };
    let nouts = snarl.get_node(dof).map(|n| n.outputs.len()).unwrap_or(0);
    for o in 0..nouts {
        walk_out(snarl, dof, o, 0, pops, "gyro_2d", &mut w);
    }
    (rows, curves)
}

/// The RWS line: the number that means something to the hand - the Real
/// World Scale sensitivity (a multiple of the calibrated 1:1 turn). The
/// `scale` param is the per-device calibration constant; 11 dots per degree
/// is not a sensitivity anyone chose.
fn rws_mouse_row(params: &HashMap<String, serde_json::Value>) -> String {
    let f = |k: &str| params.get(k).and_then(|v| v.as_f64());
    let v = f("rws").filter(|x| (*x - 1.0).abs() > 1e-3).or_else(|| f("scale"));
    format!("Mouse · RWS{}", v.map(|s| format!(" · {s:.0}")).unwrap_or_default())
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

/// The RWS settings that are not at their defaults - the sensitivity, the aim
/// mode, the stick speed, the V/H biases, source suppression, and (for a flick
/// card) the flick's own stick, output and feel. The overlay exposes what the
/// module's body shows as set, and stays silent about the rest.
fn rws_settings(params: &HashMap<String, serde_json::Value>, flick: bool) -> Vec<String> {
    let f = |k: &str| params.get(k).and_then(|v| v.as_f64());
    let s = |k: &str| params.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let mut out = Vec::new();
    if let Some(v) = f("rws").filter(|x| (*x - 1.0).abs() > 1e-3) {
        out.push(format!("RWS scale {}", num(v)));
    }
    if flick {
        if params.get("stick_aim_enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
            match f("stick_aim_rws").filter(|x| (*x - 1.0).abs() > 1e-3) {
                Some(a) => out.push(format!("Stick aim ×{}", num(a))),
                None => out.push("Stick aim".into()),
            }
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
    if let Some(m) = e.get("mode").and_then(|v| v.as_str()).filter(|m| *m != "down") {
        out.push(format!("press · {m}"));
    }
    if let Some(w) = e.get("window_ms").and_then(|v| v.as_f64()) {
        out.push(format!("time gap {} ms", num(w)));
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
    let push = |rows: &mut Vec<OutLine>, text: String, color: Option<Color32>, pin: bool| {
        if !rows.iter().any(|l| l.text == text) {
            rows.push(OutLine { text, color, pin });
        }
    };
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
                // the signal flowing through it, so it previews on every chain
                // that crosses it.
                let named = t.params.get("am_curve_pin").and_then(|v| v.as_str());
                if named.is_none_or(|p| p == pin) {
                    if let Some(th) = curve_thumb(t, c.node.0) {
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
                        ),
                        None => push(
                            w.rows,
                            format!("◈ {} · {}", row.id, row.action.verb()),
                            None,
                            false,
                        ),
                    }
                }
            }
            "device.sink" => {
                // A chip shows the mapping's own effects, not where the bus
                // finally lands (the pass-through every pin shares is not
                // news). The gyro widget asks where things land, so it says -
                // and says the device's NAME, the one the canvas module wears,
                // not its internal id.
                if w.widget {
                    let id = t.params.get("device_id").and_then(|v| v.as_str()).unwrap_or("pad");
                    let dev = if t.display_name.is_empty() || t.display_name == t.module_id {
                        id
                    } else {
                        t.display_name.as_str()
                    };
                    push(w.rows, format!("Native pass-through → {dev}"), None, false);
                }
            }
            // The RWS: the widget names the mouse route and the module's
            // non-default settings. A chip's chain passes through silently -
            // the RWS is not where the pin's mapping lands, and the bus
            // riding Device→Map is every pin's ride, not this pin's mouse.
            "processing.rws" => {
                if w.widget {
                    push(w.rows, rws_mouse_row(&t.params), None, false);
                    for p in rws_settings(&t.params, false) {
                        push(w.rows, p, None, false);
                    }
                }
                for o in 0..t.outputs.len() {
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
                push(w.rows, "Keys / mouse / midi · mapped".into(), None, false)
            }
            _ => {
                for o in 0..t.outputs.len() {
                    walk_out(snarl, c.node, o, depth + 1, pops, pin, w);
                }
            }
        }
    }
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
            if let Some(th) = curve_thumb(n, node.0) {
                curves.push(th);
            }
        }
        // The RWS flick card: the pin named in `flick_stick` becomes the
        // mouse through this module. The chip's header already draws the
        // mouse-move glyph, so the card's own statement is its settings.
        if list == "flick_stick" {
            for p in rws_settings(&n.params, true) {
                rows.push(OutLine { text: p, color: None, pin: false });
            }
        }
    }
    let mut w = Walk { reg, rows: &mut rows, curves: &mut curves, widget: false };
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
    fired: bool,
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
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (ri, r) in map.routes.iter().enumerate() {
        if r.cards.is_empty() {
            continue;
        }
        let key = dig_base(&r.pin).unwrap_or(&r.pin).to_string();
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
                push_line(&mut lines, OutLine { text: "mouse_move".into(), color: None, pin: true });
            }
            // The chain's effects (layer activations, key actions) and, for a
            // flick card, the Mouse line and the RWS's non-default settings.
            let (chain, ccurves) = card_chain(top, &c.path, reg, c.spout, &r.pin, c.list);
            for line in chain {
                push_line(&mut lines, line);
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
                    },
                );
            }
            // The card's press mode, timings and flags - its own words.
            if let Some(e) = card_entry(top, &c.path, c) {
                for t in entry_settings(e) {
                    push_line(&mut lines, OutLine { text: t, color: None, pin: false });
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
                        },
                    );
                    for s in &info.rows {
                        push_line(
                            &mut lines,
                            OutLine { text: s.clone(), color: Some(info.color), pin: false },
                        );
                    }
                }
            }
            // The section lights on its own gate: every pin of its chord
            // active, the analog ones past this mapping's threshold.
            let fired = c
                .ins
                .iter()
                .all(|p| pin_fired(signals, &map.dev, p, cthr, curve.as_ref()));
            secs.push(Sec {
                pins: if digital { vec![key.clone()] } else { c.ins.clone() },
                ins: c.ins.clone(),
                digital,
                lines,
                curve,
                thr: cthr,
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
        // A section that lands nowhere and shapes nothing is not a mapping:
        // a digital trigger tapped off into a logic module that drives nothing
        // stays off the chip, and a pin left with no section is unmapped.
        let secs: Vec<Sec> = merged.into_iter().filter(|s| !s.lines.is_empty() || s.curve.is_some()).collect();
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
            if let Some(th) = curve_thumb(&n.value, id.0) {
                return Some(th);
            }
        }
    }
    None
}

/// Split the chips between the columns and place them top-down, dropping what
/// no longer fits.
///
/// ⭐ Side follows the part: a chip joins the column on the side its input is on
/// as the pad is currently turned, and within a column the chips go in anchor
/// order top-to-bottom - the part at the top feeds the top chip - so the leader
/// lines cannot cross. (Sorting by name is what made them cross.)
fn layout_chips(chips: &mut [Chip], left: Rect, right: Rect, center_x: f32) {
    for (i, c) in chips.iter_mut().enumerate() {
        c.side = match c.anchor {
            Some(a) => (a.x >= center_x) as u8,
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
        DestKind::Pad => OutLine { text: d.id.clone(), color: None, pin: true },
        DestKind::Midi => OutLine { text: format!("♪ {}", midi_tail(&d.id)), color: None, pin: false },
        DestKind::Layer => match flexinput_core::layers::parse_layer_pin(&d.id) {
            Some((id, action)) => match reg.get(id) {
                Some(info) => OutLine {
                    text: format!("◈ {} · {}", info.label, action.verb()),
                    color: Some(info.color),
                    pin: false,
                },
                None => OutLine {
                    text: format!("◈ {id} · {}", action.verb()),
                    color: None,
                    pin: false,
                },
            },
            None => OutLine {
                text: format!("◈ {}", layer_tail(&d.id)),
                color: None,
                pin: false,
            },
        },
        DestKind::Macro => OutLine { text: format!("⇄ {}", d.id), color: None, pin: false },
        DestKind::Mouse => OutLine {
            text: format!("↦ {}", mouse_tail(&d.id)),
            color: None,
            pin: false,
        },
        DestKind::Other => OutLine { text: d.id.clone(), color: None, pin: false },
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
/// mouse glyph), anything else as text.
fn paint_effect(p: &egui::Painter, ctx: &egui::Context, o: &OutLine, at: &At, out_skin: Skin, s: &Skins) {
    let col = o.color.unwrap_or(s.text);
    if o.pin {
        paint_chord_chip_tinted(
            p,
            ctx,
            at.glyph_top,
            at.glyph_h,
            crate::canvas::remapper_icons::bus_glyph_pin(&o.text),
            out_skin,
            col,
        );
    } else {
        p.text(
            at.text_at,
            Align2::LEFT_CENTER,
            truncate(&o.text, at.max_chars),
            FontId::proportional(OUT_FONT),
            col,
        );
    }
}

fn paint_chip(
    ctx: &egui::Context,
    p: &egui::Painter,
    c: &Chip,
    skin: Skin,
    out_skin: Skin,
    s: &Skins,
    live: Option<f32>,
) {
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
            let dg = p.layout_no_wrap(" digital".to_string(), FontId::proportional(TAG_FONT), tint);
            p.galley(
                Pos2::new(hx + 2.0, y + CHIP_H * 0.5) - dg.size() * 0.5 * Vec2::X,
                dg.clone(),
                tint,
            );
            hx += dg.size().x + 8.0;
        }
        if !sec.lines.is_empty() {
            let ag = p.layout_no_wrap("→".to_string(), FontId::proportional(OUT_FONT + 3.0), s.text);
            p.galley(
                Pos2::new(hx + 2.0, y + CHIP_H * 0.5 - ag.size().y * 0.10) - ag.size() * 0.5 * Vec2::X,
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
            paint_curve(p, ctx, r, th, live, &c.pin);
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
    p.add(Shape::Path(PathShape::line(pts.clone(), Stroke::new(HALO_W, HALO))));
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
    widget: Option<(Vec<OutLine>, Vec<CurveThumb>)>,
    total: usize,
    out_dev: Option<String>,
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

/// The header bar: pad picker dropdown and the status line. Deterministic per
/// screen, so the passthrough hit-test can aim at it before it is drawn.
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

    // The wiring walk and every chip's sections depend only on the graph, the
    // layers and the params - not on the signals. Walking every card's chain
    // and the whole bus each frame is this overlay's heavy CPU cost, so the
    // answer is cached and rebuilt only when that fingerprint moves; the live
    // signals light the sections and move the anchors every frame, which is
    // cheap. The gyro widget grows to fit what it has to say, and the plate
    // squares up above it.
    let fp = params_fp(snarl);
    let cached = ctx.data(|d| d.get_temp::<TopoCache>(topo_id()));
    let (mut chips, widget, total, out_dev) = match cached.filter(|c| {
        c.live == live && c.active == active && c.layers == tab.canvas.layers && c.params_fp == fp && c.dev == dev
    }) {
        Some(c) => (c.chips, c.widget, c.total, c.out_dev),
        None => {
            let map = match mapping_routes::pad_map(&live, &live, &active, &dev) {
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
            let widget = dof.as_ref().map(|(ds, di, pops)| dof_targets(ds, *di, &reg, pops));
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
                        total,
                        out_dev: out_dev.clone(),
                    },
                )
            });
            (chips, widget, total, out_dev)
        }
    };
    // Each frame's lighting: every pin of a section's own chord active, the
    // analog ones past that mapping's gate, on the curve that shapes them.
    for c in chips.iter_mut() {
        for sec in c.secs.iter_mut() {
            sec.fired = sec
                .ins
                .iter()
                .all(|p| pin_fired(signals, &dev, p, sec.thr, sec.curve.as_ref()));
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
    });
    let wgh = widget
        .as_ref()
        .map(|(rows, curves)| {
            (64.0 + rows.len().min(10) as f32 * (LINE_H + 2.0) + if curves.is_empty() { 0.0 } else { 62.0 })
                .clamp(210.0, 560.0)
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
        // click-through, so the game keeps the mouse.
        #[cfg(target_os = "linux")]
        {
            overlay::set_input_rects(vctx, Some(vec![plate, header_bar(vctx.content_rect())]));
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
                    plate.expand(4.0).contains(c)
                        || bar_prev.is_some_and(|b| b.expand(3.0).contains(c))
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
                let bar = header_bar(screen);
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

                // The drag orbits the pad: yaw about the view axis, pitch about
                // the camera's. Double-click puts it back.
                let resp = ui.interact(
                    plate,
                    str_id("fxi_mappings_drag", &dev2),
                    Sense::click_and_drag(),
                );
                let mut orb = vctx
                    .data(|d| d.get_temp::<[f32; 2]>(orbit_id(&dev2)))
                    .unwrap_or([0.0, 0.0]);
                if resp.dragged() {
                    let dd = resp.drag_delta();
                    orb[0] -= dd.x * 0.01;
                    orb[1] = (orb[1] + dd.y * 0.01).clamp(-1.4, 1.4);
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
                let cam_pitch = pitch + orb[1];
                let orient = match pose {
                    // The gyro's pose - already in view basis - spun by the
                    // drag about the view axis.
                    Some(q) => Quat::from_rotation_z(orb[0]) * q,
                    None => Quat::from_rotation_z(orb[0]) * Quat::from_rotation_x(pitch),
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
                layout_chips(&mut chips, lft, rgt, plate.center().x);
                for c in &chips {
                    paint_line(&p, c, &s);
                }
                // The gyro readout, at the foot of the screen where it cannot
                // obscure the model: the 3DOF module's own orientation view -
                // the preview its body draws, on the pad the module traces
                // through its sub-patch inlet (the parent chain, so the model
                // and icon are that pad's, not the first one on disk) - its
                // outputs' destinations in a second column beside it, and the
                // response curves on the way previewed under them. The widget
                // is its own tooltip: no line runs to it, the columns stay
                // clear for the pad's inputs, and leader lines that cross it
                // pass behind its plate.
                if let (Some((rows, tcurves)), Some((ds, di, pops))) = (widget.as_ref(), dof.as_ref()) {
                    let gh = wgh;
                    let gw = 720.0f32.min(screen.width() - 24.0);
                    let gr = Rect::from_center_size(
                        Pos2::new(screen.center().x, screen.max.y - GAP - gh * 0.5),
                        Vec2::new(gw, gh),
                    );
                    s.plate(&p, gr, 14.0, s.edge);
                    let pv = Rect::from_min_size(
                        gr.min + Vec2::new(10.0, 10.0),
                        Vec2::new((gw * 0.42).min(300.0), gh - 20.0),
                    );
                    with_glow_parents(pops, 0, None, |par| {
                        let _ = ui.scope_builder(egui::UiBuilder::new().max_rect(pv), |ui| {
                            render_gyro_preview_pinned(*di, ui, ds, pv.size(), par, None);
                        });
                    });
                    let cx = pv.max.x + 18.0;
                    p.text(
                        Pos2::new(cx, gr.min.y + 14.0),
                        Align2::LEFT_TOP,
                        "Gyro drives",
                        FontId::proportional(TAG_FONT),
                        s.weak,
                    );
                    let mut ry = gr.min.y + 40.0;
                    for o in rows.iter().take(10) {
                        p.text(
                            Pos2::new(cx, ry + LINE_H * 0.5),
                            Align2::LEFT_CENTER,
                            truncate(&o.text, 52),
                            FontId::proportional(OUT_FONT),
                            o.color.unwrap_or(s.text),
                        );
                        ry += LINE_H + 2.0;
                    }
                    // One curve, not a row of them: the X and Y branches of a gyro
                    // bus usually carry the same shape twice, and the answer the
                    // hand needs is the one a layer bends - that one, at full width.
                    let one = tcurves
                        .iter()
                        .find(|t| crate::layers::curve_tint(vctx, t.node, &t.pts, &t.biases).is_some())
                        .or_else(|| tcurves.first());
                    if let Some(th) = one {
                        let w = (gr.max.x - cx - 12.0).clamp(150.0, 340.0);
                        let r = Rect::from_min_size(Pos2::new(cx, gr.max.y - 64.0), Vec2::new(w, 50.0));
                        paint_curve(&p, vctx, r, th, raw, "gyro_out");
                    }
                }
                let skin = skin_from_device_id(&dev2);
                // Pad outputs are drawn in the glyphs of the device they land
                // on: a bus arriving at a virtual DS4 reads as Cross, not as
                // the string "btn_south".
                let out_skin = out_dev
                    .as_deref()
                    .map(skin_from_device_id)
                    .unwrap_or(skin);
                for c in &chips {
                    let live = pin_mag(signals, &dev2, &c.pin);
                    paint_chip(vctx, &p, c, skin, out_skin, &s, live);
                }

                let mode = if pose.is_some() { "gyro" } else { "drag to turn" };
                let caption = format!(
                    "{remapped} of {total} inputs remapped  ·  {mode}  ·  Esc to close",
                );
                p.text(
                    Pos2::new(bar.min.x + 236.0, bar.center().y),
                    Align2::LEFT_CENTER,
                    caption,
                    FontId::proportional(CAPTION_FONT),
                    s.text,
                );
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
                    .map(|i| OutLine { text: format!("out{i}"), color: None, pin: true })
                    .collect(),
                curve: None,
                thr: None,
                fired,
            }],
            anchor: None,
            rect: Rect::NOTHING,
            side: 0,
            rank: 0,
            hidden: false,
        }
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
        let mut chips: Vec<Chip> = (0..80).map(|i| chip(&format!("pin{i}"), 1, false)).collect();
        layout_chips(&mut chips, l, r, 960.0);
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
        layout_chips(&mut chips, l, r, 960.0);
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
        let (rows, _) = dof_targets(
            &top.get_node(sub).unwrap().subpatch.as_ref().unwrap().snarl,
            dof,
            &HashMap::new(),
            &pops,
        );
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(
            texts.contains(&"Native pass-through → vpad"),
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
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: rws, input: 0 });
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
        let (rows, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        for want in ["Mouse · RWS · 22", "RWS scale 22"] {
            assert!(texts.iter().any(|t| t.contains(want)), "missing {want} in {texts:?}");
        }
        for ban in ["Stick aim", "Stick speed", "Stick V/H", "Gyro scale"] {
            assert!(!texts.iter().any(|t| t.contains(ban)), "{ban} is not the widget's news: {texts:?}");
        }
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
        let dof = s.insert_node(at(), node("processing.gyro_3dof", true, true, serde_json::json!({})));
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

        let (rows, curves) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Space · Pointer · Pitch+Yaw"), "the module's own space, named: {texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("Mouse · RWS") && t.contains("100")), "{texts:?}");
        assert!(texts.contains(&"Native pass-through → vpad"), "{texts:?}");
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
        let (rows, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.starts_with("Mouse · RWS") && t.contains("22")), "{texts:?}");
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
        let (rows, _) = dof_targets(&s, dof, &HashMap::new(), &[]);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"Native pass-through → vpad"), "the bus leaves the RWS and lands on the pad behind it: {texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("Mouse · RWS") && t.contains("22")), "{texts:?}");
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
        assert!(!th.bipolar, "a card curve is a 0..1 magnitude curve");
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
            bipolar: false,
            threshold: Some(0.6),
            norm1: 1.0,
            scale_t: 0.0,
            trail_ms: 300,
        };
        assert!(!pin_fired(&sig, dev, "left_trigger", Some(0.6), Some(&thumb)), "the gate is on the shaped output");
        assert!(pin_fired(&sig, dev, "left_trigger", Some(0.2), Some(&thumb)), "0.25 clears a 0.2 gate");

        let mut sig2 = HashMap::new();
        sig2.insert((dev.to_string(), "left_stick".to_string()), Signal::Vec2(glam::Vec2::new(0.15, 0.0)));
        assert!(!pin_fired(&sig2, dev, "left_stick", None, None), "15 % of a stick is drift");
        assert!(pin_fired(&sig2, dev, "left_stick", Some(0.1), None), "a mapping gating at 10 % lights at 15 %");
    }

    /// Previews sit on the scale the curve is authored on: absolute curves on
    /// 0..1 (drawing a 0..1 curve on the module's -1..1 range squashes it flat),
    /// curves with signed points on -1..1.
    #[test]
    fn a_curve_preview_sits_on_its_authored_scale() {
        let n = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]] }),
        );
        let th = curve_thumb(&n, 1).unwrap();
        assert!(!th.bipolar);
        assert_eq!((th.i0, th.i1), (0.0, 1.0), "absolute scale");

        let n = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[-1.0, -1.0], [0.0, 0.0], [1.0, 1.0]] }),
        );
        let th = curve_thumb(&n, 1).unwrap();
        assert!(th.bipolar);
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
        assert!(curve_thumb(&bare, 0).is_none());
        let authored = node(
            "module.automap_response_curve",
            true,
            true,
            serde_json::json!({ "points": [[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]] }),
        );
        let th = curve_thumb(&authored, 0).expect("authored");
        assert_eq!(th.pts.len(), 3);
    }

    /// Pins and parts rhyme but do not match: "btn_paddle_l1" is part
    /// "paddle1", "mouse_left" is the "touchpad". The join is a table, not
    /// hope.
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
            ("btn_lt_dig", "left_trigger"),
            ("btn_ls", "left_stick_cap"),
            ("btn_start", "start_button"),
        ] {
            assert!(part_matches(part, pin), "{pin} should join {part}");
        }
        assert!(!part_matches("gyro_2d", "orientation"), "no part for a pin the shell has no key for");
        assert!(!part_matches("left_trigger", "gyro_2d"));
    }
}
