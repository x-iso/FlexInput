pub(crate) mod area_body;
pub(crate) mod arrange;
pub(crate) mod merge;
mod curve;
pub mod header_controls;
pub(crate) mod input_viewer;
mod layers_arm;
pub(crate) mod menu_body;
pub mod node;
pub(crate) mod overlay_body;
pub mod remapper_icons;
pub mod viewer;
pub(crate) mod wheel;

pub use node::NodeData;
pub use node::OverlayLayout;
pub use viewer::FlexViewer;

use std::collections::{HashMap, HashSet};

use egui_snarl::{ui::{get_selected_nodes, SnarlStyle}, InPinId, NodeId, OutPinId, Snarl};
use flexinput_core::{PinDescriptor, ModuleDescriptor, Signal, SignalType};
use flexinput_devices::PhysicalDevice;
use flexinput_virtual::{SinkPin, SourcePin, VirtualDevice};
use serde_json::Value;

use crate::app::request_repaint_throttled;

const MAX_UNDO: usize = 50;

/// Allocate a fresh, process-unique salt for a `Canvas`'s snarl id. Each
/// `Canvas` (tab canvas or sub-patch editor inner canvas) gets a distinct
/// salt so its pan/zoom (`SnarlState.to_global`, stored in egui temp memory
/// keyed by the snarl id) is independent from every other canvas's — they no
/// longer share one transform via the old constant `"flexinput_canvas"` id.
/// Callers with a *stable* identity (a tab, or a sub-patch node) overwrite the
/// default with a derived salt via `set_view_salt`, so the view persists across
/// tab switches / sub-patch reopen rather than resetting each time.
pub(crate) fn next_canvas_salt() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Start high so a fresh per-instance salt never collides with a small
    // derived tab/sub-patch salt (those are folded through splitmix64 and
    // effectively random, but the offset keeps the spaces visibly distinct).
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Per-device param seeds applied when a device node is first added to the
/// canvas. Sourced from `AppSettings` so users can set workspace-wide defaults
/// in Settings → Device defaults.
#[derive(Clone, Copy)]
pub struct DeviceParamDefaults {
    pub stick_deadzone: f32,
    pub gyro_mult: f32,
    pub mouse_sensitivity: f32,
    /// Rumble-forwarding shape for virtual pad sinks (floor..max band +
    /// response exponent); see `header_controls::render_rumble_feedback_controls`.
    pub rumble_floor: f32,
    pub rumble_max: f32,
    pub rumble_exp: f32,
}

impl Default for DeviceParamDefaults {
    fn default() -> Self {
        Self {
            stick_deadzone: 0.1,
            gyro_mult: 1.0,
            mouse_sensitivity: 100.0,
            rumble_floor: header_controls::RUMBLE_DEF_FLOOR,
            rumble_max: header_controls::RUMBLE_DEF_MAX,
            rumble_exp: header_controls::RUMBLE_DEF_EXP,
        }
    }
}

/// Map a legacy ViGEm virtual-device id to its HIDMaestro equivalent, preserving
/// the instance suffix. Returns `None` when `id` isn't a migratable ViGEm id (so
/// the caller leaves it untouched).
///
/// `virtual.xinput` → `virtual.hm.xinput`, `virtual.ds4` → `virtual.hm.ds4`
/// (and `virtual.xinput.2` → `virtual.hm.xinput.2`, etc.). The HIDMaestro kinds
/// expose the SAME sink/source pin layouts (XINPUT_* / DS4_*), so only the id
/// string changes — every wire stays connected to its pin. `virtual.keymouse`
/// and any already-HIDMaestro id are not ViGEm and return `None`.
pub fn migrate_vigem_device_id(id: &str) -> Option<String> {
    // Only the kind prefix is swapped; `rest` (either "" or ".N") is preserved.
    for (old, new) in [("virtual.xinput", "virtual.hm.xinput"), ("virtual.ds4", "virtual.hm.ds4")] {
        if let Some(rest) = id.strip_prefix(old) {
            // Guard against a longer kind that merely starts with the same text
            // (e.g. a hypothetical "virtual.ds4x"): the remainder must be empty
            // or a dotted instance suffix.
            if rest.is_empty() || rest.starts_with('.') {
                return Some(format!("{new}{rest}"));
            }
        }
    }
    None
}

/// Map a legacy Generic-pad button pin id to its positional replacement, or
/// `None` when the id needs no rewrite (already positional, or not a button).
///
/// The Generic layout was the last one using a private vocabulary for these
/// four buttons; the AutoMap bus only ever knew the positional names, so these
/// pins were invisible to Remapper / Splitter / Collector / gamepad-nav.
pub fn migrate_generic_button_pin(id: &str) -> Option<&'static str> {
    Some(match id {
        "btn_lstick" => "btn_ls",
        "btn_rstick" => "btn_rs",
        "btn_select" => "btn_back",
        "btn_mode"   => "btn_guide",
        _ => return None,
    })
}

/// Map a Steam Controller's SDL-era pin id to the name the pad's own reader
/// publishes, or `None` when the id needs no rewrite.
///
/// The pad used to be read through SDL, which numbers a pad's spare controls
/// into Misc slots; read off its own HID reports it names them after what they
/// are (see `devices::layouts::SteamNaming`). A card left naming `btn_misc1`
/// would sit on a pin that pad no longer reports, fire never, and say nothing.
///
/// This belongs to a Steam Controller ALONE: on every other pad those slots are
/// what SDL says they are, and `migrate_steam_pad_pins` only rewrites the parts
/// of a patch that read that one device.
pub fn migrate_steam_pad_pin(id: &str) -> Option<&'static str> {
    flexinput_core::automap::STEAM_MISC_ALIASES.iter()
        .find(|(misc, _)| *misc == id)
        .map(|(_, own)| *own)
}

/// The mapping cards of each module, by the param that holds them.
const CARD_PARAMS: &[(&str, &str)] = &[
    ("module.remapper", "mappings"),
    ("module.map_action", "mappings"),
    ("module.lean", "mappings"),
    ("module.touch_zones", "zone_maps"),
];

/// Rewrite one card's pin names — the object form's `in` / `out` lists, and Map
/// Action's legacy bare list of inputs.
fn rewrite_card_pins(card: &mut Value) -> bool {
    let mut changed = false;
    let mut list = |v: &mut Value| match v {
        Value::Array(pins) => for p in pins {
            if let Some(new) = p.as_str().and_then(migrate_steam_pad_pin) {
                *p = Value::String(new.to_string());
                changed = true;
            }
        },
        Value::String(s) => {
            if let Some(new) = migrate_steam_pad_pin(s) {
                *s = new.to_string();
                changed = true;
            }
        }
        _ => {}
    };
    match card {
        Value::Object(m) => {
            for key in ["in", "out"] {
                if let Some(v) = m.get_mut(key) { list(v); }
            }
        }
        Value::Array(_) => list(card),
        // A legacy Map Action list: each element of `mappings` IS a pin.
        Value::String(_) => list(card),
        _ => {}
    }
    changed
}

/// A list of pin ids, or one pin id on its own (Map Action's legacy cards), that
/// names one of the Steam Controller's old Misc pins.
fn ids_name_steam_misc(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Array(pins)) => pins.iter().any(|p|
            p.as_str().is_some_and(|s| migrate_steam_pad_pin(s).is_some())),
        Some(Value::String(s)) => migrate_steam_pad_pin(s).is_some(),
        _ => false,
    }
}

/// Does this mapping node have a card still naming an old Misc pin? Which pad the
/// card reads is on the wires, so only these nodes are worth walking upstream.
fn cards_name_steam_misc(node: &NodeData) -> bool {
    CARD_PARAMS.iter().any(|(m, key)| node.module_id == *m
        && node.params.get(*key).and_then(|v| v.as_array()).is_some_and(|cards|
            cards.iter().any(|c| match c {
                Value::Object(m) => ["in", "out"].iter().any(|k| ids_name_steam_misc(m.get(*k))),
                Value::Array(_) | Value::String(_) => ids_name_steam_misc(Some(c)),
                _ => false,
            })))
}

/// Is there anything in this snarl, or in any sub-patch inside it, that the
/// migration for `device_id` could rewrite? Walks no wire, so it is cheap enough
/// for the per-frame caller. A device node counts only if it IS this pad's —
/// every other generic pad lists Misc 1–6 as ports of its own — and a card counts
/// whichever pad it reads, which only the walk can tell.
fn snarl_names_steam_misc(snarl: &Snarl<NodeData>, device_id: &str) -> bool {
    snarl.nodes_ids_data().any(|(_, n)| {
        let n = &n.value;
        cards_name_steam_misc(n)
            || (n.module_id == "device.source"
                && n.params.get("device_id").and_then(|v| v.as_str()) == Some(device_id)
                && ids_name_steam_misc(n.params.get("output_pin_ids")))
            || n.subpatch.as_ref().is_some_and(|sp| snarl_names_steam_misc(&sp.snarl, device_id))
    })
}

