//! Touch Zones machinery: zone-tree editing, field painting, mapping
//! cards, learn capture, divider overlays. Shared with the Virtual Menu
//! body (menu_body.rs) which drives the same card/field renderers.

use super::*;
// A zone's border-cross haptic, the same shape the Area Mapper's cells keep.
use flexinput_engine::eval::{CellHaptic, CellTone};

// ── Touch Zones body ──────────────────────────────────────────────────────────

/// Read a field's divider edges from a node. Field 0 uses `col_edges`/`row_edges`;
/// field N>0 uses `col_edges{N}`/`row_edges{N}`.
pub(crate) fn tz_node_edges(node: &NodeData, field: usize, which: &str) -> Vec<f32> {
    let key = if field == 0 { which.to_string() } else { format!("{which}{field}") };
    node.params.get(&key).and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect())
        .unwrap_or_default()
}

pub(crate) fn tz_read_field_edges(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, which: &str) -> Vec<f32> {
    snarl.get_node(node_id).map(|n| tz_node_edges(n, field, which)).unwrap_or_default()
}

pub(crate) fn tz_write_field_edges(node: &mut NodeData, field: usize, which: &str, edges: &[f32]) {
    let key = if field == 0 { which.to_string() } else { format!("{which}{field}") };
    node.params.insert(key, Value::Array(edges.iter().map(|&v| Value::from(v as f64)).collect()));
}

/// Number of touch fields on the node (2 in split mode, else 1).
pub(crate) fn tz_n_fields(snarl: &Snarl<NodeData>, node_id: NodeId) -> usize {
    let split = snarl.get_node(node_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    if split { 2 } else { 1 }
}

/// Reconstruct per-(field,zone) live state from a node's OWN computed outputs
/// (`extra.last_out`). Source-agnostic — works for physical, network, and
/// collector touch. Returns `(field, zone) → (local_x, local_y, active)`.
pub(crate) fn tz_zone_live(node: &NodeData) -> std::collections::HashMap<(usize, usize), (f32, f32, bool)> {
    use flexinput_core::touchzones as tz;
    let mut m = std::collections::HashMap::new();
    if let Some(ids) = node.params.get("output_pin_ids").and_then(|v| v.as_array()) {
        for (i, idv) in ids.iter().enumerate() {
            let Some(tz::Pin::Zone { field, idx, comp }) = idv.as_str().and_then(tz::parse_pin) else { continue };
            let Some(sig) = node.extra.last_out.get(i).copied().flatten() else { continue };
            let e = m.entry((field, idx)).or_insert((0.0, 0.0, false));
            match comp {
                tz::ZoneComp::X => e.0 = sig.as_float(),
                tz::ZoneComp::Y => e.1 = sig.as_float(),
                tz::ZoneComp::Active => e.2 = sig.as_bool(),
            }
        }
    }
    m
}

/// Live per-(field,zone) finger state resolved from the upstream device's touch
/// pins in `live_signals` — used by MAPPING mode, which has no zone output ports
/// for [`tz_zone_live`] to read. Mirrors the engine's zone resolution: single
/// mode folds both fingers onto field 0 (touch1 last so it wins); split mode maps
/// touch1→field0, touch2→field1. Returns local (x,y,active) per occupied zone.
/// Live per-(field,zone) finger state for the mapping-mode field: which zone each
/// finger is ACTIVATING (hold-aware) + its local position. Under "Hold" a finger
/// stays attributed to its ORIGIN zone even after sliding into a neighbour (the
/// neighbour reports no hit), mirroring the eval — so the glow / analog preview
/// track ACTUAL output, not mere presence. Local coords are relative to the
/// effective (origin-if-held) zone, clamped to 0..1 (a held finger dragged out
/// saturates at the zone edge). Per-finger start zones persist in ctx temp,
/// advanced once per pass so multiple widgets sharing a node don't double-step.
pub(crate) fn tz_live_hits(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    ctx: &egui::Context,
) -> std::collections::HashMap<(usize, usize), (f32, f32, bool)> {
    use flexinput_core::touchzones as tz;
    let mut m = std::collections::HashMap::new();
    let Some(dev) = remapper_upstream_device_id(snarl, node_id, 0, automap_parent) else { return m; };
    let node = snarl.get_node(node_id);
    let split = node.and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    let hold_zones: std::collections::HashSet<(usize, usize)> = node
        .and_then(|n| n.params.get("hold_zones").and_then(|v| v.as_array()))
        .map(|a| a.iter().filter_map(|p| {
            let q = p.as_array()?;
            Some((q.first()?.as_u64()? as usize, q.get(1)?.as_u64()? as usize))
        }).collect())
        .unwrap_or_default();
    let readf = |pin: &str| live_signals.get(&(dev.clone(), pin.to_string())).map(|s| s.as_float()).unwrap_or(0.0);
    let readb = |pin: &str| live_signals.get(&(dev.clone(), pin.to_string())).map(|s| s.as_bool()).unwrap_or(false);
    // Per-finger [active, start_zone, centre_x, centre_y] × 2, advanced once per
    // pass. The centre is the adaptive relative origin captured at touchdown
    // (mirrors eval's analog_by_zone): a landing inside the zone's inner region
    // becomes the centre (relative), otherwise the zone centre (absolute). It lets
    // the live vectorscope + curve preview reflect the zone's relative/absolute
    // setting instead of a raw absolute position.
    let pass = ctx.cumulative_pass_nr();
    let track_id = egui::Id::new(("tz_live_track", node_id.0));
    let (stored_pass, mut track): (u64, Vec<f32>) =
        ctx.data(|d| d.get_temp(track_id)).unwrap_or((0, vec![0.0; 8]));
    if track.len() < 8 { track.resize(8, 0.0); }
    let advance = stored_pass != pass;
    let mut just_down: Option<(usize, usize)> = None;
    // Adaptive-centre deflection per START zone (unit space, +Y DOWN — callers
    // flip to +Y up). Keyed like eval's analog_by_zone and published in ctx so the
    // vectorscope + curve preview read the SAME value the engine emits.
    let mut defl: std::collections::HashMap<(usize, usize), (f32, f32)> = std::collections::HashMap::new();
    let adaptive_cards: Vec<Value> = node
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default();
    for finger in 0..2usize {
        let (px, py, pa) = [("touch1_x", "touch1_y", "touch1_active"),
                            ("touch2_x", "touch2_y", "touch2_active")][finger];
        let field = if split { finger } else { 0 };
        let base = finger * 4;
        let active = readb(pa);
        let prev_active = track[base] > 0.5;
        if !active {
            if advance { track[base] = 0.0; }
            continue;
        }
        let tree = tz_field_tree(snarl, node_id, field);
        let (x, y) = tz::pad_point_to_unit(readf(px), readf(py));
        let (cur_id, _, _) = tree.locate(x, y);
        let cur_idx = cur_id as usize;
        let start_zone = if !prev_active { cur_idx } else { track[base + 1] as usize };
        // START zone geometry drives both the absolute centre and the deflection
        // scale (matches eval: a half-zone move = full deflection).
        let [sx0, sy0, sx1, sy1] = tree.zone_rect(start_zone as u32).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (scx, scy) = ((sx0 + sx1) * 0.5, (sy0 + sy1) * 0.5);
        let (shw, shh) = (((sx1 - sx0) * 0.5).max(1e-3), ((sy1 - sy0) * 0.5).max(1e-3));
        if advance {
            if !prev_active {
                track[base + 1] = cur_idx as f32;
                let inner = tz_zone_adaptive(&adaptive_cards, field, cur_idx);
                let (cx, cy) = if (x - scx).abs() <= inner * shw && (y - scy).abs() <= inner * shh {
                    (x, y)
                } else { (scx, scy) };
                track[base + 2] = cx;
                track[base + 3] = cy;
                // Newest touchdown wins the tab-follow (see render_touch_zones_*),
                // so two fingers don't flicker the cards panel between zones.
                just_down = Some((field, cur_idx));
            }
            track[base] = 1.0;
        }
        let eff = if hold_zones.contains(&(field, start_zone)) { start_zone } else { cur_idx };
        let [x0, y0, x1, y1] = tree.zone_rect(eff as u32).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let lx = if x1 > x0 { ((x - x0) / (x1 - x0)).clamp(0.0, 1.0) } else { 0.5 };
        let ly = if y1 > y0 { ((y - y0) / (y1 - y0)).clamp(0.0, 1.0) } else { 0.5 };
        m.insert((field, eff), (lx, ly, true));
        // Adaptive deflection about the captured centre, scaled by the START zone.
        let (cx, cy) = (track[base + 2], track[base + 3]);
        let dfx = ((x - cx) / shw).clamp(-1.0, 1.0);
        let dfy = ((y - cy) / shh).clamp(-1.0, 1.0);
        defl.insert((field, start_zone), (dfx, dfy));
    }
    if advance {
        ctx.data_mut(|d| d.insert_temp(track_id, (pass, track)));
        // Publish the last touched-down origin (pass-stamped) so the tab-follow
        // locks to it, and a pick-mode tap can act on a FRESH touchdown only.
        if let Some((f, z)) = just_down {
            ctx.data_mut(|d| d.insert_temp(
                egui::Id::new(("tz_last_origin", node_id.0)), (pass, f, z)));
        }
    }
    // Publish the adaptive deflection map for the live vectorscope + curve preview
    // (pass-stamped so a stale frame doesn't leak a phantom deflection).
    ctx.data_mut(|d| d.insert_temp(
        egui::Id::new(("tz_live_defl", node_id.0)), (pass, defl.clone())));

    // Per-zone ACTIVE output pins for the on-pad activation glow: a finger is in
    // the zone (hold-aware, from `m`) AND the card's trigger is satisfied this
    // frame (touch = finger present; click = pad also pressed). Swipes are
    // transient and skipped. Stashed in ctx so `tz_paint_zone_mapping` can light
    // the exact icons that are firing — including a click's button alongside the
    // analog vectorscope. Keyed by node so both fields/widgets read their own.
    let cards = node.and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default();
    let mut active_out: std::collections::HashMap<(usize, usize), Vec<String>> = std::collections::HashMap::new();
    for (&(f, z), &(_, _, act)) in &m {
        if !act { continue; }
        let clicked = tz::field_click_pins(f).iter().any(|p| readb(p));
        for c in cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == f as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == z as u64)
        {
            let trig = c.get("in").and_then(|v| v.as_array()).and_then(|a| a.first())
                .and_then(|v| v.as_str()).unwrap_or("tz_touch");
            let fire = match trig {
                "tz_click" => clicked,
                t if t.starts_with("tz_swipe") => false, // transient — not shown
                _ => true, // tz_touch
            };
            if !fire { continue; }
            let e = active_out.entry((f, z)).or_default();
            for p in c.get("out").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()) {
                if !e.iter().any(|x| x == p) { e.push(p.to_string()); }
            }
        }
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("tz_active_out", node_id.0)), active_out));

    m
}

/// The BSP zone tree for a field: an explicit `zone_tree`/`zone_tree{field}` param
/// (once the user has added partial dividers), else derived from the legacy grid
/// (`col_edges`/`row_edges`). Single source of truth shared with the eval so zone
/// hit-testing, drawing and mapping stay in lock-step.
pub(crate) fn tz_field_tree(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize)
    -> flexinput_core::touchzones::ZoneNode
{
    use flexinput_core::touchzones as tz;
    let key = if field == 0 { "zone_tree".to_string() } else { format!("zone_tree{field}") };
    if let Some(t) = snarl.get_node(node_id)
        .and_then(|n| n.params.get(&key)).and_then(tz::ZoneNode::from_value)
    {
        return t;
    }
    let col = tz_read_field_edges(snarl, node_id, field, "col_edges");
    let row = tz_read_field_edges(snarl, node_id, field, "row_edges");
    tz::ZoneNode::from_grid(&col, &row)
}

/// Write a field's zone tree back to its param, dropping the legacy grid edges for
/// that field so the tree becomes authoritative.
pub(crate) fn tz_set_field_tree(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, tree: &flexinput_core::touchzones::ZoneNode)
{
    let key = if field == 0 { "zone_tree".to_string() } else { format!("zone_tree{field}") };
    if let Some(node) = snarl.get_node_mut(node_id) {
        node.params.insert(key, tree.to_value());
    }
    // Keep typed zone ports (ports mode) in sync with the new tree, preserving
    // downstream wiring by stable leaf id. No-op in mapping mode and on a plain
    // divider move (the port set is unchanged).
    tz_regen_ports_preserving(node_id, snarl);
}

/// Cards (this field) bound to any of `zones`.
pub(crate) fn tz_cards_in_zones(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zones: &[u32]) -> usize {
    snarl.get_node(node_id).and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
        .map(|cards| cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            zones.contains(&(c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as u32))).count())
        .unwrap_or(0)
}

/// Remove the divider at `path`. If the zones it would merge away carry no
/// mappings, apply immediately; otherwise stash a pending-merge so the module
/// shows a confirm popup (`tz_render_merge_popup`).
pub(crate) fn tz_request_or_apply_merge(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, tree: &flexinput_core::touchzones::ZoneNode, path: &[u8])
{
    let mut probe = tree.clone();
    let Some((_, removed)) = probe.remove_split(path, None) else { return; };
    if tz_cards_in_zones(snarl, node_id, field, &removed) == 0 {
        tz_set_field_tree(snarl, node_id, field, &probe); // nothing to lose — merge now
    } else if let Some(node) = snarl.get_node_mut(node_id) {
        node.params.insert("_tz_merge".into(), Value::Object(serde_json::Map::from_iter([
            ("field".to_string(), Value::from(field as u64)),
            ("path".to_string(), Value::Array(path.iter().map(|&b| Value::from(b as u64)).collect())),
        ])));
    }
}

/// If a merge is pending (`_tz_merge`), draw the confirm popup: the removed
/// zone(s) carry mappings, so the user picks whether to DELETE those mappings,
/// keep them by re-homing onto the surviving zone, or CANCEL.
pub(crate) fn tz_render_merge_popup(ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, node_id: NodeId) {
    let Some(m) = snarl.get_node(node_id).and_then(|n| n.params.get("_tz_merge").cloned()) else { return; };
    let field = m.get("field").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let path: Vec<u8> = m.get("path").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|b| b as u8)).collect()).unwrap_or_default();
    let mut tree = tz_field_tree(snarl, node_id, field);
    let mut probe = tree.clone();
    let Some((kept, removed)) = probe.remove_split(&path, None) else {
        if let Some(n) = snarl.get_node_mut(node_id) { n.params.remove("_tz_merge"); }
        return;
    };
    let _ = kept;
    let n_cards = tz_cards_in_zones(snarl, node_id, field, &removed);
    let mut choice: Option<&'static str> = None;
    egui::Window::new("Remove divider")
        .id(egui::Id::new(("tz_merge_popup", node_id.0)))
        .collapsible(false).resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            ui.label(format!("Merging removes {} zone(s) that carry {} mapping(s).",
                removed.len(), n_cards));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Choose inheritor (tap a zone)")
                    .on_hover_text("Pick which zone the mappings should move to — then the divider is removed.")
                    .clicked() { choice = Some("pick"); }
                if ui.button("Delete mappings").clicked() { choice = Some("delete"); }
                if ui.button("Cancel").clicked() { choice = Some("cancel"); }
            });
        });
    let Some(choice) = choice else { return; };
    match choice {
        // Enter merge-pick mode; the zone tap handler runs remove + re-home.
        "pick" => {
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("_tz_pick".into(), serde_json::json!({
                    "kind": "merge", "field": field,
                    "path": path.iter().map(|&b| b as u64).collect::<Vec<_>>(),
                }));
            }
        }
        "delete" => {
            tree.remove_split(&path, None);
            tz_set_field_tree(snarl, node_id, field, &tree);
            if let Some(node) = snarl.get_node_mut(node_id) {
                if let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) {
                    cards.retain(|c| !(c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
                        removed.contains(&(c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as u32))));
                }
            }
        }
        _ => {} // cancel
    }
    if let Some(node) = snarl.get_node_mut(node_id) { node.params.remove("_tz_merge"); }
}

// ── "Pick a destination zone" mode — shared by Migrate (move a zone's mappings)
// and the delete-inheritor flow (merge, then re-home the removed zones' cards).
// While active, clicking / tapping a zone applies the action instead of selecting.

pub(crate) fn tz_pick_kind(snarl: &Snarl<NodeData>, node_id: NodeId) -> Option<String> {
    snarl.get_node(node_id).and_then(|n| n.params.get("_tz_pick"))
        .and_then(|v| v.get("kind")).and_then(|v| v.as_str()).map(String::from)
}

pub(crate) fn tz_cancel_pick(snarl: &mut Snarl<NodeData>, node_id: NodeId) {
    if let Some(n) = snarl.get_node_mut(node_id) { n.params.remove("_tz_pick"); }
}

/// Begin a Migrate: the SELECTED zone's mappings will move onto the next zone the
/// user clicks / taps.
pub(crate) fn tz_start_migrate(snarl: &mut Snarl<NodeData>, node_id: NodeId) {
    let (field, zone) = tz_read_selection(snarl, node_id);
    if let Some(n) = snarl.get_node_mut(node_id) {
        n.params.insert("_tz_pick".into(), serde_json::json!({
            "kind": "migrate", "field": field, "src": zone,
        }));
    }
}

/// Re-home every card in `from_zones` of `field` onto zone `dest` of `dest_field`.
///
/// Split pads have a zone tree each, and their zone ids run in each tree from the
/// start, so a zone 3 on pad 1 and a zone 3 on pad 2 are different places: a card
/// moving between the pads carries its field with it, or it lands on the pad it
/// started on.
pub(crate) fn tz_move_cards(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize,
    from_zones: &[u32], dest_field: usize, dest: u32)
{
    if let Some(node) = snarl.get_node_mut(node_id) {
        if let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) {
            for c in cards.iter_mut() {
                let f = c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let z = c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                if f == field && from_zones.contains(&z) {
                    if let Some(o) = c.as_object_mut() {
                        o.insert("z".into(), Value::from(dest as u64));
                        o.insert("f".into(), Value::from(dest_field as u64));
                    }
                }
            }
        }
    }
}

/// Apply the pending pick to destination zone `dest` of pad `dest_field`, then clear the
/// mode, and follow the zone selection to where the mappings landed: the card list shows
/// the selected zone, so a mapping moved to the other pad would otherwise look lost.
pub(crate) fn tz_apply_pick(snarl: &mut Snarl<NodeData>, node_id: NodeId, dest_field: usize, dest: usize) {
    let Some(pick) = snarl.get_node(node_id).and_then(|n| n.params.get("_tz_pick").cloned()) else { return; };
    let kind = pick.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let field = pick.get("field").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let landing = match kind {
        "migrate" => {
            let src = pick.get("src").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            if (dest_field, dest as u32) != (field, src) {
                tz_move_cards(snarl, node_id, field, &[src], dest_field, dest as u32);
            }
            (dest_field, dest as u32)
        }
        "merge" => {
            let path: Vec<u8> = pick.get("path").and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_u64().map(|b| b as u8)).collect()).unwrap_or_default();
            let mut tree = tz_field_tree(snarl, node_id, field);
            if let Some((kept, removed)) = tree.remove_split(&path, None) {
                tz_set_field_tree(snarl, node_id, field, &tree);
                // Tapping one of the merged-away zones means "the survivor". A merge is a
                // same-pad act — a tap on the OTHER pad's zone can't inherit these
                // mappings, so it lands on the survivor here, not on a zone id of a tree
                // this merge never touched.
                let to = if dest_field == field && !removed.contains(&(dest as u32)) { dest as u32 } else { kept };
                tz_move_cards(snarl, node_id, field, &removed, field, to);
                // The deleted border's haptic goes to the survivor with its mappings.
                if let Some(k) = zone_haptics_param(snarl, node_id, field) {
                    tz_carry_zone_haptics(snarl, node_id, k, &removed, kept);
                }
                (field, to)
            } else {
                (field, dest as u32)
            }
        }
        _ => (field, dest as u32),
    };
    tz_cancel_pick(snarl, node_id);
    if let Some(node) = snarl.get_node_mut(node_id) {
        node.params.insert("sel_field".into(), Value::from(landing.0 as u64));
        node.params.insert("sel_zone".into(), Value::from(landing.1 as u64));
    }
}

/// While picking, draw a banner over the pad prompting the user to choose a zone,
/// with a Cancel. Returns nothing; the zone click/tap handlers do the applying.
pub(crate) fn tz_pick_banner(node_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>,
    painter: &egui::Painter, rect: egui::Rect, accent: egui::Color32)
{
    let Some(kind) = tz_pick_kind(snarl, node_id) else { return; };
    painter.rect_stroke(rect, 4.0, egui::Stroke::new(2.0_f32, accent), egui::epaint::StrokeKind::Inside);
    let msg = if kind == "migrate" { "Tap a zone to MOVE the mappings there" }
              else { "Tap a zone to INHERIT the mappings, then merge" };
    let br = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 14.0),
        egui::vec2(rect.width().min(300.0), 22.0));
    painter.rect_filled(br, 4.0, egui::Color32::from_black_alpha(180));
    painter.text(br.center(), egui::Align2::CENTER_CENTER, msg,
        crate::settings::ui_font(12.0), accent);
    let cancel = egui::Rect::from_min_size(egui::pos2(rect.right() - 60.0, rect.bottom() - 24.0), egui::vec2(52.0, 18.0));
    if ui.interact(cancel, ui.id().with((node_id, "tzpickcancel")), egui::Sense::click()).clicked() {
        tz_cancel_pick(snarl, node_id);
    }
    painter.rect_filled(cancel, 3.0, egui::Color32::from_black_alpha(180));
    painter.text(cancel.center(), egui::Align2::CENTER_CENTER, "Cancel",
        crate::settings::ui_font(11.0), egui::Color32::WHITE);
    ui.ctx().request_repaint();
}

/// Subdivide the zone under unit point `(ux, uy)` at its own centre along `axis`.
/// `new_low` puts the new EMPTY cell on the low side (left/top) so a "+" on a
/// zone's left/top edge adds the empty cell there and pushes the mapping the
/// other way.
pub(crate) fn tz_subdivide_at(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize,
    ux: f32, uy: f32, axis: flexinput_core::touchzones::Axis, new_low: bool)
{
    use flexinput_core::touchzones::Axis;
    let mut tree = tz_field_tree(snarl, node_id, field);
    let (id, _, _) = tree.locate(ux, uy);
    let center = tree.zone_rect(id).map(|[x0, y0, x1, y1]| match axis {
        Axis::V => (x0 + x1) * 0.5,
        Axis::H => (y0 + y1) * 0.5,
    }).unwrap_or(0.5);
    if tree.subdivide_side(id, axis, center, new_low).is_some() {
        tz_set_field_tree(snarl, node_id, field, &tree);
    }
}

/// Tree version of the hover-revealed +/- overlay (mapping mode): a "−" on each
/// divider removes/merges it (raising the mapped-zone confirm popup when needed),
/// and — for the zone under the cursor — a "+" on the NEAREST edge splits that
/// zone, adding the new empty cell on THAT side (so the "+" you reach for is the
/// side the cell appears). The "+" tracks each zone's edges, not just the pad
/// border.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tz_tree_line_overlay(
    node_id: NodeId,
    field: usize,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    painter: &egui::Painter,
    rect: egui::Rect,
    accent: egui::Color32,
    visuals: &egui::Visuals,
) {
    use flexinput_core::touchzones::Axis;
    let tree = tz_field_tree(snarl, node_id, field);
    let to_x = |u: f32| rect.left() + u * rect.width();
    let to_y = |u: f32| rect.top() + u * rect.height();
    let edge = 28.0;     // edge-proximity threshold (px) that reveals the "+"
    let inset = 12.0;    // "+" inset from the zone edge so it sits inside the cell
    let from_global = ui.ctx().layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY)
        .inverse();
    let ptr = ui.input(|i| i.pointer.hover_pos()).map(|p| from_global * p);
    // (ux, uy, axis, new_low)
    let mut sub: Option<(f32, f32, Axis, bool)> = None;
    let mut rem: Option<Vec<u8>> = None;
    let divs = tree.dividers();

    // Nearest divider under the pointer (within a few px of its line) → the "−"
    // shows there dynamically, like the "+", instead of one marker per divider.
    let near_div: Option<usize> = ptr.filter(|p| rect.contains(*p)).and_then(|p| {
        divs.iter().enumerate().filter_map(|(di, div)| {
            let (d, on_span) = match div.axis {
                Axis::V => ((p.x - to_x(div.pos)).abs(),
                    p.y >= to_y(div.span_lo) - 6.0 && p.y <= to_y(div.span_hi) + 6.0),
                Axis::H => ((p.y - to_y(div.pos)).abs(),
                    p.x >= to_x(div.span_lo) - 6.0 && p.x <= to_x(div.span_hi) + 6.0),
            };
            (on_span && d <= 10.0).then_some((di, d))
        }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(di, _)| di)
    });

    if let Some(di) = near_div {
        // "−" on the hovered divider → remove/merge.
        let div = &divs[di];
        let mid = (div.span_lo + div.span_hi) * 0.5;
        let c = match div.axis {
            Axis::V => egui::pos2(to_x(div.pos), to_y(mid)),
            Axis::H => egui::pos2(to_x(mid), to_y(div.pos)),
        };
        if tz_mini_button(ui, painter, ui.id().with((node_id, "tztm", field, di)),
            c, "−", accent, visuals) { rem = Some(div.path.clone()); }
    } else if let Some(p) = ptr.filter(|p| rect.contains(*p)) {
        // "+" on the hovered zone's nearest edge.
        for (id, [x0, y0, x1, y1]) in tree.zones() {
            let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
            if !zr.contains(p) { continue; }
            let (dl, dr, dt, db) = (p.x - zr.left(), zr.right() - p.x, p.y - zr.top(), zr.bottom() - p.y);
            let m = dl.min(dr).min(dt).min(db);
            if m <= edge {
                let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                let (pos, axis, new_low) = if m == dl {
                    (egui::pos2(zr.left() + inset, zr.center().y), Axis::V, true)
                } else if m == dr {
                    (egui::pos2(zr.right() - inset, zr.center().y), Axis::V, false)
                } else if m == dt {
                    (egui::pos2(zr.center().x, zr.top() + inset), Axis::H, true)
                } else {
                    (egui::pos2(zr.center().x, zr.bottom() - inset), Axis::H, false)
                };
                if tz_mini_button(ui, painter, ui.id().with((node_id, "tztp", field, id)),
                    pos, "+", accent, visuals) { sub = Some((cx, cy, axis, new_low)); }
            }
            let _ = id;
            break; // only the hovered zone
        }
    }

    if let Some((ux, uy, axis, new_low)) = sub {
        tz_subdivide_at(snarl, node_id, field, ux, uy, axis, new_low);
    }
    if let Some(path) = rem { tz_request_or_apply_merge(snarl, node_id, field, &tree, &path); }
}

/// The centred square used for a zone's analog viz (response-curve graph when
/// idle, vectorscope when active) — shared by the painter and the interactive
/// curve editor so their geometry matches exactly.
pub(crate) fn tz_zone_scope_rect(zr: egui::Rect) -> egui::Rect {
    let sz = (zr.width().min(zr.height()) * 0.62).clamp(20.0, 64.0);
    egui::Rect::from_center_size(zr.center(), egui::vec2(sz, sz))
}

/// The response-curve control points for a zone's analog card (over the 0..1
/// deflection magnitude). Defaults to linear when none stored.
pub(crate) fn tz_zone_curve(zone_maps: &[Value], field: usize, idx: usize) -> Vec<[f32; 2]> {
    for c in zone_maps.iter().filter(|c|
        c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64
            && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == idx as u64)
    {
        if let Some(arr) = c.get("curve").and_then(|v| v.as_array()) {
            let pts: Vec<[f32; 2]> = arr.iter().filter_map(|p| {
                let q = p.as_array()?;
                Some([q.first()?.as_f64()? as f32, q.get(1)?.as_f64()? as f32])
            }).collect();
            if pts.len() >= 2 { return pts; }
        }
    }
    vec![[0.0, 0.0], [1.0, 1.0]]
}

/// True when a zone has at least one analog (mouse / stick) output card.
/// Whether a Touch Zones OUT pin receives the zone's analog deflection —
/// the gate for the response curve, the Relative-center slider, and the
/// on-zone vectorscope. Static analog bus pins always do; a macro pin does
/// when its port's declared type carries the deflection (Vec2 / Float / Any —
/// Bool ports only take the gate). Resolved through the per-frame macro
/// registry, so a dangling id counts as digital.
pub(crate) fn tz_out_pin_is_analog(pin: &str) -> bool {
    if matches!(pin,
        "mouse" | "mouse_x" | "mouse_y" | "left_stick" | "right_stick" | "scroll_x" | "scroll_y")
    {
        return true;
    }
    if flexinput_core::macros::parse_macro_pin(pin).is_some() {
        return crate::macro_icons::registry_entry(pin).is_some_and(|e| matches!(
            e.signal_type,
            SignalType::Vec2 | SignalType::Float | SignalType::Any
        ));
    }
    false
}

