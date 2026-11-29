//! Layout-mode / overlay-pick ctx-key API: element exposure registration,
//! pick request/result handshakes, special-picker requests.

use super::*;

// ── Layout mode (Pin element) overlay framework ───────────────────────────────
//
// When a sub-patch's editor window is in Layout mode, body renderers register
// hit-rects for each exposable UI element via `register_exposable_element`.
// The helper draws a tinted overlay and converts a click into a pin request,
// stashed in egui memory and read by `show_subpatch_editors` after render.
//
// Module-side renderers that haven't been instrumented yet simply don't
// register anything, so they're invisible to the layout selector.

pub(crate) const LAYOUT_ACTIVE_KEY:  &str = "fxi_layout_active";
/// While a whole-module widget draws its module (the inner node id): the parts its body
/// offers to pin are kept for the pad to walk instead of lighting up for a pick.
pub(crate) const MODULE_PARTS_COLLECT_KEY: &str = "fxi_module_parts_collect";

/// The parts a whole-module widget's body offered this pass, being collected.
pub(crate) fn module_parts_collect_id() -> egui::Id {
    egui::Id::new("fxi_module_parts_list")
}

/// The field rects a part's row published before it was offered, waiting for its name.
pub(crate) fn module_part_fields_pending_id() -> egui::Id {
    egui::Id::new("fxi_module_part_fields")
}

/// A whole-module widget's parts as drawn in `viewport`, `(nav pass, [ModulePart])`. Per
/// viewport: the same module can be pinned whole on the Easy body and on the config overlay at
/// once, and the pad walks the one in front of it.
pub(crate) fn module_parts_id(inner: usize, viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("fxi_module_parts", inner, viewport))
}

/// One part a whole-module widget's body offers - a graph, a row - as its widget drew it: its
/// element, its rect on the screen, and its fields' rects in the order the pad walks them
/// (none where they aren't known). Taken as the widget draws it, so a copy of the same module
/// in another viewport can't stand in for it.
#[derive(Clone, Debug)]
pub(crate) struct ModulePart {
    pub element: String,
    pub rect: egui::Rect,
    pub fields: Vec<egui::Rect>,
}

/// The viewport of the config overlay, where its whole-module pins publish their parts.
pub(crate) fn config_overlay_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("fxi_config_overlay")
}

/// The stop of a whole-module widget the pad is on, `(pass, element, field, worked in)`: the
/// part, and the field in it where the walk stops on fields one by one.
pub(crate) fn module_part_focus_id(inner: usize) -> egui::Id {
    egui::Id::new(("fxi_module_part_focus", inner))
}
pub(crate) const LAYOUT_PENDING_KEY: &str = "fxi_layout_pending";

// ── Overlay pick mode ─────────────────────────────────────────────────────────
//
// A second "armed" state alongside layout mode, entered from the overlay edit
// toolbar's "Add element" button. Exposable elements light up amber (vs. the
// layout mode's blue) in the MAIN window and first-level sub-patch editors;
// a click stashes a PENDING request (no path context — the clicked viewport
// doesn't know where its snarl lives). `app.rs` drains PENDING at the call
// sites that DO know the context and re-stashes it as a RESULT carrying the
// full node path, which the overlay consumes to create the pin.

pub(crate) const OVERLAY_PICK_ACTIVE_KEY:  &str = "fxi_overlay_pick_active";
pub(crate) const OVERLAY_PICK_PENDING_KEY: &str = "fxi_overlay_pick_pending";
pub(crate) const OVERLAY_PICK_RESULT_KEY:  &str = "fxi_overlay_pick_result";
// All viewports share one egui Context (and thus these temp slots), so pick
// mode would also arm elements inside NESTED sub-patch editors — which MVP
// can't address (paths are one level deep). Those editors set this around
// their canvas render so their elements stay cold instead of amber-but-dead.
pub(crate) const OVERLAY_PICK_SUPPRESSED_KEY: &str = "fxi_overlay_pick_suppressed";
// Pick DESTINATION discriminator. The info overlay and the config overlay (M3)
// both drive `register_exposable_element` through the SAME armed-pick state (so
// the amber highlights + the app.rs/subpatch.rs PENDING→RESULT path resolution
// are shared verbatim). This flag says WHICH overlay armed the current pick, so
// only that overlay consumes the resolved result. `false`/absent = info overlay
// (the pre-M3 default); `true` = config overlay.
pub(crate) const OVERLAY_PICK_DEST_CONFIG_KEY: &str = "fxi_overlay_pick_dest_config";