/// Rename one connected Steam Controller's old Misc pins through a patch: the
/// ports of the node that shows the pad, and the cards of every mapping node
/// that reads THAT pad.
///
/// Which node reads which device is on the wires, not in a param, so the nodes
/// are found with the same upstream walk the bodies and the glow use, and only
/// then edited. `fed_by` says the snarl's AutoMap input is known to come from
/// this pad — true inside a sub-patch whose host is fed by it, where an inner
/// inlet can't be resolved from the inner snarl alone. Idempotent: once
/// rewritten, nothing matches.
///
/// Runs every frame while the pad is connected, so the walks are kept to the
/// nodes that could change: a card node still naming a Misc pin, a sub-patch
/// with something inside to rewrite. What stays after the first pass is only
/// cards of OTHER pads that genuinely use their Misc buttons — one upstream walk
/// each, the same walk their bodies make every frame anyway.
pub fn migrate_steam_pad_pins(snarl: &mut Snarl<NodeData>, device_id: &str, fed_by: bool) -> bool {
    if !snarl_names_steam_misc(snarl, device_id) {
        return false;
    }
    let reads_this_pad = |snarl: &Snarl<NodeData>, id: NodeId| fed_by
        || snarl.in_pin(InPinId { node: id, input: 0 }).remotes.first()
            .is_some_and(|src| crate::app::find_automap_device_ids_for_viewer(snarl, *src, None)
                .iter().any(|d| d == device_id));
    // Which nodes to edit, found while the snarl can still be read.
    let cards: Vec<(NodeId, &'static str)> = snarl.nodes_ids_data()
        .filter(|(_, n)| cards_name_steam_misc(&n.value))
        .filter_map(|(id, n)| {
            let key = CARD_PARAMS.iter().find(|(m, _)| &n.value.module_id == m).map(|(_, k)| *k)?;
            reads_this_pad(snarl, id).then_some((id, key))
        })
        .collect();
    // Sub-patches: the host node's upstream decides what feeds them.
    let inner: Vec<(NodeId, bool)> = snarl.nodes_ids_data()
        .filter(|(_, n)| n.value.subpatch.as_ref()
            .is_some_and(|sp| snarl_names_steam_misc(&sp.snarl, device_id)))
        .map(|(id, _)| (id, reads_this_pad(snarl, id)))
        .collect();

    let mut changed = false;
    for (id, key) in cards {
        let Some(node) = snarl.get_node_mut(id) else { continue };
        if let Some(Value::Array(cards)) = node.params.get_mut(key) {
            for card in cards {
                changed |= rewrite_card_pins(card);
            }
        }
    }
    for (id, fed) in inner {
        let Some(node) = snarl.get_node_mut(id) else { continue };
        if let Some(sp) = node.subpatch.as_mut() {
            changed |= migrate_steam_pad_pins(&mut sp.snarl, device_id, fed);
        }
    }
    for (_, node) in snarl.nodes_ids_data_mut() {
        let node = &mut node.value;
        if node.module_id != "device.source"
            || node.params.get("device_id").and_then(|v| v.as_str()) != Some(device_id)
        {
            continue;
        }
        // Ports are addressed by slot, so renaming one in place keeps every wire
        // on it; `sync_device_node_pins` retitles it from the device below.
        if let Some(Value::Array(ids)) = node.params.get_mut("output_pin_ids") {
            for id in ids {
                if let Some(new) = id.as_str().and_then(migrate_steam_pad_pin) {
                    *id = Value::String(new.to_string());
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Bring a loaded `Snarl` up to date with the current module descriptors for
/// pin-layout changes that can't be expressed through `#[serde(default)]`, and
/// migrate legacy ViGEm device ids to their HIDMaestro equivalents.
///
/// - Map Action gained a second output (`out_analog`, Float) in addition to its
///   original Bool `out`. Patches saved before that have a single serialized
///   output pin; append the missing pin so the node renders and wires correctly.
///   The original wire stays on pin 0 (`out`), exactly as before.
/// - ViGEm → HIDMaestro: rewrite `device_id` on `device.sink` / `device.source`
///   nodes (`virtual.xinput*` → `virtual.hm.xinput*`, `virtual.ds4*` →
///   `virtual.hm.ds4*`). Pin layouts are identical between the two backends, so
///   wires are preserved; the migrated id then deploys via the HIDMaestro path
///   (which prompts to install the driver if needed). Idempotent — already-
///   HIDMaestro ids are left alone.
/// - Negate → Inverse: the `math.negate` module kept its id but gained a new
///   display name. Nodes still carrying the old stock title are retitled;
///   user-renamed nodes are left alone.
/// - Generic-pad pin vocabulary: the Generic device layout used to name the
///   stick-clicks / menu buttons `btn_lstick`/`btn_rstick`/`btn_select`/
///   `btn_mode` while every other layout (and both backends) used the
///   positional `btn_ls`/`btn_rs`/`btn_back`/`btn_guide`. A `device.source`
///   node persists its pin ids in `output_pin_ids`, so a patch saved against
///   the old names must be rewritten or those four pins route to nothing.
///   Position in the list is unchanged, so wires stay on their pins.
///
/// Recurses into sub-patches.
/// An AutoMap Fork's `select` is its first input now, as on a Split; it was its second.
/// A patch saved the old way has the bus first: the two pins change places and each keeps
/// the wires it had. Told apart by type, so a patch already turned round is left alone.
fn migrate_automap_fork_pin_order(snarl: &mut Snarl<NodeData>) {
    use egui_snarl::InPinId;
    let old: Vec<NodeId> = snarl
        .nodes_ids_data()
        .filter(|(_, n)| {
            n.value.module_id == "module.automap_fork"
                && n.value.inputs.len() >= 2
                && n.value.inputs[0].signal_type == SignalType::AutoMap
        })
        .map(|(id, _)| id)
        .collect();
    for id in old {
        let (bus, select) = (InPinId { node: id, input: 0 }, InPinId { node: id, input: 1 });
        let bus_wires = snarl.in_pin(bus).remotes.clone();
        let select_wires = snarl.in_pin(select).remotes.clone();
        snarl.drop_inputs(bus);
        snarl.drop_inputs(select);
        if let Some(n) = snarl.get_node_mut(id) {
            n.inputs.swap(0, 1);
        }
        for from in bus_wires {
            snarl.connect(from, select);
        }
        for from in select_wires {
            snarl.connect(from, bus);
        }
    }
}

pub fn migrate_loaded_snarl(snarl: &mut Snarl<NodeData>) {
    // A no-op on a tab canvas (no ports there); the work happens on the inner
    // snarl of every sub-patch, reached by the recursion at the bottom.
    renumber_subpatch_ports(snarl);
    migrate_automap_fork_pin_order(snarl);
    for (_, node) in snarl.nodes_ids_data_mut() {
        // A measure calibration is a thing you are DOING, not a setting. Saved
        // mid-sweep it would come back running — driving the mouse from the gyro
        // the moment the patch loads, with the widget that stops it nowhere on
        // screen. Land every patch with the sweep stopped; the method and output
        // it was set to are settings and do persist.
        if matches!(node.value.module_id.as_str(), "processing.rws" | "module.jsm")
            && node.value.params.get("cal_measure").and_then(|v| v.as_str())
                .is_some_and(|a| a == "pitch" || a == "yaw")
        {
            node.value.params.insert("cal_measure".to_string(), Value::from("off"));
            node.value.params.insert("cal_finish".to_string(), Value::Bool(false));
        }
        // Real World Calibration's session (choose / guided) likewise: saved mid-way it would
        // come back with its prompts up over the game.
        if node.value.module_id == "processing.rws"
            && node.value.params.get("cal_session").and_then(|v| v.as_str()).is_some_and(|s| s != "off")
        {
            node.value.params.insert("cal_session".to_string(), Value::from("off"));
        }
        // Average's window was a tick count, so what it meant followed the
        // Sample rate. It is milliseconds now; a saved count is read at the
        // rate patches were authored for (see `average_window_ms`).
        if node.value.module_id == "module.average" && node.value.params.contains_key("buf_size") {
            let ms = flexinput_engine::eval::average_window_ms(&node.value.params);
            node.value.params.remove("buf_size");
            node.value.params.insert("window_ms".to_string(), Value::from(ms));
        }
        if node.value.module_id == "module.map_action" && node.value.outputs.len() < 2 {
            node.value.outputs = vec![
                PinDescriptor::new("Gate",   SignalType::Bool),
                PinDescriptor::new("Analog", SignalType::Float),
            ];
        }
        // Audio Stream Haptics gained raw-analysis output pins (band EFs + band
        // carrier freqs in Hz) after output[0] (AutoMap). Patches saved before that
        // only have the AutoMap pin — append the missing Floats so the new pins
        // appear. output[0] stays put, so any existing AutoMap wire is preserved.
        if node.value.module_id == "module.audio_stream_haptics" && node.value.outputs.len() < 7 {
            let want = [
                ("AutoMap", SignalType::AutoMap),
                ("LF EF L", SignalType::Float),
                ("HF EF L", SignalType::Float),
                ("LF EF R", SignalType::Float),
                ("HF EF R", SignalType::Float),
                ("LF Hz",   SignalType::Float),
                ("HF Hz",   SignalType::Float),
            ];
            node.value.outputs = want.iter()
                .map(|(name, ty)| PinDescriptor::new(*name, *ty))
                .collect();
        }
        if matches!(node.value.module_id.as_str(), "device.sink" | "device.source") {
            if let Some(new_id) = node
                .value
                .params
                .get("device_id")
                .and_then(|v| v.as_str())
                .and_then(migrate_vigem_device_id)
            {
                node.value.params.insert("device_id".to_string(), Value::from(new_id));
            }
        }
        // Pre-rumble-defaults patches: a virtual gamepad sink (non-keymouse)
        // with no rumble params relied on the old implicit 0.35/1.0/0.6 boost.
        // Newly created pads always carry these keys now, so their absence
        // uniquely identifies an old patch — backfill the legacy values so it
        // keeps the feel it was saved with. Idempotent: touched pads already
        // have the keys and are skipped.
        if node.value.module_id == "device.sink" {
            let dev = node.value.params.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
            if dev.starts_with("virtual.") && !dev.starts_with("virtual.keymouse")
                && !node.value.params.contains_key("rumble_floor")
            {
                use header_controls::{RUMBLE_LEGACY_EXP, RUMBLE_LEGACY_FLOOR, RUMBLE_LEGACY_MAX};
                node.value.params.insert("rumble_floor".into(), Value::from(RUMBLE_LEGACY_FLOOR as f64));
                node.value.params.insert("rumble_max".into(), Value::from(RUMBLE_LEGACY_MAX as f64));
                node.value.params.insert("rumble_exp".into(), Value::from(RUMBLE_LEGACY_EXP as f64));
            }
        }
        // 3DOF to 2D's gyro inputs are named by the turn each axis is, and its Orientation
        // output is "Orient" - the long name widened the module. Pin names persist with the
        // node; same positions, so wires stay. Idempotent.
        if node.value.module_id == "processing.gyro_3dof" {
            for (pin, name) in node.value.inputs.iter_mut().zip(["", "", "Roll", "Pitch", "Yaw"]) {
                if !name.is_empty() && pin.name.starts_with("Gyro ") {
                    pin.name = name.to_string();
                }
            }
            if let Some(pin) = node.value.outputs.get_mut(5).filter(|p| p.name == "Orientation") {
                pin.name = "Orient".to_string();
            }
        }
        // "Negate" was renamed to "Inverse" (module id unchanged). Only rewrite
        // the stock title — a node the user renamed keeps their name.
        if node.value.module_id == "math.negate" && node.value.display_name == "Negate" {
            node.value.display_name = "Inverse".to_string();
        }
        // RWS Aim's output 0 was renamed "Mouse" → "Mouse Move (XY)". Pin names
        // persist with the node; same position, so wires stay. Its third output
        // ("Flick") came later: appended after the two older pins, so their
        // wires stay too. Idempotent.
        if node.value.module_id == "processing.rws" {
            if let Some(pin) = node.value.outputs.first_mut().filter(|p| p.name == "Mouse") {
                pin.name = flexinput_modules::processing::RWS_MOUSE_OUT_NAME.to_string();
            }
            if node.value.outputs.len() == 2 {
                node.value.outputs.push(PinDescriptor::new(
                    flexinput_modules::processing::RWS_FLICK_OUT_NAME,
                    SignalType::Vec2,
                ));
            }
            // The Map output (an AutoMap bus with the gyro scaled) came after Flick,
            // appended the same way. A node from the builds that had a Vec2 "Gyro" there
            // instead gets the Map pin in its place.
            let map = || PinDescriptor::new(flexinput_modules::processing::RWS_MAP_OUT_NAME, SignalType::AutoMap);
            if node.value.outputs.len() == 3 {
                node.value.outputs.push(map());
            } else if let Some(pin) = node.value.outputs.get_mut(3).filter(|p| p.signal_type != SignalType::AutoMap) {
                *pin = map();
            }
            // The Flick On control input came later still, after Rotation and
            // Flick.
            if node.value.inputs.len() == 2 {
                node.value.inputs.push(PinDescriptor::new(
                    flexinput_modules::processing::RWS_FLICK_ON_IN_NAME,
                    SignalType::Bool,
                ).optional());
            }
            // And the Device input, the bus the Map output hands on.
            if node.value.inputs.len() == 3 {
                node.value.inputs.push(PinDescriptor::new(
                    flexinput_modules::processing::RWS_DEVICE_IN_NAME,
                    SignalType::AutoMap,
                ).optional());
            }
            viewer::migrate_rws_flick_params(&mut node.value.params);
        }
        // Generic-pad stick-click / menu pins → positional names. Applies to
        // ANY device.source (the old ids only ever existed on Generic pads, so
        // a native pad simply has nothing to rewrite). Idempotent.
        if node.value.module_id == "device.source" {
            if let Some(Value::Array(ids)) = node.value.params.get_mut("output_pin_ids") {
                for id in ids.iter_mut() {
                    let Some(new) = id.as_str().and_then(migrate_generic_button_pin) else { continue };
                    *id = Value::String(new.to_string());
                }
            }
        }
        if node.value.module_id == "module.audio_stream_haptics" {
            migrate_asth_eq_span(&mut node.value.params);
        }
        migrate_midi_automap_port(&mut node.value);
        clear_stuck_nav_arms(&mut node.value);
        migrate_mapping_cards(&mut node.value);
        extend_feedback_control_inlets(&mut node.value);
        extend_feedback_control_outlets(&mut node.value);
        if let Some(sp) = node.value.subpatch.as_mut() {
            crate::canvas::node::repair_runaway_items(&mut sp.items);
            crate::canvas::node::repair_runaway_items(&mut sp.overlay_items);
            crate::canvas::node::repair_runaway_items(&mut sp.config_items);
            migrate_loaded_snarl(&mut sp.snarl);
        }
    }
}

/// Audio Stream Haptics' spectrum spanned 40–1253 Hz and spans the wide scale now
/// (40–2000, `automap::WIDE_HZ`), so a band's place along it moved. An EQ saved
/// on the old span (`asth_eq_points`) is moved to `asth_eq_wide` with each point
/// where its pitch now is, and its last gain carried on to the new top. Once:
/// the old key goes.
fn migrate_asth_eq_span(params: &mut std::collections::HashMap<String, Value>) {
    const OLD_TOP_HZ: f32 = 1253.0;
    let Some(old) = params.remove("asth_eq_points") else { return };
    if params.contains_key("asth_eq_wide") {
        return;
    }
    let (lo, hi) = flexinput_core::automap::WIDE_HZ;
    let k = ((OLD_TOP_HZ / lo).ln() / (hi / lo).ln()) as f64;
    let mut pts: Vec<[f64; 2]> = old.as_array().into_iter().flatten()
        .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
        .map(|[x, y]| [x * k, y])
        .collect();
    if let Some(&[x, y]) = pts.last() {
        if x < 1.0 {
            pts.push([1.0, y]);
        }
    }
    params.insert("asth_eq_wide".into(), Value::Array(pts.iter().map(|p| serde_json::json!(p)).collect()));
}

/// Make each inlet's / outlet's `pin_index` equal its POSITION among its peers.
///
/// A sub-patch's outer pins are rebuilt as a dense list from the inlets and
/// outlets in `pin_index` order, but nothing ever renumbered the ports
/// themselves — so deleting a port left the survivors carrying their old
/// numbers. With one outlet still numbered 1 and one declared output pin (index
/// 0), every consumer that matched on the raw number found nothing: the
/// sub-patch's output went dead, while everything INSIDE it kept working. No
/// error anywhere, because each half was doing what it was told.
///
/// Renumbering by position is what the outer pins already assume, so this only
/// closes the gap. Order is preserved, so wires stay on their pins, and it is
/// idempotent — a healthy sub-patch is left exactly as it was.
pub fn renumber_subpatch_ports(snarl: &mut Snarl<NodeData>) {
    for role in ["subpatch.inlet", "subpatch.outlet"] {
        let mut ports: Vec<(usize, NodeId)> = snarl
            .nodes_ids_data()
            .filter(|(_, n)| n.value.module_id == role)
            .map(|(id, n)| {
                let idx = n
                    .value
                    .params
                    .get("pin_index")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(u64::MAX) as usize;
                (idx, id)
            })
            .collect();
        // By stored index, then by node id so two ports sharing a number (or
        // both missing one) still land in a stable order.
        ports.sort_by_key(|(idx, id)| (*idx, id.0));
        for (position, (_, id)) in ports.into_iter().enumerate() {
            if let Some(node) = snarl.get_node_mut(id) {
                node.params.insert("pin_index".into(), Value::from(position as u64));
            }
        }
    }
}

/// Drop a saved capture ARM and the one-shot nav flags from a mapping node.
///
/// An armed capture holds ALL of gamepad nav inert until the gesture latches —
/// that is what stops a pad walking away mid-Learn. The flag is a runtime
/// one-shot, but it lives in `params` and so gets saved: a capture that never
/// latched (an input that never releases, a crash mid-gesture) came back armed,
/// and the widget could not be entered at all, on the canvas or pinned to the
/// config overlay. Sub-patch loads already cleared this
/// (`clear_transient_capture_state`); top-level nodes never did.
///
/// Drafts and `ui_phase` are deliberately left alone: a half-built mapping
/// surviving a reload is the existing behaviour at this level, and only the arm
/// freezes nav.
fn clear_stuck_nav_arms(node: &mut NodeData) {
    const ARMS: &[&str] = &[
        "_nav_capture_armed", "_nav_arm_idle",
        "_lean_left_armed", "_lean_left_arm_idle",
        "_lean_right_armed", "_lean_right_arm_idle",
    ];
    for key in ARMS {
        if node.params.contains_key(*key) {
            node.params.insert((*key).to_string(), Value::Bool(false));
        }
    }
    // One-shot activations, including the MIDI pick row's, plus whether that
    // row was left open.
    let one_shots: Vec<String> = node.params.keys()
        .filter(|k| k.starts_with("_nav_act_"))
        .cloned()
        .collect();
    for key in one_shots {
        node.params.insert(key, Value::Bool(false));
    }
    node.params.remove(crate::canvas::viewer::MIDI_PICK_OPEN);
}

/// The migrations a node's mapping cards get wherever the cards come from: a
/// loaded patch, or a Remapper preset (`.fxremap`) saved by an older build.
/// Add card-level migrations here so both paths pick them up. Idempotent.
pub(crate) fn migrate_mapping_cards(node: &mut NodeData) {
    fold_note_companions_into_notes(node);
    drop_impossible_analog_modes(node);
}

/// A note's velocity and poly aftertouch are part of the note — its strike and
/// its live value — rather than messages of their own, so a mapping card no
/// longer holds them separately. A card saved when they could be picked on their
/// own has each rewritten as the note it belongs to (same channel, same note),
/// dropped when that note is already there; an Analog card stays Analog, where
/// the note now carries the value the old pin did. Every mapping card list is
/// covered: a Remapper's and a Map Action's (legacy bare pin lists too), a Lean
/// section's, a Touch Zones / Virtual Menu zone's. Idempotent.
///
/// Only a pin this rewrite turns into a repeat goes: a list may repeat a pin
/// on purpose — a timed output's "East, 50 ms, East" — and that must load as
/// saved. An output dropped takes its timing entries with it, its gap carried
/// on to the next, so the rest of the sequence keeps its place.
fn fold_note_companions_into_notes(node: &mut NodeData) {
    use flexinput_core::midi::MidiPin;
    let keys: &[&str] = match node.module_id.as_str() {
        "module.remapper" | "module.map_action" => &["mappings"],
        "processing.gyro_3dof" => &["lean_left", "lean_right"],
        "module.touch_zones" | "module.menu" | "module.area_mapper" => &["zone_maps"],
        _ => return,
    };
    /// Fold the list in place; returns the indices dropped.
    fn fold(pins: &mut Vec<Value>) -> Vec<usize> {
        // Each kept pin, and whether the fold made it.
        let mut out: Vec<(Value, bool)> = Vec::with_capacity(pins.len());
        let mut dropped = Vec::new();
        for (i, v) in pins.drain(..).enumerate() {
            let (v, folded) = match v.as_str().and_then(flexinput_core::midi::parse_pin) {
                Some(MidiPin::Velocity { ch, note }) | Some(MidiPin::PolyAftertouch { ch, note }) => {
                    (Value::String(MidiPin::Note { ch, note }.to_id()), true)
                }
                _ => (v, false),
            };
            // A repeat the fold made — this pin folded into one already
            // there, or one already there was folded into this — goes.
            if out.iter().any(|(o, f)| *o == v && (folded || *f)) {
                dropped.push(i);
            } else {
                out.push((v, folded));
            }
        }
        *pins = out.into_iter().map(|(v, _)| v).collect();
        dropped
    }
    for key in keys {
        let Some(Value::Array(cards)) = node.params.get_mut(*key) else { continue };
        for card in cards.iter_mut() {
            match card {
                Value::Array(pins) => {
                    fold(pins);
                }
                Value::Object(m) => {
                    if let Some(Value::Array(pins)) = m.get_mut("in") {
                        fold(pins);
                    }
                    let dropped = match m.get_mut("out") {
                        Some(Value::Array(pins)) => fold(pins),
                        _ => Vec::new(),
                    };
                    drop_out_timing_entries(m, &dropped);
                }
                _ => {}
            }
        }
    }
}

/// Take the timing entries (`out_gap` / `out_dur`) of the outputs at
/// `dropped` (ascending) out of a card. A dropped output's gap is added to the
/// next one's, so what follows starts when it did.
fn drop_out_timing_entries(m: &mut serde_json::Map<String, Value>, dropped: &[usize]) {
    use flexinput_engine::eval::{OUT_DUR_KEY, OUT_GAP_KEY};
    for &i in dropped.iter().rev() {
        if let Some(Value::Array(gaps)) = m.get_mut(OUT_GAP_KEY) {
            if i < gaps.len() {
                let g = gaps.remove(i).as_f64().unwrap_or(0.0);
                if let Some(next) = gaps.get_mut(i) {
                    *next = serde_json::json!(next.as_f64().unwrap_or(0.0) + g);
                }
            }
        }
        if let Some(Value::Array(durs)) = m.get_mut(OUT_DUR_KEY) {
            if i < durs.len() {
                durs.remove(i);
            }
        }
    }
}

/// A Remapper / Map Action card in the Analog press mode needs an analog input
/// to take a magnitude from. Earlier builds offered Analog on any card, so a
/// patch can hold a card of buttons alone set to it; land those on Normal, the
/// same reset the card's own press-mode picker does (the time gap and Hold go
/// with it). Lean and Touch Zones inputs are analog by nature, so their cards
/// are left alone. Idempotent.
fn drop_impossible_analog_modes(node: &mut NodeData) {
    if !matches!(node.module_id.as_str(), "module.remapper" | "module.map_action") {
        return;
    }
    let Some(Value::Array(cards)) = node.params.get_mut("mappings") else { return };
    for card in cards.iter_mut() {
        if flexinput_engine::card_allows_analog_mode(card) {
            continue;
        }
        let Some(m) = card.as_object_mut() else { continue };
        if m.get("mode").and_then(|v| v.as_str()) == Some("analog") {
            m.remove("mode");
            m.remove("window_ms");
            m.remove("sustain");
        }
    }
}

/// MIDI In/Out nodes gained an AutoMap port. Nodes saved before that have only
/// their CC pins: APPEND the port (never insert), so every existing wire keeps
/// its pin index, and keep the id array aligned with the pin list first — the
/// node body and engine both address pins by index. Idempotent.
fn migrate_midi_automap_port(node: &mut NodeData) {
    let dev = node.params.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
    let (outputs, key, pin_id) = match node.module_id.as_str() {
        "device.source" if dev.starts_with("midi_in:") => (true, "output_pin_ids", flexinput_devices::midi::AUTOMAP_OUT_PIN),
        "device.sink" if dev.starts_with("midi_out:") => (false, "input_pin_ids", flexinput_devices::midi::AUTOMAP_IN_PIN),
        _ => return,
    };
    let pins = if outputs { &mut node.outputs } else { &mut node.inputs };
    if pins.iter().any(|p| p.signal_type == SignalType::AutoMap) {
        return;
    }
    pins.push(PinDescriptor::new("Auto-Map", SignalType::AutoMap));
    let n = pins.len();
    let ids = node.params.entry(key.to_string()).or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(ids) = ids {
        ids.resize(n - 1, Value::String(String::new()));
        ids.push(Value::String(pin_id.to_string()));
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use crate::canvas::node::{UiSubPatch, NodeData};
    use std::collections::HashMap;

    #[test]
    fn vigem_id_maps_to_hidmaestro_preserving_instance() {
        assert_eq!(migrate_vigem_device_id("virtual.xinput").as_deref(), Some("virtual.hm.xinput"));
        assert_eq!(migrate_vigem_device_id("virtual.ds4").as_deref(), Some("virtual.hm.ds4"));
        assert_eq!(migrate_vigem_device_id("virtual.xinput.2").as_deref(), Some("virtual.hm.xinput.2"));
        assert_eq!(migrate_vigem_device_id("virtual.ds4.3").as_deref(), Some("virtual.hm.ds4.3"));
    }

    #[test]
    fn non_vigem_ids_are_left_alone() {
        // Already HIDMaestro → no double-migration (idempotent).
        assert_eq!(migrate_vigem_device_id("virtual.hm.xinput"), None);
        assert_eq!(migrate_vigem_device_id("virtual.hm.ds4.1"), None);
        // Other kinds untouched.
        assert_eq!(migrate_vigem_device_id("virtual.keymouse"), None);
        assert_eq!(migrate_vigem_device_id("gilrs:dualsense:0"), None);
        // Prefix-only false positive guard: a longer kind that merely starts
        // with "virtual.ds4" must NOT match.
        assert_eq!(migrate_vigem_device_id("virtual.ds4x"), None);
    }

    /// A patch saved when the Generic layout still used `btn_lstick` &co gets
    /// its `device.source` pin ids rewritten in place — same positions, so
    /// existing wires stay on their pins. Idempotent, recurses into sub-patches,
    /// and leaves non-button ids alone.
    #[test]
    fn migrate_rewrites_legacy_generic_button_pin_ids() {
        fn generic_source() -> NodeData {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::String("sdl:generic:i0".to_string()));
            params.insert("output_pin_ids".to_string(), Value::Array(
                ["left_stick", "btn_south", "btn_lstick", "btn_rstick",
                 "btn_start", "btn_select", "btn_mode", "automap_out"]
                    .iter().map(|s| Value::String(s.to_string())).collect(),
            ));
            NodeData {
                module_id: "device.source".to_string(),
                display_name: "Steam Controller".to_string(),
                category: "Device".to_string(),
                inputs: vec![],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        }
        let ids_of = |n: &NodeData| -> Vec<String> {
            n.params["output_pin_ids"].as_array().unwrap().iter()
                .map(|v| v.as_str().unwrap().to_string()).collect()
        };
        let expected: Vec<String> = ["left_stick", "btn_south", "btn_ls", "btn_rs",
             "btn_start", "btn_back", "btn_guide", "automap_out"]
            .iter().map(|s| s.to_string()).collect();

        let mut snarl: Snarl<NodeData> = Snarl::new();
        let pad = snarl.insert_node(egui::Pos2::ZERO, generic_source());

        let mut inner: Snarl<NodeData> = Snarl::new();
        let nested = inner.insert_node(egui::Pos2::ZERO, generic_source());
        let mut sp = UiSubPatch::default();
        sp.snarl = Box::new(inner);
        let mut host = generic_source();
        host.module_id = "subpatch".to_string();
        host.params.remove("output_pin_ids");
        host.subpatch = Some(Box::new(sp));
        let host_id = snarl.insert_node(egui::pos2(20.0, 0.0), host);

        migrate_loaded_snarl(&mut snarl);
        assert_eq!(ids_of(snarl.get_node(pad).unwrap()), expected);
        let inner_sp = snarl.get_node(host_id).unwrap().subpatch.as_ref().unwrap();
        assert_eq!(ids_of(inner_sp.snarl.get_node(nested).unwrap()), expected);

        // Idempotent: a second pass over already-migrated ids is a no-op.
        migrate_loaded_snarl(&mut snarl);
        assert_eq!(ids_of(snarl.get_node(pad).unwrap()), expected);
    }

    /// Negate → Inverse retitles only nodes still carrying the stock name;
    /// a hand-renamed node keeps the user's title. Recurses into sub-patches.
    #[test]
    fn migrate_retitles_stock_negate_but_not_renamed_nodes() {
        fn negate(display_name: &str) -> NodeData {
            NodeData {
                module_id: "math.negate".to_string(),
                display_name: display_name.to_string(),
                category: "Math".to_string(),
                inputs: vec![],
                outputs: vec![],
                params: HashMap::new(),
                subpatch: None,
                extra: Default::default(),
            }
        }

        let mut snarl: Snarl<NodeData> = Snarl::new();
        let stock  = snarl.insert_node(egui::Pos2::ZERO, negate("Negate"));
        let custom = snarl.insert_node(egui::pos2(10.0, 0.0), negate("Flip Trigger"));

        let mut inner: Snarl<NodeData> = Snarl::new();
        let nested = inner.insert_node(egui::Pos2::ZERO, negate("Negate"));
        let mut sp = UiSubPatch::default();
        sp.snarl = Box::new(inner);
        let mut host = negate("Host");
        host.module_id = "subpatch".to_string();
        host.subpatch = Some(Box::new(sp));
        let host_id = snarl.insert_node(egui::pos2(20.0, 0.0), host);

        migrate_loaded_snarl(&mut snarl);

        assert_eq!(snarl.get_node(stock).unwrap().display_name, "Inverse");
        assert_eq!(snarl.get_node(custom).unwrap().display_name, "Flip Trigger");
        let inner_sp = snarl.get_node(host_id).unwrap().subpatch.as_ref().unwrap();
        assert_eq!(inner_sp.snarl.get_node(nested).unwrap().display_name, "Inverse");
    }

    /// RWS Aim nodes saved with the old "Mouse" output name are renamed in place
    /// (Stick untouched), gain the later Flick output after it and the Flick On
    /// input after their two, and trade the old flick checkbox for an output
    /// mode; a second pass is a no-op.
    #[test]
    fn migrate_renames_rws_mouse_output() {
        use flexinput_modules::processing::{RWS_DEVICE_IN_NAME, RWS_FLICK_ON_IN_NAME, RWS_FLICK_OUT_NAME, RWS_MAP_OUT_NAME, RWS_MOUSE_OUT_NAME};
        let rws = |flick: Option<bool>, out: Option<&str>| NodeData {
            module_id: "processing.rws".to_string(),
            display_name: "RWS Aim".to_string(),
            category: "Processing".to_string(),
            inputs: vec![
                PinDescriptor::new("Rotation", SignalType::Vec2),
                PinDescriptor::new("Flick", SignalType::Vec2),
            ],
            outputs: vec![
                PinDescriptor::new("Mouse", SignalType::Vec2),
                PinDescriptor::new("Stick", SignalType::Vec2),
            ],
            params: flick.map(|f| ("flick_enabled".to_string(), Value::Bool(f)))
                .into_iter()
                .chain(out.map(|o| ("flick_output".to_string(), Value::String(o.into()))))
                .collect(),
            subpatch: None,
            extra: Default::default(),
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let id = snarl.insert_node(egui::Pos2::ZERO, rws(Some(true), None));
        let names = |s: &Snarl<NodeData>| -> (Vec<String>, Vec<String>) {
            let n = s.get_node(id).unwrap();
            (n.inputs.iter().map(|p| p.name.clone()).collect(), n.outputs.iter().map(|p| p.name.clone()).collect())
        };

        for _ in 0..2 {
            migrate_loaded_snarl(&mut snarl);
            let (ins, outs) = names(&snarl);
            assert_eq!(outs, [RWS_MOUSE_OUT_NAME, "Stick", RWS_FLICK_OUT_NAME, RWS_MAP_OUT_NAME]);
            assert_eq!(ins, ["Rotation", "Flick", RWS_FLICK_ON_IN_NAME, RWS_DEVICE_IN_NAME]);
        }

        // The old flick checkbox becomes an output mode: ticked with the merged
        // output → both outputs; unticked → the pin-only default (inert while the
        // pin is unwired); a pin mode picked since is kept.
        for (flick, out, want) in [
            (Some(true), None, "both"),
            (Some(true), Some("main"), "both"),
            (Some(false), None, "mouse"),
            (Some(true), Some("stick"), "stick"),
        ] {
            let mut s: Snarl<NodeData> = Snarl::new();
            let id = s.insert_node(egui::Pos2::ZERO, rws(flick, out));
            migrate_loaded_snarl(&mut s);
            let p = &s.get_node(id).unwrap().params;
            assert_eq!(p.get("flick_output"), Some(&Value::String(want.into())), "{flick:?} {out:?}");
            assert!(!p.contains_key("flick_enabled"));
        }
    }

    /// A saved capture arm freezes gamepad nav on load — the widget can't be
    /// entered at all — so loading clears it, along with the one-shot nav flags
    /// and the MIDI row's open state. Drafts and the phase stay.
    #[test]
    fn migrate_clears_a_stuck_capture_arm() {
        let mut params = HashMap::new();
        params.insert("_nav_capture_armed".to_string(), Value::Bool(true));
        params.insert("_nav_act_midi_add_in".to_string(), Value::Bool(true));
        params.insert("_midi_pick_open".to_string(), Value::Bool(true));
        params.insert("ui_phase".to_string(), Value::from("ready_to_learn"));
        params.insert("draft_input".to_string(), serde_json::json!(["btn_south"]));
        let node = NodeData {
            module_id: "module.remapper".to_string(),
            display_name: "Remapper".to_string(),
            category: "AutoMap".to_string(),
            inputs: vec![],
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let id = snarl.insert_node(egui::Pos2::ZERO, node);
        migrate_loaded_snarl(&mut snarl);
        let n = snarl.get_node(id).unwrap();
        assert_eq!(n.params["_nav_capture_armed"], Value::Bool(false));
        assert_eq!(n.params["_nav_act_midi_add_in"], Value::Bool(false));
        assert!(!n.params.contains_key("_midi_pick_open"));
        assert_eq!(n.params["ui_phase"], Value::from("ready_to_learn"), "the phase is left alone");
        assert_eq!(n.params["draft_input"], serde_json::json!(["btn_south"]), "so is the draft");
    }

    /// A MIDI node saved before AutoMap ports gets its port APPENDED: existing
    /// CC pins keep their indices (so wires stay put), ids stay aligned, and a
    /// second pass changes nothing. Gamepad sources are left alone.
    #[test]
    fn migrate_appends_an_automap_port_to_legacy_midi_nodes() {
        fn midi_node(module_id: &str, device_id: &str, pins: &[&str]) -> NodeData {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(device_id));
            let ids = Value::Array(pins.iter().map(|p| Value::from(*p)).collect());
            let descs: Vec<PinDescriptor> = pins.iter().map(|p| PinDescriptor::new(*p, SignalType::Float)).collect();
            let is_source = module_id == "device.source";
            params.insert(if is_source { "output_pin_ids" } else { "input_pin_ids" }.to_string(), ids);
            NodeData {
                module_id: module_id.to_string(),
                display_name: "MIDI".to_string(),
                category: "Device".to_string(),
                inputs: if is_source { vec![] } else { descs.clone() },
                outputs: if is_source { descs } else { vec![] },
                params,
                subpatch: None,
                extra: Default::default(),
            }
        }
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let src = snarl.insert_node(egui::Pos2::ZERO, midi_node("device.source", "midi_in:0", &["cc_7", "cc_1"]));
        let sink = snarl.insert_node(egui::pos2(10.0, 0.0), midi_node("device.sink", "midi_out:2", &["cc_74"]));
        let pad = snarl.insert_node(egui::pos2(20.0, 0.0), midi_node("device.source", "gilrs:xinput:0", &["btn_south"]));

        for _ in 0..2 {
            migrate_loaded_snarl(&mut snarl);
            let s = snarl.get_node(src).unwrap();
            assert_eq!(s.outputs.len(), 3);
            assert_eq!(s.outputs[2].signal_type, SignalType::AutoMap);
            assert_eq!(s.params["output_pin_ids"], serde_json::json!(["cc_7", "cc_1", "automap_out"]));
            let k = snarl.get_node(sink).unwrap();
            assert_eq!(k.inputs.len(), 2);
            assert_eq!(k.params["input_pin_ids"], serde_json::json!(["cc_74", "automap_in"]));
            assert_eq!(snarl.get_node(pad).unwrap().outputs.len(), 1, "gamepads untouched");
        }
    }

    /// A saved Feedback Control gains the inlets it doesn't have, after its own,
    /// and only once.
    #[test]
    fn a_saved_feedback_control_gains_the_new_inlets() {
        use flexinput_core::automap::FEEDBACK_INLET_PINS;
        let mut node = NodeData {
            module_id: "module.feedback_control".to_string(),
            display_name: "Feedback Control".to_string(),
            category: "AutoMap".to_string(),
            inputs: vec![
                PinDescriptor::new("Device", SignalType::AutoMap),
                PinDescriptor::new(FEEDBACK_INLET_PINS[0].display_name, SignalType::Float),
            ],
            outputs: vec![],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        };
        for _ in 0..2 {
            extend_feedback_control_inlets(&mut node);
            assert_eq!(node.inputs.len(), FEEDBACK_INLET_PINS.len() + 1);
        }
        for (pin, want) in node.inputs[1..].iter().zip(FEEDBACK_INLET_PINS) {
            assert_eq!(pin.name, want.display_name);
        }
        assert_eq!(node.inputs.last().unwrap().name, "Trackpad R: Pitch (Hz)");
    }

    /// And the same for its outlets: a node saved when the only taps were rumble
    /// and the light bar gains every feedback pin a virtual pad publishes.
    #[test]
    fn a_saved_feedback_control_gains_the_new_outlets() {
        use flexinput_core::automap::FEEDBACK_OUTLET_PINS;
        let mut node = NodeData {
            module_id: "module.feedback_control".to_string(),
            display_name: "Feedback Control".to_string(),
            category: "AutoMap".to_string(),
            inputs: vec![PinDescriptor::new("Device", SignalType::AutoMap)],
            outputs: vec![
                PinDescriptor::new("AutoMap", SignalType::AutoMap),
                PinDescriptor::new("Rumble (strong)", SignalType::Float),
                PinDescriptor::new("Rumble (weak)", SignalType::Float),
                PinDescriptor::new("Light Bar R", SignalType::Float),
                PinDescriptor::new("Light Bar G", SignalType::Float),
                PinDescriptor::new("Light Bar B", SignalType::Float),
            ],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        };
        for _ in 0..2 {
            extend_feedback_control_outlets(&mut node);
            assert_eq!(node.outputs.len(), FEEDBACK_OUTLET_PINS.len() + 1);
        }
        // The five taps it had are untouched, in their original slots, wire and all.
        for (pin, want) in node.outputs[1..].iter().zip(FEEDBACK_OUTLET_PINS) {
            assert_eq!(pin.name, want.display_name);
        }
        assert_eq!(node.outputs[1].name, "Rumble (strong)");
        assert_eq!(node.outputs.last().unwrap().name, "HD Rumble R: Frequency");
    }

    /// A Steam Controller node saved when its grips took a DualSense's `hd*` pins:
    /// each input becomes its own grip pin in its slot, wire and all; a pad that
    /// still has those pins keeps them.
    #[test]
    fn a_steam_controllers_saved_grip_inputs_take_their_own_names_in_place() {
        let pin = |id: &str| flexinput_devices::DevicePin {
            id: id.to_string(), display_name: format!("{id} name"), signal_type: SignalType::Float,
        };
        let device = |id: &str, inputs: &[&str]| flexinput_devices::PhysicalDevice {
            id: id.to_string(),
            display_name: "Pad".to_string(),
            kind: flexinput_devices::ControllerKind::Generic,
            outputs: vec![],
            inputs: inputs.iter().map(|i| pin(i)).collect(),
            instance_path: None,
            vid: None,
            pid: None,
        };
        let saved = |dev: &str| {
            let ids = ["rumble_strong", "hd_l_amp", "hd_l_freq", "hd2_r_freq"];
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(dev));
            params.insert("input_pin_ids".to_string(), serde_json::json!(ids));
            NodeData {
                module_id: "device.source".to_string(),
                display_name: "Pad".to_string(),
                category: "Device".to_string(),
                inputs: ids.iter().map(|i| PinDescriptor::new(*i, SignalType::Float)).collect(),
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let steam = snarl.insert_node(egui::Pos2::ZERO, saved("sdl:generic:steam"));
        let ds = snarl.insert_node(egui::pos2(10.0, 0.0), saved("sdl:dualsense:a"));
        let knob = snarl.insert_node(egui::pos2(20.0, 0.0), NodeData {
            module_id: "module.knob".into(),
            display_name: "Knob".into(),
            category: "Test".into(),
            inputs: vec![],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        });
        snarl.connect(OutPinId { node: knob, output: 0 }, InPinId { node: steam, input: 2 });

        let pad = device("sdl:generic:steam", &["rumble_strong", "grip_l_amp", "grip_l_freq", "grip2_r_freq"]);
        assert!(sync_device_node_pins(&mut snarl, &pad));
        let n = snarl.get_node(steam).unwrap();
        assert_eq!(n.params["input_pin_ids"], serde_json::json!(["rumble_strong", "grip_l_amp", "grip_l_freq", "grip2_r_freq"]));
        assert_eq!(n.inputs[2].name, "grip_l_freq name");
        assert_eq!(n.inputs.len(), 4, "renamed, not added");
        assert!(snarl.wires().any(|(o, i)| o.node == knob && i == InPinId { node: steam, input: 2 }), "the wire stays");
        assert!(!sync_device_node_pins(&mut snarl, &pad), "once");

        let dualsense = device("sdl:dualsense:a", &["rumble_strong", "hd_l_amp", "hd_l_freq", "hd2_r_freq"]);
        assert!(!sync_device_node_pins(&mut snarl, &dualsense));
        assert_eq!(snarl.get_node(ds).unwrap().params["input_pin_ids"][1], "hd_l_amp");
    }

    /// An Audio Stream Haptics EQ saved on the 40–1253 Hz span: each point moves to
    /// where its pitch is on the wide scale, the last gain runs on to the new top,
    /// and it happens once.
    #[test]
    fn an_asth_eq_moves_onto_the_wide_span_once() {
        let mut params = HashMap::new();
        params.insert("asth_eq_points".to_string(), serde_json::json!([[0.0, 0.2], [0.5, 0.9], [1.0, 0.4]]));
        migrate_asth_eq_span(&mut params);
        assert!(!params.contains_key("asth_eq_points"));
        let pts: Vec<[f32; 2]> = params["asth_eq_wide"].as_array().unwrap().iter()
            .map(|p| [p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32]).collect();
        let old_hz = |x: f32| 40.0 * (1253.0f32 / 40.0).powf(x);
        let wide = flexinput_core::automap::PitchScale::Wide;
        assert_eq!(pts.len(), 4);
        for (i, x) in [0.0f32, 0.5, 1.0].into_iter().enumerate() {
            assert!((wide.hz(pts[i][0]) - old_hz(x)).abs() < 1.0, "point {i} keeps its pitch");
        }
        assert_eq!(pts[3], [1.0, 0.4], "the last gain carried to the top");
        let once = params.clone();
        migrate_asth_eq_span(&mut params);
        assert_eq!(params, once);
    }

    /// A saved node gains the inputs its pad has since, after the ones it has, and
    /// its outputs' current names, once; another pad's node doesn't.
    #[test]
    fn a_saved_device_node_catches_up_with_its_pads_pins() {
        let node = |dev: &str| {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(dev));
            params.insert("input_pin_ids".to_string(), serde_json::json!(["rumble_strong"]));
            params.insert("output_pin_ids".to_string(), serde_json::json!(["btn_misc5"]));
            NodeData {
                module_id: "device.source".to_string(),
                display_name: "Pad".to_string(),
                category: "Device".to_string(),
                inputs: vec![PinDescriptor::new("Rumble (strong)", SignalType::Float)],
                outputs: vec![PinDescriptor::new("Misc 5", SignalType::Bool)],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        };
        let pin = |id: &str, ty| flexinput_devices::DevicePin {
            id: id.to_string(), display_name: id.to_string(), signal_type: ty,
        };
        let device = flexinput_devices::PhysicalDevice {
            id: "sdl:generic:a".to_string(),
            display_name: "Pad".to_string(),
            kind: flexinput_devices::ControllerKind::Generic,
            outputs: vec![
                flexinput_devices::DevicePin {
                    id: "btn_misc5".to_string(),
                    display_name: "Grip sens L".to_string(),
                    signal_type: SignalType::Bool,
                },
                pin("touch1_pressure", SignalType::Float),
            ],
            inputs: vec![pin("rumble_strong", SignalType::Float), pin("tp_l_click", SignalType::Bool)],
            instance_path: None,
            vid: None,
            pid: None,
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let ours = snarl.insert_node(egui::Pos2::ZERO, node("sdl:generic:a"));
        let other = snarl.insert_node(egui::pos2(10.0, 0.0), node("sdl:generic:b"));

        assert!(sync_device_node_pins(&mut snarl, &device));
        let n = snarl.get_node(ours).unwrap();
        assert_eq!(n.params["input_pin_ids"], serde_json::json!(["rumble_strong", "tp_l_click"]));
        assert_eq!(n.inputs.len(), 2);
        assert_eq!(n.inputs[1].signal_type, SignalType::Bool);
        assert_eq!(n.outputs[0].name, "Grip sens L");
        assert_eq!(n.params["output_pin_ids"], serde_json::json!(["btn_misc5", "touch1_pressure"]));
        assert_eq!(n.outputs[1].signal_type, SignalType::Float);
        let o = snarl.get_node(other).unwrap();
        assert_eq!((o.inputs.len(), o.outputs[0].name.as_str()), (1, "Misc 5"));
        assert!(!sync_device_node_pins(&mut snarl, &device), "nothing left to do");
    }

    /// A pin a pad gained goes where the pad lists it - the touch fields as sticks after
    /// the D-pad - and the wires of the pins after it stay on their own pins.
    #[test]
    fn a_saved_device_nodes_new_output_goes_where_the_pad_lists_it() {
        let pin = |id: &str, ty| flexinput_devices::DevicePin { id: id.to_string(), display_name: id.to_string(), signal_type: ty };
        let v = SignalType::Vec2;
        let mut params = HashMap::new();
        params.insert("device_id".to_string(), Value::from("sdl:ds:a"));
        params.insert("output_pin_ids".to_string(), serde_json::json!(["left_stick", "dpad", "btn_south"]));
        let pad = NodeData {
            module_id: "device.source".to_string(),
            display_name: "Pad".to_string(),
            category: "Device".to_string(),
            inputs: vec![],
            outputs: vec![
                PinDescriptor::new("left_stick", v),
                PinDescriptor::new("dpad", v),
                PinDescriptor::new("btn_south", SignalType::Bool),
            ],
            params,
            subpatch: None,
            extra: Default::default(),
        };
        let sink = NodeData {
            module_id: "math.add".to_string(),
            display_name: "Add".to_string(),
            category: "Math".to_string(),
            inputs: vec![PinDescriptor::new("a", v), PinDescriptor::new("b", SignalType::Bool)],
            outputs: vec![],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        };
        let device = flexinput_devices::PhysicalDevice {
            id: "sdl:ds:a".to_string(),
            display_name: "Pad".to_string(),
            kind: flexinput_devices::ControllerKind::Generic,
            outputs: vec![
                pin("left_stick", v),
                pin("dpad", v),
                pin("touch1_xy", v),
                pin("touch2_xy", v),
                pin("btn_south", SignalType::Bool),
            ],
            inputs: vec![],
            instance_path: None,
            vid: None,
            pid: None,
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let p = snarl.insert_node(egui::Pos2::ZERO, pad);
        let s = snarl.insert_node(egui::pos2(10.0, 0.0), sink);
        snarl.connect(OutPinId { node: p, output: 1 }, InPinId { node: s, input: 0 });
        snarl.connect(OutPinId { node: p, output: 2 }, InPinId { node: s, input: 1 });
        assert!(sync_device_node_pins(&mut snarl, &device));
        let n = snarl.get_node(p).unwrap();
        assert_eq!(n.params["output_pin_ids"], serde_json::json!(["left_stick", "dpad", "touch1_xy", "touch2_xy", "btn_south"]));
        assert_eq!(n.outputs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["left_stick", "dpad", "touch1_xy", "touch2_xy", "btn_south"]);
        let wires: Vec<(usize, usize)> = snarl.wires().map(|(o, i)| (o.output, i.input)).collect();
        assert!(wires.contains(&(1, 0)), "the D-pad's wire stays on the D-pad: {wires:?}");
        assert!(wires.contains(&(4, 1)), "South's wire moves with South: {wires:?}");
        assert_eq!(wires.len(), 2);
    }

    /// A Steam Controller's saved patch follows the pad from SDL's Misc slots to
    /// the names its own reader uses: the ports of its node and the cards of the
    /// nodes that read THAT pad — including inside a sub-patch the pad feeds —
    /// while another pad's Misc buttons, which are genuinely its own, are left
    /// exactly where they were.
    #[test]
    fn a_steam_pads_saved_misc_pins_follow_the_pad() {
        let source = |dev: &str, pins: &[&str]| {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(dev));
            params.insert("input_pin_ids".to_string(), serde_json::json!([]));
            params.insert("output_pin_ids".to_string(),
                serde_json::json!(pins.iter().map(|p| Value::from(*p)).collect::<Vec<_>>()));
            NodeData {
                module_id: "device.source".to_string(),
                display_name: "Pad".to_string(),
                category: "Device".to_string(),
                inputs: vec![PinDescriptor::new("Feedback", SignalType::AutoMap)],
                outputs: pins.iter().map(|p| PinDescriptor::new(*p, SignalType::Bool)).collect(),
                params,
                subpatch: None,
                extra: Default::default(),
            }
        };
        let card_node = |module: &str, key: &str, cards: &str| {
            let mut params = HashMap::new();
            params.insert(key.to_string(), serde_json::from_str(cards).unwrap());
            NodeData {
                module_id: module.to_string(),
                display_name: "Map".to_string(),
                category: "Mapping".to_string(),
                inputs: vec![PinDescriptor::new("In", SignalType::AutoMap)],
                outputs: vec![PinDescriptor::new("Out", SignalType::Bool)],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        };
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let steam = snarl.insert_node(egui::Pos2::ZERO,
            source("sdl:generic:triton", &["btn_misc1", "btn_misc5", "automap_out"]));
        let other = snarl.insert_node(egui::pos2(10.0, 0.0),
            source("sdl:generic:vader", &["btn_misc1", "automap_out"]));
        let r_steam = snarl.insert_node(egui::pos2(0.0, 10.0),
            card_node("module.remapper", "mappings",
                r#"[{"in":["btn_misc1","btn_misc5"],"out":["btn_south"]}]"#));
        // Map Action's legacy form: a bare list of its inputs.
        let m_steam = snarl.insert_node(egui::pos2(5.0, 10.0),
            card_node("module.map_action", "mappings", r#"["btn_misc2"]"#));
        let r_other = snarl.insert_node(egui::pos2(10.0, 10.0),
            card_node("module.remapper", "mappings", r#"[{"in":["btn_misc1"],"out":["btn_south"]}]"#));
        // A sub-patch the Steam pad feeds: its cards can only be attributed to
        // the pad from outside, where the inlet's wire is.
        let mut inner: Snarl<NodeData> = Snarl::new();
        let r_inner = inner.insert_node(egui::Pos2::ZERO,
            card_node("module.remapper", "mappings", r#"[{"in":["btn_misc3"],"out":["key_a"]}]"#));
        let mut sp = UiSubPatch::default();
        sp.snarl = Box::new(inner);
        let mut host = card_node("subpatch", "mappings", "[]");
        host.params.remove("mappings");
        host.subpatch = Some(Box::new(sp));
        let host_id = snarl.insert_node(egui::pos2(20.0, 10.0), host);
        let wire = |s: NodeId, d: NodeId, snarl: &mut Snarl<NodeData>|
            snarl.connect(OutPinId { node: s, output: 0 }, InPinId { node: d, input: 0 });
        wire(steam, r_steam, &mut snarl);
        wire(steam, m_steam, &mut snarl);
        wire(other, r_other, &mut snarl);
        wire(steam, host_id, &mut snarl);

        assert!(migrate_steam_pad_pins(&mut snarl, "sdl:generic:triton", false));
        let cards = |snarl: &Snarl<NodeData>, id| snarl.get_node(id).unwrap().params["mappings"].clone();
        assert_eq!(cards(&snarl, r_steam),
            serde_json::json!([{"in":["btn_capture","btn_grip_l"],"out":["btn_south"]}]),
            "the three-dot button is Capture and the grip is a grip");
        assert_eq!(cards(&snarl, m_steam), serde_json::json!(["btn_touchpad2"]), "the legacy form too");
        assert_eq!(cards(&snarl, r_other),
            serde_json::json!([{"in":["btn_misc1"],"out":["btn_south"]}]),
            "another pad's Misc button is its own");
        assert_eq!(cards(&snarl.get_node(host_id).unwrap().subpatch.as_ref().unwrap().snarl, r_inner),
            serde_json::json!([{"in":["btn_cap_l"],"out":["key_a"]}]), "and inside a sub-patch it reads");
        assert_eq!(snarl.get_node(steam).unwrap().params["output_pin_ids"],
            serde_json::json!(["btn_capture", "btn_grip_l", "automap_out"]), "ports rename in place");
        assert_eq!(snarl.get_node(other).unwrap().params["output_pin_ids"],
            serde_json::json!(["btn_misc1", "automap_out"]));
        assert!(!migrate_steam_pad_pins(&mut snarl, "sdl:generic:triton", false), "once is enough");
        // A pad this patch doesn't read rewrites nothing.
        assert!(!migrate_steam_pad_pins(&mut snarl, "sdl:generic:nobody", false));

        // A Misc pin named only inside a sub-patch is still found: the pre-scan
        // looks inside, rather than stopping at the host node.
        let mut outer: Snarl<NodeData> = Snarl::new();
        let pad = outer.insert_node(egui::Pos2::ZERO, source("sdl:generic:triton", &["automap_out"]));
        let mut deep_snarl: Snarl<NodeData> = Snarl::new();
        let deep = deep_snarl.insert_node(egui::Pos2::ZERO,
            card_node("module.remapper", "mappings", r#"[{"in":["btn_misc6"],"out":["key_b"]}]"#));
        let mut deep_sp = UiSubPatch::default();
        deep_sp.snarl = Box::new(deep_snarl);
        let mut deep_host = card_node("subpatch", "mappings", "[]");
        deep_host.params.remove("mappings");
        deep_host.subpatch = Some(Box::new(deep_sp));
        let deep_host_id = outer.insert_node(egui::pos2(10.0, 0.0), deep_host);
        wire(pad, deep_host_id, &mut outer);
        assert!(migrate_steam_pad_pins(&mut outer, "sdl:generic:triton", false), "found inside the sub-patch");
        assert_eq!(cards(&outer.get_node(deep_host_id).unwrap().subpatch.as_ref().unwrap().snarl, deep),
            serde_json::json!([{"in":["btn_grip_r"],"out":["key_b"]}]));
        // Another generic pad's own Misc ports are nothing to rewrite, so a patch
        // holding nothing else costs the per-frame caller no walk at all.
        let mut others: Snarl<NodeData> = Snarl::new();
        others.insert_node(egui::Pos2::ZERO,
            source("sdl:generic:vader", &["btn_misc1", "btn_misc2", "automap_out"]));
        assert!(!snarl_names_steam_misc(&others, "sdl:generic:triton"));
    }

    /// A velocity or aftertouch pin saved on a card becomes the note it belongs
    /// to — the note carries both now — without duplicating a note already there.
    #[test]
    fn loading_folds_a_notes_velocity_and_aftertouch_into_the_note() {
        let mut params = HashMap::new();
        params.insert("mappings".to_string(), serde_json::json!([
            { "in": ["midi:vel:2:60"], "out": ["btn_south"] },
            { "in": ["midi:note:2:60", "midi:pat:2:60"], "out": ["right_trigger"], "mode": "analog" },
            { "in": ["btn_east"], "out": ["midi:pat:1:64"], "mode": "analog" },
        ]));
        let mut node = NodeData {
            module_id: "module.remapper".to_string(),
            display_name: "Remapper".to_string(),
            category: "Module".to_string(),
            inputs: vec![],
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        };
        fold_note_companions_into_notes(&mut node);
        let cards = node.params["mappings"].as_array().unwrap().clone();
        assert_eq!(cards[0]["in"], serde_json::json!(["midi:note:2:60"]));
        assert_eq!(cards[1]["in"], serde_json::json!(["midi:note:2:60"]), "no duplicate note");
        assert_eq!(cards[1]["mode"], "analog");
        assert_eq!(cards[2]["out"], serde_json::json!(["midi:note:1:64"]));
    }

    /// Only a repeat the fold makes is dropped: a timed output that presses
    /// the same button twice loads as saved, and an output folded away takes
    /// its timing with it, its gap carried on.
    #[test]
    fn loading_keeps_a_repeated_output_and_its_timing() {
        let mut params = HashMap::new();
        params.insert("mappings".to_string(), serde_json::json!([
            { "in": ["btn_east"], "out": ["btn_east", "btn_east"], "out_gap": [0.0, 1.0], "out_dur": [10.0, 10.0] },
            { "in": ["btn_south"], "out": ["midi:pat:1:64", "midi:note:1:64", "key_a"],
              "out_gap": [0.0, 20.0, 30.0], "out_dur": [null, 5.0, 7.0] },
        ]));
        let mut node = NodeData {
            module_id: "module.remapper".to_string(),
            display_name: "Remapper".to_string(),
            category: "Module".to_string(),
            inputs: vec![],
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        };
        fold_note_companions_into_notes(&mut node);
        let cards = node.params["mappings"].as_array().unwrap().clone();
        assert_eq!(cards[0]["out"], serde_json::json!(["btn_east", "btn_east"]));
        assert_eq!(cards[0]["out_gap"], serde_json::json!([0.0, 1.0]));
        assert_eq!(cards[0]["out_dur"], serde_json::json!([10.0, 10.0]));
        assert_eq!(cards[1]["out"], serde_json::json!(["midi:note:1:64", "key_a"]));
        assert_eq!(cards[1]["out_gap"], serde_json::json!([0.0, 50.0]), "key_a still starts at 50 ms");
        assert_eq!(cards[1]["out_dur"], serde_json::json!([null, 7.0]));
    }

    /// A card of buttons alone can't be Analog: loading switches it to Normal
    /// (clearing the time gap it carried), and leaves every card that has an
    /// analog input — or isn't Analog — exactly as it was.
    #[test]
    fn loading_drops_analog_mode_from_cards_without_an_analog_input() {
        let mut params = HashMap::new();
        params.insert("mappings".to_string(), serde_json::json!([
            { "in": ["btn_south"], "out": ["key_a"], "mode": "analog", "window_ms": 200.0 },
            { "in": ["btn_l1", "left_stick_up"], "out": ["key_w"], "mode": "analog" },
            { "in": ["midi:cc:1:7"], "out": ["right_trigger"], "mode": "analog" },
            { "in": ["btn_east"], "out": ["key_b"], "mode": "long", "window_ms": 300.0 },
        ]));
        let mut node = NodeData {
            module_id: "module.remapper".to_string(),
            display_name: "Remapper".to_string(),
            category: "Module".to_string(),
            inputs: vec![],
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        };
        drop_impossible_analog_modes(&mut node);
        let cards = node.params["mappings"].as_array().unwrap().clone();
        assert_eq!(cards[0], serde_json::json!({ "in": ["btn_south"], "out": ["key_a"] }));
        assert_eq!(cards[1]["mode"], "analog");
        assert_eq!(cards[2]["mode"], "analog");
        assert_eq!(cards[3]["mode"], "long");
        assert_eq!(cards[3]["window_ms"], 300.0);
    }

    /// An Average saved with a tick count loads with its window in ms, also
    /// inside a sub-patch, and without the old param lingering to confuse it.
    #[test]
    fn migrate_turns_averages_tick_count_into_milliseconds() {
        let average = || NodeData {
            module_id: "module.average".to_string(),
            display_name: "Average".to_string(),
            category: "Processing".to_string(),
            inputs: vec![],
            outputs: vec![],
            params: HashMap::from([("buf_size".to_string(), Value::from(100.0))]),
            subpatch: None,
            extra: Default::default(),
        };
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inner_id = inner.insert_node(egui::Pos2::ZERO, average());
        let mut sp = UiSubPatch::default();
        sp.snarl = Box::new(inner);
        let mut host = average();
        host.module_id = "subpatch".to_string();
        host.subpatch = Some(Box::new(sp));
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let top = snarl.insert_node(egui::Pos2::ZERO, average());
        let host_id = snarl.insert_node(egui::pos2(10.0, 0.0), host);
        migrate_loaded_snarl(&mut snarl);
        let check = |n: &NodeData| {
            assert_eq!(n.params.get("window_ms").and_then(|v| v.as_f64()), Some(50.0));
            assert!(!n.params.contains_key("buf_size"));
        };
        check(snarl.get_node(top).unwrap());
        check(snarl.get_node(host_id).unwrap().subpatch.as_ref().unwrap().snarl.get_node(inner_id).unwrap());
    }

    #[test]
    fn migrate_loaded_snarl_rewrites_device_nodes_and_subpatches() {
        fn device_node(module_id: &str, device_id: &str) -> NodeData {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(device_id));
            NodeData {
                module_id: module_id.to_string(),
                display_name: "Dev".to_string(),
                category: "Device".to_string(),
                inputs: vec![],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        }

        let mut snarl: Snarl<NodeData> = Snarl::new();
        snarl.insert_node(egui::Pos2::ZERO, device_node("device.sink", "virtual.xinput"));
        snarl.insert_node(egui::pos2(10.0, 0.0), device_node("device.source", "virtual.ds4.1"));
        // Untouched kinds.
        snarl.insert_node(egui::pos2(20.0, 0.0), device_node("device.sink", "virtual.keymouse"));

        // A sub-patch holding a nested ViGEm sink — must also migrate.
        let mut inner: Snarl<NodeData> = Snarl::new();
        inner.insert_node(egui::Pos2::ZERO, device_node("device.sink", "virtual.ds4"));
        let mut sp = UiSubPatch::default();
        sp.snarl = Box::new(inner);
        let mut host = device_node("subpatch", "");
        host.subpatch = Some(Box::new(sp));
        let host_id = snarl.insert_node(egui::pos2(30.0, 0.0), host);

        migrate_loaded_snarl(&mut snarl);

        let ids: Vec<String> = snarl
            .nodes_ids_data()
            .filter_map(|(_, n)| n.value.params.get("device_id").and_then(|v| v.as_str()).map(String::from))
            .collect();
        assert!(ids.contains(&"virtual.hm.xinput".to_string()), "xinput sink migrated");
        assert!(ids.contains(&"virtual.hm.ds4.1".to_string()), "ds4 source migrated w/ instance");
        assert!(ids.contains(&"virtual.keymouse".to_string()), "keymouse untouched");

        // Nested sub-patch sink migrated.
        let host_node = snarl.get_node(host_id).expect("host present");
        let inner_sp = host_node.subpatch.as_ref().expect("subpatch present");
        let inner_id = inner_sp
            .snarl
            .nodes_ids_data()
            .find_map(|(_, n)| n.value.params.get("device_id").and_then(|v| v.as_str()).map(String::from))
            .expect("inner device node present");
        assert_eq!(inner_id, "virtual.hm.ds4", "nested ds4 sink migrated");
    }

    /// A virtual gamepad sink saved before rumble became configurable (no
    /// rumble params) is backfilled with the legacy shaping on load, so the
    /// patch keeps its old feel. keymouse sinks and pads that already carry
    /// rumble params are left untouched.
    #[test]
    fn migrate_backfills_legacy_rumble_on_old_virtual_pads() {
        use header_controls::{RUMBLE_LEGACY_EXP, RUMBLE_LEGACY_FLOOR};

        fn sink(device_id: &str) -> NodeData {
            let mut params = HashMap::new();
            params.insert("device_id".to_string(), Value::from(device_id));
            NodeData {
                module_id: "device.sink".to_string(),
                display_name: "Dev".to_string(),
                category: "Device".to_string(),
                inputs: vec![],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            }
        }

        let mut snarl: Snarl<NodeData> = Snarl::new();
        // Old pad: HIDMaestro id, no rumble params → should be backfilled.
        let old_pad = snarl.insert_node(egui::Pos2::ZERO, sink("virtual.hm.xinput"));
        // keymouse: never gets rumble params.
        let km = snarl.insert_node(egui::pos2(10.0, 0.0), sink("virtual.keymouse"));
        // Already-tuned pad: explicit rumble_floor must be preserved, not clobbered.
        let mut tuned = sink("virtual.hm.ds4");
        tuned.params.insert("rumble_floor".into(), Value::from(0.8_f64));
        let tuned_id = snarl.insert_node(egui::pos2(20.0, 0.0), tuned);

        migrate_loaded_snarl(&mut snarl);

        let floor_of = |id| snarl.get_node(id).unwrap().params.get("rumble_floor")
            .and_then(|v| v.as_f64()).map(|f| f as f32);
        let exp_of = |id| snarl.get_node(id).unwrap().params.get("rumble_exp")
            .and_then(|v| v.as_f64()).map(|f| f as f32);

        assert_eq!(floor_of(old_pad), Some(RUMBLE_LEGACY_FLOOR), "old pad floor backfilled");
        assert_eq!(exp_of(old_pad), Some(RUMBLE_LEGACY_EXP), "old pad exp backfilled");
        assert_eq!(floor_of(km), None, "keymouse gets no rumble params");
        assert_eq!(floor_of(tuned_id), Some(0.8), "tuned pad's explicit value preserved");
    }
}

/// A tab's calibration of the pads taken off it, so picking one again brings its
/// settings back: by device id, and by type for the same pad coming another way
/// (a Steam Controller on its cable and on its dongle). Kept with the tab, in the
/// workspace and a saved patch. See `panels::calibration::start_calibration`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DeviceMemory {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub by_id: std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub by_type: std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
}

impl DeviceMemory {
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty() && self.by_type.is_empty()
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct UiPatch {
    pub version: u32,
    pub snarl: Snarl<NodeData>,
    /// IDs of virtual output devices that were active (e.g. `"virtual.xinput.0"`).
    pub virtual_device_ids: Vec<String>,
    /// Exe filenames that auto-switch to this tab (e.g. `["game.exe"]`).
    #[serde(default)]
    pub bound_exes: Vec<String>,
    /// Bypass output when the bound process is not in focus.
    #[serde(default)]
    pub auto_bypass: bool,
    /// Path of the .fxsp preset most recently loaded into this tab's
    /// sub-patch (Easy mode). Used to restore the "current preset"
    /// link after reopening the app. Falls back to content-hash
    /// matching against the preset index when the path is stale.
    #[serde(default)]
    pub easy_preset_path: Option<std::path::PathBuf>,
    /// The same for each sub-patch Easy mode shows, by outer node id. The field
    /// above stays the primary's, for builds that read only that.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub easy_presets: std::collections::BTreeMap<usize, std::path::PathBuf>,
    /// Screen-overlay layout for this patch (pinned module elements +
    /// decorations on the transparent info overlay). Default-empty so
    /// pre-overlay .fxp files keep loading.
    #[serde(default, skip_serializing_if = "OverlayLayout::is_empty")]
    pub overlay: OverlayLayout,
    /// Config-overlay layout (curated editable tweak-pins, M3). Default-empty
    /// and skipped when empty so pre-config `.fxp` files keep loading.
    #[serde(default, skip_serializing_if = "OverlayLayout::is_empty")]
    pub config: OverlayLayout,
    /// The calibration of pads taken off the patch (see [`DeviceMemory`]).
    #[serde(default, skip_serializing_if = "DeviceMemory::is_empty")]
    pub device_memory: DeviceMemory,
    /// The patch's own layers (`crate::layers`); a sub-patch's are in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<crate::layers::Layer>,
}

#[derive(Clone)]
pub(crate) struct ClipboardData {
    nodes: Vec<(egui::Pos2, NodeData)>,
    /// Internal wires encoded as (from_node_idx, from_pin, to_node_idx, to_pin).
    internal_wires: Vec<(usize, usize, usize, usize)>,
}

/// One-shot view manipulation requested by an external action (e.g.
/// loading a patch). Applied on the canvas's next render and then cleared.
#[derive(Clone, Copy, Debug)]
pub enum PendingViewAction {
    /// Pan to the centroid of all nodes, keeping current zoom.
    Center,
    /// Pan + zoom so every node fits in the viewport with margin.
    ZoomToFit,
    /// Pan so one node lands on the viewport center, keeping zoom (the
    /// mappings preview jumping to the module a mapping is made on).
    CenterNode(egui_snarl::NodeId),
}

pub struct Canvas {
    pub snarl: Snarl<NodeData>,
    style: SnarlStyle,
    /// Open wire context menu (right click, or a finger held on the wire): (from, to,
    /// screen position).
    wire_ctx_menu: Option<(OutPinId, InPinId, egui::Pos2)>,
    /// A wire dropped onto an input that already had one, waiting on what to do with the two
    /// (`merge`): the new wire's output, the input, and where it was dropped.
    merge_menu: Option<merge::PendingMerge>,
    /// A merge picked for the wire on an input, from the menu of a new wire drawn out of it
    /// (`viewer::FlexViewer::open_merge`), to put in after the frame.
    open_merge: Option<(merge::MergeWay, OutPinId, InPinId)>,
    /// Active inline rename: (node id, edit buffer, popup position).
    rename_state: Option<(egui_snarl::NodeId, String, egui::Pos2)>,
    undo_stack: Vec<Snarl<NodeData>>,
    redo_stack: Vec<Snarl<NodeData>>,
    /// Fingerprint (serialized FNV-1a) of the snarl as of the last committed
    /// undo state. Used by the value-edit detector in `show()` to recognise
    /// when a param/value gesture has actually changed persistent state vs.
    /// the live-signal churn in `NodeExtra` (which is `#[serde(skip)]` and so
    /// never affects the fingerprint).
    committed_fingerprint: u64,
    /// Snarl clone captured at the START of an in-progress value gesture (the
    /// first frame the snarl diverged from `committed_fingerprint` while the
    /// user was interacting). Becomes the undo entry when the gesture settles.
    pending_value_baseline: Option<Snarl<NodeData>>,
    clipboard: Option<ClipboardData>,
    /// Incremented every time copy_selected() is called. Used by app.rs to detect
    /// whether the user actually copied something in an inner canvas this frame,
    /// without relying on clipboard content comparison (which breaks for same-count copies).
    pub(crate) clipboard_gen: u64,
    /// Incremented every time the snarl mutates (any push_undo / push_snapshot
    /// path, or undo/redo). Used by show_subpatch_editors to skip the
    /// per-frame `*sp.snarl.clone()` pre-sync when the outer canvas hasn't
    /// changed since the editor last synced — that clone dominates frame
    /// time for large inner graphs (50+ nodes) and is wasted on idle frames.
    pub(crate) mutation_gen: u64,
    /// Set this frame when the user requests to open a subpatch editor window.
    pub pending_edit_subpatch: Option<egui_snarl::NodeId>,
    /// Set this frame when the user clicks a subpatch node's "Save…" (tab canvas
    /// only; see `FlexViewer::save_subpatch_request`).
    pub pending_save_subpatch: Option<egui_snarl::NodeId>,
    /// Set this frame when the user picks "Pin element …" on an inner canvas
    /// node. (NodeId, element_id, source_size). `source_size = [0,0]` means
    /// "no measured size" — the receiver should fall back to a default.
    pub pending_expose_module: Option<(egui_snarl::NodeId, String, [f32; 2])>,
    /// Set this frame when the user picks "Clear clipboard" in the canvas's
    /// background menu. The app takes it to clear the SHARED clipboard
    /// (`app_clipboard`) and every other canvas's copy too, so the copied
    /// modules are gone everywhere, not just in this canvas.
    pub pending_clear_clipboard: bool,
    /// True when this canvas is the inner graph of a sub-patch editor window.
    /// Hides inlet/outlet nodes from the outer context menu.
    pub is_inner: bool,
    /// NodeId.0 values of inner nodes currently pinned to the outer body.
    /// Populated by show_subpatch_editors before rendering the inner canvas.
    pub pinned_inner_ids: std::collections::HashSet<usize>,
    /// Updated each frame from the snarl view transform. Used to spawn
    /// new device nodes at the center of the current viewport.
    last_view_center_canvas: Option<egui::Pos2>,
    /// Where the pointer was over the canvas last frame, in canvas space:
    /// where a paste lands.
    last_pointer_canvas: Option<egui::Pos2>,
    /// One-shot view action to apply on the next render. Set by app.rs
    /// after loading a patch when the `on_patch_load` setting is not Off.
    /// Consumed during `draw_zoom_controls` (which already has the
    /// `SnarlState` + snarl_rect needed).
    pub pending_view_action: Option<PendingViewAction>,
    /// Nodes scheduled for a one-shot spawn-glow flash, with the Instant
    /// they were inserted. The viewer paints a fading outline halo around
    /// these nodes for ~400 ms.
    spawn_glow: std::collections::HashMap<egui_snarl::NodeId, std::time::Instant>,
    /// Salt mixed into this canvas's snarl id so its pan/zoom is keyed
    /// independently of every other canvas (see `next_canvas_salt`). Defaults
    /// to a process-unique value; tab canvases and sub-patch editors overwrite
    /// it with a *stable* derived salt (`set_view_salt`) so the view survives
    /// tab switches and sub-patch close→reopen. `pub(crate)` so `easy::layout`
    /// can key the measured-node-rect stash (`viewer::final_node_rect`).
    pub(crate) view_salt: u64,
    /// The calibration of pads taken off this tab (see [`DeviceMemory`]).
    pub device_memory: DeviceMemory,
    /// The patch's own layers; a sub-patch's live in its `UiSubPatch`. See
    /// `crate::layers`.
    pub layers: Vec<crate::layers::Layer>,
    /// The layer being edited, if one is (`arm_layer`).
    armed: Option<Box<layers_arm::ArmedLayer>>,
    /// What a sub-patch header's layer chip asked for, done at the next `show`.
    pending_layer_request: Option<(crate::layers::LayerScope, crate::layers::LayerAct)>,
    /// The node ids from the top canvas down to this canvas — empty for a
    /// top-level canvas, the sub-patch chain for an editor window. Published
    /// while drawing so a Layer Activator can list just this level's layers.
    pub(crate) layer_prefix: Vec<usize>,
}

impl Canvas {
    pub fn new() -> Self {
        let mut style = SnarlStyle::default();
        style.collapsible = Some(true);
        // Place input/output pins just outside the node frame so they
        // don't collide with header content (notably the collapse
        // chevron, which egui-snarl always anchors at the node's left
        // edge regardless of header_frame margin).
        style.pin_placement = Some(egui_snarl::ui::PinPlacement::Outside { margin: 2.0 });
        style.header_drag_space = Some(egui::vec2(0.0, 0.0));
        // Translucent, slightly-darkened node/header fills so wires routed
        // behind a node (Auto-Map feedback loops in particular) remain
        // visibly continuous with their target port. egui-snarl paints the
        // header frame ON TOP of the body frame, so the header's alpha
        // composites against the body — to keep its *effective* opacity
        // close to the body's we use a low alpha on the header itself.
        let body_fill   = egui::Color32::from_rgba_unmultiplied(22, 24, 28, 160);
        let header_fill = egui::Color32::from_rgba_unmultiplied(0,  0,  0,  38);
        let border      = egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(70, 70, 76, 200));
        style.node_frame = Some(
            egui::Frame::default()
                .fill(body_fill)
                .stroke(border)
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(6))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 2],
                    blur: 8,
                    spread: 0,
                    color: egui::Color32::from_black_alpha(120),
                }),
        );
        style.header_frame = Some(
            egui::Frame::default()
                .fill(header_fill)
                .corner_radius(egui::CornerRadius {
                    nw: 6, ne: 6, sw: 0, se: 0,
                })
                .inner_margin(egui::Margin::symmetric(6, 4)),
        );
        Canvas {
            snarl: Snarl::new(),
            style,
            wire_ctx_menu: None,
            merge_menu: None,
            open_merge: None,
            rename_state: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            // Empty snarl fingerprint; recomputed lazily on the first
            // interaction frame and refreshed after every commit/undo/redo.
            committed_fingerprint: 0,
            pending_value_baseline: None,
            clipboard: None,
            clipboard_gen: 0,
            mutation_gen: 0,
            pending_edit_subpatch: None,
            pending_save_subpatch: None,
            pending_expose_module: None,
            pending_clear_clipboard: false,
            is_inner: false,
            pinned_inner_ids: std::collections::HashSet::new(),
            last_view_center_canvas: None,
            last_pointer_canvas: None,
            pending_view_action: None,
            spawn_glow: std::collections::HashMap::new(),
            view_salt: next_canvas_salt(),
            device_memory: DeviceMemory::default(),
            layers: Vec::new(),
            armed: None,
            pending_layer_request: None,
            layer_prefix: Vec::new(),
        }
    }

    /// Where this canvas sits inside the patch: the sub-patch nodes from the top
    /// canvas down to it. Empty for a top-level canvas. A sub-patch editor calls
    /// this so a Layer Activator drawn here lists this level's layers.
    pub(crate) fn set_layer_prefix(&mut self, prefix: Vec<usize>) {
        self.layer_prefix = prefix;
    }

    /// Keep a pad's source node's calibration in this tab's memory as the node
    /// goes, by id and by type. Any other node is left alone.
    pub fn remember_device_source(&mut self, node: NodeId) {
        let Some(n) = self.snarl.get_node(node) else { return };
        if n.module_id != "device.source" {
            return;
        }
        let Some(dev) = n.params.get("device_id").and_then(|v| v.as_str()) else { return };
        let settings = crate::panels::calibration::calibration_of(&n.params);
        let device_type = crate::panels::calibration::device_type(dev, &n.params);
        self.device_memory.by_id.insert(dev.to_owned(), settings.clone());
        self.device_memory.by_type.insert(device_type, settings);
    }

    /// Pin this canvas's snarl-id salt to a stable, caller-derived value so its
    /// pan/zoom is remembered across re-creation (tab switches, sub-patch
    /// editor close→reopen). Without this a fresh `Canvas` gets a new unique
    /// salt each time and would re-frame on every open.
    pub fn set_view_salt(&mut self, salt: u64) {
        self.view_salt = salt;
    }

    /// This canvas's view salt — used to derive a *nested* sub-patch editor's
    /// stable salt from its parent editor's salt + the child node id.
    pub fn view_salt(&self) -> u64 {
        self.view_salt
    }

    pub fn can_undo(&self) -> bool { !self.undo_stack.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo_stack.is_empty() }

    /// Take a clone of the current snarl, for use as an undo baseline (e.g. the
    /// gamepad nav driver snapshots before a value-edit gesture begins).
    pub(crate) fn snapshot_for_undo(&self) -> Snarl<NodeData> {
        self.undo_clone()
    }

    /// A clone of the snarl to keep as an undo/redo snapshot: without the live
    /// display buffers (scope history, trigger captures). Every snapshot used to
    /// carry its own copy of them; [`Self::undo`] / [`Self::redo`] hand the
    /// live ones across instead.
    pub(crate) fn undo_clone(&self) -> Snarl<NodeData> {
        let mut snap = self.snarl.clone();
        crate::app::graph::strip_display_buffers(&mut snap);
        // Layer values shown in the canvas for gamepad nav are the layer's, not the patch's.
        crate::layers::unshow(&mut snap);
        snap
    }

    /// Commit a previously-taken `baseline` as one undo entry, but only if the
    /// snarl actually changed since. Used by the gamepad nav edit gesture
    /// (snapshot on enter-edit, commit on exit) — its direct `node.params`
    /// writes don't go through the pointer/keyboard `track_value_edits` path.
    pub(crate) fn commit_undo_if_changed(&mut self, baseline: Snarl<NodeData>) {
        // The canvas as the patch has it: layer values shown for nav aren't a change of it.
        if Self::fingerprint_of(&self.undo_clone()) != Self::fingerprint_of(&baseline) {
            self.push_snapshot(baseline);
        }
    }

    /// FNV-1a fingerprint of an arbitrary snarl (same scheme as
    /// `snarl_fingerprint`, for comparing a stored baseline).
    fn fingerprint_of(snarl: &Snarl<NodeData>) -> u64 {
        let bytes = serde_json::to_vec(snarl).unwrap_or_default();
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in &bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// FNV-1a hash of the serialized snarl. `NodeData.extra` is `#[serde(skip)]`,
    /// so the live per-frame signal history / readouts churned by the processing
    /// thread do NOT affect this — only persistent state (params, positions,
    /// wires, subpatch contents) does. Mirrors `hash_subpatch` in
    /// `easy/center_panel.rs`.
    fn snarl_fingerprint(&self) -> u64 {
        let bytes = serde_json::to_vec(&self.snarl).unwrap_or_default();
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in &bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// Adopt the current snarl as the committed undo baseline. Called after any
    /// path that pushes an undo entry or replaces the snarl wholesale, so the
    /// value-edit detector in `show()` won't mistake that change for a fresh
    /// user gesture. Also drops any half-captured value gesture.
    fn sync_committed_fingerprint(&mut self) {
        self.committed_fingerprint = self.snarl_fingerprint();
        self.pending_value_baseline = None;
    }

    /// Snapshot the current snarl state onto the undo stack, clearing redo.
    fn push_undo(&mut self) {
        let snap = self.undo_clone();
        self.undo_stack.push(snap);
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.mutation_gen = self.mutation_gen.wrapping_add(1);
        self.sync_committed_fingerprint();
    }

    /// Push an externally-taken pre-mutation snapshot onto the undo stack.
    fn push_snapshot(&mut self, mut snapshot: Snarl<NodeData>) {
        crate::app::graph::strip_display_buffers(&mut snapshot);
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.mutation_gen = self.mutation_gen.wrapping_add(1);
        self.sync_committed_fingerprint();
    }

    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            let outgoing = self.swap_in_snapshot(prev);
            self.redo_stack.push(outgoing);
            self.mutation_gen = self.mutation_gen.wrapping_add(1);
            self.sync_committed_fingerprint();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            let outgoing = self.swap_in_snapshot(next);
            self.undo_stack.push(outgoing);
            self.mutation_gen = self.mutation_gen.wrapping_add(1);
            self.sync_committed_fingerprint();
        }
    }

    /// Make `snapshot` the live snarl, moving the live display buffers onto it,
    /// and return the outgoing snarl stripped for the other stack.
    fn swap_in_snapshot(&mut self, snapshot: Snarl<NodeData>) -> Snarl<NodeData> {
        let mut outgoing = std::mem::replace(&mut self.snarl, snapshot);
        crate::app::graph::carry_display_buffers(&mut self.snarl, &mut outgoing);
        crate::app::graph::strip_display_buffers(&mut outgoing);
        outgoing
    }

    /// Commit-on-settle undo capture for in-node value/param edits — sliders,
    /// drag-values, color pickers, text fields, dropdowns, toggles, point
    /// editors. These write straight into `node.params` (or a nested subpatch's
    /// params, for pinned widgets) without changing node/wire counts, so the
    /// structural-mutation detector misses them.
    ///
    /// Strategy: snapshot the pre-gesture state the moment params first diverge
    /// under user input, hold it untouched while the user keeps dragging/typing,
    /// and push exactly ONE undo entry when the interaction ends. `pre`, when
    /// supplied, is a pre-mutation snarl clone already taken this frame (reused
    /// as the baseline to avoid a second clone).
    ///
    /// Called from `Canvas::show()` AND from the Easy-mode pinned-body render
    /// path (`easy::center_panel`), which mutates `self.snarl` directly without
    /// going through `show()`. Must be invoked only on frames that could mutate
    /// the snarl (gate on interaction) so idle frames stay allocation-free.
    pub(crate) fn track_value_edits(
        &mut self,
        ctx: &egui::Context,
        pre: Option<&Snarl<NodeData>>,
    ) {
        let now_fp = self.snarl_fingerprint();
        // Lazily seed the committed fingerprint on the first interaction frame
        // after construction/load so a no-op interaction isn't read as an edit.
        if self.committed_fingerprint == 0 && self.pending_value_baseline.is_none() {
            self.committed_fingerprint = now_fp;
        }

        // "Ongoing" = the user is still mid-gesture: a button held down, an
        // active drag, or a focused text field. A click that changes a value
        // and releases on the same frame is NOT ongoing.
        // (`any_touches`: a second finger can still be working after the pointer's lifts.)
        let interaction_ongoing = ctx.input(|i| i.pointer.any_down() || i.any_touches())
            || ctx.is_using_pointer()
            || ctx.wants_keyboard_input();
        // "This-frame input" = any pointer/keyboard activity this frame,
        // including a press+release click or a key. Distinguishes a user-driven
        // edit from a snarl swap done outside any UI interaction (patch load,
        // device panel, preset apply, undo/redo) which carries no input.
        let input_this_frame = interaction_ongoing
            || ctx.input(|i| {
                i.pointer.any_pressed()
                    || i.pointer.any_released()
                    || i.events.iter().any(|e|
                        matches!(e, egui::Event::Key { pressed: true, .. }
                            | egui::Event::Text(_)))
            });

        if now_fp != self.committed_fingerprint {
            // Capture the pre-gesture baseline on the first diverging frame.
            if self.pending_value_baseline.is_none() {
                if input_this_frame {
                    // User-driven value edit — stash the pre-gesture snapshot as
                    // the future undo entry (reuse this frame's clone when given).
                    self.pending_value_baseline =
                        Some(pre.cloned().unwrap_or_else(|| self.undo_clone()));
                } else {
                    // Divergence with NO input this frame came from outside a UI
                    // interaction — a patch load, device-panel add/remove, preset
                    // apply, or an undo/redo that replaced the snarl. Those paths
                    // own their undo (or intentionally have none); adopt the new
                    // state as the committed baseline without an undo entry.
                    self.committed_fingerprint = now_fp;
                }
            }
            // Commit once the gesture has settled. `interaction_ongoing` stays
            // true for every frame of a slider/point drag or while a text field
            // is focused, so we never commit mid-gesture — the single held
            // baseline coalesces the whole gesture into one undo entry. The
            // instant it goes false (pointer released, focus left) the value is
            // final, so we commit immediately. This also covers a same-frame
            // click+release (toggle, dropdown, color swatch), which captures and
            // commits in one pass so a baseline is never left dangling.
            if !interaction_ongoing {
                if let Some(baseline) = self.pending_value_baseline.take() {
                    self.push_snapshot(baseline);
                }
                self.committed_fingerprint = now_fp;
            }
        } else if self.pending_value_baseline.is_some() {
            // User dragged the value back to where it started (or the edit was
            // reverted) — nothing actually changed, so drop the pending baseline
            // without polluting the undo stack.
            self.pending_value_baseline = None;
        }
    }

    /// Return a clone of the current clipboard for app-level cross-boundary paste.
    pub(crate) fn clipboard(&self) -> Option<ClipboardData> {
        self.clipboard.clone()
    }

    /// Seed the canvas clipboard from an external source before calling paste().
    /// Used by FlexInputApp to implement cross-boundary paste: the app writes
    /// app_clipboard into the target canvas, then calls paste() via the normal
    /// Ctrl+V path.
    pub(crate) fn set_clipboard(&mut self, data: ClipboardData) {
        self.clipboard = Some(data);
    }

    /// Forget the copied nodes, so Ctrl+V has nothing to paste.
    ///
    /// `clipboard_gen` advances like a copy does: the app watches it to keep the
    /// shared clipboard in step, and a paste that lands after a clear would
    /// otherwise look like a copy of the same size it had before.
    pub(crate) fn clear_clipboard(&mut self) {
        self.clipboard = None;
        self.clipboard_gen = self.clipboard_gen.wrapping_add(1);
    }

    /// Insert AutoMap Splitter and Collector bridge nodes at the boundary when
    /// pasting across a patch/sub-patch boundary (D-04 item 3).
    ///
    /// For each pin name in `boundary_pins`, this inserts one AutoMap Splitter
    /// node (module_id = "module.automap_split") and one AutoMap Collector node
    /// (module_id = "module.automap_collect") in the target canvas, positioned
    /// near `base_pos`. Non-AutoMap boundary wires should be dropped by the caller.
    ///
    /// Returns the NodeIds of inserted bridge nodes so the caller can connect them.
    ///
    /// RESERVED: built for the cross-boundary paste flow (D-04 item 3) which
    /// was never wired up — paste currently drops boundary wires instead.
    #[allow(dead_code)]
    pub(crate) fn insert_automap_bridge(
        &mut self,
        boundary_pins: &[String],
        base_pos: egui::Pos2,
    ) -> Vec<NodeId> {
        self.push_undo();
        let mut bridge_ids = Vec::new();
        for (i, pin_name) in boundary_pins.iter().enumerate() {
            let offset = egui::vec2(0.0, i as f32 * 60.0);
            // Insert AutoMap Splitter (source side of boundary)
            let mut splitter_params = HashMap::new();
            splitter_params.insert("pin".into(), serde_json::Value::String(pin_name.clone()));
            let splitter_id = self.snarl.insert_node(
                base_pos + offset,
                NodeData {
                    module_id: "module.automap_split".into(),
                    display_name: format!("AutoMap Split: {pin_name}"),
                    category: "AutoMap".into(),
                    inputs: vec![],
                    outputs: vec![],
                    params: splitter_params,
                    subpatch: None,
                    extra: crate::canvas::node::NodeExtra::default(),
                },
            );
            // Insert AutoMap Collector (destination side of boundary)
            let mut collector_params = HashMap::new();
            collector_params.insert("pin".into(), serde_json::Value::String(pin_name.clone()));
            let collector_id = self.snarl.insert_node(
                base_pos + offset + egui::vec2(160.0, 0.0),
                NodeData {
                    module_id: "module.automap_collect".into(),
                    display_name: format!("AutoMap Collect: {pin_name}"),
                    category: "AutoMap".into(),
                    inputs: vec![],
                    outputs: vec![],
                    params: collector_params,
                    subpatch: None,
                    extra: crate::canvas::node::NodeExtra::default(),
                },
            );
            bridge_ids.push(splitter_id);
            bridge_ids.push(collector_id);
        }
        bridge_ids
    }

    /// Copy the selection, sentinel on the OS clipboard included: Ctrl+C, and the
    /// background menu's "Copy selected". The sentinel is what makes egui-winit
    /// report the next Ctrl+V as a paste on Windows — an empty OS clipboard
    /// produces no paste event at all — and its text is never read; the graph's
    /// own `ClipboardData` is.
    fn copy_selected_for_share(&mut self, selected: &[NodeId], ctx: &egui::Context) {
        if selected.is_empty() { return; }
        self.copy_selected(selected);
        ctx.copy_text("__flexinput_nodes__".to_string());
    }

    /// Copy the selection and remove it, bridging wires past the removed modules
    /// the way Delete does: Ctrl+X, and the background menu's "Cut selected".
    fn cut_selected_for_share(&mut self, selected: &[NodeId], ctx: &egui::Context) {
        if selected.is_empty() { return; }
        self.copy_selected_for_share(selected, ctx);
        self.push_undo();
        self.delete_selected_with_rewire(selected);
    }

    /// Copy selected nodes (and internal wires) to the clipboard.
    fn copy_selected(&mut self, selected: &[NodeId]) {
        if selected.is_empty() { return; }

        let nodes: Vec<(egui::Pos2, NodeData)> = selected.iter()
            .filter_map(|&id| self.snarl.get_node_info(id).map(|n| (n.pos, n.value.clone())))
            .filter(|(_, d)| !matches!(d.module_id.as_str(), "device.source" | "device.sink"))
            .collect();

        let selected_set: HashSet<NodeId> = selected.iter().copied().collect();
        let id_to_idx: HashMap<NodeId, usize> = selected.iter()
            .enumerate()
            .filter_map(|(i, &id)| self.snarl.get_node(id).is_some().then_some((id, i)))
            .collect();

        let internal_wires: Vec<(usize, usize, usize, usize)> = self.snarl.wires()
            .filter(|(out, inp)| selected_set.contains(&out.node) && selected_set.contains(&inp.node))
            .filter_map(|(out, inp)| {
                let from_idx = *id_to_idx.get(&out.node)?;
                let to_idx   = *id_to_idx.get(&inp.node)?;
                Some((from_idx, out.output, to_idx, inp.input))
            })
            .collect();

        self.clipboard = Some(ClipboardData { nodes, internal_wires });
        self.clipboard_gen = self.clipboard_gen.wrapping_add(1);
    }

    /// Paste clipboard nodes offset by a fixed amount, restoring internal wires.
    ///
    /// Wire indices are validated against the copied node pin counts before
    /// connecting; stale or malformed entries are silently dropped so that a
    /// tampered clipboard cannot cause a panic or corrupt the graph.
    fn paste(&mut self) {
        let clipboard = match self.clipboard.clone() { Some(c) => c, None => return };
        self.push_undo();
        // At the pointer when it's over the canvas (the group's top-left corner
        // there), else just down and right of where it was copied from.
        let top_left = clipboard.nodes.iter().map(|(pos, _)| *pos)
            .reduce(|a, b| egui::pos2(a.x.min(b.x), a.y.min(b.y)));
        let offset = match (self.last_pointer_canvas, top_left) {
            (Some(at), Some(top_left)) => at - top_left,
            _ => egui::vec2(40.0, 40.0),
        };
        let new_ids: Vec<NodeId> = clipboard.nodes.iter()
            .map(|(pos, data)| {
                let mut data = data.clone();
                // A pasted sub-patch is a new one, not a second primary.
                crate::easy::subpatches::strip_marks(&mut data);
                self.snarl.insert_node_placed(*pos + offset, data)
            })
            .collect();
        for (from_idx, from_pin, to_idx, to_pin) in clipboard.internal_wires {
            // Bounds-check node indices first.
            if from_idx >= new_ids.len() || to_idx >= new_ids.len() { continue; }
            // Bounds-check pin indices against the node's declared pin counts.
            // This guards against stale ClipboardData whose wire indices no longer
            // match the (possibly edited) node pin lists (T-04-01).
            let from_pin_ok = clipboard.nodes.get(from_idx)
                .map_or(false, |(_, d)| from_pin < d.outputs.len());
            let to_pin_ok   = clipboard.nodes.get(to_idx)
                .map_or(false, |(_, d)| to_pin   < d.inputs.len());
            if !from_pin_ok || !to_pin_ok { continue; }
            self.snarl.connect(
                OutPinId { node: new_ids[from_idx], output: from_pin },
                InPinId  { node: new_ids[to_idx],   input:  to_pin  },
            );
        }
    }

    /// Delete selected nodes and attempt to bridge wires around them where types are compatible.
    fn delete_selected_with_rewire(&mut self, selected: &[NodeId]) {
        let selected_set: HashSet<NodeId> = selected.iter().copied().collect();
        let all_wires: Vec<(OutPinId, InPinId)> = self.snarl.wires().collect();

        for &b in selected {
            let incoming: Vec<OutPinId> = all_wires.iter()
                .filter(|(out, inp)| inp.node == b && !selected_set.contains(&out.node))
                .map(|(out, _)| *out)
                .collect();
            let outgoing: Vec<InPinId> = all_wires.iter()
                .filter(|(out, inp)| out.node == b && !selected_set.contains(&inp.node))
                .map(|(_, inp)| *inp)
                .collect();

            for &a_out in &incoming {
                let a_type = self.snarl.get_node(a_out.node)
                    .and_then(|n| n.outputs.get(a_out.output))
                    .map(|p| p.signal_type);
                for &c_in in &outgoing {
                    let c_type = self.snarl.get_node(c_in.node)
                        .and_then(|n| n.inputs.get(c_in.input))
                        .map(|p| p.signal_type);
                    if let (Some(at), Some(ct)) = (a_type, c_type) {
                        if ct.accepts(at) {
                            self.snarl.connect(a_out, c_in);
                        }
                    }
                }
            }
        }

        for &node in selected {
            if self.snarl.get_node(node).is_some() {
                self.remember_device_source(node);
                self.snarl.remove_node(node);
            }
        }
    }

    pub fn show(
        &mut self,
        descriptors: &[ModuleDescriptor],
        live_device_ids: &HashSet<String>,
        live_signals: &HashMap<(String, String), Signal>,
        sink_bus: &HashMap<(String, String), Signal>,
        panic_shortcut: &crate::app::PanicShortcut,
        physical_devices: &[PhysicalDevice],
        device_rates: &HashMap<String, u32>,
        param_defaults: DeviceParamDefaults,
        ui: &mut egui::Ui,
        automap_parent: Option<crate::canvas::viewer::AutomapGlowParent<'_>>,
        ping_requests: Option<&crate::easy::io_panel::PingRequests>,
    ) -> Option<NodeId> {
        let ctx = ui.ctx().clone();

        // What a sub-patch header's layer chip asked for last frame.
        if let Some((scope, act)) = self.pending_layer_request.take() {
            self.layer_act(scope, act);
        }
        // Module controls drawn now belong to this canvas, for the layer tints
        // and for a Layer Activator's row list.
        let prefix = crate::canvas::viewer::glow_parent_prefix(automap_parent.as_ref());
        crate::layers::set_tint_prefix(&ctx, prefix.clone());
        crate::layers::set_layer_canvas_prefix(&ctx, self.layer_prefix.clone());

        // Clear any stale AutoMap-chip header-rect stash for nodes that
        // were ADDED THIS FRAME. Slab reuses freed NodeId slots, so a
        // newly-spawned device.source / device.sink can inherit the
        // previous occupant's stashed rect — which snarl's show_output
        // then reads on frame 1 before the new node's header gets to
        // refresh it, producing a one-frame chip flash at the old
        // location. We track this via spawn_glow which is populated by
        // the add_* methods at insertion time.
        {
            let now = std::time::Instant::now();
            for (&node_id, &spawn_t) in self.spawn_glow.iter() {
                // Only clear within the first ~50 ms; after that the
                // node has redrawn its header at least once and the
                // stash is current.
                if now.duration_since(spawn_t).as_millis() > 50 { continue; }
                // AutoMap pin Y is now derived directly from snarl's per-frame
                // `pin_ui.clip_rect()` via `automap_chevron_y` — no cross-frame
                // cache to invalidate on node spawn.
                let _ = node_id;
            }
        }

        // Refresh node/header frame fills from the current egui visuals so
        // theme changes apply to the canvas immediately. We rebuild only
        // the fill colors; the rest of `self.style` (collapsible, pins,
        // shadow, etc.) was set in `Canvas::new` and stays put.
        {
            let v = &ui.visuals().clone();
            let panel = v.panel_fill;
            let darken = |c: egui::Color32, n: i16| {
                let f = |x: u8| (x as i16 - n).clamp(0, 255) as u8;
                egui::Color32::from_rgba_unmultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
            };
            let lighten = |c: egui::Color32, n: i16| darken(c, -n);
            // Pick a body fill that's slightly different from the panel
            // so nodes pop against the canvas; light theme wants a darker
            // node, dark theme wants a slightly brighter node.
            let is_dark = v.dark_mode;
            let body_rgb = if is_dark { lighten(panel, 6) } else { darken(panel, 14) };
            let body_fill = egui::Color32::from_rgba_unmultiplied(
                body_rgb.r(), body_rgb.g(), body_rgb.b(), 200);
            let header_fill = if is_dark {
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 38)
            } else {
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 18)
            };
            let border_color = crate::settings::tinted(if is_dark {
                egui::Color32::from_rgba_unmultiplied(70, 70, 76, 200)
            } else {
                egui::Color32::from_rgba_unmultiplied(150, 150, 158, 200)
            });
            if let Some(f) = self.style.node_frame.as_mut() {
                f.fill = body_fill;
                f.stroke = egui::Stroke::new(1.0_f32, border_color);
            }
            if let Some(f) = self.style.header_frame.as_mut() {
                f.fill = header_fill;
            }

            // See-through mode: thin the snarl canvas backdrop ONLY
            // (nodes/headers above keep their opaque fills). We build a
            // bg_frame that's byte-identical to snarl's default
            // `Frame::canvas(style)` except the fill alpha is reduced —
            // same inner_margin, corner_radius, stroke, and stroke
            // color. This preserves the rect layout the Virtual
            // Devices / Physical Devices tab labels anchor against.
            //
            // In opaque mode we set `bg_frame = None` so snarl uses
            // its default — anything else risks subtle drift from
            // Frame::canvas's actual values across egui versions.
            let see_through_on: bool = ui.ctx().data(|d|
                d.get_temp::<bool>(egui::Id::new(SEE_THROUGH_DATA_KEY))
            ).unwrap_or(false);
            let see_through_alpha: f32 = ui.ctx().data(|d|
                d.get_temp::<f32>(egui::Id::new(SEE_THROUGH_ALPHA_KEY))
            ).unwrap_or(1.0);
            if see_through_on {
                // See-through mode: the snarl backdrop fill (between
                // modules) gets the user-chosen alpha so the desktop
                // bleeds through. Stroke / inner_margin / corner all
                // stay byte-identical to `Frame::canvas(style)` — only
                // the FILL alpha differs from opaque mode. Module
                // bodies, headers, wires, and frame outline keep
                // their normal appearance.
                let base = v.extreme_bg_color;
                let a = (see_through_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                let fill = egui::Color32::from_rgba_unmultiplied(
                    base.r(), base.g(), base.b(), a,
                );
                self.style.bg_frame = Some(
                    egui::Frame::new()
                        .inner_margin(2)
                        .corner_radius(v.widgets.noninteractive.corner_radius)
                        .fill(fill)
                        .stroke(v.window_stroke())
                );
            } else {
                self.style.bg_frame = None;
            }
        }

        // The layout grid, as the settings have it this frame (see `CANVAS_GRID_KEY`).
        self.style.grid = canvas_grid(ui.ctx());
        // How much the hovered or selected module's wires stand out, and how see-through
        // the wires are.
        self.style.wire_focus = canvas_grid_settings(ui.ctx()).map(|g| g.focus);
        self.style.wire_opacity = canvas_grid_settings(ui.ctx()).map(|g| g.wire_opacity);
        self.style.wire_activity_reveals = canvas_grid_settings(ui.ctx()).map(|g| g.wire_activity_reveals);
        // The activity glow's range and Auto-Map rule (the Wires menu), and where
        // each reading rests for the "changes from rest" rule.
        if let Some(g) = canvas_grid_settings(ui.ctx()) {
            viewer::set_glow_settings(g.glow_min, g.glow_max, g.automap_glow);
        }
        viewer::update_glow_baselines(ui.ctx(), live_signals);

        // ── Pre-show snapshot for viewer-driven mutations ─────────────────────
        // Only clone the snarl when this frame could plausibly mutate it.
        // Snarl's built-in `show()` mutates on pointer drag (node move),
        // wire drag/disconnect, etc. — all gated on pointer activity. When
        // the user is idle, `show()` is read-only, so the clone is pure
        // waste. At 60 fps with a 50-node graph this clone dominates the
        // frame; gating it drops the cost to zero on idle frames.
        //
        // We snapshot when:
        //   - any pointer button is currently down (drag in progress), OR
        //   - the pointer just released this frame (drag completed), OR
        //   - any keyboard key is pressed this frame.
        // False positives are fine (we just pay the clone); false negatives
        // would break undo, so the conditions are intentionally generous.
        let needs_snapshot = ui.ctx().input(|i| {
            i.pointer.any_down()
                || crate::touch::fingers_working(i)
                || i.pointer.any_released()
                || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        });
        let pre_snapshot = if needs_snapshot {
            Some(self.undo_clone())
        } else {
            None
        };
        let pre_counts = (
            self.snarl.nodes_ids_data().count(),
            self.snarl.wires().count(),
        );

        // The snarl id `show` derives from this salt; the viewer reads node sizes by it.
        let id_salt = ("flexinput_canvas", self.view_salt);
        let snarl_id = ui.make_persistent_id(id_salt);
        // The selection the background menu opens on. A right-click on empty canvas
        // leaves the node selection where it was — which is what lets that menu
        // offer Copy / Cut on it, as it always did on "Group into sub-patch…".
        let n_selected = get_selected_nodes(snarl_id, ui.ctx()).len();
        let mut viewer = FlexViewer {
            descriptors,
            ctx: ctx.clone(),
            live_device_ids,
            live_signals,
            sink_bus,
            device_rates,
            panic_shortcut,
            physical_devices,
            pending_wire_menu: None,
            pending_merge: None,
            open_merge: None,
            rename_request: None,
            replace_request: None,
            remove_request: None,
            edit_subpatch_request: None,
            save_subpatch_request: None,
            armed_layer: self.armed_layer().map(|(s, id)| (s.clone(), id.to_string())),
            layer_request: None,
            layer_shown: None,
            is_inner_canvas: self.is_inner,
            expose_module_request: None,
            pinned_inner_ids: self.pinned_inner_ids.clone(),
            highlighted_wire: self.wire_ctx_menu.map(|(from, to, _)| (from, to)),
            group_request: false,
            n_selected,
            has_clipboard: self.clipboard.is_some(),
            copy_request: false,
            cut_request: false,
            paste_request: false,
            clear_clipboard_request: false,
            push_undo_request: false,
            param_defaults,
            calibrate_request: None,
            automap_parent,
            ping_requests,
            view_salt: self.view_salt,
            snarl_id,
            node_margin_x: self.style.node_frame.map_or(0.0, |f| f.total_margin().sum().x),
            node_margin_y: self.style.node_frame.map_or(0.0, |f| f.total_margin().sum().y),
            size_floors: std::collections::HashMap::new(),
            header_content: std::collections::HashMap::new(),
        };
        // Capture the snarl_id BEFORE show so we can manipulate SnarlState
        // (zoom / pan) from the zoom-control overlay below. The salt is
        // per-canvas (`view_salt`) so each tab / sub-patch keeps its own
        // pan/zoom instead of sharing one transform via a constant id.
        let snarl_rect = ui.available_rect_before_wrap();
        // A node body that asked for the wheel (a text editor with a scroll
        // area) gets it: the Scene inside `show` pans by the scroll delta it
        // reads before any body draws, so the delta has to leave the input here.
        wheel::take_wheel_from_canvas(ui.ctx());
        {
            puffin::profile_scope!("snarl_show");
            self.snarl.show(&mut viewer, &self.style, id_salt, ui);
        }
        let calibrate_request = viewer.calibrate_request;

        // Snapshot the current viewport-center in canvas space so new-node
        // spawns can land at the user's current view rather than (0,0).
        {
            use egui_snarl::ui::SnarlState;
            let st = SnarlState::load(ui.ctx(), snarl_id, &self.snarl, snarl_rect, 0.2, 2.0);
            let t = st.to_global();
            let center = snarl_rect.center();
            let canvas_center = (center - t.translation) / t.scaling;
            self.last_view_center_canvas = Some(egui::pos2(canvas_center.x, canvas_center.y));
            self.last_pointer_canvas = ui.ctx().pointer_hover_pos()
                .filter(|p| snarl_rect.contains(*p))
                .map(|p| egui::pos2((p.x - t.translation.x) / t.scaling, (p.y - t.translation.y) / t.scaling));
        }

        // ── Edge auto-scroll while dragging a wire ──────────────────────────
        // When the user drags a new wire out of an inlet/outlet pin and the
        // cursor approaches a viewport edge, pan the canvas toward that edge so
        // a distant module that doesn't fit on screen (at a usable zoom) can be
        // reached without zooming out. Gated on an in-progress wire drag
        // (`SnarlState::has_new_wires`) per the request; the pan speed scales
        // with how deep the cursor is into the edge band and is framerate-
        // independent (dt-scaled), and we request a repaint so it keeps
        // scrolling smoothly while the cursor is held near the edge.
        {
            use egui_snarl::ui::SnarlState;
            let mut st = SnarlState::load(ui.ctx(), snarl_id, &self.snarl, snarl_rect, 0.2, 2.0);
            if st.has_new_wires() {
                let cursor = ui.ctx().input(|i| i.pointer.latest_pos());
                // Edge band = 15% of each axis (the "10-20%" the request asked
                // for). Only auto-scroll while the cursor is near the canvas
                // (inside the rect expanded by one band), so dragging far into
                // another panel doesn't pan.
                let band = egui::vec2(snarl_rect.width() * 0.15, snarl_rect.height() * 0.15);
                if let Some(c) = cursor.filter(|c| snarl_rect.expand2(band).contains(*c)) {
                    let mut dir = egui::Vec2::ZERO;
                    if c.x < snarl_rect.left() + band.x {
                        dir.x += ((snarl_rect.left() + band.x - c.x) / band.x).clamp(0.0, 1.0);
                    } else if c.x > snarl_rect.right() - band.x {
                        dir.x -= ((c.x - (snarl_rect.right() - band.x)) / band.x).clamp(0.0, 1.0);
                    }
                    if c.y < snarl_rect.top() + band.y {
                        dir.y += ((snarl_rect.top() + band.y - c.y) / band.y).clamp(0.0, 1.0);
                    } else if c.y > snarl_rect.bottom() - band.y {
                        dir.y -= ((c.y - (snarl_rect.bottom() - band.y)) / band.y).clamp(0.0, 1.0);
                    }
                    if dir != egui::Vec2::ZERO {
                        // Max ~900 logical px/sec at the very edge. Panning the
                        // view toward an edge = translating the graph the other
                        // way (translation maps graph→screen), so a positive
                        // `dir` at the left edge (content to the left) moves the
                        // graph right, revealing it.
                        const MAX_SPEED: f32 = 900.0;
                        let dt = ui.input(|i| i.stable_dt).clamp(1.0 / 240.0, 1.0 / 30.0);
                        let t = st.to_global();
                        st.set_to_global(egui::emath::TSTransform {
                            translation: t.translation + dir * MAX_SPEED * dt,
                            scaling: t.scaling,
                        });
                        st.store(&self.snarl, ui.ctx());
                        ui.ctx().request_repaint();
                    }
                }
            }
        }

        // ── One-shot view action (e.g. center / zoom-to-fit after patch load) ─
        if let Some(action) = self.pending_view_action.take() {
            use egui_snarl::ui::{NodeState, SnarlState};
            const MIN_SCALE: f32 = 0.2;
            const MAX_SCALE: f32 = 2.0;
            // Build bounding box of all nodes — uses each node's measured
            // rect (top-left + size) so wide nodes aren't clipped on the
            // right edge of the framed view.
            let style = ui.ctx().style();
            let mut bb = egui::Rect::NOTHING;
            for (node_id, info) in self.snarl.nodes_ids_data() {
                let ns_id = snarl_id.with(("snarl-node", node_id));
                let ns = NodeState::load(ui.ctx(), ns_id, &style.spacing);
                let openness = if info.open { 1.0 } else { 0.0 };
                bb = bb.union(ns.node_rect(info.pos, openness));
            }
            if bb.is_finite() {
                let mut state = SnarlState::load(
                    ui.ctx(), snarl_id, &self.snarl, snarl_rect, MIN_SCALE, MAX_SCALE,
                );
                match action {
                    PendingViewAction::Center => {
                        // Keep current zoom; pan so the bb centroid lands
                        // on the viewport center.
                        let t = state.to_global();
                        let target_canvas = bb.center();
                        let viewport_center = snarl_rect.center();
                        let new_translation = viewport_center.to_vec2()
                            - target_canvas.to_vec2() * t.scaling;
                        state.set_to_global(egui::emath::TSTransform {
                            translation: new_translation,
                            scaling: t.scaling,
                        });
                    }
                    PendingViewAction::CenterNode(id) => {
                        // The one node the caller pointed at: zoom to fit it,
                        // the way ZoomToFit frames the whole graph.
                        if let Some((_, info)) =
                            self.snarl.nodes_ids_data().find(|(nid, _)| *nid == id)
                        {
                            let ns_id = snarl_id.with(("snarl-node", id));
                            let ns = NodeState::load(ui.ctx(), ns_id, &style.spacing);
                            let r = ns.node_rect(info.pos, if info.open { 1.0 } else { 0.0 });
                            state.look_at(r.expand(120.0), snarl_rect, MIN_SCALE, MAX_SCALE);
                        }
                    }
                    PendingViewAction::ZoomToFit => {
                        bb = bb.expand(100.0);
                        state.look_at(bb, snarl_rect, MIN_SCALE, MAX_SCALE);
                    }
                }
                state.store(&self.snarl, ui.ctx());
                // We modified the view after the snarl already rendered
                // this frame; request another paint so the user sees the
                // new framing immediately.
                request_repaint_throttled(ui.ctx());
            }
        }

        // ── Spawn-glow overlay ────────────────────────────────────────────────
        // Paint a fading outline pulse around recently-added nodes so the
        // user sees where they landed (especially handy when they spawn
        // off-screen after a pan, before we centred them).
        draw_spawn_glow(ui, snarl_id, snarl_rect, &self.snarl, &mut self.spawn_glow);

        // Mapping-preview chip jump: ring the landed module - its card when
        // the body published the rect this pass, the node's own frame
        // otherwise - fading over 5 s. The host gate is this canvas's salt.
        {
            let ctxc = ui.ctx().clone();
            let style = ui.ctx().style();
            crate::app::draw_canvas_jump_glow(
                &ctxc,
                self.view_salt,
                egui::LayerId::new(egui::Order::Foreground, snarl_id.with("jump_glow")),
                snarl_rect,
                |inner| {
                    let id = egui_snarl::NodeId(inner);
                    let (_, info) = self.snarl.nodes_ids_data().find(|(nid, _)| *nid == id)?;
                    let ns = egui_snarl::ui::NodeState::load(
                        &ctxc,
                        snarl_id.with(("snarl-node", id)),
                        &style.spacing,
                    );
                    let st = egui_snarl::ui::SnarlState::load(
                        &ctxc,
                        snarl_id,
                        &self.snarl,
                        snarl_rect,
                        0.2,
                        2.0,
                    );
                    Some(st.to_global() * ns.node_rect(info.pos, if info.open { 1.0 } else { 0.0 }))
                },
            );
        }

        // ── Zoom-control overlay (lower-right corner) ────────────────────────
        if draw_zoom_controls(ui, snarl_id, snarl_rect, &self.snarl) {
            self.auto_arrange(ui.ctx(), snarl_id);
        }

        // ── Detect structural mutations from viewer callbacks ─────────────────
        let post_counts = (
            self.snarl.nodes_ids_data().count(),
            self.snarl.wires().count(),
        );
        // Tracks whether ANY undo entry was committed this frame (structural
        // here, or rename/replace/group/wire-menu paths below). The value-edit
        // detector at the end of `show()` skips committing when this is set, so
        // a single user action never produces two undo entries.
        let mut committed_this_frame = false;
        if pre_counts != post_counts || viewer.push_undo_request {
            // Keep `pre_snapshot` intact for the value-edit detector by cloning
            // here; this extra clone only happens on the rare frame where a
            // structural mutation lands, never on plain value-drag frames.
            if let Some(snap) = pre_snapshot.clone() {
                self.push_snapshot(snap);
            } else {
                // Snapshot was skipped (gating thought the frame was idle)
                // but a mutation slipped through. Fall back to cloning the
                // current (post-mutation) snarl so the undo history at
                // least doesn't get out of sync. Worst case: one undo
                // step replays itself. This branch should be very rare —
                // if it fires often, the gating heuristic above needs to
                // be widened.
                self.push_snapshot(self.undo_clone());
            }
            committed_this_frame = true;
        }

        let wire_menu_opening = viewer.pending_wire_menu.is_some();
        if let Some(pending) = viewer.pending_wire_menu {
            self.wire_ctx_menu = Some(pending);
        }
        let merge_menu_opening = viewer.pending_merge.is_some();
        if let Some(pending) = viewer.pending_merge {
            self.merge_menu = Some(pending);
        }
        if viewer.open_merge.is_some() {
            self.open_merge = viewer.open_merge;
        }

        // ── Hot-swap: replace device node ─────────────────────────────────────
        if let Some((node_id, dev_idx)) = viewer.replace_request {
            if let Some(new_device) = physical_devices.get(dev_idx) {
                self.push_undo();
                self.remember_device_source(node_id);
                replace_device_node(&mut self.snarl, node_id, new_device);
            }
        }
        // ── Remove node (context menu): a pad's calibration is kept first ─────
        if let Some(node_id) = viewer.remove_request {
            self.remember_device_source(node_id);
            self.snarl.remove_node(node_id);
        }

        // ── Rename popup ──────────────────────────────────────────────────────
        if let Some(node_id) = viewer.rename_request {
            let current = self.snarl.get_node(node_id)
                .map(|n| n.display_name.clone())
                .unwrap_or_default();
            let pos = ui.ctx().input(|i| i.pointer.latest_pos().unwrap_or_default());
            self.rename_state = Some((node_id, current, pos));
        }

        // A viewer double-click asks to open a sub-patch; keep a request
        // raised from OUTSIDE this canvas (the mappings preview's chip-jump
        // walk, easy-mode preset editing) when the viewer has none - show()
        // runs every frame, and a plain assignment would stomp a request set
        // earlier in the frame before `show_subpatch_editors` gets to take it.
        self.pending_edit_subpatch = viewer.edit_subpatch_request.or(self.pending_edit_subpatch.take());
        self.pending_save_subpatch  = viewer.save_subpatch_request;
        self.pending_layer_request = viewer.layer_request.take();
        self.pending_expose_module  = viewer.expose_module_request;
        // Stash group_request flag; acted on after `selected` is fetched below.
        let group_from_menu = viewer.group_request;

        // ── Copy / Cut / Paste / "Clear clipboard" from the background menu ────
        // The keyboard's commands, picked where the menu opened: Paste lands on
        // `last_pointer_canvas`, which the frame above keeps at the pointer, so the
        // copy arrives on the point that was right-clicked; Copy and Cut take the
        // selection that right-click left alone.
        if viewer.copy_request {
            let selected = get_selected_nodes(snarl_id, ui.ctx());
            self.copy_selected_for_share(&selected, &ctx);
        }
        if viewer.cut_request {
            let selected = get_selected_nodes(snarl_id, ui.ctx());
            let cut_something = !selected.is_empty();
            self.cut_selected_for_share(&selected, &ctx);
            committed_this_frame |= cut_something;
        }
        if viewer.paste_request {
            self.paste(); // pushes its own undo, like Ctrl+V
            committed_this_frame = true;
        }
        // This canvas drops its copy here; `pending_clear_clipboard` tells the app
        // to drop the shared `app_clipboard` and every other canvas's copy too, so
        // the cleared clipboard isn't seeded straight back from the app next frame.
        if viewer.clear_clipboard_request {
            self.clear_clipboard();
            self.pending_clear_clipboard = true;
            // Blanking the OS clipboard drops the sentinel a copy left on it, so a
            // Ctrl+V in a text field is handed nothing rather than that string.
            ctx.copy_text(String::new());
        }

        let mut commit_name: Option<(egui_snarl::NodeId, String)> = None;
        let mut close_rename = false;

        if let Some((node_id, ref mut buf, pos)) = self.rename_state {
            let mut open = true;
            egui::Window::new("Rename")
                .id(egui::Id::new("rename_module_window"))
                .fixed_pos(pos)
                .resizable(false)
                .collapsible(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(buf)
                            .desired_width(200.0)
                            .hint_text("Module name"),
                    );
                    if !resp.has_focus() {
                        resp.request_focus();
                    }
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            commit_name = Some((node_id, buf.clone()));
                            close_rename = true;
                        }
                        if ui.button("Cancel").clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            close_rename = true;
                        }
                    });
                });
            if !open {
                close_rename = true;
            }
        }

        if let Some((nid, name)) = commit_name {
            if self.snarl.get_node(nid).map(|n| n.display_name != name).unwrap_or(false) {
                self.push_undo();
            }
            if let Some(node) = self.snarl.get_node_mut(nid) {
                node.display_name = name;
            }
        }
        if close_rename {
            self.rename_state = None;
        }

        // ── Wire right-click context menu ─────────────────────────────────────
        if let Some((out_id, in_id, pos)) = self.wire_ctx_menu {
            // Read pin signal types for filtering compatible modules.
            let out_sig = self.snarl.get_node(out_id.node)
                .and_then(|n| n.outputs.get(out_id.output))
                .map(|p| p.signal_type);
            let in_sig = self.snarl.get_node(in_id.node)
                .and_then(|n| n.inputs.get(in_id.input))
                .map(|p| p.signal_type);

            // Pre-collect compatible modules grouped by category.
            let mut cats: Vec<(&str, Vec<usize>)> = vec![];
            for (i, d) in descriptors.iter().enumerate() {
                if d.inputs.is_empty() || d.outputs.is_empty() { continue; }
                let in_ok = out_sig.map_or(true, |t| d.inputs.iter().any(|p| p.signal_type.accepts(t)));
                let out_ok = in_sig.map_or(true, |t| d.outputs.iter().any(|p| t.accepts(p.signal_type)));
                if in_ok && out_ok {
                    if let Some(entry) = cats.iter_mut().find(|(c, _)| *c == d.category) {
                        entry.1.push(i);
                    } else {
                        cats.push((d.category, vec![i]));
                    }
                }
            }

            let mut open = true;
            let mut delete = false;
            let mut insert_idx: Option<usize> = None;
            let (menu_id, for_touch) = egui_snarl::ui::touch::menu_opening(
                ui.ctx(), egui::Id::new("wire_ctx_menu"), wire_menu_opening,
            );

            egui::Popup::new(
                menu_id,
                ui.ctx().clone(),
                egui::PopupAnchor::Position(pos),
                ui.layer_id(),
            )
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .style(egui_snarl::ui::touch::menu_style_of(for_touch))
            .open_bool(&mut open)
            .show(|ui| crate::touch::menu_scroll(ui, for_touch, |ui| {
                ui.set_min_width(150.0);
                if for_touch && ui.button("Cancel").clicked() {
                    ui.close();
                }
                if ui.button("✖ Delete wire").clicked() {
                    delete = true;
                    ui.close();
                }
                if !cats.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new("Insert between…").small().weak());
                    for (cat, indices) in &cats {
                        ui.menu_button(*cat, |ui| {
                            crate::touch::menu_list_scroll(ui, |ui| {
                                for &i in indices {
                                    if ui.button(descriptors[i].display_name).clicked() {
                                        insert_idx = Some(i);
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                }
            }));

            if delete {
                self.push_undo();
                self.snarl.disconnect(out_id, in_id);
            }
            if let Some(i) = insert_idx {
                self.push_undo();
                insert_between(&mut self.snarl, &descriptors[i], out_id, in_id);
            }

            if !open {
                self.wire_ctx_menu = None;
            }
        }

        // ── A wire dropped onto an input that has one: leave it, replace, or merge ──
        if let Some(merge::PendingMerge { new: new_out, target, pos, moved_from }) = self.merge_menu {
            let out_type = |o: OutPinId| {
                self.snarl.get_node(o.node).and_then(|n| n.outputs.get(o.output)).map(|p| p.signal_type)
            };
            let old = self.snarl.in_pin(target).remotes.first().copied().filter(|&o| o != new_out);
            let in_type = self
                .snarl
                .get_node(target.node)
                .and_then(|n| n.inputs.get(target.input))
                .map_or(SignalType::Any, |p| p.signal_type);
            let ways: Vec<(merge::MergeWay, usize)> = merge::merge_ways(in_type, old.and_then(out_type), out_type(new_out))
                .iter()
                .filter_map(|w| descriptors.iter().position(|d| d.id == w.module).map(|i| (*w, i)))
                .collect();
            let mut open = true;
            let mut replace = false;
            let mut chosen: Option<(merge::MergeWay, usize)> = None;
            let (menu_id, for_touch) =
                egui_snarl::ui::touch::menu_opening(ui.ctx(), egui::Id::new("wire_merge_menu"), merge_menu_opening);
            egui::Popup::new(menu_id, ui.ctx().clone(), egui::PopupAnchor::Position(pos), ui.layer_id())
                .kind(egui::PopupKind::Menu)
                .layout(egui::Layout::top_down_justified(egui::Align::Min))
                .style(egui_snarl::ui::touch::menu_style_of(for_touch))
                .open_bool(&mut open)
                .show(|ui| {
                    crate::touch::menu_scroll(ui, for_touch, |ui| {
                        ui.set_min_width(180.0);
                        ui.label(egui::RichText::new("This input has a wire already").small().weak());
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                        if ui.button("Replace the wire").on_hover_text("The new wire in, the old one out.").clicked() {
                            replace = true;
                            ui.close();
                        }
                        if old.is_some() && !ways.is_empty() {
                            ui.separator();
                            ui.label(egui::RichText::new("Merge the two through…").small().weak());
                            for (w, i) in &ways {
                                if ui.button(w.label).on_hover_text(w.hover).clicked() {
                                    chosen = Some((*w, *i));
                                    ui.close();
                                }
                            }
                        }
                    })
                });
            if replace {
                self.push_undo();
                let existing: Vec<OutPinId> = self.snarl.in_pin(target).remotes.to_vec();
                for o in existing {
                    self.snarl.disconnect(o, target);
                }
                self.snarl.connect(new_out, target);
                // A wire moved here leaves where it was.
                if let Some(from) = moved_from {
                    self.snarl.disconnect(new_out, from);
                }
                open = false;
            }
            if let (Some((way, i)), Some(old)) = (chosen, old) {
                self.push_undo();
                // The same per-canvas id the snarl was shown under (see the shortcuts below).
                let snarl_id = ui.make_persistent_id(("flexinput_canvas", self.view_salt));
                let at = self.merge_position(ui.ctx(), snarl_id, target, &way);
                merge::merge_wires(&mut self.snarl, &descriptors[i], &way, old, Some(new_out), target, at);
                if let Some(from) = moved_from {
                    self.snarl.disconnect(new_out, from);
                }
                open = false;
            }
            if !open {
                self.merge_menu = None;
            }
        }

        // ── A merge picked for the wire on an input a new wire was drawn out of ──
        // The module beside the input, the wire there into its first input, its other input
        // left free for what comes next.
        if let Some((way, old, target)) = self.open_merge.take() {
            let desc = descriptors.iter().find(|d| d.id == way.module);
            if let (Some(desc), true) = (desc, self.snarl.in_pin(target).remotes.contains(&old)) {
                self.push_undo();
                let snarl_id = ui.make_persistent_id(("flexinput_canvas", self.view_salt));
                let at = self.merge_position(ui.ctx(), snarl_id, target, &way);
                merge::merge_wires(&mut self.snarl, desc, &way, old, None, target, at);
            }
        }

        // ── Keyboard shortcuts and modifier tooltip ────────────────────────────
        // Get selected nodes from snarl's egui state. Must use the same
        // per-canvas salt as the `show` pass above so selection resolves
        // against this canvas's snarl id.
        let snarl_id = ui.make_persistent_id(("flexinput_canvas", self.view_salt));
        let selected = get_selected_nodes(snarl_id, ui.ctx());

        // Group triggered via node right-click menu (viewer sets group_from_menu).
        if group_from_menu && !selected.is_empty() {
            let groupable: Vec<NodeId> = selected.iter().copied()
                .filter(|&id| self.snarl.get_node(id)
                    .map_or(true, |n| !matches!(n.module_id.as_str(), "device.source" | "device.sink")))
                .collect();
            self.group_selected_into_subpatch(&groupable);
        }

        // Only process shortcuts when no overlay is open.
        // Use direct event matching with modifiers — more robust than key_pressed() + separate
        // modifier check, because Ctrl+V may arrive as Event::Paste on some platforms.
        let overlay_open = self.rename_state.is_some()
            || self.wire_ctx_menu.is_some()
            || self.merge_menu.is_some();
        // ...and not while a text field holds the keyboard: a module's name box, a
        // value pill typed into, a search box, the JSM editor. egui hands the OS
        // clipboard to the focused widget, so Ctrl+V there is text going into that
        // field, Delete erases a character, Ctrl+C copies what's selected — and all
        // of them used to run the graph's own version at the same time, pasting a
        // cluster of modules behind the caret (and emptying the selection under it).
        // `wants_keyboard_input` is the gate the Easy-mode undo shortcut uses.
        let text_in_hand = ui.ctx().wants_keyboard_input();
        if !overlay_open && !text_in_hand {
            let del      = ui.input(|i| i.key_pressed(egui::Key::Delete));
            // Ctrl+C may arrive as Event::Copy on Windows instead of Event::Key.
            let ctrl_c   = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::C, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift
            ) || matches!(e, egui::Event::Copy)));
            // Ctrl+X may arrive as Event::Cut on Windows instead of Event::Key.
            let ctrl_x   = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::X, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift
            ) || matches!(e, egui::Event::Cut)));
            // Ctrl+V may arrive as Event::Paste on Windows instead of Event::Key.
            let ctrl_v   = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift
            ) || matches!(e, egui::Event::Paste(_))));
            let ctrl_z   = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::Z, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift
            )));
            let ctrl_sz  = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::Z, pressed: true, modifiers, .. }
                if modifiers.ctrl && modifiers.shift
            )));
            let ctrl_g   = ui.input(|i| i.events.iter().any(|e| matches!(e,
                egui::Event::Key { key: egui::Key::G, pressed: true, modifiers, .. }
                if modifiers.ctrl && !modifiers.shift
            )));

            if del && !selected.is_empty() {
                self.push_undo();
                self.delete_selected_with_rewire(&selected);
            }
            if ctrl_c && !selected.is_empty() {
                // The sentinel the OS clipboard gets is this path's own; see
                // `copy_selected_for_share`.
                self.copy_selected_for_share(&selected, &ctx);
                #[cfg(debug_assertions)]
                eprintln!("[canvas] ctrl_c: copied {} nodes, inner_wires={}",
                    self.clipboard.as_ref().map(|c| c.nodes.len()).unwrap_or(0),
                    self.clipboard.as_ref().map(|c| c.internal_wires.len()).unwrap_or(0));
            }
            if ctrl_x && !selected.is_empty() {
                self.cut_selected_for_share(&selected, &ctx);
                committed_this_frame = true;
            }
            if ctrl_v {
                #[cfg(debug_assertions)]
                eprintln!("[canvas] ctrl_v: clipboard has {} nodes",
                    self.clipboard.as_ref().map(|c| c.nodes.len()).unwrap_or(0));
                self.paste();
            }
            if ctrl_z {
                self.undo();
            }
            if ctrl_sz {
                self.redo();
            }
            if ctrl_g && selected.len() >= 2 {
                let groupable: Vec<NodeId> = selected.iter().copied()
                    .filter(|&id| self.snarl.get_node(id)
                        .map_or(true, |n| !matches!(n.module_id.as_str(), "device.source" | "device.sink")))
                    .collect();
                self.group_selected_into_subpatch(&groupable);
            }
        }

        // ── Modifier key tooltip ───────────────────────────────────────────────
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
        let has_sel = !selected.is_empty();
        let has_clip = self.clipboard.is_some();

        let mut lines: Vec<&'static str> = Vec::new();

        if ctrl && shift {
            lines.push("Ctrl+Shift+Z  Redo");
            lines.push("Ctrl+Z        Undo");
        } else if ctrl {
            lines.push("Ctrl+Z        Undo");
            if has_sel { lines.push("Ctrl+C        Copy selected"); }
            if has_sel { lines.push("Ctrl+X        Cut selected"); }
            if has_clip { lines.push("Ctrl+V        Paste"); }
            if has_sel { lines.push("Ctrl+G        Group into sub-patch"); }
        } else if shift {
            lines.push("Shift+Drag    Multi-select region");
            lines.push("Shift+Click   Toggle node selection");
        } else if has_sel {
            lines.push("Delete        Remove selected");
            lines.push("Ctrl+C        Copy selected");
        }

        // A sub-patch layout being edited shows what the modifiers do to it instead.
        // Skipped while a text field holds the keyboard: the keys it lists are the
        // graph's, and they are exactly the ones not firing right now.
        if !lines.is_empty() && !text_in_hand && !viewer::layout_hint_shown(ui.ctx()) {
            egui::Area::new(egui::Id::new("modifier_tooltip"))
                .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))
                .order(egui::Order::Foreground)
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style())
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(180.0);
                            for line in &lines {
                                ui.label(egui::RichText::new(*line).small().monospace());
                            }
                        });
                });
        }

        // ── Value/param-edit undo capture (commit-on-settle) ──────────────────
        // Structural changes (add/delete/wire/paste/rename/group/replace) are
        // already committed above. `track_value_edits` catches the rest: in-node
        // value edits — sliders, drag-values, color pickers, text fields,
        // dropdowns, toggles, point editors — which write straight into
        // `node.params` during `show()` without changing node/wire counts. We
        // only run it on frames that could plausibly mutate the snarl (the same
        // `needs_snapshot` gate the pre-show clone uses) so idle frames stay
        // allocation-free.
        if needs_snapshot && !committed_this_frame {
            self.track_value_edits(&ctx, pre_snapshot.as_ref());
        }

        calibrate_request
    }

    /// From a node frame's top-left corner to the node's position: the frame's
    /// margin, which grid snapping needs to put the frame on the grid.
    pub(crate) fn node_frame_offset(&self) -> egui::Vec2 {
        self.style.node_frame.map_or(egui::Vec2::ZERO, |f| f.total_margin().left_top())
    }

    /// Where a module merging two wires into `target` goes (a node position): beside the
    /// input, in room no other module is in (`merge::merge_spot`), from the frames and pins as
    /// last drawn.
    fn merge_position(&self, ctx: &egui::Context, snarl_id: egui::Id, target: InPinId, way: &merge::MergeWay) -> egui::Pos2 {
        let offset = self.node_frame_offset();
        let rects: viewer::NodeRectMap =
            ctx.data(|d| d.get_temp(viewer::node_rects_id(self.view_salt))).unwrap_or_default();
        let rect = |r: &[f32; 4]| egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]));
        let node_pos = self.snarl.get_node_info(target.node).map_or(egui::Pos2::ZERO, |i| i.pos);
        let frame = rects.get(&target.node.0).map(rect).unwrap_or_else(|| egui::Rect::from_min_size(node_pos - offset, egui::vec2(112.0, 84.0)));
        let pin_y = egui_snarl::ui::pin_heights(ctx, snarl_id)
            .and_then(|h| h.inputs.get(&target).copied())
            .map_or(frame.top() + 40.0, |h| node_pos.y + h);
        let block = canvas_grid(ctx).map_or(28.0, |g| g.block);
        let others: Vec<egui::Rect> = rects.iter().filter(|(k, _)| **k != target.node.0).map(|(_, r)| rect(r)).collect();
        let size = merge::merge_size_guess(way.module, block);
        merge::merge_spot(frame, pin_y, size, &others, block) + offset
    }

    /// Lay the whole patch out along its signal path (see [`arrange`]): each node's frame as
    /// it was last drawn, each wire by the heights its pins were last drawn at. One undo step;
    /// the view then frames the result.
    pub(crate) fn auto_arrange(&mut self, ctx: &egui::Context, snarl_id: egui::Id) {
        use egui_snarl::ui::NodeState;
        let margin = self.style.node_frame.map_or(egui::epaint::MarginF32::ZERO, |f| f.total_margin());
        let offset = margin.left_top();
        let grid = canvas_grid(ctx).filter(|g| g.snap);
        let style = ctx.style();
        let heights = egui_snarl::ui::pin_heights(ctx, snarl_id).unwrap_or_default();
        let nodes: Vec<arrange::ArrangeNode> = self
            .snarl
            .nodes_ids_data()
            .map(|(id, info)| {
                let ns = NodeState::load(ctx, snarl_id.with(("snarl-node", id)), &style.spacing);
                let mut frame = ns.node_rect(info.pos, if info.open { 1.0 } else { 0.0 }) + margin;
                if let Some(g) = grid {
                    frame = egui::Rect::from_min_size(frame.min, egui::vec2(g.snap_len(frame.width()), g.snap_len(frame.height())));
                }
                let module = info.value.module_id.as_str();
                arrange::ArrangeNode {
                    id,
                    frame,
                    entry: matches!(module, "device.source" | "subpatch.inlet"),
                    exit: matches!(module, "device.sink" | "subpatch.outlet"),
                }
            })
            .collect();
        // A pin not drawn yet (a folded node's, say) sits a header and a row in.
        let guess = |index: usize| 28.0 + 24.0 * (index as f32 + 0.5);
        let wires: Vec<arrange::ArrangeWire> = self
            .snarl
            .wires()
            .map(|(out, inp)| arrange::ArrangeWire {
                from: out.node,
                from_y: heights.outputs.get(&out).map_or_else(|| guess(out.output), |h| h + offset.y),
                to: inp.node,
                to_y: heights.inputs.get(&inp).map_or_else(|| guess(inp.input), |h| h + offset.y),
            })
            .collect();
        let block = grid.map(|g| g.block);
        let b = block.unwrap_or(28.0);
        let spacing = arrange::Spacing { column: 4.0 * b, row: 2.0 * b, group: 4.0 * b, block };
        let placed = arrange::arrange(&nodes, &wires, &spacing);
        let moves = nodes.iter().any(|nd| placed.get(&nd.id).is_some_and(|p| p.distance(nd.frame.min) > 0.5));
        if !moves {
            return;
        }
        self.push_undo();
        for (id, frame_min) in placed {
            if let Some(info) = self.snarl.get_node_info_mut(id) {
                info.pos = frame_min + offset;
            }
        }
        self.pending_view_action = Some(PendingViewAction::ZoomToFit);
    }

    /// Return a sensible canvas-space spawn position for a new node:
    /// the center of the current viewport if known, else a fallback.
    /// Populated each frame from the snarl show; if `show` hasn't been
    /// called yet this returns a stacked default.
    pub fn spawn_position(&self) -> egui::Pos2 {
        if let Some(p) = self.last_view_center_canvas {
            return p;
        }
        let n = self.snarl.nodes_ids_data().count();
        egui::pos2(80.0, 80.0 + n as f32 * 220.0)
    }

    /// Add a physical device as a source node. No-op if already present.
    pub fn add_device_source(
        &mut self,
        device: &PhysicalDevice,
        default_collapsed: bool,
        defaults: DeviceParamDefaults,
    ) {
        let already_present = self.snarl.nodes_ids_data().any(|(_, n)| {
            n.value.module_id == "device.source"
                && n.value.params.get("device_id").and_then(|v| v.as_str()) == Some(&device.id)
        });
        if already_present {
            return;
        }

        let outputs = device
            .outputs
            .iter()
            .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
            .collect();

        let inputs = device
            .inputs
            .iter()
            .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
            .collect();

        let mut params = HashMap::new();
        params.insert("device_id".to_string(), Value::String(device.id.clone()));
        params.insert("deadzone".to_string(), Value::from(defaults.stick_deadzone as f64));
        params.insert("gyro_multiplier".to_string(), Value::from(defaults.gyro_mult as f64));
        params.insert("output_pin_ids".to_string(), Value::Array(
            device.outputs.iter().map(|p| Value::String(p.id.clone())).collect(),
        ));
        params.insert("input_pin_ids".to_string(), Value::Array(
            device.inputs.iter().map(|p| Value::String(p.id.clone())).collect(),
        ));
        // Its calibration: what this tab had for the pad, else its type's
        // default, else stock.
        let device_type = crate::panels::calibration::device_type_for(
            &device.id, flexinput_devices::steam_haptics::is_steam_controller(device.vid, device.pid));
        crate::panels::calibration::start_calibration(&mut params, &self.device_memory, &device.id, &device_type);
        params.insert("device_type".to_string(), Value::String(device_type));

        // Count existing source nodes with the same base display name.
        let base = &device.display_name;
        let same_name_ids: Vec<NodeId> = self.snarl.nodes_ids_data()
            .filter(|(_, n)| n.value.module_id == "device.source"
                && device_base_name(&n.value.display_name) == base.as_str())
            .map(|(id, _)| id)
            .collect();
        let inst = same_name_ids.len(); // 0-based index for the new node

        // When the second device of this name is added, retroactively number the first one.
        if inst == 1 {
            if let Some(first_id) = same_name_ids.into_iter().next() {
                if let Some(n) = self.snarl.get_node_mut(first_id) {
                    n.display_name = format!("{} #1", base);
                }
            }
        }

        let display_name = if inst == 0 {
            base.clone()
        } else {
            format!("{} #{}", base, inst + 1)
        };

        let node = NodeData {
            module_id: "device.source".to_string(),
            display_name,
            category: "Device".to_string(),
            inputs,
            outputs,
            params,
            subpatch: None,
            extra: Default::default(),
        };

        let pos = self.spawn_position();
        let new_id = if default_collapsed {
            self.snarl.insert_node_collapsed(pos, node)
        } else {
            self.snarl.insert_node(pos, node)
        };
        self.snarl.place_node(new_id);
        self.spawn_glow.insert(new_id, std::time::Instant::now());
    }

    /// Add a physical device's input pins as a sink node (e.g. MIDI OUT port).
    /// No-op if already present (keyed by device id).
    pub fn add_physical_sink(
        &mut self,
        device: &PhysicalDevice,
        default_collapsed: bool,
        _defaults: DeviceParamDefaults,
    ) {
        let already_present = self.snarl.nodes_ids_data().any(|(_, n)| {
            n.value.module_id == "device.sink"
                && n.value.params.get("device_id").and_then(|v| v.as_str()) == Some(&device.id)
        });
        if already_present {
            return;
        }

        let fixed_count = device.inputs.len();
        let inputs = device.inputs.iter()
            .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
            .collect();

        let mut params = HashMap::new();
        params.insert("device_id".to_string(), Value::String(device.id.clone()));
        params.insert("fixed_input_count".to_string(), Value::Number(fixed_count.into()));
        params.insert("input_pin_ids".to_string(), Value::Array(
            device.inputs.iter().map(|p| Value::String(p.id.clone())).collect(),
        ));

        let base = &device.display_name;
        let same_name_ids: Vec<NodeId> = self.snarl.nodes_ids_data()
            .filter(|(_, n)| n.value.module_id == "device.sink"
                && device_base_name(&n.value.display_name) == base.as_str())
            .map(|(id, _)| id)
            .collect();
        let inst = same_name_ids.len();

        if inst == 1 {
            if let Some(first_id) = same_name_ids.into_iter().next() {
                if let Some(n) = self.snarl.get_node_mut(first_id) {
                    n.display_name = format!("{} #1", base);
                }
            }
        }

        let display_name = if inst == 0 {
            base.clone()
        } else {
            format!("{} #{}", base, inst + 1)
        };

        let node = NodeData {
            module_id: "device.sink".to_string(),
            display_name,
            category: "Device".to_string(),
            inputs,
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        };

        let pos = self.spawn_position();
        let new_id = if default_collapsed {
            self.snarl.insert_node_collapsed(pos, node)
        } else {
            self.snarl.insert_node(pos, node)
        };
        self.snarl.place_node(new_id);
        self.spawn_glow.insert(new_id, std::time::Instant::now());
    }

    /// Add a virtual device as a single sink node with optional feedback output pins.
    /// No-op if already present (keyed by device id).
    pub fn add_virtual_sink(
        &mut self,
        device: &dyn VirtualDevice,
        default_collapsed: bool,
        defaults: DeviceParamDefaults,
    ) {
        self.add_virtual_sink_static(
            device.id(),
            &device.display_name().to_string(),
            device.sink_pins(),
            device.source_pins(),
            default_collapsed,
            defaults,
        );
    }

    /// Add a virtual-device sink node from static pin metadata, without needing a
    /// live `VirtualDevice` instance. Lets the UI place the node immediately while
    /// the device itself is built asynchronously by the device-ops worker (whose
    /// result lands in the shared pool). No-op if a node for `device_id` already
    /// exists. `sink_pins`/`source_pins` are the kind's static layouts (see
    /// `flexinput_virtual::kind_pin_metadata`).
    pub fn add_virtual_sink_static(
        &mut self,
        device_id: &str,
        display_name: &str,
        sink_pins: &[SinkPin],
        source_pins: &[SourcePin],
        default_collapsed: bool,
        defaults: DeviceParamDefaults,
    ) {
        let already_present = self.snarl.nodes_ids_data().any(|(_, n)| {
            n.value.module_id == "device.sink"
                && n.value.params.get("device_id").and_then(|v| v.as_str()) == Some(device_id)
        });
        if already_present { return; }

        let fixed_count = sink_pins.len();
        let inputs = sink_pins.iter()
            .map(|p: &SinkPin| PinDescriptor::new(p.display_name, p.signal_type))
            .collect();
        let outputs = source_pins.iter()
            .map(|p: &SourcePin| PinDescriptor::new(p.display_name, p.signal_type))
            .collect();

        let mut params = HashMap::new();
        params.insert("device_id".to_string(), Value::String(device_id.to_string()));
        params.insert("fixed_input_count".to_string(), Value::Number(fixed_count.into()));
        params.insert("input_pin_ids".to_string(), Value::Array(
            sink_pins.iter().map(|p| Value::String(p.id.to_string())).collect(),
        ));
        params.insert("output_pin_ids".to_string(), Value::Array(
            source_pins.iter().map(|p| Value::String(p.id.to_string())).collect(),
        ));
        // Mouse sensitivity is keymouse-only; harmless on other virtual sinks
        // since their header doesn't surface a slider for it.
        if device_id.starts_with("virtual.keymouse") {
            params.insert("mouse_sensitivity".to_string(),
                Value::from(defaults.mouse_sensitivity as f64));
        } else if device_id.starts_with("virtual.") {
            // Bake the user's default rumble shaping into the node so the pad is
            // self-describing per-patch (changing the Settings default later
            // won't retroactively reshape this saved pad), and so the absence of
            // these keys reliably marks a pre-rumble-defaults patch for
            // `migrate_loaded_snarl` to backfill with the legacy feel.
            params.insert("rumble_floor".to_string(),
                Value::from(defaults.rumble_floor as f64));
            params.insert("rumble_max".to_string(),
                Value::from(defaults.rumble_max as f64));
            params.insert("rumble_exp".to_string(),
                Value::from(defaults.rumble_exp as f64));
        }

        let node = NodeData {
            module_id: "device.sink".to_string(),
            display_name: display_name.to_string(),
            category: "Device".to_string(),
            inputs,
            outputs,
            params,
            subpatch: None,
            extra: Default::default(),
        };

        let pos = self.spawn_position();
        let new_id = if default_collapsed {
            self.snarl.insert_node_collapsed(pos, node)
        } else {
            self.snarl.insert_node(pos, node)
        };
        self.snarl.place_node(new_id);
        self.spawn_glow.insert(new_id, std::time::Instant::now());
    }
}

