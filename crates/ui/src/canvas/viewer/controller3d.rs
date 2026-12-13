//! 3D controller view node body: model/scheme plumbing, live animation
//! state, colour scheme save/load.

use super::*;

/// Trace the AutoMap bus from `src` back to the ORIGINATING physical device id,
/// for the 3D viewer's skin auto-detection. Unlike
/// `find_automap_device_id_for_viewer` (which returns injector keys like
/// `remap:` / `lean:` / `forksel:` for signal lookup), this always follows the
/// bus through every module to the real `device.source`, so auto-detect works
/// when the Device input is wired through a Remapper, Gyro 3DOF, Fork, etc., or
/// across sub-patch boundaries. Returns `None` if no device is reachable.
/// Re-express a device orientation from the canonical IMU basis into the
/// renderer's basis.
///
/// ⭐ **The two disagree about which way is up, and that renders as a completely
/// wrong rotation.** FlexInput's canonical IMU frame is Z-UP — the contract on
/// `flexinput_devices::gyro::HidReading` defines `z` as vertical, positive with
/// the controller lying flat and face up. This renderer's camera is built with
/// `Mat4::look_at_rh(.., Vec3::Y)`, so its world is Y-UP.
///
/// Applied without conversion, a yaw — a rotation about canonical Z — becomes a
/// rotation about the VIEWER's Z, which points at the camera. That is roll. It
/// was reported from hardware as
///
///   > when I do yaw rotation, it rolls both handles
///
/// and "both" is the tell: an IMU fault would differ between the halves, whose
/// sensors are mounted mirrored. A basis mismatch cannot.
///
/// The conversion is a change of basis, `q' = R q R⁻¹`, where `R` maps canonical
/// axes onto viewer axes:
///
/// ```text
///   canonical +z (up)      -> viewer +y (up)
///   canonical +x (forward) -> viewer -z (into the screen)
///   canonical +y (side)    -> viewer -x
/// ```
///
/// Signs chosen so `R` is a proper rotation (determinant +1) rather than a
/// reflection — a mirrored basis looks plausible while inverting every rotation
/// direction, which is a much harder fault to spot than an obvious one.
///
/// ❗ Belongs HERE, not in the device layer. The orientation pin feeds aim
/// modules too and they work in the canonical frame; rotating it at source to
/// suit one renderer would silently break everything else.
pub(crate) fn to_view_basis(q: glam::Quat) -> glam::Quat {
    flexinput_core::frames::canonical_to_viewer_quat(q)
}

/// Every physical device behind a bus, top port first. Only an AutoMap
/// Combiner has more than one: two Joy-Con halves combined are one assembly
/// to show — the Grip model, each pin read from whichever half has it.
pub(crate) fn controller3d_physical_devices(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapGlowParent<'_>>,
) -> Vec<(String, [f32; 2])> {
    if let Some(node) = snarl.get_node(src.node) {
        if node.module_id == "module.automap_combiner" {
            return node.inputs.iter().enumerate()
                .filter(|(_, p)| p.signal_type == SignalType::AutoMap)
                .filter_map(|(i, _)| snarl.in_pin(InPinId { node: src.node, input: i }).remotes.first().copied())
                .flat_map(|up| controller3d_physical_devices(snarl, up, parents))
                .collect();
        }
    }
    controller3d_trace(snarl, src, parents).unwrap_or_default()
}

/// The `processing.gyro_3dof` node feeding the bus at `src`, if the bus passes
/// through one. The 3DOF already integrates a pose for its Orientation output
/// (it publishes one for the graph to consume), so a viewer on the far side of
/// that bus needs no extra wire to see the pad turn: trace the Device input the
/// way the skin auto-detect does, and read the pose off the 3DOF's output
/// mirror - the same value its own preview draws.
///
/// Recurses the same cases as `controller3d_physical_devices`: a Combiner's
/// several AutoMap ports (the first 3DOF wins, top port first), a sub-patch's
/// outlet, popping back out through a `subpatch.inlet` - so a 3DOF reached
/// through a Remapper, a Fork, a Combiner, or across a sub-patch boundary is
/// found just as the device behind it is. `None` at a `device.source` (no 3DOF
/// in the chain) and on any dead end.
pub(crate) fn controller3d_3dof_node(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapGlowParent<'_>>,
) -> Option<NodeId> {
    let node = snarl.get_node(src.node)?;
    if node.module_id == "processing.gyro_3dof" {
        return Some(src.node);
    }
    if node.module_id == "module.automap_combiner" {
        return node.inputs.iter().enumerate()
            .filter(|(_, p)| p.signal_type == SignalType::AutoMap)
            .filter_map(|(i, _)| snarl.in_pin(InPinId { node: src.node, input: i }).remotes.first().copied())
            .find_map(|up| controller3d_3dof_node(snarl, up, parents));
    }
    controller3d_3dof_trace(snarl, src, parents)
}

/// The traced devices' ids, and the stick deadzones to show: each stick's from
/// the device that has that stick — the left from the first device that isn't
/// a right Joy-Con, the right from the first that isn't a left one.
pub(crate) fn controller3d_devices_and_deadzone(traced: Vec<(String, [f32; 2])>) -> (Vec<String>, [f32; 2]) {
    use crate::canvas::remapper_icons::{joycon_half, JoyConHalf};
    let left = traced.iter().find(|(d, _)| joycon_half(d) != Some(JoyConHalf::Right)).map(|(_, z)| z[0]);
    let right = traced.iter().find(|(d, _)| joycon_half(d) != Some(JoyConHalf::Left)).map(|(_, z)| z[1]);
    let dz = [left.unwrap_or(0.1), right.unwrap_or(0.1)];
    (traced.into_iter().map(|(d, _)| d).collect(), dz)
}

fn controller3d_trace(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapGlowParent<'_>>,
) -> Option<Vec<(String, [f32; 2])>> {
    let node = snarl.get_node(src.node)?;
    match node.module_id.as_str() {
        // Returns the device id + the source's stick deadzones (left, right —
        // the right stick's own `deadzone_r` when it has one), so the viewer
        // shows the same post-deadzone stick deflection the engine feeds the
        // graph. 0.1 mirrors the engine default for an omitted param.
        "device.source" => {
            let left = node
                .params
                .get("deadzone")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.1) as f32;
            let right = node.params.get("deadzone_r").and_then(|v| v.as_f64())
                .map(|v| v as f32).unwrap_or(left);
            let dz = [left, right];
            node.params
                .get("device_id")
                .and_then(|v| v.as_str())
                .map(|s| vec![(s.to_string(), dz)])
        }
        "subpatch" => {
            // Descend through the outlet feeding this output pin.
            let sp = node.subpatch.as_ref()?;
            let outlet_id: NodeId = sp
                .snarl
                .nodes_ids_data()
                .find(|(_, n)| {
                    n.value.module_id == "subpatch.outlet"
                        && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                            == Some(src.output as u64)
                })
                .map(|(id, _)| id)?;
            let outlet_in = sp.snarl.in_pin(InPinId { node: outlet_id, input: 0 });
            let inner_upstream = *outlet_in.remotes.first()?;
            let frame = AutomapGlowParent { snarl, subpatch_node_id: src.node, prev: parents };
            Some(controller3d_physical_devices(&sp.snarl, inner_upstream, Some(&frame)))
        }
        "subpatch.inlet" => {
            // Pop back out to the enclosing snarl through the matching inlet.
            let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
            let p = parents?;
            let outer_in = p.snarl.in_pin(InPinId { node: p.subpatch_node_id, input: pin_idx });
            let upstream = *outer_in.remotes.first()?;
            Some(controller3d_physical_devices(p.snarl, upstream, p.prev))
        }
        _ => {
            // Any other module carrying the bus: follow its first AutoMap input.
            let am_idx = node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap)?;
            let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
            let upstream = *in_pin.remotes.first()?;
            Some(controller3d_physical_devices(snarl, upstream, parents))
        }
    }
}

/// `controller3d_trace`'s twin, answering "is a 3DOF in this bus" instead of
/// "which device is at the end of it". Same cases, same way of crossing a
/// sub-patch boundary: a viewer inside a sub-patch reaches a 3DOF in the
/// enclosing canvas, and one outside reaches a 3DOF inside.
fn controller3d_3dof_trace(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapGlowParent<'_>>,
) -> Option<NodeId> {
    let node = snarl.get_node(src.node)?;
    match node.module_id.as_str() {
        // A bare device: no 3DOF upstream. The live `orientation` pin read is
        // the tier that covers this chain, not the walk.
        "device.source" => None,
        "subpatch" => {
            // Descend through the outlet feeding this output pin.
            let sp = node.subpatch.as_ref()?;
            let outlet_id: NodeId = sp
                .snarl
                .nodes_ids_data()
                .find(|(_, n)| {
                    n.value.module_id == "subpatch.outlet"
                        && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                            == Some(src.output as u64)
                })
                .map(|(id, _)| id)?;
            let outlet_in = sp.snarl.in_pin(InPinId { node: outlet_id, input: 0 });
            let inner_upstream = *outlet_in.remotes.first()?;
            let frame = AutomapGlowParent { snarl, subpatch_node_id: src.node, prev: parents };
            controller3d_3dof_node(&sp.snarl, inner_upstream, Some(&frame))
        }
        "subpatch.inlet" => {
            // Pop back out to the enclosing snarl through the matching inlet.
            let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
            let p = parents?;
            let outer_in = p.snarl.in_pin(InPinId { node: p.subpatch_node_id, input: pin_idx });
            let upstream = *outer_in.remotes.first()?;
            controller3d_3dof_node(p.snarl, upstream, p.prev)
        }
        _ => {
            // Any other module carrying the bus: follow its first AutoMap input.
            let am_idx = node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap)?;
            let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
            let upstream = *in_pin.remotes.first()?;
            controller3d_3dof_node(snarl, upstream, parents)
        }
    }
}

/// Shared 3D-viewer painter used by both the node body and pinned/overlay
/// instances. Draws the styled background, the model (cropped to the visible
/// area, tinted) or an error hint, and an optional outline into `full_rect`.
/// Does NOT allocate — the caller reserves `full_rect` first.
/// `instance` for this view, made its own when another view in this pass of this viewport
/// already drew with it. A module draws its model under one id wherever it's drawn - 3DOF
/// to 2D's preview under its node's - so the same module twice in view (pinned whole, and
/// its preview pinned beside it) shared the renderer's buffers: the second's camera drew
/// both, and the depth readback for the x-ray mapped its buffer before the copy into it was
/// submitted, which crashed the app. A repeat gets a key of its own, the same each frame
/// while the views are drawn in the same order.
fn view_instance(ctx: &egui::Context, instance: u64) -> u64 {
    let pass = ctx.cumulative_pass_nr();
    let id = egui::Id::new(("c3d_instances_this_pass", ctx.viewport_id()));
    ctx.data_mut(|d| {
        let (at, used) = d.get_temp_mut_or_default::<(u64, Vec<u64>)>(id);
        if *at != pass {
            *at = pass;
            used.clear();
        }
        let mut key = instance;
        let mut n: u64 = 0;
        while used.contains(&key) {
            n += 1;
            key = instance ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        used.push(key);
        key
    })
}

pub(crate) fn render_controller3d_core(
    ui: &mut egui::Ui,
    // Stable per-viewer id. ❗ GPU callback resources are a type-map SHARED by
    // every callback in a frame, so two viewers without distinct ids overwrite
    // each other's buffers and both render the last one prepared.
    instance: u64,
    full_rect: egui::Rect,
    resolved: &str,
    orientation: glam::Quat,
    bg: egui::Color32,
    outline: egui::Color32,
    outline_w: f32,
    scheme: [[f32; 4]; crate::model::N_GROUPS],
    global_alpha: f32,
    cam_pitch: f32,
    live: crate::model::ControllerLive,
    composite: f32,
) {
    use crate::model;
    let instance = view_instance(ui.ctx(), instance);
    match model::load_model_cached(resolved) {
        Some(m) => {
            ui.painter_at(full_rect).rect_filled(full_rect, 4.0, bg);
            // Crop to the visible area (egui clamps the GPU viewport to the
            // screen; painting the full-rect projection into the visible sub-rect
            // crops at the edge instead of squashing). `full_rect` still frames
            // the camera so the model keeps a stable size.
            let vis_rect = full_rect.intersect(ui.clip_rect());
            if vis_rect.width() > 1.0 && vis_rect.height() > 1.0 {
                model::paint_controller_model(
                    ui, instance, vis_rect, full_rect, m, orientation, scheme, global_alpha, cam_pitch,
                    live, composite,
                );
            }
            ui.ctx().request_repaint(); // live pose cadence
        }
        None => {
            let painter = ui.painter_at(full_rect);
            painter.rect_filled(full_rect, 4.0, egui::Color32::from_rgb(26, 20, 20));
            let msg = if model::models_base_dir().is_none() {
                "No models folder found\n(app/assets/models)".to_string()
            } else if resolved.is_empty() {
                "No controller models available".to_string()
            } else {
                format!("Couldn't load model:\n{resolved}")
            };
            painter.text(
                full_rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                crate::settings::ui_font(12.0),
                egui::Color32::from_rgb(210, 160, 160),
            );
        }
    }
    if outline_w > 0.0 {
        ui.painter_at(full_rect).rect_stroke(
            full_rect,
            4.0,
            egui::Stroke::new(outline_w, outline),
            egui::StrokeKind::Inside,
        );
    }
}

/// Default highlight accent for the 3D viewer (matches the Input Viewer's
/// default amber so the style swatches agree with what renders).
pub(crate) const C3D_DEFAULT_ACCENT: [u8; 4] = [255, 196, 90, 255];

/// Resolve `(bg, outline, outline_w, highlight_rgba)` for a 3D viewer from its
/// per-pin style override, falling back to the node body's defaults when unset.
/// (Model colours live in the per-node material scheme, not here; the highlight
/// is the style `accent`, returned with its alpha: the shader-space 0..1 RGB is
/// the colour and the alpha is the cap on how far it bleeds onto the part's own
/// colour — see [`crate::model::ControllerLive::highlight_alpha`].)
pub(crate) fn controller3d_style(
    ov: Option<&crate::canvas::node::IvStyleOverride>,
    body_accent: [u8; 4],
) -> (egui::Color32, egui::Color32, f32, [u8; 4]) {
    let c = |a: [u8; 4]| egui::Color32::from_rgba_unmultiplied(a[0], a[1], a[2], a[3]);
    match ov {
        Some(o) => (c(o.bg), c(o.outline), o.outline_px, o.accent),
        None => (
            egui::Color32::TRANSPARENT,          // bg: none, so the pad stands on whatever is behind it
            egui::Color32::from_rgb(70, 70, 75), // outline colour (only if width > 0)
            0.0,                                 // outline width (none by default)
            body_accent,
        ),
    }
}

/// The node body's highlight accent (`highlight_color`, an `[r,g,b,a]` param),
/// falling back to [`C3D_DEFAULT_ACCENT`]. The alpha is a setting (the
/// highlight's opacity cap), not decoration, so it is carried through.
pub(crate) fn c3d_body_accent(snarl: &Snarl<NodeData>, node_id: NodeId) -> [u8; 4] {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("highlight_color"))
        .and_then(|v| v.as_array())
        .and_then(|a| {
            if a.len() >= 3 {
                Some([
                    a[0].as_u64()? as u8,
                    a[1].as_u64()? as u8,
                    a[2].as_u64()? as u8,
                    a.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                ])
            } else {
                None
            }
        })
        .unwrap_or(C3D_DEFAULT_ACCENT)
}

/// The node's raw per-group X-ray colour map, as stored (`"trigger"` → `[r,g,b]`).
/// A pinned viewer merges its own override into this group by group, so a pin
/// that tints one button keeps the module's colours for the rest.
pub(crate) fn c3d_xray_colors_map(snarl: &Snarl<NodeData>, node_id: NodeId) -> serde_json::Map<String, serde_json::Value> {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("xray_colors"))
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// The node's per-group X-ray ghost colours (`xray_colors`, an object keyed
/// like `materials`: `"trigger"` → `[r,g,b]`). A group with no entry falls back
/// to the accent hue-rotated by its input class.
pub(crate) fn c3d_xray_colors(snarl: &Snarl<NodeData>, node_id: NodeId) -> crate::model::XrayColours {
    crate::model::material::xray_colors_from_map(&c3d_xray_colors_map(snarl, node_id))
}