pub fn set_overlay_pick_suppressed(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(OVERLAY_PICK_SUPPRESSED_KEY), on));
}

/// Mark the currently-armed pick as destined for the config overlay (`true`) or
/// the info overlay (`false`). Set right after `set_overlay_pick_active(ctx, true)`.
pub fn set_overlay_pick_dest_config(ctx: &egui::Context, is_config: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(OVERLAY_PICK_DEST_CONFIG_KEY), is_config));
}

/// Is the armed pick destined for the config overlay? Absent = info overlay.
pub fn overlay_pick_dest_config(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(OVERLAY_PICK_DEST_CONFIG_KEY))).unwrap_or(false)
}

pub fn set_overlay_pick_active(ctx: &egui::Context, active: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(OVERLAY_PICK_ACTIVE_KEY), active));
    if !active {
        // Drop any half-finished request so a cancelled pick can't pin later.
        ctx.data_mut(|d| {
            d.remove_temp::<(usize, String, [f32; 2])>(egui::Id::new(OVERLAY_PICK_PENDING_KEY));
            d.remove_temp::<(Vec<usize>, usize, String, [f32; 2])>(egui::Id::new(OVERLAY_PICK_RESULT_KEY));
            // Reset the destination back to the info-overlay default so a
            // cancelled config pick can't leak into a later info pick.
            d.remove_temp::<bool>(egui::Id::new(OVERLAY_PICK_DEST_CONFIG_KEY));
        });
    }
}

pub fn overlay_pick_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<bool>(egui::Id::new(OVERLAY_PICK_ACTIVE_KEY)).unwrap_or(false)
            && !d.get_temp::<bool>(egui::Id::new(OVERLAY_PICK_SUPPRESSED_KEY)).unwrap_or(false)
    })
}

/// Raw click from `register_exposable_element` while overlay pick is armed:
/// `(inner_node_id, element_id, source_size)`. Drained by app.rs at the
/// canvas / sub-patch-editor call sites (which know the path context).
pub fn take_overlay_pick_pending(ctx: &egui::Context) -> Option<(usize, String, [f32; 2])> {
    ctx.data_mut(|d| d.remove_temp::<(usize, String, [f32; 2])>(egui::Id::new(OVERLAY_PICK_PENDING_KEY)))
}

/// Path-resolved pick, ready for the overlay to turn into an ExposedModule:
/// `(source_path, inner_node_id, element_id, source_size)`.
pub fn put_overlay_pick_result(
    ctx: &egui::Context,
    path: Vec<usize>,
    inner_node_id: usize,
    element_id: String,
    size: [f32; 2],
) {
    ctx.data_mut(|d| {
        d.insert_temp(
            egui::Id::new(OVERLAY_PICK_RESULT_KEY),
            (path, inner_node_id, element_id, size),
        );
    });
}

pub fn take_overlay_pick_result(
    ctx: &egui::Context,
) -> Option<(Vec<usize>, usize, String, [f32; 2])> {
    ctx.data_mut(|d| {
        d.remove_temp::<(Vec<usize>, usize, String, [f32; 2])>(egui::Id::new(OVERLAY_PICK_RESULT_KEY))
    })
}

pub fn set_layout_mode_active(ctx: &egui::Context, active: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(LAYOUT_ACTIVE_KEY), active));
}