/// Produce a persistence-safe clone of a snarl for saving to disk. For Network
/// Send/Receive nodes whose `net_keep` flag is not set, strip the identity
/// params — the Send node's pasted peer code (`net_peer`) and the Receive node's
/// secret key (`net_secret`) — so a shared patch or a workspace/recovery backup
/// never leaks a pairing code or node key. With `net_keep` ticked the user has
/// opted in and they're preserved (stable code across restarts, travels with the
/// patch). Recurses into sub-patch inner snarls so nested network nodes are
/// covered too.
pub fn sanitize_snarl_for_save(snarl: &Snarl<NodeData>) -> Snarl<NodeData> {
    let mut out = snarl.clone();
    for node in out.nodes_mut() {
        sanitize_node_for_save(node);
    }
    out
}

fn sanitize_node_for_save(node: &mut NodeData) {
    if matches!(node.module_id.as_str(), "module.network_send" | "module.network_recv") {
        let keep = node.params.get("net_keep").and_then(|v| v.as_bool()).unwrap_or(false);
        if !keep {
            node.params.remove("net_peer");
            node.params.remove("net_secret");
        }
    }
    if let Some(sp) = node.subpatch.as_mut() {
        for inner in sp.snarl.nodes_mut() {
            sanitize_node_for_save(inner);
        }
    }
}