pub(crate) fn tz_zone_is_analog(zone_maps: &[Value], field: usize, idx: usize) -> bool {
    zone_maps.iter().any(|c|
        c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64
            && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == idx as u64
            && c.get("out").and_then(|v| v.as_array())
                .map(|a| a.iter().any(|p| p.as_str().map(tz_out_pin_is_analog).unwrap_or(false)))
                .unwrap_or(false))
}

/// Store `pts` as the response `curve` on the first analog card of (field, zone).
pub(crate) fn tz_set_zone_curve(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, idx: usize, pts: &[[f32; 2]])
{
    let is_analog = tz_out_pin_is_analog;
    let Some(node) = snarl.get_node_mut(node_id) else { return };
    let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) else { return };
    for c in cards.iter_mut() {
        let f = c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let z = c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if f != field || z != idx { continue; }
        let analog = c.get("out").and_then(|v| v.as_array())
            .map(|a| a.iter().any(|p| p.as_str().map(is_analog).unwrap_or(false)))
            .unwrap_or(false);
        if !analog { continue; }
        if let Some(obj) = c.as_object_mut() {
            obj.insert("curve".to_string(), Value::Array(pts.iter()
                .map(|p| Value::Array(vec![Value::from(p[0] as f64), Value::from(p[1] as f64)]))
                .collect()));
        }
        return;
    }
}

/// The zone's adaptive-centre inner fraction (0..1): how much of the zone acts as
/// a RELATIVE centre for analog deflection (0 = absolute from zone centre, 1 =
/// wherever you touch is the centre). Stored on the analog card. Default 0.30.
pub(crate) fn tz_zone_adaptive(zone_maps: &[Value], field: usize, idx: usize) -> f32 {
    zone_maps.iter().filter(|c|
        c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
        c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == idx as u64)
        .find_map(|c| c.get("adaptive").and_then(|v| v.as_f64()))
        .map(|v| (v as f32).clamp(0.0, 1.0)).unwrap_or(0.30)
}

// (tz_set_zone_adaptive removed: the relative/absolute setting is now edited
//  per-card directly on each analog card via the card's own `adaptive` key.)

/// True when zone `(field, zone)` is marked "hold" (a gesture starting there
/// stays bound to it even if the finger slides into a neighbouring zone).
pub(crate) fn tz_zone_held(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> bool {
    snarl.get_node(node_id)
        .and_then(|n| n.params.get("hold_zones").and_then(|v| v.as_array()))
        .map(|a| a.iter().any(|p| p.as_array().map(|q|
            q.first().and_then(|v| v.as_u64()) == Some(field as u64)
                && q.get(1).and_then(|v| v.as_u64()) == Some(zone as u64)).unwrap_or(false)))
        .unwrap_or(false)
}

/// Set/clear the "hold" flag for zone `(field, zone)` in the `hold_zones` param
/// (a list of `[field, zone]` pairs).
pub(crate) fn tz_set_zone_held(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, zone: usize, held: bool)
{
    let Some(node) = snarl.get_node_mut(node_id) else { return };
    let mut list: Vec<Value> = node.params.get("hold_zones")
        .and_then(|v| v.as_array()).cloned().unwrap_or_default();
    list.retain(|p| p.as_array().map(|q| !(
        q.first().and_then(|v| v.as_u64()) == Some(field as u64)
            && q.get(1).and_then(|v| v.as_u64()) == Some(zone as u64))).unwrap_or(true));
    if held {
        list.push(Value::Array(vec![Value::from(field as u64), Value::from(zone as u64)]));
    }
    node.params.insert("hold_zones".into(), Value::Array(list));
}

/// A number stored on zone `(field, zone)`'s cards like `tp_mode`: its first
/// card's that has one.
fn tz_zone_num(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize, key: &str) -> Option<f32> {
    snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
        .and_then(|a| a.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64
                && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get(key).and_then(|v| v.as_f64())))
        .map(|v| v as f32)
}

/// Set a number on every card of zone `(field, zone)`.
fn tz_set_zone_num(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize, key: &str, v: f32) {
    let Some(cards) = snarl.get_node_mut(node_id)
        .and_then(|n| n.params.get_mut("zone_maps"))
        .and_then(|v| v.as_array_mut()) else { return };
    for c in cards.iter_mut() {
        let f = c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let z = c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if let Some(o) = c.as_object_mut().filter(|_| f == field && z == zone) {
            o.insert(key.into(), Value::from(v as f64));
        }
    }
}

/// Zone `(field, zone)`'s Trackball friction. Stored on the zone's cards like
/// `tp_mode`.
pub(crate) fn tz_zone_friction(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> f32 {
    use flexinput_engine::eval::{TRACKBALL_FRICTION_DEFAULT, TRACKBALL_FRICTION_MAX, TRACKBALL_FRICTION_MIN, TZ_FRICTION_KEY};
    tz_zone_num(snarl, node_id, field, zone, TZ_FRICTION_KEY)
        .unwrap_or(TRACKBALL_FRICTION_DEFAULT)
        .clamp(TRACKBALL_FRICTION_MIN, TRACKBALL_FRICTION_MAX)
}

/// Set zone `(field, zone)`'s Trackball friction on every card of the zone.
pub(crate) fn tz_set_zone_friction(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, zone: usize, friction: f32)
{
    use flexinput_engine::eval::{TRACKBALL_FRICTION_MAX, TRACKBALL_FRICTION_MIN, TZ_FRICTION_KEY};
    let friction = (friction.clamp(TRACKBALL_FRICTION_MIN, TRACKBALL_FRICTION_MAX) * 10.0).round() / 10.0;
    tz_set_zone_num(snarl, node_id, field, zone, TZ_FRICTION_KEY, friction);
}

/// Zone `(field, zone)`'s haptic tick strength (Touchpad / Trackball), 0..1,
/// 0 for off.
pub(crate) fn tz_zone_tick(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> f32 {
    tz_zone_num(snarl, node_id, field, zone, flexinput_engine::eval::TZ_TICK_KEY).unwrap_or(0.0).clamp(0.0, 1.0)
}

/// Set zone `(field, zone)`'s haptic tick strength on every card of the zone,
/// to whole percent.
pub(crate) fn tz_set_zone_tick(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize, tick: f32) {
    let tick = (tick.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    tz_set_zone_num(snarl, node_id, field, zone, flexinput_engine::eval::TZ_TICK_KEY, tick);
}

/// Zone `(field, zone)`'s haptic ticks a pad width.
pub(crate) fn tz_zone_tick_density(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> f32 {
    use flexinput_engine::eval::{TRACKBALL_TICK_DENSITY_DEFAULT as D, TRACKBALL_TICK_DENSITY_MAX, TRACKBALL_TICK_DENSITY_MIN,
        TZ_TICK_DENSITY_KEY};
    tz_zone_num(snarl, node_id, field, zone, TZ_TICK_DENSITY_KEY).unwrap_or(D)
        .clamp(TRACKBALL_TICK_DENSITY_MIN, TRACKBALL_TICK_DENSITY_MAX)
}

/// Set zone `(field, zone)`'s haptic ticks a pad width, whole.
pub(crate) fn tz_set_zone_tick_density(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize, d: f32) {
    use flexinput_engine::eval::{TRACKBALL_TICK_DENSITY_MAX, TRACKBALL_TICK_DENSITY_MIN, TZ_TICK_DENSITY_KEY};
    let d = d.clamp(TRACKBALL_TICK_DENSITY_MIN, TRACKBALL_TICK_DENSITY_MAX).round();
    tz_set_zone_num(snarl, node_id, field, zone, TZ_TICK_DENSITY_KEY, d);
}

/// Zone `(field, zone)`'s haptic tick softness, 0..1.
pub(crate) fn tz_zone_tick_soft(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> f32 {
    tz_zone_num(snarl, node_id, field, zone, flexinput_engine::eval::TZ_TICK_SOFT_KEY).unwrap_or(0.0).clamp(0.0, 1.0)
}

/// Set zone `(field, zone)`'s haptic tick softness, to whole percent.
pub(crate) fn tz_set_zone_tick_soft(snarl: &mut Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize, soft: f32) {
    let soft = (soft.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    tz_set_zone_num(snarl, node_id, field, zone, flexinput_engine::eval::TZ_TICK_SOFT_KEY, soft);
}

/// The zone border haptic's hover text, shared by both modules' bodies.
pub(crate) const TZ_ZONE_HAPTIC_TIP: &str = "Play a haptic as the finger or pointer crosses this zone's border, on the way in or out: on the trackpad for a touchpad, on that side's grip motor for a stick. A pad without those gets a short rumble. Landing or lifting a finger doesn't count.";

/// Zone `(field, zone)`'s border-cross haptic, as an Area Mapper cell's: a step into the
/// zone, and a step out of a zone with nothing set on it. It lives on the zone, in a
/// table per pad keyed by zone id — a zone's ids start again in each pad of a split pad,
/// and a zone with no mapping card has a haptic too, which the card keys could not do.
pub(crate) fn tz_zone_haptic(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize, zone: usize) -> Option<CellHaptic> {
    let Some(key) = zone_haptics_param(snarl, node_id, field) else { return None };
    snarl.get_node(node_id).and_then(|n| n.params.get(key))
        .and_then(|v| v.as_object())
        .and_then(|m| m.get(&zone.to_string()))
        .and_then(CellHaptic::from_value)
}

/// Set zone `(field, zone)`'s border-cross haptic on its pad's table; `None` takes it off.
pub(crate) fn tz_set_zone_haptic(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    field: usize, zone: usize, haptic: Option<CellHaptic>)
{
    let Some(key) = zone_haptics_param(snarl, node_id, field) else { return };
    let Some(node) = snarl.get_node_mut(node_id) else { return };
    let mut table = node.params.get(key).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    match haptic {
        Some(h) => { table.insert(zone.to_string(), h.to_value()); }
        None => { table.remove(&zone.to_string()); }
    }
    if table.is_empty() {
        node.params.remove(key);
    } else {
        node.params.insert(key.into(), Value::Object(table));
    }
}

/// The table a node keeps its zone haptics in: the Menu's single field has one table,
/// Touch Zones one per pad. `None` for a module with no such table — the Area Mapper's
/// haptics ride inside its layers, keyed by cell.
pub(crate) fn zone_haptics_param(snarl: &Snarl<NodeData>, node_id: NodeId, field: usize) -> Option<&'static str> {
    use flexinput_engine::eval::{MENU_ZONE_HAPTICS_KEY, TZ_ZONE_HAPTICS1_KEY, TZ_ZONE_HAPTICS_KEY};
    let Some(node) = snarl.get_node(node_id) else { return None };
    if node.module_id == "module.area_mapper" { return None; }
    Some(if node.module_id == "module.menu" { MENU_ZONE_HAPTICS_KEY }
        else if field == 0 { TZ_ZONE_HAPTICS_KEY }
        else { TZ_ZONE_HAPTICS1_KEY })
}

/// A merged-away zone's haptic moves onto the survivor, which keeps its own if it has
/// one: the border the user deleted should not take the setting with it, as a cut Area
/// Mapper cell's haptic comes along on the surviving cell.
pub(crate) fn tz_carry_zone_haptics(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    key: &str, removed: &[u32], kept: u32)
{
    let Some(node) = snarl.get_node_mut(node_id) else { return };
    let mut table = match node.params.get(key).and_then(|v| v.as_object().cloned()) {
        Some(t) => t,
        None => return,
    };
    for z in removed {
        if let Some(h) = table.remove(&z.to_string()) {
            table.entry(kept.to_string()).or_insert(h);
        }
    }
    if table.is_empty() {
        node.params.remove(key);
    } else {
        node.params.insert(key.into(), Value::Object(table));
    }
}

/// The ticks control's hover text, shared by both modules' bodies.
pub(crate) const TRACKBALL_TICK_TIP: &str = "A haptic tick on the trackpad every time the finger or a rolling Trackball goes a little way: the faster it goes, the faster the ticks, like a Steam Controller's trackpad as a mouse. Their strength; off at 0. A pad without trackpad haptics feels a short rumble instead.";

/// The tick density's hover text, shared by both modules' bodies.
pub(crate) const TRACKBALL_TICK_DENSITY_TIP: &str = "How many ticks the finger or the ball gives going the pad's width: more is finer, fewer spreads them out. Past a speed they come as fast as the pad can play them.";

/// The tick softness's hover text, shared by both modules' bodies.
pub(crate) const TRACKBALL_TICK_SOFT_TIP: &str = "At 0 each tick is the pad's own click, sharp. Above 0 it is a short tone that fades in and out by this much, rounder and softer the higher it goes.";

/// Trackball friction's hover text, shared by both modules' bodies.
pub(crate) const TRACKBALL_FRICTION_TIP: &str = "How fast the ball slows down after a flick: it loses this much speed every second, and more while it's fast. At 3 a gentle flick stops almost at once and a hard one rolls on for a second or two; it always comes to a stop. Lifting slowly, or after stopping your finger, rolls nothing.";

/// A ticks control's text: off at 0, else a percent.
pub(crate) fn tick_text(pct: f64) -> String {
    if pct <= 0.0 { "off".into() } else { format!("{pct:.0}%") }
}

/// Reads what [`tick_text`] writes, a bare number too.
pub(crate) fn tick_parse(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('%').trim();
    if s.eq_ignore_ascii_case("off") { Some(0.0) } else { s.parse().ok() }
}

/// A zone mode that follows the finger's motion: Touchpad, and Trackball (which
/// rolls on after a lift).
pub(crate) fn tz_mode_follows_motion(tp_mode: &str) -> bool {
    matches!(tp_mode, "touchpad" | "trackball")
}

/// A full-size interactive response-curve editor for a zone's analog output,
/// shown in the CARD ROW (below the pad) where there's room — the tiny on-zone
/// graph is a read-only preview. Behaves like the Response Curve module's graph:
/// drag points (endpoints move in Y, interior in X+Y), double-click empty space
/// to add a point, right-click a point to remove it. X = deflection magnitude
/// 0..1, Y = output 0..1. Writes the first analog card's `curve`; `live_mag`
/// draws the current input→output dot when the zone is active.
/// Default (identity) card curve — a card carrying exactly this stores no
/// `curve` param at all, keeping saved patches lean.
pub(crate) fn identity_curve() -> Vec<[f32; 2]> {
    vec![[0.0, 0.0], [1.0, 1.0]]
}

/// Normalize points pasted/loaded from elsewhere so the card sampler's
/// invariants hold: clamp to the 0..1 unit box, sort by x, pin the endpoints
/// to x=0 / x=1, and guarantee at least two points.
pub(crate) fn sanitize_card_curve(pts: &mut Vec<[f32; 2]>) {
    for p in pts.iter_mut() {
        p[0] = p[0].clamp(0.0, 1.0);
        p[1] = p[1].clamp(0.0, 1.0);
    }
    pts.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    if pts.len() < 2 {
        *pts = identity_curve();
        return;
    }
    pts.first_mut().unwrap()[0] = 0.0;
    pts.last_mut().unwrap()[0] = 1.0;
}

/// Save a card curve as a `.fxc` file — same format the Response Curve
/// module writes, so files are interchangeable (card curves live in the
/// 0..1 magnitude space, hence the 0-based ranges).
pub(crate) fn card_curve_save(pts: &[[f32; 2]]) {
    let cf = CurveFile {
        points: pts.iter().map(|p| [p[0] as f64, p[1] as f64]).collect(),
        biases: vec![],
        absolute: true,
        in_min: 0.0,
        in_max: 1.0,
        out_min: 0.0,
        out_max: 1.0,
        grid_x: 4,
        grid_y: 4,
        snap: false,
        scale_t: 0.0,
        trail_ms: 300,
        show_scaled_grid: false,
        show_grid_labels: false,
        twoway: None,
    };
    if let Some(path) = crate::overlay::with_overlay_not_topmost(|| {
        rfd::FileDialog::new()
            .add_filter("FlexInput Curve", &["fxc"])
            .set_file_name("curve.fxc")
            .save_file()
    }) {
        if let Ok(json) = serde_json::to_string_pretty(&cf) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Load ONLY the points from a `.fxc` file (module settings in the file are
/// ignored, mirroring the module-side "Load only the curve" semantics).
pub(crate) fn card_curve_load() -> Option<Vec<[f32; 2]>> {
    let path = crate::overlay::with_overlay_not_topmost(|| {
        rfd::FileDialog::new()
            .add_filter("FlexInput Curve", &["fxc"])
            .pick_file()
    })?;
    let text = std::fs::read_to_string(path).ok()?;
    let cf: CurveFile = serde_json::from_str(&text).ok()?;
    let mut pts: Vec<[f32; 2]> = cf.points.iter().map(|p| [p[0] as f32, p[1] as f32]).collect();
    sanitize_card_curve(&mut pts);
    Some(pts)
}

/// Per-mapping-card response-curve editor. Drag points, double-click to add,
/// right-click a point to remove; right-click the background for the shared
/// curve menu (Reset / Copy / Paste / Save… / Load… — same clipboard and
/// `.fxc` files as the Response Curve module).
///
/// `threshold`: `Some(slot)` shows the manual-activation controls — a
/// HORIZONTAL line over the curve's OUTPUT plus a checkbox row. While set,
/// a digital binding is held whenever the shaped magnitude sits on/above the
/// line and releases the moment it dips below (see the matching engine
/// logic in `eval.rs`). Drag the line vertically to tune it.
///
/// `nav_uid`: publishes the gamepad-nav graph geometry / selection rings on
/// the channels the TZ zone editor used (`gp_nav_curve_geom` etc.) — passed
/// only by the Touch Zones first-analog card so controller curve editing
/// keeps working; Remapper/Lean card curves are mouse-edited for now.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn mapping_curve_editor(
    ui: &mut egui::Ui,
    id_salt: egui::Id,
    pts: &mut Vec<[f32; 2]>,
    threshold: Option<&mut Option<f32>>,
    live_mag: Option<f32>,
    accent: egui::Color32,
    visuals: &egui::Visuals,
    nav_uid: Option<usize>,
    // Gamepad-focused curve field on this card: Some(6) = threshold (highlight the
    // line + enable row so the user sees what up/down / South act on).
    nav_curve_field: Option<u64>,
    // The card's input is a MIDI note: its threshold is the strike VELOCITY that
    // counts, and the curve shapes the note's aftertouch.
    threshold_is_velocity: bool,
    // That note while it sounds: what drives the dot, and its strike velocity.
    live_note: Option<LiveNote>,
    // A layer on screen changes this card: the curve the module's own card has, drawn
    // dashed under this one (which is the layer's, in `accent`, the layer's colour).
    ghost: Option<&[[f32; 2]]>,
    // A card reading a trackpad's press: where the pad clicks on it, marked on the
    // graph, and where a threshold starts out when turned on.
    click_at: Option<f32>,
) -> bool {
    let mut changed = false;
    // A new threshold starts where the pad clicks, as the curve gives it out;
    // elsewhere at half.
    let thr_default = click_at
        .map(|c| flexinput_engine::sample_curve(pts, c.clamp(0.0, 1.0), &[]).clamp(0.01, 1.0))
        .unwrap_or(0.5);
    let w = ui.available_width().clamp(140.0, 360.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 104.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
    painter.rect_stroke(rect, 3.0, egui::Stroke::new(1.0_f32, visuals.weak_text_color()), egui::StrokeKind::Inside);
    let g = rect.shrink(8.0);
    let to = |x: f32, y: f32| egui::pos2(
        g.left() + x.clamp(0.0, 1.0) * g.width(),
        g.bottom() - y.clamp(0.0, 1.0) * g.height());
    let unto = |p: egui::Pos2| (
        ((p.x - g.left()) / g.width()).clamp(0.0, 1.0),
        ((g.bottom() - p.y) / g.height()).clamp(0.0, 1.0));

    // ── Gamepad-nav integration (nav_uid channels only) ───────────────────
    // Publish the graph geometry (GLOBAL space, 0..1 both axes) so the shared
    // curve driver (`nav_drive_curve_dots`/`_dot`) can add/move/delete dots here
    // exactly like the Response Curve module's graph. Read back the selected dot
    // (while entered) + a focus flag (while the curve row is highlighted but not
    // yet entered) to draw the matching rings.
    let pass = ui.ctx().cumulative_pass_nr();
    let mut nav_sel_dot: Option<usize> = None;
    let mut nav_editing = false;
    if let Some(uid) = nav_uid {
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
            .unwrap_or(egui::emath::TSTransform::IDENTITY);
        crate::canvas::viewer::publish_nav_curve_geom(ui.ctx(), uid, (pass, to_global * g, 0.0f32, 1.0f32, 0.0f32, 1.0f32));
        let nav_sel: Option<(u64, usize, bool)> = ui.ctx()
            .data(|d| d.get_temp(egui::Id::new(("gp_nav_curve_sel", uid))));
        let nav_sel = nav_sel.filter(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), *p));
        nav_sel_dot = nav_sel.map(|(_, i, _)| i);
        nav_editing = nav_sel.map(|(_, _, e)| e).unwrap_or(false);
        let nav_focused: bool = ui.ctx()
            .data(|d| d.get_temp::<u64>(egui::Id::new(("gp_nav_tz_curve_focus", uid))))
            .map(|p| crate::widgets::nav_pass_matches(ui.ctx(), p)).unwrap_or(false);
        if nav_focused || nav_sel_dot.is_some() {
            painter.rect_stroke(rect, 3.0, egui::Stroke::new(1.5_f32, accent), egui::StrokeKind::Inside);
        }
        // Gamepad users can't scroll manually, and the whole-module wrapper uses a
        // MANUAL scroll offset (not an egui ScrollArea, so `scroll_to_rect` is a
        // no-op). Publish a body-space scroll delta on the same channel the cards
        // use (`gp_nav_remap_scroll`) so the wrapper keeps the focused element in
        // view — the graph while editing, and the threshold enable-row (which sits
        // ~30px BELOW the graph) while the threshold field is focused.
        if nav_focused || nav_sel_dot.is_some() || nav_curve_field.is_some() {
            let extra = if nav_curve_field == Some(6) { 32.0 } else { 0.0 };
            let target = egui::Rect::from_min_max(rect.min, rect.max + egui::vec2(0.0, extra));
            nav_scroll_into_view(ui, uid, target, 1.0);
        }
    }

    // Grid + identity reference.
    let grid = visuals.weak_text_color().gamma_multiply(0.35);
    for k in 1..4 {
        let t = k as f32 / 4.0;
        painter.line_segment([to(t, 0.0), to(t, 1.0)], egui::Stroke::new(0.5_f32, grid));
        painter.line_segment([to(0.0, t), to(1.0, t)], egui::Stroke::new(0.5_f32, grid));
    }
    painter.line_segment([to(0.0, 0.0), to(1.0, 1.0)], egui::Stroke::new(0.5_f32, grid));

    // Add-area first (bottom of z-order); handles after so they win their rects.
    // NOTE: `interact_pointer_pos()` is ALREADY in this UI's local space (even
    // inside the whole-module scale layer), so it maps directly through `unto` —
    // do NOT apply the layer transform here (that double-transforms and scatters
    // the points).
    let bg = ui.interact(g, id_salt.with("bg"), egui::Sense::click());
    // Threshold-line drag band — registered BEFORE the point handles so a
    // handle sitting on the line still wins its own 16px rect.
    let mut thr_val: Option<f32> = threshold.as_ref().and_then(|s| **s);
    if let Some(t) = thr_val {
        let ly = to(0.0, t).y;
        let band = egui::Rect::from_min_max(
            egui::pos2(g.left(), ly - 6.0), egui::pos2(g.right(), ly + 6.0));
        let tr = ui.interact(band, id_salt.with("thr"), egui::Sense::drag());
        if tr.hovered() || tr.dragged() {
            tr.clone().on_hover_cursor(egui::CursorIcon::ResizeVertical);
        }
        if tr.dragged() {
            if let Some(p) = tr.interact_pointer_pos() {
                let (_, ny) = unto(p);
                thr_val = Some(ny.clamp(0.01, 1.0));
                changed = true;
            }
        }
    }
    let mut remove: Option<usize> = None;
    let n = pts.len();
    for i in 0..n {
        let hp = to(pts[i][0], pts[i][1]);
        let r = ui.interact(egui::Rect::from_center_size(hp, egui::vec2(16.0, 16.0)),
            id_salt.with(("pt", i)), egui::Sense::click_and_drag());
        let hot = r.hovered() || r.dragged();
        if hot { r.clone().on_hover_cursor(egui::CursorIcon::Grab); }
        if r.dragged() {
            if let Some(p) = r.interact_pointer_pos() {
                let (nx, ny) = unto(p);
                // Interior points stay ordered; guard the clamp so a crowded pair
                // (lo > hi) can't panic — pin to the midpoint of the neighbours.
                let x = if i == 0 { 0.0 } else if i + 1 == n { 1.0 } else {
                    let lo = pts[i - 1][0] + 0.03;
                    let hi = pts[i + 1][0] - 0.03;
                    if lo <= hi { nx.clamp(lo, hi) } else { (pts[i - 1][0] + pts[i + 1][0]) * 0.5 }
                };
                pts[i] = [x, ny];
                changed = true;
            }
        }
        if r.secondary_clicked() && i != 0 && i + 1 != n { remove = Some(i); }
    }
    if let Some(i) = remove {
        pts.remove(i);
        changed = true;
    } else if bg.double_clicked() {
        if let Some(p) = bg.interact_pointer_pos() {
            let (nx, ny) = unto(p);
            let at = pts.iter().position(|q| q[0] > nx).unwrap_or(pts.len());
            if at > 0 && at < pts.len() {
                pts.insert(at, [nx.clamp(0.02, 0.98), ny]);
                changed = true;
            }
        }
    }

    // Threshold line (under the curve): dashed, warm color, right-edge knob.
    // Thickens + gains an accent halo while the gamepad has the threshold field
    // focused (field 6) so the user sees it's the drag target.
    let thr_focused = nav_curve_field == Some(6);
    if let Some(t) = thr_val {
        let ly = to(0.0, t).y;
        let thr_col = egui::Color32::from_rgb(255, 170, 60);
        painter.add(egui::Shape::dashed_line(
            &[egui::pos2(g.left(), ly), egui::pos2(g.right(), ly)],
            egui::Stroke::new(if thr_focused { 2.2 } else { 1.2_f32 }, thr_col), 5.0, 4.0));
        let knob = egui::pos2(g.right() - 4.0, ly);
        painter.circle_filled(knob, if thr_focused { 4.5 } else { 3.5 }, thr_col);
        if thr_focused {
            painter.circle_stroke(knob, 6.5, egui::Stroke::new(1.5_f32, accent));
        }
    } else if thr_focused {
        // Threshold OFF but focused → hint the line at the default so South-to-
        // enable has an anchor.
        let ly = to(0.0, thr_default).y;
        painter.add(egui::Shape::dashed_line(
            &[egui::pos2(g.left(), ly), egui::pos2(g.right(), ly)],
            egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.6)), 4.0, 4.0));
    }

    // Where the pad clicks, on a card reading its press: a faint upright line.
    if let Some(c) = click_at {
        let x = to(c, 0.0).x;
        let col = visuals.weak_text_color().gamma_multiply(0.8);
        painter.add(egui::Shape::dashed_line(
            &[egui::pos2(x, g.top()), egui::pos2(x, g.bottom())],
            egui::Stroke::new(1.0_f32, col), 3.0, 3.0));
        painter.text(egui::pos2(x + 3.0, g.bottom() - 1.0), egui::Align2::LEFT_BOTTOM, "click",
            crate::settings::graph_font(9.5), col);
    }
    // The module's own curve under a layer's, dashed.
    if let Some(own) = ghost.filter(|g| g.len() >= 2) {
        let line: Vec<egui::Pos2> = own.iter().map(|p| to(p[0], p[1])).collect();
        painter.add(egui::Shape::dashed_line(&line, egui::Stroke::new(1.2_f32, visuals.weak_text_color()), 4.0, 3.0));
    }
    // Curve polyline (over the possibly-just-edited points) + handles.
    for wnd in pts.windows(2) {
        painter.line_segment([to(wnd[0][0], wnd[0][1]), to(wnd[1][0], wnd[1][1])],
            egui::Stroke::new(1.8_f32, accent));
    }
    for (i, p) in pts.iter().enumerate() {
        painter.circle_filled(to(p[0], p[1]), 4.0, accent);
        painter.circle_stroke(to(p[0], p[1]), 4.0, egui::Stroke::new(1.0_f32, visuals.extreme_bg_color));
        // Gamepad-selected dot: accent ring (thicker while being moved/entered).
        if nav_sel_dot == Some(i) {
            painter.circle_stroke(to(p[0], p[1]), if nav_editing { 8.0 } else { 6.5 },
                egui::Stroke::new(2.0_f32, accent));
        }
    }
    // Live input→output dot; green while it would hold a thresholded binding.
    if let Some(m) = live_mag {
        let m = m.clamp(0.0, 1.0);
        let y = flexinput_engine::sample_curve(pts, m, &[]).clamp(0.0, 1.0);
        // A note counts by how hard it was struck, not by where the curve is.
        let on = match live_note {
            Some(n) => thr_val.map(|t| n.vel > 0.0 && n.vel >= t).unwrap_or(true),
            None => thr_val.map(|t| y >= t).unwrap_or(false),
        };
        let col = if on { egui::Color32::from_rgb(110, 230, 130) }
                  else  { egui::Color32::from_rgb(90, 200, 255) };
        painter.circle_filled(to(m, y), 3.0, col);
        request_repaint_throttled(ui.ctx());
    }
    // Say what moves the dot: a keyboard that sends no aftertouch leaves it
    // parked at the strike velocity, which otherwise looks like a dead graph.
    if let Some(n) = live_note {
        painter.text(
            g.left_top(),
            egui::Align2::LEFT_TOP,
            format!("{} · struck {:.0}%", n.source, n.vel * 100.0),
            crate::settings::graph_font(10.0),
            visuals.weak_text_color(),
        );
    }

    // Shared curve menu — same clipboard and .fxc files as the Response
    // Curve module, so shapes travel freely between modules and cards.
    crate::touch::context_menu(&bg, |ui| {
        if ui.button("Reset").clicked() {
            *pts = identity_curve();
            changed = true;
            ui.close();
        }
        ui.separator();
        if ui.button("Copy").clicked() {
            curve_clipboard_set(ui.ctx(), CurveClip { points: pts.clone(), biases: vec![] });
            ui.close();
        }
        let has_clip = curve_clipboard_get(ui.ctx()).is_some();
        if ui.add_enabled(has_clip, egui::Button::new("Paste")).clicked() {
            if let Some(clip) = curve_clipboard_get(ui.ctx()) {
                *pts = clip.points;
                sanitize_card_curve(pts);
                changed = true;
            }
            ui.close();
        }
        ui.separator();
        if ui.button("Save…").clicked() {
            card_curve_save(pts);
            ui.close();
        }
        if ui.button("Load…").clicked() {
            if let Some(p) = card_curve_load() {
                *pts = p;
                changed = true;
            }
            ui.close();
        }
    });

    // Threshold enable + readout row (shown only where a manual activation
    // point is meaningful — the caller decides via `threshold`).
    if let Some(slot) = threshold {
        let mut on = thr_val.is_some();
        let row = ui.horizontal(|ui| {
            let (label, hover) = if threshold_is_velocity {
                ("Velocity threshold",
                 "A note counts only when it is struck at or above this velocity; softer strikes are ignored. The curve above shapes the note's aftertouch (else the channel's pressure, else its velocity) while it is held. Off = every strike counts.")
            } else if click_at.is_some() {
                ("Activation threshold",
                 "Where the press fires this card, through its curve, and where the pad clicks for it: the pad's own click (the dashed upright line, set in the Calibration window) stays quiet while a card reads its press. Off: a digital card fires and clicks where the pad clicks; an analog card follows the whole press without a click. It starts at the pad's click point.")
            } else {
                ("Activation threshold",
                 "Manual activation point for digital outputs: the binding is held while the curve's output sits on/above the orange line and releases the moment it dips below. Off = default behaviour (freq-modulated taps for analog mode, built-in stick threshold otherwise). Drag the line on the graph to tune it.")
            };
            if ui.checkbox(&mut on, egui::RichText::new(label).small())
                .on_hover_text(hover)
                .changed()
            {
                thr_val = if on { Some(thr_default) } else { None };
                changed = true;
            }
            if let Some(t) = thr_val.as_mut() {
                let mut pct = *t * 100.0;
                if ui.add(egui::DragValue::new(&mut pct).speed(1.0).range(1.0..=100.0)
                    .suffix("%").fixed_decimals(0)).changed()
                {
                    *t = pct / 100.0;
                    changed = true;
                }
            }
        });
        // Accent ring around the enable row while the gamepad has it focused, so
        // the "toggle / adjust threshold" target is unmistakable.
        if thr_focused {
            ui.painter().rect_stroke(row.response.rect.expand(2.0), 3.0,
                egui::Stroke::new(1.5_f32, accent), egui::StrokeKind::Outside);
        }
        *slot = thr_val;
    }

    changed
}

/// `Some(node.0)` when card `idx` (scope) is the gamepad-nav ENTERED card, so its
/// curve section should publish geometry to the shared curve nav channel and ring
/// while being dot-edited. Only the entered card publishes (one per node), so the
/// per-node geometry channel never collides across cards.
pub(crate) fn curve_nav_uid(ctx: &egui::Context, node_id: NodeId, scope: &str, idx: usize) -> Option<usize> {
    ctx.data(|d| d.get_temp::<(u64, usize, bool)>(
            egui::Id::new(("gp_nav_remap_card", node_id.0, scope))))
        .filter(|(p, sel, ent)| *ent && *sel == idx && crate::widgets::nav_pass_matches(ctx, *p))
        .map(|_| node_id.0)
}

/// Slim expander strip + (when open) the curve editor for one mapping card.
/// Reads/writes `curve` + `threshold` on the card's `working` map; returns
/// true when the card changed. Identity curve + no threshold stores nothing,
/// so untouched cards stay lean and take the engine's default paths.
///
/// `nav_uid`: forwarded to the editor AND force-opens the section while the
/// gamepad-nav curve row is focused/entered (the Touch Zones controller flow
/// needs the graph visible to ring it).
///
/// `adaptive`: Touch Zones only — the per-card "Rel. center" row, rendered as the
/// LAST row INSIDE the opened card body (under the curve + threshold). None for the
/// Remapper/Lean/Map-Action, which have no adaptive centre.
pub(crate) struct AdaptiveRow {
    /// Current 0..1 value to display (this card's own, or the zone's top card's
    /// when this one is driven).
    pub value: f32,
    /// Editable here (top card in Synced, every card in Per-card, swipe cards).
    pub editable: bool,
    /// Show "(driven by first mapping card)" — a non-top card in Synced mode.
    pub driven: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn mapping_card_curve_section(
    ui: &mut egui::Ui,
    node_id: NodeId,
    scope: &str,
    idx: usize,
    working: &mut serde_json::Map<String, Value>,
    show_threshold: bool,
    live_mag: Option<f32>,
    live_note: Option<LiveNote>,
    nav_uid: Option<usize>,
    adaptive: Option<AdaptiveRow>,
    // A card reading a trackpad's press: the pad's click point, and its ticks.
    press: Option<PressCard>,
) -> bool {
    // Render as a flush continuation of the header card above: zero the inter-item
    // gap (on THIS child ui only) and wrap the content in a frame with the card's
    // body fill + black border, bottom corners rounded and top square — so the
    // card (which squares its bottom when a section follows) and this section
    // share ONE continuous border and read as a single mapping card.
    ui.spacing_mut().item_spacing.y = 0.0;
    const C_BODY_BG: egui::Color32 = egui::Color32::from_rgb(0x3C, 0x3C, 0x3C);
    const C_BORDER:  egui::Color32 = egui::Color32::BLACK;
    let accent = ui.visuals().selection.stroke.color;
    // Gamepad selection/focus. `selected_here` = this card is the nav selection
    // (used to extend the card GLOW around this section so header + section share
    // ONE ring, drawn by the nav driver — not a second border here). `nav_field` =
    // the focused curve field on the ENTERED card (4 toggle / 5 graph / 6
    // threshold), driving the per-element highlights inside.
    // Local pass for the section-rect publish below (a same-viewport channel);
    // the card SELECTION reads gate on the viewport-agnostic nav pass.
    let pass = ui.ctx().cumulative_pass_nr();
    let card_sel: Option<(usize, bool)> = ui.ctx()
        .data(|d| d.get_temp::<(u64, usize, bool)>(
            egui::Id::new(("gp_nav_remap_card", node_id.0, scope))))
        .filter(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), *p))
        .map(|(_, sel, ent)| (sel, ent));
    let selected_here = card_sel.map(|(sel, _)| sel == idx).unwrap_or(false);
    let entered_here = card_sel.map(|(sel, ent)| ent && sel == idx).unwrap_or(false);
    let nav_field: Option<u64> = if !entered_here { None } else {
        ui.ctx().data(|d| d.get_temp::<(u64, u64)>(
                egui::Id::new(("gp_nav_remap_card_field", node_id.0, scope))))
            .filter(|(p, f)| *f >= 4 && crate::widgets::nav_pass_matches(ui.ctx(), *p))
            .map(|(_, f)| f)
    };
    let open_id = egui::Id::new(("card_curve_open", node_id.0, scope.to_string(), idx));
    // A chip's curve click: the ring aims at THIS card's curve section, so open
    // it (a collapsed section has nothing to ring) and publish its rect.
    let card_cid = working
        .get(flexinput_core::layers::CARD_ID)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let jump_want = crate::app::jump_glow_wants_curve(ui.ctx(), node_id.0, scope, &card_cid);
    let out = egui::Frame::default()
        .fill(C_BODY_BG)
        .stroke(egui::Stroke::new(1.0_f32, C_BORDER))
        .corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 })
        .inner_margin(egui::Margin { left: 0, right: 0, top: 1, bottom: 2 })
        .show(ui, |ui| {
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    open |= jump_want;
    if let Some(uid) = nav_uid {
        let focus = ui.ctx()
            .data(|d| d.get_temp::<u64>(egui::Id::new(("gp_nav_tz_curve_focus", uid))))
            .map(|p| crate::widgets::nav_pass_matches(ui.ctx(), p)).unwrap_or(false);
        let entered = ui.ctx()
            .data(|d| d.get_temp::<(u64, usize, bool)>(egui::Id::new(("gp_nav_curve_sel", uid))))
            .map(|(p, _, _)| crate::widgets::nav_pass_matches(ui.ctx(), p)).unwrap_or(false);
        if focus || entered { open = true; }
    }

    let has_custom = working.contains_key("curve") || working.contains_key("threshold")
        || working.contains_key(flexinput_core::imu::IMU_LOG_KEY)
        || flexinput_core::imu::ImuKind::ALL.iter().any(|k| working.contains_key(k.range_key()));
    let (row, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 15.0), egui::Sense::click());
    {
        let painter = ui.painter_at(row);
        let col = if nav_field == Some(4) {
            accent
        } else if resp.hovered() {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let tri = if open { "⏷" } else { "⏵" };
        painter.text(row.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER,
            format!("{tri} Response curve"), super::simple_bodies::label_font(), col);
        // Accent dot: this card carries a custom curve and/or threshold. On the
        // header's right edge, where it can't collide with the label at any font.
        if has_custom {
            painter.circle_filled(row.right_center() + egui::vec2(-6.0, 0.0), 2.5, accent);
        }
    }
    if resp.clicked() { open = !open; }
    ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
    if !open {
        return false;
    }

    let mut pts: Vec<[f32; 2]> = working.get("curve").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|p| {
            let q = p.as_array()?;
            Some([q.first()?.as_f64()? as f32, q.get(1)?.as_f64()? as f32])
        }).collect())
        .unwrap_or_default();
    if pts.len() < 2 {
        pts = identity_curve();
    }
    let mut thr: Option<f32> = working.get("threshold").and_then(|v| v.as_f64()).map(|v| v as f32);

    let vis = ui.visuals().clone();
    let note_input = working.get("in").and_then(|v| v.as_array()).is_some_and(|a| {
        a.iter().filter_map(|v| v.as_str()).any(|p| {
            flexinput_core::midi::parse_pin(p).is_some_and(|m| m.note_companions().is_some())
        })
    });
    // A layer on screen changes this card: its curve in the layer's colour, over the
    // module's own card's, dashed.
    let layered = crate::layers::card_curve_tint(ui.ctx(), node_id.0, scope, working);
    let curve_accent = layered.as_ref().map_or(accent, |(c, _)| *c);
    let ghost = layered.as_ref().and_then(|(_, own)| own.clone());
    let mut changed = mapping_curve_editor(
        ui, open_id.with("ed"), &mut pts,
        if show_threshold { Some(&mut thr) } else { None },
        live_mag, curve_accent, &vis, nav_uid, nav_field, note_input,
        live_note.filter(|_| note_input),
        ghost.as_deref(),
        press.and_then(|p| p.click_at),
    );
    if changed {
        if pts == identity_curve() {
            working.remove("curve");
        } else {
            working.insert("curve".into(),
                Value::Array(pts.iter().map(|p| serde_json::json!([p[0], p[1]])).collect()));
        }
        match thr.and_then(|t| Number::from_f64(t as f64)) {
            Some(t) => { working.insert("threshold".into(), Value::Number(t)); }
            None => { working.remove("threshold"); }
        }
    }
    if imu_scale_rows(ui, working, nav_field, accent) {
        changed = true;
    }
    if press.is_some_and(|p| p.analog) && press_tick_rows(ui, open_id, working, nav_field, accent) {
        changed = true;
    }
    // Rel. center (adaptive) — the LAST row of the card body, under the curve +
    // threshold. Driven (non-top Synced) cards show it GRAYED with a note; the
    // driver/per-card/swipe cards edit it. Gamepad field 7 rings + edits it.
    if let Some(a) = adaptive {
        let mut ap = a.value * 100.0;
        let hover = "How much of the zone acts as a relative centre for analog deflection. 0% = the fixed zone centre (absolute); 100% = wherever your finger first lands becomes the centre (fully relative). In Synced mode the first (top) card drives every card in the zone. Gamepad: enter the card, cycle to this field, change with up/down.";
        let focused = nav_field == Some(7);
        ui.horizontal(|ui| {
            let sl = ui.add_enabled(a.editable,
                egui::Slider::new(&mut ap, 0.0..=100.0)
                    .text("Rel. center").suffix("%").fixed_decimals(0))
                .on_hover_text(hover);
            if a.driven {
                ui.label(egui::RichText::new("driven by first card").italics().weak().size(crate::settings::ui_size(10.0)));
            }
            if focused {
                ui.painter().rect_stroke(sl.rect.expand(2.0), 3.0,
                    egui::Stroke::new(1.5_f32, accent), egui::StrokeKind::Outside);
                sl.scroll_to_me(None);
            }
            if a.editable && sl.changed() {
                working.insert("adaptive".into(), Value::from((ap / 100.0) as f64));
                changed = true;
            }
        });
    }
    changed
    });
    // Publish this section's GLOBAL rect for the selected card so the nav driver's
    // card glow expands to wrap header + section as ONE ring (instead of a separate
    // border here). Keyed per viewport+node+scope, like the card's own rects;
    // only the selected card publishes.
    if selected_here {
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
            .unwrap_or(egui::emath::TSTransform::IDENTITY);
        let vp = ui.ctx().viewport_id();
        ui.ctx().data_mut(|d| d.insert_temp(
            egui::Id::new(("gp_nav_card_section_rect", vp, node_id.0, scope.to_string())),
            (pass, to_global * out.response.rect)));
    }
    // The chip jump's curve ring: publish this section's global rect on the
    // card-rect channel under the `~curve` key, and scroll the card list so
    // the ringed curve shows. Same coords and scale as the card's own publish.
    if jump_want && !card_cid.is_empty() {
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
            .unwrap_or(egui::emath::TSTransform::IDENTITY);
        let vp = ui.ctx().viewport_id();
        let key = crate::mapping_overlay::jump_rect_cid(&card_cid, true);
        ui.ctx().data_mut(|d| d.insert_temp(
            egui::Id::new(("fxi_jump_card_rect", vp, node_id.0, scope.to_string(), key)),
            (pass, to_global * out.response.rect)));
    }
    out.inner
}