/// The node's "use the X-ray colours as the highlight colours too" switch
/// (`xray_colors_visible`). Default off: it overrides the user's global accent
/// for the groups that have an X-ray colour, which is a deliberate opt-in.
pub(crate) fn c3d_xray_colors_visible(snarl: &Snarl<NodeData>, node_id: NodeId) -> bool {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("xray_colors_visible"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The node's X-ray ghost opacity floor and ceiling (`xray_opacity_min` /
/// `xray_opacity_max`, 0..1). Unset = the stock [`crate::model::XrayOpacity`].
pub(crate) fn c3d_xray_opacity(snarl: &Snarl<NodeData>, node_id: NodeId) -> crate::model::XrayOpacity {
    let get = |k: &str| {
        snarl
            .get_node(node_id)
            .and_then(|n| n.params.get(k).and_then(|v| v.as_f64()))
            .map(|v| v as f32)
    };
    crate::model::XrayOpacity {
        min: get("xray_opacity_min").unwrap_or(crate::model::XrayOpacity::default().min),
        max: get("xray_opacity_max").unwrap_or(crate::model::XrayOpacity::default().max),
    }
}

/// The trigger curve's hover text, shared by the module's row and a pin's
/// Inspector row (the box is generic and takes its tooltip from the caller).
pub(crate) const C3D_TRIGGER_CURVE_TIP: &str = "How brightly a trigger's pressed part lights over its pull, `pull ^ exponent`.\n\
     Bowing the curve up lifts SMALL pulls: a tenth of the travel reads as about\n\
     a third of the glow, which is where a lever first starts to matter. Straight\n\
     = linear; bowing down softens the low end. It drives the visible highlight, the\n\
     x-ray ghost's opacity and the release alike; the lever's own animation keeps the\n\
     raw pull. Drag to bend; Ctrl-click to type the number; double-click for the default.";

/// The node's trigger-pull exponent (`trigger_gamma`, 0.2..3.0, default 0.5):
/// the trigger's highlight reads `pull^gamma`, so a small pull shows. 1.0 is
/// the linear picture the viewer had before.
pub(crate) fn c3d_trigger_gamma(snarl: &Snarl<NodeData>, node_id: NodeId) -> f32 {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("trigger_gamma").and_then(|v| v.as_f64()))
        .map(|v| v as f32)
        .unwrap_or(C3D_DEFAULT_TRIGGER_GAMMA)
}

/// The node's "show the pads as the graph sees them" switch (`calibrated`):
/// sticks centred, radially scaled and deadzoned, and triggers remapped to
/// their calibrated travel, read through each pad's `PadCalibration` rather
/// than raw. Off = the stock raw reading.
pub(crate) fn c3d_calibrated(snarl: &Snarl<NodeData>, node_id: NodeId) -> bool {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("calibrated").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

/// Default light azimuth and elevation, in degrees: the direction the shader had
/// hardcoded (0.4, 0.8, 0.45) expressed as an angle around and above the pad, so
/// a module that never touches these draws exactly as it always did.
pub(crate) const C3D_DEFAULT_LIGHT_AZ: f32 = 41.6;
pub(crate) const C3D_DEFAULT_LIGHT_EL: f32 = 53.1;

/// The viewer's lighting and material settings (`light_az` / `light_el` /
/// `light_power` / `ambient` / `gloss` / `polish` / `detail` / `glyphs`),
/// written onto `live`.
///
/// The light direction is in the viewer's own frame (Y up, +Z toward the camera)
/// — which is the frame the shader's normals and `cam_pos` already live in, so
/// no orientation is folded in: a pad turned by its gyro sweeps its sheen
/// across itself under a lamp that stays where the user put it.
///
/// The four finish params are the model-wide BASE, and every group takes them
/// unless its `materials` entry carries a `@finish` override (the same map its
/// colour lives in — a material is one thing, edited in one place), so an
/// existing patch that sets `gloss` alone still glosses the whole pad.
pub(crate) fn c3d_apply_look(
    live: &mut crate::model::ControllerLive,
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model: &str,
) {
    let get = |k: &str, d: f64| {
        snarl
            .get_node(node_id)
            .and_then(|n| n.params.get(k).and_then(|v| v.as_f64()))
            .unwrap_or(d) as f32
    };
    let az = get("light_az", C3D_DEFAULT_LIGHT_AZ as f64).to_radians();
    let el = get("light_el", C3D_DEFAULT_LIGHT_EL as f64).to_radians();
    live.light_dir = [el.cos() * az.sin(), el.sin(), el.cos() * az.cos()];
    live.light_power = get("light_power", 1.0);
    live.ambient = get("ambient", 0.35);
    live.finish = c3d_node_finishes(snarl, node_id, model);
}

/// The finishes every group would draw with if the node carried no per-group
/// override: what the MODEL authors, with the section's model-wide pills applied
/// over it wherever they have actually been moved. A param that is absent is not
/// a user setting - it is the program's stock value - so it must not flatten a
/// model that shipped its own plastic; a param that is present is a choice about
/// the whole pad and reaches every group. This is what a material window calls
/// "the model's own" - the value a reset goes back to - and what a swatch
/// previews when it has no override of its own, so the tickbox the editor shows
/// is the switch the renderer actually has.
pub(crate) fn c3d_default_finishes(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model: &str,
) -> crate::model::material::Finishes {
    let mut fin = crate::model::material::default_finishes(model);
    let node = snarl.get_node(node_id);
    let moved = |k: &str| node.and_then(|n| n.params.get(k)).and_then(|v| v.as_f64());
    // One pill per field, named as the params name it - `detail` owns the artwork
    // share, and `glyphs` the printed marks, which is a switch rather than a
    // number.
    if let Some(v) = moved("gloss") {
        for f in fin.iter_mut() {
            f.gloss = v as f32;
        }
    }
    if let Some(v) = moved("polish") {
        for f in fin.iter_mut() {
            f.polish = v as f32;
        }
    }
    if let Some(v) = moved("detail") {
        for f in fin.iter_mut() {
            f.art = v as f32;
        }
    }
    if let Some(v) = node
        .and_then(|n| n.params.get("glyphs"))
        .and_then(|v| v.as_bool())
    {
        for f in fin.iter_mut() {
            f.marks = v;
        }
    }
    fin
}

/// The finishes every group of a node's renderer actually draws with: what the
/// MODEL's own palette authors, the section's model-wide pills over it wherever
/// they have been moved, and every `"<group>@finish"` override the node carries
/// last.
///
/// `c3d_apply_look` writes this onto the live state; the Inspector and a pinned
/// copy ask for it, because a material window has to know what a group falls back
/// to before it can offer to reset to that.
pub(crate) fn c3d_node_finishes(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model: &str,
) -> crate::model::material::Finishes {
    let mut fin = c3d_default_finishes(snarl, node_id, model);
    if let Some(mats) = snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("materials"))
        .and_then(|v| v.as_object())
    {
        c3d_apply_finishes(&mut fin, mats);
    }
    fin
}

/// The live pad calibrations the app publishes each frame (see `app.rs`), as a
/// The map key a group's finish override lives under, beside its colour. A
/// model's own `colors.fxcol` uses the same key for what it authors (see
/// `material::default_finishes`), so one shape carries both.
pub(crate) fn finish_key(g: crate::model::MaterialGroup) -> String {
    crate::model::material::finish_key(g)
}

/// Read one `materials` entry's finish override: a `[gloss, polish, art, marks]`
/// array under `"<group>@finish"`. `None` = the group has no override and keeps
/// the model's base. Components fall back to the base when absent, so a partially
/// written entry still reads.
pub(crate) fn read_finish(
    mats: &serde_json::Map<String, serde_json::Value>,
    g: crate::model::MaterialGroup,
    base: crate::model::material::Finish,
) -> Option<crate::model::material::Finish> {
    let arr = mats.get(&finish_key(g)).and_then(|v| v.as_array())?;
    Some(crate::model::material::finish_from_arr(arr, base))
}

/// Apply every `"<group>@finish"` override in a `materials` map onto a set of
/// finishes, leaving the groups with no entry at their current value.
pub(crate) fn c3d_apply_finishes(
    finish: &mut crate::model::material::Finishes,
    mats: &serde_json::Map<String, serde_json::Value>,
) {
    for &g in crate::model::material::MaterialGroup::ALL.iter() {
        let base = finish[g as usize];
        if let Some(f) = read_finish(mats, g, base) {
            finish[g as usize] = f;
        }
    }
}

/// A finish as it is written into the `materials` map. The four base fields come
/// first, so an older file still reads; the mark colour trails them and is left
/// off entirely when the print takes its tone from the part, which is the usual
/// case and keeps a hand-edited patch short.
pub(crate) fn finish_json(f: crate::model::material::Finish) -> serde_json::Value {
    if f.mark_col[3] == 0.0 {
        serde_json::json!([f.gloss, f.polish, f.art, f.marks])
    } else {
        serde_json::json!([
            f.gloss, f.polish, f.art, f.marks,
            f.mark_col[0], f.mark_col[1], f.mark_col[2], f.mark_col[3]
        ])
    }
}

/// Store (or clear) one group's finish override. A finish equal to the base the
/// group would have had anyway is stored as nothing at all, which is what keeps
/// a reset byte-identical to a patch that was never touched, and lets a
/// model-wide change reach a group the user only nudged once.
pub(crate) fn c3d_write_finish(
    mats: &mut serde_json::Map<String, serde_json::Value>,
    g: crate::model::MaterialGroup,
    base: crate::model::material::Finish,
    f: crate::model::material::Finish,
) {
    if f == base {
        mats.remove(&finish_key(g));
    } else {
        mats.insert(finish_key(g), finish_json(f));
    }
}

/// The live pad calibrations the app publishes each frame (see `app.rs`), as a
/// snapshot. Empty (no app, tests, the first frame) = every pad reads stock,
/// which is what `controller3d_live` falls back to per device.
pub(crate) fn pad_cals_now(ctx: &egui::Context) -> std::collections::HashMap<String, flexinput_engine::eval::PadCalibration> {
    let shared = ctx.data(|d| d.get_temp::<std::sync::Arc<std::sync::RwLock<std::collections::HashMap<String, flexinput_engine::eval::PadCalibration>>>>(egui::Id::new("fxi_pad_cals")));
    shared
        .and_then(|s| s.read().ok().map(|c| c.clone()))
        .unwrap_or_default()
}

/// Build the per-node material scheme (per-model default + per-group param
/// overrides) and overlay opacity for a 3D viewer node. Colours are converted to
/// the shader's 0..1 RGB; the fixed Mic colour is left at its default.
/// Default camera elevation (degrees above horizontal) — a 3/4 overhead view.
pub(crate) const C3D_DEFAULT_PITCH_DEG: f32 = 38.0;

/// Default trigger-pull exponent. A tenth of a pull reads as about a third of
/// the glow: the first part of a lever's travel is where it matters, and on the
/// linear scale it is nearly invisible.
pub(crate) const C3D_DEFAULT_TRIGGER_GAMMA: f32 = 0.5;

/// The node's effective u8 colour scheme: per-model default with the node's
/// `materials` param overrides applied. Shared by the shader-space converter
/// below and the inspector-strip publisher.
pub(crate) fn controller3d_scheme_rgb(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model_name: &str,
) -> crate::model::Scheme {
    let mut rgb = crate::model::default_scheme(model_name);
    if let Some(mats) = snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("materials"))
        .and_then(|v| v.as_object())
    {
        c3d_apply_materials(&mut rgb, mats);
    }
    rgb
}

/// Apply a `materials`-shaped map (`"group"` → `[r, g, b(, a)]`) onto a u8
/// scheme in place. Shared by the node scheme builder above and the per-pin
/// `IvStyleOverride::c3d_materials` override path.
pub(crate) fn c3d_apply_materials(
    rgb: &mut crate::model::Scheme,
    mats: &serde_json::Map<String, serde_json::Value>,
) {
    for (_, groups) in crate::model::material::ROWS {
        for &g in *groups {
            if let Some(arr) = mats.get(g.key()).and_then(|v| v.as_array()) {
                if arr.len() >= 3 {
                    rgb[g as usize] = [
                        arr[0].as_u64().unwrap_or(0) as u8,
                        arr[1].as_u64().unwrap_or(0) as u8,
                        arr[2].as_u64().unwrap_or(0) as u8,
                        arr.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                    ];
                }
            }
        }
    }
}

pub(crate) fn controller3d_scheme(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model_name: &str,
) -> ([[f32; 4]; crate::model::N_GROUPS], f32, f32) {
    controller3d_scheme_with(snarl, node_id, model_name, None)
}

/// Like `controller3d_scheme`, with a pin's `c3d_materials` override applied
/// over the node's shared scheme (missing groups fall through per group).
pub(crate) fn controller3d_scheme_with(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    model_name: &str,
    pin_mats: Option<&serde_json::Map<String, serde_json::Value>>,
) -> ([[f32; 4]; crate::model::N_GROUPS], f32, f32) {
    let mut rgb = controller3d_scheme_rgb(snarl, node_id, model_name);
    if let Some(m) = pin_mats {
        c3d_apply_materials(&mut rgb, m);
    }
    let node = snarl.get_node(node_id);
    let alpha = node
        .and_then(|n| n.params.get("overlay_alpha").and_then(|v| v.as_f64()))
        .unwrap_or(1.0) as f32;
    let cam_pitch = node
        .and_then(|n| n.params.get("cam_pitch").and_then(|v| v.as_f64()))
        .unwrap_or(C3D_DEFAULT_PITCH_DEG as f64) as f32;
    let mut out = [[0.0f32; 4]; crate::model::N_GROUPS];
    for i in 0..crate::model::N_GROUPS {
        out[i] = [
            rgb[i][0] as f32 / 255.0,
            rgb[i][1] as f32 / 255.0,
            rgb[i][2] as f32 / 255.0,
            rgb[i][3] as f32 / 255.0,
        ];
    }
    (out, alpha.clamp(0.0, 1.0), cam_pitch.to_radians())
}

/// The trigger pull's highlight response: `pull ^ gamma`, clamped. `gamma` 1 is
/// linear (the raw pull); below 1 lifts the low end, so a tenth of a lever's
/// travel reads as a third of the glow — the part of a pull where a lever first
/// matters, and what the linear scale made nearly invisible.
pub(crate) fn c3d_trigger_glow(pull: f32, gamma: f32) -> f32 {
    pull.clamp(0.0, 1.0).powf(gamma.max(0.05))
}

/// Smoothed highlight for one part: snaps up instantly, fades to zero over
/// roughly `tailoff` seconds. State is cached in egui temp memory per node+key.
pub(crate) fn c3d_glow(ctx: &egui::Context, node_uid: usize, key: &str, target: f32, tailoff: f32) -> f32 {
    let id = egui::Id::new(("c3d_glow", node_uid, key));
    let prev = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let v = if target >= prev {
        target
    } else {
        // ~4 time-constants to fade out over `tailoff` seconds.
        let rate = 4.0 / tailoff.max(0.05);
        prev + (target - prev) * (1.0 - (-rate * dt).exp())
    };
    ctx.data_mut(|d| d.insert_temp(id, v));
    v
}

/// Live input state driving the 3D model (touch dots, stick tilt, trigger pull,
/// button presses, and the fading active-input highlight) for the resolved
/// device. Reads the same live-signal pin keys the 2D input viewer uses; touch
/// is normalized via `pad_point_to_unit` (the codebase-standard mapping).
///
/// `devs` is every device behind the bus, top port first; each pin is read
/// from the first that has it, so combined Joy-Con halves show as one grip
/// (the L's stick and D-pad, the R's face buttons).
///
/// `calibrated` shows the pads as the GRAPH sees them rather than raw: each
/// device's `PadCalibration` (`cals`, from its `device.source` node) centres,
/// radially scales and deadzones the sticks and remaps the triggers to their
/// calibrated travel. Off, the viewer reads raw with its own radial deadzone.
pub(crate) fn controller3d_live(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
    ctx: &egui::Context,
    node_uid: usize,
    tailoff: f32,
    highlight: [f32; 3],
    deadzone: [f32; 2],
    capacitive_glow: f32,
    trigger_gamma: f32,
    calibrated: bool,
    cals: &std::collections::HashMap<String, flexinput_engine::eval::PadCalibration>,
) -> crate::model::ControllerLive {
    let mut live = crate::model::ControllerLive::default();
    live.highlight = highlight;
    if devs.is_empty() {
        return live;
    }
    let get = |pin: &str| devs.iter().find_map(|d| live_signals.get(&(d.clone(), pin.to_string())));
    // The device that carries `pin`, so its calibration is the right one.
    let dev_of = |pin: &str| devs.iter().find(|d| live_signals.contains_key(&((**d).clone(), pin.to_string()))).cloned();
    let cal_of = |pin: &str| -> flexinput_engine::eval::PadCalibration {
        dev_of(pin).and_then(|d| cals.get(&d).cloned()).unwrap_or_default()
    };
    let f = |pin: &str| get(pin).map(|s| s.as_float()).unwrap_or(0.0);
    let b = |pin: &str| get(pin).map(|s| s.as_bool()).unwrap_or(false);
    let has = |pin: &str| get(pin).is_some();

    // Touch dots (normalized, y already flipped by pad_point_to_unit), and how
    // hard each presses on a pad that senses it (a Steam Controller's: each
    // touch field is its own pad, with its own pressure). The sensor's own
    // scale, not the press pin, which tops out at the click the pad's
    // highlight already shows.
    for (k, (px, py, pa)) in [
        ("touch1_x", "touch1_y", "touch1_active"),
        ("touch2_x", "touch2_y", "touch2_active"),
    ]
    .into_iter()
    .enumerate()
    {
        if b(pa) {
            let (ux, uy) = flexinput_core::touchzones::pad_point_to_unit(f(px), f(py));
            live.touch[k] = Some(glam::Vec2::new(ux, uy));
            live.touch_pressure[k] = get(flexinput_core::automap::TOUCH_RAW_PRESSURE_PINS[k]).map(|s| s.as_float());
        }
    }

    // Sticks (Vec2 pin or split x/y), triggers (analog + digital fallback).
    // Raw mode reproduces the engine's radial deadzone (`apply_deadzone`) so the
    // model's tilt matches what the graph receives. Calibrated mode runs the
    // stick through the device's `PadCalibration` instead — centred, radially
    // scaled, deadzoned (its own centre/scale are what raw mode cannot see).
    let stick = |vec_pin: &str, xp: &str, yp: &str, deadzone: f32, right: bool| -> glam::Vec2 {
        let raw = if let Some(Signal::Vec2(v)) = get(vec_pin) {
            glam::Vec2::new(v.x, v.y)
        } else {
            glam::Vec2::new(f(xp), f(yp))
        };
        if calibrated {
            return cal_of(vec_pin).stick(right, raw);
        }
        let len = raw.length();
        if deadzone <= 0.0 || len <= 0.0 {
            raw
        } else if len < deadzone {
            glam::Vec2::ZERO
        } else {
            raw / len * ((len - deadzone) / (1.0 - deadzone).max(f32::EPSILON))
        }
    };
    live.left_stick = stick("left_stick", "left_stick_x", "left_stick_y", deadzone[0], false);
    live.right_stick = stick("right_stick", "right_stick_x", "right_stick_y", deadzone[1], true);
    live.left_stick_press = if b("btn_ls") { 1.0 } else { 0.0 };
    live.right_stick_press = if b("btn_rs") { 1.0 } else { 0.0 };
    // A trigger reads its raw travel, remapped into its calibrated range
    // [min,max] → [0,1] when `calibrated`; a digital-only pad falls back to
    // its button at full.
    let trigger = |pin: &str, right: bool| -> f32 {
        let v = f(pin);
        if calibrated {
            cal_of(pin).trigger(right, v)
        } else {
            v
        }
    };
    live.left_trigger = if has("left_trigger") { trigger("left_trigger", false) } else if b("btn_lt_dig") { 1.0 } else { 0.0 };
    live.right_trigger = if has("right_trigger") { trigger("right_trigger", true) } else if b("btn_rt_dig") { 1.0 } else { 0.0 };

    // Buttons keyed by MESH PART name → live pin (bool → 0/1).
    const BUTTON_PART_PINS: &[(&str, &str)] = &[
        ("a_button", "btn_south"),
        ("b_button", "btn_east"),
        ("x_button", "btn_west"),
        ("y_button", "btn_north"),
        ("dpad_up", "dpad_up"),
        ("dpad_down", "dpad_down"),
        ("dpad_left", "dpad_left"),
        ("dpad_right", "dpad_right"),
        ("start_button", "btn_start"),
        ("back_button", "btn_back"),
        ("guide_button", "btn_guide"),
        // Switch Pro capture / screenshot button (the model names it "misc").
        ("misc", "btn_capture"),
        ("left_bumper", "btn_lb"),
        ("right_bumper", "btn_rb"),
        // Joy-Con rail buttons, published as paddles (L: SL = l1, SR = l2;
        // R: SL = r1, SR = r2). The models number them by rail position —
        // 1/2 at the upper end (by the shoulder), 3/4 at the lower — and the
        // upper one is SL on the left half but SR on the right, as printed.
        ("paddle1", "btn_paddle_l1"),
        ("paddle3", "btn_paddle_l2"),
        ("paddle2", "btn_paddle_r2"),
        ("paddle4", "btn_paddle_r1"),
        // Models in SDL's naming (the Steam Controller's back grips) name each
        // paddle after the pin it answers to.
        ("paddle_l1", "btn_paddle_l1"),
        ("paddle_l2", "btn_paddle_l2"),
        ("paddle_r1", "btn_paddle_r1"),
        ("paddle_r2", "btn_paddle_r2"),
        // The Steam Controller's "…" quick-access button: Capture read off its
        // own reports, Misc 1 read through SDL.
        ("misc1", "btn_capture"),
        ("misc1", "btn_misc1"),
    ];
    for (part, pin) in BUTTON_PART_PINS {
        if b(pin) {
            live.buttons.insert((*part).to_string(), 1.0);
        }
    }

    // LED / lightbar relay: the feedback pins the graph sends toward the device
    // (carried on the AutoMap bus). Accept either 0..1 or 0..255 encodings.
    if has("lightbar_r") || has("lightbar_g") || has("lightbar_b") {
        let norm = |v: f32| if v > 1.5 { v / 255.0 } else { v };
        live.led = Some([norm(f("lightbar_r")), norm(f("lightbar_g")), norm(f("lightbar_b"))]);
    }

    // Active-input highlight (per mesh part, time-smoothed with tail-off). We
    // update every tracked part each frame so released inputs keep fading.
    let mut glow = |part: &str, target: f32| {
        let v = c3d_glow(ctx, node_uid, part, target.clamp(0.0, 1.0), tailoff);
        if v > 0.01 {
            live.glow.insert(part.to_string(), v);
        }
    };
    for (part, _) in BUTTON_PART_PINS {
        glow(part, if live.buttons.contains_key(*part) { 1.0 } else { 0.0 });
    }
    // The trigger's highlight follows an exponent of its pull: a small pull
    // matters more than an almost-full one, and on the linear scale it is barely
    // visible. Applied to the glow TARGET, so the visible glow, the x-ray
    // ghost's opacity (it reads this same glow) and the release all follow the
    // curve — while the lever's own animation keeps reading the raw pull.
    glow("left_trigger", c3d_trigger_glow(live.left_trigger, trigger_gamma));
    glow("right_trigger", c3d_trigger_glow(live.right_trigger, trigger_gamma));
    // Sticks: movement lights the dome + rim; the CAP lights on an L3/R3
    // click (so a click reads distinctly from deflection).
    let lmag = live.left_stick.length().min(1.0);
    let rmag = live.right_stick.length().min(1.0);
    for p in ["left_stick", "left_ring"] {
        glow(p, lmag);
    }
    for p in ["right_stick", "right_ring"] {
        glow(p, rmag);
    }
    // A thumb resting on a capacitive cap lights it at the node's touch-sensor
    // level, which a click still outshines. Each sensor answers under two names:
    // SDL's Misc slot, and the pad's own, read off its own reports.
    let capacitive = get(flexinput_core::automap::CAPACITIVE_MASK_PIN).map_or(0, |s| s.as_float() as u8);
    let capacitive_pin = |pin: &str| {
        flexinput_core::automap::CAPACITIVE_PINS.iter().position(|p| *p == pin)
            .is_some_and(|bit| capacitive & (1 << bit) != 0) && b(pin)
    };
    for (part, caps, press) in [
        ("left_cap", ["btn_misc3", "btn_cap_l"], live.left_stick_press),
        ("right_cap", ["btn_misc4", "btn_cap_r"], live.right_stick_press),
    ] {
        let touched = caps.iter().any(|p| capacitive_pin(p));
        glow(part, press.max(if touched { capacitive_glow } else { 0.0 }));
    }
    // A pad click lights the whole pad surface — the touchpad, and a two-pad
    // controller's right pad (`touchpad2`), whose click the pad names itself and
    // SDL reports as Misc 2. At half strength, so the finger dot on it, drawn
    // over it, still shows.
    for (part, field) in [("touchpad", 0), ("touchpad2", 1)] {
        let click = flexinput_core::touchzones::field_click_pins(field).iter().any(|p| b(p));
        glow(part, if click { crate::model::callback::PAD_CLICK_GLOW } else { 0.0 });
    }
    // Grip sense (Steam Controller): a hand on a grip shows that grip's patch,
    // at the same level as a touched cap. The grips' capacitive pads are marked
    // capacitive by the pad's reader — Misc 5 / 6 through SDL, the pad's own
    // names off its reports — and on other pads those slots are buttons.
    for (part, grips) in [
        ("left_gripsense", ["btn_misc5", "btn_grip_l"]),
        ("right_gripsense", ["btn_misc6", "btn_grip_r"]),
    ] {
        let held = grips.iter().any(|p| capacitive_pin(p));
        glow(part, if held { capacitive_glow } else { 0.0 });
    }
    live
}