impl Canvas {
    /// Serialize the canvas + virtual device list to a `.fxp` file chosen by the user.
    /// Returns the chosen path on success so the caller can update the tab title.
    pub fn save_patch(
        &self,
        virtual_device_ids: Vec<String>,
        bound_exes: Vec<String>,
        auto_bypass: bool,
        easy_preset_path: Option<std::path::PathBuf>,
        easy_presets: std::collections::BTreeMap<usize, std::path::PathBuf>,
        overlay: OverlayLayout,
        config: OverlayLayout,
    ) -> Option<std::path::PathBuf> {
        let path = crate::overlay::with_overlay_not_topmost(|| {
            rfd::FileDialog::new()
                .add_filter("FlexInput Patch", &["fxp"])
                .set_file_name("patch.fxp")
                .save_file()
        })?;

        let patch = UiPatch {
            version: 1,
            // The patch's own settings, a layer being edited or not.
            snarl: sanitize_snarl_for_save(&self.base_snarl()),
            virtual_device_ids,
            bound_exes,
            auto_bypass,
            easy_preset_path,
            easy_presets,
            overlay,
            config,
            device_memory: self.device_memory.clone(),
            layers: self.saved_layers(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&patch) {
            let _ = std::fs::write(&path, json);
        }
        Some(path)
    }

    /// Open a `.fxp` file and return the loaded Canvas, virtual device IDs,
    /// bound exes, auto-bypass flag, the path, and the Easy-mode preset links
    /// (the primary's path older files kept, and each sub-patch's).
    /// Returns `None` if the user cancels or the file is invalid.
    pub fn load_patch() -> Option<(
        Canvas,
        Vec<String>,
        Vec<String>,
        bool,
        std::path::PathBuf,
        (Option<std::path::PathBuf>, std::collections::BTreeMap<usize, std::path::PathBuf>),
        OverlayLayout,
        OverlayLayout,
    )> {
        // Accept both `.fxp` (full patches) and `.fxsp` (sub-patch
        // presets). For .fxsp, build an empty canvas and drop in a
        // single `subpatch` node carrying the loaded UiSubPatch — the
        // user gets a one-click way to open a preset directly from
        // File→Load Patch, and the app.rs caller switches to Easy
        // mode if the result is Easy-compatible.
        let path = crate::overlay::with_overlay_not_topmost(|| {
            rfd::FileDialog::new()
                .add_filter("FlexInput Patch", &["fxp", "fxsp"])
                .add_filter("Full Patch (.fxp)", &["fxp"])
                .add_filter("Sub-Patch (.fxsp)", &["fxsp"])
                .pick_file()
        })?;

        let json = std::fs::read_to_string(&path).ok()?;
        let is_subpatch_file = path.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("fxsp"))
            .unwrap_or(false);

        if is_subpatch_file {
            // .fxsp → wrap into an Easy-shaped canvas.
            #[derive(serde::Deserialize)]
            struct SubPatchFileLite {
                #[allow(dead_code)]
                version: u32,
                sub_patch: crate::canvas::node::UiSubPatch,
            }
            let file: SubPatchFileLite = serde_json::from_str(&json).ok()?;
            let sp = file.sub_patch;
            let mut canvas = Canvas::new();
            // Build the outer `subpatch` node with pin descriptors
            // mirrored from the sub-patch's declared pins, so external
            // wires (added later in Advanced mode) line up correctly.
            use flexinput_core::PinDescriptor;
            let inputs: Vec<PinDescriptor> = sp.pins_in.iter()
                .map(|p| PinDescriptor::new(&p.name, p.signal_type))
                .collect();
            let outputs: Vec<PinDescriptor> = sp.pins_out.iter()
                .map(|p| PinDescriptor::new(&p.name, p.signal_type))
                .collect();
            let display = if sp.display_name.is_empty() {
                path.file_stem().map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Sub-patch".into())
            } else {
                sp.display_name.clone()
            };
            let node = NodeData {
                module_id: "subpatch".into(),
                display_name: display,
                category: "Patch".into(),
                inputs,
                outputs,
                params: std::collections::HashMap::new(),
                subpatch: Some(Box::new(sp)),
                extra: Default::default(),
            };
            canvas.snarl.insert_node(canvas.spawn_position(), node);
            return Some((
                canvas,
                Vec::new(),    // no virtual devices yet — Easy mode
                               // adds them when user picks an output
                Vec::new(),    // bound_exes
                false,         // auto_bypass
                path.clone(),
                // Record the fxsp path so Easy mode's restore_preset_link
                // can re-link (the lone sub-patch is the primary).
                (Some(path), Default::default()),
                OverlayLayout::default(), // presets carry no overlay
                OverlayLayout::default(), // …and no config overlay
            ));
        }

        // .fxp → normal full-patch load path.
        let patch: UiPatch = serde_json::from_str(&json).ok()?;
        let mut canvas = Canvas::new();
        canvas.snarl = patch.snarl;
        canvas.device_memory = patch.device_memory;
        canvas.layers = patch.layers;
        migrate_ds4_pin_ids(&mut canvas);
        migrate_loaded_snarl(&mut canvas.snarl);
        // Migrate the legacy device-id list the same way as the snarl, so the
        // caller (which seeds the deploy set from it) doesn't spin up a ViGEm
        // pad alongside the migrated HIDMaestro one. Dedup in case both the old
        // and new id were already present.
        let mut virtual_device_ids: Vec<String> = Vec::new();
        for id in patch.virtual_device_ids {
            let migrated = migrate_vigem_device_id(&id).unwrap_or(id);
            if !virtual_device_ids.contains(&migrated) {
                virtual_device_ids.push(migrated);
            }
        }
        Some((
            canvas,
            virtual_device_ids,
            patch.bound_exes,
            patch.auto_bypass,
            path,
            (patch.easy_preset_path, patch.easy_presets),
            patch.overlay,
            patch.config,
        ))
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

/// Rename DS4 pin IDs that were changed between v0.3 and v0.4 so that old
/// patches continue to route correctly.
fn migrate_ds4_pin_ids(canvas: &mut Canvas) {
    const RENAMES: &[(&str, &str)] = &[
        ("l2",           "left_trigger"),
        ("r2",           "right_trigger"),
        ("btn_cross",    "btn_south"),
        ("btn_circle",   "btn_east"),
        ("btn_square",   "btn_west"),
        ("btn_triangle", "btn_north"),
        ("btn_l1",       "btn_lb"),
        ("btn_r1",       "btn_rb"),
        ("btn_l2_dig",   "btn_lt_dig"),
        ("btn_r2_dig",   "btn_rt_dig"),
        ("btn_l3",       "btn_ls"),
        ("btn_r3",       "btn_rs"),
        ("btn_options",  "btn_start"),
        ("btn_share",    "btn_back"),
        ("btn_ps",       "btn_guide"),
    ];
    for (_, node) in canvas.snarl.nodes_ids_data_mut() {
        if node.value.module_id != "device.sink" { continue; }
        if let Some(Value::Array(ids)) = node.value.params.get_mut("input_pin_ids") {
            for id in ids.iter_mut() {
                if let Some(s) = id.as_str() {
                    if let Some(&(_, new)) = RENAMES.iter().find(|&&(old, _)| old == s) {
                        *id = Value::String(new.to_string());
                    }
                }
            }
        }
    }
}

/// Point a virtual-sink node at another device of the same pad — a DualSense
/// switched to or from its USB audio variant. The sink pins are the same, so
/// inputs stay as they are; the source pins become the new kind's, and each
/// wire from an output follows its pin id (one from a pin the new kind lacks is
/// dropped). The per-frame pool reconcile then builds the new device and
/// retires the old one.
pub fn switch_virtual_sink_device(snarl: &mut Snarl<NodeData>, node_id: NodeId, new_device_id: &str) {
    let Some((_, source, _)) =
        flexinput_virtual::kind_pin_metadata(&flexinput_virtual::kind_prefix(new_device_id), 0)
    else {
        return;
    };
    let Some(node) = snarl.get_node(node_id) else { return };
    let old_ids: Vec<String> = node.params
        .get("output_pin_ids")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let out_conns: Vec<(usize, InPinId)> = snarl.wires()
        .filter_map(|(o, i)| (o.node == node_id).then_some((o.output, i)))
        .collect();
    for &(out_idx, inp) in &out_conns {
        snarl.disconnect(OutPinId { node: node_id, output: out_idx }, inp);
    }
    if let Some(node) = snarl.get_node_mut(node_id) {
        node.params.insert("device_id".into(), Value::String(new_device_id.to_string()));
        node.outputs = source.iter().map(|p| PinDescriptor::new(p.display_name, p.signal_type)).collect();
        node.params.insert("output_pin_ids".into(), Value::Array(
            source.iter().map(|p| Value::String(p.id.to_string())).collect(),
        ));
    }
    for (out_idx, inp) in out_conns {
        let Some(id) = old_ids.get(out_idx) else { continue };
        if let Some(new_idx) = source.iter().position(|p| p.id == id) {
            snarl.connect(OutPinId { node: node_id, output: new_idx }, inp);
        }
    }
}

/// Strip a trailing " #N" suffix from a device display name, returning the base name.
fn device_base_name(name: &str) -> &str {
    if let Some(pos) = name.rfind(" #") {
        let suffix = &name[pos + 2..];
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return &name[..pos];
        }
    }
    name
}

/// A saved Feedback Control node has the inlets there were when it was made. New
/// ones go on the end of the list, so its wires stay on their pins: input `i + 1`
/// is `FEEDBACK_INLET_PINS[i]`, which is how the engine reads them.
fn extend_feedback_control_inlets(node: &mut NodeData) {
    use flexinput_core::automap::FEEDBACK_INLET_PINS;
    if node.module_id != "module.feedback_control" || node.inputs.is_empty() {
        return;
    }
    for pin in FEEDBACK_INLET_PINS.iter().skip(node.inputs.len() - 1) {
        node.inputs.push(PinDescriptor::new(pin.display_name, pin.signal_type).optional());
    }
}

/// The same for its outlets: output `i + 1` is `FEEDBACK_OUTLET_PINS[i]`, so the
/// taps a virtual pad gained (a DualSense's LEDs, adaptive triggers and measured
/// HD haptics) go on the end and the saved patch's wires stay where they were.
fn extend_feedback_control_outlets(node: &mut NodeData) {
    use flexinput_core::automap::FEEDBACK_OUTLET_PINS;
    if node.module_id != "module.feedback_control" || node.outputs.is_empty() {
        return;
    }
    for pin in FEEDBACK_OUTLET_PINS.iter().skip(node.outputs.len() - 1) {
        node.outputs.push(PinDescriptor::new(pin.display_name, pin.signal_type));
    }
}

/// A device's inputs renamed since a node could have been saved, old → new, for
/// [`sync_device_node_pins`]: a Steam Controller's grips took a DualSense's `hd*`
/// pins before they had their own. Only a pad that declares the new one and not
/// the old is renamed.
const RENAMED_DEVICE_INPUTS: &[(&str, &str)] = &[
    ("hd_l_amp", "grip_l_amp"), ("hd_l_freq", "grip_l_freq"),
    ("hd_r_amp", "grip_r_amp"), ("hd_r_freq", "grip_r_freq"),
    ("hd2_l_amp", "grip2_l_amp"), ("hd2_l_freq", "grip2_l_freq"),
    ("hd2_r_amp", "grip2_r_amp"), ("hd2_r_freq", "grip2_r_freq"),
];

/// A device.source's pins are frozen when the node is created, so a saved node
/// doesn't have the pins its pad gained since (feedback inputs, a Steam
/// Controller's trackpad press, its touch fields as sticks), or what its pad's
/// outputs are called now. A new output goes where the pad lists it - after the
/// nearest pin before it that the node has, its wires and those after it moved
/// along with their pins - and a new input after the ones it has; the outputs are
/// renamed in place. A MIDI port's or a raw pad's outputs are their own business
/// and get no new ones. Recurses into sub-patches. True if anything changed.
pub fn sync_device_node_pins(
    snarl: &mut Snarl<NodeData>,
    device: &flexinput_devices::PhysicalDevice,
) -> bool {
    let mut changed = false;
    let node_ids: Vec<NodeId> = snarl.nodes_ids_data().map(|(id, _)| id).collect();
    for node_id in node_ids {
        if let Some(sp) = snarl.get_node_mut(node_id).and_then(|n| n.subpatch.as_mut()) {
            changed |= sync_device_node_pins(&mut sp.snarl, device);
        }
        let Some(node) = snarl.get_node_mut(node_id) else { continue };
        if node.module_id != "device.source"
            || node.params.get("device_id").and_then(|v| v.as_str()) != Some(device.id.as_str())
        {
            continue;
        }
        let mut new_outputs = false;
        if let Some(Value::Array(ids)) = node.params.get_mut("output_pin_ids") {
            for (id, out) in ids.iter().zip(node.outputs.iter_mut()) {
                let pin = device.outputs.iter().find(|p| Some(p.id.as_str()) == id.as_str());
                if let Some(pin) = pin.filter(|p| p.display_name != out.name) {
                    out.name = pin.display_name.clone();
                    changed = true;
                }
            }
            let own_outputs = device.id.starts_with("midi_in:") || flexinput_core::raw_pad::is_raw_device_id(&device.id);
            new_outputs = !own_outputs && ids.len() == node.outputs.len();
        }
        if new_outputs {
            for (k, pin) in device.outputs.iter().enumerate() {
                let ids: Vec<String> = snarl
                    .get_node(node_id)
                    .and_then(|n| n.params.get("output_pin_ids").and_then(|v| v.as_array()))
                    .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default();
                if ids.iter().any(|id| *id == pin.id) {
                    continue;
                }
                let at = device.outputs[..k]
                    .iter()
                    .rev()
                    .find_map(|p| ids.iter().position(|id| *id == p.id))
                    .map_or(ids.len(), |i| i + 1);
                insert_device_output(snarl, node_id, at, pin);
                changed = true;
            }
        }
        let Some(node) = snarl.get_node_mut(node_id) else { continue };
        let Some(Value::Array(ids)) = node.params.get_mut("input_pin_ids") else { continue };
        // Pins and ids run in parallel; a node where they don't isn't this shape.
        if ids.len() != node.inputs.len() { continue; }
        // An input renamed since keeps its slot, and so its wires.
        let declares = |id: &str| device.inputs.iter().find(|p| p.id == id);
        for (old, new) in RENAMED_DEVICE_INPUTS {
            let Some(pin) = declares(new) else { continue };
            if declares(old).is_some() || ids.iter().any(|id| id.as_str() == Some(new)) { continue; }
            if let Some(i) = ids.iter().position(|id| id.as_str() == Some(old)) {
                ids[i] = Value::String(new.to_string());
                node.inputs[i].name = pin.display_name.clone();
                changed = true;
            }
        }
        for pin in &device.inputs {
            if !ids.iter().any(|id| id.as_str() == Some(pin.id.as_str())) {
                ids.push(Value::String(pin.id.clone()));
                node.inputs.push(PinDescriptor::new(&pin.display_name, pin.signal_type));
                changed = true;
            }
        }
    }
    changed
}

/// Put `pin` in as a device.source's output `at`: the wires of the outputs from there on
/// move along one with them, so each stays on its own pin.
fn insert_device_output(snarl: &mut Snarl<NodeData>, node: NodeId, at: usize, pin: &flexinput_devices::DevicePin) {
    let moved: Vec<(OutPinId, InPinId)> = snarl.wires().filter(|(o, _)| o.node == node && o.output >= at).collect();
    for (o, i) in &moved {
        snarl.disconnect(*o, *i);
    }
    if let Some(n) = snarl.get_node_mut(node) {
        let at = at.min(n.outputs.len());
        n.outputs.insert(at, PinDescriptor::new(&pin.display_name, pin.signal_type));
        if let Some(Value::Array(ids)) = n.params.get_mut("output_pin_ids") {
            ids.insert(at.min(ids.len()), Value::String(pin.id.clone()));
        }
    }
    for (o, i) in moved {
        snarl.connect(OutPinId { node, output: o.output + 1 }, i);
    }
}

/// Swap a device.source or device.sink node to a different physical device, preserving
/// wire connections by matching pin IDs between the old and new device.
fn replace_device_node(
    snarl: &mut Snarl<NodeData>,
    node_id: NodeId,
    new_device: &PhysicalDevice,
) {
    let Some(node) = snarl.get_node(node_id) else { return };
    let module_id = node.module_id.clone();
    let is_source = module_id == "device.source";
    let is_sink   = module_id == "device.sink";
    if !is_source && !is_sink { return; }

    // Capture old pin ID lists for name-based reconnection.
    let old_out_ids: Vec<String> = node.params
        .get("output_pin_ids")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| Value::as_str(v).unwrap_or("").to_string()).collect())
        .unwrap_or_default();
    let old_in_ids: Vec<String> = node.params
        .get("input_pin_ids")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| Value::as_str(v).unwrap_or("").to_string()).collect())
        .unwrap_or_default();

    // Snapshot all wires touching this node before modifying anything.
    let all_wires: Vec<(OutPinId, InPinId)> = snarl.wires().collect();
    let out_conns: Vec<(usize, InPinId)> = all_wires.iter()
        .filter_map(|(o, i)| if o.node == node_id { Some((o.output, *i)) } else { None })
        .collect();
    let in_conns: Vec<(usize, OutPinId)> = all_wires.iter()
        .filter_map(|(o, i)| if i.node == node_id { Some((i.input, *o)) } else { None })
        .collect();

    // Disconnect everything first.
    for &(out_idx, inp) in &out_conns {
        snarl.disconnect(OutPinId { node: node_id, output: out_idx }, inp);
    }
    for &(in_idx, out) in &in_conns {
        snarl.disconnect(out, InPinId { node: node_id, input: in_idx });
    }

    // Update node data.
    if let Some(node) = snarl.get_node_mut(node_id) {
        node.display_name = new_device.display_name.clone();
        node.params.insert("device_id".to_string(), Value::String(new_device.id.clone()));
        if is_source {
            node.outputs = new_device.outputs.iter()
                .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
                .collect();
            node.inputs = new_device.inputs.iter()
                .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
                .collect();
            node.params.insert("output_pin_ids".to_string(), Value::Array(
                new_device.outputs.iter().map(|p| Value::String(p.id.clone())).collect(),
            ));
            node.params.insert("input_pin_ids".to_string(), Value::Array(
                new_device.inputs.iter().map(|p| Value::String(p.id.clone())).collect(),
            ));
        } else {
            node.inputs = new_device.inputs.iter()
                .map(|p| PinDescriptor::new(&p.display_name, p.signal_type))
                .collect();
            node.outputs = vec![];
            node.params.insert("fixed_input_count".to_string(),
                Value::Number((new_device.inputs.len() as u64).into()));
            node.params.insert("input_pin_ids".to_string(), Value::Array(
                new_device.inputs.iter().map(|p| Value::String(p.id.clone())).collect(),
            ));
        }
    }

    // Reconnect wires by matching old pin IDs to new pin positions.
    // Falls back to cross-controller aliases when an exact match is absent.
    let new_out_ids: Vec<&str> = new_device.outputs.iter().map(|p| p.id.as_str()).collect();
    let new_in_ids:  Vec<&str> = new_device.inputs.iter().map(|p| p.id.as_str()).collect();

    for (old_idx, target) in out_conns {
        if let Some(pin_id) = old_out_ids.get(old_idx) {
            if let Some(new_idx) = resolve_pin(pin_id, &new_out_ids) {
                snarl.connect(OutPinId { node: node_id, output: new_idx }, target);
            }
        }
    }
    for (old_idx, source) in in_conns {
        if let Some(pin_id) = old_in_ids.get(old_idx) {
            if let Some(new_idx) = resolve_pin(pin_id, &new_in_ids) {
                snarl.connect(source, InPinId { node: node_id, input: new_idx });
            }
        }
    }
}