/// A mapping card reading a trackpad's press (the engine's `pad_press`): which
/// pad, where it clicks on its press (the threshold a new one starts at), and
/// whether the card is analog (it can tick through the press).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PressCard {
    pub side: usize,
    pub click_at: Option<f32>,
    pub analog: bool,
}

/// Where pad `side` clicks on its press, as the first device behind the card
/// that knows says (`automap::TOUCH_CLICK_AT_PINS`); none until the pad has a set
/// click force or has clicked once.
pub(crate) fn pad_click_at(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
    side: usize,
) -> Option<f32> {
    let pin = flexinput_core::automap::TOUCH_CLICK_AT_PINS[side.min(1)];
    devs.iter().find_map(|d| live_signals.get(&(d.clone(), pin.to_string())).map(|s| s.as_float()))
}

/// A Remapper card reading a trackpad's press: a press pin among its inputs, or
/// in the Analog press mode a trackpad click, read as its press.
pub(crate) fn remapper_press_card(
    card: &serde_json::Map<String, Value>,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
) -> Option<PressCard> {
    use flexinput_core::automap::{click_pressure_pin, TOUCH_PRESSURE_PINS};
    let analog = card.get("mode").and_then(|v| v.as_str()) == Some("analog");
    let of = |p: &str| TOUCH_PRESSURE_PINS.iter().position(|q| *q == p);
    let side = card.get("in").and_then(|v| v.as_array())?.iter().filter_map(|v| v.as_str())
        .find_map(|p| of(p).or_else(|| if analog { click_pressure_pin(p).and_then(of) } else { None }))?;
    Some(PressCard { side, click_at: pad_click_at(live_signals, devs, side), analog })
}

/// Gamepad fields of an analog press card's ticks: strength, steps, softness and
/// the strength-curve toggle.
pub(crate) const PRESS_TICK_FIELDS: [u64; 4] = [14, 15, 16, 17];

/// An analog press card's ticks through the press: their strength (off at 0),
/// and while on how many steps the press is cut into, their softness, and
/// optionally a curve of their strength over the press. Under the curve, so in
/// the opened section. Returns true when one changed.
fn press_tick_rows(
    ui: &mut egui::Ui,
    id: egui::Id,
    working: &mut serde_json::Map<String, Value>,
    nav_field: Option<u64>,
    accent: egui::Color32,
) -> bool {
    use flexinput_engine::eval::{
        PRESS_SOFT_KEY, PRESS_STEPS_DEFAULT, PRESS_STEPS_KEY, PRESS_STEPS_MAX, PRESS_STEPS_MIN, PRESS_TICK_CURVE_KEY,
        PRESS_TICK_KEY,
    };
    let num = |w: &serde_json::Map<String, Value>, k: &str, d: f32| w.get(k).and_then(|v| v.as_f64()).map_or(d, |v| v as f32);
    let put = |w: &mut serde_json::Map<String, Value>, k: &str, v: f32, default: f32| {
        if (v - default).abs() < 1e-6 { w.remove(k); } else { w.insert(k.into(), serde_json::json!(v)); }
    };
    let ring = |ui: &egui::Ui, r: &egui::Response, field: u64| {
        if nav_field == Some(field) {
            ui.painter().rect_stroke(r.rect.expand(2.0), 3.0,
                egui::Stroke::new(1.5_f32, accent), egui::StrokeKind::Outside);
            r.scroll_to_me(None);
        }
    };
    let gp = " Gamepad: enter the card, cycle to this field, change with up/down.";
    let mut changed = false;
    let mut tick = num(working, PRESS_TICK_KEY, 0.0) as f64 * 100.0;
    let mut steps = num(working, PRESS_STEPS_KEY, PRESS_STEPS_DEFAULT);
    let mut soft = num(working, PRESS_SOFT_KEY, 0.0) * 100.0;
    let mut curved = working.contains_key(PRESS_TICK_CURVE_KEY);
    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0);
        let dv = ui.add(egui::DragValue::new(&mut tick).range(0.0..=100.0).speed(0.5)
                .custom_formatter(|v, _| tick_text(v)).custom_parser(tick_parse).prefix("ticks "))
            .on_hover_text(format!("A haptic tick on the pad at each step of the press, pressing in and                 easing off, instead of the pad's click. Their strength; off at 0.{gp}"));
        ring(ui, &dv, PRESS_TICK_FIELDS[0]);
        if dv.changed() {
            put(working, PRESS_TICK_KEY, (tick.round() / 100.0) as f32, 0.0);
            changed = true;
        }
        if tick <= 0.0 {
            return;
        }
        let dv = ui.add(egui::DragValue::new(&mut steps).range(PRESS_STEPS_MIN..=PRESS_STEPS_MAX).speed(0.1)
                .fixed_decimals(0).prefix("steps "))
            .on_hover_text(format!("How many steps the press, from a touch to the hardest, is cut into: a                 tick as each is passed.{gp}"));
        ring(ui, &dv, PRESS_TICK_FIELDS[1]);
        if dv.changed() {
            put(working, PRESS_STEPS_KEY, steps.round(), PRESS_STEPS_DEFAULT);
            changed = true;
        }
        let dv = ui.add(egui::DragValue::new(&mut soft).range(0.0..=100.0).speed(0.5).fixed_decimals(0)
                .prefix("soft ").suffix("%"))
            .on_hover_text(format!("At 0 each tick is the pad's own click, sharp. Above 0 it is a short tone                 that fades in and out by this much, rounder the higher it goes.{gp}"));
        ring(ui, &dv, PRESS_TICK_FIELDS[2]);
        if dv.changed() {
            put(working, PRESS_SOFT_KEY, soft.round() / 100.0, 0.0);
            changed = true;
        }
        let cb = ui.checkbox(&mut curved, egui::RichText::new("stronger deeper").small())
            .on_hover_text(format!("The ticks' strength follows a curve over the press (drawn below),                 so a harder press ticks harder. Off: the same all the way.{gp}"));
        ring(ui, &cb, PRESS_TICK_FIELDS[3]);
        if cb.changed() {
            if curved {
                working.insert(PRESS_TICK_CURVE_KEY.into(), serde_json::json!([[0.0, 0.25], [1.0, 1.0]]));
            } else {
                working.remove(PRESS_TICK_CURVE_KEY);
            }
            changed = true;
        }
    });
    if tick > 0.0 && curved {
        let mut pts: Vec<[f32; 2]> = working.get(PRESS_TICK_CURVE_KEY).and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|p| {
                let q = p.as_array()?;
                Some([q.first()?.as_f64()? as f32, q.get(1)?.as_f64()? as f32])
            }).collect())
            .unwrap_or_default();
        if pts.len() < 2 {
            pts = vec![[0.0, 0.25], [1.0, 1.0]];
        }
        let vis = ui.visuals().clone();
        if mapping_curve_editor(ui, id.with("press_tick_curve"), &mut pts, None, None, accent, &vis,
            None, None, false, None, None, None)
        {
            working.insert(PRESS_TICK_CURVE_KEY.into(),
                Value::Array(pts.iter().map(|p| serde_json::json!([p[0], p[1]])).collect()));
            changed = true;
        }
    }
    changed
}

/// Gamepad field of a card's IMU range for `kind` (10–12), and of its Log/Exp.
pub(crate) fn imu_range_field(kind: flexinput_core::imu::ImuKind) -> u64 {
    10 + kind as u64
}
pub(crate) const IMU_LOG_FIELD: u64 = 13;

/// A card reading IMU inputs: what 100% on its curve is, for each family it
/// reads, and the Log/Exp bend applied before the curve. Value boxes, under the
/// curve. A default value is stored as nothing. Returns true when one changed.
fn imu_scale_rows(
    ui: &mut egui::Ui,
    working: &mut serde_json::Map<String, Value>,
    nav_field: Option<u64>,
    accent: egui::Color32,
) -> bool {
    use flexinput_core::imu::{self, ImuKind};
    let kinds = imu::kinds_read(
        working.get("in").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()),
    );
    if kinds.is_empty() {
        return false;
    }
    let mut changed = false;
    let put = |working: &mut serde_json::Map<String, Value>, key: &str, v: f32, default: f32| {
        if (v - default).abs() < 1e-6 {
            working.remove(key);
        } else {
            working.insert(key.into(), serde_json::json!(v));
        }
    };
    let ring = |ui: &egui::Ui, r: &egui::Response, field: u64| {
        if nav_field == Some(field) {
            ui.painter().rect_stroke(r.rect.expand(2.0), 3.0,
                egui::Stroke::new(1.5_f32, accent), egui::StrokeKind::Outside);
            r.scroll_to_me(None);
        }
    };
    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0);
        for k in kinds {
            let (lo, hi) = k.range_limits();
            let mut v = working.get(k.range_key()).and_then(|v| v.as_f64())
                .map(|v| v as f32).unwrap_or(k.default_range());
            ui.label(egui::RichText::new(format!("{} 100% =", k.label())).size(crate::settings::ui_size(10.5)).weak());
            let decimals = if k == ImuKind::Accel { 2 } else { 0 };
            let dv = ui.add(egui::DragValue::new(&mut v)
                    .range(lo..=hi)
                    .speed(((hi - lo) / 400.0) as f64)
                    .fixed_decimals(decimals)
                    .suffix(format!(" {}", k.unit())))
                .on_hover_text(format!(
                    "How much {} counts as 100% on this card's curve. Default {} {}.\n\
                     Gamepad: enter the card, cycle to this field, change with up/down.",
                    match k {
                        ImuKind::Gyro => "rotation speed",
                        ImuKind::Accel => "acceleration (gravity taken out)",
                        ImuKind::Tilt => "tilt",
                    },
                    k.default_range(), k.unit()));
            ring(ui, &dv, imu_range_field(k));
            if dv.changed() {
                put(working, k.range_key(), v.clamp(lo, hi), k.default_range());
                changed = true;
            }
        }
        let mut t = working.get(imu::IMU_LOG_KEY).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(0.0);
        ui.label(egui::RichText::new("Log/Exp").size(crate::settings::ui_size(10.5)).weak());
        let dv = ui.add(egui::DragValue::new(&mut t).range(-1.0..=1.0).speed(0.01).fixed_decimals(2))
            .on_hover_text("Bends the motion before the curve, as the Response Curve module's Log/Exp: \
                            below 0 raises small movements (log), above 0 holds them down (exp).\n\
                            Gamepad: enter the card, cycle to this field, change with up/down.");
        ring(ui, &dv, IMU_LOG_FIELD);
        if dv.changed() {
            put(working, imu::IMU_LOG_KEY, t.clamp(-1.0, 1.0), 0.0);
            changed = true;
        }
    });
    changed
}

/// Largest live analog-input magnitude across a mapping's in pins, read from
/// every device behind the input (a Combiner can merge a MIDI port with a pad)
/// — drives the editor's preview dot. Each pad is read through its
/// [`PadCalibration`], because a card's curve, threshold and gate all key off
/// the processed value the engine receives, not the raw one the pad reports:
/// showing raw puts the dot short of a line the press has already crossed.
pub(crate) fn live_analog_in_mag(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
    in_pins: &[String],
    cals: &std::collections::HashMap<String, flexinput_engine::eval::PadCalibration>,
) -> Option<f32> {
    let stock = flexinput_engine::eval::PadCalibration::default();
    devs.iter()
        .filter_map(|d| live_analog_in_mag_one(live_signals, d, in_pins, cals.get(d).unwrap_or(&stock)))
        .reduce(f32::max)
}

#[cfg(test)]
mod live_analog_mag_tests {
    use super::*;

    // The card's live dot sits where its gate reads: the trigger inside its
    // calibrated range, not the raw travel the pad reports. A pad whose trigger
    // only reaches ~0.1 raw would otherwise show the dot short of a line the
    // press has already crossed.
    #[test]
    fn the_live_dot_follows_the_pads_trigger_range() {
        let dev = "sdl:generic:sc".to_string();
        let mut sigs = std::collections::HashMap::new();
        sigs.insert((dev.clone(), "right_trigger".to_string()), Signal::Float(0.05));
        let mut params = std::collections::HashMap::new();
        params.insert("rtrig_min".to_string(), Value::from(0.0));
        params.insert("rtrig_max".to_string(), Value::from(0.1));
        let cals: std::collections::HashMap<_, _> = [(dev.clone(),
            flexinput_engine::eval::PadCalibration::from_params(&params))].into_iter().collect();
        let live = live_analog_in_mag(&sigs, &[dev.clone()], &["right_trigger".to_string()], &cals).unwrap();
        assert!((live - 0.5).abs() < 1e-4, "half a short travel: {live}");
        // A pad with nothing calibrated keeps the raw travel, as it always did.
        let live = live_analog_in_mag(
            &sigs, &[dev], &["right_trigger".to_string()],
            &std::collections::HashMap::new()).unwrap();
        assert!((live - 0.05).abs() < 1e-4, "{live}");
    }
}