/// A request from a mapping card's "Choose…" button (mouse click) to open the
/// shared KB/M + gamepad picker. The viewer supplies the inner node + its draft
/// and phase param keys; `app.rs` resolves the containing sub-patch (or top
/// level) at the `Canvas::show` call site and opens the picker.
#[derive(Clone)]
pub struct SpecialPickerRequest {
    /// The Remapper/Lean node id (within its own snarl).
    pub inner: NodeId,
    // (Default impl below — egui's `remove_temp` requires `Default`.)
    /// Sub-patch path from the tab canvas to the snarl holding `inner`
    /// (node ids, outermost first; empty = the node sits directly on the tab
    /// canvas). Derived from the AutoMap parent chain via [`subpatch_path`].
    pub path: Vec<usize>,
    pub draft_key: String,
    /// Phase param key for Lean sections (`_lean_<side>_phase`); `None` for the
    /// Remapper (which uses `ui_phase`).
    pub phase_key: Option<String>,
    /// Touch Zones variant: hide the touchpad cluster (a touchpad can't remap to
    /// itself) and offer mouse-movement delta as an output. Default false.
    pub touch_zones: bool,
    /// Pin-id prefix whose cells render disabled for this session (e.g.
    /// `menu:{id}` so a Virtual Menu's own cards can't target that menu).
    pub exclude_pin_prefix: Option<String>,
    /// The side the session opens on.
    pub stage: crate::kbm_picker::PickStage,
    /// The input draft param, for a card whose input can be chosen too
    /// (`draft_input`). `draft_key` is then the output side, empty for a card
    /// with no output to choose (Map Action).
    pub input_key: Option<String>,
    /// Offer the IMU and the touchpad's click zones (Remapper inputs).
    pub inputs: bool,
    /// Edit an existing card rather than the draft: `(cards key, index)`. The
    /// session then reads and writes that card's own `in` / `out` (and its
    /// output timing) in place of the draft params, and moves no phase.
    pub card: Option<(String, usize)>,
    /// Keys and the mouse only: the Virtual Keyboard & Mouse adding inputs to
    /// itself, where a pad button or a macro means nothing.
    pub kbm_only: bool,
}

impl SpecialPickerRequest {
    /// A Remapper's Choose: the side its Learn would capture next — the input
    /// until one is latched, then the output — with both reachable.
    pub fn remapper(inner: NodeId, path: Vec<usize>, phase: &str) -> Self {
        use crate::kbm_picker::PickStage;
        let latched = matches!(phase, "ready_to_learn" | "learning");
        SpecialPickerRequest {
            inner,
            path,
            draft_key: "draft_output".to_string(),
            stage: if latched { PickStage::Output } else { PickStage::Input },
            input_key: Some("draft_input".to_string()),
            inputs: true,
            ..Default::default()
        }
    }

    /// Change one of a Remapper's existing cards: its input or its output,
    /// with the other side a West (or a click) away.
    pub fn remapper_card(
        inner: NodeId,
        path: Vec<usize>,
        card: usize,
        stage: crate::kbm_picker::PickStage,
    ) -> Self {
        SpecialPickerRequest {
            inner,
            path,
            draft_key: "out".to_string(),
            stage,
            input_key: Some("in".to_string()),
            inputs: true,
            card: Some(("mappings".to_string(), card)),
            ..Default::default()
        }
    }

    /// Change one of a Map Action's existing cards: its input, the only side
    /// it has.
    pub fn map_action_card(inner: NodeId, path: Vec<usize>, card: usize) -> Self {
        SpecialPickerRequest {
            inner,
            path,
            draft_key: String::new(),
            stage: crate::kbm_picker::PickStage::Input,
            input_key: Some("in".to_string()),
            card: Some(("mappings".to_string(), card)),
            ..Default::default()
        }
    }

    /// Change one of a Lean section's existing cards (`cards_key`:
    /// `lean_left` / `lean_right`): its outputs — its trigger is the lean.
    pub fn lean_card(inner: NodeId, path: Vec<usize>, cards_key: &str, card: usize) -> Self {
        SpecialPickerRequest {
            inner,
            path,
            draft_key: "out".to_string(),
            stage: crate::kbm_picker::PickStage::Output,
            card: Some((cards_key.to_string(), card)),
            ..Default::default()
        }
    }