/// Cross-controller pin equivalence groups (positional / functional equivalents).
const COMPAT_GROUPS: &[&[&str]] = &[
    // Face buttons by position
    &["btn_cross",    "btn_b",      "btn_south"],   // South
    &["btn_circle",   "btn_a",      "btn_east"],    // East
    &["btn_square",   "btn_y",      "btn_west"],    // West
    &["btn_triangle", "btn_x",      "btn_north"],   // North
    // Shoulder bumpers
    &["btn_l1",       "btn_l",      "btn_lb"],
    &["btn_r1",       "btn_r",      "btn_rb"],
    // Triggers: analog float ↔ digital bool
    &["l2",           "left_trigger",  "btn_zl"],
    &["r2",           "right_trigger", "btn_zr"],
    // Stick clicks
    &["btn_l3",       "btn_ls"],
    &["btn_r3",       "btn_rs"],
    // Menu buttons
    &["btn_options",  "btn_plus",   "btn_start"],
    &["btn_share",    "btn_minus",  "btn_back"],
    &["btn_ps",       "btn_home",   "btn_guide"],
    // Extra action buttons (mic mute ↔ capture/screenshot)
    &["btn_mute",     "btn_capture"],
];

/// Subtle outline pulse around recently-added nodes. Queries the real
/// per-node `NodeState` from snarl's egui memory so the halo matches the
/// node's actual screen rect — including after collapse and after snarl's
/// first-frame size measurement. Painted in a foreground layer so the
/// glow sits above the node frame, not behind it.
///
/// Skips the very first frame after spawn because snarl hasn't measured
/// the node yet on that frame; drawing then would produce a halo of the
/// wrong size (and snarl will request a discard / re-paint anyway).
fn draw_spawn_glow(
    ui: &mut egui::Ui,
    snarl_id: egui::Id,
    snarl_rect: egui::Rect,
    snarl: &Snarl<NodeData>,
    glow: &mut std::collections::HashMap<egui_snarl::NodeId, std::time::Instant>,
) {
    use egui_snarl::ui::{NodeState, SnarlState};
    const DURATION_MS: f32 = 600.0;
    const FRAME_SKIP_MS: f32 = 16.0; // skip the first ~one frame
    if glow.is_empty() { return; }
    let now = std::time::Instant::now();
    glow.retain(|_, t| now.duration_since(*t).as_secs_f32() * 1000.0 < DURATION_MS);
    if glow.is_empty() { return; }
    request_repaint_throttled(ui.ctx());

    // Canvas → screen transform.
    let st = SnarlState::load(ui.ctx(), snarl_id, snarl, snarl_rect, 0.2, 2.0);
    let t = st.to_global();

    // Foreground painter — above snarl's node and wire layers.
    let layer = egui::LayerId::new(egui::Order::Foreground, snarl_id.with("spawn_glow"));
    let mut painter = ui.ctx().layer_painter(layer);
    painter.set_clip_rect(snarl_rect);

    let style = ui.ctx().style();
    for (&node_id, &spawn_t) in glow.iter() {
        let age_ms = now.duration_since(spawn_t).as_secs_f32() * 1000.0;
        if age_ms < FRAME_SKIP_MS { continue; }
        let Some(info) = snarl.get_node_info(node_id) else { continue; };

        // Pull the snarl-measured node size for this node.
        let ns_id = snarl_id.with(("snarl-node", node_id));
        let ns = NodeState::load(ui.ctx(), ns_id, &style.spacing);
        // openness 1.0 if open, 0.0 if collapsed (snarl interpolates but
        // we don't need the in-between for a brief flash).
        let openness = if info.open { 1.0 } else { 0.0 };
        let canvas_rect = ns.node_rect(info.pos, openness);
        // Transform to screen space.
        let top_left = canvas_rect.min.to_vec2() * t.scaling + t.translation;
        let size     = canvas_rect.size() * t.scaling;
        let rect     = egui::Rect::from_min_size(top_left.to_pos2(), size);

        let p = (age_ms / DURATION_MS).clamp(0.0, 1.0);
        let alpha = (1.0 - p).powf(1.5);
        let halo  = egui::Color32::from_rgba_unmultiplied(120, 180, 255, (180.0 * alpha) as u8);
        let bloom = egui::Color32::from_rgba_unmultiplied(120, 180, 255, (45.0 * alpha) as u8);

        painter.rect_stroke(
            rect.expand(7.0),
            egui::CornerRadius::same(10),
            egui::Stroke::new(8.0_f32, bloom),
            egui::epaint::StrokeKind::Outside,
        );
        painter.rect_stroke(
            rect.expand(3.0),
            egui::CornerRadius::same(8),
            egui::Stroke::new(2.5_f32, halo),
            egui::epaint::StrokeKind::Outside,
        );
    }
}