/// Largest live magnitude of a card's IMU inputs as the card reads them — over
/// its range, through its Log/Exp — for the preview dot. `None` when the card
/// reads none or no device behind the input has a gyro.
pub(crate) fn live_imu_in_mag(
    ctx: &egui::Context,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
    card: &serde_json::Map<String, Value>,
) -> Option<f32> {
    use flexinput_core::imu;
    let pins: Vec<&'static imu::ImuPin> = card.get("in").and_then(|v| v.as_array()).into_iter()
        .flatten().filter_map(|v| v.as_str()).filter_map(imu::imu_pin).collect();
    if pins.is_empty() {
        return None;
    }
    let reading = devs.iter().find_map(|d| live_imu_reading(ctx, live_signals, d))?;
    let scale = imu::ImuScale::from_card(&Value::Object(card.clone()));
    pins.iter().map(|p| scale.normalize(p, p.bus_value(&reading)).abs()).reduce(f32::max)
}

/// A device's IMU readings, derived as the engine derives them. Its gravity
/// estimate lives in ctx memory per device and advances once per frame,
/// however many cards ask.
fn live_imu_reading(
    ctx: &egui::Context,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: &str,
) -> Option<flexinput_core::imu::ImuReading> {
    use flexinput_core::imu::{ImuEstimator, ImuReading};
    let read = |p: &str| live_signals.get(&(dev.to_string(), p.to_string())).map(|s| s.as_float());
    let gyro = glam::Vec3::new(read("gyro_x")?, read("gyro_y")?, read("gyro_z")?);
    let accel = match (read("accel_x"), read("accel_y"), read("accel_z")) {
        (Some(x), Some(y), Some(z)) => Some(glam::Vec3::new(x, y, z)),
        _ => None,
    };
    let key = egui::Id::new(("live_imu", dev));
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let (at_pass, at_time, mut est, reading): (u64, f64, ImuEstimator, ImuReading) =
        ctx.data(|d| d.get_temp(key)).unwrap_or((u64::MAX, now, ImuEstimator::default(), ImuReading::default()));
    if at_pass == pass {
        return Some(reading);
    }
    let dt = ((now - at_time) as f32).clamp(0.0, 0.1);
    let reading = est.tick(gyro, accel, dt);
    ctx.data_mut(|d| d.insert_temp(key, (pass, now, est, reading)));
    Some(reading)
}

/// What a sounding MIDI note on a card is doing right now, for the curve
/// editor: which of its parts gives its live value, and how hard it was struck
/// (what the velocity threshold compares).
#[derive(Clone, Copy, Debug)]
pub(crate) struct LiveNote {
    pub vel: f32,
    pub source: &'static str,
}

/// The first of a card's note inputs that is sounding on any device behind
/// the input. Mirrors the engine's `note_value` order: aftertouch, then the
/// channel's pressure, then velocity.
pub(crate) fn live_note_readout(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    devs: &[String],
    in_pins: &[String],
) -> Option<LiveNote> {
    for dev in devs {
        let get = |id: &str| live_signals.get(&(dev.clone(), id.to_string())).copied();
        for p in in_pins {
            let Some(companions) = flexinput_core::midi::parse_pin(p).and_then(|mp| mp.note_companions()) else { continue };
            if !get(p).is_some_and(|s| s.as_bool()) {
                continue;
            }
            let [pat, cp, vel] = companions;
            let source = if get(&pat.to_id()).is_some() {
                "aftertouch"
            } else if get(&cp.to_id()).is_some() {
                "channel pressure"
            } else {
                "velocity (no aftertouch sent)"
            };
            let vel = get(&vel.to_id()).map(|s| s.as_float()).unwrap_or(0.0);
            return Some(LiveNote { vel, source });
        }
    }
    None
}

fn live_analog_in_mag_one(
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: &str,
    in_pins: &[String],
    cal: &flexinput_engine::eval::PadCalibration,
) -> Option<f32> {
    let mut best: Option<f32> = None;
    let raw = |pin: &str| live_signals.get(&(dev.to_string(), pin.to_string())).copied();
    // Sticks and triggers as the engine preprocesses them, so the dot sits
    // where the card's gate reads.
    let processed = |pin: &str| raw(pin).map(|s| cal.pin(pin, s));
    for p in in_pins {
        let v = if let Some((axis, sign)) = flexinput_engine::analog_axis_for_cardinal(p) {
            processed(axis)
                .map(|s| s.as_float())
                .or_else(|| {
                    let (vpin, comp) = axis.rsplit_once('_')?;
                    match processed(vpin)? {
                        Signal::Vec2(v) => Some(if comp == "x" { v.x } else { v.y }),
                        _ => None,
                    }
                })
                .map(|r| (r * sign).clamp(0.0, 1.0))
        } else if matches!(p.as_str(), "left_stick" | "right_stick") {
            // A whole stick: how far it's pushed, any way.
            match processed(p)? {
                Signal::Vec2(v) => Some(v.length().min(1.0)),
                _ => Some(raw(p.as_str())?.as_float().clamp(0.0, 1.0)),
            }
        } else if matches!(p.as_str(), "left_trigger" | "right_trigger") {
            processed(p).map(|s| s.as_float().clamp(0.0, 1.0))
        } else if flexinput_core::automap::TOUCH_PRESSURE_PINS.contains(&p.as_str()) {
            raw(p.as_str()).map(|s| s.as_float().clamp(0.0, 1.0))
        } else if let Some(press) = flexinput_core::automap::click_pressure_pin(p)
            .and_then(|press| raw(press))
        {
            // A trackpad click on a pad that reports its press: that press.
            Some(press.as_float().clamp(0.0, 1.0))
        } else if let Some(mp) = flexinput_core::midi::parse_pin(p) {
            let get = |id: &str| raw(id);
            match mp.note_companions() {
                // A note's live value: aftertouch, else channel pressure, else
                // velocity — while it sounds (the engine's `note_value`).
                Some(companions) => Some(if get(p).is_some_and(|s| s.as_bool()) {
                    companions.iter().find_map(|c| get(&c.to_id()))
                        .map(|s| s.as_float().clamp(0.0, 1.0)).unwrap_or(0.0)
                } else {
                    0.0
                }),
                None if mp.is_continuous() => Some(get(p).map(|s| s.as_float().abs().clamp(0.0, 1.0)).unwrap_or(0.0)),
                None => None,
            }
        } else {
            None
        };
        if let Some(v) = v {
            best = Some(best.map_or(v, |b: f32| b.max(v)));
        }
    }
    best
}

/// Paint one zone's MAPPING content (mapping mode): the output icon(s) of the
/// zone's cards, or — for an analog output (mouse / stick) — the response-curve
/// graph (idle) that swaps to a live vectorscope while the zone is active, with
/// the output icon in the corner. Empty zones show a faint index. The zone's
/// active highlight (drawn by the caller) is the "lit when activated" cue.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn tz_paint_zone_mapping(
    painter: &egui::Painter,
    ctx: &egui::Context,
    node_id: NodeId,
    zr: egui::Rect,
    field: usize,
    idx: usize,
    zone_maps: &[Value],
    skin: crate::canvas::remapper_icons::Skin,
    deflect: Option<(f32, f32)>,
    accent: egui::Color32,
    visuals: &egui::Visuals,
    // Virtual Menu per-zone overrides (empty for Touch Zones). A zone icon
    // override REPLACES the destination icons; a zone name reserves a bottom
    // band so the icon lifts clear of it (the label text is drawn by the
    // menu's own post-pass, which knows the same band).
    zone_meta: &std::collections::HashMap<u32, crate::canvas::menu_body::ZoneMeta>,
) {
    // Icon override (menu only): drawn instead of the mapping destination
    // icons, lifted above the zone-name band when the zone is also named.
    if let Some(m) = zone_meta.get(&(idx as u32)) {
        if !m.icon.is_empty() || !m.svg.is_empty() {
            let band = if m.label.is_empty() { 0.0 } else { (zr.height() * 0.22).clamp(10.0, 15.0) + 3.0 };
            let region = egui::Rect::from_min_max(zr.min, egui::pos2(zr.max.x, zr.max.y - band));
            let ic = (region.height() * 0.6).clamp(14.0, 34.0).min(region.width() - 6.0).max(10.0);
            if let Some(tex) = crate::macro_icons::macro_port_icon_texture(ctx, &m.icon, &m.svg, ic) {
                painter.image(
                    tex.id(),
                    egui::Rect::from_center_size(region.center(), egui::vec2(ic, ic)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            return;
        }
    }
    let is_analog = tz_out_pin_is_analog;
    // Output pins across every card bound to this (field, zone), split by kind so
    // a click's button icon shows ALONGSIDE the analog vectorscope (not hidden by
    // it). Order preserved (first-seen) so it matches the card list.
    let mut analog_pins: Vec<String> = Vec::new();
    let mut digital_pins: Vec<String> = Vec::new();
    for c in zone_maps.iter().filter(|c|
        c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64
            && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == idx as u64)
    {
        for p in c.get("out").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str()) {
            let bucket = if is_analog(p) { &mut analog_pins } else { &mut digital_pins };
            if !bucket.iter().any(|x| x == p) { bucket.push(p.to_string()); }
        }
    }

    if analog_pins.is_empty() && digital_pins.is_empty() {
        // Unmapped zone: faint index so it's still identifiable as a target.
        painter.text(zr.center(), egui::Align2::CENTER_CENTER, format!("{idx}"),
            crate::settings::graph_font(11.0), visuals.weak_text_color().gamma_multiply(0.5));
        return;
    }

    // Which output pins are actually FIRING this frame (per-trigger; computed in
    // tz_live_hits). Drives the per-icon activation glow — a click lights its
    // button independently of the analog deflection.
    let active_set: Vec<String> = ctx.data(|d| d
        .get_temp::<std::collections::HashMap<(usize, usize), Vec<String>>>(
            egui::Id::new(("tz_active_out", node_id.0))))
        .and_then(|mm| mm.get(&(field, idx)).cloned())
        .unwrap_or_default();
    let is_on = |p: &str| active_set.iter().any(|x| x == p);
    // Small icon in a rect with an optional activation glow behind it.
    let icon = |pos: egui::Pos2, ic: f32, pin: &str, on: bool| {
        if on {
            painter.rect_filled(egui::Rect::from_min_size(pos, egui::vec2(ic, ic)).expand(2.5),
                3.0, accent.gamma_multiply(0.55));
        }
        paint_chord_chip_to_rect(painter, ctx, pos, ic, pin, skin);
    };

    if !analog_pins.is_empty() {
        let bx = tz_zone_scope_rect(zr);
        painter.rect_filled(bx, 2.0, visuals.extreme_bg_color.gamma_multiply(0.7));
        let grid = visuals.weak_text_color().gamma_multiply(0.5);
        painter.rect_stroke(bx, 2.0, egui::Stroke::new(1.0_f32, visuals.weak_text_color()), egui::StrokeKind::Inside);
        if let Some((dx, dy)) = deflect {
            // ACTIVE → vectorscope: crosshair + live dot.
            painter.line_segment([egui::pos2(bx.center().x, bx.top()), egui::pos2(bx.center().x, bx.bottom())],
                egui::Stroke::new(0.5_f32, grid));
            painter.line_segment([egui::pos2(bx.left(), bx.center().y), egui::pos2(bx.right(), bx.center().y)],
                egui::Stroke::new(0.5_f32, grid));
            let p = egui::pos2(
                bx.center().x + dx.clamp(-1.0, 1.0) * 0.5 * bx.width(),
                bx.center().y - dy.clamp(-1.0, 1.0) * 0.5 * bx.height()); // +Y up
            painter.line_segment([bx.center(), p], egui::Stroke::new(1.5_f32, accent.gamma_multiply(0.6)));
            painter.circle_filled(p, 3.0, accent);
        } else {
            // IDLE → response curve over the 0..1 deflection magnitude.
            let pts = tz_zone_curve(zone_maps, field, idx);
            let to = |x: f32, y: f32| egui::pos2(
                bx.left() + x.clamp(0.0, 1.0) * bx.width(),
                bx.bottom() - y.clamp(0.0, 1.5) * bx.height());
            // Faint linear reference (identity).
            painter.line_segment([to(0.0, 0.0), to(1.0, 1.0)], egui::Stroke::new(0.5_f32, grid));
            for w in pts.windows(2) {
                painter.line_segment([to(w[0][0], w[0][1]), to(w[1][0], w[1][1])],
                    egui::Stroke::new(1.5_f32, accent));
            }
            for p in &pts {
                painter.circle_filled(to(p[0], p[1]), 2.0, accent);
            }
        }
        // Analog output icon in the scope's bottom-right corner (glows while it
        // drives — deflect present ⇒ a live hold-aware hit).
        if let Some(ap) = analog_pins.first() {
            let ic = (bx.width() * 0.42).clamp(12.0, 22.0);
            let pos = egui::pos2(bx.right() - ic - 1.0, bx.bottom() - ic - 1.0);
            icon(pos, ic, ap, deflect.is_some() || is_on(ap));
        }
        // Digital outputs (e.g. a touchpad-click button) share the zone: a small
        // row across the TOP, each lighting when its own trigger fires.
        if !digital_pins.is_empty() {
            let n = digital_pins.len();
            let ic = (zr.width() / (n as f32 + 0.5)).clamp(10.0, 18.0);
            let total_w = n as f32 * ic + (n as f32 - 1.0) * 2.0;
            let mut x = zr.center().x - total_w * 0.5;
            let y = zr.top() + 2.0;
            for p in &digital_pins {
                icon(egui::pos2(x, y), ic, p, is_on(p));
                x += ic + 2.0;
            }
        }
    } else {
        // Digital-only zone: icon(s) centred in a row, each lit by its own trigger.
        let n = digital_pins.len();
        let ic = (zr.height() * 0.46).clamp(14.0, 30.0).min(zr.width() / n.max(1) as f32 - 2.0).max(10.0);
        let total_w = n as f32 * ic + (n as f32 - 1.0) * 3.0;
        let mut x = zr.center().x - total_w * 0.5;
        for p in &digital_pins {
            let pos = egui::pos2(x, zr.center().y - ic * 0.5);
            // Fall back to the finger-active cue if the fine-grained set is absent.
            icon(pos, ic, p, is_on(p) || (active_set.is_empty() && deflect.is_some()));
            x += ic + 3.0;
        }
    }
}

/// Draw one field's pad into `rect`: background, zone cells + index labels, the
/// active-zone highlight, live finger dots, the frame, and draggable dividers
/// (line MOVING — never changes the zone count, so it's wiring-safe). Persists
/// any divider drag. Shared by the in-canvas body and the pinned widget;
/// `id_salt` keeps their interaction ids distinct.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tz_draw_field(
    node_id: NodeId,
    field: usize,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    painter: &egui::Painter,
    rect: egui::Rect,
    zone_live: &std::collections::HashMap<(usize, usize), (f32, f32, bool)>,
    visuals: &egui::Visuals,
    accent: egui::Color32,
    main_override: Option<egui::Color32>,
    // `Some(a)` = "touched zones only": non-active zones (plate + content) paint
    // at opacity `a`, active zones stay full. `None` = normal full render.
    inactive_alpha: Option<f32>,
    id_salt: &'static str,
    // The zones' output chips' dialect: the device they send to.
    skin: crate::canvas::remapper_icons::Skin,
) {
    use flexinput_core::touchzones as tz;
    let to_x = |u: f32| rect.left() + u * rect.width();
    let to_y = |u: f32| rect.top() + u * rect.height();

    // Dimmed painter clone for non-active zone content in "touched zones only"
    // mode (`multiply_opacity` fades fills/text/icons alike). `None` → the real
    // painter, so the normal path is byte-for-byte unchanged.
    let dim = inactive_alpha.map(|a| {
        let mut p = painter.clone();
        p.set_opacity(a);
        p
    });

    // Optional `main_color` theming (menu + Touch Zones): tints the plate
    // (additively) and the frame. Absent → the plain themed look, unchanged.
    // `main_override` (per-pin style) wins over the module's own param.
    let main_col = main_override.or_else(|| snarl.get_node(node_id)
        .filter(|n| n.params.contains_key("main_color"))
        .map(|n| crate::canvas::menu_body::pcolor(n, "main_color", crate::canvas::menu_body::MENU_MAIN_DEFAULT)));
    let plate = main_col
        .map(crate::canvas::menu_body::plate_fill)
        .unwrap_or(visuals.extreme_bg_color);
    let frame_col = main_col.unwrap_or(visuals.widgets.noninteractive.bg_stroke.color);

    // Whole-pad plate — but in "touched zones only" mode the plate is painted
    // PER ZONE inside the loop (active full, inactive dimmed) so the game shows
    // through the faded zones.
    if dim.is_none() {
        painter.rect_filled(rect, 4.0, plate);
    }

    // In mapping mode each zone shows its mapping OUTPUT (icon, or a live mini
    // vectorscope for analog) instead of the bare index. Ports mode keeps the
    // numbers (the ports ARE the zones' identity there).
    let mapping = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str())) == Some("mapping");
    let zone_maps: Vec<Value> = if mapping {
        snarl.get_node(node_id)
            .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()).cloned())
            .unwrap_or_default()
    } else { Vec::new() };
    // Per-zone icon/name overrides (`zone_meta`) — shared by Virtual Menu AND
    // Touch Zones now, so a TZ zone can wear a chosen icon like a menu zone.
    let zone_meta = snarl.get_node(node_id)
        .map(crate::canvas::menu_body::menu_zone_meta)
        .unwrap_or_default();
    let ctx = ui.ctx().clone();

    // Zone rects come from the BSP tree in BOTH modes (partial per-zone dividers).
    // A pure-grid ports node migrates losslessly (leaf id == old row-major index),
    // so `col_edges`/`row_edges` are now only the migration seed. `idx` is the tree
    // leaf id, which is also the card `z` and the typed zone-port id.
    let tree = tz_field_tree(snarl, node_id, field);
    let zones: Vec<(usize, [f32; 4])> = tree.zones()
        .into_iter().map(|(id, r)| (id as usize, r)).collect();
    for &(idx, [x0, y0, x1, y1]) in &zones {
        let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
        let live = zone_live.get(&(field, idx)).copied();
        let active = live.map(|z| z.2).unwrap_or(false);
        // "Touched zones only": non-active zones (plate + content) render through
        // the dimmed painter; the touched zone stays full.
        let zp: &egui::Painter = match (&dim, active) { (Some(d), false) => d, _ => painter };
        // Per-zone plate (only in dim mode — the normal path painted it whole).
        if dim.is_some() {
            zp.rect_filled(zr.shrink(0.5), 3.0, plate);
        }
        if active {
            painter.rect_filled(zr.shrink(1.0), 0.0, accent.gamma_multiply(0.35));
        }
        if mapping {
            // Adaptive-centre deflection published by tz_live_hits (relative or
            // absolute per the zone's setting) → the analog vectorscope, so it
            // matches the engine's stick value. +Y up (flip the unit-space +Y-down
            // value). Keyed by the START zone, so the scope stays on the zone the
            // finger began in even if it drifts to a neighbour.
            let deflect = ctx.data(|d| d.get_temp::<(u64, std::collections::HashMap<(usize, usize), (f32, f32)>)>(
                    egui::Id::new(("tz_live_defl", node_id.0))))
                .and_then(|(_, mp)| mp.get(&(field, idx)).copied())
                .map(|(dx, dy)| (dx, -dy));
            tz_paint_zone_mapping(zp, &ctx, node_id, zr, field, idx, &zone_maps, skin, deflect, accent, visuals, &zone_meta);
        } else {
            zp.text(zr.center(), egui::Align2::CENTER_CENTER, format!("{idx}"),
                crate::settings::graph_font(12.0), visuals.weak_text_color());
        }
    }
    // Gamepad-nav focused-zone highlight (accent overlay), drawn over the zone
    // content. Gated via the viewport-agnostic nav pass so it shows in the config
    // overlay; the focused DIVIDER (if any) is highlighted separately below.
    let nav_zone: Option<(u64, u64, u64)> =
        ctx.data(|d| d.get_temp(egui::Id::new(("gp_nav_tz_zone", node_id.0))));
    if let Some((zpass, zfield, zid)) = nav_zone {
        if zfield == field as u64 && zid != u64::MAX && crate::widgets::nav_pass_matches(&ctx, zpass) {
            if let Some(&(_, [x0, y0, x1, y1])) = zones.iter().find(|(id, _)| *id as u64 == zid) {
                let zr = egui::Rect::from_min_max(
                    egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
                let accent = crate::widgets::NavHighlightStyle::of(&ctx).accent;
                painter.rect_filled(zr.shrink(1.0), 2.0, accent.gamma_multiply(0.22));
                painter.rect_stroke(zr.shrink(1.0), 2.0,
                    egui::Stroke::new(2.5_f32, accent), egui::StrokeKind::Inside);
            }
        }
    }
    for (&(f, idx), &(lx, ly, act)) in zone_live {
        if f != field || !act { continue; }
        if let Some(&(_, [x0, y0, x1, y1])) = zones.iter().find(|(zid, _)| *zid == idx) {
            painter.circle_filled(
                egui::pos2(to_x(x0 + lx * (x1 - x0)), to_y(y0 + ly * (y1 - y0))),
                5.0, egui::Color32::from_rgb(90, 200, 255));
        }
    }
    painter.rect_stroke(rect, 4.0,
        egui::Stroke::new(1.0_f32, frame_col), egui::StrokeKind::Inside);

    // Gamepad-nav focus: the driver publishes (pass, field, axis, line, grabbed)
    // keyed by this node id when line-editing this pad in Easy mode. Highlight
    // the focused divider (accent, or green while grabbed). Keyed by node id, so
    // the in-canvas body (different node-id space) never false-matches.
    let nav_tz: Option<(u64, u64, u64, u64, bool)> =
        ui.ctx().data(|d| d.get_temp(egui::Id::new(("gp_nav_tz", node_id.0))));
    // Gate the field-focus highlight against the viewport-agnostic nav pass so it
    // shows in the config overlay's own viewport too (see `crate::widgets::nav_pass`).
    let cur_pass = crate::widgets::nav_pass(ui.ctx());
    let nav_focus = move |axis: u64, line: usize| -> Option<bool> {
        match nav_tz {
            Some((pass, f, a, l, grabbed))
                if cur_pass.saturating_sub(pass) <= 2
                    && f == field as u64 && a == axis && l == line as u64 => Some(grabbed),
            _ => None,
        }
    };
    let grabbed_col = crate::widgets::NavHighlightStyle::of(ui.ctx()).grabbed;
    let nav_stroke = |grabbed: bool| -> (f32, egui::Color32) {
        if grabbed { (3.0, grabbed_col) } else { (3.0, accent) }
    };
    // Per-divider global-space hit-rects, published for the gamepad RS-cursor
    // hover-select in `nav_drive_touch_zones`. (axis: 0=col/1=row, index, rect).
    let to_global = ui.ctx().layer_transform_to_global(ui.layer_id())
        .unwrap_or(egui::emath::TSTransform::IDENTITY);
    let mut nav_line_rects: Vec<(u8, u32, egui::Rect)> = Vec::new();
    // Zone-centroid + border nav targets (global space) for the gamepad spatial
    // walk: kind 0 = zone (a = zone id), 1 = border (a = axis, b = per-axis line),
    // 2 = seam (radial only). Stamped with the viewport-agnostic nav pass so the
    // ROOT nav driver matches them even when this field renders in the config
    // overlay's own viewport.
    let mut nav_targets: Vec<(u8, u32, u32, egui::Pos2)> = zones.iter()
        .map(|&(id, [x0, y0, x1, y1])| (0u8, id as u32, 0u32,
            to_global * egui::pos2(to_x((x0 + x1) * 0.5), to_y((y0 + y1) * 0.5))))
        .collect();

    // ── Partial dividers from the tree (both modes): drag to move,
    // right-click to remove/merge. Ports migrates from the grid losslessly.
    {
        let mut edited: Option<tz::ZoneNode> = None;
        let mut want_remove: Option<Vec<u8>> = None;
        // Per-axis divider index (V's and H's counted separately) so the gamepad
        // focus highlight + hit-rects line up with the nav driver's (axis, line)
        // model, which walks `dividers()` per axis.
        let (mut vcount, mut hcount) = (0u32, 0u32);
        for (di, div) in tree.dividers().iter().enumerate() {
            // The "−" removal button (from tz_tree_line_overlay) sits at the
            // divider midpoint; carve that band out of the drag handle so the
            // button always wins the pointer there and the drag is grabbable
            // anywhere else along the line.
            let mid = (div.span_lo + div.span_hi) * 0.5;
            let btn = 11.0; // half-band excluded around the midpoint button (px)
            let (p0, p1, hitr, segs, axis_v) = match div.axis {
                tz::Axis::V => {
                    let x = to_x(div.pos);
                    let (lo, hi, cy) = (to_y(div.span_lo), to_y(div.span_hi), to_y(mid));
                    let full = egui::Rect::from_min_max(egui::pos2(x - 4.0, lo), egui::pos2(x + 4.0, hi));
                    let mut segs = Vec::new();
                    if cy - btn > lo + 2.0 { segs.push(egui::Rect::from_min_max(egui::pos2(x - 4.0, lo), egui::pos2(x + 4.0, cy - btn))); }
                    if hi > cy + btn + 2.0 { segs.push(egui::Rect::from_min_max(egui::pos2(x - 4.0, cy + btn), egui::pos2(x + 4.0, hi))); }
                    (egui::pos2(x, lo), egui::pos2(x, hi), full, segs, true)
                }
                tz::Axis::H => {
                    let y = to_y(div.pos);
                    let (lo, hi, cx) = (to_x(div.span_lo), to_x(div.span_hi), to_x(mid));
                    let full = egui::Rect::from_min_max(egui::pos2(lo, y - 4.0), egui::pos2(hi, y + 4.0));
                    let mut segs = Vec::new();
                    if cx - btn > lo + 2.0 { segs.push(egui::Rect::from_min_max(egui::pos2(lo, y - 4.0), egui::pos2(cx - btn, y + 4.0))); }
                    if hi > cx + btn + 2.0 { segs.push(egui::Rect::from_min_max(egui::pos2(cx + btn, y - 4.0), egui::pos2(hi, y + 4.0))); }
                    (egui::pos2(lo, y), egui::pos2(hi, y), full, segs, false)
                }
            };
            let axis_idx = if axis_v { let i = vcount; vcount += 1; i }
                           else       { let i = hcount; hcount += 1; i };
            let ghit = to_global * hitr;
            nav_line_rects.push((if axis_v { 0 } else { 1 }, axis_idx, ghit));
            nav_targets.push((1, if axis_v { 0 } else { 1 }, axis_idx, ghit.center()));
            // Union the (up to two) segments flanking the button into one response.
            let r = segs.iter().enumerate().fold(None::<egui::Response>, |acc, (si, seg)| {
                let resp = ui.interact(*seg, ui.id().with((node_id, id_salt, "tzdiv", field, di, si)),
                    egui::Sense::click_and_drag());
                Some(match acc { Some(a) => a | resp, None => resp })
            });
            let Some(r) = r else {
                painter.line_segment([p0, p1], egui::Stroke::new(1.0_f32, visuals.weak_text_color()));
                continue;
            };
            let hot = r.hovered() || r.dragged();
            if hot {
                r.clone().on_hover_cursor(if axis_v { egui::CursorIcon::ResizeHorizontal }
                    else { egui::CursorIcon::ResizeVertical })
                    .on_hover_text("Drag to move · right-click to remove (merge)");
            }
            if r.dragged() {
                if let Some(p) = r.interact_pointer_pos() {
                    let want = if axis_v { (p.x - rect.left()) / rect.width() }
                               else { (p.y - rect.top()) / rect.height() };
                    let (lo, hi) = (div.lo + 0.03, div.hi - 0.03);
                    let t = if lo <= hi { want.clamp(lo, hi) } else { (div.lo + div.hi) * 0.5 };
                    let mut nt = tree.clone();
                    if nt.set_divider_t(&div.path, t) { edited = Some(nt); }
                }
            }
            if r.double_clicked() {
                // Recentre between the divider's IMMEDIATE neighbours (not the
                // midpoint of its parent span, which overshoots and squashes the
                // next zone in a 3+-zone tree).
                let target = tree.centered_divider_pos(&div.path)
                    .unwrap_or((div.lo + div.hi) * 0.5);
                let mut nt = tree.clone();
                if nt.set_divider_t(&div.path, target) { edited = Some(nt); }
            }
            if r.secondary_clicked() { want_remove = Some(div.path.clone()); }
            let (w, c) = if let Some(grabbed) = nav_focus(if axis_v { 0 } else { 1 }, axis_idx as usize) {
                nav_stroke(grabbed)
            } else if hot { (2.0, accent) } else { (1.0, visuals.weak_text_color()) };
            painter.line_segment([p0, p1], egui::Stroke::new(w, c));
        }
        if let Some(t) = edited { tz_set_field_tree(snarl, node_id, field, &t); }
        if let Some(path) = want_remove { tz_request_or_apply_merge(snarl, node_id, field, &tree, &path); }

        let pass_nr = ui.ctx().cumulative_pass_nr();
        let nav_pass_now = crate::widgets::nav_pass(ui.ctx());
        ui.ctx().data_mut(|d| {
            d.insert_temp(egui::Id::new(("gp_nav_tz_lines", node_id.0, field)),
                (pass_nr, nav_line_rects));
            d.insert_temp(egui::Id::new(("gp_nav_tz_targets", node_id.0, field)),
                (nav_pass_now, nav_targets));
        });
    }
}