/// The node's Touch sensors level (`capacitive_glow`): how brightly a touched
/// capacitive sensor (stick cap, grip) lights, 0 = not shown.
pub(crate) fn c3d_capacitive_glow(snarl: &Snarl<NodeData>, node_id: NodeId) -> f32 {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("capacitive_glow").and_then(|v| v.as_f64()))
        .unwrap_or(0.3) as f32
}

/// The node's X-ray setting (`xray_visible`): the share of an active input's
/// facing surface left in view below which it shows through the shell, 0 =
/// never. `None` = unset, the renderer's stock value.
pub(crate) fn c3d_xray_visible(snarl: &Snarl<NodeData>, node_id: NodeId) -> Option<f32> {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("xray_visible").and_then(|v| v.as_f64()))
        .map(|v| v as f32)
}

/// The node's X-ray ghost style (`xray_style`), a stable index into
/// [`crate::model::XrayStyle::ALL`]. Unset = the style's own default.
pub(crate) fn c3d_xray_style(snarl: &Snarl<NodeData>, node_id: NodeId) -> crate::model::XrayStyle {
    let v = snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("xray_style").and_then(|v| v.as_f64()))
        .unwrap_or(-1.0);
    crate::model::XrayStyle::ALL
        .into_iter()
        .find(|s| s.param() == v)
        .unwrap_or_default()
}

/// Wall-clock animation time in seconds, for the ghost hatch drift. Read from
/// egui's own clock so every viewer instance on screen shares one phase, and
/// the drift runs at the same speed at any frame rate.
pub(crate) fn c3d_fx_time(ctx: &egui::Context) -> f64 {
    // `time` is the instant of the current frame in seconds from the context's
    // start (egui-winit fills it from `start_time.elapsed()`), so it advances
    // every frame and is shared by every viewer on screen. Kept f64: see
    // [`crate::model::ControllerLive::fx_time`].
    ctx.input(|i| i.time)
}


/// The node's Motion cue amount (`motion_cue`, 0 = off).
pub(crate) fn c3d_motion_amount(snarl: &Snarl<NodeData>, node_id: NodeId) -> f32 {
    snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("motion_cue").and_then(|v| v.as_f64()))
        .unwrap_or(0.5) as f32
}

/// Motion-cue filter state for one viewer instance.
///
/// Works in the RENDERER's world axes. The accelerometer reads the pad's motion
/// plus gravity in the pad's own axes; turned into world axes with the drawn
/// orientation, gravity becomes a constant, so a slow average of the result is
/// gravity (plus whatever the orientation gets slowly wrong) and the remainder
/// is the pad being moved. That remainder drives a leaky double integrator:
/// a push right builds velocity, the stop takes it away again, and the leaks
/// draw the model home — a short slide the way the pad went, then back.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct C3dMotion {
    base: glam::Vec3,
    vel: glam::Vec3,
    pos: glam::Vec3,
    primed: bool,
}

impl C3dMotion {
    /// How long the gravity estimate takes to follow, s. Short enough to absorb
    /// a slowly wrong orientation, long enough to leave a hand's push intact.
    const BASE_TAU: f32 = 0.4;
    /// Leaks on the integrated velocity and position, s.
    const VEL_TAU: f32 = 0.3;
    const POS_TAU: f32 = 0.25;
    /// Accelerometer noise floor, g — a pad at rest must not shiver.
    const DEADZONE_G: f32 = 0.03;
    /// Metres of slide that move the model one bounding radius at amount 1.
    const METRES_PER_RADIUS: f32 = 0.15;
    /// Furthest the model may slide, in radii, so it never leaves the frame.
    const MAX_RADII: f32 = 0.35;

    /// Advance by one frame. `a_world` is the accelerometer in g, already in
    /// world axes. Returns the slide in model radii.
    pub(crate) fn step(&mut self, a_world: glam::Vec3, dt: f32, amount: f32) -> glam::Vec3 {
        if !self.primed {
            *self = C3dMotion { base: a_world, primed: true, ..Default::default() };
        }
        self.base += (a_world - self.base) * (1.0 - (-dt / Self::BASE_TAU).exp());
        let lin = a_world - self.base;
        let m = lin.length();
        let lin = if m > Self::DEADZONE_G { lin * ((m - Self::DEADZONE_G) / m) } else { glam::Vec3::ZERO };
        self.vel = (self.vel + lin * 9.81 * dt) * (-dt / Self::VEL_TAU).exp();
        self.pos = (self.pos + self.vel * dt) * (-dt / Self::POS_TAU).exp();
        let off = self.pos / Self::METRES_PER_RADIUS * amount;
        let len = off.length();
        if len > Self::MAX_RADII { off * (Self::MAX_RADII / len) } else { off }
    }
}

/// The 3D viewer's motion cue for this frame: the slide `C3dMotion` gives the
/// device's live accelerometer, or zero when it's off, there's no accelerometer,
/// or no orientation is wired (`orientation` is `None`) — without one, turning
/// the pad would move gravity across the reading and read as a slide.
///
/// `orientation` is the drawn one, in the renderer's basis. The accelerometer is
/// canonical, (forward, left, up), the same basis as a canonical orientation, so
/// it goes through the same canonical → renderer change as the orientation did.
pub(crate) fn c3d_motion_offset(
    ctx: &egui::Context,
    instance: u64,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: Option<&str>,
    orientation: Option<glam::Quat>,
    amount: f32,
) -> glam::Vec3 {
    let key = egui::Id::new(("c3d_motion", instance));
    let accel = dev.and_then(|dev| {
        let get = |pin: &str| live_signals.get(&(dev.to_string(), pin.to_string())).map(|s| s.as_float());
        Some(glam::Vec3::new(get("accel_x")?, get("accel_y")?, get("accel_z")?))
    });
    let (Some(q), Some(accel)) = (orientation, accel) else {
        ctx.data_mut(|d| d.remove::<C3dMotion>(key));
        return glam::Vec3::ZERO;
    };
    if amount <= 0.0 {
        ctx.data_mut(|d| d.remove::<C3dMotion>(key));
        return glam::Vec3::ZERO;
    }
    // Accel pins are normalised ±1 == ±8 g.
    let a_world = q * (flexinput_core::frames::canonical_to_viewer() * (accel * 8.0));
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<C3dMotion>(key);
        s.step(a_world, dt, amount)
    })
}

#[cfg(test)]
mod capacitive_glow_tests {
    use super::*;
    use flexinput_core::automap::{CAPACITIVE_MASK_PIN, MISC_PINS, STEAM_RAW_CAPACITIVE_MASK};

    /// Both caps' and grips' sensors held; `(left_cap, left_gripsense)` glow.
    fn glows(level: f32, mask: u8, left_cap: &str, left_grip: &str) -> (Option<f32>, Option<f32>) {
        let dev = "sdl:generic:t".to_string();
        let mut signals = std::collections::HashMap::new();
        signals.insert((dev.clone(), CAPACITIVE_MASK_PIN.to_string()), Signal::Float(mask as f32));
        for pin in [left_cap, left_grip] {
            signals.insert((dev.clone(), pin.to_string()), Signal::Bool(true));
        }
        let live = controller3d_live(
            &signals, &[dev], &egui::Context::default(), 1, 0.25, [1.0; 3], [0.0; 2], level, 1.0,
            false, &Default::default(),
        );
        (live.glow.get("left_cap").copied(), live.glow.get("left_gripsense").copied())
    }

    #[test]
    fn caps_and_grips_light_at_the_set_level() {
        // SDL's Misc slots, marked capacitive.
        assert_eq!(glows(0.3, 0b0000_1111, MISC_PINS[2], MISC_PINS[4]), (Some(0.3), Some(0.3)));
        assert_eq!(glows(0.8, 0b0000_1111, MISC_PINS[2], MISC_PINS[4]), (Some(0.8), Some(0.8)));
        assert_eq!(glows(0.0, 0b0000_1111, MISC_PINS[2], MISC_PINS[4]), (None, None), "0 = not shown");
        // The same sensors as the pad's own reader names them.
        assert_eq!(glows(0.3, STEAM_RAW_CAPACITIVE_MASK, "btn_cap_l", "btn_grip_l"),
            (Some(0.3), Some(0.3)), "a Steam Controller read raw lights its caps and grips");
    }

    /// On a pad that doesn't mark them capacitive, Misc pins are buttons.
    #[test]
    fn misc_buttons_on_other_pads_are_not_sensors() {
        assert_eq!(glows(0.3, 0, MISC_PINS[2], MISC_PINS[4]), (None, None));
    }

    /// The dot follows the sensor's own scale, not the press that tops out at
    /// the click: a pad clicking at 40% of the sensor's range still has a dot
    /// with room to grow past the click.
    #[test]
    fn a_dot_keeps_growing_past_the_click() {
        use flexinput_core::automap::{TOUCH_PRESSURE_PINS, TOUCH_RAW_PRESSURE_PINS};
        let dev = "steam:test:0".to_string();
        let mut signals = std::collections::HashMap::new();
        signals.insert((dev.clone(), "touch1_active".to_string()), Signal::Bool(true));
        signals.insert((dev.clone(), TOUCH_PRESSURE_PINS[0].to_string()), Signal::Float(1.0));
        signals.insert((dev.clone(), TOUCH_RAW_PRESSURE_PINS[0].to_string()), Signal::Float(0.4));
        let live = controller3d_live(&signals, &[dev], &egui::Context::default(), 1, 0.25, [1.0; 3], [0.0; 2], 0.3, 1.0, false, &Default::default());
        assert_eq!(live.touch_pressure, [Some(0.4), None]);
        assert!(crate::model::callback::touch_dot_alpha(live.touch_pressure[0]) < 1.0);
    }
}

/// The trigger pull-to-glow curve (point 4): a small pull should read as a
/// small press, not as barely-there light.
#[cfg(test)]
mod trigger_glow_tests {
    use super::c3d_trigger_glow;

    #[test]
    fn gamma_one_is_the_raw_pull() {
        for pull in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            assert!((c3d_trigger_glow(pull, 1.0) - pull).abs() < 1e-6);
        }
    }

    #[test]
    fn a_soft_gamma_lifts_small_pulls() {
        // 10% of the travel glows at ~ a third, where raw linear put it at 10%.
        assert!(c3d_trigger_glow(0.1, 0.5) > 0.3);
        assert!(c3d_trigger_glow(0.1, 1.0) < 0.11);
        // ... and the curve keeps ordering the travel correctly.
        assert!(c3d_trigger_glow(0.1, 0.5) < c3d_trigger_glow(0.5, 0.5));
        assert!(c3d_trigger_glow(0.5, 0.5) < c3d_trigger_glow(1.0, 0.5));
    }

    #[test]
    fn the_endpoints_are_fixed_and_out_of_range_pulls_are_clamped() {
        assert_eq!(c3d_trigger_glow(0.0, 0.5), 0.0);
        assert!((c3d_trigger_glow(1.0, 0.5) - 1.0).abs() < 1e-6);
        assert!((c3d_trigger_glow(1.7, 0.5) - 1.0).abs() < 1e-6);
        assert_eq!(c3d_trigger_glow(-0.3, 0.5), 0.0);
    }
}

/// The calibrated pins option (point 4): the viewer shows what the canvas
/// routes, not what the hardware reports.
#[cfg(test)]
mod calibrated_pin_tests {
    use super::controller3d_live;
    use flexinput_core::signal::Signal;
    use flexinput_engine::eval::PadCalibration;
    use std::collections::HashMap;

    const DEV: &str = "dev:test:0";

    fn cals(params: &[(&str, f64)]) -> HashMap<String, PadCalibration> {
        let mut p = HashMap::new();
        for (k, v) in params {
            p.insert((*k).to_string(), serde_json::json!(*v));
        }
        [(DEV.to_string(), PadCalibration::from_params(&p))].into_iter().collect()
    }

    fn pull(v: f32) -> HashMap<(String, String), Signal> {
        [(DEV.to_string(), "left_trigger".to_string()), (DEV.to_string(), "right_trigger".to_string())]
            .map(|(d, p)| ((d, p), Signal::Float(v)))
            .into_iter()
            .collect()
    }

    /// A trigger range starting at 20% of the travel: a pull inside the
    /// untouched first fifth reports no movement at all once calibrated, while
    /// raw mode shows the hardware's value.
    #[test]
    fn a_trigger_range_is_applied_to_the_travel() {
        let ctx = egui::Context::default();
        let sig = pull(0.1);
        let run = |calibrated: bool, params: &[(&str, f64)]| {
            controller3d_live(&sig, &[DEV.to_string()], &ctx, 1, 0.0, [1.0; 3], [0.0; 2], 0.0, 1.0, calibrated, &cals(params)).left_trigger
        };
        assert!((run(false, &[]) - 0.1).abs() < 1e-6, "raw shows the hardware");
        assert!(run(true, &[("ltrig_min", 0.2), ("ltrig_max", 1.0)]).abs() < 1e-6, "a pull under the range floor is 0");
        // A range that ends at half doubles the pull.
        assert!((run(true, &[("ltrig_min", 0.0), ("ltrig_max", 0.5)]) - 0.2).abs() < 1e-6);
    }

    /// A stick whose calibrated centre is off the hardware's rest position:
    /// calibrated mode recentres it, raw mode leaves it leaning.
    #[test]
    fn a_stick_centre_is_applied_to_the_deflection() {
        let mut sig = HashMap::new();
        sig.insert((DEV.to_string(), "left_stick".to_string()), Signal::Vec2(glam::Vec2::new(0.2, 0.0)));
        let ctx = egui::Context::default();
        let center = serde_json::json!([0.2, 0.0]);
        let run = |calibrated: bool, center: Option<serde_json::Value>| {
            let mut p = HashMap::new();
            if let Some(v) = center {
                p.insert("lstick_center".to_string(), v);
            }
            let c = [(DEV.to_string(), PadCalibration::from_params(&p))].into_iter().collect();
            controller3d_live(&sig, &[DEV.to_string()], &ctx, 1, 0.0, [1.0; 3], [0.0; 2], 0.0, 1.0, calibrated, &c).left_stick
        };
        assert!((run(false, None) - glam::Vec2::new(0.2, 0.0)).length() < 1e-6, "raw keeps the hardware's lean");
        assert!(run(true, Some(center)).x.abs() < 1e-6, "calibrated recentres to rest");
    }

    /// The pad's own lightbar colour reaches the viewer, which is what puts it on
    /// the model's LED strip. Either encoding the feedback pins carry (the 0..1 a
    /// graph float gives, or the 0..255 of a Byte unit), and nothing at all while
    /// no one drives the bar - which is what leaves the strip its plastic colour
    /// rather than a dead black one.
    #[test]
    fn the_lightbar_reaches_the_models_led() {
        let ctx = egui::Context::default();
        let run = |pins: &[(&str, f32)]| {
            let sig: HashMap<(String, String), Signal> = pins
                .iter()
                .map(|(pin, v)| ((DEV.to_string(), (*pin).to_string()), Signal::Float(*v)))
                .collect();
            controller3d_live(
                &sig,
                &[DEV.to_string()],
                &ctx,
                1,
                0.0,
                [1.0; 3],
                [0.0; 2],
                0.0,
                1.0,
                false,
                &HashMap::new(),
            )
            .led
        };
        assert_eq!(
            run(&[("lightbar_r", 1.0), ("lightbar_g", 0.5), ("lightbar_b", 0.0)]),
            Some([1.0, 0.5, 0.0])
        );
        // A Byte-unit feedback pin carries 0..255, which the relay normalises.
        assert_eq!(run(&[("lightbar_r", 255.0)]), Some([1.0, 0.0, 0.0]));
        // A bar driven off is still a bar being driven: the strip goes its plastic
        // colour through the relay's zero add, not the highlight path.
        assert_eq!(run(&[("lightbar_r", 0.0)]), Some([0.0, 0.0, 0.0]));
        // Nothing at all on the bus: no relay.
        assert_eq!(run(&[]), None);
    }
}

#[cfg(test)]
mod view_instance_tests {
    use super::view_instance;

    // A module's model drawn twice in one pass - pinned whole, and its preview pinned
    // beside it - gets two keys for the renderer, not one they'd share (the second's camera
    // drew both, and the x-ray's readback crashed the app); the same two again next pass,
    // so each view keeps its buffers.
    #[test]
    fn the_same_model_twice_in_a_pass_gets_a_key_each() {
        let ctx = egui::Context::default();
        let mut keys = Vec::new();
        for _ in 0..3 {
            let mut pass = Vec::new();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                pass.push(view_instance(ctx, 7));
                pass.push(view_instance(ctx, 7));
                pass.push(view_instance(ctx, 9));
            });
            keys.push(pass);
        }
        let first = &keys[0];
        assert_eq!(first[0], 7, "the first view keeps its own id");
        assert_ne!(first[1], first[0], "the second gets one of its own");
        assert_eq!(first[2], 9);
        assert!(keys.iter().all(|k| k == first), "the same keys every pass: {keys:?}");
    }
}

#[cfg(test)]
mod motion_cue_tests {
    use super::C3dMotion;
    use glam::Vec3;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_pad_at_rest_stays_put() {
        let mut m = C3dMotion::default();
        for _ in 0..600 {
            let off = m.step(Vec3::new(0.0, 1.0, 0.0), DT, 1.0);
            assert!(off.length() < 1e-6, "{off:?}");
        }
    }

    #[test]
    fn a_push_right_slides_right_then_comes_home() {
        let mut m = C3dMotion::default();
        let g = Vec3::new(0.0, 1.0, 0.0);
        for _ in 0..60 {
            m.step(g, DT, 1.0);
        }
        // 0.15 s speeding up rightwards at 0.8 g, 0.15 s stopping.
        let mut peak = 0.0f32;
        for i in 0..18 {
            let a = if i < 9 { 0.8 } else { -0.8 };
            let off = m.step(g + Vec3::X * a, DT, 1.0);
            peak = peak.max(off.x);
            assert!(off.y.abs() < 1e-6 && off.z.abs() < 1e-6, "{off:?}");
        }
        assert!(peak > 0.05, "slid right: {peak}");
        let mut off = Vec3::ZERO;
        for _ in 0..120 {
            off = m.step(g, DT, 1.0);
        }
        assert!(off.length() < 0.01, "home again: {off:?}");
    }
}