    /// A zone's Choose. On Touch Zones (`gesture`) both its sides: the gesture
    /// until the draft has one (`has_gesture`), then the output, with West between
    /// them — as a Remapper's Choose opens where its Learn would capture next. A
    /// Virtual Menu or Area Mapper zone's output only: its trigger is the zone.
    /// `exclude_pin_prefix` keeps a menu's own targets off its cards.
    pub fn zone_draft(
        inner: NodeId,
        path: Vec<usize>,
        gesture: bool,
        has_gesture: bool,
        exclude_pin_prefix: Option<String>,
    ) -> Self {
        use crate::kbm_picker::PickStage;
        SpecialPickerRequest {
            inner,
            path,
            draft_key: "_tz_draft_out".to_string(),
            touch_zones: true,
            exclude_pin_prefix,
            input_key: gesture.then(|| "_tz_trig".to_string()),
            stage: if gesture && !has_gesture { PickStage::Input } else { PickStage::Output },
            ..Default::default()
        }
    }

    /// Change one of a Touch Zones / Virtual Menu / Area Mapper zone's existing
    /// cards: on Touch Zones (`gesture`) its gesture or its outputs, as `stage`
    /// asks; elsewhere its outputs — its trigger is the zone. `exclude_pin_prefix`
    /// keeps a menu's own targets off its cards, as on its Choose.
    pub fn zone_card(
        inner: NodeId,
        path: Vec<usize>,
        card: usize,
        stage: crate::kbm_picker::PickStage,
        gesture: bool,
        exclude_pin_prefix: Option<String>,
    ) -> Self {
        SpecialPickerRequest {
            inner,
            path,
            draft_key: "out".to_string(),
            stage: if gesture { stage } else { crate::kbm_picker::PickStage::Output },
            input_key: gesture.then(|| "in".to_string()),
            touch_zones: true,
            exclude_pin_prefix,
            card: Some(("zone_maps".to_string(), card)),
            ..Default::default()
        }
    }

    /// A Map Action's Choose: its input chord, the only side it has.
    pub fn map_action(inner: NodeId, path: Vec<usize>) -> Self {
        SpecialPickerRequest {
            inner,
            path,
            draft_key: String::new(),
            stage: crate::kbm_picker::PickStage::Input,
            input_key: Some("draft_input".to_string()),
            ..Default::default()
        }
    }
}

/// Outermost (tab-canvas-level) sub-patch node id for an AutoMap parent chain,
/// or `None` at the top level. Used to address a Special-picker target.
pub fn root_subpatch_id(parent: Option<&AutomapGlowParent<'_>>) -> Option<NodeId> {
    let mut cur = parent?;
    while let Some(prev) = cur.prev { cur = prev; }
    Some(cur.subpatch_node_id)
}

/// Full sub-patch path for an AutoMap parent chain: the subpatch node ids from
/// the OUTERMOST level down to the node's immediate container (empty at the
/// top level). Unlike [`root_subpatch_id`] this keeps every level, so the
/// Special picker can address nodes nested arbitrarily deep.
pub fn subpatch_path(parent: Option<&AutomapGlowParent<'_>>) -> Vec<usize> {
    let mut rev = Vec::new();
    let mut cur = parent;
    while let Some(p) = cur {
        rev.push(p.subpatch_node_id.0);
        cur = p.prev;
    }
    rev.reverse();
    rev
}

impl Default for SpecialPickerRequest {
    fn default() -> Self {
        Self {
            inner: NodeId(0),
            path: Vec::new(),
            draft_key: String::new(),
            phase_key: None,
            touch_zones: false,
            exclude_pin_prefix: None,
            stage: crate::kbm_picker::PickStage::Output,
            input_key: None,
            inputs: false,
            card: None,
            kbm_only: false,
        }
    }
}

pub(crate) const SPECIAL_PICKER_REQ_KEY: &str = "fxi_special_picker_request";

/// The card an open Choose picker is editing, so its body can mark the row
/// being changed: `(sub-patch path, node, cards key, card index, side)`.
#[derive(Clone, Default)]
pub(crate) struct PickerCardEdit {
    pub(crate) path: Vec<usize>,
    pub(crate) inner: usize,
    pub(crate) cards_key: String,
    pub(crate) card: usize,
    pub(crate) stage: crate::kbm_picker::PickStage,
}