/// Shared egui data key for the see-through toggle. The zoom overlay writes
/// here when the eye icon is clicked; `FlexInputApp::update` reads it each
/// frame and reflects the value into `settings.see_through_active` so the
/// panel/window-fill alpha override takes effect.
///
/// Lives in a `Cell`-style data slot so neither the canvas nor the app need
/// to thread a mutable reference through `Canvas::show`. Default value
/// `false` means the very first frame after launch matches the persisted
/// setting once the app writes it back.
pub const SEE_THROUGH_DATA_KEY: &str = "flexinput::see_through_active";

/// egui temp-data slot holding the layout grid every canvas uses this frame
/// (`Option<egui_snarl::ui::GridLayout>`), written from the settings each frame.
pub const CANVAS_GRID_KEY: &str = "flexinput::canvas_grid";

/// Publishes the layout grid for this frame's canvases.
pub fn set_canvas_grid(ctx: &egui::Context, grid: Option<egui_snarl::ui::GridLayout>) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(CANVAS_GRID_KEY), grid));
}

/// egui temp-data slot holding the grid's settings (`settings::CanvasGrid`).
/// The app publishes them each frame, the zoom toolbar's grid menu edits them
/// in place, and the app saves the edits it finds there.
pub const CANVAS_GRID_SETTINGS_KEY: &str = "flexinput::canvas_grid_settings";

/// Publishes the grid's settings for the zoom toolbar's grid menu.
pub fn set_canvas_grid_settings(ctx: &egui::Context, settings: crate::settings::CanvasGrid) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(CANVAS_GRID_SETTINGS_KEY), settings));
}

/// The grid's settings as last published or edited.
pub fn canvas_grid_settings(ctx: &egui::Context) -> Option<crate::settings::CanvasGrid> {
    ctx.data(|d| d.get_temp::<crate::settings::CanvasGrid>(egui::Id::new(CANVAS_GRID_SETTINGS_KEY)))
}

/// The layout grid canvases use this frame; none until the settings publish one.
pub fn canvas_grid(ctx: &egui::Context) -> Option<egui_snarl::ui::GridLayout> {
    ctx.data(|d| d.get_temp::<Option<egui_snarl::ui::GridLayout>>(egui::Id::new(CANVAS_GRID_KEY)))
        .flatten()
}
pub const SEE_THROUGH_ALPHA_KEY: &str = "flexinput::see_through_alpha";