/// Where a model's colour presets live: the user models folder, under the model's name -
/// `<user models>/<model>/presets` - so presets travel with the models they were made for.
/// `None` without a user models folder set.
pub(crate) fn c3d_presets_dir(model: &str) -> Option<std::path::PathBuf> {
    c3d_presets_dir_in(model, "presets")
}

/// The same for the X-ray ghost colours, which are a different palette (a model's
/// shell colours mean nothing to a ghost): `<user models>/<model>/xray-presets`.
pub(crate) fn c3d_xray_presets_dir(model: &str) -> Option<std::path::PathBuf> {
    c3d_presets_dir_in(model, "xray-presets")
}

fn c3d_presets_dir_in(model: &str, sub: &str) -> Option<std::path::PathBuf> {
    Some(crate::model::callback::user_models_dir()?.join(model).join(sub))
}

/// The presets saved for a model, by name (the file's), from [`c3d_presets_dir`] and from a
/// `presets` folder at the top of the user models folder (presets for any model).
pub(crate) fn c3d_user_presets(model: &str) -> Vec<(String, std::path::PathBuf)> {
    c3d_user_presets_in(model, "presets")
}

/// The same, looking in `sub` (and the top-level `sub`) instead of `presets`.
pub(crate) fn c3d_user_presets_in(model: &str, sub: &str) -> Vec<(String, std::path::PathBuf)> {
    let Some(root) = crate::model::callback::user_models_dir() else { return Vec::new() };
    let mut out = Vec::new();
    for dir in [root.join(model).join(sub), root.join(sub)] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut found: Vec<(String, std::path::PathBuf)> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("fxcol")))
            .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
            .collect();
        found.sort();
        for f in found {
            if !out.iter().any(|(n, _): &(String, std::path::PathBuf)| *n == f.0) {
                out.push(f);
            }
        }
    }
    out
}

/// Read one preset's `.fxcol` into the map the params store, `None` if the file
/// is gone or unreadable (the dropdown lists what was on disk a moment ago).
pub(crate) fn c3d_read_preset(path: &std::path::Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(path).ok()?)
        .ok()?
        .as_object()
        .cloned()
}

/// The X-ray preset dropdown's hover: what picking one does, then each built-in's
/// own words, so a name like `nintendo faces` says which button turns to what
/// rather than leaving the convention to guess at. `also` is the one sentence the
/// caller needs beyond that - a pinned viewer has the module's colours underneath.
pub(crate) fn c3d_xray_preset_hover(also: &str) -> String {
    let mut s = String::from(
        "X-ray colour presets: every group turned from the highlight by its input\n\
         class, the face buttons in a console family's own colours, or a file you\n\
         saved (Save… puts it in the user models folder, where this list finds it).\n\
         A preset sets only the groups it colours - the rest keep their class hue.",
    );
    if !also.is_empty() {
        s.push('\n');
        s.push_str(also);
    }
    for p in crate::model::material::FACE_COLOUR_PRESETS {
        s.push_str(&format!("\n\n{}: {}", p.label, p.tip));
    }
    s
}

/// A plain grey for every part: lighter for what you press, darker for what you hold.
pub(crate) fn c3d_gray_preset() -> serde_json::Map<String, serde_json::Value> {
    let grey = |v: u8| serde_json::json!([v, v, v.saturating_add(4)]);
    let mut m = serde_json::Map::new();
    for (k, v) in [
        ("shell", 120), ("shell_secondary", 96), ("led", 72), ("touchpad", 110),
        ("face_a", 152), ("face_b", 152), ("face_x", 152), ("face_y", 152), ("dpad", 140),
        ("menu", 132), ("logo", 104), ("bumper", 106), ("trigger", 106),
        ("left_dome", 82), ("left_cap", 98), ("left_rim", 90),
        ("right_dome", 82), ("right_cap", 98), ("right_rim", 90),
    ] {
        m.insert(k.to_string(), grey(v));
    }
    m
}

/// What a material's colour pill shows for it: the controller glyph for the part, where the
/// pad icons have one (the same `gp:` icons the mapping cards draw, in the connected pad's
/// style), and a word - beside the glyph where one glyph stands for several parts (a stick's
/// dome, cap and rim), on its own where there is no glyph.
pub(crate) fn c3d_material_mark(g: crate::model::MaterialGroup) -> (Option<&'static str>, &'static str) {
    use crate::model::MaterialGroup as M;
    match g {
        M::ShellMain => (None, "shell"),
        M::ShellSecondary => (None, "shell 2"),
        M::Led => (None, "LED"),
        M::Touchpad => (None, "touchpad"),
        M::FaceA => (Some("btn_south"), ""),
        M::FaceB => (Some("btn_east"), ""),
        M::FaceX => (Some("btn_west"), ""),
        M::FaceY => (Some("btn_north"), ""),
        M::Dpad => (Some("dpad"), ""),
        M::Menu => (None, "menu"),
        M::Logo => (None, "logo"),
        M::Bumper => (Some("btn_lb"), ""),
        M::BackSide => (None, "back/side"),
        M::Trigger => (Some("left_trigger"), ""),
        M::LeftDome => (Some("left_stick"), "dome"),
        M::LeftCap => (Some("left_stick"), "cap"),
        M::LeftRim => (Some("left_stick"), "rim"),
        M::RightDome => (Some("right_stick"), "dome"),
        M::RightCap => (Some("right_stick"), "cap"),
        M::RightRim => (Some("right_stick"), "rim"),
        M::Mic => (None, "mic"),
    }
}

/// Material colour swatch (RGBA — alpha renders the group as translucent
/// plastic) with a right-click Copy/Paste menu (app-wide colour clipboard in
/// egui temp memory; Copy also puts a hex string on the system clipboard).
/// Returns true when the colour changed (picked OR pasted). Alpha is edited.
pub(crate) fn c3d_color_swatch(ui: &mut egui::Ui, col: &mut [u8; 4], tooltip: &str) -> bool {
    fxi_color_swatch(ui, col, tooltip, true)
}

/// What right-click "Copy material" puts on the app-wide material clipboard: a
/// group's colour and its finish together, so a whole plastic — colour, gloss,
/// polish and print — moves from one group (or node) to another in one go.
#[derive(Clone, Copy)]
struct C3dMatClip {
    col: [u8; 4],
    fin: crate::model::material::Finish,
    /// Where it came from, which is what the Paste entry says.
    key: &'static str,
}

/// A colour pill's swatch, the only part you click for the picker.
const C3D_SWATCH_W: f32 = 22.0;

/// The width of a material window, and of the colour picker inside it. egui sizes
/// that picker by `spacing.slider_width` rather than by the room it is given, so
/// the two are set from one number: the picker fills the window and there is no
/// empty panel beside it. The width is what the picker's own RGBA row needs (the
/// copy button and four drag values, about 248 px); narrower and that row spills
/// past the frame.
const C3D_MATWIN_W: f32 = 252.0;

/// The longest text a finish slider's value box can hold, which is what its room
/// is measured from. Measuring the live value instead would make the track change
/// width as the handle is dragged.
const C3D_VALUE_PROBE: &str = "0.671116";

/// One finish slider, in the width the window has.
///
/// egui lays a `Slider` out as a track `spacing.slider_width` wide and puts its
/// value box and label BESIDE that, so a track as wide as the window makes every
/// row overrun the frame — which is what the material window looked like: the
/// picker one width, and a wider row of controls under it. So the two
/// decorations are measured and the track is given what is left.
fn c3d_finish_row(ui: &mut egui::Ui, value: &mut f32, name: &str, tip: &str) {
    let label_id = ui.style().text_styles[&egui::TextStyle::Body].clone();
    let value_id = ui.style().text_styles[&ui.style().drag_value_text_style].clone();
    let (pad, min_w, gap) = {
        let sp = ui.spacing();
        (sp.button_padding.x, sp.interact_size.x, sp.item_spacing.x)
    };
    let label_w = ui
        .painter()
        .layout_no_wrap(name.to_owned(), label_id, egui::Color32::PLACEHOLDER)
        .size()
        .x;
    // The value box is a Button around the number: its text plus the frame's
    // inner margin, and never narrower than a widget's own click target.
    let value_w = (ui
        .painter()
        .layout_no_wrap(C3D_VALUE_PROBE.to_owned(), value_id, egui::Color32::PLACEHOLDER)
        .size()
        .x
        + 2.0 * pad)
        .max(min_w);
    ui.spacing_mut().slider_width =
        (C3D_MATWIN_W - label_w - value_w - 2.0 * gap).max(48.0);
    ui.add(egui::Slider::new(value, 0.0..=1.0).text(name).show_value(true))
        .on_hover_text(tip);
}

/// How wide a [`c3d_color_pill`] drawn `h` tall is: the pad's own icon where
/// there is one, a word where there isn't, and [`C3D_SWATCH_W`] of swatch. `h`
/// is what the pill will be handed, so the icon this measures is the icon that
/// draws.
pub(crate) fn c3d_color_pill_w(ui: &egui::Ui, h: f32, g: crate::model::MaterialGroup) -> f32 {
    let (icon, word) = c3d_material_mark(g);
    let icon_w = icon.map_or(0.0, |_| (h - 6.0).max(8.0) + 3.0);
    // `+ 8` is the room the word's own cell keeps between it and the swatch, so
    // the drawn word fits its measured width and is not elided at 1×; it elides
    // only when the pill is genuinely narrower (a tight compact row).
    let word_w = if word.is_empty() {
        0.0
    } else {
        ui.painter().layout_no_wrap(word.to_string(), super::simple_bodies::control_font(), egui::Color32::PLACEHOLDER).size().x + 8.0
    };
    5.0 + icon_w + word_w + C3D_SWATCH_W + 4.0
}

/// One material colour pill in `r`, in the shape the module's colour editors
/// draw: a pill saying what it colours — the pad's icon where it has one, a word
/// where it doesn't — and its swatch at the right.
///
/// What the swatch does depends on what it is: a plain colour pill (X-ray tints,
/// the accent) opens the colour picker, as it always has. A MATERIAL pill — one
/// whose `finish` is `Some` — draws the colour AS the material (shaded by its
/// own gloss and polish, the way the part is shaded on the canvas) and opens the
/// material window instead, which carries the picker, the finish and the
/// artwork together: a group's colour, plastic and print are one decision.
/// `opened` records which group's window the click asked for, and where beside
/// the pill it should land; `pasted` records a whole material a right-click
/// paste put on this group, which its colour arrives through as usual.
///
/// Right-click copies or pastes: the colour alone (the same app-wide clipboard
/// every other swatch in the program uses), and for a material also the whole
/// thing. Returns true when the colour changed.
#[allow(clippy::too_many_arguments)] // the module's geometry, passed not repacked
pub(crate) fn c3d_color_pill(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    r: egui::Rect,
    g: crate::model::MaterialGroup,
    mut write: impl FnMut([u8; 4]),
    mut read: impl FnMut() -> [u8; 4],
    finish: Option<crate::model::material::Finish>,
    pasted_mat: &mut Option<(crate::model::MaterialGroup, crate::model::material::Finish)>,
    opened: &mut Option<(crate::model::MaterialGroup, egui::Pos2)>,
) -> bool {
    let font = super::simple_bodies::control_font();
    let icon_side = (r.height() - 6.0).max(8.0);
    ui.painter().rect_filled(r, 4.0, ui.visuals().widgets.inactive.weak_bg_fill);
    let (icon, word) = c3d_material_mark(g);
    let mut x = r.left() + 5.0;
    if let Some(pin) = icon {
        let tex = crate::macro_icons::macro_port_icon_texture(ui.ctx(), &format!("gp:{pin}"), "", icon_side);
        let ir = egui::Rect::from_min_size(egui::pos2(x, r.center().y - icon_side * 0.5), egui::Vec2::splat(icon_side));
        match tex {
            Some(t) => {
                ui.painter().image(t.id(), ir, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            None => {
                ui.painter().text(ir.center(), egui::Align2::CENTER_CENTER, "•", font.clone(), ui.visuals().text_color());
            }
        }
        x += icon_side + 3.0;
    }
    let sr = egui::Rect::from_min_size(egui::pos2(r.right() - C3D_SWATCH_W - 4.0, r.top() + 3.0), egui::vec2(C3D_SWATCH_W, r.height() - 6.0));
    // The word, fitted to the room between the icon and the swatch. A cell too
    // narrow for even an ellipsis is the swatch alone (the hover names it) - a
    // word drawn there would run out from under the swatch, which paints over
    // it. Elide is only the safety net for a tight row; at the Inspector's own
    // text scale (the toolbar's `1.7 %` is the GRID zoom, not this row's) the
    // words fit with room to spare.
    let avail = (sr.left() - x - 6.0).max(0.0);
    if !word.is_empty() && avail >= 12.0 {
        let fit = super::simple_bodies::fit_font(ui, word, font.clone(), avail);
        let shown = super::simple_bodies::elide_to_width(ui, word, fit.clone(), ui.visuals().text_color(), avail);
        ui.painter().text(egui::pos2(x, r.center().y), egui::Align2::LEFT_CENTER, shown, fit, ui.visuals().text_color());
    }
    let mut cell_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(sr)
            .layout(egui::Layout::left_to_right(egui::Align::Center))
            .id_salt((salt, g.key())),
    );
    cell_ui.spacing_mut().interact_size = sr.size();
    let mut col = read();
    let changed = match finish {
        None => c3d_color_swatch(&mut cell_ui, &mut col, g.label()),
        Some(f) => {
            // The swatch is the material, not a colour chip: the plastic
            // shaded by its own finish, the same reading the canvas gives the
            // part — a wide dim sheen for rubber, a small hard glint for
            // polished plastic — so a row of swatches previews a whole pad.
            let (_sw_cell, resp) = cell_ui.allocate_exact_size(sr.size(), egui::Sense::click());
            let mut pasted = false;
            let p = ui.painter();
            let base = egui::Color32::from_rgba_unmultiplied(col[0], col[1], col[2], col[3]);
            p.rect_filled(sr, 2.0, base);
            // The unlit side of the sample, and the highlight: its size runs
            // the polish scale (wide → tight), its brightness the gloss.
            p.rect_filled(
                egui::Rect::from_min_max(egui::pos2(sr.left() + 1.0, sr.center().y + sr.height() * 0.12), egui::pos2(sr.right() - 1.0, sr.bottom() - 1.0)),
                1.0,
                egui::Color32::from_black_alpha(46),
            );
            if f.gloss > 0.02 {
                let rad = (0.09 + 0.20 * (1.0 - f.polish.clamp(0.0, 1.0))) * sr.width();
                let a = (30.0 + 190.0 * f.gloss.clamp(0.0, 1.0)) as u8;
                p.circle_filled(
                    egui::pos2(sr.center().x - sr.width() * 0.22, sr.center().y - sr.height() * 0.22),
                    rad,
                    egui::Color32::from_white_alpha(a),
                );
            }
            if resp.clicked() {
                *opened = Some((g, sr.right_center()));
            }
            // Right-click: the same copy/paste every other swatch in the program
            // has, plus the whole material — a plastic and its print carried over
            // to another group in one go, which is what makes a pad's shells
            // match each other without editing four sliders twice.
            let menu_id = resp.id.with("c3d_mat_menu");
            if resp.secondary_clicked() {
                egui::Popup::toggle_id(ui.ctx(), menu_id);
            }
            popup_below_widget(
                &resp,
                menu_id,
                egui::PopupCloseBehavior::CloseOnClick,
                |ui| {
                    ui.set_min_width(168.0);
                    if ui.button("Copy colour").clicked() {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("fxi_color_clipboard"), col));
                        ui.ctx().copy_text(if col[3] == 255 {
                            format!("#{:02X}{:02X}{:02X}", col[0], col[1], col[2])
                        } else {
                            format!("#{:02X}{:02X}{:02X}{:02X}", col[0], col[1], col[2], col[3])
                        });
                    }
                    if ui.button("Copy material").clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                egui::Id::new("c3d_mat_clipboard"),
                                C3dMatClip { col, fin: f, key: g.key() },
                            )
                        });
                    }
                    // An old clipboard entry may be a bare RGB triple — accept it.
                    let held_col = ui.ctx().data(|d| {
                        d.get_temp::<[u8; 4]>(egui::Id::new("fxi_color_clipboard")).or_else(|| {
                            d.get_temp::<[u8; 3]>(egui::Id::new("fxi_color_clipboard"))
                                .map(|c| [c[0], c[1], c[2], 255])
                        })
                    });
                    let paste_c = held_col.map_or_else(
                        || "Paste colour".to_string(),
                        |c| format!("Paste colour  #{:02X}{:02X}{:02X}", c[0], c[1], c[2]),
                    );
                    if ui.add_enabled(held_col.is_some(), egui::Button::new(paste_c)).clicked() {
                        if let Some(c) = held_col {
                            col = c;
                            pasted = true;
                        }
                    }
                    let held_mat =
                        ui.ctx().data(|d| d.get_temp::<C3dMatClip>(egui::Id::new("c3d_mat_clipboard")));
                    let paste_m = held_mat.map_or_else(
                        || "Paste material".to_string(),
                        |m| format!("Paste material  from {}", m.key),
                    );
                    if ui.add_enabled(held_mat.is_some(), egui::Button::new(paste_m)).clicked() {
                        if let Some(m) = held_mat {
                            col = m.col;
                            pasted = true;
                            *pasted_mat = Some((g, m.fin));
                        }
                    }
                },
            );
            pasted
        }
    };
    if changed {
        write(col);
    }
    // An edge round the swatch, so a colour near the pill's own grey still
    // reads as a swatch.
    ui.painter().rect_stroke(sr, 2.0, egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color()), egui::StrokeKind::Outside);
    // The whole pill says what it colours, not just the swatch.
    ui.interact(egui::Rect::from_min_max(r.min, egui::pos2(sr.left(), r.bottom())), egui::Id::new((salt, g.key(), "hover")), egui::Sense::hover())
        .on_hover_text(if finish.is_some() {
            format!("{}\nClick the swatch for its colour, finish and artwork.\nRight-click to copy or paste this material.", g.label())
        } else {
            g.label().to_string()
        });
    changed
}