const PICKER_CARD_EDIT_KEY: &str = "fxi_picker_card_edit";

/// Published by the app once a frame from the picker session (`None` when no
/// card is being edited). Context data is shared by every viewport, so a body
/// on the config overlay or in a sub-patch editor reads the same value.
pub(crate) fn set_picker_card_edit(ctx: &egui::Context, edit: Option<PickerCardEdit>) {
    let id = egui::Id::new(PICKER_CARD_EDIT_KEY);
    ctx.data_mut(|d| match edit {
        Some(e) => d.insert_temp(id, e),
        None => {
            d.remove_temp::<PickerCardEdit>(id);
        }
    });
}

/// Which side of card `card` in node `inner`'s `cards_key` list (inside the
/// sub-patch chain `path`) the open picker is editing, if any.
///
/// A body in a nested sub-patch editor knows only the end of its path (its
/// editor's own frame — the editor prefixes the rest onto a request), so a
/// non-empty `path` also matches as the tail of the published one.
pub(crate) fn picker_card_edit_side(
    ctx: &egui::Context,
    path: &[usize],
    inner: NodeId,
    cards_key: &str,
    card: usize,
) -> Option<crate::kbm_picker::PickStage> {
    ctx.data(|d| d.get_temp::<PickerCardEdit>(egui::Id::new(PICKER_CARD_EDIT_KEY)))
        .filter(|e| e.inner == inner.0 && e.card == card && e.cards_key == cards_key)
        .filter(|e| e.path == path || (!path.is_empty() && e.path.ends_with(path)))
        .map(|e| e.stage)
}

/// Set from a Special button click; consumed by `app.rs` after the canvas/editor
/// `show()` returns (which is where the sub-patch `outer` context is known).
pub fn request_special_picker(ctx: &egui::Context, req: SpecialPickerRequest) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(SPECIAL_PICKER_REQ_KEY), req));
}

pub fn take_special_picker_request(ctx: &egui::Context) -> Option<SpecialPickerRequest> {
    ctx.data_mut(|d| d.remove_temp::<SpecialPickerRequest>(egui::Id::new(SPECIAL_PICKER_REQ_KEY)))
}

pub fn layout_mode_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(LAYOUT_ACTIVE_KEY))).unwrap_or(false)
}

/// Pin request returned to the editor. Includes the source-rect size so the
/// new ExposedModule starts at the same dimensions the element had on the
/// original module body, instead of an arbitrary default.
pub fn take_layout_pending(ctx: &egui::Context) -> Option<(usize, String, [f32; 2])> {
    ctx.data_mut(|d| d.remove_temp::<(usize, String, [f32; 2])>(egui::Id::new(LAYOUT_PENDING_KEY)))
}

/// Inside a whole-module widget only, a part for the pad to walk: a group of a module body's
/// settings that isn't an element of its own to pin. Elsewhere nothing - it isn't offered for
/// pinning, having no pinned look.
pub(crate) fn register_widget_part(ui: &egui::Ui, node_id: NodeId, element_id: &str, rect: egui::Rect) {
    let collecting: Option<usize> = ui.ctx().data(|d| d.get_temp(egui::Id::new(MODULE_PARTS_COLLECT_KEY)));
    if collecting != Some(node_id.0) || rect.area() < 4.0 {
        return;
    }
    ui.ctx().data_mut(|d| {
        let parts = d.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(module_parts_collect_id());
        parts.retain(|(e, _)| e != element_id);
        parts.push((element_id.to_string(), rect));
    });
}

/// What a section heading's part in a whole-module widget is called: this, then the section's
/// key (`curve_rows::section`).
pub(crate) const WIDGET_FOLD_PREFIX: &str = "fold:";

/// Whether section `key` of node `node` was open when its whole-module widget last drew it -
/// what South on its heading turns round, as a click on it does.
pub(crate) fn section_open_id(node: usize, key: &str) -> egui::Id {
    egui::Id::new(("widget_section_open", node, key))
}