/// Pinned-widget renderer (Easy-mode sub-patch layout). Ports mode shows the
/// pad(s) with live dots and MOVE-only dividers — no add/remove (that would
/// require rewiring / could break bindings), no resize grip (the pin frame
/// resizes it), no mode toggle. Scales the single/split layout into `container`.
pub(crate) fn render_touch_zones_pinned(
    inner_id: NodeId,
    ui: &mut egui::Ui,
    inner_snarl: &mut Snarl<NodeData>,
    container: egui::Vec2,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    style: Option<&crate::canvas::node::MenuStyleOverride>,
    edit_mode: bool,
) {
    use crate::canvas::node::ZoneVisibility;
    let visuals = ui.visuals().clone();
    let out_skin = remapper_out_skin(inner_snarl, inner_id, automap_parent);
    // Colour resolution: per-pin override falls back FIELD-BY-FIELD to the
    // module's own colour params; both absent = the plain themed look.
    let node_main = inner_snarl.get_node(inner_id)
        .filter(|n| n.params.contains_key("main_color"))
        .map(|n| crate::canvas::menu_body::pcolor_bytes(
            n, "main_color", crate::canvas::menu_body::MENU_MAIN_DEFAULT));
    let node_hi = inner_snarl.get_node(inner_id)
        .filter(|n| n.params.contains_key("highlight_color"))
        .map(|n| crate::canvas::menu_body::pcolor_bytes(
            n, "highlight_color", crate::canvas::menu_body::MENU_HIGHLIGHT_DEFAULT));
    let main_b = style.and_then(|s| s.main).or(node_main);
    let hi_b = style.and_then(|s| s.hi).or(node_hi);
    // Highlight colour (opaque, for editor affordances) when themed, else
    // theme selection.
    let accent = hi_b
        .map(|h| crate::canvas::menu_body::ZoneColors::build(
            main_b.unwrap_or(crate::canvas::menu_body::MENU_MAIN_DEFAULT), h).accent)
        .unwrap_or(visuals.selection.bg_fill);
    // Plate/frame colour override for the grid painter (`None` = the field
    // painter's own param read — which matches when no pin override is set).
    let main_c32 = main_b
        .map(|c| egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
    // Visibility gating applies to LIVE views only — the layout editor always
    // paints the pad so it can be seen, selected, and styled.
    let vis = if edit_mode { ZoneVisibility::Always }
              else { style.map(|s| s.visibility).unwrap_or_default() };
    let split = inner_snarl.get_node(inner_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    let mapping = inner_snarl.get_node(inner_id)
        .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str())) == Some("mapping");

    // Radial Virtual Menu: its zone tree is a synthetic 1×N strip, so the grid
    // painter below would show a flat row of columns. Paint the sector ring
    // instead — same shared geometry as the node body and the menu overlay,
    // with hover from the node's own eval mirror.
    let radial_menu = inner_snarl.get_node(inner_id)
        .map(|n| n.module_id == "module.menu"
            && n.params.get("menu_radial").and_then(|v| v.as_bool()).unwrap_or(false))
        .unwrap_or(false);
    if radial_menu {
        let (rect, resp) = ui.allocate_exact_size(container, egui::Sense::click_and_drag());
        let zones = tz_field_tree(inner_snarl, inner_id, 0).zones();
        let (deadzone, origin, sel_zone, zone_maps) = inner_snarl.get_node(inner_id)
            .map(|n| (
                n.params.get("pointer_deadzone").and_then(|v| v.as_f64()).unwrap_or(0.25) as f32,
                n.params.get("menu_radial_origin").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                n.params.get("sel_zone").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
                n.params.get("zone_maps").and_then(|v| v.as_array()).cloned().unwrap_or_default(),
            ))
            .unwrap_or((0.25, 0.0, 0, Vec::new()));
        let (menu_live, zone_meta, ptr) = inner_snarl.get_node(inner_id)
            .map(|n| (
                crate::canvas::menu_body::menu_zone_live(n),
                crate::canvas::menu_body::menu_zone_meta(n),
                crate::canvas::menu_body::menu_pointer(n),
            ))
            .unwrap_or_else(|| (Default::default(), Default::default(), None));
        // Per-pin override colours over the module's own (both default-filled —
        // a menu is always themed).
        let colors = crate::canvas::menu_body::ZoneColors::build(
            main_b.unwrap_or(crate::canvas::menu_body::MENU_MAIN_DEFAULT),
            hi_b.unwrap_or(crate::canvas::menu_body::MENU_HIGHLIGHT_DEFAULT));
        let hover = menu_live.iter()
            .find(|(_, (_, _, act))| *act)
            .map(|((_, z), _)| *z as i32)
            .unwrap_or(-1);
        // Visibility gating: for a radial menu "touch active" = open + hovering
        // a zone (the eval mirror), so both non-Always modes hide the ring
        // until the menu is actually in use. The rect stays allocated so the
        // pin's geometry is stable.
        if !matches!(vis, ZoneVisibility::Always) && hover < 0 {
            return;
        }
        let picked = crate::canvas::menu_body::paint_radial_ring(
            ui, rect, &zones, deadzone, origin, hover,
            if mapping { Some(sel_zone) } else { None },
            &zone_maps, &zone_meta, colors, resp.interact_pointer_pos(), ptr,
        );
        // Full mouse border editor (drag dividers, rotate the origin seam,
        // recenter, ± add/remove) + the gamepad-nav focus highlight — shared with
        // the node body so the pinned & config-overlay radial field edits
        // identically. Previously this field only click-selected a zone with the
        // mouse (no divider move / seam rotate over the game).
        let suppress = crate::canvas::menu_body::radial_border_editor(
            ui, inner_id, inner_snarl, rect, deadzone, origin, &resp, accent, &visuals);
        if mapping && resp.clicked() && !suppress {
            if let Some(z) = picked {
                if tz_pick_kind(inner_snarl, inner_id).is_some() {
                    // A radial ring is one field, and selecting a zone here writes
                    // `sel_field` 0 — the pick's destination is on it too.
                    tz_apply_pick(inner_snarl, inner_id, 0, z);
                } else if let Some(node) = inner_snarl.get_node_mut(inner_id) {
                    node.params.insert("sel_field".to_string(), Value::from(0u64));
                    node.params.insert("sel_zone".to_string(), Value::from(z as u64));
                }
            }
        }
        return;
    }

    // Mapping mode has no zone output ports, so dots come from the resolved
    // device's live touch (same as the module body).
    let zone_live = if mapping {
        tz_live_hits(inner_snarl, inner_id, live_signals, automap_parent, ui.ctx())
    } else {
        inner_snarl.get_node(inner_id).map(tz_zone_live).unwrap_or_default()
    };

    // OnTouch / TouchedZones with nothing active: keep the pin's footprint
    // (stable layout, resizable frame) but paint nothing at all.
    if !matches!(vis, ZoneVisibility::Always) && !zone_live.values().any(|v| v.2) {
        ui.allocate_exact_size(container, egui::Sense::hover());
        return;
    }

    // Live-touch tab-follow (mapping mode, no capture in flight): touching a
    // zone selects it, mirroring the module body, so the pinned cards widget
    // filters to the zone under the finger.
    if mapping {
        // Suppress the follow ONLY while a gesture is being demonstrated
        // ("learning") — that swipe can cross zones and must not hijack the tab.
        // Once "captured", output is picked via buttons, so browsing/re-selecting
        // is safe (the trigger is zone-independent, so it just re-targets the
        // pending mapping to the touched zone).
        let follow_ok = inner_snarl.get_node(inner_id)
            .and_then(|n| n.params.get("_tz_phase").and_then(|v| v.as_str()))
            .unwrap_or("idle") != "learning";
        if follow_ok {
            let last: Option<(u64, usize, usize)> = ui.ctx()
                .data(|d| d.get_temp(egui::Id::new(("tz_last_origin", inner_id.0))));
            let cur_pass = ui.ctx().cumulative_pass_nr();
            if tz_pick_kind(inner_snarl, inner_id).is_some() {
                // Pick mode: a FRESH finger tap applies the pick to the touched zone.
                if let Some((p, f, z)) = last {
                    if cur_pass.saturating_sub(p) <= 1 { tz_apply_pick(inner_snarl, inner_id, f, z); }
                }
            } else {
                // Select the LAST touched-down zone. A FRESH touchdown wins outright
                // (a quick tap whose finger already lifted still selects — the
                // pass-stamp says it just happened), else fall back to its zone while
                // active → keep the current selection while active → the LOWEST active
                // zone (never `HashMap::iter` unordered, which flickers between two
                // fingers' zones).
                let sel = tz_read_selection(inner_snarl, inner_id);
                let fresh = last.filter(|(p, _, _)| cur_pass.saturating_sub(*p) <= 2)
                    .map(|(_, f, z)| (f, z));
                let follow = fresh
                    .or_else(|| last.map(|(_, f, z)| (f, z))
                        .filter(|fz| zone_live.get(fz).map(|v| v.2).unwrap_or(false)))
                    .or_else(|| zone_live.get(&sel).filter(|v| v.2).map(|_| sel))
                    .or_else(|| zone_live.iter().filter(|(_, v)| v.2).map(|(k, _)| *k).min());
                if let Some((f, z)) = follow {
                    if sel != (f, z) {
                        if let Some(node) = inner_snarl.get_node_mut(inner_id) {
                            node.params.insert("sel_field".to_string(), Value::from(f as u64));
                            node.params.insert("sel_zone".to_string(), Value::from(z as u64));
                        }
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
    }

    let (rect, _) = ui.allocate_exact_size(container, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let (sel_field, sel_zone) = tz_read_selection(inner_snarl, inner_id);

    // "Touched zones only" renders the full pad EXACTLY like "show on touch",
    // but fades every non-active zone (plate + icon/label) to 20% so the
    // touched zone stands out — all visuals stay in place, structure (frame,
    // dividers) is untouched. (Radial menus were handled above.)
    let inactive_alpha = matches!(vis, ZoneVisibility::TouchedZones).then_some(0.2_f32);

    let draw = |field: usize, r: egui::Rect, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>| {
        let to_x = |u: f32| r.left() + u * r.width();
        let to_y = |u: f32| r.top() + u * r.height();
        // Click a zone → select it (registered BEFORE the dividers so those thin
        // drag handles stay on top and win clicks). Both modes use the tree now,
        // so zone select + per-zone divide work in ports mode too.
        let mtree = Some(tz_field_tree(snarl, inner_id, field));
        if let Some(tree) = &mtree {
            let mut clicked: Option<usize> = None;
            for (id, [x0, y0, x1, y1]) in tree.zones() {
                let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
                let zresp = ui.interact(zr, ui.id().with((inner_id, "pin_tzselect", field, id)), egui::Sense::click());
                if zresp.hovered() { zresp.clone().on_hover_cursor(egui::CursorIcon::PointingHand); }
                if zresp.clicked() { clicked = Some(id as usize); }
            }
            if let Some(idx) = clicked {
                if tz_pick_kind(snarl, inner_id).is_some() {
                    tz_apply_pick(snarl, inner_id, field, idx);
                } else if let Some(node) = snarl.get_node_mut(inner_id) {
                    node.params.insert("sel_field".to_string(), Value::from(field as u64));
                    node.params.insert("sel_zone".to_string(), Value::from(idx as u64));
                }
            }
        }
        tz_draw_field(inner_id, field, ui, snarl, &painter, r, &zone_live, &visuals, accent, main_c32, inactive_alpha, "pin", out_skin);
        if mapping { tz_pick_banner(inner_id, ui, snarl, &painter, r, accent); }
        // Selected-zone outline on top of the pad fill.
        if let Some(tree) = &mtree {
            if sel_field == field {
                if let Some([x0, y0, x1, y1]) = tree.zone_rect(sel_zone as u32) {
                    let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
                    painter.rect_stroke(zr.shrink(1.5), 2.0, egui::Stroke::new(2.0_f32, accent), egui::StrokeKind::Inside);
                }
            }
        }
        // Hover-revealed +/- handles: per-zone tree split/merge in BOTH modes
        // (ports used to be full-cut grid only).
        tz_tree_line_overlay(inner_id, field, ui, snarl, &painter, r, accent, &visuals);
    };

    if split {
        let gap = 12.0;
        let fw = ((rect.width() - gap) * 0.5).max(20.0);
        let a = egui::Rect::from_min_size(rect.min, egui::vec2(fw, rect.height()));
        let b = egui::Rect::from_min_size(egui::pos2(rect.min.x + fw + gap, rect.min.y), egui::vec2(fw, rect.height()));
        draw(0, a, ui, inner_snarl);
        draw(1, b, ui, inner_snarl);
    } else {
        draw(0, rect, ui, inner_snarl);
    }

    // Virtual Menu pinned in grid mode: zone-name labels over the field (the
    // TZ field painter predates `zone_meta`; the radial shape returned above
    // and paints labels inside the ring painter). Menus are always single
    // field.
    if inner_snarl.get_node(inner_id).map(|n| n.module_id == "module.menu").unwrap_or(false) {
        let metas = inner_snarl.get_node(inner_id)
            .map(crate::canvas::menu_body::menu_zone_meta).unwrap_or_default();
        if !metas.is_empty() {
            // Dim non-active labels in "touched zones only" mode, matching the
            // field painter's per-zone fade.
            let dim = inactive_alpha.map(|a| { let mut p = painter.clone(); p.set_opacity(a); p });
            for (zid, [x0, _y0, x1, y1]) in tz_field_tree(inner_snarl, inner_id, 0).zones() {
                let Some(m) = metas.get(&zid) else { continue };
                if m.label.is_empty() { continue; }
                let active = zone_live.get(&(0usize, zid as usize)).map(|z| z.2).unwrap_or(false);
                let lp: &egui::Painter = match (&dim, active) { (Some(d), false) => d, _ => &painter };
                let cx = rect.left() + (x0 + x1) * 0.5 * rect.width();
                let by = rect.top() + y1 * rect.height();
                let (f, txt) = crate::canvas::menu_body::fit_zone_label(
                    lp, &m.label, 11.0, (x1 - x0) * rect.width() - 6.0);
                lp.text(egui::pos2(cx, by - 3.0), egui::Align2::CENTER_BOTTOM, txt,
                    f, crate::settings::tinted_gray(210));
            }
        }
    }

    // Mapping mode: the merge-confirm popup (raised by a "−" removal that would
    // drop mapped zones).
    if mapping {
        tz_render_merge_popup(ui, inner_snarl, inner_id);
    }
}

/// Rebuild the Touch Zones node's dynamic output ports so they match the current
/// per-field grids (rows × cols) plus a click port per field. Idempotent — bails
/// when already in sync, so it's safe to call every frame. Slot 0 (the AutoMap
/// passthrough) is always kept; changing a grid drops existing zone-port wiring
/// for now (zone indices reshuffle row-major).
pub(crate) fn regenerate_touch_zone_ports(node_id: NodeId, snarl: &mut Snarl<NodeData>) {
    let Some((want_ids, want)) = touch_zone_port_plan(node_id, snarl) else { return };
    let Some(node) = snarl.get_node(node_id) else { return };
    let cur_ids: Vec<String> = node.params.get("output_pin_ids").and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    if cur_ids == want_ids {
        return;
    }

    let old_len = snarl.get_node(node_id).map_or(0, |n| n.outputs.len());
    for i in 1..old_len {
        snarl.drop_outputs(OutPinId { node: node_id, output: i });
    }
    if let Some(node) = snarl.get_node_mut(node_id) {
        node.outputs.truncate(1); // keep AutoMap passthrough at slot 0
        for (label, ty) in &want {
            node.outputs.push(PinDescriptor::new(label.clone(), *ty));
        }
        node.params.insert(
            "output_pin_ids".to_string(),
            Value::Array(want_ids.into_iter().map(Value::String).collect()),
        );
    }
}

/// The ports a Touch Zones node should have: their ids, slot 0's AutoMap
/// passthrough first, and the (label, type) of each after it. `None` for no node.
fn touch_zone_port_plan(node_id: NodeId, snarl: &Snarl<NodeData>) -> Option<(Vec<String>, Vec<(String, SignalType)>)> {
    use flexinput_core::touchzones as tz;

    // Build desired (id, label, type) triples from field_mode + per-field grids.
    let node = snarl.get_node(node_id)?;
    // A Press port per field once a pad that reports its press has been seen.
    let press = node.params.get("pad_press").and_then(|v| v.as_bool()).unwrap_or(false);
    let split = node.params.get("field_mode").and_then(|v| v.as_str()) == Some("split");
    let single = !split;
    let n_fields = if split { 2 } else { 1 };
    let mut want_ids: Vec<String> = vec![tz::PASS_PIN_ID.to_string()];
    let mut want: Vec<(String, SignalType)> = Vec::new(); // for outputs[1..]
    // Mapping mode injects per-zone behaviours straight onto the AutoMap bus
    // (Remapper-style), so the node exposes ONLY the AutoMap passthrough — no
    // typed zone ports. Ports mode builds the per-zone X/Y/Active + Click ports.
    let mapping = node.params.get("zone_mode").and_then(|v| v.as_str()) == Some("mapping");
    if !mapping {
    for field in 0..n_fields {
        // Zones from the BSP tree (leaf id, traversal order). A pure grid migrates
        // to leaf ids == row-major indices in row-major order, so an un-edited
        // patch produces byte-identical pin ids + order; a per-zone split adds a
        // fresh leaf id at its spatial position.
        for (id, _rect) in tz_field_tree(snarl, node_id, field).zones() {
            let idx = id as usize;
            for comp in [tz::ZoneComp::X, tz::ZoneComp::Y, tz::ZoneComp::Active] {
                want_ids.push(tz::zone_pin_id(field, idx, comp));
                let ty = if matches!(comp, tz::ZoneComp::Active) { SignalType::Bool } else { SignalType::Float };
                want.push((tz::zone_pin_label(field, idx, comp, single), ty));
            }
        }
        want_ids.push(tz::click_pin_id(field));
        want.push((tz::click_pin_label(field, single), SignalType::Bool));
        if press {
            want_ids.push(tz::press_pin_id(field));
            want.push((tz::press_pin_label(field, single), SignalType::Float));
        }
    }
    }
    Some((want_ids, want))
}

/// Regenerate a Touch Zones / Virtual Menu node's typed zone ports (ports mode)
/// while PRESERVING downstream wiring by stable pin id. Tree edits keep existing
/// leaf ids, so a surviving zone's port reconnects to the same remotes; a split's
/// new leaf gets empty ports and a merged leaf's wiring drops. It's a no-op (no
/// rebuild, no reconnect) when the port set is unchanged, so it's safe to call
/// after ANY tree write — including a plain divider drag — and in mapping mode
/// (which has no typed zone ports). Dispatches to the module's own tree-based
/// builder (`regenerate_touch_zone_ports` / `regenerate_menu_ports`).
pub(crate) fn tz_regen_ports_preserving(node_id: NodeId, snarl: &mut Snarl<NodeData>) {
    let read_ids = |snarl: &Snarl<NodeData>| -> Vec<String> {
        snarl.get_node(node_id)
            .and_then(|n| n.params.get("output_pin_ids").and_then(|v| v.as_array()))
            .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default()
    };
    let ids_before = read_ids(snarl);
    let is_menu = snarl.get_node(node_id).map(|n| n.module_id == "module.menu").unwrap_or(false);
    // Nothing to do, as on most frames: no snapshot to take.
    if !is_menu && touch_zone_port_plan(node_id, snarl).is_some_and(|(ids, _)| ids == ids_before) {
        return;
    }
    let mut snapshot: std::collections::HashMap<String, Vec<egui_snarl::InPinId>> =
        std::collections::HashMap::new();
    for (i, id) in ids_before.iter().enumerate() {
        let remotes = snarl.out_pin(OutPinId { node: node_id, output: i }).remotes.clone();
        if !remotes.is_empty() { snapshot.insert(id.clone(), remotes); }
    }
    if is_menu {
        crate::canvas::menu_body::regenerate_menu_ports(node_id, snarl);
    } else {
        regenerate_touch_zone_ports(node_id, snarl);
    }
    let ids_after = read_ids(snarl);
    // Unchanged port set → the builder returned early without dropping anything,
    // so existing wiring is intact and nothing needs reconnecting.
    if ids_before == ids_after { return; }
    for (i, id) in ids_after.iter().enumerate() {
        if let Some(remotes) = snapshot.get(id) {
            let out = OutPinId { node: node_id, output: i };
            for &rem in remotes { snarl.connect(out, rem); }
        }
    }
}

/// Small painted +/- button overlaid on the field. Returns true when clicked.
pub(crate) fn tz_mini_button(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    id: egui::Id,
    center: egui::Pos2,
    glyph: &str,
    accent: egui::Color32,
    visuals: &egui::Visuals,
) -> bool {
    let hit = egui::Rect::from_center_size(center, egui::vec2(16.0, 16.0));
    let resp = ui.interact(hit, id, egui::Sense::click());
    let hot = resp.hovered();
    painter.circle_filled(center, 7.5, if hot { accent } else { visuals.widgets.inactive.bg_fill });
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        glyph,
        crate::settings::ui_font(12.0),
        if hot { egui::Color32::WHITE } else { visuals.text_color() },
    );
    resp.clicked()
}

/// Whether the node's pad reports its press (`pad_press`): noted the first time
/// it does, and kept from then on, so a pad unplugged takes neither its Press
/// ports and their wires nor its cards' press settings with it.
fn tz_note_pad_press(
    snarl: &mut Snarl<NodeData>,
    node_id: NodeId,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) -> bool {
    let noted = snarl.get_node(node_id)
        .and_then(|n| n.params.get("pad_press").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    if noted {
        return true;
    }
    let has = remapper_upstream_device_id(snarl, node_id, 0, automap_parent).is_some_and(|dev| {
        live_signals.contains_key(&(dev, flexinput_core::automap::TOUCH_PRESSURE_PINS[0].to_string()))
    });
    if has {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("pad_press".to_string(), Value::Bool(true));
        }
    }
    has
}

/// The node body: the field is what the module's corner grip sizes (`kit::Surface`) - the
/// frame it was dragged to, less the rows around the field. It had a grip of its own in its
/// corner and a size of its own in the patch.
/// The narrowest the body's rows read at: the widest of their groups.
const TZ_ROWS_MIN_W: f32 = 260.0;

pub(crate) fn show_touch_zones_body(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    body_w: f32,
    body_h: f32,
) {
    let mut surface = super::kit::Surface::begin(ui, node_id, body_w, body_h, egui::vec2(200.0, 120.0));
    surface.need(TZ_ROWS_MIN_W * super::simple_bodies::control_width_factor());
    touch_zones_body(node_id, ui, snarl, live_signals, automap_parent, surface.size);
    surface.end(ui);
}

fn touch_zones_body(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    field: egui::Vec2,
) {
    // The zones' output chips are drawn as the device they send to.
    let out_skin = remapper_out_skin(snarl, node_id, automap_parent);
    // Lazy default init: single-field 2×2 grid, ports mode.
    if let Some(node) = snarl.get_node_mut(node_id) {
        if !node.params.contains_key("col_edges") {
            node.params.insert("zone_mode".to_string(), Value::String("ports".to_string()));
            node.params.insert("field_mode".to_string(), Value::String("single".to_string()));
            node.params.insert("col_edges".to_string(), Value::Array(vec![Value::from(0.5)]));
            node.params.insert("row_edges".to_string(), Value::Array(vec![Value::from(0.5)]));
        }
    }

    tz_note_pad_press(snarl, node_id, live_signals, automap_parent);
    // Keep dynamic ports in sync with the grids (no-op when unchanged), each
    // port's wires kept by its id.
    tz_regen_ports_preserving(node_id, snarl);

    let visuals = ui.visuals().clone();
    // Highlight colour: the `highlight_color` swatch (opaque, for editor
    // affordances) when set, else the theme selection colour (preserves
    // existing patches — real Touch Zones nodes carry no colour params).
    let accent = snarl.get_node(node_id)
        .filter(|n| n.params.contains_key("highlight_color"))
        .map(|n| crate::canvas::menu_body::ZoneColors::read(n).accent)
        .unwrap_or(visuals.selection.bg_fill);
    let mapping = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str())) == Some("mapping");

    // Live per-(field,zone) finger state for dots + active highlight. Ports mode
    // reconstructs from the node's OWN zone outputs (works for network/collector
    // touch). Mapping mode has no zone ports, so it reads the resolved upstream
    // device's touch pins directly (local device; network-forwarded touch in
    // mapping mode shows no dot — a known gap).
    let zone_live = if mapping {
        tz_live_hits(snarl, node_id, live_signals, automap_parent, ui.ctx())
    } else {
        snarl.get_node(node_id).map(tz_zone_live).unwrap_or_default()
    };

    // Live-touch tab selection: touching a zone selects it so its cards show.
    // Suppressed while a Learn capture is in flight — the tab must stay on the
    // zone the Learn started on, and the gesture may be demonstrated ANYWHERE on
    // the pad without hijacking the selection.
    // Suppress the follow ONLY during a gesture demo ("learning") — see the pinned
    // widget's copy for the rationale. "captured" browses freely (trigger is
    // zone-independent, so re-selecting just re-targets the pending mapping).
    let follow_ok = snarl.get_node(node_id)
        .and_then(|n| n.params.get("_tz_phase").and_then(|v| v.as_str())).unwrap_or("idle") != "learning";
    if mapping && follow_ok {
        let last: Option<(u64, usize, usize)> = ui.ctx()
            .data(|d| d.get_temp(egui::Id::new(("tz_last_origin", node_id.0))));
        let cur_pass = ui.ctx().cumulative_pass_nr();
        if tz_pick_kind(snarl, node_id).is_some() {
            if let Some((p, f, z)) = last {
                if cur_pass.saturating_sub(p) <= 1 { tz_apply_pick(snarl, node_id, f, z); }
            }
        } else {
            // Select the LAST touched-down zone. A FRESH touchdown wins outright —
            // even a quick tap whose finger has already lifted by the time we read
            // (the pass-stamp says it just happened), which the "still-active" check
            // below would otherwise miss. For a held/sliding finger the origin goes
            // stale, so we fall back to: its zone while still active → keep the
            // current selection while active → the LOWEST active zone (never
            // `HashMap::iter` unordered, which flickers between two fingers' zones).
            let sel = tz_read_selection(snarl, node_id);
            let fresh = last.filter(|(p, _, _)| cur_pass.saturating_sub(*p) <= 2)
                .map(|(_, f, z)| (f, z));
            let follow = fresh
                .or_else(|| last.map(|(_, f, z)| (f, z))
                    .filter(|fz| zone_live.get(fz).map(|v| v.2).unwrap_or(false)))
                .or_else(|| zone_live.get(&sel).filter(|v| v.2).map(|_| sel))
                .or_else(|| zone_live.iter().filter(|(_, v)| v.2).map(|(k, _)| *k).min());
            if let Some((f, z)) = follow {
                if sel != (f, z) {
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        node.params.insert("sel_field".to_string(), Value::from(f as u64));
                        node.params.insert("sel_zone".to_string(), Value::from(z as u64));
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    // Wide enough, the zone's name and icon and its cards go in a column of their own beside
    // the settings and the field, as tall as they are (mapping mode: ports mode has no cards).
    let rows_min = TZ_ROWS_MIN_W * super::simple_bodies::control_width_factor();
    let wide = if mapping {
        super::kit::beside(
            snarl, node_id, field.x.max(rows_min), rows_min,
            crate::canvas::area_body::CARDS_MIN_W, crate::canvas::area_body::CARDS_FRAC,
            crate::canvas::area_body::CARDS_FRAC_DEFAULT,
        )
    } else {
        None
    };
    if let Some(b) = wide {
        super::kit::show_beside(
            ui,
            snarl,
            node_id,
            b,
            "Drag to share the width between the zones and their mappings. Double-click to reset.",
            |ui, snarl| {
                tz_settings_and_field(node_id, ui, snarl, egui::vec2(b.left_w, field.y), b.left_w, &zone_live, &visuals, accent, out_skin);
            },
            |ui, snarl, h| {
                let top = ui.cursor().top();
                tz_zone_icon_row(node_id, ui, snarl, b.right_w);
                ui.add_space(6.0);
                let used = ui.cursor().top() - top;
                tz_cards_window(node_id, ui, snarl, b.right_w, live_signals, automap_parent, Some((h - used).max(0.0)));
            },
        );
        return;
    }

    ui.vertical(|ui| {
        let rows_w = field.x.max(rows_min);
        let mapping = tz_settings_and_field(node_id, ui, snarl, field, rows_w, &zone_live, &visuals, accent, out_skin);
        // ── Mapping mode: per-zone icon/name override + zone-tab card list ──
        if mapping {
            tz_zone_icon_row(node_id, ui, snarl, rows_w);
            ui.add_space(6.0);
            tz_cards_window(node_id, ui, snarl, rows_w, live_signals, automap_parent, None);
        }
    });
}

/// The Touch Zones body's settings - mode, the second pad, the colours: a band of pills, as
/// the other modules' bodies have their settings - and its field or two, `field` big, the
/// band `rows_w` wide. Returns whether it's in mapping mode, as the settings left it.
#[allow(clippy::too_many_arguments)]
fn tz_settings_and_field(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    field: egui::Vec2,
    rows_w: f32,
    zone_live: &std::collections::HashMap<(usize, usize), (f32, f32, bool)>,
    visuals: &egui::Visuals,
    accent: egui::Color32,
    out_skin: crate::canvas::remapper_icons::Skin,
) -> bool {
    let zone_live = zone_live.clone();
    let split = snarl.get_node(node_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    let mapping = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str())) == Some("mapping");
    let visuals = visuals.clone();
    {
        use super::curve_rows::{pill_bands, segmented, word_toggle, word_w};
        const SWATCHES_W: f32 = 76.0;
        let cells = pill_bands(ui, rows_w, &[150.0, word_w(ui, "split pads"), SWATCHES_W]);
        // Ports ⇄ Mapping. Ports = typed per-zone outputs. Mapping = inject per-zone
        // behaviours onto the AutoMap bus (Remapper-style).
        const MODE_TIP: &str = "Ports: typed X / Y / Active outputs per zone. Mapping: each zone mapped to gamepad / key / stick inputs on the AutoMap bus.";
        if let Some(want_mapping) = segmented(ui, cells[0], &mapping, &[(false, "ports", MODE_TIP), (true, "mapping", MODE_TIP)], ("tz_mode_seg", node_id.0)) {
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("zone_mode".to_string(),
                    Value::String(if want_mapping { "mapping" } else { "ports" }.to_string()));
            }
            regenerate_touch_zone_ports(node_id, snarl);
        }
        let mut split_v = split;
        if word_toggle(ui, cells[1], &mut split_v, "split pads",
            "Track touch 1 and touch 2 on separate fields, each with its own click (e.g. Steam Controller).", ("tz_split", node_id.0))
        {
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("field_mode".to_string(),
                    Value::String(if split_v { "split" } else { "single" }.to_string()));
                // Initialise the second field's grid on first enable.
                if split_v && !node.params.contains_key("col_edges1") {
                    tz_write_field_edges(node, 1, "col_edges", &[0.5]);
                    tz_write_field_edges(node, 1, "row_edges", &[0.5]);
                }
                // Un-splitting leaves the engine reading every touch on field 0, so a
                // mapping left on field 1 would be waiting for a finger that never
                // reports: it comes home to field 0, keeping its zone.
                if !split_v {
                    if let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) {
                        for c in cards.iter_mut() {
                            if let Some(o) = c.as_object_mut() { o.insert("f".into(), Value::from(0u64)); }
                        }
                    }
                }
            }
            regenerate_touch_zone_ports(node_id, snarl);
        }
        let mut swatches = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(cells[2])
                .layout(egui::Layout::left_to_right(egui::Align::Center))
                .id_salt(("tz_colours", node_id.0)),
        );
        crate::canvas::menu_body::show_zone_color_row(node_id, &mut swatches, snarl);
    }
    ui.add_space(4.0);

    // Re-read mode flags AFTER the toggles (regen already ran) so the rest of
    // this frame renders consistently in the new mode — never a mixed frame
    // where the field/cards run with stale `mapping` while the ports/params
    // already flipped.
    let split = snarl.get_node(node_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    let single = !split;
    let mapping = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_mode").and_then(|v| v.as_str())) == Some("mapping");

    // Two pads share the surface's width, with the gap between them.
    const PAD_GAP: f32 = 16.0;
    let two = tz_n_fields(snarl, node_id) == 2;
    let field_w = if two { ((field.x - PAD_GAP) * 0.5).max(100.0) } else { field.x };
    let field_h = field.y;
    // Field area(s); the union is registered as the pinnable "field" element.
    let field_area = if two {
        // Split: two pads side by side with a gap. Only the RIGHT pad shows the
        // resize grip; it writes the shared size so both resize symmetrically.
        ui.horizontal_top(|ui| {
            let a = ui.vertical(|ui| {
                render_touch_field(node_id, 0, single, false, mapping, ui, snarl, &zone_live, &visuals, accent, field_w, field_h, out_skin)
            }).inner;
            ui.add_space(PAD_GAP - ui.spacing().item_spacing.x);
            let b = ui.vertical(|ui| {
                render_touch_field(node_id, 1, single, false, mapping, ui, snarl, &zone_live, &visuals, accent, field_w, field_h, out_skin)
            }).inner;
            a.union(b)
        }).inner
    } else {
        render_touch_field(node_id, 0, single, false, mapping, ui, snarl, &zone_live, &visuals, accent, field_w, field_h, out_skin)
    };

    // Pinnable to a sub-patch/Easy-mode layout (ports mode = move-only field).
    register_exposable_element(ui, node_id, "field", field_area);
    super::simple_bodies::trace_rect(ui, node_id, "tz_field", field_area);

    // Confirm popup for a divider removal that would drop mapped zones.
    if mapping { tz_render_merge_popup(ui, snarl, node_id); }

    mapping
}

/// The zones' cards: the zone tabs and Learn row stay put, the cards scroll in a window under
/// them (`card_window`), as a Remapper's do. `w` wide; `fixed_h` tall beside the field, else
/// as tall as its own bar was dragged.
#[allow(clippy::too_many_arguments)]
fn tz_cards_window(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    w: f32,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
    fixed_h: Option<f32>,
) {
    let band = super::curve_rows::band_h(ui);
    let cards_area = super::pinned::card_window(
        ui, snarl, node_id, "tz_cards", w, "cards_h", band,
        live_signals, &crate::app::PanicShortcut::default(), automap_parent,
        |id, _ins, ui, sn, sigs, _panic, am| {
            let visuals = ui.visuals().clone();
            let accent = visuals.selection.bg_fill;
            ui.vertical(|ui| {
                render_touch_zone_cards(id, ui, sn, &visuals, accent, sigs, am);
            });
        },
        super::pinned::tz_cards_hash_map,
        super::pinned::tz_cards_hash_draft,
        fixed_h,
    );
    register_exposable_element(ui, node_id, "cards", cards_area);
    super::simple_bodies::trace_rect(ui, node_id, "tz_cards", cards_area);
}

/// Per-zone icon + name override row for the Touch Zones and Virtual Menu bodies — reuses the SAME
/// `zone_meta` storage + shared picker Virtual Menu zones use, so a TZ zone can
/// wear a chosen icon (set / Gamepad-input glyph / custom SVG) + name instead of
/// its raw mapping-output icons. Bound to the current `sel_zone`.
pub(crate) fn tz_zone_icon_row(node_id: NodeId, ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, w: f32) {
    use crate::canvas::menu_body::{icon_picker_button, menu_zone_meta, write_zone_meta_entry, ZoneMeta};
    let (sel_f, sel) = tz_read_selection(snarl, node_id);
    let ids = tz_field_tree(snarl, node_id, sel_f).ids();
    let max_id = ids.iter().copied().max().unwrap_or(0);
    let zone = if ids.contains(&(sel as u32)) { sel as u32 } else { ids.first().copied().unwrap_or(0) };
    let meta = snarl.get_node(node_id)
        .map(|n| menu_zone_meta(n).get(&zone).cloned().unwrap_or_default())
        .unwrap_or_default();
    let overridden = !meta.icon.is_empty() || !meta.svg.is_empty() || !meta.label.is_empty();
    const GAP: f32 = super::kit::GAP;
    const ICON_W: f32 = 40.0;
    const X_W: f32 = 24.0;
    let mut mins = vec![90.0, ICON_W + GAP + 150.0];
    if overridden {
        mins[1] += GAP + X_W;
    }
    let cells = super::curve_rows::pill_bands(ui, w, &mins);
    let mut z_edit = zone as f64;
    if super::curve_rows::count_pill(ui, node_id, "tz_zone_pick", cells[0], "zone", &mut z_edit, &format!("{zone}"),
        0.0..=max_id as f64, 0.05, "Which zone the icon / name override applies to. Clicking a zone in the field selects it too.", None)
    {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("sel_field".into(), serde_json::json!(sel_f as u64));
            node.params.insert("sel_zone".into(), serde_json::json!(z_edit as u64));
        }
    }
    let r = cells[1];
    let icon = egui::Rect::from_min_size(r.min, egui::vec2(ICON_W, r.height()));
    {
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(icon)
                .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight))
                .id_salt(("tz_zone_icon_cell", node_id.0, zone)),
        );
        c.spacing_mut().interact_size.y = icon.height();
        if let Some((k, s)) = icon_picker_button(&mut c, egui::Id::new((node_id, "tz_zone_icon", zone)), &meta.icon, &meta.svg) {
            if let Some(node) = snarl.get_node_mut(node_id) {
                write_zone_meta_entry(node, zone, &ZoneMeta { icon: k, svg: s, label: meta.label.clone() });
            }
        }
    }
    let name_right = if overridden { r.right() - X_W - GAP } else { r.right() };
    let name = egui::Rect::from_min_max(egui::pos2(icon.right() + GAP, r.top()), egui::pos2(name_right, r.bottom()));
    let mut label_edit = meta.label.clone();
    if ui
        .put(name, egui::TextEdit::singleline(&mut label_edit).hint_text("name").id_salt((node_id, "tz_zone_name", zone)))
        .on_hover_text("This zone's name, drawn on it alongside its icon. The icon beside it overrides the zone's shown icon with one picked icon (the shared set, a Gamepad-input glyph, or a custom SVG embedded into the patch).")
        .changed()
    {
        if let Some(node) = snarl.get_node_mut(node_id) {
            write_zone_meta_entry(node, zone, &ZoneMeta {
                icon: meta.icon.clone(), svg: meta.svg.clone(), label: label_edit });
        }
    }
    if overridden {
        let x = egui::Rect::from_min_max(egui::pos2(r.right() - X_W, r.top()), r.max);
        if ui.put(x, egui::Button::new(super::simple_bodies::control_text("✕")))
            .on_hover_text("Remove this zone's icon + name override")
            .clicked()
        {
            if let Some(node) = snarl.get_node_mut(node_id) {
                write_zone_meta_entry(node, zone, &ZoneMeta::default());
            }
        }
    }
}