/// Lower-right overlay with canvas zoom controls.
/// Layout (left → right): [grid] [wires] [arrange] [−] [100%] [+] [fit].
/// Painted in a foreground egui Area so the strip sits visually above
/// and interactively above the snarl node layer. Returns whether Arrange was clicked: the
/// caller has the patch to move and the undo stack to remember it on.
fn draw_zoom_controls(
    ui: &mut egui::Ui,
    snarl_id: egui::Id,
    snarl_rect: egui::Rect,
    snarl: &Snarl<NodeData>,
) -> bool {
    use egui_snarl::ui::SnarlState;

    const MIN_SCALE: f32 = 0.2;
    const MAX_SCALE: f32 = 2.0;

    let mut state = SnarlState::load(ui.ctx(), snarl_id, snarl, snarl_rect, MIN_SCALE, MAX_SCALE);
    let cur_scale = state.to_global().scaling;
    let pct = (cur_scale * 100.0).round() as i32;

    // Pre-measure the strip so we can compute a bottom-right placement.
    // Layout: [grid] [wires] [arrange] [-] [zoom%] [+] [fit] ≈ 24 × 6 + 48 + paddings
    let margin = 10.0_f32;
    let est_w  = 252.0_f32;
    let est_h  = 36.0_f32;
    let anchor = egui::pos2(
        snarl_rect.right()  - est_w - margin,
        snarl_rect.bottom() - est_h - margin,
    );

    // Foreground area placed at an absolute screen-space position inside
    // the snarl rect, so it stays anchored to the canvas (not the
    // viewport / side panels).
    let area = egui::Area::new(snarl_id.with("zoom_overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor)
        .interactable(true);

    let mut clicked_minus  = false;
    let mut clicked_reset  = false;
    let mut clicked_plus   = false;
    let mut clicked_fit    = false;
    let mut clicked_arrange = false;

    area.show(ui.ctx(), |ui| {
        let bg = ui.visuals().window_fill();
        let frame = egui::Frame::default()
            .fill(egui::Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 230))
            .stroke(egui::Stroke::new(
                1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color))
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(6, 4));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                // (See-through eye toggle relocated to the title bar so it
                // works from both Easy and Advanced mode — see
                // `app::render_eye_toggle`.)

                grid_menu(ui);
                wires_menu(ui);
                const ARRANGE_SVG: &[u8] = include_bytes!("../../../../app/assets/arrange.svg");
                clicked_arrange = ui
                    .add(toolbar_icon_button(ui, ARRANGE_SVG, "⇶"))
                    .on_hover_text(concat!(
                        "Arrange the patch: modules in columns along the signal's path, inputs on ",
                        "the left and outputs on the right, each at the height its wires come in at. ",
                        "Undo puts them back.",
                    ))
                    .clicked();

                clicked_minus = ui.add(egui::Button::new(
                    egui::RichText::new("−").monospace())
                    .min_size(egui::vec2(24.0, 22.0)))
                    .on_hover_text("Zoom out")
                    .clicked();
                // Current-zoom display doubles as the "reset to 100%"
                // button — visually it looks like a button, so the
                // affordance is obvious without a dedicated 100% label.
                clicked_reset = ui.add(egui::Button::new(
                    egui::RichText::new(format!("{}%", pct)).monospace())
                    .min_size(egui::vec2(48.0, 22.0)))
                    .on_hover_text("Reset to 100%")
                    .clicked();
                clicked_plus = ui.add(egui::Button::new(
                    egui::RichText::new("+").monospace())
                    .min_size(egui::vec2(24.0, 22.0)))
                    .on_hover_text("Zoom in")
                    .clicked();
                clicked_fit = ui.add(egui::Button::new(
                    egui::RichText::new("⛶").monospace())
                    .min_size(egui::vec2(24.0, 22.0)))
                    .on_hover_text("Fit all nodes")
                    .clicked();
            });
        });
    });

    if clicked_minus {
        let new_scale = (cur_scale / 1.25).clamp(MIN_SCALE, MAX_SCALE);
        zoom_about(&mut state, snarl_rect.center(), new_scale);
    }
    if clicked_reset {
        zoom_about(&mut state, snarl_rect.center(), 1.0);
    }
    if clicked_plus {
        let new_scale = (cur_scale * 1.25).clamp(MIN_SCALE, MAX_SCALE);
        zoom_about(&mut state, snarl_rect.center(), new_scale);
    }
    if clicked_fit {
        // Match snarl's own double-click "fit-to-view" behavior: union
        // of each node's full RECT (top-left + measured size), not just
        // its top-left position. Without the size, large nodes would
        // poke off the right/bottom of the framed view.
        use egui_snarl::ui::NodeState;
        let style = ui.ctx().style();
        let mut bb = egui::Rect::NOTHING;
        for (node_id, info) in snarl.nodes_ids_data() {
            let ns_id = snarl_id.with(("snarl-node", node_id));
            let ns = NodeState::load(ui.ctx(), ns_id, &style.spacing);
            let openness = if info.open { 1.0 } else { 0.0 };
            let r = ns.node_rect(info.pos, openness);
            bb = bb.union(r);
        }
        if bb.is_finite() {
            bb = bb.expand(100.0);
            state.look_at(bb, snarl_rect, MIN_SCALE, MAX_SCALE);
        }
    }

    state.store(snarl, ui.ctx());
    clicked_arrange
}

/// The zoom toolbar's grid menu: the layout grid's settings, edited in their
/// ctx slot (the app saves them from there).
fn grid_menu(ui: &mut egui::Ui) {
    let Some(mut grid) = canvas_grid_settings(ui.ctx()) else { return };
    let before = grid;
    const GRID_SVG: &[u8] = include_bytes!("../../../../app/assets/grid.svg");
    let button = toolbar_icon_button(ui, GRID_SVG, "#");
    let resp = egui::containers::menu::MenuButton::from_button(button)
        .ui(ui, |ui| {
            use egui_snarl::ui::GridStyle;
            ui.set_min_width(200.0);
            ui.checkbox(&mut grid.show, "Show the grid");
            ui.add_enabled_ui(grid.show, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.selectable_value(&mut grid.style, GridStyle::Lines, "Lines");
                    ui.selectable_value(&mut grid.style, GridStyle::Dashed, "Dashed");
                    ui.selectable_value(&mut grid.style, GridStyle::Crosses, "Crosses");
                });
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.label(egui::RichText::new("Brighter every").small().weak());
                    for &n in crate::settings::CanvasGrid::ACCENT_CHOICES {
                        let text = if n == 0 { "Off".to_string() } else { n.to_string() };
                        ui.selectable_value(&mut grid.accent_every, n, text);
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.label(egui::RichText::new("Brightness").small().weak());
                    ui.add(
                        egui::Slider::new(&mut grid.brightness, 0.25..=4.0)
                            .logarithmic(true)
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                    )
                    .on_hover_text("How bright the grid is drawn. Low-contrast themes need it brighter.");
                });
            });
            ui.separator();
            ui.checkbox(&mut grid.snap, "Snap modules to the grid").on_hover_text(concat!(
                "Modules sit with their edges in the middle of a block and are whole blocks in ",
                "size, so there's always a block between two. Hold Alt while dragging to place ",
                "one freely.",
            ));
            ui.add_enabled_ui(grid.snap, |ui| {
                ui.checkbox(&mut grid.push, "Push modules out of the way").on_hover_text(concat!(
                    "A module dropped onto others, or grown into them, moves them aside. So does ",
                    "one added on top of them.",
                ));
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Transitions").small().weak());
                ui.add(egui::Slider::new(&mut grid.transition_ms, 0.0..=400.0).max_decimals(0).custom_formatter(|v, _| {
                    if v <= 0.0 { "Off".into() } else { format!("{v:.0} ms") }
                }))
                .on_hover_text(concat!(
                    "How long a module takes to glide to where it moved - a step along the grid ",
                    "as it's dragged, one pushed aside, an arrange, an undo - and its wires to their ",
                    "new routes. Off jumps.",
                ));
            });
        })
        .0;
    resp.on_hover_text("Layout grid");
    if grid != before {
        set_canvas_grid_settings(ui.ctx(), grid);
    }
}

/// The zoom toolbar's wires menu: how wires are drawn and lit, in the same
/// settings slot as the grid menu.
fn wires_menu(ui: &mut egui::Ui) {
    let Some(mut grid) = canvas_grid_settings(ui.ctx()) else { return };
    let before = grid;
    const WIRES_SVG: &[u8] = include_bytes!("../../../../app/assets/wires.svg");
    let button = toolbar_icon_button(ui, WIRES_SVG, "~");
    let small = |text: &str| egui::RichText::new(text).small().weak();
    let resp = egui::containers::menu::MenuButton::from_button(button)
        .ui(ui, |ui| {
            use crate::settings::AutomapGlow;
            use egui_snarl::ui::WireRouting;
            ui.set_min_width(240.0);

            ui.label(small("Route"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut grid.wires, WireRouting::Direct, "Direct")
                    .on_hover_text("A plain curve from pin to pin, over whatever's in between.");
                ui.selectable_value(&mut grid.wires, WireRouting::Around, "Around").on_hover_text(concat!(
                    "The shortest way round the modules in the way, straight wherever nothing is: ",
                    "a flowing curve. Wires going round a module together go round it side by side.",
                ));
                ui.selectable_value(&mut grid.wires, WireRouting::Grid, "Along the grid").on_hover_text(concat!(
                    "Along the grid's lines through the gaps, side by side where they share one, ",
                    "like traces on a circuit board.",
                ));
            });
            if grid.wires == WireRouting::Around {
                ui.horizontal(|ui| {
                    ui.label(small("Clearance"));
                    ui.add(egui::Slider::new(&mut grid.clearance, 0.0..=48.0).suffix(" pt").max_decimals(0))
                        .on_hover_text("How wide a berth wires give the modules they go round.");
                });
            }
            ui.horizontal(|ui| {
                ui.label(small("Opacity"));
                ui.add(egui::Slider::new(&mut grid.wire_opacity, 0.0..=1.0).custom_formatter(|v, _| {
                    if v <= 0.0 { "Hidden".into() } else { format!("{:.0}%", v * 100.0) }
                }))
                .on_hover_text(concat!(
                    "How see-through the wires are, from hidden to solid. A hovered or selected ",
                    "module's wires show whole whatever this is.",
                ));
            });
            ui.add_enabled_ui(grid.wire_opacity < 1.0, |ui| {
                ui.checkbox(&mut grid.wire_activity_reveals, "Activity shows wires").on_hover_text(
                    "A see-through wire shows more of itself the more its signal is doing.",
                );
            });
            ui.horizontal(|ui| {
                ui.label(small("Highlight"));
                ui.add(egui::Slider::new(&mut grid.focus, 0.0..=1.0).custom_formatter(|v, _| {
                    if v <= 0.0 { "Off".into() } else { format!("{:.0}%", v * 100.0) }
                }))
                .on_hover_text(concat!(
                    "How much a hovered or selected module's wires stand out: they thicken a ",
                    "little and the rest of the patch dims.",
                ));
            });

            ui.separator();
            ui.label(small("Activity glow"));
            ui.horizontal(|ui| {
                crate::widgets::range_slider(ui, &mut grid.glow_min, &mut grid.glow_max, 0.0..=1.0, 150.0)
                    .on_hover_text(concat!(
                        "How strongly pins and wires light up with activity: the least any activity ",
                        "glows (left handle) to the most full activity does (right handle). Both at ",
                        "the left turns the glow off.",
                    ));
                ui.label(egui::RichText::new(format!(
                    "{:.0}–{:.0}%",
                    grid.glow_min * 100.0,
                    grid.glow_max * 100.0
                ))
                .small()
                .monospace());
            });
            ui.label(small("An Auto-Map bus glows for"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut grid.automap_glow, AutomapGlow::Any, "Any value")
                    .on_hover_text("Any reading of the device away from zero.");
                ui.selectable_value(&mut grid.automap_glow, AutomapGlow::Changes, "Movement").on_hover_text(concat!(
                    "Readings moving away from where they rest: a pad lying still (its ",
                    "accelerometer reading gravity) or a value left somewhere stops glowing once ",
                    "it settles. Something held over keeps glowing for a good while.",
                ));
                ui.selectable_value(&mut grid.automap_glow, AutomapGlow::Live, "Live input").on_hover_text(concat!(
                    "Only readings that mean something right now: a touchpad's position and ",
                    "pressure count only while there's a touch.",
                ));
            });
        })
        .0;
    resp.on_hover_text("Wires");
    if grid != before {
        set_canvas_grid_settings(ui.ctx(), grid);
    }
}

/// A zoom-toolbar button showing an SVG icon (drawn white, tinted like the other
/// buttons' text), rasterized once per pixel density; `fallback` text if the SVG
/// doesn't render.
fn toolbar_icon_button(ui: &egui::Ui, svg: &'static [u8], fallback: &str) -> egui::Button<'static> {
    let px = (16.0 * ui.ctx().pixels_per_point()).round() as u32;
    let key = egui::Id::new(("toolbar_icon", svg.as_ptr() as usize, px));
    let tex = crate::widgets::tex_cache::get(ui.ctx(), key).or_else(|| {
        let text = std::str::from_utf8(svg).ok()?;
        let img = crate::canvas::viewer::rasterize_svg_recolored(
            text, px, px, "override", egui::Color32::TRANSPARENT,
        )?;
        let handle = ui.ctx().load_texture(format!("toolbar_icon_{:p}", svg.as_ptr()), img, egui::TextureOptions::LINEAR);
        crate::widgets::tex_cache::put(ui.ctx(), key, handle.clone());
        Some(handle)
    });
    match tex {
        Some(tex) => egui::Button::image(
            egui::Image::new(&tex)
                .fit_to_exact_size(egui::vec2(16.0, 16.0))
                .tint(ui.visuals().widgets.inactive.fg_stroke.color),
        ),
        None => egui::Button::new(egui::RichText::new(fallback.to_owned()).monospace()),
    }
    .min_size(egui::vec2(24.0, 22.0))
}

/// Apply a new zoom level while keeping `pivot` (screen-space point) fixed.
fn zoom_about(state: &mut egui_snarl::ui::SnarlState, pivot: egui::Pos2, new_scale: f32) {
    let t = state.to_global();
    let cur_scale = t.scaling;
    if (new_scale - cur_scale).abs() < 1e-4 { return; }
    // Solve: new translation such that new_to_global maps the same canvas
    // point under `pivot` to `pivot` again.
    //   pivot_canvas = (pivot - t.translation) / cur_scale
    //   pivot = pivot_canvas * new_scale + new_translation
    let pivot_canvas = (pivot - t.translation) / cur_scale;
    let new_translation = pivot - pivot_canvas * new_scale;
    state.set_to_global(egui::emath::TSTransform {
        translation: new_translation,
        scaling: new_scale,
    });
}

/// Find the position of `old_id` in `candidates`, with alias fallback.
fn resolve_pin(old_id: &str, candidates: &[&str]) -> Option<usize> {
    if let Some(i) = candidates.iter().position(|&id| id == old_id) {
        return Some(i);
    }
    for group in COMPAT_GROUPS {
        if group.contains(&old_id) {
            for &alias in *group {
                if alias != old_id {
                    if let Some(i) = candidates.iter().position(|&id| id == alias) {
                        return Some(i);
                    }
                }
            }
        }
    }
    None
}

// ── Selected-node grouping into a subpatch ────────────────────────────────────

/// Result of attempting to group selected nodes into a subpatch.
#[derive(Debug)]
pub enum GroupResult {
    /// Grouping succeeded; the new subpatch `NodeId` is returned.
    /// Non-AutoMap boundary wires were dropped; AutoMap boundary wires got inlet/outlet ports.
    /// (The payload is only read by unit tests; production callers use `matches!`.)
    #[allow(dead_code)]
    Ok(NodeId),
    /// Nothing to group — the selection was empty.
    EmptySelection,
}

/// Classification of a wire relative to the selected node set.
#[derive(Debug)]
struct BoundaryWire {
    /// Source pin in the outer canvas.
    out_id: OutPinId,
    /// Destination pin in the outer canvas.
    in_id: InPinId,
    /// Signal type carried by the wire (from the output-side pin).
    signal_type: SignalType,
    /// True if data flows FROM outside into the selected set (incoming).
    /// False if data flows FROM inside the selected set to outside (outgoing).
    incoming: bool,
    /// Pin name on the boundary (used as subpatch inlet/outlet display name).
    pin_name: String,
}

/// Attempt to group `selected` nodes into a new `subpatch` node.
///
/// Phase-1 constraint: only wires whose signal type is `AutoMap` or whose
/// output-side pin name is a canonical `ALL_PINS` ID are allowed to cross
/// the subpatch boundary. Non-conforming boundary wires cause the operation
/// to return `GroupResult::NonCanonicalBoundaryPin`.
///
/// On success, selected nodes are removed from the outer canvas, their
/// internal wires are preserved inside the inner snarl, and one
/// `subpatch.inlet` / `subpatch.outlet` node is inserted per boundary wire.
/// The outer canvas receives a single `subpatch` node wired to all former
/// boundary connections. An undo snapshot is taken before any mutations.
pub fn group_into_subpatch(
    snarl: &mut Snarl<NodeData>,
    undo_stack: &mut Vec<Snarl<NodeData>>,
    selected: &[NodeId],
) -> GroupResult {
    if selected.is_empty() {
        return GroupResult::EmptySelection;
    }

    let selected_set: HashSet<NodeId> = selected.iter().copied().collect();

    // ── Classify all wires in the outer canvas ────────────────────────────────

    let all_wires: Vec<(OutPinId, InPinId)> = snarl.wires().collect();

    let mut boundary_wires: Vec<BoundaryWire> = Vec::new();

    for &(out_id, in_id) in &all_wires {
        let from_inside = selected_set.contains(&out_id.node);
        let to_inside   = selected_set.contains(&in_id.node);

        if from_inside == to_inside {
            // Both inside or both outside — internal or fully external; skip.
            continue;
        }

        // Determine signal type from the output-side pin.
        let (sig_type, pin_name) = if from_inside {
            // Outgoing: from selected node's output pin to outside.
            let t = snarl.get_node(out_id.node)
                .and_then(|n| n.outputs.get(out_id.output))
                .map(|p| (p.signal_type, p.name.clone()))
                .unwrap_or((SignalType::Any, String::new()));
            t
        } else {
            // Incoming: from outside into selected node's input pin.
            // Use the output-side type (the signal being produced).
            let t = snarl.get_node(out_id.node)
                .and_then(|n| n.outputs.get(out_id.output))
                .map(|p| (p.signal_type, p.name.clone()))
                .unwrap_or((SignalType::Any, String::new()));
            t
        };

        // ── Boundary wire policy ──────────────────────────────────────────────
        // AutoMap-typed signals or canonical AutoMap pin names get an inlet/outlet
        // port and are reconnected through the subpatch boundary.
        // All other signal types (Float, Bool, Vec2, etc.) are dropped — the
        // external wire is removed and not reconnected. This matches the intent:
        // grouping disconnects non-AutoMap boundary wires; the user can rewire
        // manually or use AutoMap routing for inter-patch signal flow.
        let is_automap_boundary = sig_type == SignalType::AutoMap
            || flexinput_core::automap::ALL_PINS.iter().any(|ap| ap.id == pin_name);

        if !is_automap_boundary {
            // Drop this boundary wire — don't reconnect, don't block grouping.
            continue;
        }

        boundary_wires.push(BoundaryWire {
            out_id,
            in_id,
            signal_type: sig_type,
            incoming: !from_inside,
            pin_name,
        });
    }

    // ── Snapshot undo state before mutating ───────────────────────────────────

    let mut snap = snarl.clone();
    crate::app::graph::strip_display_buffers(&mut snap);
    undo_stack.push(snap);
    if undo_stack.len() > MAX_UNDO {
        undo_stack.remove(0);
    }

    // ── Build inner snarl: copy selected nodes ────────────────────────────────

    let mut inner_snarl: Snarl<NodeData> = Snarl::new();

    // Map from outer NodeId to inner NodeId so we can reconnect internal wires.
    let mut outer_to_inner: HashMap<NodeId, NodeId> = HashMap::new();

    for &outer_id in selected {
        if let Some(info) = snarl.get_node_info(outer_id) {
            let inner_id = inner_snarl.insert_node(info.pos, info.value.clone());
            outer_to_inner.insert(outer_id, inner_id);
        }
    }

    // Restore internal wires inside the inner snarl.
    for &(out_id, in_id) in &all_wires {
        if selected_set.contains(&out_id.node) && selected_set.contains(&in_id.node) {
            if let (Some(&inner_out_node), Some(&inner_in_node)) = (
                outer_to_inner.get(&out_id.node),
                outer_to_inner.get(&in_id.node),
            ) {
                inner_snarl.connect(
                    OutPinId { node: inner_out_node, output: out_id.output },
                    InPinId  { node: inner_in_node,  input:  in_id.input  },
                );
            }
        }
    }

    // ── Insert inlet / outlet nodes for boundary wires ────────────────────────
    // Each boundary wire gets its own inlet or outlet node.
    // pin_index is assigned in order (0, 1, 2, …) separately for inlets and outlets.

    let mut inlet_idx: usize = 0;
    let mut outlet_idx: usize = 0;

    // Map: (outer OutPinId, outer InPinId) → inner inlet NodeId
    let mut inlet_map:  HashMap<(OutPinId, InPinId), NodeId> = HashMap::new();
    // Map: (outer OutPinId, outer InPinId) → inner outlet NodeId
    let mut outlet_map: HashMap<(OutPinId, InPinId), NodeId> = HashMap::new();

    // Centroid of selected nodes for inlet/outlet placement.
    let centroid = {
        let positions: Vec<egui::Pos2> = selected.iter()
            .filter_map(|&id| snarl.get_node_info(id).map(|n| n.pos))
            .collect();
        let n = positions.len() as f32;
        if n > 0.0 {
            egui::pos2(
                positions.iter().map(|p| p.x).sum::<f32>() / n,
                positions.iter().map(|p| p.y).sum::<f32>() / n,
            )
        } else {
            egui::pos2(0.0, 0.0)
        }
    };

    for bw in &boundary_wires {
        if bw.incoming {
            // Insert a subpatch.inlet node in the inner snarl.
            let mut params = HashMap::new();
            params.insert("pin_index".to_string(),
                Value::Number(inlet_idx.into()));
            params.insert("signal_type".to_string(),
                serde_json::to_value(bw.signal_type).unwrap_or(Value::Null));

            let inlet_node = NodeData {
                module_id: "subpatch.inlet".to_string(),
                display_name: bw.pin_name.clone(),
                category: "SubPatch".to_string(),
                inputs: vec![],
                outputs: vec![PinDescriptor::new("out", bw.signal_type)],
                params,
                subpatch: None,
                extra: Default::default(),
            };

            // Position inlets to the left of the centroid.
            let pos = egui::pos2(
                centroid.x - 220.0,
                centroid.y + (inlet_idx as f32 * 60.0),
            );
            let inner_inlet_id = inner_snarl.insert_node(pos, inlet_node);
            inlet_map.insert((bw.out_id, bw.in_id), inner_inlet_id);

            // Wire: inlet.out → inner destination node's input.
            if let Some(&inner_dst) = outer_to_inner.get(&bw.in_id.node) {
                inner_snarl.connect(
                    OutPinId { node: inner_inlet_id, output: 0 },
                    InPinId  { node: inner_dst,       input:  bw.in_id.input },
                );
            }

            inlet_idx += 1;
        } else {
            // Insert a subpatch.outlet node in the inner snarl.
            let mut params = HashMap::new();
            params.insert("pin_index".to_string(),
                Value::Number(outlet_idx.into()));
            params.insert("signal_type".to_string(),
                serde_json::to_value(bw.signal_type).unwrap_or(Value::Null));

            let outlet_node = NodeData {
                module_id: "subpatch.outlet".to_string(),
                display_name: bw.pin_name.clone(),
                category: "SubPatch".to_string(),
                inputs: vec![PinDescriptor::new("in", bw.signal_type)],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            };

            // Position outlets to the right of the centroid.
            let pos = egui::pos2(
                centroid.x + 220.0,
                centroid.y + (outlet_idx as f32 * 60.0),
            );
            let inner_outlet_id = inner_snarl.insert_node(pos, outlet_node);
            outlet_map.insert((bw.out_id, bw.in_id), inner_outlet_id);

            // Wire: inner source node's output → outlet.in
            if let Some(&inner_src) = outer_to_inner.get(&bw.out_id.node) {
                inner_snarl.connect(
                    OutPinId { node: inner_src,        output: bw.out_id.output },
                    InPinId  { node: inner_outlet_id,  input:  0               },
                );
            }

            outlet_idx += 1;
        }
    }

    // ── Build the outer subpatch node ─────────────────────────────────────────

    use crate::canvas::node::UiSubPatch;
    use flexinput_core::SubPatchPin;

    let pins_in: Vec<SubPatchPin> = boundary_wires.iter()
        .filter(|bw| bw.incoming)
        .map(|bw| SubPatchPin { name: bw.pin_name.clone(), signal_type: bw.signal_type })
        .collect();
    let pins_out: Vec<SubPatchPin> = boundary_wires.iter()
        .filter(|bw| !bw.incoming)
        .map(|bw| SubPatchPin { name: bw.pin_name.clone(), signal_type: bw.signal_type })
        .collect();

    let outer_inputs: Vec<PinDescriptor> = pins_in.iter()
        .map(|p| PinDescriptor::new(p.name.as_str(), p.signal_type))
        .collect();
    let outer_outputs: Vec<PinDescriptor> = pins_out.iter()
        .map(|p| PinDescriptor::new(p.name.as_str(), p.signal_type))
        .collect();

    let subpatch_data = UiSubPatch {
        active_tab: 0, layout_tabs: Vec::new(),
        display_name: "Sub-patch".to_string(),
        pins_in,
        pins_out,
        snarl: Box::new(inner_snarl),
        items: vec![],
        overlay_items: vec![],
        config_items: vec![],
        layers: Vec::new(),
        overlay_authored_size: None,
        config_authored_size: None,
        exposed_modules: vec![],
        decorations: vec![],
        snap_enabled: false,
        snap_grid_px: 8,
        selected_item: None,
        selected_items: Vec::new(),
        cycle_pos: None,
    };

    let subpatch_node = NodeData {
        module_id: "subpatch".to_string(),
        display_name: "Sub-patch".to_string(),
        category: "Utility".to_string(),
        inputs: outer_inputs,
        outputs: outer_outputs,
        params: HashMap::new(),
        subpatch: Some(Box::new(subpatch_data)),
        extra: Default::default(),
    };

    // Insert the subpatch at the centroid position.
    let subpatch_id = snarl.insert_node(centroid, subpatch_node);

    // ── Reconnect outer boundary wires to the new subpatch node ───────────────

    let mut inlet_port: usize = 0;
    let mut outlet_port: usize = 0;

    for bw in &boundary_wires {
        if bw.incoming {
            // The external source → subpatch input port.
            snarl.connect(
                bw.out_id,
                InPinId { node: subpatch_id, input: inlet_port },
            );
            inlet_port += 1;
        } else {
            // The subpatch output port → external destination.
            snarl.connect(
                OutPinId { node: subpatch_id, output: outlet_port },
                bw.in_id,
            );
            outlet_port += 1;
        }
    }

    // ── Remove selected nodes from outer canvas ───────────────────────────────
    // Disconnection happens automatically when the node is removed.

    for &outer_id in selected {
        if snarl.get_node(outer_id).is_some() {
            snarl.remove_node(outer_id);
        }
    }

    GroupResult::Ok(subpatch_id)
}

/// Public wrapper that calls `group_into_subpatch` through a `Canvas`.
impl Canvas {
    /// Attempt to group `selected` nodes into a `subpatch` node.
    ///
    /// Returns `GroupResult::Ok(id)` on success. On
    /// `GroupResult::NonCanonicalBoundaryPin`, no mutation has occurred — the
    /// caller should surface the error to the user before retrying.
    pub fn group_selected_into_subpatch(&mut self, selected: &[NodeId]) -> GroupResult {
        group_into_subpatch(&mut self.snarl, &mut self.undo_stack, selected)
    }
}

// ── Regression tests for canvas clipboard semantics ──────────────────────────

#[cfg(all(test, any(windows, target_os = "linux")))]
mod usb_audio_switch_tests {
    use super::*;

    // Switching a DualSense to its USB audio variant keeps its wires (they
    // follow pin ids) and adds the HD carrier outputs; switching back drops
    // only those.
    #[test]
    fn switching_usb_audio_keeps_wires_by_pin_id() {
        let mut canvas = Canvas::new();
        let (sink, source, name) = flexinput_virtual::kind_pin_metadata("virtual.hm.dualsense", 0).unwrap();
        canvas.add_virtual_sink_static("virtual.hm.dualsense", &name, sink, source, false, DeviceParamDefaults::default());
        let node = canvas.snarl.nodes_ids_data()
            .find(|(_, n)| n.value.module_id == "device.sink")
            .map(|(id, _)| id)
            .unwrap();
        let target = canvas.snarl.insert_node(egui::pos2(0.0, 0.0), NodeData {
            module_id: "test.node".into(),
            display_name: "T".into(),
            category: "Test".into(),
            outputs: vec![],
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        });
        let mic_led = source.iter().position(|p| p.id == "mic_led").unwrap();
        canvas.snarl.connect(OutPinId { node, output: mic_led }, InPinId { node: target, input: 0 });

        switch_virtual_sink_device(&mut canvas.snarl, node, "virtual.usb.dualsense");
        let n = canvas.snarl.get_node(node).unwrap();
        assert_eq!(n.params["device_id"], "virtual.usb.dualsense");
        let ids: Vec<&str> = n.params["output_pin_ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert!(ids.contains(&"hd_l_freq"));
        assert_eq!(n.outputs.len(), ids.len());
        let wire: Vec<_> = canvas.snarl.wires().collect();
        assert_eq!(wire.len(), 1);
        assert_eq!(ids[wire[0].0.output], "mic_led", "the wire stays on its pin");

        switch_virtual_sink_device(&mut canvas.snarl, node, "virtual.hm.dualsense");
        let n = canvas.snarl.get_node(node).unwrap();
        assert_eq!(n.outputs.len(), source.len());
        assert_eq!(canvas.snarl.wires().count(), 1);
    }
}

#[cfg(test)]
mod grid_tests;
#[cfg(test)]
pub(crate) mod shot;

/// A finger held on a wire, through the real canvas and its real menu.
#[cfg(test)]
mod wire_menu_tests {
    use super::*;
    use crate::touch::tests::{finger_down, finger_up, input};
    use egui_snarl::ui::{NodeState, SnarlState};

    struct Rig {
        ctx: egui::Context,
        canvas: Canvas,
        descriptors: Vec<ModuleDescriptor>,
        wire: (OutPinId, InPinId),
        /// Halfway along the wire, on screen.
        middle: egui::Pos2,
        time: f64,
    }

    impl Rig {
        fn new() -> Self {
            let desc = ModuleDescriptor {
                id: "test.module",
                display_name: "Test",
                category: "Test",
                inputs: vec![PinDescriptor::new("in", SignalType::Float)],
                outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            };
            let mut canvas = Canvas::new();
            let a = canvas.snarl.insert_node(egui::pos2(100.0, 300.0), NodeData::from(&desc));
            let b = canvas.snarl.insert_node(egui::pos2(700.0, 300.0), NodeData::from(&desc));
            let wire = (OutPinId { node: a, output: 0 }, InPinId { node: b, input: 0 });
            canvas.snarl.connect(wire.0, wire.1);
            let mut rig = Rig {
                ctx: egui::Context::default(),
                canvas,
                descriptors: vec![desc],
                wire,
                middle: egui::Pos2::ZERO,
                time: 0.0,
            };
            rig.idle(5);
            rig
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 30.0;
            let mut raw = input(self.time, events);
            raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
            let Rig { ctx, canvas, descriptors, wire, middle, .. } = self;
            let (ids, signals) = (HashSet::new(), HashMap::new());
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    let id = ui.make_persistent_id(("flexinput_canvas", canvas.view_salt));
                    canvas.show(
                        descriptors, &ids, &signals, &signals,
                        &crate::app::PanicShortcut::default(), &[], &HashMap::new(),
                        DeviceParamDefaults::default(), ui, None, None,
                    );
                    let to_global = SnarlState::load(ui.ctx(), id, &canvas.snarl, rect, 0.2, 2.0).to_global();
                    let style = ui.ctx().style();
                    let node_rect = |node: NodeId| {
                        let pos = canvas.snarl.get_node_info(node).unwrap().pos;
                        NodeState::load(ui.ctx(), id.with(("snarl-node", node)), &style.spacing)
                            .node_rect(pos, 1.0)
                    };
                    let (from, to) = (node_rect(wire.0.node), node_rect(wire.1.node));
                    *middle = to_global * egui::pos2(
                        (from.right() + to.left()) * 0.5,
                        (from.center().y + to.center().y) * 0.5,
                    );
                });
            });
        }

        fn idle(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(vec![]);
            }
        }

        fn tap(&mut self, at: egui::Pos2) {
            self.frame(finger_down(at));
            self.frame(finger_up(at));
            self.idle(3);
        }

        /// Hold a finger on the wire until its menu opens, lift it, and say where it opened.
        fn open_menu(&mut self) -> egui::Pos2 {
            self.tap(egui::pos2(1150.0, 30.0));
            let at = self.middle;
            self.frame(finger_down(at));
            self.idle(33);
            self.frame(finger_up(at));
            self.idle(3);
            self.canvas.wire_ctx_menu.expect("the menu stays open once the finger is gone").2
        }

        fn wires(&self) -> usize {
            self.canvas.snarl.wires().count()
        }
    }

    // Rows are about 44 points apart in a menu for touch: Cancel, then Delete wire.
    const CANCEL_ROW: egui::Vec2 = egui::vec2(40.0, 26.0);
    const DELETE_ROW: egui::Vec2 = egui::vec2(40.0, 70.0);

    #[test]
    fn holding_a_wire_opens_its_menu_for_that_wire() {
        let mut r = Rig::new();
        r.open_menu();
        let (from, to, _) = r.canvas.wire_ctx_menu.unwrap();
        assert_eq!((from, to), r.wire);
        assert_eq!(r.wires(), 1);
    }

    #[test]
    fn tapping_away_closes_the_menu_and_keeps_the_wire() {
        let mut r = Rig::new();
        r.open_menu();
        r.tap(egui::pos2(1150.0, 30.0));
        assert!(r.canvas.wire_ctx_menu.is_none());
        assert_eq!(r.wires(), 1);
    }

    #[test]
    fn cancel_closes_the_menu_and_keeps_the_wire() {
        let mut r = Rig::new();
        let at = r.open_menu();
        r.tap(at + CANCEL_ROW);
        assert!(r.canvas.wire_ctx_menu.is_none());
        assert_eq!(r.wires(), 1);
    }

    #[test]
    fn delete_wire_deletes_it_with_an_undo() {
        let mut r = Rig::new();
        let at = r.open_menu();
        assert!(!r.canvas.can_undo());
        r.tap(at + DELETE_ROW);
        assert!(r.canvas.wire_ctx_menu.is_none());
        assert_eq!(r.wires(), 0);
        assert!(r.canvas.can_undo());
    }

    /// The old menu took a tap inside a submenu's button for a tap outside it, and closed.
    /// Here the category sits below Delete wire, the separator and the label.
    #[test]
    fn inserting_through_the_category_tree_works() {
        let mut r = Rig::new();
        let at = r.open_menu();
        let category = at + egui::vec2(40.0, 140.0);
        r.tap(category);
        assert!(r.canvas.wire_ctx_menu.is_some(), "a category opens, the menu stays");

        // A submenu opens to the right, its first row beside the category's.
        let nodes = r.canvas.snarl.nodes_ids_data().count();
        r.tap(category + egui::vec2(180.0, 0.0));
        assert_eq!(r.canvas.snarl.nodes_ids_data().count(), nodes + 1, "the module went in");
        assert!(r.canvas.wire_ctx_menu.is_none(), "picking one closes the menu");
        assert_eq!(r.wires(), 2, "the wire now goes through the new module");
        assert!(r.canvas.can_undo());
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use egui_snarl::{InPinId, NodeId, OutPinId};
    use flexinput_core::{PinDescriptor, SignalType};
    use std::collections::HashMap;

    /// Build a minimal `NodeData` with the given number of outputs and inputs.
    fn make_node(n_out: usize, n_in: usize) -> NodeData {
        NodeData {
            module_id: "test.node".to_string(),
            display_name: "Test".to_string(),
            category: "Test".to_string(),
            outputs: (0..n_out)
                .map(|i| PinDescriptor::new(format!("out{i}"), SignalType::Float))
                .collect(),
            inputs: (0..n_in)
                .map(|i| PinDescriptor::new(format!("in{i}"), SignalType::Float))
                .collect(),
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    /// Insert `node` into a fresh Canvas and return its NodeId.
    fn add_node(canvas: &mut Canvas, pos: egui::Pos2, node: NodeData) -> NodeId {
        canvas.snarl.insert_node(pos, node)
    }

    // ── Test: copy populates clipboard ────────────────────────────────────────

    #[test]
    fn copy_selected_populates_clipboard() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(10.0, 20.0), make_node(1, 1));

        assert!(canvas.clipboard.is_none(), "clipboard should start empty");
        canvas.copy_selected(&[id]);
        assert!(canvas.clipboard.is_some(), "clipboard should be set after copy");

        let cb = canvas.clipboard.as_ref().unwrap();
        assert_eq!(cb.nodes.len(), 1, "one node should be in clipboard");
        let (pos, _data) = &cb.nodes[0];
        assert!(
            (pos.x - 10.0).abs() < 0.001 && (pos.y - 20.0).abs() < 0.001,
            "clipboard position should match original node position"
        );
    }

    // ── Test: empty selection leaves clipboard unchanged ──────────────────────

    #[test]
    fn copy_empty_selection_leaves_clipboard_unchanged() {
        let mut canvas = Canvas::new();
        canvas.copy_selected(&[]);
        assert!(canvas.clipboard.is_none());
    }

    // ── Test: paste produces fresh NodeIds ────────────────────────────────────

    #[test]
    fn paste_produces_fresh_node_ids() {
        let mut canvas = Canvas::new();
        let orig_id = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 0));
        canvas.copy_selected(&[orig_id]);

        let before: Vec<NodeId> = canvas.snarl.nodes_ids_data().map(|(id, _)| id).collect();
        canvas.paste();
        let after: Vec<NodeId> = canvas.snarl.nodes_ids_data().map(|(id, _)| id).collect();

        assert_eq!(after.len(), before.len() + 1, "paste should add exactly one new node");

        let new_ids: Vec<NodeId> = after.into_iter().filter(|id| !before.contains(id)).collect();
        assert!(!new_ids.contains(&orig_id), "pasted node must have a different NodeId from the original");
    }

    // ── Test: pasted nodes are offset from original positions ─────────────────

    #[test]
    fn paste_offsets_node_positions() {
        let mut canvas = Canvas::new();
        let orig_id = add_node(&mut canvas, egui::pos2(100.0, 50.0), make_node(1, 0));
        canvas.copy_selected(&[orig_id]);
        canvas.paste();

        // Find nodes other than the original.
        let pasted: Vec<egui::Pos2> = canvas.snarl
            .nodes_ids_data()
            .filter(|(id, _)| *id != orig_id)
            .filter_map(|(id, _)| canvas.snarl.get_node_info(id).map(|n| n.pos))
            .collect();

        assert_eq!(pasted.len(), 1, "exactly one pasted node expected");
        let p = pasted[0];
        assert!(
            (p.x - 140.0).abs() < 0.001 && (p.y - 90.0).abs() < 0.001,
            "pasted node should be offset by (40, 40); got ({}, {})",
            p.x, p.y
        );
    }

    // ── Test: internal wires are reconstructed after paste ────────────────────

    #[test]
    fn paste_reconstructs_internal_wires() {
        let mut canvas = Canvas::new();
        // Node A has one output; Node B has one input.
        let id_a = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 0));
        let id_b = add_node(&mut canvas, egui::pos2(200.0, 0.0), make_node(0, 1));

        // Connect A.out[0] → B.in[0]
        canvas.snarl.connect(
            OutPinId { node: id_a, output: 0 },
            InPinId  { node: id_b, input:  0 },
        );

        canvas.copy_selected(&[id_a, id_b]);
        canvas.paste();

        // Count total wires: original + pasted should each have one wire.
        let wire_count = canvas.snarl.wires().count();
        assert_eq!(wire_count, 2, "expected 2 wires (original + reconstructed internal); got {wire_count}");
    }

    // ── Test: boundary (external) wires are NOT reconnected ───────────────────

    #[test]
    fn paste_drops_boundary_wires() {
        let mut canvas = Canvas::new();
        // id_a: one output — it's the "upstream" node NOT copied.
        let id_upstream = add_node(&mut canvas, egui::pos2(-200.0, 0.0), make_node(1, 0));
        // id_b: one input, one output — the node we will copy.
        let id_b = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 1));
        // id_downstream: one input — NOT copied.
        let id_downstream = add_node(&mut canvas, egui::pos2(200.0, 0.0), make_node(0, 1));

        // Boundary wire in: upstream → b
        canvas.snarl.connect(
            OutPinId { node: id_upstream, output: 0 },
            InPinId  { node: id_b,        input:  0 },
        );
        // Boundary wire out: b → downstream
        canvas.snarl.connect(
            OutPinId { node: id_b,          output: 0 },
            InPinId  { node: id_downstream, input:  0 },
        );

        // Copy only id_b (not upstream or downstream).
        canvas.copy_selected(&[id_b]);
        canvas.paste();

        // The pasted node (id_b copy) should have zero wires.
        // Original wires (upstream→b, b→downstream) remain: 2 total.
        let wire_count = canvas.snarl.wires().count();
        assert_eq!(
            wire_count, 2,
            "only original boundary wires should exist; pasted node must not be rewired; got {wire_count}"
        );
    }

    // ── Test: malformed wire indices in clipboard are silently dropped ─────────

    #[test]
    fn paste_ignores_out_of_bounds_wire_indices() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 1));
        canvas.copy_selected(&[id]);

        // Inject malformed wire: both indices in range (only one node) but pin
        // indices deliberately out of bounds.
        if let Some(ref mut cb) = canvas.clipboard {
            cb.internal_wires.push((0, 99, 0, 99)); // pin 99 does not exist
        }

        // Paste must not panic.
        canvas.paste();

        // Only the pasted node should exist (original + pasted = 2 nodes, 0 wires).
        let wire_count = canvas.snarl.wires().count();
        assert_eq!(wire_count, 0, "malformed wire should be dropped; no wires expected");
    }

    // ── Tests required by plan 01-07 (cross-boundary clipboard contract) ─────

    #[test]
    fn fresh_canvas_has_no_clipboard() {
        let canvas = Canvas::new();
        assert!(canvas.clipboard().is_none(), "fresh canvas clipboard should be None");
    }

    #[test]
    fn set_clipboard_makes_clipboard_accessible() {
        let mut canvas = Canvas::new();
        let data = ClipboardData {
            nodes: vec![(egui::pos2(0.0, 0.0), make_node(1, 0))],
            internal_wires: vec![],
        };
        canvas.set_clipboard(data);
        assert!(canvas.clipboard().is_some(), "clipboard() should return Some after set_clipboard()");
    }

    #[test]
    fn paste_after_set_clipboard_inserts_node() {
        let mut src = Canvas::new();
        let src_id = add_node(&mut src, egui::pos2(10.0, 20.0), make_node(1, 0));
        src.copy_selected(&[src_id]);
        let cb = src.clipboard().unwrap();

        // Simulate cross-boundary paste: target canvas starts empty, receives clipboard from app.
        let mut target = Canvas::new();
        target.set_clipboard(cb);
        target.paste();

        let count = target.snarl.nodes_ids_data().count();
        assert_eq!(count, 1, "paste should insert exactly one node into the target canvas");
    }

    #[test]
    fn paste_calls_push_undo() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(10.0, 20.0), make_node(1, 0));
        canvas.copy_selected(&[id]);
        let before = canvas.undo_stack.len();
        canvas.paste();
        assert_eq!(canvas.undo_stack.len(), before + 1, "paste() must push undo before inserting nodes");
    }

    // ── Tests required by plan 01-08 (named interface contract) ──────────────

    #[test]
    fn copy_selected_captures_nodes() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(10.0, 20.0), make_node(1, 0));
        canvas.copy_selected(&[id]);
        let cb = canvas.clipboard.clone().expect("clipboard should be set after copy_selected");
        assert_eq!(cb.nodes.len(), 1, "clipboard should contain exactly one node");
    }

    #[test]
    fn paste_inserts_at_offset() {
        let mut canvas = Canvas::new();
        let pos = egui::pos2(10.0, 20.0);
        let id = add_node(&mut canvas, pos, make_node(1, 0));
        canvas.copy_selected(&[id]);
        canvas.paste();
        let count = canvas.snarl.nodes_ids_data().count();
        assert_eq!(count, 2, "paste should insert one additional node (original + copy)");
    }

    #[test]
    fn paste_with_empty_clipboard_is_noop() {
        let mut canvas = Canvas::new();
        let before = canvas.snarl.nodes_ids_data().count();
        canvas.paste(); // clipboard is None — should be a no-op
        let after = canvas.snarl.nodes_ids_data().count();
        assert_eq!(before, after, "paste with no clipboard should not change node count");
    }

    // ── Tests: the background menu's "Clear clipboard" ────────────────────────

    #[test]
    fn clear_clipboard_drops_the_copy_and_bumps_gen() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(10.0, 20.0), make_node(1, 0));
        canvas.copy_selected(&[id]);
        let gen_after_copy = canvas.clipboard_gen;

        canvas.clear_clipboard();

        assert!(canvas.clipboard().is_none(), "clear_clipboard should leave no clipboard");
        assert_eq!(
            canvas.clipboard_gen, gen_after_copy + 1,
            "a clear advances clipboard_gen, the way the app watches a copy"
        );
    }

    #[test]
    fn paste_after_clear_is_noop() {
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(10.0, 20.0), make_node(1, 0));
        canvas.copy_selected(&[id]);
        canvas.clear_clipboard();
        let before = canvas.snarl.nodes_ids_data().count();
        canvas.paste();
        assert_eq!(
            canvas.snarl.nodes_ids_data().count(), before,
            "Ctrl+V after a clear has nothing left to paste"
        );
    }

    #[test]
    fn fresh_canvas_asks_for_no_clipboard_clear() {
        let canvas = Canvas::new();
        assert!(!canvas.pending_clear_clipboard, "a fresh canvas raises no clear request");
    }

    // ── Tests: Cut (the background menu's "Cut selected", and Ctrl+X) ─────────

    #[test]
    fn cut_selected_copies_then_removes() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new();
        let id = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 0));
        let undo_before = canvas.undo_stack.len();

        canvas.cut_selected_for_share(&[id], &ctx);

        let cb = canvas.clipboard().expect("cut leaves what it cut on the clipboard");
        assert_eq!(cb.nodes.len(), 1, "the cut node is the clipboard's");
        assert_eq!(canvas.snarl.nodes_ids_data().count(), 0, "cut removes the node it copied");
        assert_eq!(canvas.undo_stack.len(), undo_before + 1, "cut is one undo step");
    }

    #[test]
    fn cut_selected_bridges_wires_past_it() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new();
        let a = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 0));
        let b = add_node(&mut canvas, egui::pos2(120.0, 0.0), make_node(1, 1));
        let c = add_node(&mut canvas, egui::pos2(240.0, 0.0), make_node(0, 1));
        canvas.snarl.connect(OutPinId { node: a, output: 0 }, InPinId { node: b, input: 0 });
        canvas.snarl.connect(OutPinId { node: b, output: 0 }, InPinId { node: c, input: 0 });

        canvas.cut_selected_for_share(&[b], &ctx);

        assert!(
            canvas.snarl.wires().any(|(o, i)| o.node == a && i.node == c),
            "cut bridges a → c past the module it took out, like Delete does"
        );
    }

    #[test]
    fn cut_or_copy_of_nothing_does_nothing() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new();
        let _id = add_node(&mut canvas, egui::pos2(0.0, 0.0), make_node(1, 0));
        let before = (canvas.snarl.nodes_ids_data().count(), canvas.undo_stack.len());

        canvas.cut_selected_for_share(&[], &ctx);
        canvas.copy_selected_for_share(&[], &ctx);

        assert_eq!(canvas.snarl.nodes_ids_data().count(), before.0, "nothing was cut");
        assert_eq!(canvas.undo_stack.len(), before.1, "a cut of nothing is no undo step");
        assert!(canvas.clipboard().is_none(), "a copy of nothing copies nothing");
    }
}