/// Inside a whole-module widget only, a section's heading (`rect`) as a part for the pad to
/// stop on and fold or unfold with South: a folded section's settings are out of the pad's
/// reach otherwise.
pub(crate) fn register_widget_fold(ui: &egui::Ui, node_id: NodeId, key: &str, rect: egui::Rect, open: bool) {
    let collecting: Option<usize> = ui.ctx().data(|d| d.get_temp(egui::Id::new(MODULE_PARTS_COLLECT_KEY)));
    if collecting != Some(node_id.0) {
        return;
    }
    register_widget_part(ui, node_id, &format!("{WIDGET_FOLD_PREFIX}{key}"), rect);
    ui.ctx().data_mut(|d| d.insert_temp(section_open_id(node_id.0, key), open));
}

/// Picking an element to pin: a ring round a module's fold chevron (`chevron`) that pins the
/// whole module - a widget of its own size, starting at the size the module's body took on
/// the canvas (`size`). No-op unless something is being picked.
pub(crate) fn register_whole_module_ring(
    ui: &mut egui::Ui,
    node_id: NodeId,
    chevron: egui::Rect,
    size: Option<egui::Vec2>,
    frame: Option<egui::Rect>,
) {
    let layout = layout_mode_active(ui.ctx());
    let picking = !layout && overlay_pick_active(ui.ctx());
    if !layout && !picking {
        return;
    }
    let c = chevron.center();
    let r = chevron.width() * 0.8;
    let hit = egui::Rect::from_center_size(c, egui::Vec2::splat(2.0 * r + 8.0));
    let resp = ui
        .interact(hit, egui::Id::new(("fxi_whole_module_ring", node_id.0)), egui::Sense::click())
        .on_hover_text("Pin the whole module: a widget of its own size, laid out as the module is at that size");
    // The colours the element highlights wear: blue picking for a layout, amber for an overlay.
    let hot = resp.hovered();
    let (fill, outline) = match (picking, hot) {
        (false, true) => (egui::Color32::from_rgba_unmultiplied(120, 200, 255, 130), egui::Color32::from_rgb(180, 230, 255)),
        (false, false) => (egui::Color32::from_rgba_unmultiplied(80, 160, 220, 70), egui::Color32::from_rgb(110, 190, 245)),
        (true, true) => (egui::Color32::from_rgba_unmultiplied(255, 200, 90, 130), egui::Color32::from_rgb(255, 220, 140)),
        (true, false) => (egui::Color32::from_rgba_unmultiplied(230, 160, 40, 70), egui::Color32::from_rgb(245, 180, 60)),
    };
    let [gr, gg, gb, _] = outline.to_array();
    let glow = |a: f32| egui::Color32::from_rgba_unmultiplied(gr, gg, gb, a.clamp(0.0, 255.0) as u8);
    let painter = ui.painter();
    // A glow that breathes round the ring, so it stands out among the module's controls -
    // brighter and still under the pointer.
    let t = ui.input(|i| i.time) as f32;
    let breath = if hot { 1.0 } else { 0.55 + 0.45 * (t * 2.6).sin().abs() };
    for k in 1..=5 {
        let f = k as f32 / 5.0;
        painter.circle_stroke(c, r + 1.5 + f * 7.0, egui::Stroke::new(2.0_f32, glow(150.0 * breath * (1.0 - f))));
    }
    painter.circle(c, r, fill, egui::Stroke::new(if hot { 2.0 } else { 1.5_f32 }, outline));
    if !hot {
        ui.ctx().request_repaint();
    }
    // Under the pointer, what it will pin - the whole module - glows round its frame.
    if let Some(frame) = frame.filter(|_| hot) {
        for k in 1..=6 {
            let f = k as f32 / 6.0;
            painter.rect_stroke(
                frame.expand(f * 8.0),
                8.0 + f * 8.0,
                egui::Stroke::new(2.0_f32, glow(170.0 * (1.0 - f))),
                egui::StrokeKind::Outside,
            );
        }
        painter.rect_stroke(frame, 8.0, egui::Stroke::new(2.0_f32, outline), egui::StrokeKind::Outside);
    }
    if resp.clicked() {
        let size = size.filter(|s| s.x >= 40.0 && s.y >= 20.0).unwrap_or(egui::vec2(300.0, 200.0));
        let key = if picking { OVERLAY_PICK_PENDING_KEY } else { LAYOUT_PENDING_KEY };
        ui.ctx().data_mut(|d| {
            d.insert_temp(egui::Id::new(key), (node_id.0, "whole_module".to_string(), [size.x, size.y]));
        });
    }
}