/// Render one touch field (in-canvas / advanced editing): the pad with draggable
/// dividers + live dots, the relative line +/- overlay, and (when `show_resize`)
/// the corner resize grip. Returns the field's rect (so the caller can register
/// the pinnable "field" element over the union of pads).
#[allow(clippy::too_many_arguments)]
/// Read the currently-selected (field, zone) for mapping mode (defaults 0,0).
pub(crate) fn tz_read_selection(snarl: &Snarl<NodeData>, node_id: NodeId) -> (usize, usize) {
    snarl.get_node(node_id).map(|n| (
        n.params.get("sel_field").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
        n.params.get("sel_zone").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
    )).unwrap_or((0, 0))
}

/// Mapping-mode card list for the selected zone (the zone is the filter "tab").
/// Cards live in `params["zone_maps"]` as Remapper-style objects tagged with
/// `f`/`z`; each renders through the SHARED [`remapper_mapping_card_pixel`] so the
/// look, press modes (tap/double/short/long/hold/analog), turbo, and delete match
/// the Remapper / Map Action / Lean cards. Trigger + target editing is supplied
/// here (the card's chords are paint-only), since the trigger is the zone gesture
/// rather than a captured device input.
/// Commit a captured Touch Zones mapping into `zone_maps` and reset the Learn
/// state. Shared by the mouse "＋ Add" button and the gamepad `_tz_commit_add`
/// path. Analog outputs (mouse / stick) default to "analog" press mode.
pub(crate) fn tz_commit_card(snarl: &mut Snarl<NodeData>, node_id: NodeId,
    f: usize, z: usize, trigger: &str, draft_out: &[String])
{
    let is_analog = tz_out_pin_is_analog;
    // An Area Mapper card is never in Analog mode: its cell's share drives
    // analog outputs.
    let area = snarl.get_node(node_id).is_some_and(|n| n.module_id == "module.area_mapper");
    let mode = if !area && draft_out.iter().any(|p| is_analog(p)) { "analog" } else { "down" };
    if let Some(node) = snarl.get_node_mut(node_id) {
        let mut m = serde_json::Map::new();
        m.insert("f".into(), Value::from(f as u64));
        m.insert("z".into(), Value::from(z as u64));
        m.insert("in".into(), Value::Array(vec![Value::from(trigger)]));
        m.insert("out".into(), Value::Array(draft_out.iter().map(|s| Value::from(s.as_str())).collect()));
        m.insert("mode".into(), Value::from(mode));
        // The output's timing, picked with Choose, goes onto the card.
        take_draft_timing(node, "_tz_draft_out", draft_out, &mut m);
        let mut cards = node.params.get("zone_maps").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        cards.push(Value::Object(m));
        node.params.insert("zone_maps".into(), Value::Array(cards));
        node.params.insert("_tz_phase".into(), Value::from("idle"));
        for k in ["_tz_trig", "_tz_draft_out", "_tz_draft_out_gap", "_tz_draft_out_dur", "_tz_gp_arm", "_tz_gp_base", "_tz_gp_seen"] { node.params.remove(k); }
    }
}

/// The scratch a demonstrated gesture keeps while it's being made (`tz_learn_capture`).
const TZ_CAPTURE_SCRATCH: [&str; 7] =
    ["_tz_cap_active", "_tz_cap_sx", "_tz_cap_sy", "_tz_cap_click", "_tz_cap_moved", "_tz_cap_dir", "_tz_cap_field"];

/// A zone's draft output, its timing, and the output capture's own scratch, emptied.
fn tz_drop_draft_out(node: &mut NodeData) {
    for k in ["_tz_draft_out", "_tz_draft_out_gap", "_tz_draft_out_dur", "_tz_gp_base", "_tz_gp_seen"] {
        node.params.remove(k);
    }
}

/// Is the zone's Learn listening right now — for a gesture, or for the output's press?
/// Its button is a Stop then.
pub(crate) fn tz_learn_listening(node: &NodeData) -> bool {
    match node.params.get("_tz_phase").and_then(|v| v.as_str()).unwrap_or("idle") {
        "learning" => true,
        "captured" => node.params.get("_tz_gp_arm").and_then(|v| v.as_bool()).unwrap_or(false),
        _ => false,
    }
}

/// A zone's Learn pressed, by what its draft has: on Touch Zones, listen for a gesture
/// — or, with one, for the output's press; on a Virtual Menu or Area Mapper zone, whose
/// trigger is the zone (`implicit`, the trigger a new card takes), for the output's press
/// at once. While either listens it's a Stop: the gesture's back to none, the output's
/// capture disarmed with what it caught kept. Shared by the button and the pad.
pub(crate) fn tz_learn_pressed(node: &mut NodeData, implicit: Option<&str>) {
    let phase = node.params.get("_tz_phase").and_then(|v| v.as_str()).unwrap_or("idle").to_string();
    let armed = tz_learn_listening(node) && phase == "captured";
    match (phase.as_str(), implicit) {
        ("learning", _) => {
            node.params.insert("_tz_phase".into(), Value::from("idle"));
        }
        ("captured", _) if armed => {
            node.params.insert("_tz_gp_arm".into(), Value::from(false));
            node.params.remove("_tz_gp_base");
            node.params.remove("_tz_gp_seen");
        }
        ("captured", _) => {
            node.params.insert("_tz_gp_arm".into(), Value::from(true));
            node.params.remove("_tz_gp_base");
            node.params.remove("_tz_gp_seen");
        }
        (_, Some(trig)) => {
            node.params.insert("_tz_phase".into(), Value::from("captured"));
            node.params.insert("_tz_trig".into(), Value::from(trig));
            node.params.insert("_tz_gp_arm".into(), Value::from(true));
            tz_drop_draft_out(node);
        }
        (_, None) => {
            node.params.insert("_tz_phase".into(), Value::from("learning"));
            node.params.remove("_tz_trig");
            for k in TZ_CAPTURE_SCRATCH { node.params.remove(k); }
        }
    }
}

/// A zone's Clear: the draft dropped — its gesture and its output — and nothing left
/// listening, back to Learn. An Area Mapper cell keeps the trigger picked beside the
/// buttons, which isn't the draft's but the next card's.
pub(crate) fn tz_clear_draft(node: &mut NodeData) {
    node.params.insert("_tz_phase".into(), Value::from("idle"));
    node.params.remove("_tz_gp_arm");
    tz_drop_draft_out(node);
    for k in TZ_CAPTURE_SCRATCH { node.params.remove(k); }
    let area_trig = node.params.get("_tz_trig").and_then(|v| v.as_str()).is_some_and(|t| t.starts_with("area_"));
    if !area_trig {
        node.params.remove("_tz_trig");
    }
}

/// The draft phase of a Touch Zones zone whose Choose is open with no gesture picked yet:
/// a draft under way (Clear clears it, the picker stays up), not one finished, which
/// leaves "captured" for "idle" and closes the picker. Done takes it back to "idle".
pub(crate) const TZ_CHOOSING: &str = "choosing";

/// Before a zone's Choose opens: nothing left listening — the picker has the pad now —
/// and a Virtual Menu or Area Mapper zone bound to its trigger (`implicit`), as its Learn
/// binds it. A Touch Zones zone with no gesture yet is choosing one ([`TZ_CHOOSING`]).
pub(crate) fn tz_choose_prepare(node: &mut NodeData, implicit: Option<&str>) {
    node.params.insert("_tz_gp_arm".into(), Value::from(false));
    node.params.remove("_tz_gp_base");
    node.params.remove("_tz_gp_seen");
    let phase = node.params.get("_tz_phase").and_then(|v| v.as_str()).unwrap_or("idle").to_string();
    match implicit {
        Some(trig) if phase != "captured" => {
            node.params.insert("_tz_phase".into(), Value::from("captured"));
            node.params.insert("_tz_trig".into(), Value::from(trig));
            tz_drop_draft_out(node);
        }
        None if phase != "captured" => {
            node.params.insert("_tz_phase".into(), Value::from(TZ_CHOOSING));
        }
        _ => {}
    }
}

/// Whether a zone's draft has its gesture (Touch Zones) or trigger, so its Choose opens
/// on the output and its Learn learns that.
pub(crate) fn tz_draft_has_trigger(node: &NodeData) -> bool {
    node.params.get("_tz_phase").and_then(|v| v.as_str()) == Some("captured")
        && node.params.get("_tz_trig").and_then(|v| v.as_str()).is_some_and(|t| !t.is_empty())
}

/// The Area Mapper card trigger dropdown: In / Enter / Leave. Returns the new
/// token when the user picks a different one.
fn area_trigger_picker(ui: &mut egui::Ui, salt: impl std::hash::Hash, current: &str) -> (Option<&'static str>, egui::Rect) {
    const TRIGGERS: [(&str, &str, &str); 3] = [
        ("area_in", "While inside", "Held while the point is in this cell (a key in a fading cell follows its gradient border's settings)."),
        ("area_enter", "On enter", "A pulse as the point crosses into this cell, for the card's window."),
        ("area_leave", "On leave", "A pulse as the point leaves this cell (or the finger lifts), for the card's window."),
    ];
    let label = TRIGGERS.iter().find(|t| t.0 == current).map(|t| t.1).unwrap_or("While inside");
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(("area_trig", egui::Id::new(salt)))
        .selected_text(super::simple_bodies::combo_text(ui, label, 96.0))
        .width(96.0)
        .show_ui(ui, |ui| {
            for (tok, name, tip) in TRIGGERS {
                if ui.selectable_label(tok == current, name).on_hover_text(tip).clicked() && tok != current {
                    picked = Some(tok);
                }
            }
        })
        .response
        .on_hover_text("When this mapping fires: while the point is inside the cell, as it enters, or as it leaves.");
    (picked, r.rect)
}