/// Disconnect a wire and insert `desc` between its endpoints, auto-connecting compatible pins.
fn insert_between(
    snarl: &mut Snarl<NodeData>,
    desc: &ModuleDescriptor,
    out_id: OutPinId,
    in_id: InPinId,
) {
    let from_pos = snarl.get_node_info(out_id.node).map(|n| n.pos).unwrap_or_default();
    let to_pos   = snarl.get_node_info(in_id.node) .map(|n| n.pos).unwrap_or_default();
    let insert_pos = egui::pos2(
        (from_pos.x + to_pos.x) * 0.5,
        (from_pos.y + to_pos.y) * 0.5,
    );

    let out_type = snarl.get_node(out_id.node)
        .and_then(|n| n.outputs.get(out_id.output))
        .map(|p| p.signal_type);
    let in_type = snarl.get_node(in_id.node)
        .and_then(|n| n.inputs.get(in_id.input))
        .map(|p| p.signal_type);

    snarl.disconnect(out_id, in_id);
    let new_id = snarl.insert_node_placed(insert_pos, NodeData::from(desc));

    if let Some(idx) = desc.inputs.iter().position(|p| out_type.map_or(true, |t| p.signal_type.accepts(t))) {
        snarl.connect(out_id, InPinId { node: new_id, input: idx });
    }
    if let Some(idx) = desc.outputs.iter().position(|p| in_type.map_or(true, |t| t.accepts(p.signal_type))) {
        snarl.connect(OutPinId { node: new_id, output: idx }, in_id);
    }
}

// ── Grouping tests ────────────────────────────────────────────────────────────

#[cfg(test)]
mod group_tests {
    use super::*;
    use flexinput_core::{PinDescriptor, SignalType};
    use std::collections::HashMap;

    /// Build a node with one AutoMap output.
    fn make_automap_source() -> NodeData {
        NodeData {
            module_id: "module.automap_split".to_string(),
            display_name: "AutoMap Source".to_string(),
            category: "AutoMap".to_string(),
            outputs: vec![PinDescriptor::new("automap_out", SignalType::AutoMap)],
            inputs: vec![],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    /// Build a node with one AutoMap input.
    fn make_automap_sink() -> NodeData {
        NodeData {
            module_id: "module.automap_collect".to_string(),
            display_name: "AutoMap Sink".to_string(),
            category: "AutoMap".to_string(),
            inputs: vec![PinDescriptor::new("automap_in", SignalType::AutoMap)],
            outputs: vec![],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    /// Build a generic node with one Float output and one Float input.
    fn make_float_node() -> NodeData {
        NodeData {
            module_id: "test.float_node".to_string(),
            display_name: "Float Node".to_string(),
            category: "Test".to_string(),
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            params: HashMap::new(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    // ── Test: empty selection returns EmptySelection ──────────────────────────

    #[test]
    fn group_empty_selection_is_noop() {
        let mut canvas = Canvas::new();
        let result = canvas.group_selected_into_subpatch(&[]);
        assert!(
            matches!(result, GroupResult::EmptySelection),
            "empty selection should return EmptySelection"
        );
        // Canvas should be unmodified.
        assert_eq!(canvas.snarl.nodes_ids_data().count(), 0);
    }

    // ── Test: selected nodes are moved into the subpatch's inner snarl ────────

    #[test]
    fn group_moves_selected_nodes_into_inner_snarl() {
        let mut canvas = Canvas::new();
        // Insert two AutoMap nodes to be grouped.
        let id_a = canvas.snarl.insert_node(egui::pos2(0.0, 0.0), make_automap_source());
        let id_b = canvas.snarl.insert_node(egui::pos2(200.0, 0.0), make_automap_sink());
        // Wire them internally.
        canvas.snarl.connect(
            OutPinId { node: id_a, output: 0 },
            InPinId  { node: id_b, input:  0 },
        );

        let result = canvas.group_selected_into_subpatch(&[id_a, id_b]);
        let sp_id = match result {
            GroupResult::Ok(id) => id,
            other => panic!("expected Ok, got {:?}", other),
        };

        // Original nodes should be gone from outer canvas.
        assert!(canvas.snarl.get_node(id_a).is_none(), "id_a should be removed from outer canvas");
        assert!(canvas.snarl.get_node(id_b).is_none(), "id_b should be removed from outer canvas");

        // Only the subpatch node should remain.
        let outer_nodes: Vec<NodeId> = canvas.snarl.nodes_ids_data().map(|(id, _)| id).collect();
        assert_eq!(outer_nodes.len(), 1, "only subpatch node should remain in outer canvas");
        assert_eq!(outer_nodes[0], sp_id);

        // The subpatch's inner snarl should hold two nodes (the original pair).
        let sp_node = canvas.snarl.get_node(sp_id).expect("subpatch node must exist");
        let inner = sp_node.subpatch.as_ref().expect("subpatch field must be populated");
        let inner_count = inner.snarl.nodes_ids_data().count();
        assert_eq!(
            inner_count, 2,
            "inner snarl should contain exactly the two grouped nodes; got {inner_count}"
        );
    }

    // ── Test: internal wires are preserved inside the inner snarl ─────────────

    #[test]
    fn group_preserves_internal_wires() {
        let mut canvas = Canvas::new();
        let id_a = canvas.snarl.insert_node(egui::pos2(0.0, 0.0), make_automap_source());
        let id_b = canvas.snarl.insert_node(egui::pos2(200.0, 0.0), make_automap_sink());
        canvas.snarl.connect(
            OutPinId { node: id_a, output: 0 },
            InPinId  { node: id_b, input:  0 },
        );

        let result = canvas.group_selected_into_subpatch(&[id_a, id_b]);
        let sp_id = match result {
            GroupResult::Ok(id) => id,
            other => panic!("expected Ok, got {:?}", other),
        };

        let sp_node = canvas.snarl.get_node(sp_id).expect("subpatch node must exist");
        let inner = sp_node.subpatch.as_ref().expect("subpatch field must be populated");
        // Internal wire (a.out[0] → b.in[0]) must be preserved.
        let inner_wire_count = inner.snarl.wires().count();
        assert_eq!(
            inner_wire_count, 1,
            "internal wire should be preserved inside inner snarl; got {inner_wire_count}"
        );
    }

    // ── Test: incoming boundary wire → inlet node created ─────────────────────

    #[test]
    fn group_creates_inlet_for_incoming_boundary_wire() {
        let mut canvas = Canvas::new();
        // External upstream node (NOT grouped).
        let id_upstream = canvas.snarl.insert_node(
            egui::pos2(-200.0, 0.0), make_automap_source(),
        );
        // Internal node (grouped).
        let id_inner = canvas.snarl.insert_node(
            egui::pos2(0.0, 0.0), make_automap_sink(),
        );
        // Boundary incoming wire.
        canvas.snarl.connect(
            OutPinId { node: id_upstream, output: 0 },
            InPinId  { node: id_inner,    input:  0 },
        );

        let result = canvas.group_selected_into_subpatch(&[id_inner]);
        let sp_id = match result {
            GroupResult::Ok(id) => id,
            other => panic!("expected Ok, got {:?}", other),
        };

        // Outer subpatch node should have one input (the inlet port).
        let sp_node = canvas.snarl.get_node(sp_id).expect("subpatch node must exist");
        assert_eq!(
            sp_node.inputs.len(), 1,
            "subpatch node should have one input pin for the incoming boundary wire"
        );

        // Inner snarl should contain the grouped node + one inlet node.
        let inner = sp_node.subpatch.as_ref().expect("subpatch field must be populated");
        let has_inlet = inner.snarl.nodes_ids_data()
            .any(|(_, n)| n.value.module_id == "subpatch.inlet");
        assert!(has_inlet, "inner snarl must contain a subpatch.inlet node");
    }

    // ── Test: outgoing boundary wire → outlet node created ────────────────────

    #[test]
    fn group_creates_outlet_for_outgoing_boundary_wire() {
        let mut canvas = Canvas::new();
        // Internal node (grouped) with one AutoMap output.
        let id_inner = canvas.snarl.insert_node(
            egui::pos2(0.0, 0.0), make_automap_source(),
        );
        // External downstream node (NOT grouped).
        let id_downstream = canvas.snarl.insert_node(
            egui::pos2(200.0, 0.0), make_automap_sink(),
        );
        // Boundary outgoing wire.
        canvas.snarl.connect(
            OutPinId { node: id_inner,      output: 0 },
            InPinId  { node: id_downstream, input:  0 },
        );

        let result = canvas.group_selected_into_subpatch(&[id_inner]);
        let sp_id = match result {
            GroupResult::Ok(id) => id,
            other => panic!("expected Ok, got {:?}", other),
        };

        // Outer subpatch node should have one output (the outlet port).
        let sp_node = canvas.snarl.get_node(sp_id).expect("subpatch node must exist");
        assert_eq!(
            sp_node.outputs.len(), 1,
            "subpatch node should have one output pin for the outgoing boundary wire"
        );

        // Inner snarl should contain the grouped node + one outlet node.
        let inner = sp_node.subpatch.as_ref().expect("subpatch field must be populated");
        let has_outlet = inner.snarl.nodes_ids_data()
            .any(|(_, n)| n.value.module_id == "subpatch.outlet");
        assert!(has_outlet, "inner snarl must contain a subpatch.outlet node");
    }

    // ── Test: non-canonical boundary pin rejects grouping (T-05-01) ───────────

    #[test]
    fn group_drops_non_automap_boundary_wire() {
        let mut canvas = Canvas::new();
        // External upstream node emitting a Float signal (not AutoMap).
        let id_upstream = canvas.snarl.insert_node(
            egui::pos2(-200.0, 0.0), make_float_node(),
        );
        // Internal node accepting a Float.
        let id_inner = canvas.snarl.insert_node(
            egui::pos2(0.0, 0.0), make_float_node(),
        );
        // Boundary incoming wire with non-AutoMap signal — should be dropped, not block grouping.
        canvas.snarl.connect(
            OutPinId { node: id_upstream, output: 0 },
            InPinId  { node: id_inner,    input:  0 },
        );

        let result = canvas.group_selected_into_subpatch(&[id_inner]);
        // Grouping succeeds — non-AutoMap boundary wire is dropped.
        assert!(
            matches!(result, GroupResult::Ok(_)),
            "grouping with a non-AutoMap boundary wire should succeed (wire dropped): got {:?}", result
        );
        // The inner node moved into the subpatch — it no longer exists in the outer canvas.
        assert!(canvas.snarl.get_node(id_inner).is_none(), "id_inner should have moved into subpatch");
        // The upstream node stays in the outer canvas.
        assert!(canvas.snarl.get_node(id_upstream).is_some(), "id_upstream must remain in outer canvas");
    }

    // ── Test: undo snapshot is pushed before mutation ─────────────────────────

    #[test]
    fn group_pushes_undo_snapshot() {
        let mut canvas = Canvas::new();
        let id_a = canvas.snarl.insert_node(egui::pos2(0.0, 0.0), make_automap_source());
        let id_b = canvas.snarl.insert_node(egui::pos2(200.0, 0.0), make_automap_sink());

        assert!(!canvas.can_undo(), "undo stack should be empty before grouping");

        let _ = canvas.group_selected_into_subpatch(&[id_a, id_b]);

        assert!(canvas.can_undo(), "undo snapshot should be pushed after grouping");
    }
}

#[cfg(test)]
mod cal_migration_tests {
    use super::*;

    fn node_mid_sweep(module_id: &str) -> NodeData {
        let mut params = HashMap::new();
        params.insert("cal_measure".to_string(), Value::from("yaw"));
        params.insert("cal_output".to_string(), Value::from("stick"));
        params.insert("cal_finish".to_string(), Value::Bool(true));
        NodeData {
            module_id: module_id.to_string(),
            display_name: "Aim".to_string(),
            category: "Processing".to_string(),
            inputs: vec![],
            outputs: vec![],
            params,
            subpatch: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn a_patch_saved_mid_sweep_loads_with_the_sweep_stopped() {
        for module_id in ["processing.rws", "module.jsm"] {
            let mut snarl: Snarl<NodeData> = Snarl::new();
            let id = snarl.insert_node(egui::pos2(0.0, 0.0), node_mid_sweep(module_id));
            migrate_loaded_snarl(&mut snarl);
            let p = &snarl.get_node(id).unwrap().params;
            assert_eq!(
                p.get("cal_measure").and_then(|v| v.as_str()),
                Some("off"),
                "{module_id} should not come back mid-sweep"
            );
            assert_eq!(p.get("cal_finish").and_then(|v| v.as_bool()), Some(false));
            // Which method and output it was set to are settings, and survive.
            assert_eq!(p.get("cal_output").and_then(|v| v.as_str()), Some("stick"));
        }
    }

    #[test]
    fn an_idle_node_is_left_alone() {
        let mut snarl: Snarl<NodeData> = Snarl::new();
        let mut n = node_mid_sweep("processing.rws");
        n.params.insert("cal_measure".to_string(), Value::from("off"));
        n.params.remove("cal_finish");
        let id = snarl.insert_node(egui::pos2(0.0, 0.0), n);
        migrate_loaded_snarl(&mut snarl);
        // No `cal_finish` is written where there was none to clear.
        assert!(!snarl.get_node(id).unwrap().params.contains_key("cal_finish"));
    }
}