/// Draws a tinted highlight + click target on `rect`. No-op when layout mode
/// is off, so callers can sprinkle it around without conditionals. The rect's
/// size is captured into the pin request so the new pinned widget inherits
/// the source element's dimensions.
pub(crate) fn register_exposable_element(
    ui: &mut egui::Ui,
    node_id: NodeId,
    element_id: &str,
    rect: egui::Rect,
) {
    // A layer on screen changes what this control edits: framed in its colour.
    crate::layers::tint_element(ui, node_id.0, element_id, rect);
    // Inside a whole-module widget: a part for the pad to walk, with the fields its row
    // published just before (which went out under the widget's own name).
    let collecting: Option<usize> = ui.ctx().data(|d| d.get_temp(egui::Id::new(MODULE_PARTS_COLLECT_KEY)));
    if let Some(inner) = collecting {
        if inner == node_id.0 && rect.area() >= 4.0 {
            let pass = ui.ctx().cumulative_pass_nr();
            ui.ctx().data_mut(|d| {
                let parts = d.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(module_parts_collect_id());
                parts.retain(|(e, _)| e != element_id);
                parts.push((element_id.to_string(), rect));
                if let Some(fields) = d.remove_temp::<Vec<egui::Rect>>(module_part_fields_pending_id()) {
                    d.insert_temp(egui::Id::new(("gp_nav_field_rects", inner, element_id.to_string())), (pass, fields));
                }
            });
        }
        return;
    }
    let layout = layout_mode_active(ui.ctx());
    let picking = !layout && overlay_pick_active(ui.ctx());
    if !layout && !picking { return; }
    if rect.area() < 4.0 { return; }
    let id = egui::Id::new(("fxi_layout_elem", node_id.0, element_id));
    let resp = ui.interact(rect, id, egui::Sense::click());
    let painter = ui.painter();
    // Layout mode is blue; overlay pick is amber so the two armed states
    // can't be confused.
    let (fill, outline) = match (picking, resp.hovered()) {
        (false, true)  => (egui::Color32::from_rgba_unmultiplied(120, 200, 255, 90),
                           egui::Color32::from_rgb(180, 230, 255)),
        (false, false) => (egui::Color32::from_rgba_unmultiplied(80, 160, 220, 35),
                           egui::Color32::from_rgb(80, 160, 220)),
        (true,  true)  => (egui::Color32::from_rgba_unmultiplied(255, 200, 90, 90),
                           egui::Color32::from_rgb(255, 220, 140)),
        (true,  false) => (egui::Color32::from_rgba_unmultiplied(230, 160, 40, 35),
                           egui::Color32::from_rgb(230, 160, 40)),
    };
    painter.rect_filled(rect, 4.0, fill);
    let s = egui::Stroke::new(1.5_f32, outline);
    painter.line_segment([rect.left_top(),     rect.right_top()],    s);
    painter.line_segment([rect.right_top(),    rect.right_bottom()], s);
    painter.line_segment([rect.right_bottom(), rect.left_bottom()],  s);
    painter.line_segment([rect.left_bottom(),  rect.left_top()],     s);
    if resp.clicked() {
        let size = [rect.width().max(40.0), rect.height().max(20.0)];
        let key = if picking { OVERLAY_PICK_PENDING_KEY } else { LAYOUT_PENDING_KEY };
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new(key),
                (node_id.0, element_id.to_string(), size),
            );
        });
    }
}