/// A Touch Zones or Menu zone's border haptic, `w` wide: the switch and its strength,
/// "all zones", then a tone band of pitch, length and softness. (The Area Mapper sets
/// its cells' haptics on its own rows.) The bands keep their room, greyed while the zone
/// has no haptic: a row that grows when a switch turns on moves a pinned module's shape,
/// which is what a pill of it then runs off.
fn tz_zone_haptic_rows(ui: &mut egui::Ui, snarl: &mut Snarl<NodeData>, node_id: NodeId, sel_f: usize, sel_z: usize, w: f32) {
    use crate::canvas::viewer::kit::GAP;
    use super::curve_rows::{pill_bands, real_pill, word_toggle, word_w};
    let current = tz_zone_haptic(snarl, node_id, sel_f, sel_z);
    let mut on = current.is_some();
    let mut pct = current.map_or(1.0, |h| h.strength) * 100.0;
    let tone = current.and_then(|h| h.tone);
    let mut tone_on = tone.is_some();
    let (default_hz, default_ms) = (flexinput_core::automap::PAD_CLICK_HZ, flexinput_core::automap::PAD_CLICK_MS);
    let mut t = tone.unwrap_or(CellTone { hz: default_hz, ms: default_ms, soft: 0.0 });
    let mut hchanged = false;
    let all;
    let cells = pill_bands(ui, w, &[word_w(ui, "haptic") + GAP + 110.0, word_w(ui, "all zones")]);
    {
        let r = cells[0];
        let tog = egui::Rect::from_min_size(r.min, egui::vec2(word_w(ui, "haptic"), r.height()));
        hchanged |= word_toggle(ui, tog, &mut on, "haptic", TZ_ZONE_HAPTIC_TIP, ("tz_haptic", node_id.0));
        let pill = egui::Rect::from_min_max(egui::pos2(tog.right() + GAP, r.top()), r.max);
        let shown = format!("{pct:.0}%");
        hchanged |= real_pill(ui, node_id, "tz_haptic_pct", pill, "strength", &mut pct, &shown, 5.0..=100.0, 0.5,
            "How strong the haptic is.", 100.0);
        all = ui.put(cells[1], egui::Button::new("all zones"))
            .on_hover_text("Give every zone on this pad this zone's haptic setting.").clicked();
    }
    {
        let cells = pill_bands(ui, w, &[word_w(ui, "tone"), 100.0, 90.0, 90.0]);
        hchanged |= ui.add_enabled_ui(on, |ui| word_toggle(ui, cells[0], &mut tone_on, "tone",
            "Give this zone's click its own pitch, length and softness. Off, it plays the pad's plain click. A pad without these actuators gets its short rumble either way.",
            ("tz_tone", node_id.0))).inner;
        ui.add_enabled_ui(on && tone_on, |ui| {
            let shown = format!("{:.0} Hz", t.hz);
            hchanged |= real_pill(ui, node_id, "tz_tone_hz", cells[1], "pitch", &mut t.hz, &shown, 60.0..=600.0, 1.0,
                "The click's pitch. Lower feels like a thud, higher like a tick.", default_hz);
            let shown = format!("{:.0} ms", t.ms);
            hchanged |= real_pill(ui, node_id, "tz_tone_ms", cells[2], "length", &mut t.ms, &shown, 4.0..=80.0, 0.2,
                "The click's length: short feels crisp, long feels more like a pulse.", default_ms);
            let mut soft = t.soft * 100.0;
            let shown = format!("{soft:.0}%");
            if real_pill(ui, node_id, "tz_tone_soft", cells[3], "soft|softness", &mut soft, &shown, 0.0..=100.0, 0.5,
                "Sharp to soft. At 0 the click starts and stops dead; higher, more of it fades in and out, until at 100% it swells and dies away.", 0.0)
            {
                t.soft = soft / 100.0;
                hchanged = true;
            }
        });
    }
    let haptic = on.then_some(CellHaptic { strength: pct / 100.0, tone: tone_on.then_some(t) });
    if hchanged {
        tz_set_zone_haptic(snarl, node_id, sel_f, sel_z, haptic);
    }
    if all {
        for z in tz_field_tree(snarl, node_id, sel_f).ids() {
            tz_set_zone_haptic(snarl, node_id, sel_f, z as usize, haptic);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_touch_zone_cards(
    node_id: NodeId,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    _visuals: &egui::Visuals,
    accent: egui::Color32,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    automap_parent: Option<&AutomapGlowParent<'_>>,
) {
    use flexinput_core::touchzones as tz;
    // Fixed mapping-card width — the header rows pin their right-aligned controls
    // to this, so the layout stays put when the touchpad widget is scaled up.
    const TZ_CARD_W: f32 = 358.0;
    // Virtual Menu variant: the zone IS the trigger (token "menu_sel" — fires
    // on menu selection), so there is no touch-gesture Learn phase. "Learn"
    // arms the gamepad DESTINATION capture directly and "Choose…" opens the
    // picker with this menu's own target pins disabled (no self-targeting).
    let menu_mode = snarl.get_node(node_id).map(|n| n.module_id == "module.menu").unwrap_or(false);
    // Area Mapper variant: like the menu, the cell is the trigger — picked
    // per card from In / Enter / Leave rather than demonstrated — and a cell's
    // analog shaping lives on its gradient borders, not on the cards.
    let area_mode = snarl.get_node(node_id).is_some_and(|n| n.module_id == "module.area_mapper");
    let implicit_trig = menu_mode || area_mode;
    let default_trig = if area_mode { "area_in" } else { "menu_sel" };
    let menu_excl: Option<String> = if menu_mode {
        snarl.get_node(node_id)
            .and_then(|n| n.params.get("menu_id").and_then(|v| v.as_str()))
            .map(|id| format!("menu:{id}"))
    } else {
        None
    };
    let (sel_f, sel_z) = tz_read_selection(snarl, node_id);
    let single = snarl.get_node(node_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) != Some("split");
    // A card's chips are its outputs (and implicit triggers): drawn as the
    // device they go to.
    let skin = remapper_out_skin(snarl, node_id, automap_parent);
    let dev = remapper_upstream_device_id(snarl, node_id, 0, automap_parent);
    // A zone's gestures happen on the pad the zone is cut from, so its trigger chip and
    // the picker's input board wear that pad's dialect — a Steam Controller's square
    // pads, not a DualSense's wide bar — while its outputs wear the device they go to,
    // as on the Remapper.
    let in_skin = dev.as_deref()
        .map(crate::canvas::remapper_icons::skin_from_device_id)
        .unwrap_or(skin);
    publish_picker_skins(ui.ctx(), automap_parent, node_id, (in_skin, skin));
    // Every device behind the input (all of a Combiner's ports), for the
    // gamepad-learn of an output; the touch gesture itself reads `dev`, the pad.
    let devs = remapper_upstream_device_ids(snarl, node_id, 0, automap_parent);

    let getp = |snarl: &Snarl<NodeData>, k: &str| -> Option<Value> {
        snarl.get_node(node_id).and_then(|n| n.params.get(k).cloned())
    };
    let phase = getp(snarl, "_tz_phase").and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "idle".into());

    // ── Learn state machine ───────────────────────────────────────────────
    // idle → Learn → (demonstrate on pad) → captured → Choose / gamepad → commit.
    // (Menu nodes never enter "learning" — their trigger is fixed.)
    if !implicit_trig && phase == "learning" {
        // Learn is armed on the selected zone and only asks what the finger does —
        // a touch, a click or a swipe — so the gesture can be made anywhere, on either
        // pad, and the card lands on the zone Learn was armed on (the tab-follow is
        // suppressed while "learning", so the selection stays there).
        if let Some(trig) = tz_learn_capture(snarl, node_id, live_signals, dev.as_deref()) {
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("_tz_trig".into(), Value::from(trig.as_str()));
                node.params.insert("_tz_phase".into(), Value::from("captured"));
            }
        }
    }
    // Gamepad-learn output: while armed, the pressed gamepad CHORD becomes the
    // draft output — accumulated while held and finalised on release, reusing the
    // Remapper's combo-capture shape so multi-button outputs work here too.
    if phase == "captured"
        && getp(snarl, "_tz_gp_arm").and_then(|v| v.as_bool()).unwrap_or(false)
    {
        // Suppress gamepad UI navigation while armed so the button the user
        // presses reaches THIS capture instead of driving the cursor/menus. Read
        // by `run_gamepad_nav` (goes inert while the hold is fresh).
        crate::widgets::hold_nav_for_capture(ui.ctx());
        ui.ctx().request_repaint();
        let mut pressed_now: Vec<String> = remapper_upstream_pressed_now(ui, live_signals, &devs);
        // A MIDI controller works as the output's teacher too: play the message
        // and the zone sends it. Every MIDI In in the patch is listened to.
        for port in midi_learn_ports(ui.ctx()) {
            for p in remapper_midi_pressed_now(ui, live_signals, &port) {
                if !pressed_now.contains(&p) { pressed_now.push(p); }
            }
        }
        // And the physical keyboard, as a Remapper's Learn hears it — a key is
        // as good an output as a pad button.
        let panic: crate::app::PanicShortcut = ui.ctx()
            .data(|d| d.get_temp(egui::Id::new(crate::app::PANIC_SHORTCUT_KEY)))
            .unwrap_or_default();
        for p in remapper_kbm_pressed_now(ui, &panic) {
            if !pressed_now.contains(&p) { pressed_now.push(p); }
        }
        // Baseline: the pins already held at the instant we armed (typically the
        // button the user pressed to arm — South/🎮). We latch it once, then only
        // accept a pin that is NOT in the baseline, i.e. a FRESH press. Without
        // this the still-held arming button gets captured as the output the same
        // frame ("it just binds North immediately").
        let base: Option<Vec<String>> = getp(snarl, "_tz_gp_base")
            .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()));
        let base = match base {
            Some(b) => {
                // Prune baseline pins that have since been RELEASED. Without this
                // the button used to ARM the capture stays excluded forever — a
                // problem unique to gamepad nav, where you press South to trigger
                // "Learn", so South is in the baseline and could never be bound as
                // the output. Once released it leaves the baseline, so pressing it
                // again is a fresh press and captures normally.
                let pruned: Vec<String> = b.iter().filter(|p| pressed_now.contains(*p)).cloned().collect();
                if pruned.len() != b.len() {
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        node.params.insert("_tz_gp_base".into(),
                            Value::Array(pruned.iter().map(|p| Value::from(p.as_str())).collect()));
                    }
                }
                pruned
            }
            None => {
                if let Some(node) = snarl.get_node_mut(node_id) {
                    node.params.insert("_tz_gp_base".into(),
                        Value::Array(pressed_now.iter().map(|p| Value::from(p.as_str())).collect()));
                }
                pressed_now.clone()
            }
        };
        // Fresh presses = held now but not part of the arming baseline. Accumulate
        // the peak chord (sticky) into the draft, then finalise when the whole
        // combo releases. `_tz_gp_seen` records that at least one fresh press has
        // landed this session, so a draft lingering from a prior pick can't latch
        // on the very first frame.
        let seen = getp(snarl, "_tz_gp_seen").and_then(|v| v.as_bool()).unwrap_or(false);
        let fresh: Vec<String> = pressed_now.iter().filter(|p| !base.contains(*p)).cloned().collect();
        if !fresh.is_empty() {
            // The first fresh press of the session replaces any prior draft —
            // or adds to it, once it has timing (a sequence being built);
            // further simultaneous presses extend the chord.
            let prior: Vec<String> = getp(snarl, "_tz_draft_out").and_then(|v| v.as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
                .unwrap_or_default();
            let prior = draft_timed_chord(snarl.get_node(node_id), "_tz_draft_out", &prior);
            let timed = prior.is_timed();
            let mut draft: Vec<String> = if seen { prior.pins.clone() } else { prior.learn_press(&fresh) };
            for p in &fresh { if !draft.contains(p) { draft.push(p.clone()); } }
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("_tz_draft_out".into(),
                    Value::Array(draft.iter().map(|p| Value::from(p.as_str())).collect()));
                node.params.insert("_tz_gp_seen".into(), Value::from(true));
                // A fresh capture replaced the draft, and its timing with it.
                if !seen && !timed {
                    clear_draft_timing(node, "_tz_draft_out");
                }
            }
        } else if seen {
            // Whole combo released → finalise the chord and disarm.
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("_tz_gp_arm".into(), Value::from(false));
                node.params.remove("_tz_gp_base");
                node.params.remove("_tz_gp_seen");
            }
        }
    }
    // Draft output chord accumulated by the picker / gamepad-learn. Unlike the
    // Remapper, we do NOT commit on the first pick — the user builds a chord in
    // the picker and presses "Add" (below) to commit, so multi-key outputs work
    // and the picker doesn't vanish mid-selection.
    let draft_out: Vec<String> = getp(snarl, "_tz_draft_out")
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .unwrap_or_default();
    let draft_chord = draft_timed_chord(snarl.get_node(node_id), "_tz_draft_out", &draft_out);
    let trigger = getp(snarl, "_tz_trig").and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
    let idle_trig: String = if area_mode && trigger.starts_with("area_") {
        trigger.clone()
    } else {
        default_trig.to_string()
    };

    // Gamepad "Add": the nav driver sets `_tz_commit_add` to commit the captured
    // mapping (same path as the ＋ Add button).
    if getp(snarl, "_tz_commit_add").and_then(|v| v.as_bool()).unwrap_or(false) {
        if let Some(node) = snarl.get_node_mut(node_id) { node.params.remove("_tz_commit_add"); }
        if phase == "captured" && !draft_out.is_empty() && !trigger.is_empty() {
            tz_commit_card(snarl, node_id, sel_f, sel_z, &trigger, &draft_out);
        }
    }

    // Whether ANY card (any zone) drives a relative-mouse output — gates the
    // node-global mouse-speed control so pure keyboard/stick maps stay uncluttered.
    let has_mouse_card = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
        .map(|cards| cards.iter().any(|c| c.get("out").and_then(|o| o.as_array())
            .map(|a| a.iter().any(|p| matches!(p.as_str(), Some("mouse") | Some("mouse_x") | Some("mouse_y"))))
            .unwrap_or(false)))
        .unwrap_or(false);
    // Whether ANY card drives an analog output (stick/mouse/scroll) — gates the
    // "Touchpad mode" dropdown (relative/absolute + touchpad apply to analog).
    let has_analog_card = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
        .map(|cards| cards.iter().any(|c| c.get("out").and_then(|o| o.as_array())
            .map(|a| a.iter().any(|p| p.as_str().map(tz_out_pin_is_analog).unwrap_or(false)))
            .unwrap_or(false)))
        .unwrap_or(false);
    // Current SELECTED-ZONE "Touchpad mode" (synced / percard / touchpad; default
    // synced). Stored per-zone on that zone's cards (like `adaptive`).
    let tp_mode: String = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
        .and_then(|cards| cards.iter()
            .filter(|c| c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == sel_f as u64
                     && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == sel_z as u64)
            .find_map(|c| c.get("tp_mode").and_then(|v| v.as_str()).map(String::from)))
        .unwrap_or_else(|| "synced".into());

    // The zone's haptic — its switch, strength and tone — over its mappings, as an Area
    // Mapper cell's sits over its own (that module draws its cells' on its own rows).
    if !area_mode {
        tz_zone_haptic_rows(ui, snarl, node_id, sel_f, sel_z, TZ_CARD_W);
    }
    // ── Header ────────────────────────────────────────────────────────────
    // Row 1: which zone + capture STATUS (listening / registered trigger →
    // picked output). Row 2 (below): the action BUTTONS + mouse multiplier.
    // Split so they stop competing for the pinned widget's limited width.
    let label = if area_mode { format!("Cell {sel_z}") }
                else if single { format!("Zone {sel_z}") }
                else { format!("{}{}", tz::field_letter(sel_f), sel_z) };
    // Rect of the Hold checkbox — published LAST in the action-rect list so
    // gamepad nav can focus + toggle it (see `nav_tz_action_items`).
    let mut hold_rect: Option<egui::Rect> = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{label} mappings")).strong().color(accent));
        // Hold-zone toggle: keep a gesture that STARTS in this zone bound to it
        // even if the finger slides into a neighbour (so the neighbour's mapping
        // doesn't also fire). Affects touch/click triggers — a touch-gesture
        // concept, so hidden on menu nodes (a menu pointer just highlights).
        if !implicit_trig {
            let mut hold = tz_zone_held(snarl, node_id, sel_f, sel_z);
            let cb = ui.add(egui::Button::selectable(hold, super::simple_bodies::control_text("hold")))
                .on_hover_text("Hold zone: a touch that starts in this zone stays bound to it for the whole gesture, even if the finger slides into another zone — so the other zone won't trigger. Gamepad: focus it and press South to toggle.");
            hold_rect = Some(cb.rect);
            if cb.clicked() {
                hold = !hold;
                tz_set_zone_held(snarl, node_id, sel_f, sel_z, hold);
            }
        }
        // Migrate: move THIS zone's mappings onto another zone you tap/click next.
        if tz_pick_kind(snarl, node_id).as_deref() == Some("migrate") {
            if ui.add(egui::Button::new(super::simple_bodies::control_text("✖ cancel move"))).clicked() { tz_cancel_pick(snarl, node_id); }
        } else if ui.add(egui::Button::new(super::simple_bodies::control_text("⇄ move…")))
            .on_hover_text("Move this zone's mappings to another zone — click/tap the destination next.")
            .clicked()
        {
            tz_start_migrate(snarl, node_id);
        }
        match phase.as_str() {
            "learning" => {
                ui.label(egui::RichText::new("· touch, click or swipe anywhere on the pad…")
                    .italics().color(accent));
            }
            TZ_CHOOSING => {
                ui.label(egui::RichText::new("· pick the gesture…").italics().weak());
            }
            "captured" => {
                ui.label(egui::RichText::new("·").weak());
                if menu_mode {
                    // The trigger is implicit (this zone's selection) — show
                    // where the output goes instead of a trigger chip.
                    ui.label(egui::RichText::new("on select →").weak());
                } else {
                    remapper_render_chip(ui, &trigger, in_skin);
                    ui.label(egui::RichText::new("→").weak());
                }
                if draft_out.is_empty() {
                    let hint = if getp(snarl, "_tz_gp_arm").and_then(|v| v.as_bool()).unwrap_or(false) {
                        "press a gamepad button or key…"
                    } else {
                        "(Learn or Choose… the output)"
                    };
                    ui.label(egui::RichText::new(hint).italics().weak());
                } else {
                    remapper_render_timed_chord(ui, &draft_chord, skin);
                }
            }
            _ => {}
        }
    });
    // Row 2: the action buttons, the Remapper's row: Learn — the gesture, then the
    // output, a Stop while it listens (a Menu or Area Mapper zone's trigger is the zone,
    // so its Learn learns the output) — Choose…, Clear while there's a draft, and Add.
    // Constrained to the mapping-card width (TZ_CARD_W) so the row doesn't drift as the
    // touchpad widget is scaled up. The rects go out in the SAME order as
    // `nav_tz_action_items`, so the gamepad-nav glow rings the focused button and
    // scroll-into-view lands on it: learn, assign (Choose…), clear while there's a
    // draft, add, then an Area Mapper's trigger.
    let mut act_rects: Vec<egui::Rect> = Vec::new();
    let mut mouse_rect: Option<egui::Rect> = None;
    let mut mode_rect: Option<egui::Rect> = None;
    let show_speed = has_mouse_card || (has_analog_card && tz_mode_follows_motion(&tp_mode));
    let implicit = implicit_trig.then_some(idle_trig.as_str());
    let has_trigger = snarl.get_node(node_id).is_some_and(tz_draft_has_trigger);
    let listening = snarl.get_node(node_id).is_some_and(tz_learn_listening);
    let has_draft = phase != "idle" || !draft_out.is_empty();
    let addable = phase == "captured" && !trigger.is_empty() && !draft_out.is_empty();
    let place = if area_mode { "cell" } else { "zone" };
    let (learn_label, learn_tip) = if listening && phase == "learning" {
        ("Stop", "Stop listening for the gesture.".to_string())
    } else if listening {
        ("Stop", "Stop listening for the output; what was pressed is kept.".to_string())
    } else if implicit_trig {
        ("Learn", format!("Learn this {place}'s output: press a gamepad button, a key or a MIDI control."))
    } else if has_trigger {
        ("Learn output", "Learn what the gesture sends: press a gamepad button, a key or a MIDI control.".to_string())
    } else {
        ("Learn gesture", "Learn what sets this zone off: touch, click or swipe anywhere on the pad, on either of a Steam Controller's pads. The mapping goes on this zone wherever the gesture was made.".to_string())
    };
    let learn_words: &[&str] = if implicit_trig { &["Learn", "Stop"] } else { &["Learn gesture", "Learn output", "Stop"] };
    let row_w = TZ_CARD_W - if area_mode { 104.0 } else { 0.0 };
    let (learn_w, bw, font) =
        super::remapper_bodies::learn_first_widths(ui, row_w, 3 + usize::from(has_draft), learn_words);
    let action = |label: &str, w: f32| super::remapper_bodies::action_button_font(label, w, font.clone());
    ui.allocate_ui_with_layout(
        egui::vec2(TZ_CARD_W, 26.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
        ui.spacing_mut().interact_size.y = 26.0;
        let b = ui.add(action(learn_label, learn_w)).on_hover_text(learn_tip);
        act_rects.push(b.rect);
        if b.clicked() {
            if let Some(node) = snarl.get_node_mut(node_id) {
                tz_learn_pressed(node, implicit);
            }
        }
        let choose_tip = if implicit_trig {
            format!("Choose this {place}'s output from a board: keys, the mouse, the pad, macros, layers or MIDI. Pick several for a chord, then Add.")
        } else {
            "Choose from a board: the gesture that sets this zone off (a touch, a click or a swipe), then what it sends: keys, the mouse, the pad, macros, layers or MIDI. West, or a click on the other side's name, switches between them.".to_string()
        };
        let b = ui.add(action("Choose…", bw)).on_hover_text(choose_tip);
        act_rects.push(b.rect);
        if b.clicked() {
            if let Some(node) = snarl.get_node_mut(node_id) {
                tz_choose_prepare(node, implicit);
            }
            request_special_picker(ui.ctx(), SpecialPickerRequest::zone_draft(
                node_id, subpatch_path(automap_parent), !implicit_trig, has_trigger, menu_excl.clone()));
        }
        if has_draft {
            let tip = if implicit_trig { "Start this mapping over: drop its output." } else { "Start this mapping over: drop its gesture and its output." };
            let b = ui.add(action("Clear", bw)).on_hover_text(tip);
            act_rects.push(b.rect);
            if b.clicked() {
                if let Some(node) = snarl.get_node_mut(node_id) {
                    tz_clear_draft(node);
                }
            }
        }
        let add = ui.add_enabled(addable, action("Add", bw));
        act_rects.push(add.rect);
        if add.on_hover_text(format!("Add this mapping to the {place}")).clicked() && addable {
            tz_commit_card(snarl, node_id, sel_f, sel_z, &trigger, &draft_out);
        }
        if area_mode {
            let (picked, r) = area_trigger_picker(ui, (node_id, "draft"), &idle_trig);
            act_rects.push(r);
            if let Some(t) = picked {
                if let Some(node) = snarl.get_node_mut(node_id) {
                    node.params.insert("_tz_trig".into(), Value::from(t));
                }
            }
        }
    });
    // Row 2b: the zone's analog controls, right-aligned on a row of their own under the
    // buttons, the card's width: the "Touchpad mode" dropdown (relative/absolute +
    // touchpad, shown for any analog card) and the mouse-speed multiplier (only when a
    // card drives the mouse). Both are gamepad targets; rects publish mode → mouse →
    // hold, matching nav_tz_action_items.
    if (has_analog_card || has_mouse_card) && !area_mode {
        ui.allocate_ui_with_layout(
            egui::vec2(TZ_CARD_W, 26.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
            ui.spacing_mut().interact_size.y = 26.0;
            // Mouse-speed sits rightmost (added first in a right-to-left row).
            // Shown for a mouse card, OR for a touchpad-mode stick zone — there the
            // multiplier scales the trackball deflection, so RS/LS can be amplified
            // too (the user's "mouse scale doesn't apply to RS" report). In non-
            // touchpad stick modes it wouldn't affect the stick, so it stays hidden.
            if show_speed {
                // Per-zone speed (stored on the selected zone's cards like
                // tp_mode/adaptive), migrating from the old node-global value.
                let mut spd = snarl.get_node(node_id)
                    .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()))
                    .and_then(|cards| cards.iter()
                        .filter(|c| c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == sel_f as u64
                                 && c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == sel_z as u64)
                        .find_map(|c| c.get("mouse_speed").and_then(|v| v.as_f64())))
                    .or_else(|| getp(snarl, "mouse_speed").and_then(|v| v.as_f64()))
                    .unwrap_or(1.0) as f32;
                let dv = ui.add(egui::DragValue::new(&mut spd).speed(0.02).range(0.1..=10.0).prefix("🖱 "))
                    .on_hover_text("This zone's speed multiplier (1.0 ≈ a firm gyro/right-stick flick at full zone deflection, or roughly a 1:1 touchpad sweep). Scales the relative-mouse velocity, and in Touchpad mode also the stick deflection (so RS/LS can be amplified). The sink's own mouse sensitivity still applies on top. Gamepad: focus it and change with the d-pad / left stick.");
                mouse_rect = Some(dv.rect);
                if dv.changed() {
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        if let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) {
                            for c in cards.iter_mut() {
                                let f = c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let z = c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                if f == sel_f && z == sel_z {
                                    if let Some(o) = c.as_object_mut() {
                                        o.insert("mouse_speed".into(), Value::from(spd as f64));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // "Touchpad mode": how analog deflection is derived. A ComboBox for
            // mouse; gamepad cycles it in place with LT/RT (see nav). The
            // relative/absolute VALUE lives per-card (below); this picks whether
            // the top card drives all (Synced), each card is independent
            // (Per-card), or the pointer tracks finger motion (Touchpad).
            if has_analog_card {
                let label = match tp_mode.as_str() {
                    "percard" => "⌖ Per-card",
                    "touchpad" => "⌖ Touchpad",
                    "trackball" => "⌖ Trackball",
                    _ => "⌖ Synced",
                };
                let mut chosen: Option<&str> = None;
                let cb = egui::ComboBox::from_id_salt(("tz_tp_mode", node_id.0))
                    .selected_text(egui::RichText::new(label).size(crate::settings::ui_size(11.0)))
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(tp_mode == "synced", "Synced (top card drives all)").clicked() { chosen = Some("synced"); }
                        if ui.selectable_label(tp_mode == "percard", "Per-card (each independent)").clicked() { chosen = Some("percard"); }
                        if ui.selectable_label(tp_mode == "touchpad", "Touchpad (finger motion)").clicked() { chosen = Some("touchpad"); }
                        if ui.selectable_label(tp_mode == "trackball", "Trackball (finger motion, rolls on)").clicked() { chosen = Some("trackball"); }
                    });
                let mode_resp = cb.response.on_hover_text("How a zone's analog deflection is derived. Synced: every card in a zone uses the top card's relative/absolute setting. Per-card: each card uses its own. Touchpad: the mouse pointer and a stick follow the finger's motion like a laptop touchpad (scroll still uses deflection). Trackball: as Touchpad, and a flick (lifting your finger while it moves fast) keeps the pointer rolling, slowing down by the zone's friction; touch the zone to stop it. Gamepad: focus it and cycle with up/down.");
                mode_rect = Some(mode_resp.rect);
                if let Some(m) = chosen {
                    // Write the mode onto every card of the SELECTED zone.
                    if let Some(node) = snarl.get_node_mut(node_id) {
                        if let Some(cards) = node.params.get_mut("zone_maps").and_then(|v| v.as_array_mut()) {
                            for c in cards.iter_mut() {
                                let f = c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let z = c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                if f == sel_f && z == sel_z {
                                    if let Some(o) = c.as_object_mut() {
                                        o.insert("tp_mode".into(), Value::from(m));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }
    // Row 3, under the analog controls of a zone following the finger's motion:
    // its haptic ticks (with their density and softness while on), and a
    // Trackball's friction (how fast the ball a flick lets go slows down),
    // right-aligned.
    let (mut tick_rect, mut friction_rect): (Option<egui::Rect>, Option<egui::Rect>) = (None, None);
    let (mut density_rect, mut soft_rect): (Option<egui::Rect>, Option<egui::Rect>) = (None, None);
    if tz_mode_follows_motion(&tp_mode) && has_analog_card && !area_mode && !menu_mode {
        use flexinput_engine::eval::{TRACKBALL_FRICTION_MAX, TRACKBALL_FRICTION_MIN, TRACKBALL_TICK_DENSITY_MAX,
            TRACKBALL_TICK_DENSITY_MIN};
        let mut friction = tz_zone_friction(snarl, node_id, sel_f, sel_z);
        let mut tick = tz_zone_tick(snarl, node_id, sel_f, sel_z) as f64 * 100.0;
        let mut density = tz_zone_tick_density(snarl, node_id, sel_f, sel_z);
        let mut soft = tz_zone_tick_soft(snarl, node_id, sel_f, sel_z) * 100.0;
        ui.allocate_ui_with_layout(
            egui::vec2(TZ_CARD_W, 26.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
            ui.spacing_mut().interact_size.y = 26.0;
            if tp_mode == "trackball" {
                let dv = ui.add(egui::DragValue::new(&mut friction)
                        .speed(0.02).range(TRACKBALL_FRICTION_MIN..=TRACKBALL_FRICTION_MAX).fixed_decimals(1)
                        .prefix("friction "))
                    .on_hover_text(format!("{TRACKBALL_FRICTION_TIP} Gamepad: focus it and change with up/down."));
                friction_rect = Some(dv.rect);
                if dv.changed() {
                    tz_set_zone_friction(snarl, node_id, sel_f, sel_z, friction);
                }
            }
            if tick > 0.0 {
                let dv = ui.add(egui::DragValue::new(&mut soft)
                        .speed(0.5).range(0.0..=100.0).fixed_decimals(0).prefix("soft ").suffix("%"))
                    .on_hover_text(format!("{TRACKBALL_TICK_SOFT_TIP} Gamepad: focus it and change with up/down."));
                soft_rect = Some(dv.rect);
                if dv.changed() {
                    tz_set_zone_tick_soft(snarl, node_id, sel_f, sel_z, soft / 100.0);
                }
                let dv = ui.add(egui::DragValue::new(&mut density)
                        .speed(0.1).range(TRACKBALL_TICK_DENSITY_MIN..=TRACKBALL_TICK_DENSITY_MAX).fixed_decimals(0)
                        .prefix("density "))
                    .on_hover_text(format!("{TRACKBALL_TICK_DENSITY_TIP} Gamepad: focus it and change with up/down."));
                density_rect = Some(dv.rect);
                if dv.changed() {
                    tz_set_zone_tick_density(snarl, node_id, sel_f, sel_z, density);
                }
            }
            let dv = ui.add(egui::DragValue::new(&mut tick)
                    .speed(0.5).range(0.0..=100.0)
                    .custom_formatter(|v, _| tick_text(v))
                    .custom_parser(tick_parse)
                    .prefix("ticks "))
                .on_hover_text(format!("{TRACKBALL_TICK_TIP} Gamepad: focus it and change with up/down."));
            tick_rect = Some(dv.rect);
            if dv.changed() {
                tz_set_zone_tick(snarl, node_id, sel_f, sel_z, tick as f32 / 100.0);
            }
        });
    }
    // Order MUST match nav_tz_action_items: mode, mouse_speed, tick, tick_density,
    // tick_soft, friction, hold.
    if let Some(r) = mode_rect { act_rects.push(r); }
    if let Some(r) = mouse_rect { act_rects.push(r); }
    if let Some(r) = tick_rect { act_rects.push(r); }
    if let Some(r) = density_rect { act_rects.push(r); }
    if let Some(r) = soft_rect { act_rects.push(r); }
    if let Some(r) = friction_rect { act_rects.push(r); }
    if let Some(r) = hold_rect { act_rects.push(r); }
    // Publish the action-button rects (scope "zone_maps") so the gamepad-nav
    // overlay rings the focused button + can scroll it into view — same channel
    // the Remapper's action row uses.
    publish_nav_action_rects_scoped(ui, node_id, "zone_maps", &act_rects);
    // Keep polling live input while a capture is in flight.
    if phase != "idle" { ui.ctx().request_repaint(); }
    // Pinned, the cards go on a layer of their own that scrolls under the rows above
    // (`mapping_list_ui`): the zone's actions stay in view.
    let mut list_holder = mapping_list_ui(ui, node_id);
    let ui: &mut egui::Ui = match list_holder.as_mut() {
        Some(list) => list,
        None => ui,
    };

    // ── Existing cards for the selected zone (display + press-mode + delete +
    // drag-to-reorder). The list is a FILTERED subset of `zone_maps` (this zone
    // only), so reorder runs in DISPLAY-index space and the reordered subset is
    // written back into the same array slots — other zones' cards stay put. ──
    let mut cards: Vec<Value> = snarl.get_node(node_id)
        .and_then(|n| n.params.get("zone_maps").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default();
    let display: Vec<usize> = cards.iter().enumerate().filter(|(_, c)|
        c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == sel_f as u64 &&
        c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == sel_z as u64)
        .map(|(i, _)| i).collect();
    let mut dirty = false;
    let mut remove: Option<usize> = None; // full-array index
    if display.is_empty() && phase == "idle" {
        let hint = if area_mode {
            "No mappings — Learn a gamepad or key output, or Choose… one for this cell."
        } else if menu_mode {
            "No mappings — Learn a gamepad or key output, or Choose… one for this zone."
        } else {
            "No mappings — Learn or Choose… a gesture (a touch, a click or a swipe), then its output."
        };
        ui.label(egui::RichText::new(hint).weak());
    }
    let reorder_enabled = display.len() > 1;
    // Live deflection magnitude of the selected zone — the preview dot on any
    // open card curve editor. Computed once for the whole card list.
    // Raw adaptive-centre deflection (dfx, dfy) of the selected zone, in y-down unit
    // space (published by tz_live_hits). Kept as the 2D vector so each card can
    // derive the RIGHT preview input: an analog card wants the magnitude, but a
    // swipe-direction card is a 1-D gesture — it must show only the component along
    // its own axis (matching the engine's `dir`), so the preview dot and the
    // threshold line agree with what actually fires.
    let tz_live_defl: Option<(f32, f32)> = if implicit_trig {
        // Menu zones have no touch deflection; the curve preview dot stays put.
        None
    } else {
        let _ = tz_live_hits(snarl, node_id, live_signals, automap_parent, ui.ctx());
        ui.ctx().data(|d| d.get_temp::<(u64, std::collections::HashMap<(usize, usize), (f32, f32)>)>(
                egui::Id::new(("tz_live_defl", node_id.0))))
            .and_then(|(_, mp)| mp.get(&(sel_f, sel_z)).copied())
    };
    // On a pad that reports its press (`pad_press`, noted by the body), a touch or
    // click card shapes that press and takes a threshold on it; the selected
    // zone's press, while touched there, is its preview dot.
    let pad_press = !implicit_trig && tz_note_pad_press(snarl, node_id, live_signals, automap_parent);
    // An Area Mapper on a trackpad that reports its press: `Some(live press)`,
    // the press `None` while it isn't touched.
    let area_input = snarl.get_node(node_id)
        .and_then(|n| n.params.get("area_input").and_then(|v| v.as_str()).map(str::to_owned))
        .filter(|i| area_mode && i.starts_with("touch"));
    let area_press: Option<Option<f32>> = match area_input {
        Some(input) if tz_note_pad_press(snarl, node_id, live_signals, automap_parent) => {
            let dev = remapper_upstream_device_id(snarl, node_id, 0, automap_parent);
            let read = |pin: String| dev.as_ref().and_then(|d| live_signals.get(&(d.clone(), pin)).map(|s| s.as_float()));
            let touched = read(format!("{input}_active")).is_some_and(|a| a > 0.5);
            Some(read(format!("{input}_pressure")).filter(|_| touched))
        }
        _ => None,
    };
    // Where each pad clicks on its press, for a press card's threshold and graph.
    let press_devs: Vec<String> = if pad_press || area_press.is_some() {
        remapper_upstream_device_ids(snarl, node_id, 0, automap_parent)
    } else {
        Vec::new()
    };
    let field_split = snarl.get_node(node_id)
        .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
    // The pad a zone of field `f` reads the press of: its own on split pads, else
    // the first.
    let tz_press_side = if field_split { sel_f.min(1) } else { 0 };
    let area_side = snarl.get_node(node_id)
        .and_then(|n| n.params.get("area_input").and_then(|v| v.as_str()))
        .map_or(0, |i| usize::from(i == "touch2"));
    let live_press: Option<f32> = tz_live_defl.filter(|_| pad_press).and_then(|_| {
        let split = snarl.get_node(node_id)
            .and_then(|n| n.params.get("field_mode").and_then(|v| v.as_str())) == Some("split");
        let dev = remapper_upstream_device_id(snarl, node_id, 0, automap_parent)?;
        flexinput_core::touchzones::field_press_pins(sel_f, split).iter()
            .filter_map(|p| live_signals.get(&(dev.clone(), p.to_string())).map(|s| s.as_float()))
            .reduce(f32::max)
    });
    // Preview input for a card: swipe cards → 1-D directional value along the swipe
    // axis (engine ax=dfx, ay=−dfy; up→−dfy, down→dfy, left→−dfx, right→dfx),
    // clamped ≥0; analog cards → 2-D deflection magnitude.
    let card_live_mag = |in_pins: &[String]| -> Option<f32> {
        tz_live_defl.map(|(dfx, dfy)| {
            match in_pins.first().map(String::as_str) {
                Some("tz_swipe_up")    => (-dfy).clamp(0.0, 1.0),
                Some("tz_swipe_down")  => (dfy).clamp(0.0, 1.0),
                Some("tz_swipe_left")  => (-dfx).clamp(0.0, 1.0),
                Some("tz_swipe_right") => (dfx).clamp(0.0, 1.0),
                _ => (dfx * dfx + dfy * dfy).sqrt().min(1.0),
            }
        })
    };
    // Gamepad nav still edits ONE curve per zone (the shared driver has a
    // single geometry channel per node) — attach it to the FIRST analog card,
    // matching what `tz_zone_curve`/`tz_set_zone_curve` in the nav path edit.
    let mut nav_curve_given = false;
    // The zone's TOP analog card's Rel.-center value, captured as the loop passes it
    // (cards render top-to-bottom, so it's set before any driven card below reads it)
    // — the value Synced non-top cards display grayed.
    let mut driver_adaptive = 0.30f32;
    // Output-conflict scan (once): a zone card whose out pin is ALSO driven by
    // another card (a Menu, another zone, a Remapper…) gets a ⚠ badge — this is
    // the exact case the feature was asked for (a swipe→"2" silently overridden
    // by a Virtual Menu also bound to "2").
    let conflicts = scan_mapping_conflicts(snarl);
    let mut rv = ReorderView::begin(
        ui, egui::Id::new(("fxi_tz_reorder", node_id.0, sel_f, sel_z)), reorder_enabled);
    for (slot, &i) in display.iter().enumerate() {
        if let Some(h) = rv.gap_before(slot) { draw_insertion_gap(ui, h); }
        let mut working = cards[i].as_object().cloned().unwrap_or_default();
        let before = working.clone();
        let in_pins: Vec<String> = working.get("in").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let out_pins: Vec<String> = working.get("out").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let card_conf = card_conflict_for(&conflicts, node_id, "zone_maps", i, &out_pins);
        let drag_off = rv.offset_for(slot);
        // An Area Mapper card has no analog mode of its own: its cell's share
        // drives analog outputs, shaped on the gradient border.
        let card_analog = !area_mode && out_pins.iter().any(|p| tz_out_pin_is_analog(p));
        let is_swipe = in_pins.first().map(|t| t.starts_with("tz_swipe")).unwrap_or(false);
        let press_card = pad_press && !card_analog
            && matches!(in_pins.first().map(String::as_str), Some("tz_click" | "tz_touch"));
        let nav_uid = if card_analog && !nav_curve_given {
            nav_curve_given = true;
            Some(node_id.0)
        } else {
            None
        };
        // The first analog card of the zone is the "top" card that drives the
        // others in Synced mode (matches the engine's adaptive_for).
        let is_top_analog = nav_uid.is_some();
        ui.allocate_ui_with_layout(
            egui::vec2(TZ_CARD_W, 1.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                // The out row opens the picker on the card's outputs; on Touch
                // Zones the in row on its gesture. A Menu or Area Mapper card's
                // trigger is the zone, not a pick.
                let picker_path = subpatch_path(automap_parent);
                let editing = picker_card_edit_side(ui.ctx(), &picker_path, node_id, "zone_maps", i);
                let row_edit = if implicit_trig { RowEdit::out_only(editing) } else { RowEdit::in_and_out(editing) };
                let result = remapper_mapping_card_pixel(
                    ui, node_id, i, &mut working,
                    &in_pins, Some(&out_pins), in_skin, skin,
                    true, false, reorder_enabled, drag_off, "zone_maps", card_analog || is_swipe || press_card,
                    card_conf.as_ref(), Some(row_edit),
                );
                if result.delete_clicked { remove = Some(i); }
                if let Some(stage) = result.row_clicked {
                    request_special_picker(ui.ctx(),
                        SpecialPickerRequest::zone_card(node_id, picker_path, i, stage, !implicit_trig, menu_excl.clone()));
                }
                if let Some((side_out, pin_idx)) = result.midi_chip_clicked {
                    request_midi_modal(ui.ctx(), MidiModalRequest {
                        inner: node_id,
                        path: subpatch_path(automap_parent),
                        purpose: MidiModalPurpose::Chip {
                            card: i,
                            cards_key: "zone_maps".to_string(),
                            side_out,
                            pin_idx,
                        },
                    });
                }
                rv.observe(slot, &result);
                // Area Mapper: the card's trigger, changeable after the fact.
                if area_mode {
                    let cur = in_pins.first().cloned().unwrap_or_else(|| "area_in".into());
                    // Gamepad: card field 9 while this card is entered.
                    let ctx = ui.ctx().clone();
                    let entered = ctx.data(|d| d.get_temp::<(u64, usize, bool)>(
                            egui::Id::new(("gp_nav_remap_card", node_id.0, "zone_maps"))))
                        .is_some_and(|(p, sel, ent)| ent && sel == i && crate::widgets::nav_pass_matches(&ctx, p));
                    let focused = entered && ctx.data(|d| d.get_temp::<(u64, u64)>(
                            egui::Id::new(("gp_nav_remap_card_field", node_id.0, "zone_maps"))))
                        .is_some_and(|(p, f)| f == 9 && crate::widgets::nav_pass_matches(&ctx, p));
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Fires").small().weak());
                        let (picked, r) = area_trigger_picker(ui, (node_id, i), &cur);
                        if let Some(t) = picked {
                            working.insert("in".into(), Value::Array(vec![Value::from(t)]));
                        }
                        if focused {
                            let accent = crate::widgets::NavHighlightStyle::of(&ctx).accent;
                            ui.painter().rect_stroke(r.expand(2.0), 4.0,
                                egui::Stroke::new(2.0_f32, accent), egui::StrokeKind::Outside);
                        }
                        // On a trackpad that reports its press: the card can go
                        // by it (`by_press`, the engine's Area Mapper cards).
                        if area_press.is_some() && cur == "area_in" {
                            let mut by_press = working.get("by_press").and_then(|v| v.as_bool()).unwrap_or(false);
                            if ui.checkbox(&mut by_press, egui::RichText::new("By press").small())
                                .on_hover_text("The finger's press scales this card's analog outputs, \
                                    through its curve, and with a threshold the cell fires only once \
                                    pressed that hard.")
                                .changed()
                            {
                                working.insert("by_press".into(), Value::Bool(by_press));
                            }
                        }
                    });
                    let by_press = working.get("by_press").and_then(|v| v.as_bool()).unwrap_or(false);
                    if let (Some(live), true, "area_in") = (area_press, by_press, cur.as_str()) {
                        // Going by the press, the card can tick through it.
                        let press = Some(PressCard {
                            side: area_side,
                            click_at: pad_click_at(live_signals, &press_devs, area_side),
                            analog: true,
                        });
                        mapping_card_curve_section(
                            ui, node_id, "zone_maps", i, &mut working,
                            true, live, None, None, None, press,
                        );
                    }
                }
                // Response curve + threshold + Rel.-center, all INSIDE the card's
                // opened body. Analog cards shape the zone's deflection (no
                // threshold — the gate is touch presence). Swipe cards ALSO get the
                // curve, WITH the activation threshold: it gates the swipe's
                // directional magnitude into a hold (see the engine). A touch or
                // click card on a pad with a press shapes that press, with a
                // threshold where it fires.
                if press_card {
                    // An Analog card driving a trigger follows the press, and can
                    // tick through it.
                    let analog = working.get("mode").and_then(|v| v.as_str()) == Some("analog")
                        && out_pins.iter().any(|p| matches!(p.as_str(), "left_trigger" | "right_trigger"));
                    let press = Some(PressCard {
                        side: tz_press_side,
                        click_at: pad_click_at(live_signals, &press_devs, tz_press_side),
                        analog,
                    });
                    mapping_card_curve_section(
                        ui, node_id, "zone_maps", i, &mut working,
                        true, live_press, None, None, None, press,
                    );
                } else if card_analog || is_swipe {
                    let own = working.get("adaptive").and_then(|v| v.as_f64()).unwrap_or(0.30) as f32;
                    if is_top_analog { driver_adaptive = own; }
                    // Rel.-center visibility/edit rules (mirror the engine): hidden in
                    // Touchpad mode; swipe + Per-card + the Synced TOP card edit it;
                    // Synced NON-top cards show it GRAYED as "driven by first card".
                    let adaptive = if tz_mode_follows_motion(&tp_mode) {
                        None
                    } else if is_swipe || tp_mode == "percard" {
                        Some(AdaptiveRow { value: own, editable: true, driven: false })
                    } else if is_top_analog {
                        Some(AdaptiveRow { value: own, editable: true, driven: false })
                    } else {
                        // Synced non-top analog card: driven by the top card.
                        Some(AdaptiveRow { value: driver_adaptive, editable: false, driven: true })
                    };
                    mapping_card_curve_section(
                        ui, node_id, "zone_maps", i, &mut working,
                        is_swipe, card_live_mag(&in_pins), None,
                        if card_analog { nav_uid } else { None }, adaptive, None,
                    );
                }
            },
        );
        if working != before {
            cards[i] = Value::Object(working);
            dirty = true;
        }
    }
    if let Some(h) = rv.gap_after_last(display.len()) { draw_insertion_gap(ui, h); }
    if let Some((from, to)) = rv.finish(ui) {
        // from/to are DISPLAY slots — reorder the subset, write back into slots.
        let mut sub: Vec<Value> = display.iter().map(|&fi| cards[fi].clone()).collect();
        reorder_array(&mut sub, from, to);
        for (k, &fi) in display.iter().enumerate() { cards[fi] = sub[k].clone(); }
        dirty = true;
    }
    if let Some(i) = remove { cards.remove(i); dirty = true; }
    if dirty {
        if let Some(node) = snarl.get_node_mut(node_id) {
            node.params.insert("zone_maps".to_string(), Value::Array(cards));
        }
    }

    // The zone-level "Relative center" slider that used to sit here is gone: the
    // relative/absolute setting is now PER-CARD (a control on each analog card in
    // the loop above), governed by the node "Touchpad mode" dropdown in the action
    // row (Synced = top card drives the zone; Per-card = each independent; Touchpad
    // = finger-motion pointer).
}

/// UI-side trigger capture during Learn: track one finger from touch-down to
/// release and classify the gesture — swipe (moved past threshold), click (pad
/// pressed), else plain touch. Returns the trigger token on release. Scratch
/// persists in `_tz_cap_*` node params.
///
/// Only what the finger does counts, not where: whichever finger touches first —
/// on either of a Steam Controller's pads, or a second finger on one pad — is
/// held until it lifts, and a click on any pad is its click. The zone it goes to
/// is the one Learn was armed on.
pub(crate) fn tz_learn_capture(
    snarl: &mut Snarl<NodeData>,
    node_id: NodeId,
    live_signals: &std::collections::HashMap<(String, String), Signal>,
    dev: Option<&str>,
) -> Option<String> {
    use flexinput_core::touchzones as tz;
    let dev = dev?;
    let readf = |pin: &str| live_signals.get(&(dev.to_string(), pin.to_string())).map(|s| s.as_float()).unwrap_or(0.0);
    let readb = |pin: &str| live_signals.get(&(dev.to_string(), pin.to_string())).map(|s| s.as_bool()).unwrap_or(false);
    const SWIPE_THRESH: f32 = 0.18;
    const FINGER: [(&str, &str, &str); 2] = [("touch1_x", "touch1_y", "touch1_active"),
                                             ("touch2_x", "touch2_y", "touch2_active")];
    let node = snarl.get_node_mut(node_id)?;
    let prev_active = node.params.get("_tz_cap_active").and_then(|v| v.as_bool()).unwrap_or(false);
    let field = if prev_active {
        node.params.get("_tz_cap_field").and_then(|v| v.as_u64()).unwrap_or(0).min(1) as usize
    } else {
        usize::from(!readb(FINGER[0].2) && readb(FINGER[1].2))
    };
    let (px, py, pa) = FINGER[field];
    let active = readb(pa);
    let click = (0..2).any(|f| tz::field_click_pins(f).iter().any(|p| readb(p)));
    let (ux, uy) = tz::pad_point_to_unit(readf(px), readf(py));
    let mut result = None;
    if active {
        if !prev_active {
            node.params.insert("_tz_cap_field".into(), Value::from(field as u64));
            node.params.insert("_tz_cap_sx".into(), Value::from(ux as f64));
            node.params.insert("_tz_cap_sy".into(), Value::from(uy as f64));
            node.params.insert("_tz_cap_click".into(), Value::from(false));
            node.params.insert("_tz_cap_moved".into(), Value::from(false));
            node.params.insert("_tz_cap_dir".into(), Value::from(0u64));
        } else {
            if click { node.params.insert("_tz_cap_click".into(), Value::from(true)); }
            if !node.params.get("_tz_cap_moved").and_then(|v| v.as_bool()).unwrap_or(false) {
                let sx = node.params.get("_tz_cap_sx").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let sy = node.params.get("_tz_cap_sy").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let dx = ux - sx;
                let dy = uy - sy;
                if dx.abs().max(dy.abs()) > SWIPE_THRESH {
                    let dir: u64 = if dx.abs() >= dy.abs() { if dx > 0.0 { 4 } else { 3 } }
                                   else if dy < 0.0 { 1 } else { 2 };
                    node.params.insert("_tz_cap_dir".into(), Value::from(dir));
                    node.params.insert("_tz_cap_moved".into(), Value::from(true));
                }
            }
        }
        node.params.insert("_tz_cap_active".into(), Value::from(true));
    } else {
        if prev_active {
            let moved = node.params.get("_tz_cap_moved").and_then(|v| v.as_bool()).unwrap_or(false);
            let clicked = node.params.get("_tz_cap_click").and_then(|v| v.as_bool()).unwrap_or(false);
            let dir = node.params.get("_tz_cap_dir").and_then(|v| v.as_u64()).unwrap_or(0);
            let trig = if moved {
                match dir { 1 => "tz_swipe_up", 2 => "tz_swipe_down", 3 => "tz_swipe_left", _ => "tz_swipe_right" }.to_string()
            } else if clicked { "tz_click".to_string() } else { "tz_touch".to_string() };
            result = Some(trig);
        }
        node.params.insert("_tz_cap_active".into(), Value::from(false));
    }
    result
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_touch_field(
    node_id: NodeId,
    field: usize,
    single: bool,
    show_resize: bool,
    mapping: bool,
    ui: &mut egui::Ui,
    snarl: &mut Snarl<NodeData>,
    zone_live: &std::collections::HashMap<(usize, usize), (f32, f32, bool)>,
    visuals: &egui::Visuals,
    accent: egui::Color32,
    field_w: f32,
    field_h: f32,
    // The zones' output chips' dialect: the device they send to.
    skin: crate::canvas::remapper_icons::Skin,
) -> egui::Rect {
    use flexinput_core::touchzones as tz;

    if !single {
        ui.label(egui::RichText::new(format!("Pad {} — touch {}", tz::field_letter(field), field + 1))
            .small().strong().color(accent));
    }

    let (rect, _resp) = ui.allocate_exact_size(egui::vec2(field_w, field_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let to_x = |u: f32| rect.left() + u * rect.width();
    let to_y = |u: f32| rect.top() + u * rect.height();

    // Clicking a zone selects it (the card list below filters to the selected
    // zone — the "tab per zone" model). Registered BEFORE the dividers / +/-
    // overlay so those thin controls stay on top and win clicks. Both modes use
    // the tree now, so ports zones are click-selectable + per-zone splittable.
    let (sel_field, sel_zone) = tz_read_selection(snarl, node_id);
    let mtree = Some(tz_field_tree(snarl, node_id, field));
    if let Some(tree) = &mtree {
        let mut clicked: Option<usize> = None;
        for (id, [x0, y0, x1, y1]) in tree.zones() {
            let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
            let zresp = ui.interact(zr, ui.id().with((node_id, "tzselect", field, id)), egui::Sense::click());
            if zresp.hovered() { zresp.clone().on_hover_cursor(egui::CursorIcon::PointingHand); }
            if zresp.clicked() { clicked = Some(id as usize); }
        }
        if let Some(idx) = clicked {
            if tz_pick_kind(snarl, node_id).is_some() {
                tz_apply_pick(snarl, node_id, field, idx);
            } else if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("sel_field".to_string(), Value::from(field as u64));
                node.params.insert("sel_zone".to_string(), Value::from(idx as u64));
            }
        }
    }

    // Pad visuals + dividers (tree-driven in both modes).
    tz_draw_field(node_id, field, ui, snarl, &painter, rect, zone_live, visuals, accent, None, None, "canvas", skin);
    if mapping { tz_pick_banner(node_id, ui, snarl, &painter, rect, accent); }

    // Selected-zone outline (mapping mode) — drawn on top of the pad fill.
    if let Some(tree) = &mtree {
        if sel_field == field {
            if let Some([x0, y0, x1, y1]) = tree.zone_rect(sel_zone as u32) {
                let zr = egui::Rect::from_min_max(egui::pos2(to_x(x0), to_y(y0)), egui::pos2(to_x(x1), to_y(y1)));
                painter.rect_stroke(zr.shrink(1.5), 2.0, egui::Stroke::new(2.0_f32, accent), egui::StrokeKind::Inside);
            }
        }
    }

    // Line editing: hover-revealed +/- handles drive the tree in BOTH modes now
    // (+ subdivides that zone, − removes/merges) — ports used to be full-cut grid.
    tz_tree_line_overlay(node_id, field, ui, snarl, &painter, rect, accent, visuals);

    // ── Resize grip (bottom-right corner). In split mode only the right pad
    // shows it; it writes the SHARED field size so both pads resize together. ─
    if show_resize {
        let hs = 14.0;
        let handle = egui::Rect::from_min_max(
            egui::pos2(rect.right() - hs, rect.bottom() - hs),
            egui::pos2(rect.right(), rect.bottom()),
        );
        let hr = ui.interact(handle, ui.id().with((node_id, "tzresize")), egui::Sense::drag());
        if hr.hovered() || hr.dragged() {
            hr.clone().on_hover_cursor(egui::CursorIcon::ResizeNwSe);
        }
        let grip = if hr.hovered() || hr.dragged() { accent } else { visuals.weak_text_color() };
        for k in 1..=3 {
            let o = k as f32 * 3.5;
            painter.line_segment(
                [egui::pos2(rect.right() - o, rect.bottom()), egui::pos2(rect.right(), rect.bottom() - o)],
                egui::Stroke::new(1.0_f32, grip),
            );
        }
        if hr.dragged() {
            let d = hr.drag_delta();
            let nw = (field_w + d.x).clamp(200.0, 900.0);
            let nh = (field_h + d.y).clamp(120.0, 600.0);
            if let Some(node) = snarl.get_node_mut(node_id) {
                node.params.insert("field_w".to_string(), Value::from(nw as f64));
                node.params.insert("field_h".to_string(), Value::from(nh as f64));
            }
        }
    }

    rect
}

#[cfg(test)]
mod tz_ports_tree_tests {
    use super::*;
    use egui_snarl::{InPinId, Snarl};
    use flexinput_core::touchzones as tz;
    use flexinput_core::{PinDescriptor, SignalType};

    fn plain(module_id: &str, n_in: usize, n_out: usize) -> NodeData {
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: "test".to_string(),
            inputs: (0..n_in)
                .map(|i| PinDescriptor::new(format!("in{i}"), SignalType::Any))
                .collect(),
            outputs: (0..n_out)
                .map(|i| PinDescriptor::new(format!("out{i}"), SignalType::Any))
                .collect(),
            params: std::collections::HashMap::new(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    // Splitting a Ports-mode zone rebuilds the typed ports from the tree while
    // PRESERVING a surviving zone's downstream wiring (keyed by stable leaf id),
    // and exposes the new leaf's ports.
    #[test]
    fn subdivide_ports_zone_preserves_wiring_and_adds_leaf() {
        let mut s: Snarl<NodeData> = Snarl::new();
        let p = egui::Pos2::ZERO;
        // Ports Touch Zones: 2-col grid (leaves 0 = left, 1 = right), one output
        // (the AutoMap passthrough) — regen appends the per-zone ports.
        let tz_node = {
            let mut n = plain("module.touch_zones", 1, 1);
            n.params.insert("zone_mode".into(), Value::String("ports".into()));
            n.params.insert("col_edges".into(), serde_json::json!([0.5]));
            n.params.insert("output_pin_ids".into(),
                serde_json::json!([tz::PASS_PIN_ID]));
            s.insert_node(p, n)
        };
        let sink = s.insert_node(p, plain("device.sink", 1, 0));
        regenerate_touch_zone_ports(tz_node, &mut s);

        // Wire leaf 1's Active pin to the sink.
        let z1_act = tz::zone_pin_id(0, 1, tz::ZoneComp::Active);
        let slot = |s: &Snarl<NodeData>, id: &str| -> Option<usize> {
            s.get_node(tz_node)?.params.get("output_pin_ids")?.as_array()?
                .iter().position(|v| v.as_str() == Some(id))
        };
        let s1 = slot(&s, &z1_act).expect("leaf 1 active port exists");
        s.connect(OutPinId { node: tz_node, output: s1 }, InPinId { node: sink, input: 0 });
        assert!(!s.out_pin(OutPinId { node: tz_node, output: s1 }).remotes.is_empty(),
            "leaf 1 wired before the split");

        // Subdivide leaf 0 (left half) vertically → leaf 0 keeps the a-side, a
        // fresh leaf id appears; leaf 1 is untouched.
        tz_subdivide_at(&mut s, tz_node, 0, 0.25, 0.5, tz::Axis::V, false);

        // Leaf 1's wire survived (found again by its stable pin id).
        let s1b = slot(&s, &z1_act).expect("leaf 1 active port still exists");
        let remotes = s.out_pin(OutPinId { node: tz_node, output: s1b }).remotes.clone();
        assert!(remotes.contains(&InPinId { node: sink, input: 0 }),
            "leaf 1 wiring preserved across the split");

        // A new leaf (id 2) got its own ports.
        let z2_act = tz::zone_pin_id(0, 2, tz::ZoneComp::Active);
        assert!(slot(&s, &z2_act).is_some(), "new leaf 2 active port added");
    }
}

#[cfg(test)]
mod tz_learn_row_tests {
    use super::*;
    use serde_json::json;

    fn zone_node() -> NodeData {
        NodeData {
            module_id: "module.touch_zones".to_string(),
            display_name: "Touch Zones".to_string(),
            category: "test".to_string(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            params: std::collections::HashMap::new(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    /// One frame of Learn listening to pad "pad", with these of its pins live.
    fn heard(snarl: &mut Snarl<NodeData>, id: NodeId, live: &[(&str, Signal)]) -> Option<String> {
        let live: std::collections::HashMap<(String, String), Signal> =
            live.iter().map(|(p, s)| (("pad".to_string(), p.to_string()), s.clone())).collect();
        tz_learn_capture(snarl, id, &live, Some("pad"))
    }

    /// Learn asks what the finger does, not where: a swipe on a Steam Controller's right
    /// pad is heard on a single-pad module whose zone is on the left, and a click on either
    /// pad is a click.
    #[test]
    fn a_gesture_is_heard_on_either_pad() {
        let mut snarl = Snarl::new();
        let id = snarl.insert_node(egui::pos2(0.0, 0.0), zone_node());
        let finger = |n: &str, x: f32| {
            vec![(format!("touch{n}_active"), Signal::Bool(true)), (format!("touch{n}_x"), Signal::Float(x)),
                 (format!("touch{n}_y"), Signal::Float(0.0))]
        };
        fn refs(v: &[(String, Signal)]) -> Vec<(&str, Signal)> {
            v.iter().map(|(p, s)| (p.as_str(), s.clone())).collect()
        }
        assert_eq!(heard(&mut snarl, id, &refs(&finger("2", -0.6))), None, "a gesture is heard to its end");
        assert_eq!(heard(&mut snarl, id, &refs(&finger("2", 0.6))), None);
        assert_eq!(heard(&mut snarl, id, &[]).as_deref(), Some("tz_swipe_right"), "the right pad's swipe");

        let mut press = finger("1", 0.0);
        assert_eq!(heard(&mut snarl, id, &refs(&press)), None);
        press.push(("btn_touchpad2".to_string(), Signal::Bool(true)));
        assert_eq!(heard(&mut snarl, id, &refs(&press)), None);
        assert_eq!(heard(&mut snarl, id, &[]).as_deref(), Some("tz_click"), "the other pad's click is a click");
    }

    /// A Touch Zones zone's Learn: the gesture (a Stop while it listens), then — with one —
    /// the output's press, whose Stop keeps what it caught; Clear drops the lot.
    #[test]
    fn a_zone_learns_its_gesture_then_its_output() {
        let mut n = zone_node();
        tz_learn_pressed(&mut n, None);
        assert_eq!(n.params.get("_tz_phase"), Some(&json!("learning")));
        assert!(tz_learn_listening(&n) && !tz_draft_has_trigger(&n));
        tz_learn_pressed(&mut n, None);
        assert_eq!(n.params.get("_tz_phase"), Some(&json!("idle")), "Stop");

        n.params.insert("_tz_phase".into(), json!("captured"));
        n.params.insert("_tz_trig".into(), json!("tz_touch"));
        assert!(tz_draft_has_trigger(&n) && !tz_learn_listening(&n));
        tz_learn_pressed(&mut n, None);
        assert_eq!(n.params.get("_tz_gp_arm"), Some(&json!(true)), "Learn output arms the capture");
        assert!(tz_learn_listening(&n));
        n.params.insert("_tz_draft_out".into(), json!(["key_w"]));
        tz_learn_pressed(&mut n, None);
        assert_eq!(n.params.get("_tz_gp_arm"), Some(&json!(false)), "Stop");
        assert_eq!(n.params.get("_tz_draft_out"), Some(&json!(["key_w"])), "keeping what it caught");

        tz_clear_draft(&mut n);
        assert_eq!(n.params.get("_tz_phase"), Some(&json!("idle")));
        assert!(n.params.get("_tz_trig").is_none() && n.params.get("_tz_draft_out").is_none());
    }

    /// A Menu or Area Mapper zone's Learn binds the zone's trigger and listens for the
    /// output at once; Choose leaves nothing listening; an Area Mapper cell's picked trigger
    /// outlives Clear. A Touch Zones zone's Choose while listening for a gesture stops that.
    #[test]
    fn a_menu_or_area_zone_learns_its_output_at_once() {
        let mut n = zone_node();
        tz_learn_pressed(&mut n, Some("menu_sel"));
        assert_eq!(
            (n.params.get("_tz_phase"), n.params.get("_tz_trig"), n.params.get("_tz_gp_arm")),
            (Some(&json!("captured")), Some(&json!("menu_sel")), Some(&json!(true)))
        );
        tz_choose_prepare(&mut n, Some("menu_sel"));
        assert_eq!(n.params.get("_tz_gp_arm"), Some(&json!(false)), "the picker has the pad");
        assert_eq!(n.params.get("_tz_phase"), Some(&json!("captured")), "the draft kept");

        n.params.insert("_tz_trig".into(), json!("area_enter"));
        tz_clear_draft(&mut n);
        assert_eq!(n.params.get("_tz_trig"), Some(&json!("area_enter")), "the cell's trigger is the next card's");

        let mut t = zone_node();
        tz_learn_pressed(&mut t, None);
        tz_choose_prepare(&mut t, None);
        assert_eq!(t.params.get("_tz_phase"), Some(&json!(TZ_CHOOSING)), "choosing the gesture, no longer listening for it");
        assert!(!tz_learn_listening(&t) && !tz_draft_has_trigger(&t));
    }
}