/// A wrapping band grid of [`c3d_color_pill`]s, used by the module's
/// model-colours editor, the module's X-ray colours editor, and a pinned
/// viewer's Inspector (which draws the same pills in its column). Each group's
/// colour comes from `read(g)`; when a swatch changes, `write(g, c)` is called.
/// `fin(g)` is the group's finish where the pill edits a real material (which
/// then previews it and opens the material window); `None` makes the pill a
/// plain colour swatch. `opened` collects the group whose window a click asked
/// for, and `pasted` a whole material a right-click paste landed on. `salt` keys
/// the per-pill widgets so the editors don't share state.
#[allow(clippy::too_many_arguments)] // the module's geometry, passed not repacked
pub(crate) fn c3d_color_pill_grid(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    w: f32,
    band: f32,
    ctrl: f32,
    groups: &[crate::model::MaterialGroup],
    mut write: impl FnMut(crate::model::MaterialGroup, [u8; 4]),
    mut read: impl FnMut(crate::model::MaterialGroup) -> [u8; 4],
    mut fin: impl FnMut(crate::model::MaterialGroup) -> Option<crate::model::material::Finish>,
    pasted: &mut Option<(crate::model::MaterialGroup, crate::model::material::Finish)>,
    opened: &mut Option<(crate::model::MaterialGroup, egui::Pos2)>,
) -> bool {
    let mins: Vec<f32> = groups.iter().map(|g| c3d_color_pill_w(ui, ctrl, *g)).collect();
    let (cells, h) = super::curve_rows::bands(w, &mins, band, 2.0 * super::kit::GAP);
    let (area, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let mut changed = false;
    for (g, cell) in groups.iter().zip(cells) {
        let cell = cell.translate(area.min.to_vec2());
        let r = egui::Rect::from_min_size(egui::pos2(cell.left(), cell.center().y - ctrl * 0.5), egui::vec2(cell.width(), ctrl));
        if c3d_color_pill(ui, (salt, g.key()), r, *g, |c| write(*g, c), || read(*g), fin(*g), pasted, opened) {
            changed = true;
        }
    }
    changed
}

/// The material window one swatch opens: that group's colour, its finish and
/// the artwork printed on it, in one place — because a material is one
/// decision, and the swatch that previews it is the honest way in. The finish
/// rides the same `materials` map as the colour, under `"<group>@finish"`;
/// storing a finish equal to the model's base removes the key instead, so a
/// reset leaves the map byte-identical to an untouched patch.
///
/// `win_salt` namespaces the window: the module's own editor and a pinned
/// viewer's Inspector can both have one open, and they must not share a position
/// or a close button.
///
/// Returns (changed, keep_open): `keep_open` false means the window was
/// dismissed and the caller should forget that this group is being edited.
#[allow(clippy::too_many_arguments)] // the editor's whole context, passed not repacked
pub(crate) fn c3d_material_window(
    ui: &mut egui::Ui,
    win_salt: egui::Id,
    g: crate::model::MaterialGroup,
    at: egui::Pos2,
    base: crate::model::material::Finish,
    def_col: [u8; 4],
    mats: &mut serde_json::Map<String, serde_json::Value>,
    model: &str,
) -> (bool, bool) {
    use egui::widgets::color_picker::{color_picker_color32, Alpha};
    let col = mats
        .get(g.key())
        .and_then(|v| v.as_array())
        .and_then(|a| {
            if a.len() >= 3 {
                Some([
                    a[0].as_u64()? as u8,
                    a[1].as_u64()? as u8,
                    a[2].as_u64()? as u8,
                    a.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                ])
            } else {
                None
            }
        })
        .unwrap_or(def_col);
    let mut col32 = egui::Color32::from_rgba_unmultiplied(col[0], col[1], col[2], col[3]);
    let before = col32;
    let mut fin = read_finish(&*mats, g, base).unwrap_or(base);
    let fin_before = fin;
    let mut open = true;
    egui::Window::new(g.label())
        .id(win_salt.with(g.key()))
        .current_pos(at + egui::vec2(8.0, -14.0))
        .default_pos(at)
        .resizable(false)
        .collapsible(false)
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            ui.spacing_mut().slider_width = C3D_MATWIN_W;
            ui.set_width(C3D_MATWIN_W);
            color_picker_color32(ui, &mut col32, Alpha::OnlyBlend);
            ui.add_space(8.0);
            // The finish. `gloss` is how much highlight there is at all, and
            // `polish` its width — rubberised grip plastic and a polished
            // shell reflect the same lamp very differently, and that is two
            // numbers, which is why there are two sliders. Each takes its room
            // from the window's width (`c3d_finish_row`), not from a track as
            // wide as the window with a value box and a name hung off the end.
            c3d_finish_row(
                ui,
                &mut fin.gloss,
                "gloss",
                "How glossy this material is: a sheen where the light mirrors off it.\n0 is flat shading (a textured matte pad); 0.2-0.4 reads as smooth\nplastic; higher as a polished or wet shell.",
            );
            c3d_finish_row(
                ui,
                &mut fin.polish,
                "polish",
                "How sharp that sheen is — its width, not its brightness — and it only\nreads once gloss is up. Low is rubberised grip plastic: a wide,\ndim sheen. High is polished plastic: a small hard glint running\nalong the curves.",
            );
            c3d_finish_row(
                ui,
                &mut fin.art,
                "artwork",
                "How much of this material's artwork reaches its colour. 0 turns it off\nfor this group entirely: nothing read, cut or uploaded for it.",
            );
            ui.checkbox(&mut fin.marks, "print the pad's marks")
                .on_hover_text("Print this material's own marks — the letters and shapes the pad\nfamily really has on it (the same drawings the mapping cards use,\nand the words its shoulders and triggers carry) — wherever a part\ncarries them and no texture covers it. Needs artwork above 0.\n\nA d-pad prints nothing of the family's: its arms are moulded parts\nof one cross, so switch it on only to print a mark you have loaded.");
            // The d-pad's case spelled out where it is switched on: there the
            // print pass has nothing to print until the user puts a file there.
            if fin.marks && !crate::model::material::has_builtin_marks(g) {
                let loaded = crate::model::model_write_dir(model).is_some_and(|dir| {
                    !c3d_artwork_files(&dir.join("textures").join(format!("{}@mark", g.key())))
                        .is_empty()
                });
                if !loaded {
                    ui.label(
                        egui::RichText::new("no glyph loaded: this group has none of its own")
                            .small()
                            .color(egui::Color32::from_rgb(210, 160, 160)),
                    )
                    .on_hover_text(format!(
                        "Nothing prints yet. The pad's icon set has no mark for this\ngroup — its arrows are drawings of a whole d-pad, not of one\nmoulded arm — so load one below (as textures/{}@mark) and\nthat is what the print pass lays down.",
                        g.key()
                    ));
                }
            }
            // The ink a printed mark is laid down in. By default the print takes
            // a tone of the part (light ink on dark plastic, dark on light),
            // which is how a real pad reads either way round; this is for the pad
            // whose printing is a colour of its own — a white legend on a black
            // shell that shades mid-grey, or a red letter on a dark face.
            if fin.marks {
                let mut own = fin.mark_col[3] > 0.0;
                ui.horizontal(|ui| {
                    let toggle = ui.checkbox(&mut own, "mark ink");
                    let flipped = toggle.changed();
                    if own {
                        if flipped && fin.mark_col[3] == 0.0 {
                            fin.mark_col = [1.0, 1.0, 1.0, 1.0];
                        }
                        let mut mc = [
                            (fin.mark_col[0] * 255.0).round() as u8,
                            (fin.mark_col[1] * 255.0).round() as u8,
                            (fin.mark_col[2] * 255.0).round() as u8,
                            255,
                        ];
                        if fxi_color_swatch(ui, &mut mc, "The ink every mark on this material prints in.\nOff (the default) takes a tone of the part itself.", false) {
                            fin.mark_col = [
                                mc[0] as f32 / 255.0,
                                mc[1] as f32 / 255.0,
                                mc[2] as f32 / 255.0,
                                1.0,
                            ];
                        }
                    } else if flipped {
                        fin.mark_col = [0.0; 4];
                    }
                });
            }
            // What covers this material, and how to take it away again. A texture
            // PAINTS the group (its own colours over the plastic); a mark PRINTS
            // it (its shape in the ink above, the plastic still showing through).
            // Both are files in the model's folder, which is where the artwork
            // lookup already reads them — the buttons just put the file there and
            // take it back out.
            ui.add_space(6.0);
            match crate::model::model_write_dir(model) {
                Some(dir) => {
                    let tex = dir.join("textures").join(g.key());
                    let mark = dir.join("textures").join(format!("{}@mark", g.key()));
                    c3d_artwork_file(
                        ui,
                        "Load texture\u{2026}",
                        "Unload texture",
                        &tex,
                        format!(
                            "Pick an image to paint this material with. It is copied into the\nmodel's folder as textures/{}.png, where a viewer showing this\nmodel picks it up on its own; edit or remove the file there.",
                            g.key()
                        ),
                        "Drop this material's texture file: the parts go back to their own\ncolour, and to their printed marks if those are switched on.",
                    );
                    c3d_artwork_file(
                        ui,
                        "Load mark\u{2026}",
                        "Unload mark",
                        &mark,
                        format!(
                            "Pick a drawing (an image or an SVG with a transparent background)\nto print on this material instead of the pad family's own marks. It\ngoes in as textures/{}@mark.png and is printed in the mark ink,\nover the material's own colour. Needs \"print the pad's marks\" on.",
                            g.key()
                        ),
                        "Delete this material's own mark file, so its parts print the pad\nfamily's marks again.",
                    );
                }
                None => {
                    ui.add_enabled(false, egui::Button::new("Load texture\u{2026}"))
                        .on_hover_text("This model is inside the program's own files, which nothing can\nwrite to. Set a \"3D controller models\" folder in Settings and\ncopy the model there to give it textures of your own.");
                    ui.add_enabled(false, egui::Button::new("Load mark\u{2026}"))
                        .on_hover_text("Same: a mark file needs somewhere to be written.");
                }
            }
            if fin != base {
                if super::kit::body_button(ui, "Reset finish", false)
                    .on_hover_text("Back to the model's own gloss, polish, artwork and marks (the ones\nset under Light and finish).")
                    .clicked()
                {
                    fin = base;
                    mats.remove(&finish_key(g));
                }
            }
        });
    let col_changed = col32 != before;
    let fin_changed = fin != fin_before;
    if col_changed || fin_changed {
        let c = col32.to_array();
        mats.insert(g.key().to_string(), serde_json::json!([c[0], c[1], c[2], c[3]]));
        if fin_changed {
            c3d_write_finish(mats, g, base, fin);
        }
    }
    (col_changed || fin_changed, open)
}

/// The extensions the viewer will read an artwork file as, and the one a picked
/// image is copied in under.
const C3D_ARTWORK_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "svg"];

/// Which artwork files (if any) a stem already has, across every extension the
/// viewer reads: a group can be painted by `shell_main.png` or `shell_main.svg`,
/// and it is the stem the editor chose, not the suffix, that it can name.
fn c3d_artwork_files(stem: &std::path::Path) -> Vec<std::path::PathBuf> {
    C3D_ARTWORK_EXT
        .iter()
        .filter_map(|e| {
            let p = stem.with_extension(e);
            p.is_file().then_some(p)
        })
        .collect()
}

/// One artwork file's pair of buttons: put a picked image where the artwork
/// lookup reads it, and take it back out again. The Unload button only shows when
/// the file is actually there, so the window never offers to delete something it
/// did not put there.
///
/// Deleting is the honest thing to offer: the file IS the setting — there is no
/// "this model's texture" flag to clear — and the viewer notices on its own a
/// moment later, because it re-reads the model's folder on a slow clock.
fn c3d_artwork_file(
    ui: &mut egui::Ui,
    load: &str,
    unload: &str,
    stem: &std::path::Path,
    load_tip: String,
    unload_tip: &str,
) {
    if super::kit::body_button(ui, load, false).on_hover_text(load_tip).clicked() {
        c3d_texture_pick_async(ui.ctx(), stem.to_path_buf());
    }
    let files = c3d_artwork_files(stem);
    if !files.is_empty() {
        if super::kit::body_button(ui, unload, false)
            .on_hover_text(format!(
                "{unload_tip}\n\nRemoves {}.",
                files
                    .iter()
                    .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .clicked()
        {
            let mut any = false;
            for p in &files {
                if std::fs::remove_file(p).is_ok() {
                    any = true;
                }
            }
            if any {
                ui.ctx().request_repaint();
            }
        }
    }
}

/// Pick an image off the disk on its OWN thread (a blocking dialog on the UI
/// thread starves the overlay's rendering) and copy it into the model's
/// `textures/` folder under the given stem, keeping whatever extension the picked
/// file has — a vector the user drew stays a vector, and the viewer rasterizes it
/// on load either way. Nothing else is needed: the viewer re-probes the model's
/// files on a slow clock and rebuilds the artwork when a name appears.
fn c3d_texture_pick_async(ctx: &egui::Context, stem: std::path::PathBuf) {
    let ctx = ctx.clone();
    crate::main_pin::release();
    std::thread::spawn(move || {
        let Some(src) = rfd::FileDialog::new()
            .add_filter("Image", C3D_ARTWORK_EXT)
            .pick_file()
        else {
            return;
        };
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let target = stem.with_extension(&ext);
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::copy(&src, &target).is_ok() {
            ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod finish_param_tests {
    use super::*;
    use crate::model::material::{Finish, MaterialGroup, N_GROUPS};

    /// The `materials` map keeps holding bare colour arrays, so a patch saved
    /// before finishes existed still reads exactly as it did — and gains no
    /// override, which is what keeps its groups on the model's base.
    #[test]
    fn plain_colour_entries_carry_no_finish_override() {
        let mats: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(r#"{"face_a": [40, 40, 42], "trigger": [9, 9, 10, 200]}"#)
                .expect("the old format");
        let base = Finish { gloss: 0.5, polish: 0.2, art: 0.7, marks: true, mark_col: [0.0; 4] };
        assert_eq!(read_finish(&mats, MaterialGroup::FaceA, base), None);
        let mut fin = [base; N_GROUPS];
        c3d_apply_finishes(&mut fin, &mats);
        assert_eq!(fin[MaterialGroup::FaceA as usize], base);
    }

    /// egui sizes the 2D colour square by `spacing.slider_width` — a hundred by
    /// default, whatever room it is handed — which is what left the material window
    /// wider than its own picker: a small square beside a strip of empty panel. The
    /// window takes its width from the picker instead, and this checks that the two
    /// settings together fill the panel with the picker — and that everything under
    /// it, the finish rows least of all, stays inside the same width rather than
    /// hanging a value box and a label past the frame.
    #[test]
    fn the_picker_fills_the_width_it_is_given() {
        let ctx = egui::Context::default();
        let mut content = egui::Rect::ZERO;
        // `run` returns the pass's FullOutput; only the laid-out rect below matters.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::Window::new("the material")
                .fixed_pos(egui::pos2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.spacing_mut().slider_width = C3D_MATWIN_W;
                    ui.set_width(C3D_MATWIN_W);
                    let mut c = egui::Color32::from_rgb(120, 130, 140);
                    egui::widgets::color_picker::color_picker_color32(
                        ui,
                        &mut c,
                        egui::widgets::color_picker::Alpha::OnlyBlend,
                    );
                    // The rows under the picker, drawn through the same helper the
                    // window uses, at the values that make their number boxes widest.
                    let mut gloss = 0.671116f32;
                    let mut polish = 0.07516f32;
                    let mut art = 1.0f32;
                    c3d_finish_row(ui, &mut gloss, "gloss", "");
                    c3d_finish_row(ui, &mut polish, "polish", "");
                    c3d_finish_row(ui, &mut art, "artwork", "");
                    content = ui.min_rect();
                });
        });
        assert!(content.width() > 0.0, "the window drew nothing");
        println!(
            "window {}x{} (picker {C3D_MATWIN_W})",
            content.width(),
            content.height()
        );
        // The picker's square is as wide as the window: no dead space beside it,
        // and nothing (the RGBA row or a finish row least of all) spills past its
        // edge.
        assert!(
            (content.width() - C3D_MATWIN_W).abs() < 1.0,
            "the panel is {} wide for a picker of {C3D_MATWIN_W}",
            content.width()
        );
        // And taller than the square alone, which is the bars, the alpha rail and
        // the RGBA row stacked under it.
        assert!(
            content.height() > C3D_MATWIN_W + 60.0,
            "the picker drew only {} px tall",content.height()
        );
    }

    /// A group's own finish round-trips through the map and lands on its group
    /// alone; an override equal to the base is what a "reset" writes, and the
    /// reader treats it as the base.
    #[test]
    fn a_groups_finish_round_trips_through_the_map() {
        let base = Finish { gloss: 0.0, polish: 0.45, art: 0.0, marks: true, mark_col: [0.0; 4] };
        let f = Finish { gloss: 0.6, polish: 0.9, art: 1.0, marks: false, mark_col: [0.9, 0.7, 0.2, 1.0] };
        let mut mats = serde_json::Map::new();
        mats.insert(finish_key(MaterialGroup::ShellMain), finish_json(f));
        assert_eq!(read_finish(&mats, MaterialGroup::ShellMain, base), Some(f));
        let mut fin = [base; N_GROUPS];
        c3d_apply_finishes(&mut fin, &mats);
        assert_eq!(fin[MaterialGroup::ShellMain as usize], f);
        assert_eq!(fin[MaterialGroup::FaceB as usize], base);
        // A stored override that happens to equal the base reads as the base,
        // and `is_base` is what lets the window drop the key instead of pinning
        // a value a model-wide change could never reach.
        let mut same = serde_json::Map::new();
        same.insert(
            finish_key(MaterialGroup::ShellMain),
            finish_json(base),
        );
        assert!(read_finish(&same, MaterialGroup::ShellMain, base).is_some_and(|x| x.is_base()));
    }

    /// The materials on screen, as a user might have them: a couple of colours of
    /// their own, one group's finish pushed to a glossy one with ink of its own,
    /// and every other group left on a model-wide base that is NOT the program's
    /// stock plastic (they moved the section's own gloss/print sliders).
    fn a_tuned_set() -> (crate::model::Scheme, crate::model::material::Finishes) {
        let mut cols = [[12u8, 12, 12, 255]; N_GROUPS];
        cols[MaterialGroup::FaceA as usize] = [200, 40, 40, 255];
        cols[MaterialGroup::Trigger as usize] = [9, 9, 10, 200];
        cols[MaterialGroup::BackSide as usize] = [30, 30, 34, 255];
        let base =
            Finish { gloss: 0.4, polish: 0.1, art: 0.0, marks: false, mark_col: [0.0; 4] };
        let mut fin = [base; N_GROUPS];
        fin[MaterialGroup::ShellMain as usize] = Finish {
            gloss: 0.9,
            polish: 0.8,
            art: 1.0,
            marks: true,
            mark_col: [0.9, 0.7, 0.2, 1.0],
        };
        (cols, fin)
    }

    /// A saved preset is a full set: every group's colour AND its finish, so
    /// loading the file onto a node set up some other way gives back the look it
    /// was saved from — not only its palette. Written, read back as a file and
    /// applied through the same two helpers a load uses.
    #[test]
    fn a_preset_is_a_full_set_of_materials() {
        let (cols, fin) = a_tuned_set();
        let map = c3d_preset_map(&cols, &fin);
        // Colour and finish side by side, one pair per editable group (the mic is
        // fixed plastic, so it has neither).
        let editable = crate::model::material::ROWS.iter().map(|(_, gs)| gs.len()).sum::<usize>();
        assert_eq!(map.len(), editable * 2, "{map:?}");
        for (_, groups) in crate::model::material::ROWS {
            for &g in *groups {
                assert!(map.contains_key(g.key()), "{} has no colour", g.key());
                assert!(map.contains_key(&finish_key(g)), "{} has no finish", g.key());
            }
        }
        // Through the file: written as JSON text and read back the way
        // `c3d_read_preset` does.
        let text = serde_json::to_string_pretty(&serde_json::Value::Object(map.clone()))
            .expect("a preset writes");
        assert!(text.contains("\"shell@finish\""), "{text}");
        let back: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&text).expect("the preset reads");

        // Applied onto a node that had nothing of its own: the same two helpers a
        // preset pick uses, from the other node's defaults.
        let mut got_cols = [[180u8, 180, 180, 255]; N_GROUPS];
        c3d_apply_materials(&mut got_cols, &back);
        let mut got_fin = [Finish::BASE; N_GROUPS];
        c3d_apply_finishes(&mut got_fin, &back);
        // Group by group, because one group sits outside the format on purpose: the
        // mic capsule is fixed cloudy-white plastic, so a preset has neither its
        // colour nor its finish to offer and the node keeps its own.
        for &g in MaterialGroup::ALL.iter() {
            if g == MaterialGroup::Mic {
                assert_eq!(got_cols[g as usize], [180, 180, 180, 255], "the mic is editable?");
                assert_eq!(got_fin[g as usize], Finish::BASE, "the mic is editable?");
                continue;
            }
            assert_eq!(got_cols[g as usize], cols[g as usize], "{}: colour", g.key());
            assert_eq!(got_fin[g as usize], fin[g as usize], "{}: finish", g.key());
        }
        // And the print's own ink — the part an older `@finish` array left off
        // entirely — came back with it.
        assert_eq!(
            got_fin[MaterialGroup::ShellMain as usize].mark_col,
            [0.9, 0.7, 0.2, 1.0]
        );
    }

    /// The other half of "a full set", and the trade-off it makes: a group the
    /// user never touched still travels with the finish it was drawn with, so a
    /// preset outranks a later change to the section's model-wide sliders. That is
    /// what makes a preset reproduce a pad instead of a palette.
    #[test]
    fn a_preset_outranks_a_later_model_wide_change() {
        let (cols, fin) = a_tuned_set();
        let back = c3d_preset_map(&cols, &fin);
        // The same node, its section's gloss since turned up to the program's
        // stock setting. Every group the preset filled keeps what it was saved
        // with; the mic, which no preset writes, is the only one that follows.
        let mut got = [Finish::BASE; N_GROUPS];
        c3d_apply_finishes(&mut got, &back);
        for (_, groups) in crate::model::material::ROWS {
            for &g in *groups {
                assert_eq!(got[g as usize], fin[g as usize], "{}", g.key());
            }
        }
        // A group the user never opened kept the model-wide finish it was drawn
        // with, rather than the node's newer stock one.
        assert!(!got[MaterialGroup::Bumper as usize].marks);
        assert_eq!(got[MaterialGroup::Bumper as usize].gloss, 0.4);
    }

    /// A model that authors its own plastic is not flattened by the program's
    /// stock values: the section's model-wide pills reach the groups only once
    /// they have actually been moved, because an absent param is nobody's choice.
    #[test]
    fn a_models_own_materials_survive_an_untouched_base() {
        let mut s: Snarl<NodeData> = Snarl::new();
        let n = s.insert_node(
            egui::Pos2::ZERO,
            NodeData {
                module_id: "display.controller3d".into(),
                display_name: "display.controller3d".into(),
                category: "test".into(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                params: std::collections::HashMap::new(),
                subpatch: None,
                extra: crate::canvas::node::NodeExtra::default(),
            },
        );
        // A model that authors nothing still starts at the program's base with the
        // family's marks, exactly as before a palette could author finishes.
        let plain = c3d_default_finishes(&s, n, "DualSense");
        assert_eq!(plain, crate::model::material::default_finishes("DualSense"));
        // Nothing moved: the palette's authored finishes, field for field.
        let kept = c3d_default_finishes(&s, n, "Steam Controller");
        assert_eq!(kept, crate::model::material::default_finishes("Steam Controller"));
        assert!(kept[MaterialGroup::Bumper as usize].gloss > 0.5, "{kept:?}");
        // One pill moved: that number is now a decision about the whole pad, and
        // it outranks the model — while the fields no pill owns ride on.
        s.get_node_mut(n)
            .unwrap()
            .params
            .insert("gloss".into(), serde_json::json!(0.2));
        let moved = c3d_default_finishes(&s, n, "Steam Controller");
        assert!(moved.iter().all(|f| f.gloss == 0.2), "{moved:?}");
        assert_eq!(
            moved[MaterialGroup::Bumper as usize].polish,
            kept[MaterialGroup::Bumper as usize].polish
        );
        // The printed-marks switch is a decision of its own, made the same way.
        s.get_node_mut(n)
            .unwrap()
            .params
            .insert("glyphs".into(), serde_json::json!(false));
        let off = c3d_default_finishes(&s, n, "Steam Controller");
        assert!(off.iter().all(|f| !f.marks), "{off:?}");
    }
}

/// A range control: a plain label, then one range slider filling the rest of the
/// row. No accent chip and no numbers in the row — they took more room than the
/// rail and read as two controls. The two ends are in the tooltip, where they
/// can be read without costing width. `def` is what a double-click on the rail
/// restores. Returns true when a handle moved.
pub(crate) fn c3d_range_pill(
    ui: &mut egui::Ui,
    node: NodeId,
    rect: egui::Rect,
    label: &str,
    lo: &mut f32,
    hi: &mut f32,
    def: (f32, f32),
    hover: &str,
) -> bool {
    // The label, plain text at the row's left; the rail gets everything after.
    let font = super::simple_bodies::control_font();
    let col = ui.visuals().text_color();
    let short = super::simple_bodies::pill_label_parts(label).0;
    let label_w = ui.painter().layout_no_wrap(short.to_string(), font.clone(), col).size().x + 8.0;
    ui.painter().text(
        egui::pos2(rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        short,
        font,
        col,
    );
    let rail = egui::Rect::from_min_max(egui::pos2(rect.left() + label_w, rect.top()), rect.max);
    if rail.width() < 26.0 {
        return false;
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rail)
            .layout(egui::Layout::left_to_right(egui::Align::Center))
            .id_salt(("c3d_range", node, label)),
    );
    // The rail fills the row it was handed, so a compact Inspector's slim row
    // gets a rail to match rather than one that stands over the next line.
    child.spacing_mut().interact_size.y = rect.height();
    // The values live here, not in the row: what each end means, and what it is
    // set to now.
    let tip = format!(
        "{hover}\n\nCurrent: {:.0}% … {:.0}%\nDouble-click the rail for the defaults.",
        *lo * 100.0,
        *hi * 100.0
    );
    // The full rail width: the slider insets its own track by a handle each end,
    // so the handles land on the row's edges and the drag target is as wide as
    // the cell.
    crate::canvas::header_controls::range_slider(&mut child, lo, hi, def.0, def.1, rail.width())
        .on_hover_text(tip)
        .changed()
}

/// Save a controller's whole material set to a `.fxcol` JSON file. The native
/// dialog runs on its OWN thread — a blocking dialog on the UI thread starves the
/// overlay viewport's rendering (white bars, dead hotkeys) until dismissed.
pub(crate) fn controller3d_scheme_save(
    scheme: &crate::model::Scheme,
    finish: &crate::model::material::Finishes,
) {
    controller3d_scheme_save_in(scheme, finish, None);
}

/// The same, the file dialog opening in `dir` - a model's presets folder.
pub(crate) fn controller3d_scheme_save_in(
    scheme: &crate::model::Scheme,
    finish: &crate::model::material::Finishes,
    dir: Option<std::path::PathBuf>,
) {
    let map = c3d_preset_map(scheme, finish);
    c3d_save_preset_map(&map, dir);
}

/// Build the `.fxcol` map for a whole set of materials: every editable group's
/// colour AND its finish, as the viewer drew them. A colour preset is a full set
/// on purpose — the look a user tuned (a glossy shell, a matte trigger with its
/// legends in a colour of its own) is one thing, and saving only the RGB of it
/// loses half.
///
/// The trade-off is deliberate: a file that pins every group's finish also pins
/// it against the section-level base (`gloss` / `polish` / `artwork` / `print`),
/// because a `"<group>@finish"` entry outranks that. Loading a preset therefore
/// makes those sliders stop reaching the pad until it is reset or edited
/// group-by-group — which is what "apply this saved look" has to mean if the look
/// included per-group finishes. A hand-written colour-only file (the older shape,
/// and every built-in preset) carries no `@finish` keys and leaves the groups on
/// the node's own base.
pub(crate) fn c3d_preset_map(
    scheme: &crate::model::Scheme,
    finish: &crate::model::material::Finishes,
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    for (_, groups) in crate::model::material::ROWS {
        for &g in *groups {
            let c = scheme[g as usize];
            // Opaque colours save as RGB (hand-edit friendly); translucent
            // ones carry the alpha as a 4th component.
            let v = if c[3] == 255 {
                serde_json::json!([c[0], c[1], c[2]])
            } else {
                serde_json::json!([c[0], c[1], c[2], c[3]])
            };
            map.insert(g.key().to_string(), v);
            map.insert(finish_key(g), finish_json(finish[g as usize]));
        }
    }
    map
}

/// Hand an already-built map to the save dialog (see
/// [`controller3d_scheme_save_in`] for how the map comes to be).
pub(crate) fn c3d_save_preset_map(
    map: &serde_json::Map<String, serde_json::Value>,
    dir: Option<std::path::PathBuf>,
) {
    let map = map.clone();
    crate::main_pin::release();
    std::thread::spawn(move || {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("FlexInput Colours", &["fxcol"])
            .set_file_name("controller.fxcol");
        if let Some(dir) = dir.filter(|d| std::fs::create_dir_all(d).is_ok()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file()
        {
            if let Ok(json) = serde_json::to_string_pretty(&serde_json::Value::Object(map)) {
                let _ = std::fs::write(path, json);
            }
        }
    });
}

/// Save an X-ray ghost colour map to a `.fxcol` file: the same shape as a model
/// scheme (`"group" → [r, g, b(, a)]`), but usually only part-filled, because a
/// group the file leaves out keeps the hue the class gives it. A whole-scheme file
/// loaded here is harmless — the renderer only ever reads the groups that ARE
/// inputs. Dialog on its own thread, as above.
pub(crate) fn controller3d_xray_save_in(map: &serde_json::Map<String, serde_json::Value>, dir: Option<std::path::PathBuf>) {
    let map = map.clone();
    crate::main_pin::release();
    std::thread::spawn(move || {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("FlexInput Colours", &["fxcol"])
            .set_file_name("xray.fxcol");
        if let Some(dir) = dir.filter(|d| std::fs::create_dir_all(d).is_ok()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file() {
            if let Ok(json) = serde_json::to_string_pretty(&serde_json::Value::Object(map)) {
                let _ = std::fs::write(path, json);
            }
        }
    });
}

/// Pick + parse a `.fxcol` on a worker thread (same UI-starvation reason as
/// above); the map is delivered via the `(chan, uid)` temp channel. Each
/// caller drains its OWN channel — the module body uses `"c3d_matload"`
/// (→ node params), a pin's inspector strip uses `"c3d_pin_matload"`
/// (→ that pin's `c3d_materials` override) — so a module-side load can never
/// be swallowed by a pinned instance or vice versa.
pub(crate) fn controller3d_scheme_load_async(ctx: &egui::Context, chan: &'static str, uid: usize) {
    let ctx = ctx.clone();
    crate::main_pin::release();
    std::thread::spawn(move || {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("FlexInput Colours", &["fxcol"])
            .pick_file()
        else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else { return };
        let Some(map) = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.as_object().cloned())
        else {
            return;
        };
        ctx.data_mut(|d| d.insert_temp(egui::Id::new((chan, uid)), map));
        ctx.request_repaint();
    });
}

/// The narrowest each group of drawing settings reads at, and the widest of them: what the
/// surface is told the rows need, so the viewport is never drawn narrower than a band of
/// settings and the two always end on the same edge.
const C3D_VIEW_W: f32 = 84.0;
const C3D_ALPHA_W: f32 = 96.0;
const C3D_FADE_W: f32 = 96.0;
const C3D_TOUCH_W: f32 = 96.0;
const C3D_MOTION_W: f32 = 104.0;
const C3D_XRAY_W: f32 = 96.0;
const C3D_XRAY_STYLE_W: f32 = 150.0;
/// The ghost opacity range: a plain label and the rail. (The label is text, not
/// an accent chip, and the two ends are in the tooltip, so the row is only as
/// wide as the rail needs to be draggable.)
const C3D_XRAY_OP_W: f32 = 176.0;
/// The "as highlights" word switch.
const C3D_XRAY_TINT_W: f32 = 110.0;
/// The trigger-pull exponent: its word and the curve box that sets it.
const C3D_TRIG_GAMMA_W: f32 = 116.0;
/// The "calibrated inputs" word switch.
const C3D_CAL_W: f32 = 118.0;
/// Light and finish: two angles, three material numbers, artwork and a switch.
/// None wants more room than the X-ray opacity rail, so the module's narrowest
/// stays what it was.
const C3D_LIGHT_AZ_W: f32 = 118.0;
const C3D_LIGHT_EL_W: f32 = 118.0;
const C3D_LIGHT_POWER_W: f32 = 128.0;
const C3D_AMBIENT_W: f32 = 104.0;
const C3D_GLOSS_W: f32 = 96.0;
const C3D_POLISH_W: f32 = 104.0;
const C3D_ART_W: f32 = 116.0;
const C3D_GLYPH_W: f32 = 128.0;
const C3D_WIDEST_GROUP: f32 = if C3D_XRAY_OP_W > C3D_XRAY_STYLE_W {
    C3D_XRAY_OP_W
} else {
    C3D_XRAY_STYLE_W
};
/// The model picker wants its caption cell and a box that can hold a folder name.
const C3D_PICKER_W: f32 = 190.0;
pub(crate) fn show_controller3d_body(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    parents: Option<&AutomapGlowParent<'_>>,
    body_w: f32,
    body_h: f32,
) {
    use crate::model;

    // Async .fxcol load result (worker-thread file dialog) → node params.
    if let Some(map) = ui.ctx().data_mut(|d| {
        d.remove_temp::<serde_json::Map<String, serde_json::Value>>(egui::Id::new((
            "c3d_matload",
            node_id.0,
        )))
    }) {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params
                .insert("materials".into(), serde_json::Value::Object(map));
        }
    }
    // The X-ray colours' own channel, so a load meant for one editor can never be
    // swallowed by the other (see `controller3d_scheme_load_async`).
    if let Some(map) = ui.ctx().data_mut(|d| {
        d.remove_temp::<serde_json::Map<String, serde_json::Value>>(egui::Id::new((
            "c3d_xrayload",
            node_id.0,
        )))
    }) {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params
                .insert("xray_colors".into(), serde_json::Value::Object(map));
            // A file the user picked is a preset of its own, not any listed one.
            node.params
                .insert("xray_colour_preset".into(), serde_json::Value::String("custom".into()));
        }
    }

    // Model override ("" / "auto" = auto-detect from the connected device).
    let override_name = snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("model").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();

    // Auto-detect the skin by tracing the Device bus (input 0) back to the
    // physical source — through Remapper/Gyro/Fork/sub-patches, not just a
    // direct device.source wire. Also yields the source's stick deadzone.
    // `parents` is what lets the walk pop OUT through a `subpatch.inlet` into
    // the enclosing canvas — without it a viewer living inside a sub-patch can
    // never reach its device, and the model renders inert (the pinned renderer
    // has always passed its bridged parent; the body used to pass `None`).
    let traced = snarl
        .in_pin(InPinId { node: node_id, input: 0 })
        .remotes
        .first()
        .copied()
        .map(|src| controller3d_physical_devices(snarl, src, parents))
        .unwrap_or_default();
    let (devs, deadzone) = controller3d_devices_and_deadzone(traced);
    let dev_id = devs.first().cloned();
    let resolved = if !override_name.is_empty() && override_name != "auto" {
        override_name.clone()
    } else {
        model::model_for_devices(&devs)
            .unwrap_or_else(model::default_model)
    };

    // The drawn pose, from the first of these that's present. All three are in
    // the canonical IMU frame, so all go through `to_view_basis`; identity if
    // none. The Gyro module already applies any orientation scale to the
    // integration rate (the only place scaling a full 3D pose is continuous),
    // so the viewer just displays the quaternion as received.
    //  1. the Orientation pin (index 1): an explicit wire always wins, so a
    //     graph can pose the model from anything, not just its own device.
    //  2. a 3DOF to 2D feeding the Device bus: it integrates a pose for its
    //     Orientation output anyway, so take it from that output's mirror
    //     (`last_out[5]`, what its preview draws). The pose arrives along with
    //     the bus - no extra wire - and the walk is the skin auto-detect's, so
    //     a 3DOF behind a Combiner or across a sub-patch boundary counts.
    //  3. a plain device that publishes its fused pose on the bus pin
    //     `orientation` (a Joy-Con 2 does), from the live device signals.
    let quat_from = |v: glam::Vec4| -> Option<glam::Quat> {
        let q = glam::Quat::from_xyzw(v.x, v.y, v.z, v.w);
        (q.length_squared() > 1e-6).then(|| to_view_basis(q.normalize()))
    };
    let orientation = snarl
        .get_node(node_id)
        .and_then(|n| n.extra.last_signals.get(1).copied().flatten())
        .and_then(|s| match s {
            Signal::Vec4(v) => Some(v),
            _ => None,
        })
        .and_then(quat_from)
        .or_else(|| {
            snarl
                .in_pin(InPinId { node: node_id, input: 0 })
                .remotes
                .first()
                .copied()
                .and_then(|src| controller3d_3dof_node(snarl, src, parents))
                .and_then(|dof| snarl.get_node(dof))
                .and_then(|n| n.extra.last_out.get(5).copied().flatten())
                .and_then(|s| match s {
                    Signal::Vec4(v) => Some(v),
                    _ => None,
                })
                .and_then(quat_from)
        })
        .or_else(|| {
            dev_id.as_ref().and_then(|dev| {
                live_signals
                    .get(&(dev.to_string(), "orientation".to_string()))
                    .and_then(|s| match s {
                        Signal::Vec4(v) => Some(*v),
                        _ => None,
                    })
            })
            .and_then(quat_from)
        });
    // Kept for the motion cue, which needs a pose to turn the accelerometer
    // into world axes: auto-fed (tiers 2 and 3) counts as wired.
    let wired_orientation = orientation;
    let orientation = orientation.unwrap_or(glam::Quat::IDENTITY);

    ui.vertical(|ui| {
        // The viewport under the rows is what the module's corner grip sizes (`kit::Surface`).
        // The viewport under the rows is what the module's corner grip sizes (`kit::Surface`).
        let mut surface = super::kit::Surface::begin(ui, node_id, body_w, body_h, egui::vec2(80.0, 60.0));
        // Model picker: Auto (device) + every available model folder.
        let models = model::available_models();
        let mut sel = if override_name.is_empty() { "auto".to_string() } else { override_name.clone() };
        let mut new_sel: Option<String> = None;
        // The drawing settings, read once here and written back as each one changes.
        let mut pitch_deg = snarl
            .get_node(node_id)
            .and_then(|n| n.params.get("cam_pitch").and_then(|v| v.as_f64()))
            .unwrap_or(C3D_DEFAULT_PITCH_DEG as f64) as f32;
        let mut opacity = snarl
            .get_node(node_id)
            .and_then(|n| n.params.get("overlay_alpha").and_then(|v| v.as_f64()))
            .unwrap_or(1.0) as f32;
        let mut tail = snarl
            .get_node(node_id)
            .and_then(|n| n.params.get("highlight_tailoff").and_then(|v| v.as_f64()))
            .unwrap_or(0.25) as f32;
        let mut touch_glow = c3d_capacitive_glow(snarl, node_id);
        let mut motion = c3d_motion_amount(snarl, node_id);
        // `xray_visible` is unset on a module that has never had it moved, which means the
        // renderer's own value: show that number in the pill rather than an empty box.
        let mut xray_pct =
            c3d_xray_visible(snarl, node_id).unwrap_or(crate::model::callback::GHOST_VIS_LOW) * 100.0;
        // Read with the other settings: the pill's `write` closure holds snarl
        // mutably, so the style can't be read from it later.
        let mut xray_style = c3d_xray_style(snarl, node_id);

        // Wide enough, the settings go in a column of their own on the left and the viewport
        // beside them, as tall as the module (or the settings, if they're taller), a bar
        // between the two sharing the width out. Narrower, the viewport is under the rows.
        let rows_min = C3D_WIDEST_GROUP.max(C3D_PICKER_W);
        let wide = super::kit::beside(snarl, node_id, surface.size.x, rows_min, 160.0, "view_frac", 0.55);
        let top_left = ui.cursor().min;
        let mut columns = wide.map(|b| {
            let mut col = |x: f32, cw: f32| {
                ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_size(egui::pos2(top_left.x + x, top_left.y), egui::vec2(cw, 1.0e5)))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                )
            };
            let left = col(0.0, b.left_w);
            let right = col(b.left_w + super::kit::BESIDE_BAR_W, b.right_w);
            (b, left, right)
        });
        let parent: &mut egui::Ui = ui;
        let ui: &mut egui::Ui = match columns.as_mut() {
            Some((_, left, _)) => left,
            None => &mut *parent,
        };
        // The rows are drawn at the width the surface was given - or their column's - so the
        // viewport and the settings end on the same edge and the corner grip means what it says.
        let w = wide.map_or(surface.size.x, |b| b.left_w);
        // Bound the flow to that width. A ComboBox, a fold and a grid of swatches each fill
        // whatever room they are handed, which is the frame as it was the frame before - so
        // without this the module can be dragged wider and never narrower.
        ui.set_max_width(w);
        let band = super::curve_rows::band_h(ui);
        let ctrl = band - 4.0;

        // Model picker: Auto (device) + every available model folder. The caption is painted
        // in a fixed cell and the picker takes the rest of the row, so a long model folder
        // name is the ComboBox's problem rather than the module's.
        {
            let (row, _) = ui.allocate_exact_size(egui::vec2(w, band), egui::Sense::hover());
            let font = egui::TextStyle::Small.resolve(ui.style());
            let weak = ui.visuals().weak_text_color();
            ui.painter().text(
                egui::pos2(row.left(), row.center().y),
                egui::Align2::LEFT_CENTER,
                "Model",
                font,
                weak,
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_max(egui::pos2(row.left() + 44.0, row.top()), row.max))
                    .layout(egui::Layout::left_to_right(egui::Align::Center))
                    .id_salt(("c3d_model_row", node_id)),
            );
            let sel_text = if sel == "auto" { "Auto (device)".to_string() } else { sel.clone() };
            egui::ComboBox::from_id_salt(("c3d_model", node_id))
                .width(child.available_width())
                .selected_text(sel_text)
                .show_ui(&mut child, |ui| {
                    if ui.selectable_value(&mut sel, "auto".to_string(), "Auto (device)").changed() {
                        new_sel = Some(String::new());
                    }
                    for m in &models {
                        if ui.selectable_value(&mut sel, m.clone(), m).changed() {
                            new_sel = Some(m.clone());
                        }
                    }
                });
        }
        if let Some(val) = new_sel {
            // Unless the user opted to keep custom colours, swapping the model
            // resets the scheme to the new model's defaults.
            let keep = snarl
                .get_node(node_id)
                .and_then(|n| n.params.get("keep_colors").and_then(|v| v.as_bool()))
                .unwrap_or(false);
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("model".to_string(), serde_json::Value::String(val));
                if !keep {
                    node.params.remove("materials");
                }
            }
        }

        // Per-node colour scheme + overlay opacity. Colours default to the
        // model's tuned palette; overrides persist under `materials`.
        // Folded until wanted, by a heading like every other section's - and saved with
        // the patch, where egui's own fold forgot it.
        if super::curve_rows::section(ui, snarl, node_id, "colours", "Colours", false) {
                let defaults = crate::model::default_scheme(&resolved);
                let mut mats: serde_json::Map<String, serde_json::Value> = snarl
                    .get_node(node_id)
                    .and_then(|n| n.params.get("materials"))
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                let mut mats_changed = false;
                let read_col = |mats: &serde_json::Map<String, serde_json::Value>,
                                g: crate::model::MaterialGroup,
                                def: [u8; 4]| -> [u8; 4] {
                    mats.get(g.key())
                        .and_then(|v| v.as_array())
                        .and_then(|a| {
                            if a.len() >= 3 {
                                Some([
                                    a[0].as_u64()? as u8,
                                    a[1].as_u64()? as u8,
                                    a[2].as_u64()? as u8,
                                    a.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                                ])
                            } else {
                                None
                            }
                        })
                        .unwrap_or(def)
                };
                // A pill per material: what it colours - the pad's own icon where there is
                // one, a word where there isn't - and its swatch, wrapping across as many
                // rows as the module's width needs. It was a grid of rows whose Buttons row
                // was seven swatches wide, which set the module's width when it unfolded.
                // A preset first: the model's own colours as it launched, a plain grey, or one
                // saved to the user models folder (Save… opens there).
                {
                    let presets = c3d_user_presets(&resolved);
                    let current = snarl
                        .get_node(node_id)
                        .and_then(|n| n.params.get("colour_preset").and_then(|v| v.as_str()).map(str::to_string))
                        .unwrap_or_else(|| if mats.is_empty() { "original".into() } else { "custom".into() });
                    let mut opts: Vec<(String, String)> = vec![("original".into(), "original".into()), ("gray".into(), "gray".into())];
                    opts.extend(presets.iter().map(|(name, _)| (format!("user:{name}"), name.clone())));
                    if current == "custom" {
                        opts.push(("custom".into(), "custom".into()));
                    }
                    let shown: Vec<(String, &str)> = opts.iter().map(|(k, l)| (k.clone(), l.as_str())).collect();
                    let (pr, _) = ui.allocate_exact_size(egui::vec2(w, band), egui::Sense::hover());
                    let pr = egui::Rect::from_min_size(egui::pos2(pr.left(), pr.center().y - ctrl * 0.5), egui::vec2(pr.width(), ctrl));
                    if let Some(pick) = super::curve_rows::pill_combo(ui, pr, "preset", &current, &shown,
                        "Colour presets: the model's colours as it launched, a plain grey, or one you saved\n\
                         (Save… puts it in the user models folder, where this list finds it).\n\
                         A saved preset is a full set: each material's finish travels with its colour.",
                        ("c3d_preset", node_id))
                    {
                        let map: Option<serde_json::Map<String, serde_json::Value>> = match pick.as_str() {
                            "original" => None,
                            "gray" => Some(c3d_gray_preset()),
                            other => other.strip_prefix("user:").and_then(|name| {
                                let path = &presets.iter().find(|(n, _)| n == name)?.1;
                                serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(path).ok()?).ok()?.as_object().cloned()
                            }),
                        };
                        if let Some(node) = snarl.get_node_mut(node_id) {
                            match map {
                                Some(m) => {
                                    node.params.insert("materials".into(), serde_json::Value::Object(m.clone()));
                                    mats = m;
                                }
                                None => {
                                    node.params.remove("materials");
                                    mats.clear();
                                }
                            }
                            node.params.insert("colour_preset".into(), serde_json::Value::String(pick));
                        }
                    }
                }
                let groups: Vec<crate::model::MaterialGroup> = crate::model::material::ROWS
                    .iter()
                    .flat_map(|(_, gs)| gs.iter().copied())
                    .collect();
                // A copy to read from: the grid writes changes into `mats` while
                // its colour source reads it.
                let mats_read = mats.clone();
                // The finish each group falls back to — the model's base with the
                // printed-marks default already applied, so the tickbox a swatch
                // opens on shows the switch the renderer has rather than the
                // model-wide one, and a reset lands on it.
                let defaults_fin = c3d_default_finishes(snarl, node_id, &resolved);
                let mut opened: Option<(crate::model::MaterialGroup, egui::Pos2)> = None;
                let mut pasted: Option<(crate::model::MaterialGroup, crate::model::material::Finish)> = None;
                if c3d_color_pill_grid(
                    ui, ("c3d_col_pill", node_id.0), w, band, ctrl, &groups,
                    |g, col| {
                        mats.insert(g.key().to_string(), serde_json::json!([col[0], col[1], col[2], col[3]]));
                    },
                    |g| read_col(&mats_read, g, defaults[g as usize]),
                    |g| Some(read_finish(&mats_read, g, defaults_fin[g as usize]).unwrap_or(defaults_fin[g as usize])),
                    &mut pasted,
                    &mut opened,
                ) {
                    mats_changed = true;
                }
                // A whole material pasted onto a group: its colour arrived with
                // the change the grid already reported, its finish lands here.
                if let Some((g, f)) = pasted {
                    c3d_write_finish(&mut mats, g, defaults_fin[g as usize], f);
                    mats_changed = true;
                }
                // A swatch click opens that material's window, and the choice of
                // which is remembered per node between frames: the window stays
                // until it is closed or another swatch takes its place.
                let edit_id = egui::Id::new(("c3d_mat_edit", node_id.0));
                if let Some((g, pos)) = opened {
                    ui.ctx().data_mut(|d| d.insert_temp(edit_id, (g.key(), pos)));
                }
                let editing: Option<(&'static str, egui::Pos2)> = ui.ctx().data(|d| d.get_temp(edit_id));
                if let Some((key, pos)) = editing {
                    match crate::model::material::MaterialGroup::ALL.iter().copied().find(|m| m.key() == key) {
                        Some(g) => {
                            let (changed, keep) = c3d_material_window(
                                ui,
                                egui::Id::new(("c3d_matwin", node_id.0)),
                                g,
                                pos,
                                defaults_fin[g as usize],
                                defaults[g as usize],
                                &mut mats,
                                &resolved,
                            );
                            if changed {
                                mats_changed = true;
                            }
                            if !keep {
                                ui.ctx().data_mut(|d| d.remove::<(&'static str, egui::Pos2)>(edit_id));
                            }
                        }
                        None => ui.ctx().data_mut(|d| d.remove::<(&'static str, egui::Pos2)>(edit_id)),
                    }
                }
                ui.horizontal(|ui| {
                    if super::kit::body_button(ui, "Reset", false)
                        .on_hover_text("Reset to this model's default colours")
                        .clicked()
                    {
                        if let Some(node) = snarl.get_node_mut(node_id) {
                            node.params.remove("materials");
                        }
                    }
                    if super::kit::body_button(ui, "Save…", false)
                        .on_hover_text("Save these colours and finishes to a .fxcol file")
                        .clicked()
                    {
                        // Effective materials = model default with the user's
                        // overrides applied, colour and finish together, so a
                        // preset brings back the whole look and not only its RGB.
                        let mut eff = defaults;
                        let mut eff_fin = defaults_fin;
                        for (_, groups) in crate::model::material::ROWS {
                            for &g in *groups {
                                eff[g as usize] = read_col(&mats, g, defaults[g as usize]);
                                if let Some(f) = read_finish(&mats, g, defaults_fin[g as usize]) {
                                    eff_fin[g as usize] = f;
                                }
                            }
                        }
                        controller3d_scheme_save_in(&eff, &eff_fin, c3d_presets_dir(&resolved));
                    }
                    if super::kit::body_button(ui, "Load…", false)
                        .on_hover_text("Load colours and finishes from a .fxcol file")
                        .clicked()
                    {
                        controller3d_scheme_load_async(ui.ctx(), "c3d_matload", node_id.0);
                    }
                });

                // Keep-custom-colours switch: when off, swapping the model resets
                // the scheme to the model's defaults. A word button rather than a
                // checkbox, because it is a setting with two values and not a tickbox.
                let mut keep = snarl
                    .get_node(node_id)
                    .and_then(|n| n.params.get("keep_colors").and_then(|v| v.as_bool()))
                    .unwrap_or(false);
                let keep_resp = super::kit_bodies::toggle_button(ui, keep, "keep colours", super::kit_bodies::TOGGLE_SMALL)
                    .on_hover_text("While on, picking another model keeps the colours you set.\nWhile off, a new model starts with its own palette.");
                if keep_resp.clicked() {
                    keep = !keep;
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        node.params.insert("keep_colors".into(), serde_json::json!(keep));
                    }
                }

                if mats_changed {
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        node.params.insert("materials".into(), serde_json::Value::Object(mats));
                        // A colour changed by hand is no preset's any more.
                        node.params.insert("colour_preset".into(), serde_json::Value::String("custom".into()));
                    }
                }

                // ── X-ray colours ───────────────────────────────────────────
                // The see-through ghost's colours, per group, the same pill grid
                // as the model's: a group with no entry shows as the highlight
                // accent turned by its input class (what made a trigger read
                // apart from a bumper in the first place), so an empty editor
                // still separates them — the editor is for retuning, not for
                // getting the separation in the first place. Only the groups
                // that ARE inputs are offered: a colour for the shell, the LED
                // strip or the mic is a setting that can never do anything.
                if super::curve_rows::section(ui, snarl, node_id, "xray_colours", "X-ray colours", false) {
                    let mut xcol: serde_json::Map<String, serde_json::Value> = snarl
                        .get_node(node_id)
                        .and_then(|n| n.params.get("xray_colors"))
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    // A preset first, exactly as the model colours offer one. The
                    // built-ins colour only the four faces the way a console family
                    // does, and leave every other group to its class hue, so a
                    // preset never undoes the separation the effect is built on.
                    {
                        let presets = c3d_user_presets_in(&resolved, "xray-presets");
                        let current = snarl
                            .get_node(node_id)
                            .and_then(|n| n.params.get("xray_colour_preset").and_then(|v| v.as_str()).map(str::to_string))
                            .unwrap_or_else(|| if xcol.is_empty() { "class".into() } else { "custom".into() });
                        let mut opts: Vec<(String, String)> =
                            vec![("class".into(), "class hues".into())];
                        opts.extend(crate::model::material::FACE_COLOUR_PRESETS.iter().map(|p| {
                            (format!("face:{}", p.key), p.label.to_string())
                        }));
                        opts.extend(presets.iter().map(|(name, _)| (format!("user:{name}"), name.clone())));
                        if current == "custom" {
                            opts.push(("custom".into(), "custom".into()));
                        }
                        let shown: Vec<(String, &str)> = opts.iter().map(|(k, l)| (k.clone(), l.as_str())).collect();
                        let (pr, _) = ui.allocate_exact_size(egui::vec2(w, band), egui::Sense::hover());
                        let pr = egui::Rect::from_min_size(egui::pos2(pr.left(), pr.center().y - ctrl * 0.5), egui::vec2(pr.width(), ctrl));
                        if let Some(pick) = super::curve_rows::pill_combo(ui, pr, "preset", &current, &shown,
                            &c3d_xray_preset_hover(""),
                            ("c3d_xray_preset", node_id))
                        {
                            let map: Option<serde_json::Map<String, serde_json::Value>> = match pick.as_str() {
                                "class" => None,
                                other if other.starts_with("face:") => crate::model::material::face_colour_preset(
                                    other.strip_prefix("face:").unwrap_or_default(),
                                )
                                .map(|p| p.colours()),
                                other => other
                                    .strip_prefix("user:")
                                    .and_then(|name| presets.iter().find(|(n, _)| n == name))
                                    .and_then(|(_, path)| c3d_read_preset(path)),
                            };
                            if let Some(node) = snarl.get_node_mut(node_id) {
                                match map {
                                    Some(m) => {
                                        node.params.insert("xray_colors".into(), serde_json::Value::Object(m.clone()));
                                        xcol = m;
                                    }
                                    None => {
                                        node.params.remove("xray_colors");
                                        xcol.clear();
                                    }
                                }
                                node.params.insert("xray_colour_preset".into(), serde_json::Value::String(pick));
                            }
                        }
                    }
                    // Seeds = the fallback the shader will use: the node's own
                    // highlight rotated by each group's class, so the swatches
                    // show what a group with no colour will actually draw.
                    let accent8 = c3d_body_accent(snarl, node_id);
                    let seeds = crate::model::material::xray_color_defaults([
                        accent8[0] as f32 / 255.0,
                        accent8[1] as f32 / 255.0,
                        accent8[2] as f32 / 255.0,
                    ]);
                    let xcol_read = xcol.clone();
                    let xcol_changed = c3d_color_pill_grid(
                        ui, ("c3d_xray_pill", node_id.0), w, band, ctrl,
                        crate::model::material::MaterialGroup::INPUT_GROUPS,
                        |g, col| {
                            xcol.insert(g.key().to_string(), serde_json::json!([col[0], col[1], col[2], col[3]]));
                        },
                        |g| read_col(&xcol_read, g, seeds[g as usize]),
                        // Ghost tints are colours, not materials: no finish to
                        // preview, no whole material to paste, and the picker
                        // opens on the swatch as ever.
                        |_| None,
                        &mut None,
                        &mut None,
                    );
                    ui.horizontal(|ui| {
                        if super::kit::body_button(ui, "Reset", false)
                            .on_hover_text("Clear every X-ray colour: the ghosts go back to\nthe highlight accent, turned by each input's class.")
                            .clicked()
                        {
                            if let Some(node) = snarl.get_node_mut(node_id) {
                                node.params.remove("xray_colors");
                                node.params.remove("xray_colour_preset");
                            }
                        }
                        if super::kit::body_button(ui, "Save…", false)
                            .on_hover_text("Save these X-ray colours to a .fxcol file")
                            .clicked()
                        {
                            controller3d_xray_save_in(&xcol, c3d_xray_presets_dir(&resolved));
                        }
                        if super::kit::body_button(ui, "Load…", false)
                            .on_hover_text("Load X-ray colours from a .fxcol file")
                            .clicked()
                        {
                            controller3d_scheme_load_async(ui.ctx(), "c3d_xrayload", node_id.0);
                        }
                    });
                    // The same switch the draw section has, where the X-ray numbers
                    // live; repeated here so the colour editors sit with what they
                    // colour. Its own row, as `keep colours` has below the model
                    // editor's three buttons - four in one row will not fit the
                    // module's narrowest.
                    let mut vis = c3d_xray_colors_visible(snarl, node_id);
                    if super::kit_bodies::toggle_button(ui, vis, "as highlights", super::kit_bodies::TOGGLE_SMALL)
                        .on_hover_text("While on, a group's X-ray colour highlights that group\nwhen it is visible too, in place of the general highlight.\nGroups with no X-ray colour keep the general highlight.")
                        .clicked()
                    {
                        vis = !vis;
                        if let Some(node) = snarl.get_node_mut(node_id) {
                            node.params.insert("xray_colors_visible".into(), serde_json::json!(vis));
                        }
                    }
                    if xcol_changed {
                        if let Some(node) = snarl.get_node_mut(node_id) {
                            node.params.insert("xray_colors".into(), serde_json::Value::Object(xcol));
                            // A colour changed by hand is no preset's any more.
                            node.params.insert("xray_colour_preset".into(), serde_json::Value::String("custom".into()));
                        }
                    }
                }

                // The general highlight's own colour, the accent every pressed
                // part converges on (and what the X-ray ghosts are turned from).
                // Its alpha is not decoration: it caps how far the highlight
                // bleeds onto the part's own colour, on the visible side and on
                // the ghosts alike.
                {
                    let (row, _) = ui.allocate_exact_size(egui::vec2(w, band), egui::Sense::hover());
                    let r = egui::Rect::from_min_size(egui::pos2(row.left(), row.center().y - ctrl * 0.5), egui::vec2(row.width().min(230.0), ctrl));
                    ui.painter().rect_filled(r, 4.0, ui.visuals().widgets.inactive.weak_bg_fill);
                    let font = super::simple_bodies::control_font();
                    ui.painter().text(
                        egui::pos2(r.left() + 5.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        "highlight",
                        font,
                        ui.visuals().text_color(),
                    );
                    let sr = egui::Rect::from_min_size(egui::pos2(r.right() - 26.0, r.top() + 3.0), egui::vec2(22.0, ctrl - 6.0));
                    let mut cell_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(sr)
                            .layout(egui::Layout::left_to_right(egui::Align::Center))
                            .id_salt(("c3d_accent_swatch", node_id)),
                    );
                    cell_ui.spacing_mut().interact_size = sr.size();
                    let mut col = c3d_body_accent(snarl, node_id);
                    if c3d_color_swatch(&mut cell_ui, &mut col,
                        "The highlight: what a pressed input turns to, and the colour the\n\
                         X-ray ghosts are turned from. Its alpha caps how far the highlight\n\
                         bleeds over the part's own colour (a full-alpha accent bleeds fully).")
                    {
                        if let Some(node) = snarl.get_node_mut(node_id) {
                            node.params.insert("highlight_color".into(), serde_json::json!([col[0], col[1], col[2], col[3]]));
                        }
                    }
                    ui.painter().rect_stroke(sr, 2.0, egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color()), egui::StrokeKind::Outside);
                }
        }

        // ── How the pad is drawn ────────────────────────────────────────────
        // Six numbers as value pills, in bands that share a row while the width holds them
        // and take one each when it doesn't. They used to be six rows of caption, slider
        // rail and value box, which cost the module six rows of height it could have given
        // the pad, and the rails were only ever a slower way of setting a number.
        {
            let (cells, h) = super::curve_rows::bands(
                w,
                &[
                    C3D_VIEW_W, C3D_ALPHA_W, C3D_FADE_W, C3D_TOUCH_W, C3D_MOTION_W, C3D_XRAY_W,
                    C3D_XRAY_STYLE_W, C3D_XRAY_OP_W, C3D_XRAY_TINT_W, C3D_TRIG_GAMMA_W, C3D_CAL_W,
                ],
                band,
                3.0 * super::kit::GAP,
            );
            let (area, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            let at = |i: usize| {
                let c = cells[i].translate(area.min.to_vec2());
                egui::Rect::from_min_size(egui::pos2(c.left(), c.center().y - ctrl * 0.5), egui::vec2(c.width(), ctrl))
            };
            // The node's X-ray colour/opacity settings, read before the writer
            // borrows `snarl` mutably (as the other rows' values are).
            let vis0 = c3d_xray_colors_visible(snarl, node_id);
            let op0 = c3d_xray_opacity(snarl, node_id);
            let mut tg0 = c3d_trigger_gamma(snarl, node_id);
            let cal0 = c3d_calibrated(snarl, node_id);
            let mut write = |key: &str, v: serde_json::Value| {
                if let Some(node) = snarl.get_node_mut(node_id) {
                    node.params.insert(key.into(), v);
                }
            };

            // Camera view angle: elevation above the controller (0° = level/front,
            // higher = more overhead). Defaults to a 3/4 overhead view.
            let shown = format!("{pitch_deg:.0}°");
            if super::curve_rows::real_pill(ui, node_id, "c3d_view", at(0), "view|view angle", &mut pitch_deg, &shown, 0.0..=85.0, 0.4,
                "Camera elevation above the controller.\n0° = front/level, higher = more overhead.", C3D_DEFAULT_PITCH_DEG)
            {
                write("cam_pitch", serde_json::json!(pitch_deg));
            }

            // Model opacity: whole-model see-through (per-fragment alpha). Distinct
            // from the overlay's 2D composite alpha (an Overlay-style option). Kept
            // here as a module option — useful for seeing activated inputs behind
            // the shell.
            let shown = format!("{opacity:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_alpha", at(1), "alpha|model opacity", &mut opacity, &shown, 0.1..=1.0, 0.004,
                "Whole-model transparency (see-through).", 1.0)
            {
                write("overlay_alpha", serde_json::json!(opacity));
            }

            // Active-input highlight fade time (how long a press glow lingers).
            let shown = format!("{tail:.2} s");
            if super::curve_rows::real_pill(ui, node_id, "c3d_fade", at(2), "fade|highlight fade", &mut tail, &shown, 0.05..=2.0, 0.008,
                "How long the active-input highlight takes to fade out.", 0.25)
            {
                write("highlight_tailoff", serde_json::json!(tail));
            }

            // How brightly touched capacitive sensors light.
            let shown = format!("{touch_glow:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_touch", at(3), "touch|touch sensors", &mut touch_glow, &shown, 0.0..=1.0, 0.004,
                "How brightly a touched capacitive sensor lights, on pads\nthat have them: the stick caps and grips of a Steam\nController. A stick click still lights its cap fully.\n0 = not shown.", 0.3)
            {
                write("capacitive_glow", serde_json::json!(touch_glow));
            }

            // Motion cue: how far the model slides when the pad is moved.
            let shown = format!("{motion:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_motion", at(4), "motion|motion cue", &mut motion, &shown, 0.0..=2.0, 0.008,
                "Slide the model briefly the way the pad is moved (from\n\
                 the accelerometer), then let it drift back. 0 = off.\n\
                 Needs a pose to turn the reading into world axes, so turning\n\
                 the pad doesn't read as moving it: the Orientation pin's, a\n\
                 3DOF to 2D on the Device input (its own pose, no extra wire),\n\
                 or a device that publishes orientation. Orientation wins.", 0.5)
            {
                write("motion_cue", serde_json::json!(motion));
            }

            // X-ray: how hidden a pressed input must be to show through the shell, in
            // percent of the input's facing surface.
            let shown = format!("{xray_pct:.0} %");
            if super::curve_rows::real_pill(ui, node_id, "c3d_xray", at(5), "x-ray|x-ray below", &mut xray_pct, &shown, 0.0..=100.0, 0.5,
                "When a pressed input shows through the shell: once less than this\n\
                 much of it is in view. Raise it for inputs that only peek out past\n\
                 the shell, like a pad's back buttons, which at a small size read as\n\
                 barely lit. 0 = never.", crate::model::callback::GHOST_VIS_LOW * 100.0)
            {
                write("xray_visible", serde_json::json!(xray_pct / 100.0));
            }

            // How the see-through ghost is DRAWN. A ghost has no depth ordering
            // of its own, so a filled ghost is a flat silhouette: two occluded
            // inputs that overlap on screen merge into one shape. The outline
            // keeps each contour, and the hatch adds a per-class stripe and
            // drift so a ghost reads as a ghost and two of them stay separable.
            let sty_opts: Vec<(crate::model::XrayStyle, &str)> = crate::model::XrayStyle::ALL
                .iter()
                .map(|s| (*s, s.label()))
                .collect();
            if let Some(pick) = super::curve_rows::pill_combo(
                ui, at(6), "xray|x-ray style", &xray_style, &sty_opts,
                "How a pressed input shows through the shell:\n\
                 fill — paint the hidden part solid.\n\
                 fill + hatch — solid, with a marching stripe whose\n\
                 spacing and speed mark the input's class.\n\
                 fill + contour — solid, with a sharp glowing edge,\n\
                 so a filled ghost keeps a shape of its own.\n\
                 fill + contour + hatch — both at once.\n\
                 outline — keep only its silhouette, so overlapping\n\
                 inputs (the face buttons) stay separate shapes.\n\
                 outline + hatch — the silhouette with a marching\n\
                 stripe whose spacing and speed mark the input's\n\
                 class, so a trigger reads apart from a bumper and\n\
                 a ghost reads apart from a real surface.",
                ("c3d_xray_style", node_id),
            ) {
                if pick != xray_style {
                    xray_style = pick;
                    write("xray_style", serde_json::json!(xray_style.param()));
                }
            }

            // The trigger's highlight follows an exponent of its pull: a tenth
            // of the travel reads as about a third of the glow, because the
            // first part of a lever is where it matters and on the linear scale
            // it is nearly invisible. A curve box shows the shape (bow up =
            // boosts small pulls), as the audio-haptics amplitude row does.
            {
                let cell = at(9);
                let font = super::simple_bodies::control_font();
                let short = super::simple_bodies::pill_label_parts("trig|triggers").0;
                let label_w = ui.painter().layout_no_wrap(short.to_string(), font.clone(), ui.visuals().text_color()).size().x + 8.0;
                ui.painter().text(
                    egui::pos2(cell.left(), cell.center().y),
                    egui::Align2::LEFT_CENTER,
                    short,
                    font,
                    ui.visuals().text_color(),
                );
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(egui::pos2(cell.left() + label_w, cell.top()), cell.max))
                        .layout(egui::Layout::right_to_left(egui::Align::Center))
                        .id_salt(("c3d_trig_gamma", node_id)),
                );
                let before = tg0;
                crate::canvas::header_controls::curve_box(&mut child, &mut tg0, C3D_DEFAULT_TRIGGER_GAMMA, C3D_TRIGGER_CURVE_TIP);
                if (tg0 - before).abs() > 1e-6 {
                    write("trigger_gamma", serde_json::json!(tg0 as f64));
                }
            }
            // How far a ghost fades with the press: a floor and a ceiling of its
            // alpha over the part's activity. The floor is what makes a light
            // trigger pull visible at all — without it a tenth of a pull is a
            // tenth of the ghost's alpha, which is nothing. A label and one rail;
            // what the ends are set to is in the tooltip, not in the row.
            {
                let def = crate::model::XrayOpacity::default();
                let (mut lo, mut hi) = (op0.min, op0.max);
                if c3d_range_pill(
                    ui, node_id, at(7), "xray highlight", &mut lo, &mut hi, (def.min, def.max),
                    "A ghost's opacity at no activity … at full activity.\n\
                     Raise the floor to see a light trigger pull through the shell.",
                ) {
                    write("xray_opacity_min", serde_json::json!(lo));
                    write("xray_opacity_max", serde_json::json!(hi));
                }
            }

            // A ghost's colour is the highlight accent turned by the input's
            // class, unless a colour is set for that group; this says the
            // per-group colours do the same on the visible side, taking over
            // from the general highlight.
            {
                let mut vis = vis0;
                if super::curve_rows::word_toggle(
                    ui, at(8), &mut vis, "xray|as highlights",
                    "While on, a group's X-ray colour highlights that group\n\
                     when it is visible too, in place of the general highlight.\n\
                     A group with no colour of its own highlights in the accent\n\
                     turned by its class, the colour its ghost already has.",
                    ("c3d_xray_vis", node_id),
                ) {
                    write("xray_colors_visible", serde_json::json!(vis));
                }
            }

            // Whether the pads are shown as the GRAPH sees them: each pad's
            // calibration (its `device.source` node — stick centring, radial
            // scale, deadzone, trigger range) applied to the raw pins. Off, the
            // viewer reads raw and applies only its own radial deadzone, which
            // is what it did before: a pad whose stick sits off-centre, or whose
            // trigger travels a short range, then shows input the game is not
            // getting.
            {
                let mut cal = cal0;
                if super::curve_rows::word_toggle(
                    ui, at(10), &mut cal, "cal|calibrated",
                    "Show the pads as your patch receives them: sticks centred,\n\
                     radially scaled and deadzoned, triggers within their\n\
                     calibrated travel — read through each pad's calibration\n\
                     from its Device source node. Off reads the raw device.",
                    ("c3d_calibrated", node_id),
                ) {
                    write("calibrated", serde_json::json!(cal));
                }
            }
            // The picker row and the widest band of pills: what the rows need, not what they drew
            // at the width the surface was handed.
            surface.need(C3D_WIDEST_GROUP.max(C3D_PICKER_W));
        }

        // ── Light and finish ──────────────────────────────────────────
        // Where the lamp is and what the plastic is made of. Folded like the two
        // colour editors: most patches never touch any of it, and the pad itself
        // is what the module's height should be spent on. Every default here is
        // what the shader used to have built in, so opening the fold and changing
        // nothing changes nothing.
        if super::curve_rows::section(ui, snarl, node_id, "look", "Light and finish", false) {
            let (cells, h) = super::curve_rows::bands(
                w,
                &[
                    C3D_LIGHT_AZ_W, C3D_LIGHT_EL_W, C3D_LIGHT_POWER_W, C3D_AMBIENT_W,
                    C3D_GLOSS_W, C3D_POLISH_W, C3D_ART_W, C3D_GLYPH_W,
                ],
                band,
                2.0 * super::kit::GAP,
            );
            let (area, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            let at = |i: usize| {
                let c = cells[i].translate(area.min.to_vec2());
                egui::Rect::from_min_size(egui::pos2(c.left(), c.center().y - ctrl * 0.5), egui::vec2(c.width(), ctrl))
            };
            // Every value read up front, as the draw section does: the writer
            // below takes the snarl mutably, and a reader alive beside it is a
            // borrow error.
            let get = |k: &str, d: f64| {
                snarl
                    .get_node(node_id)
                    .and_then(|n| n.params.get(k).and_then(|v| v.as_f64()))
                    .unwrap_or(d) as f32
            };
            let mut az = get("light_az", C3D_DEFAULT_LIGHT_AZ as f64);
            let mut el = get("light_el", C3D_DEFAULT_LIGHT_EL as f64);
            let mut power = get("light_power", 1.0);
            let mut ambient = get("ambient", 0.35);
            let mut gloss = get("gloss", 0.0);
            let mut polish = get("polish", 0.45);
            let mut detail = get("detail", 0.0);
            let mut glyphs = snarl
                .get_node(node_id)
                .and_then(|n| n.params.get("glyphs").and_then(|v| v.as_bool()))
                .unwrap_or(true);
            let mut write = |key: &str, v: serde_json::Value| {
                if let Some(node) = snarl.get_node_mut(node_id) {
                    node.params.insert(key.into(), v);
                }
            };

            // Where the light is. Both angles are the viewer's own: the pad can
            // be turned by its gyro and the lamp stays put, which is the whole
            // point of being able to move it.
            let shown = format!("{az:.0}°");
            if super::curve_rows::real_pill(ui, node_id, "c3d_light_az", at(0), "light|around", &mut az, &shown, -180.0..=180.0, 1.0,
                "Where the light sits around the pad, in degrees: 0° in front\nof it, 90° off its right side, 180° behind it. Fixed to how\nyou are looking, so a pad turned by its gyro sweeps its\nsheen across itself.", C3D_DEFAULT_LIGHT_AZ)
            {
                write("light_az", serde_json::json!(az as f64));
            }
            let shown = format!("{el:.0}°");
            if super::curve_rows::real_pill(ui, node_id, "c3d_light_el", at(1), "light|above", &mut el, &shown, -60.0..=90.0, 1.0,
                "How far above the pad the light is: 90° straight over it,\n0° level with it. Low rakes the surfaces and reads as\na product shot; from overhead the tops go flat.", C3D_DEFAULT_LIGHT_EL)
            {
                write("light_el", serde_json::json!(el as f64));
            }
            let shown = format!("{power:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_light_power", at(2), "power|light power", &mut power, &shown, 0.0..=3.0, 0.01,
                "How strong that light is, on a surface facing it and on its\nhighlight alike. 0 leaves only the ambient floor below.", 1.0)
            {
                write("light_power", serde_json::json!(power as f64));
            }
            let shown = format!("{ambient:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_ambient", at(3), "ambient", &mut ambient, &shown, 0.0..=1.5, 0.01,
                "The light every surface gets however it faces - what the shadow\nside of a pad is made of. Down toward 0 and the model reads\nas a silhouette; up toward 1 it flattens.", 0.35)
            {
                write("ambient", serde_json::json!(ambient as f64));
            }

            // What the plastics are made of. `gloss` is how much highlight there
            // is at all, `polish` how wide it is — rubber and polished plastic
            // reflect the same light very differently, and that is two numbers.
            let shown = format!("{gloss:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_gloss", at(4), "gloss", &mut gloss, &shown, 0.0..=1.0, 0.01,
                 "How glossy the plastics are: a sheen where the light mirrors off\na surface. 0 is the flat shading every existing patch has, and\nwhat a textured matte pad really is; 0.2-0.4 reads as\nsmooth plastic; higher as a polished or wet shell.\n\nThese four are the whole-model base: any material that carries\na finish of its own (a colour swatch's window) uses that for\nits parts instead, and so does a model whose own `colors.fxcol`\nauthors one - which the base reaches only once one of these\nfour has been moved.", 0.0)
            {
                write("gloss", serde_json::json!(gloss as f64));
            }
            let shown = format!("{polish:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_polish", at(5), "polish", &mut polish, &shown, 0.0..=1.0, 0.01,
                "How sharp that sheen is - its width rather than its brightness,\nand it only reads once gloss is up. Low is rubberised grip\nplastic: a wide dim sheen. High is polished plastic: a\nsmall hard glint running along the shell's curves.", 0.45)
            {
                write("polish", serde_json::json!(polish as f64));
            }

            // Artwork on the parts. The strength is one number because the two
            // sources are meant to be retuned together; which one a part gets is
            // decided per part (see `prepare_artwork`).
            let shown = format!("{detail:.2}");
            if super::curve_rows::real_pill(ui, node_id, "c3d_detail", at(6), "art|artwork", &mut detail, &shown, 0.0..=1.0, 0.01,
                "How much of each part's artwork reaches its colour. 0 turns the\ndetail pass off entirely: nothing is read, cut or uploaded.\n\n\
                 Your own textures go in the model's folder as\n`textures/<part>.png` (its file's name, like `top_shell`) or\n`textures/<group>.png` for a whole material group, and are\npainted with their own colours. Adding or changing a file is\npicked up on its own; the model's folder sits beside its\n`colors.fxcol`.", 0.0)
            {
                write("detail", serde_json::json!(detail as f64));
            }
            if super::curve_rows::word_toggle(
                ui, at(7), &mut glyphs, "marks|input marks",
                "Print each pad family's own marks - A and Cross, the D-pad\narrows, LB and LT - on the parts that carry them, from the\nsame drawings the mapping cards use, so a DualSense shows\nCross where an Xbox One shows A. Inked in a tone of the\npart's own colour, the way a real pad is printed, and only\nwhere the part has no file artwork of its own. Needs\nartwork above 0.",
                ("c3d_glyphs", node_id),
            ) {
                write("glyphs", serde_json::json!(glyphs));
            }
        }

        // The viewport: what the frame leaves under the rows - or beside them, their column's
        // height or the module's, whichever is more. It had a grip of its own in its corner
        // and a size kept in egui's memory rather than in the patch.
        let rows_h = ui.min_rect().height();
        let (ui, size): (&mut egui::Ui, [f32; 2]) = match columns.as_mut() {
            Some((b, _, right)) => (right, [b.right_w, rows_h.max(body_h - 4.0).max(60.0)]),
            None => (&mut *parent, [surface.size.x, surface.size.y]),
        };
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(size[0], size[1]));
        // Reserve the full rect for layout so the node keeps a stable size (the
        // painter/callback don't allocate). The body always renders with default
        // style; per-pin styling applies to pinned/overlay instances.
        ui.allocate_rect(rect, egui::Sense::hover());
        let (bg, outline, outline_w, accent) = controller3d_style(None, c3d_body_accent(snarl, node_id));
        let (scheme, alpha, cam_pitch) = controller3d_scheme(snarl, node_id, &resolved);
        let tailoff = snarl
            .get_node(node_id)
            .and_then(|n| n.params.get("highlight_tailoff").and_then(|v| v.as_f64()))
            .unwrap_or(0.25) as f32;
        let ctx = ui.ctx().clone();
        // The accent's alpha is the highlight's opacity cap, not part of the
        // colour; `controller3d_live` takes the colour alone as 0..1 RGB.
        let accent_rgb = [accent[0] as f32 / 255.0, accent[1] as f32 / 255.0, accent[2] as f32 / 255.0];
        let mut live = controller3d_live(
            live_signals, &devs, &ctx, node_id.0, tailoff, accent_rgb, deadzone,
            c3d_capacitive_glow(snarl, node_id), c3d_trigger_gamma(snarl, node_id),
            c3d_calibrated(snarl, node_id), &pad_cals_now(&ctx),
        );
        live.highlight_alpha = accent[3] as f32 / 255.0;
        live.offset = c3d_motion_offset(
            &ctx, node_id.0 as u64, live_signals, dev_id.as_deref(), wired_orientation,
            c3d_motion_amount(snarl, node_id),
        );
        live.xray_visible = c3d_xray_visible(snarl, node_id);
        live.xray_style = c3d_xray_style(snarl, node_id);
        live.xray_colors = c3d_xray_colors(snarl, node_id);
        live.xray_colors_on_visible = c3d_xray_colors_visible(snarl, node_id);
        live.xray_opacity = c3d_xray_opacity(snarl, node_id);
        c3d_apply_look(&mut live, snarl, node_id, &resolved);
        live.fx_time = c3d_fx_time(&ctx);
        render_controller3d_core(
            ui, node_id.0 as u64, rect, &resolved, orientation, bg, outline, outline_w, scheme,
            alpha, cam_pitch, live, 1.0,
        );
        // Expose the viewport so it can be pinned to a sub-patch layout / overlay.
        register_exposable_element(ui, node_id, "viewer", rect);
        super::simple_bodies::trace_rect(ui, node_id, "c3d_view", rect);

        // Side by side, the body takes in both columns, with the bar between them; the
        // surface's own sizing is the stacked layout's, so it measures this as all rows.
        if let Some((b, left, right)) = columns {
            let both = left.min_rect().union(right.min_rect());
            parent.allocate_rect(both, egui::Sense::hover());
            let bar = egui::Rect::from_min_size(
                egui::pos2(top_left.x + b.left_w, top_left.y),
                egui::vec2(super::kit::BESIDE_BAR_W, both.height()),
            );
            super::kit::beside_bar(parent, snarl, node_id, b, bar, "Drag to share the width between the settings and the view. Double-click to reset.");
            surface.end_folded(parent);
        } else {
            surface.end(parent);
        }
    });
}
