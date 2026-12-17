//! Layers: sets of module settings a patch or a sub-patch turns on and off while
//! it runs, as Steam Input's action layers do (see `flexinput_core::layers` for
//! the pins cards turn them on with, and `flexinput_engine::layers` for how the
//! engine runs them).
//!
//! A layer holds only the settings it changes. A patch's layers live on its
//! canvas and can change any module, inside sub-patches too; a sub-patch's live in
//! the sub-patch, travel with it into a `.fxsp` preset, and reach only what is
//! inside it. Wiring is never part of a layer: an AutoMap Selector driven by a
//! layer's card switches wire paths.
//!
//! **Editing a layer.** A layer is *armed* to edit it: its settings go into the
//! canvas so the modules show (and the engine plays) them, and every setting
//! changed while it is armed is the layer's. Disarming takes the changes into the
//! layer and puts the patch's own settings back. While armed, saves get the
//! patch's own settings (`Canvas::base_snarl`), and the canvas keeps its undo
//! history aside, so nothing of the layer leaks into the patch.
//!
//! **Modulation mode.** A layer can shift the patch's values instead of
//! replacing them: its numbers are added to what is beneath (`gain + 2`), its
//! chip wears a `Δ`. Turning the mode on turns each numeric setting into the
//! shift from the patch's own value - against its module's default when the node
//! omits the param, recorded on the setting (`LayerSetting::base`) - and keeps
//! the absolute values on the layer, so turning it off puts them back. Editing a
//! modulation layer shows the value the shift lands on, so it feels like editing
//! the real thing.
//!
//! **Analog activation.** A card in Analog press mode carries the live push of
//! its input (a stick, a trigger) onto the layer's Hold pin, and the engine
//! blends the layer's numbers in by how far it is pushed, sliding back as it
//! returns. The canvas previews the blend live: a layer's `Tint` carries its
//! level, and a shown value blends toward the layer's by it. A layer's Toggle /
//! On / Off pins stay digital: a press, not a nudge.
//!
//! A modulation layer draws **dashed** - its chip, the module frame
//! (`mark_node`), the controls it tints (`paint_tint`) - and its dashes march
//! while it is on (`active_layer_levels`) or being edited. A tinted control
//! carries a **mod fill** (`mod_band`): a strip along its bottom edge, the
//! patch's own value ticked where it stands and the layer's blend filled in to
//! where it lands, over the control's gamepad-table range (`field_range`,
//! logarithmic for a decade-wide range, indices for an option list or switch);
//! a modulation control also wears a delta chip (`-0.8`, `Tint::shift_label`).
//! The control's hover and the module's badge both read where the value stands
//! and where the layer lands it (`tint_line`).

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use eframe::egui;
use egui_snarl::{NodeId, Snarl};
use flexinput_core::layers::{layer_pin, parse_layer_pin, LayerAction};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::canvas::NodeData;

/// A layer of a patch or a sub-patch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// What its pins carry: `layer:{id}` and the rest (`flexinput_core::layers`).
    pub id: String,
    pub name: String,
    /// The settings it changes, by where they are in its own canvas. In
    /// modulation mode a numeric one is a *shift* relative to the patch's own
    /// value ([`Layer::modulation`], [`Layer::abs_settings`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<LayerSetting>,
    /// Modulation mode: the layer shifts the values beneath it instead of
    /// replacing them (see `flexinput_engine::layers::apply`). Turning it on
    /// turns the numeric settings into shifts and keeps the absolute values
    /// they were in [`Layer::abs_settings`]; turning it off puts them back.
    #[serde(default, skip_serializing_if = "is_false")]
    pub modulation: bool,
    /// The absolute settings [`Layer::modulation`] was switched on from: kept so
    /// switching it off restores them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abs_settings: Vec<LayerSetting>,
    /// Its colour: its chip, and the tint on what it changes. Unset, it takes one
    /// from [`PALETTE`] by its place in its list ([`layer_color`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    /// An emoji before its name, from the sub-patch icon set; "" for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The colours a layer can take; a new one takes the next.
pub const PALETTE: [[u8; 3]; 8] = [
    [236, 150, 54],  // amber
    [88, 178, 102],  // green
    [178, 110, 230], // violet
    [64, 170, 220],  // sky
    [232, 96, 132],  // rose
    [214, 204, 72],  // yellow
    [80, 200, 186],  // teal
    [226, 112, 72],  // coral
];

/// Layer `l`'s colour, `index` being its place in its list.
pub fn layer_color(l: &Layer, index: usize) -> egui::Color32 {
    let [r, g, b] = l.color.unwrap_or(PALETTE[index % PALETTE.len()]);
    egui::Color32::from_rgb(r, g, b)
}

/// Its name, with its icon in front.
pub fn layer_label(l: &Layer) -> String {
    let name = if l.name.is_empty() { "Layer" } else { l.name.as_str() };
    // An icon of the set is drawn as an image beside it; an emoji picked before is text.
    if l.icon.is_empty() || crate::macro_icons::is_icon_key(&l.icon) { name.to_string() } else { format!("{} {name}", l.icon) }
}

/// One setting a layer changes: param `key` of the node `path` leads to, from the
/// layer's own canvas (the patch's, or its sub-patch's) down through sub-patches.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerSetting {
    pub path: Vec<usize>,
    pub key: String,
    /// The absolute value, or - in modulation mode - the shift added to the base.
    pub value: Value,
    /// The param's own value the shift was taken against: the base a modulation
    /// shift adds to. A node keeps no param at its module's default, so the
    /// default is recorded here when the param is missing, and the engine adds
    /// its shift to the same base the preview showed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
}

thread_local! {
    /// Each module's param defaults - the number a param reads when the node
    /// omits it - read from the gamepad table once per module.
    static PARAM_DEFAULTS: std::cell::RefCell<HashMap<String, HashMap<String, Value>>> = Default::default();
}

/// The value param `key` reads on a node of `module_id` that omits it: a node
/// keeps no param at its module's default, and the table's `default` is that
/// number (the engine's own `params.get(k).unwrap_or(d)` reads it the same way).
/// `None` for a param the table has no default for.
pub fn param_default(module_id: &str, key: &str) -> Option<Value> {
    use crate::app::NavField;
    PARAM_DEFAULTS.with(|d| {
        let mut d = d.borrow_mut();
        let entry = d.entry(module_id.to_string()).or_insert_with(|| {
            let mut m = HashMap::new();
            if let Some((_, elems)) = crate::app::NAV_FIELD_ELEMENTS.iter().find(|(mid, _)| *mid == module_id) {
                for e in *elems {
                    for f in crate::app::element_fields(module_id, e, None) {
                        if let NavField::Value { key, default, .. } = f.field {
                            m.entry(key.to_string()).or_insert_with(|| Value::from(default as f64));
                        }
                    }
                }
            }
            m
        });
        entry.get(key).cloned()
    })
}

/// Where a layer lives: on the patch, or in the sub-patch these node ids lead to
/// from the top.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LayerScope {
    Patch,
    SubPatch(Vec<usize>),
}

impl LayerScope {
    /// Node ids from the top canvas down to the layer's own canvas.
    pub fn prefix(&self) -> &[usize] {
        match self {
            LayerScope::Patch => &[],
            LayerScope::SubPatch(p) => p,
        }
    }
}

/// Something done to a layer from its chip.
#[derive(Clone, Debug, PartialEq)]
pub enum LayerAct {
    /// Turn it on or off (as a card would).
    Switch { id: String, on: bool },
    /// Start editing its settings.
    Arm(String),
    /// Stop editing.
    Disarm,
    Add,
    Rename { id: String, name: String },
    Recolor { id: String, color: [u8; 3] },
    /// "" for none.
    SetIcon { id: String, icon: String },
    /// Modulation mode: shift the patch's own values relatively (`on`) instead
    /// of replacing them, or back to absolute. The absolute settings are kept
    /// on the layer while it is on (see [`Layer::abs_settings`]).
    SetModulation { id: String, on: bool },
    /// Forget every setting it changes.
    Clear(String),
    Delete(String),
}

/// Params a layer never changes: what a node is and how it is wired, which the
/// engine's graph is built from and a layer can't swap at run time.
const STRUCTURAL: &[&str] = &[
    "device_id",
    "input_pin_ids",
    "output_pin_ids",
    "automap_port",
    "pin_index",
    "easy_primary",
    "easy_show",
    "easy_icon",
    "macro_ports",
    "menu_id",
    "n_inputs",
    "n_outputs",
    "zone_mode",
    "jsm_macros",
    // A Layer Activator's rows: the path that switches layers on. A layer that
    // could change them could switch itself on or off.
    "layer_rows",
    // A mapping module's capture in progress: what it's doing now, not a setting.
    "ui_phase",
    "draft_input",
    "draft_output",
    // How a module is laid out on screen, not what it does.
    "ui_w",
    "ui_h",
    "jsm_show_knobs",
    "jsm_strip_frac",
    "jsm_knob_side",
    "jsm_editor_frac",
];

/// Whether a layer can change param `key`: not one of the engine's own (`_…`) or
/// a structural one.
pub fn layered_key(key: &str) -> bool {
    !key.starts_with('_') && !STRUCTURAL.contains(&key)
}

/// The canvas a layer of `scope` lives in, inside `top`.
pub fn scope_snarl<'a>(top: &'a Snarl<NodeData>, scope: &LayerScope) -> Option<&'a Snarl<NodeData>> {
    let mut snarl = top;
    for &id in scope.prefix() {
        snarl = &snarl.get_node(NodeId(id))?.subpatch.as_ref()?.snarl;
    }
    Some(snarl)
}

fn scope_snarl_mut<'a>(top: &'a mut Snarl<NodeData>, scope: &LayerScope) -> Option<&'a mut Snarl<NodeData>> {
    let mut snarl = top;
    for &id in scope.prefix() {
        snarl = &mut snarl.get_node_mut(NodeId(id))?.subpatch.as_mut()?.snarl;
    }
    Some(snarl)
}

/// The layers of `scope`: the patch's (`patch`), or a sub-patch's.
pub fn layers_in<'a>(patch: &'a [Layer], top: &'a Snarl<NodeData>, scope: &LayerScope) -> Option<&'a [Layer]> {
    match scope {
        LayerScope::Patch => Some(patch),
        LayerScope::SubPatch(p) => {
            let (&last, up) = p.split_last()?;
            let parent = scope_snarl(top, &LayerScope::SubPatch(up.to_vec()))?;
            Some(&parent.get_node(NodeId(last))?.subpatch.as_ref()?.layers)
        }
    }
}

/// [`layers_in`], to change them.
pub fn layers_in_mut<'a>(
    patch: &'a mut Vec<Layer>,
    top: &'a mut Snarl<NodeData>,
    scope: &LayerScope,
) -> Option<&'a mut Vec<Layer>> {
    match scope {
        LayerScope::Patch => Some(patch),
        LayerScope::SubPatch(p) => {
            let (&last, up) = p.split_last()?;
            let parent = scope_snarl_mut(top, &LayerScope::SubPatch(up.to_vec()))?;
            Some(&mut parent.get_node_mut(NodeId(last))?.subpatch.as_mut()?.layers)
        }
    }
}

/// A name no layer of `layers` has yet: "Layer 1", "Layer 2", …
pub fn fresh_name(layers: &[Layer]) -> String {
    (1..)
        .map(|i| format!("Layer {i}"))
        .find(|n| !layers.iter().any(|l| &l.name == n))
        .unwrap_or_default()
}

/// Every node's params under `snarl`, sub-patches' nodes among them, by path from
/// the top canvas (`prefix` is the path to `snarl`).
pub fn collect_params(
    snarl: &Snarl<NodeData>,
    prefix: &[usize],
    out: &mut HashMap<Vec<usize>, HashMap<String, Value>>,
) {
    for (id, node) in snarl.nodes_ids_data() {
        let mut path = prefix.to_vec();
        path.push(id.0);
        if let Some(sp) = node.value.subpatch.as_ref() {
            collect_params(&sp.snarl, &path, out);
        }
        out.insert(path, node.value.params.clone());
    }
}

fn node_at_mut<'a>(top: &'a mut Snarl<NodeData>, path: &[usize]) -> Option<&'a mut NodeData> {
    let (&last, up) = path.split_last()?;
    let mut snarl = top;
    for &id in up {
        snarl = &mut snarl.get_node_mut(NodeId(id))?.subpatch.as_mut()?.snarl;
    }
    snarl.get_node_mut(NodeId(last))
}

pub(crate) fn node_at<'a>(top: &'a Snarl<NodeData>, path: &[usize]) -> Option<&'a NodeData> {
    let (&last, up) = path.split_last()?;
    let mut snarl = top;
    for &id in up {
        snarl = &snarl.get_node(NodeId(id))?.subpatch.as_ref()?.snarl;
    }
    snarl.get_node(NodeId(last))
}

/// Put `settings` (paths from the canvas `prefix` leads to) into `top`. Returns
/// whether any landed. In modulation mode a numeric setting is a shift: the
/// value that lands is the canvas's own plus the shift, so editing a layer in
/// modulation mode feels like editing the real values.
pub fn put_settings(top: &mut Snarl<NodeData>, prefix: &[usize], settings: &[LayerSetting], modulation: bool) -> bool {
    let mut any = false;
    for s in settings {
        if !layered_key(&s.key) {
            continue;
        }
        let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
        if let Some(node) = node_at_mut(top, &path) {
            // A card list keeps the patch's cards that switch layers, as the engine runs it.
            let value = if flexinput_core::layers::is_card_list(&s.key) {
                flexinput_core::layers::merge_cards(node.params.get(&s.key), &s.value)
            } else if modulation {
                // The shift lands on the same base the engine adds it to: the
                // canvas's value, the recorded base for a param the node omits.
                let base = shift_base(node, &s.key, s.base.as_ref());
                shift_onto(base.as_ref(), &s.value)
            } else {
                s.value.clone()
            };
            node.params.insert(s.key.clone(), value);
            any = true;
        }
    }
    any
}

/// The value a layer's shift `delta` lands on over the canvas's own `cur`:
/// `cur + delta` for numbers (a number the canvas holds as an int stays an
/// int), `delta` itself for anything a shift has no meaning for.
fn shift_onto(cur: Option<&Value>, delta: &Value) -> Value {
    match (cur.and_then(|v| v.as_f64()), delta.as_f64()) {
        (Some(c), Some(d)) => match cur {
            Some(x) if x.is_i64() || x.is_u64() => Value::from((c + d).round() as i64),
            _ => Value::from(c + d),
        },
        _ => delta.clone(),
    }
}

/// The shift a layer in modulation mode records for a value `now` the canvas
/// shows over the patch's own `was`: `now - was` for numbers, `now` itself
/// for anything a shift has no meaning for.
pub(crate) fn shift_of(was: Option<&Value>, now: &Value) -> Value {
    match (was.and_then(|v| v.as_f64()), now.as_f64()) {
        (Some(w), Some(n)) => match was {
            Some(x) if x.is_i64() || x.is_u64() => Value::from((n - w).round() as i64),
            _ => Value::from(n - w),
        },
        _ => now.clone(),
    }
}

/// The base a shift is taken against: the node's own value for `key`, or the
/// module's default when the node omits the param (a node keeps no param at its
/// default, and a shift has to start from the number the module really runs on).
pub(crate) fn base_of(node: &NodeData, key: &str) -> Option<Value> {
    node.params.get(key).cloned().or_else(|| param_default(&node.module_id, key))
}

/// The base a modulation shift adds to, and an analog blend starts from - the
/// one number the engine, the armed canvas and the preview must all agree on, in
/// the order the engine's `blend_value` reads them: the node's own value, the
/// base recorded when the shift was taken (a param the node omits: it stands at
/// its module's default, which is what the shift was measured from), and that
/// default. Preferring the recorded base over a node's own value that has moved
/// since is what let a shift get re-measured against the wrong number and drift.
pub(crate) fn shift_base(node: &NodeData, key: &str, recorded: Option<&Value>) -> Option<Value> {
    let blendable = |v: &Value| v.is_number() || v.is_array();
    node.params.get(key).filter(|v| blendable(v)).cloned()
        .or_else(|| recorded.filter(|b| blendable(b)).cloned())
        .or_else(|| param_default(&node.module_id, key))
}

/// Switch a layer's modulation mode, converting its settings the way the mode
/// asks. On, every numeric setting becomes the shift from the patch's own value
/// in the canvas `top` (paths from the layer's own canvas by `prefix`), and the
/// absolute settings the layer had are kept in `abs_settings` so they are
/// there to go back to. Off, the kept absolutes replace the shifts. Non-numeric
/// settings (a switch, a word, a card list) keep their values: a shift has no
/// meaning for them, and the engine reads them as it always did.
///
/// `top` is the patch's own canvas (`crate::canvas::Canvas::base_snarl`), not
/// the canvas while a layer is armed, so the shifts are taken against the
/// patch's own values.
pub fn toggle_modulation(layer: &mut Layer, top: &Snarl<NodeData>, prefix: &[usize], on: bool) {
    if layer.modulation == on {
        return;
    }
    if on {
        let abs = std::mem::take(&mut layer.settings);
        let mut shifts = Vec::with_capacity(abs.len());
        for s in abs.iter() {
            let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
            let was = node_at(top, &path).and_then(|n| base_of(n, &s.key));
            shifts.push(LayerSetting {
                path: s.path.clone(),
                key: s.key.clone(),
                value: shift_of(was.as_ref(), &s.value),
                base: was.filter(|b| *b != s.value),
            });
        }
        layer.settings = shifts;
        layer.abs_settings = abs;
    } else {
        if !layer.abs_settings.is_empty() {
            layer.settings = std::mem::take(&mut layer.abs_settings);
        }
    }
    layer.modulation = on;
}

/// What changed from `baseline` to `top`, as settings of the canvas `prefix`
/// leads to: each layered param that is different now (or new). A node added
/// since has no baseline and changes nothing; a param taken away is left out.
/// In modulation mode a numeric change is recorded as the shift from the
/// baseline, not the value.
pub fn changed_settings(
    top: &Snarl<NodeData>,
    prefix: &[usize],
    baseline: &HashMap<Vec<usize>, HashMap<String, Value>>,
    modulation: bool,
) -> Vec<LayerSetting> {
    let mut out = Vec::new();
    let mut paths: Vec<&Vec<usize>> = baseline.keys().collect();
    paths.sort();
    for path in paths {
        let Some(node) = node_at(top, path) else { continue };
        let was = &baseline[path];
        let mut keys: Vec<&String> = node.params.keys().filter(|k| layered_key(k)).collect();
        keys.sort();
        for key in keys {
            let now = &node.params[key];
            // A card list: the cards changed, added and taken away, by id.
            if flexinput_core::layers::is_card_list(key) {
                if let Some(diff) = flexinput_core::layers::card_diff(was.get(key), now) {
                    out.push(LayerSetting { path: path[prefix.len()..].to_vec(), key: key.clone(), value: diff, base: None });
                }
                continue;
            }
            if was.get(key) != Some(now) {
                // The param's own value the change is taken from: for a
                // modulation shift that is what the shift adds to, and for any
                // layer it is the base an analog blend starts from. A node keeps
                // no param at its module's default, so the default is recorded -
                // the engine blends from the same number the preview shows.
                let base = was.get(key).cloned().or_else(|| param_default(&node.module_id, key));
                let value = if modulation { shift_of(base.as_ref(), now) } else { now.clone() };
                out.push(LayerSetting {
                    path: path[prefix.len()..].to_vec(),
                    key: key.clone(),
                    value,
                    base: base.filter(|b| b != now),
                });
            }
        }
    }
    out
}

/// Give every card of the patch's mapping modules an id of its own (`card_id`), sub-patches
/// included: a card just made, Learned, pasted or loaded from an older patch has none, and a
/// layer names cards by id. Returns whether any changed; cheap when none did.
pub fn give_cards_ids(top: &mut Snarl<NodeData>) -> bool {
    let mut changed = false;
    let ids: Vec<NodeId> = top.nodes_ids_data().map(|(id, _)| id).collect();
    for id in ids {
        let Some(node) = top.get_node_mut(id) else { continue };
        for key in flexinput_core::layers::CARD_LISTS {
            if let Some(Value::Array(cards)) = node.params.get_mut(key) {
                changed |= flexinput_core::layers::give_cards_ids(cards);
            }
        }
        if let Some(sp) = node.subpatch.as_mut() {
            changed |= give_cards_ids(&mut sp.snarl);
        }
    }
    changed
}

/// `v` (a serialized sub-patch) without its cards' ids, for comparing it with a preset's file
/// saved before cards had them.
pub fn strip_card_ids(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for key in flexinput_core::layers::CARD_LISTS {
                if let Some(Value::Array(cards)) = o.get_mut(key) {
                    for c in cards.iter_mut() {
                        if let Some(c) = c.as_object_mut() {
                            c.remove(flexinput_core::layers::CARD_ID);
                        }
                    }
                }
            }
            o.values_mut().for_each(strip_card_ids);
        }
        Value::Array(a) => a.iter_mut().for_each(strip_card_ids),
        _ => {}
    }
}

/// The card lists of the nodes `baseline` covers, as they are now (a layer's view of
/// them), for [`keep_switch_cards`] after the patch's own come back.
pub fn card_list_views(top: &Snarl<NodeData>, baseline: &HashMap<Vec<usize>, HashMap<String, Value>>) -> Vec<(Vec<usize>, String, Value)> {
    let mut out = Vec::new();
    for p in baseline.keys() {
        let Some(n) = node_at(top, p) else { continue };
        for key in flexinput_core::layers::CARD_LISTS {
            if let Some(v) = n.params.get(key) {
                out.push((p.clone(), key.to_string(), v.clone()));
            }
        }
    }
    out
}

/// Cards that turn layers on and off are always the patch's: one made, changed or taken
/// away in a layer's view of a list (`views`, see [`card_list_views`]) is so in the patch's
/// own list.
pub fn keep_switch_cards(top: &mut Snarl<NodeData>, views: &[(Vec<usize>, String, Value)]) {
    for (path, key, view) in views {
        let Some(node) = node_at_mut(top, path) else { continue };
        let Some(view) = view.as_array() else { continue };
        let list = node.params.entry(key.clone()).or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(own) = list {
            keep_switch_cards_in(own, view);
        }
    }
}

fn keep_switch_cards_in(own: &mut Vec<Value>, view: &[Value]) {
    use flexinput_core::layers::{card_id, card_switches_layer};
    let same = |a: &Value, b: &Value| card_id(a).is_some() && card_id(a) == card_id(b);
    own.retain(|c| !card_switches_layer(c) || view.iter().any(|v| same(v, c)));
    for v in view.iter().filter(|c| card_switches_layer(c)) {
        match own.iter_mut().find(|c| same(c, v)) {
            Some(slot) => *slot = v.clone(),
            None => own.push(v.clone()),
        }
    }
}

/// Put `baseline`'s layered params back into `top` wherever they differ: the
/// patch's own settings, after a layer's were in it.
pub fn restore_baseline(top: &mut Snarl<NodeData>, baseline: &HashMap<Vec<usize>, HashMap<String, Value>>) {
    for (path, was) in baseline {
        let Some(node) = node_at_mut(top, path) else { continue };
        let keys: Vec<String> = node.params.keys().chain(was.keys())
            .filter(|k| layered_key(k))
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for key in keys {
            match was.get(&key) {
                Some(v) if node.params.get(&key) != Some(v) => {
                    node.params.insert(key, v.clone());
                }
                None => {
                    node.params.remove(&key);
                }
                _ => {}
            }
        }
    }
}

/// The patch's layers and every sub-patch's, as the engine runs them: each
/// setting's path from the top canvas. `skip` is the layer being edited, whose
/// settings are in the patch's graph already.
pub fn engine_table(patch: &[Layer], top: &Snarl<NodeData>, skip: Option<&str>) -> Vec<flexinput_engine::LayerSnap> {
    fn push(layers: &[Layer], prefix: &[usize], skip: Option<&str>, out: &mut Vec<flexinput_engine::LayerSnap>) {
        for l in layers {
            if Some(l.id.as_str()) == skip {
                continue;
            }
            out.push(flexinput_engine::LayerSnap {
                id: l.id.clone(),
                modulation: l.modulation,
                overrides: l.settings.iter()
                    .filter(|s| layered_key(&s.key))
                    .map(|s| flexinput_engine::LayerOverride {
                        path: prefix.iter().chain(&s.path).copied().collect(),
                        key: s.key.clone(),
                        value: s.value.clone(),
                        base: s.base.clone(),
                    })
                    .collect(),
            });
        }
    }
    fn walk(snarl: &Snarl<NodeData>, prefix: &[usize], skip: Option<&str>, out: &mut Vec<flexinput_engine::LayerSnap>) {
        for (id, node) in snarl.nodes_ids_data() {
            let Some(sp) = node.value.subpatch.as_ref() else { continue };
            let mut path = prefix.to_vec();
            path.push(id.0);
            push(&sp.layers, &path, skip, out);
            walk(&sp.snarl, &path, skip, out);
        }
    }
    let mut out = Vec::new();
    push(patch, &[], skip, &mut out);
    walk(top, &[], skip, &mut out);
    out
}

/// One layer of the patch or of a sub-patch: where it lives, that place's name,
/// its place in its list (for its colour) and the layer.
pub type PlacedLayer<'a> = (LayerScope, String, usize, &'a Layer);

/// Every layer of the patch and its sub-patches.
pub fn all_layers<'a>(patch: &'a [Layer], top: &'a Snarl<NodeData>) -> Vec<PlacedLayer<'a>> {
    fn walk<'a>(snarl: &'a Snarl<NodeData>, prefix: &[usize], out: &mut Vec<PlacedLayer<'a>>) {
        for (id, node) in snarl.nodes_ids_data() {
            let Some(sp) = node.value.subpatch.as_ref() else { continue };
            let mut path = prefix.to_vec();
            path.push(id.0);
            let name = if sp.display_name.is_empty() { node.value.display_name.clone() } else { sp.display_name.clone() };
            for (i, l) in sp.layers.iter().enumerate() {
                out.push((LayerScope::SubPatch(path.clone()), name.clone(), i, l));
            }
            walk(&sp.snarl, &path, out);
        }
    }
    let mut out: Vec<PlacedLayer<'a>> = patch.iter().enumerate()
        .map(|(i, l)| (LayerScope::Patch, String::new(), i, l))
        .collect();
    walk(top, &[], &mut out);
    out
}

/// What the picker and the cards show for each layer pin: "Aim — Toggle", with
/// the sub-patch's name for a sub-patch's layer.
pub fn display_entries(patch: &[Layer], top: &Snarl<NodeData>) -> Vec<crate::macro_icons::MacroDisplayEntry> {
    let mut out = Vec::new();
    for (scope, place, index, layer) in all_layers(patch, top) {
        let name = layer_label(layer);
        let tint = layer_color(layer, index);
        for action in LayerAction::ALL {
            let name = match scope {
                LayerScope::Patch => format!("{name} — {}", action.verb()),
                LayerScope::SubPatch(_) => format!("{place} › {name} — {}", action.verb()),
            };
            out.push(crate::macro_icons::MacroDisplayEntry {
                pin: layer_pin(&layer.id, action),
                name,
                icon: if crate::macro_icons::is_icon_key(&layer.icon) { layer.icon.clone() } else { String::new() },
                icon_svg: String::new(),
                signal_type: flexinput_core::SignalType::Bool,
                tint: Some([tint.r(), tint.g(), tint.b()]),
            });
        }
    }
    out
}

/// The chords (two buttons or more) of the patch's cards that switch layers, its
/// sub-patches' among them: FlexInput's own gamepad nav leaves a press of one to the card
/// (`gamepad_nav::ChordDefer`).
pub fn switch_chords(canvas: &crate::canvas::Canvas) -> Vec<Vec<String>> {
    fn walk(snarl: &Snarl<NodeData>, out: &mut Vec<Vec<String>>) {
        for (_, n) in snarl.nodes_ids_data() {
            if matches!(n.value.module_id.as_str(), "module.remapper" | "module.map_action") {
                let cards = n.value.params.get(flexinput_core::layers::CARDS_KEY).and_then(|v| v.as_array());
                for card in cards.into_iter().flatten().filter(|c| flexinput_core::layers::card_switches_layer(c)) {
                    let chord: Vec<String> = card.get("in").and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                        .unwrap_or_default();
                    if chord.len() >= 2 && !out.contains(&chord) {
                        out.push(chord);
                    }
                }
            }
            if let Some(sp) = n.value.subpatch.as_ref() {
                walk(&sp.snarl, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&canvas.snarl, &mut out);
    out
}

/// Give every layer in the patch an id of its own. Two sub-patches loaded from one
/// preset carry the same layer ids, and a card in one would turn on the other's
/// layer too: the later one gets new ids, and the cards inside it follow. Returns
/// whether anything changed. Cheap when nothing clashes, which is always but
/// right after a paste or a preset load.
pub fn give_layers_own_ids(patch: &[Layer], top: &mut Snarl<NodeData>) -> bool {
    fn walk(snarl: &mut Snarl<NodeData>, taken: &mut HashSet<String>) -> bool {
        let mut changed = false;
        let ids: Vec<NodeId> = snarl.nodes_ids_data().map(|(id, _)| id).collect();
        for id in ids {
            let Some(sp) = snarl.get_node_mut(id).and_then(|n| n.subpatch.as_mut()) else { continue };
            let mut renamed: Vec<(String, String)> = Vec::new();
            for l in &mut sp.layers {
                if !taken.insert(l.id.clone()) {
                    let fresh = loop {
                        let f = flexinput_core::layers::new_layer_id();
                        if !taken.contains(&f) {
                            break f;
                        }
                    };
                    taken.insert(fresh.clone());
                    renamed.push((std::mem::replace(&mut l.id, fresh.clone()), fresh));
                }
            }
            if !renamed.is_empty() {
                rename_refs(&mut sp.snarl, &renamed);
                changed = true;
            }
            changed |= walk(&mut sp.snarl, taken);
        }
        changed
    }
    let mut taken: HashSet<String> = patch.iter().map(|l| l.id.clone()).collect();
    walk(top, &mut taken)
}

/// Point every layer pin in `snarl`'s params (cards' `out` lists, wherever they
/// keep them) from each old id to its new one.
fn rename_refs(snarl: &mut Snarl<NodeData>, renamed: &[(String, String)]) {
    fn fix(v: &mut Value, renamed: &[(String, String)]) {
        match v {
            Value::String(s) => {
                if let Some((id, action)) = parse_layer_pin(s) {
                    if let Some((_, new)) = renamed.iter().find(|(old, _)| old == id) {
                        *s = layer_pin(new, action);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| fix(v, renamed)),
            Value::Object(o) => o.values_mut().for_each(|v| fix(v, renamed)),
            _ => {}
        }
    }
    let ids: Vec<NodeId> = snarl.nodes_ids_data().map(|(id, _)| id).collect();
    for id in ids {
        let Some(node) = snarl.get_node_mut(id) else { continue };
        node.params.values_mut().for_each(|v| fix(v, renamed));
        if let Some(sp) = node.subpatch.as_mut() {
            rename_refs(&mut sp.snarl, renamed);
        }
    }
}

// ── What a layer changes ─────────────────────────────────────────────────────

/// A value as a layer's list shows it: a number to three places, a word. In
/// modulation mode a number reads as a shift: "+0.5".
fn value_text(v: &Value) -> String {
    let n = |f: f64| {
        let t = if f.fract() == 0.0 && f.abs() < 1e9 { format!("{f:.0}") } else { format!("{f:.3}").trim_end_matches('0').trim_end_matches('.').to_string() };
        t
    };
    match v {
        Value::Number(n2) => match n2.as_f64() {
            Some(f) => n(f),
            None => n2.to_string(),
        },
        Value::Bool(b) => if *b { "on".into() } else { "off".into() },
        Value::String(s) => s.clone(),
        Value::Null => "none".into(),
        _ => "changed".into(),
    }
}

/// A value as a layer in modulation mode shows it: the shift with its sign.
fn shift_text(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f > 0.0 => format!("+{}", value_text(v)),
        Some(f) if f == 0.0 => "+0".into(),
        Some(_) | None => value_text(v),
    }
}

/// What a layer changes, a line each: "Gyro › speed: 0.5". `prefix` is the path to
/// its own canvas inside `top`.
pub fn describe(layer: &Layer, prefix: &[usize], top: &Snarl<NodeData>) -> Vec<String> {
    layer.settings.iter()
        .filter(|s| layered_key(&s.key))
        .map(|s| {
            let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
            let module = node_at(top, &path).map_or("(gone)".to_string(), |n| n.display_name.clone());
            if flexinput_core::layers::is_card_diff(&s.value) {
                let n = |k: &str| s.value.get(k).and_then(|v| v.as_array()).map_or(0, |a| a.len());
                let (changed, removed) = (n(flexinput_core::layers::CARDS_CHANGED), n(flexinput_core::layers::CARDS_REMOVED));
                return format!("{module} › cards: {changed} changed or added, {removed} taken away");
            }
            let text = if layer.modulation { shift_text(&s.value) } else { value_text(&s.value) };
            format!("{module} › {}: {text}", s.key)
        })
        .collect()
}

/// One setting a layer shows as changed: its colour, the layer and its value.
#[derive(Clone, Debug)]
pub struct Tint {
    pub color: egui::Color32,
    pub layer: String,
    /// The node's module: tells a dial (whose mod line rides its arc) from a row
    /// (whose rides the value cell).
    pub module: String,
    pub key: String,
    /// The layer's value for the param: the absolute value, or - in modulation
    /// mode - the shift it adds to the module's own.
    pub value: Value,
    /// The layer's modulation mode: `value` is a shift to add, not a value to set.
    /// Its frames draw dashed, and a tinted control wears a `+0.5` delta chip.
    pub modulation: bool,
    /// How far the layer is on: 1.0 latched, the analog card's live magnitude
    /// for a held layer - what `blend` moves the shown value toward the
    /// layer's by, so a module previews a trigger half-pulled at half its
    /// change, live.
    pub level: f32,
    /// The module's own value for the param: the base a modulation shift is
    /// added to, and what an analog blend starts from.
    pub base: Option<Value>,
    /// The control's range for the mod fill, where the widget keeps it in its
    /// own params (a knob's 0..1 / -1..1, a dropdown's option indices): the
    /// gamepad table answers for most rows, these for the widgets it doesn't.
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// The layer's id and the path to its own canvas, for an edit of the value it
    /// shows to go back to it.
    pub layer_id: String,
    pub prefix: Vec<usize>,
    /// The layer being edited: its values are in the canvas already.
    pub armed: bool,
    /// For a card list, the module's own list: what a changed card was, and the cards the
    /// layer takes away.
    pub own: Option<Value>,
}

impl Tint {
    /// What the layer's value for the param lands on over its `base` at its
    /// current level: floats lerp, ints step through the whole values, lists
    /// (a curve's points, bends - absolute in either mode, a shift has no
    /// meaning for them) ease elementwise or morph by reading the layer's off
    /// the patch's positions, anything else is the layer's at half way on. The
    /// mirror of the engine's `layers::blend_value`.
    pub fn blend(&self) -> Value {
        let w = self.level;
        if let (Some(c), Some(t)) = (self.base.as_ref().filter(|v| v.is_f64()).and_then(|v| v.as_f64()), self.value.as_f64()) {
            let full = if self.modulation { c + t } else { t };
            return Value::from(if w >= 1.0 { full } else { c + (full - c) * w as f64 });
        }
        if let (Some(c), Some(t)) = (self.base.as_ref().and_then(tint_int), self.value.as_i64().or_else(|| self.value.as_u64().map(|u| u as i64))) {
            let full = if self.modulation { c.wrapping_add(t) } else { t };
            return Value::from(if w >= 1.0 { full } else { (c as f64 + (full - c) as f64 * w as f64).round() as i64 });
        }
        // A list eases in either mode, as the engine's blend does: a shift on a
        // curve is nothing a module can read, so the UI keeps a list's setting
        // absolute - `modulation` says nothing about it.
        if let (Some(ca), Some(va)) = (self.base.as_ref().and_then(|v| v.as_array()), self.value.as_array()) {
            if let Some(out) = tint_lerp_values(ca, va, w) {
                return Value::Array(out);
            }
            // The mirror of the engine's `ease_values`: a layer curve that
            // doesn't share the patch's dots morphs, read off the patch's
            // positions, instead of flipping at half way on.
            if let Some(out) = tint_ease_values(ca, va, w) {
                return Value::Array(out);
            }
        }
        if w >= 0.5 { self.value.clone() } else { self.base.clone().unwrap_or_else(|| self.value.clone()) }
    }

    /// The shift this tint adds, for the delta chip: a modulation layer's
    /// numeric value, scaled by how far it is on. None for a plain layer,
    /// a non-number, or no shift at all.
    pub(crate) fn shift_label(&self) -> Option<String> {
        self.value.as_f64()?;
        if !self.modulation { return None; }
        let eff = self.blend().as_f64()?;
        let b = self.base.as_ref().and_then(|v| v.as_f64())?;
        if (eff - b).abs() < 1e-6 { return None; }
        Some(if self.level >= 1.0 { shift_text(&self.value) } else { shift_text(&Value::from(eff - b)) })
    }
}

/// What the layers on screen change, for the canvas and the pins to tint: by node
/// path from the top canvas, the node's module and its changed params (the layer
/// on top last).
#[derive(Clone, Debug, Default)]
pub struct LayerTints {
    pub nodes: HashMap<Vec<usize>, (String, Vec<Tint>)>,
}

impl LayerTints {
    /// Add `settings` of layer `layer_id` (named `layer`, paths from `prefix`) on top of
    /// what's there. `armed`: the layer being edited. `modulation`: the layer shifts
    /// the values beneath it, so a tint's `value` is a shift and its frames draw
    /// dashed. `level`: how far the layer is on (1.0 latched, an analog card's live
    /// magnitude), what a shown value blends toward the layer's by. `baselines`: the
    /// patch's own params, by path - the module's own values for the armed layer,
    /// whose canvas shows its own.
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, top: &Snarl<NodeData>, prefix: &[usize], layer_id: &str, layer: &str, color: egui::Color32, settings: &[LayerSetting], armed: bool, modulation: bool, level: f32, baselines: &HashMap<Vec<usize>, HashMap<String, Value>>) {
        // Only what a layer can change: an older layer may hold a module's layout too.
        for s in settings.iter().filter(|s| layered_key(&s.key)) {
            let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
            let Some(node) = node_at(top, &path) else { continue };
            let card_list = flexinput_core::layers::is_card_list(&s.key);
            // The base a shift adds to, and an analog blend starts from: the
            // engine's order - the canvas's value, else the one recorded on the
            // setting (what the engine blends a param the node omits from), else
            // the module's default. Not the recorded base first: the patch's own
            // value may have moved since the shift was taken, and the engine
            // adds the shift to the value that is there now.
            let base = (!card_list).then(|| if armed {
                baselines.get(&path).and_then(|m| m.get(&s.key)).cloned().or_else(|| param_default(&node.module_id, &s.key))
            } else {
                shift_base(node, &s.key, s.base.as_ref())
            }).flatten();
            let entry = self.nodes.entry(path).or_insert_with(|| (node.module_id.clone(), Vec::new()));
            entry.1.retain(|t| t.key != s.key);
            let own = (!armed && card_list)
                .then(|| node.params.get(&s.key).cloned())
                .flatten();
            // The widget's range for the mod fill, where the gamepad table has
            // none: a knob's 0..1 (or -1..1 bipolar), a dropdown's option
            // indices, a widget that keeps min/max in its params.
            let range = if card_list { None } else {
                let opts = node.params.get("options").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
                if s.key == "selected_index" && opts > 1 { Some((0.0f64, (opts - 1) as f64)) }
                else if node.module_id == "module.knob" && s.key == "value" {
                    Some(if node.params.get("bipolar").and_then(|v| v.as_bool()).unwrap_or(false) { (-1.0, 1.0) } else { (0.0, 1.0) })
                } else {
                    match (node.params.get("min").and_then(|v| v.as_f64()), node.params.get("max").and_then(|v| v.as_f64())) {
                        (Some(a), Some(b)) if b > a => Some((a, b)),
                        _ => None,
                    }
                }
            };
            entry.1.push(Tint {
                color,
                layer: layer.to_string(),
                module: node.module_id.clone(),
                key: s.key.clone(),
                value: s.value.clone(),
                modulation,
                level,
                base,
                lo: range.map(|(a, _)| a),
                hi: range.map(|(_, b)| b),
                layer_id: layer_id.to_string(),
                prefix: prefix.to_vec(),
                armed,
                own,
            });
        }
    }

    pub fn node(&self, path: &[usize]) -> Option<&(String, Vec<Tint>)> {
        self.nodes.get(path)
    }
}

fn tints_id() -> egui::Id {
    egui::Id::new("fxi_layer_tints")
}

fn tint_prefix_id() -> egui::Id {
    egui::Id::new("fxi_layer_tint_prefix")
}

fn preview_id() -> egui::Id {
    egui::Id::new("fxi_layer_preview")
}

/// Publish this frame's tints (`Canvas::layer_tints`).
pub fn publish_tints(ctx: &egui::Context, tints: LayerTints) {
    egui::style::set_selection_accent_hook(selection_accent);
    ctx.data_mut(|d| d.insert_temp(tints_id(), std::sync::Arc::new(tints)));
}

/// This frame's tints.
pub fn tints(ctx: &egui::Context) -> std::sync::Arc<LayerTints> {
    ctx.data(|d| d.get_temp::<std::sync::Arc<LayerTints>>(tints_id())).unwrap_or_default()
}

/// The layer a chip under the pointer previews, if one was hovered a moment ago.
pub fn previewed(ctx: &egui::Context) -> Option<String> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, String)>(preview_id()))
        .filter(|(p, _)| pass.saturating_sub(*p) <= 2)
        .map(|(_, id)| id)
}

fn in_pin_id() -> egui::Id {
    egui::Id::new("fxi_layer_tint_in_pin")
}

/// Module controls drawn from here on belong to the canvas `prefix` leads to (a
/// canvas sets it as it starts drawing).
pub fn set_tint_prefix(ctx: &egui::Context, prefix: Vec<usize>) {
    ctx.data_mut(|d| d.insert_temp(tint_prefix_id(), prefix));
}

/// Draw a pin with `f`: its module belongs to the canvas `prefix` leads to (a pin
/// on a sub-patch's body draws its module from inside that sub-patch). A pin of one
/// control (`whole` false) is tinted as a whole ([`tint_pin`]); a whole module's pin
/// marks each control inside it, as the canvas does.
pub fn with_pin_tint<R>(ctx: &egui::Context, prefix: Vec<usize>, whole: bool, f: impl FnOnce() -> R) -> R {
    let old = tint_prefix(ctx);
    let was_in_pin = ctx.data(|d| d.get_temp::<bool>(in_pin_id())).unwrap_or(false);
    ctx.data_mut(|d| {
        d.insert_temp(tint_prefix_id(), prefix);
        d.insert_temp(in_pin_id(), !whole);
    });
    let r = f();
    ctx.data_mut(|d| {
        d.insert_temp(tint_prefix_id(), old);
        d.insert_temp(in_pin_id(), was_in_pin);
    });
    r
}

/// Tint a pinned control of the node at `path` if a layer on screen changes what it
/// edits. A pin whose module the gamepad tables don't break down (a whole module,
/// a graph) gets a thin frame when the layer changes anything of its module.
pub fn tint_pin(ui: &egui::Ui, path: &[usize], element_id: &str, rect: egui::Rect) {
    let tints = tints(ui.ctx());
    let Some((module, list)) = tints.node(path) else { return };
    let keys = control_keys(module, element_id);
    if let Some(t) = list.iter().rev().find(|t| keys.contains(&t.key)) {
        let node = path.last().copied().unwrap_or(0);
        let band = field_rect(ui, node, element_id, module, &t.key, rect.shrink(3.0), &widest_shown_text(t));
        let frame = if t.modulation { band } else { rect.shrink(3.0) };
        paint_tint(ui.painter(), frame, t, field_range(module, element_id, &keys), band);
        note_tinted(ui, frame, t.color);
    } else if whole_pin(module, element_id) {
        // A whole module or a graph: its controls are marked inside; a frame says the
        // layer changes something of it.
        if let Some(t) = list.last() {
            let stroke = egui::Stroke::new(1.0_f32, t.color);
            if t.modulation {
                dash_round_rect(ui.painter(), rect, 4.0, stroke, 4.0, 3.0, dash_phase(ui.ctx()));
            } else {
                ui.painter().rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
            }
        }
    }
}

/// The canvas path module controls drawn now belong to ([`with_tint_prefix`]).
pub fn tint_prefix(ctx: &egui::Context) -> Vec<usize> {
    ctx.data(|d| d.get_temp::<Vec<usize>>(tint_prefix_id())).unwrap_or_default()
}

/// The params a control of a module edits, where its gamepad table names them.
fn element_keys(module_id: &str, element_id: &str) -> Vec<&'static str> {
    use crate::app::NavField;
    crate::app::element_fields(module_id, element_id, None)
        .into_iter()
        .flat_map(|f| match f.field {
            NavField::Value { key, .. } | NavField::Enum { key, .. } | NavField::Toggle { key } => vec![key],
            NavField::EnumPair { key_a, key_b, .. } => vec![key_a, key_b],
            _ => Vec::new(),
        })
        .collect()
}

/// The params a control may edit, for tinting: its gamepad table's, else a param named as
/// the control is (`value`, `mode`) or with `_param` after it.
fn control_keys(module_id: &str, element_id: &str) -> Vec<String> {
    let keys = element_keys(module_id, element_id);
    if !keys.is_empty() {
        return keys.into_iter().map(str::to_string).collect();
    }
    // Controls named otherwise than what they edit.
    let alias: &[&str] = match (module_id, element_id) {
        ("module.switch", "toggle") => &["active"],
        ("module.dropdown", "selection") => &["selected_index"],
        _ => &[],
    };
    let mut keys = vec![element_id.to_string(), format!("{element_id}_param")];
    keys.extend(alias.iter().map(|k| k.to_string()));
    keys
}

/// Tint control `element_id` of node `node` (a uid in the canvas drawn now) if a
/// layer on screen changes what it edits: a frame round it in the layer's colour.
pub fn tint_element(ui: &egui::Ui, node: usize, element_id: &str, rect: egui::Rect) {
    let tints = tints(ui.ctx());
    if tints.nodes.is_empty() || ui.ctx().data(|d| d.get_temp::<bool>(in_pin_id())).unwrap_or(false) {
        return;
    }
    let mut path = tint_prefix(ui.ctx());
    path.push(node);
    let Some((module, list)) = tints.node(&path) else { return };
    let keys = control_keys(module, element_id);
    let Some(t) = list.iter().rev().find(|t| keys.contains(&t.key)) else { return };
    // The band - and for a modulation layer the frame - rides the widget's own
    // field, not the whole row: a labelled pill frames its number, not its name.
    let band = field_rect(ui, node, element_id, module, &t.key, rect, &widest_shown_text(t));
    let frame = if t.modulation { band } else { rect };
    paint_tint(ui.painter(), frame, t, field_range(module, element_id, &keys), band);
    note_tinted(ui, frame, t.color);
    // The shift over the value it starts from: a modulation layer, or an analog
    // layer part way in, shows its line on hover.
    let tips: Vec<(String, egui::Color32)> = list.iter()
        .filter(|t| keys.contains(&t.key) && (t.modulation || t.level < 1.0))
        .map(|t| (tint_line(t), t.color))
        .collect();
    if !tips.is_empty() {
        let id = ui.id().with(("layer_tip", path.clone(), element_id.to_string()));
        ui.interact(rect, id, egui::Sense::hover())
            .on_hover_ui(|ui| {
                for (line, color) in &tips {
                    ui.label(egui::RichText::new(line).color(*color));
                }
            });
    }
}

/// The frame round a control a layer changes: its colour, and a tinted fill.
/// A modulation layer's frame is dashed, its fill band runs from the value the
/// patch owns to where the shift lands, and the control wears a `+0.5` delta
/// chip. An analog layer part way on draws the same band from the base to its
/// live blend.
fn paint_tint(painter: &egui::Painter, rect: egui::Rect, t: &Tint, range: Option<(f32, f32, bool)>, band: egui::Rect) {
    let rect = rect.expand(1.5);
    let range = range.or_else(|| t.lo.map(|lo| (lo as f32, t.hi.unwrap_or(lo as f64 + 1.0) as f32, false)));
    // A widget that draws its own mod line (a dial along its arc, a list along
    // its rows, through `mod_hint`) has no use for the strip.
    let own_band = (t.module == "module.knob" && t.key == "value")
        || (t.module == "module.dropdown" && t.key == "selected_index");
    if !t.modulation {
        painter.rect_filled(rect, 4.0, t.color.gamma_multiply(0.14));
        painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.5_f32, t.color), egui::StrokeKind::Outside);
        if t.level < 1.0 && !own_band {
            if let Some((lo, hi, log)) = range { mod_band(painter, band, t, lo, hi, log); }
        }
        return;
    }
    painter.rect_filled(rect, 4.0, t.color.gamma_multiply(0.10));
    let phase = dash_phase(painter.ctx());
    dash_round_rect(painter, rect, 4.0, egui::Stroke::new(1.5_f32, t.color), 5.0, 3.5, phase);
    if !own_band {
        if let Some((lo, hi, log)) = range { mod_band(painter, band, t, lo, hi, log); }
    }
    if let Some(text) = t.shift_label() {
        delta_chip(painter, rect, t.color, &text);
    }
}

/// A control's numeric range, for the mod fill: from its gamepad table. Floats
/// read `lo..hi` (a decade-wide range maps logarithmically, as the widget
/// draws it); an option list and a switch map over their indices.
fn field_range(module: &str, element: &str, keys: &[String]) -> Option<(f32, f32, bool)> {
    use crate::app::{NavField, NavStep};
    crate::app::element_fields(module, element, None).into_iter().find_map(|f| match f.field {
        NavField::Value { key, lo, hi, step, .. } if keys.iter().any(|k| k == key) => {
            let log = matches!(step, NavStep::Decade) || (lo > 0.0 && hi / lo >= 100.0);
            Some((lo, hi, log))
        }
        NavField::Enum { key, opts } if keys.iter().any(|k| k == key) && opts.len() > 1 => Some((0.0, (opts.len() - 1) as f32, false)),
        NavField::Toggle { key } if keys.iter().any(|k| k == key) => Some((0.0, 1.0, false)),
        _ => None,
    })
}

/// The rect of the field editing `key` inside element `element`: the body
/// publishes one rect per field, in the table's order, as the pad draws its
/// focus glow. Where it publishes none (the full module body on the canvas), a
/// labelled value pill's cell is measured from the table's label, so the band
/// rides the number and not the label. `None` only when neither gives one - the
/// band then rides the element's own rect.
fn field_rect(ui: &egui::Ui, node: usize, element: &str, module: &str, key: &str, rect: egui::Rect, widest: &str) -> egui::Rect {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr();
    if let Some((pub_pass, rects)) = ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(egui::Id::new(("gp_nav_field_rects", node, element.to_string())))) {
        use crate::app::NavField;
        let idx = crate::app::element_fields(module, element, None).into_iter().position(|f| match f.field {
            NavField::Value { key: k, .. } | NavField::Enum { key: k, .. } | NavField::Toggle { key: k } => k == key,
            NavField::EnumPair { key_a, .. } => key_a == key,
            _ => false,
        });
        if pub_pass == pass || pub_pass + 1 == pass {
            if let Some(r) = idx.and_then(|i| rects.get(i)).copied().filter(|r| r.is_finite() && r.is_positive()) {
                return r;
            }
        }
    }
    // A labelled value pill: the row splits into a label cell and a value cell.
    // Measure the split the way the pill does, from the table's label for the key.
    use crate::app::NavField;
    let label = crate::app::element_fields(module, element, None).into_iter().find_map(|f| {
        let named = match f.field {
            NavField::Value { key: k, .. } | NavField::Enum { key: k, .. } | NavField::Toggle { key: k } => k == key,
            NavField::EnumPair { key_a, .. } => key_a == key,
            _ => false,
        };
        named.then_some(f.label.into_owned())
    });
    let Some(label) = label.filter(|s| !s.is_empty()) else { return rect };
    let font = crate::canvas::viewer::simple_bodies::pill_font();
    let short = crate::canvas::viewer::simple_bodies::pill_label_parts(&label).0.to_string();
    let short_w = ui.painter().layout_no_wrap(short, font, egui::Color32::PLACEHOLDER).size().x + 10.0;
    let (_text, label_w) = crate::canvas::viewer::simple_bodies::pill_split(ui, &label, short_w, widest, rect.width());
    if label_w < 1.0 || label_w >= rect.width() {
        return rect;
    }
    egui::Rect::from_min_max(egui::pos2(rect.left() + label_w, rect.top()), rect.max)
}

/// The widest text a value shows, for measuring a pill's value cell: the shown
/// value and the top of its range, whichever is wider.
fn widest_shown_text(t: &Tint) -> String {
    let f = |v: f64| format!("{v:.2}");
    let now = t.blend().as_f64().map(f).unwrap_or_else(|| value_text(&t.value));
    match (t.lo, t.hi) {
        (Some(a), Some(b)) => [now.clone(), f(a), f(b)].into_iter().max_by_key(|s| s.len()).unwrap_or(now),
        _ => now,
    }
}

/// The mod fill on a tinted control: a strip along the widget's bottom edge, the
/// patch's own value marked where it stands and the layer's blend filled in to
/// where it lands - the change, drawn from the number it starts at. `band` is
/// the widget's own rect (the published field rect where the body gives one),
/// not the whole row: the strip maps the value range across the widget.
fn mod_band(painter: &egui::Painter, rect: egui::Rect, t: &Tint, lo: f32, hi: f32, log: bool) {
    let (Some(b), Some(e)) = (t.base.as_ref().and_then(|v| v.as_f64()), t.blend().as_f64()) else { return };
    let (lo, hi) = (lo as f64, hi as f64);
    let (fb, fe) = (band_frac(b, lo, hi, log), band_frac(e, lo, hi, log));
    if (fe - fb).abs() < 0.004 {
        return;
    }
    let band = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 2.0, rect.bottom() - 6.0),
        egui::pos2(rect.right() - 2.0, rect.bottom() - 3.0),
    );
    let x = |fr: f32| band.left() + fr * band.width();
    let (xb, xe) = (x(fb), x(fe));
    let fill = egui::Rect::from_min_max(egui::pos2(xb.min(xe), band.top()), egui::pos2(xb.max(xe), band.bottom()));
    painter.rect_filled(fill, 1.0, t.color.gamma_multiply(0.55));
    // Where the value stands, and where the layer lands it.
    painter.line_segment([egui::pos2(xb, band.top() - 2.0), egui::pos2(xb, band.bottom() + 2.0)], egui::Stroke::new(1.0_f32, t.color.gamma_multiply(0.75)));
    painter.circle_filled(egui::pos2(xe, band.center().y), 2.2, t.color);
}

/// Where a value sits in `lo..hi`, 0..1: logarithmically for a decade-wide
/// range (as a knob with a decade step draws it), linearly otherwise.
fn band_frac(v: f64, lo: f64, hi: f64, log: bool) -> f32 {
    let v = v.clamp(lo, hi);
    let f = if log && lo > 0.0 { (v.ln() - lo.ln()) / (hi.ln() - lo.ln()).max(1e-9) } else { (v - lo) / (hi - lo).max(1e-9) };
    f.clamp(0.0, 1.0) as f32
}

/// The marching-ants phase: pixels along the outline for this instant.
pub fn dash_phase(ctx: &egui::Context) -> f32 {
    ctx.input(|i| i.time) as f32 * 24.0
}

/// A closed rounded-rect perimeter, clockwise, sampled into a polyline: 6
/// segments to a corner. `radius` is clamped to half the shorter side.
fn rounded_perimeter(rect: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0);
    const SEG: usize = 6;
    let (pi, fr) = (std::f32::consts::PI, std::f32::consts::FRAC_PI_2);
    let mut pts: Vec<egui::Pos2> = Vec::new();
    let mut arc = |c: egui::Pos2, a0: f32, a1: f32| {
        for i in 0..=SEG {
            let a = a0 + (a1 - a0) * i as f32 / SEG as f32;
            pts.push(c + egui::vec2(a.cos() * r, a.sin() * r));
        }
    };
    let (l, t, rt, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    arc(egui::pos2(l + r, t + r), pi, 1.5 * pi);
    arc(egui::pos2(rt - r, t + r), 1.5 * pi, 2.0 * pi);
    arc(egui::pos2(rt - r, b - r), 0.0, fr);
    arc(egui::pos2(l + r, b - r), fr, pi);
    pts.push(pts[0]);
    pts
}

/// Stroke `rect`'s rounded outline in dashes: `dash` on, `gap` off, marching
/// `phase` pixels along the perimeter.
pub fn dash_round_rect(painter: &egui::Painter, rect: egui::Rect, radius: f32, stroke: egui::Stroke, dash: f32, gap: f32, phase: f32) {
    let pts = rounded_perimeter(rect, radius);
    let cycle = dash + gap;
    let mut walked = phase;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        if len < 1e-4 {
            continue;
        }
        let dir = (b - a) / len;
        let mut at = 0.0_f32;
        while at < len {
            let pos = (walked + at) % cycle;
            if pos < dash {
                let end = (at + (dash - pos)).min(len);
                painter.line_segment([a + dir * at, a + dir * end], stroke);
                at = end;
            } else {
                at += cycle - pos;
            }
        }
        walked += len;
    }
}

/// The delta chip on a modulation tint: the shift, in a pill at the control's
/// top-right corner.
fn delta_chip(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32, text: &str) {
    let font = egui::FontId::proportional(crate::settings::ui_size(9.0));
    let text_color = crate::widgets::text_on(color);
    let galley = painter.layout_no_wrap(text.to_string(), font, text_color);
    let size = galley.size() + egui::vec2(6.0, 2.0);
    let r = egui::Rect::from_min_size(rect.right_top() - egui::vec2(size.x + 1.0, size.y * 0.5), size);
    painter.rect_filled(r, 3.0, color);
    painter.galley(r.min + egui::vec2(3.0, 1.0), galley, text_color);
}

/// Tinted controls by layer of the screen: this pass's (being gathered) and the last.
#[derive(Clone, Default)]
struct TintedRects {
    pass: u64,
    now: Vec<(egui::LayerId, egui::Rect, egui::Color32)>,
    last: Vec<(egui::LayerId, egui::Rect, egui::Color32)>,
}

fn tinted_rects_id() -> egui::Id {
    egui::Id::new("fxi_layer_tinted_rects")
}

/// Note a tinted control, for the accents drawn inside it next pass ([`accent`]).
fn note_tinted(ui: &egui::Ui, rect: egui::Rect, color: egui::Color32) {
    let pass = ui.ctx().cumulative_pass_nr();
    let layer = ui.layer_id();
    ui.ctx().data_mut(|d| {
        let t = d.get_temp_mut_or_default::<TintedRects>(tinted_rects_id());
        if t.pass != pass {
            t.last = std::mem::take(&mut t.now);
            t.pass = pass;
        }
        t.now.push((layer, rect, color));
    });
}

/// The accent for something drawn at `rect`: the colour of a layer changing the control
/// it's part of, else the theme's. A value box or a picked option inside a control a layer
/// changes wears the layer's colour where it wears the accent.
pub fn accent(ui: &egui::Ui, rect: egui::Rect) -> egui::Color32 {
    accent_at(ui.ctx(), ui.layer_id(), rect).unwrap_or(ui.visuals().selection.bg_fill)
}

/// [`accent`]: the layer's colour, if one changes the control at `rect` on `layer`.
pub fn accent_at(ctx: &egui::Context, layer: egui::LayerId, rect: egui::Rect) -> Option<egui::Color32> {
    let pass = ctx.cumulative_pass_nr();
    let at = rect.center();
    ctx.data(|d| d.get_temp::<TintedRects>(tinted_rects_id()))
        .and_then(|t| {
            // The last pass's tints only: nothing tinted since (no layer on any more)
            // leaves an old list behind, which mustn't colour anything.
            let list = if t.pass == pass {
                t.last
            } else if t.pass + 1 == pass {
                t.now
            } else {
                return None;
            };
            list.into_iter().rev().find(|(l, r, _)| *l == layer && r.contains(at)).map(|(_, _, c)| c)
        })
}

/// egui's selected buttons (an option picked in a row) inside a control a layer changes
/// wear the layer's colour too (`egui::style::set_selection_accent_hook`).
fn selection_accent(ctx: &egui::Context, layer: egui::LayerId, rect: egui::Rect) -> Option<(egui::Color32, egui::Color32)> {
    accent_at(ctx, layer, rect).map(|c| (c, crate::widgets::text_on(c)))
}

/// The values a node shows from layers over its own while it's drawn
/// ([`show_layer_values`]): each key, its own value and the one shown, and the tint.
pub struct Shown {
    path: Vec<usize>,
    /// Each param: its own value, the one shown, and the layer's tint.
    items: Vec<(Option<Value>, Value, Tint)>,
}

fn layer_edits_id() -> egui::Id {
    egui::Id::new("fxi_layer_value_edits")
}

/// An edit of a value a layer shows: the layer (its id, the path to its canvas), the
/// node's path from the top, the param and the new value.
pub type LayerValueEdit = (String, Vec<usize>, Vec<usize>, String, Value);

/// Put the values the layers on screen give the node at `path` into it for its drawing:
/// its controls show what the layer sets. Numbers, switches and words only - a list (a
/// curve's points, cards) stays the patch's and the layer's is drawn over it. The layer
/// being edited needs none: its values are in the canvas.
/// Put the values the layers on screen give the node at `path` into it for its drawing:
/// its controls show what the layer sets - blended by how far the layer is on, so a
/// trigger half-pulled shows the value half-changed, live. Numbers, switches and words
/// only - a list (a curve's points, cards) stays the patch's and the layer's is drawn
/// over it. The layer being edited needs none: its values are in the canvas.
pub fn show_layer_values(ctx: &egui::Context, path: &[usize], node: &mut NodeData) -> Option<Shown> {
    let tints = tints(ctx);
    let (_, list) = tints.node(path)?;
    let mut items = Vec::new();
    let mut hints: Vec<(String, ModHint)> = Vec::new();
    for t in list.iter().filter(|t| !t.armed) {
        // A card list shows the layer's cards over the module's own once the layer is
        // half way on; another list (a curve's points) stays the module's, the layer's
        // drawn over it.
        let shown = if flexinput_core::layers::is_card_list(&t.key) {
            if t.level < 0.5 {
                continue;
            }
            flexinput_core::layers::merge_cards(node.params.get(&t.key), &t.value)
        } else if t.value.is_object() {
            continue;
        } else if t.modulation && t.key == "value" && t.module == "module.knob" {
            // A dial keeps its own value: the knob's dot is where the patch sets
            // it, and the shift is drawn as a line from that dot to where it
            // lands (`mod_hint`), not as the dial being turned.
            if let (Some(b), Some(e)) = (t.base.as_ref().and_then(|v| v.as_f64()), t.blend().as_f64()) {
                hints.push((t.key.clone(), ModHint { base: b, landed: e, color: t.color }));
            }
            continue;
        } else if t.modulation && t.key == "selected_index" && t.module == "module.dropdown" {
            // A list keeps its own option: the option the module was set to stays
            // the one drawn, and the shift is marked on the list as a line from
            // that option to the one it lands on.
            if let (Some(b), Some(e)) = (t.base.as_ref().and_then(|v| v.as_f64()), t.blend().as_f64()) {
                hints.push((t.key.clone(), ModHint { base: b, landed: e, color: t.color }));
            }
            continue;
        } else if t.value.is_array() || t.value.is_object() {
            // A list (a curve's points, its bends, cards) is not shown in the
            // module: the graph draws its own shape, and a layer morphing it is
            // drawn *over* it in the layer's colour (`curve_tint_keys`), with the
            // live dot riding that - the module's own dots stay where the patch
            // put them and stay editable underneath the morph.
            continue;
        } else {
            t.blend()
        };
        let own = node.params.insert(t.key.clone(), shown.clone());
        items.push((own, shown, t.clone()));
    }
    if !hints.is_empty() {
        let uid = path.last().copied().unwrap_or(0);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(mod_hints_id(uid), (pass, hints)));
    }
    (!items.is_empty()).then(|| Shown { path: path.to_vec(), items })
}

/// A modulation shift shown on a widget that draws its own value (a dial): the
/// patch's own value and where the shift lands, so the widget can draw the line
/// from the dot it stands on to the value the layer makes, over its own range.
#[derive(Clone, Copy, Debug)]
pub struct ModHint {
    pub base: f64,
    pub landed: f64,
    pub color: egui::Color32,
}

fn mod_hints_id(node: usize) -> egui::Id {
    egui::Id::new(("fxi_layer_mod_hints", node))
}

/// The modulation shift shown on the node's own value, for the widget drawing it
/// this pass: by param key. Published by [`show_layer_values`].
pub fn mod_hints(ctx: &egui::Context, node: usize) -> Vec<(String, ModHint)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, Vec<(String, ModHint)>)>(mod_hints_id(node)))
        .filter(|(p, _)| *p == pass)
        .map(|(_, h)| h)
        .unwrap_or_default()
}

/// Take the values [`show_layer_values`] put in out again. One changed while drawn was
/// edited where the layer's value showed: it goes to that layer ([`take_layer_edits`]).
pub fn hide_layer_values(ctx: &egui::Context, node: &mut NodeData, shown: Shown) {
    let mut edits: Vec<LayerValueEdit> = Vec::new();
    for (own, shown_value, t) in shown.items {
        let now = match own.clone() {
            Some(v) => node.params.insert(t.key.clone(), v),
            None => node.params.remove(&t.key),
        };
        let Some(now) = now.filter(|now| *now != shown_value) else { continue };
        // The layer's cards (a card list), or the absolute value the layer makes at
        // full - backing the edit out of the blended value the control showed, since
        // the control showed it part way in.
        let value = if flexinput_core::layers::is_card_list(&t.key) {
            keep_card_ui_state(node, &t.key, &now);
            if let (Some(Value::Array(own_list)), Some(view)) = (node.params.get_mut(&t.key), now.as_array()) {
                keep_switch_cards_in(own_list, view);
            }
            flexinput_core::layers::card_diff(own.as_ref(), &now).unwrap_or(Value::Null)
        } else {
            match (own.as_ref().filter(|v| v.is_f64()).and_then(|v| v.as_f64()), now.as_f64(), t.value.as_f64()) {
                (Some(b), Some(n), _) if t.level > 0.02 && (t.modulation || t.level < 1.0) => {
                    Value::from(b + (n - b) / t.level as f64)
                }
                _ => now,
            }
        };
        // The layer no longer changes the param (`null`), and `null` is what it
        // changes it to, is the same edit twice: the layer is left as it is.
        let card_list = flexinput_core::layers::is_card_list(&t.key);
        let unchanged = if t.modulation && !card_list && !value.is_null() {
            // A modulation layer: no change if the shift the absolute lands on is
            // the shift it already holds - within the rounding of the blend's
            // arithmetic, which is what a control echoing its shown value back
            // lands on.
            values_close(&shift_of(own.as_ref(), &value), &t.value)
        } else if value.is_array() && t.value.is_array() {
            // An eased list: equal within the rounding of the blend running back.
            values_close(&value, &t.value)
        } else {
            value == t.value
        };
        if unchanged {
            continue;
        }
        edits.push((t.layer_id, t.prefix, shown.path.clone(), t.key, value));
    }
    if !edits.is_empty() {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<LayerValueEdit>>(layer_edits_id()).extend(edits));
    }
}

/// Copy the `_…` fields of the cards in `shown` onto the node's own cards with the same ids.
fn keep_card_ui_state(node: &mut NodeData, key: &str, shown: &Value) {
    let Some(Value::Array(own)) = node.params.get_mut(key) else { return };
    for card in shown.as_array().into_iter().flatten() {
        let Some(id) = flexinput_core::layers::card_id(card) else { continue };
        let Some(mine) = own.iter_mut().find(|c| flexinput_core::layers::card_id(c) == Some(id)) else { continue };
        let (Some(from), Some(to)) = (card.as_object(), mine.as_object_mut()) else { continue };
        for (k, v) in from.iter().filter(|(k, _)| k.starts_with('_')) {
            to.insert(k.clone(), v.clone());
        }
    }
}

thread_local! {
    /// What [`show_all_layer_values`] put into the canvas and hasn't taken out yet: by node
    /// path, param and the node's own value. An undo snapshot taken meanwhile gets the own
    /// values back ([`unshow`]).
    static SHOWN_NOW: std::cell::RefCell<Vec<(Vec<usize>, String, Option<Value>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Put the values the layers on screen show into every node of `top` that has some, for
/// code that reads and writes them outside drawing - gamepad nav editing a value - to see
/// and edit what's shown. [`hide_all_layer_values`] takes them out again.
pub fn show_all_layer_values(ctx: &egui::Context, top: &mut Snarl<NodeData>) -> Vec<Shown> {
    let tints = tints(ctx);
    let mut out = Vec::new();
    for path in tints.nodes.keys() {
        let Some(node) = node_at_mut(top, path) else { continue };
        if let Some(shown) = show_layer_values(ctx, path, node) {
            SHOWN_NOW.with(|s| {
                let mut s = s.borrow_mut();
                for (own, _, t) in &shown.items {
                    s.push((path.clone(), t.key.clone(), own.clone()));
                }
            });
            out.push(shown);
        }
    }
    out
}

/// Take out what [`show_all_layer_values`] put in; an edit made meanwhile goes to its layer.
pub fn hide_all_layer_values(ctx: &egui::Context, top: &mut Snarl<NodeData>, shown: Vec<Shown>) {
    for s in shown {
        if let Some(node) = node_at_mut(top, &s.path) {
            hide_layer_values(ctx, node, s);
        }
    }
    SHOWN_NOW.with(|s| s.borrow_mut().clear());
}

/// A snapshot of the canvas taken while layer values are shown in it, with the nodes' own
/// values back: an undo step never carries a layer's value into the patch.
pub fn unshow(snap: &mut Snarl<NodeData>) {
    SHOWN_NOW.with(|s| {
        for (path, key, own) in s.borrow().iter() {
            let Some(node) = node_at_mut(snap, path) else { continue };
            match own {
                Some(v) => { node.params.insert(key.clone(), v.clone()); }
                None => { node.params.remove(key); }
            }
        }
    });
}

/// Mark card `card` of list `list_key` on node `node` (a uid in the canvas drawn now) if a
/// layer on screen changes or adds it: a frame and fill in the layer's colour, and its
/// accent buttons in that colour. `rect` is the card's.
pub fn tint_card(ui: &egui::Ui, node: usize, list_key: &str, card: &serde_json::Map<String, Value>, rect: egui::Rect) {
    let Some(id) = card.get(flexinput_core::layers::CARD_ID).and_then(|v| v.as_str()) else { return };
    let tints = tints(ui.ctx());
    if tints.nodes.is_empty() {
        return;
    }
    let mut path = tint_prefix(ui.ctx());
    path.push(node);
    let Some((_, list)) = tints.node(&path) else { return };
    let changes = |t: &&Tint| {
        t.key == list_key
            && t.value.get(flexinput_core::layers::CARDS_CHANGED).and_then(|v| v.as_array())
                .is_some_and(|a| a.iter().any(|c| flexinput_core::layers::card_id(c) == Some(id)))
    };
    let Some(t) = list.iter().rev().find(changes) else { return };
    paint_tint(ui.painter(), rect, t, None, rect);
    note_tinted(ui, rect, t.color);
}

/// A card a layer on screen changes or adds, for its curve: the layer's colour, and the
/// curve the module's own card has (`None` for a card the layer adds, or one with no curve
/// of its own - the straight line).
pub fn card_curve_tint(ctx: &egui::Context, node: usize, list_key: &str, card: &serde_json::Map<String, Value>) -> Option<(egui::Color32, Option<Vec<[f32; 2]>>)> {
    let id = card.get(flexinput_core::layers::CARD_ID).and_then(|v| v.as_str())?;
    let tints = tints(ctx);
    let mut path = tint_prefix(ctx);
    path.push(node);
    let (_, list) = tints.node(&path)?;
    let t = list.iter().rev().find(|t| {
        t.key == list_key
            && t.value.get(flexinput_core::layers::CARDS_CHANGED).and_then(|v| v.as_array())
                .is_some_and(|a| a.iter().any(|c| flexinput_core::layers::card_id(c) == Some(id)))
    })?;
    let own = t.own.as_ref().and_then(|v| v.as_array())
        .and_then(|a| a.iter().find(|c| flexinput_core::layers::card_id(c) == Some(id)))
        .map(|c| c.get("curve").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|p| {
                let q = p.as_array()?;
                Some([q.first()?.as_f64()? as f32, q.get(1)?.as_f64()? as f32])
            }).collect::<Vec<_>>())
            .filter(|p| p.len() >= 2)
            .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]]));
    Some((t.color, own))
}

/// The cards of list `list_key` on node `node` that a layer on screen takes away, drawn
/// below the module's cards: dimmed and struck through, in the layer's colour.
pub fn show_removed_cards(ui: &mut egui::Ui, node: usize, list_key: &str) {
    let tints = tints(ui.ctx());
    if tints.nodes.is_empty() {
        return;
    }
    let mut path = tint_prefix(ui.ctx());
    path.push(node);
    let Some((_, list)) = tints.node(&path) else { return };
    for t in list.iter().filter(|t| t.key == list_key) {
        let removed: Vec<&str> = t.value.get(flexinput_core::layers::CARDS_REMOVED).and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        let own = t.own.as_ref().and_then(|v| v.as_array());
        for id in removed {
            let Some(card) = own.and_then(|a| a.iter().find(|c| flexinput_core::layers::card_id(c) == Some(id))) else { continue };
            let pins = |k: &str| card.get(k).and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str())
                    .map(crate::canvas::viewer::remapper_pin_display)
                    .collect::<Vec<_>>().join(" + "))
                .unwrap_or_default();
            let text = format!("{} → {}", pins("in"), pins("out"));
            ui.add(egui::Label::new(egui::RichText::new(text).strikethrough().color(t.color.gamma_multiply(0.7))))
                .on_hover_text(format!("{} takes this card away while it is on.", t.layer));
        }
    }
}

/// A layer as the modules' own menus offer it (a JSM tab switched to by a layer): where it
/// lives, its label and colour, and its settings.
#[derive(Clone, Debug)]
pub struct LayerInfo {
    pub id: String,
    /// The path to its own canvas: it reaches only nodes under it.
    pub prefix: Vec<usize>,
    /// The layer's own name, without the place it lives in.
    pub name: String,
    /// Where it lives plus its name: what a menu listing every layer shows.
    pub label: String,
    pub color: egui::Color32,
    pub settings: Vec<LayerSetting>,
}

impl LayerInfo {
    /// The value this layer sets param `key` of the node at `path` (from the top) to.
    pub fn sets(&self, path: &[usize], key: &str) -> Option<&Value> {
        let rel = path.strip_prefix(self.prefix.as_slice())?;
        self.settings.iter().find(|s| s.path == rel && s.key == key).map(|s| &s.value)
    }
}

/// Every layer of the patch and its sub-patches, for [`publish_layer_list`].
/// A modulation layer's numeric shifts are resolved to the absolute values they
/// land on over the canvas (`top`), so a module offering a layer - a JSM's tab
/// strip looking for the layer that switches to a tab - sees the value it gets.
pub fn layer_infos(patch: &[Layer], top: &Snarl<NodeData>) -> Vec<LayerInfo> {
    all_layers(patch, top).into_iter()
        .map(|(scope, place, index, l)| {
            let prefix = scope.prefix();
            let settings = if l.modulation {
                l.settings.iter().map(|s| {
                    let path: Vec<usize> = prefix.iter().chain(&s.path).copied().collect();
                    let cur = node_at(top, &path).and_then(|n| base_of(n, &s.key));
                    LayerSetting { path: s.path.clone(), key: s.key.clone(), value: shift_onto(cur.as_ref(), &s.value), base: None }
                }).collect()
            } else {
                l.settings.clone()
            };
            LayerInfo {
                id: l.id.clone(),
                prefix: prefix.to_vec(),
                name: layer_label(l),
                label: match scope {
                    LayerScope::Patch => layer_label(l),
                    LayerScope::SubPatch(_) => format!("{place} › {}", layer_label(l)),
                },
                color: layer_color(l, index),
                settings,
            }
        })
        .collect()
}

fn layer_list_id() -> egui::Id {
    egui::Id::new("fxi_layer_list")
}

fn layer_prefix_id() -> egui::Id {
    egui::Id::new("fxi_layer_prefix")
}

/// Publish this frame's layers, for menus of modules that offer them.
pub fn publish_layer_list(ctx: &egui::Context, list: Vec<LayerInfo>) {
    ctx.data_mut(|d| d.insert_temp(layer_list_id(), std::sync::Arc::new(list)));
}

/// This frame's layers ([`publish_layer_list`]).
pub fn layer_list(ctx: &egui::Context) -> std::sync::Arc<Vec<LayerInfo>> {
    ctx.data(|d| d.get_temp::<std::sync::Arc<Vec<LayerInfo>>>(layer_list_id())).unwrap_or_default()
}

/// Which canvas is being drawn this frame: the node ids from the top canvas down
/// to its own list of layers. A top-level canvas has none; a sub-patch editor has
/// the sub-patch nodes on the way in. Set by `Canvas::show`.
pub fn set_layer_canvas_prefix(ctx: &egui::Context, prefix: Vec<usize>) {
    ctx.data_mut(|d| d.insert_temp(layer_prefix_id(), prefix));
}

/// The canvas being drawn now ([`set_layer_canvas_prefix`]).
pub fn layer_canvas_prefix(ctx: &egui::Context) -> Vec<usize> {
    ctx.data(|d| d.get_temp::<Vec<usize>>(layer_prefix_id())).unwrap_or_default()
}

/// The layers belonging to the canvas being drawn now: the patch's own on the top
/// canvas, a sub-patch's inside that sub-patch. What a Layer Activator lists.
pub fn scope_layers(ctx: &egui::Context) -> Vec<LayerInfo> {
    let prefix = layer_canvas_prefix(ctx);
    layer_list(ctx).iter().filter(|l| l.prefix == prefix).cloned().collect()
}

/// Set param `key` of the node at `path` (from the top) to `value` in layer `layer` - `Null`
/// takes it out of the layer. Done with the next frame's edits (`take_layer_edits`).
pub fn queue_layer_setting(ctx: &egui::Context, layer: &LayerInfo, path: &[usize], key: &str, value: Value) {
    let edit: LayerValueEdit = (layer.id.clone(), layer.prefix.clone(), path.to_vec(), key.to_string(), value);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<LayerValueEdit>>(layer_edits_id()).push(edit));
}

/// The edits made to values layers showed since the last call (`Canvas::edit_layer_value`).
pub fn take_layer_edits(ctx: &egui::Context) -> Vec<LayerValueEdit> {
    ctx.data_mut(|d| d.remove_temp::<Vec<LayerValueEdit>>(layer_edits_id())).unwrap_or_default()
}

/// The curve a layer on screen gives the response curve `node` (a uid in the canvas drawn
/// now), to draw over its own (`points`, `biases`): its points, its bends and its colour.
/// The layer being edited has its curve in the canvas already.
pub fn curve_tint(ctx: &egui::Context, node: usize, points: &[[f32; 2]], biases: &[f32]) -> Option<(Vec<[f32; 2]>, Vec<f32>, egui::Color32)> {
    curve_tint_keys(ctx, node, "points", "biases", points, biases)
}

/// [`curve_tint`] keyed by a full top-canvas path (the tints are published
/// under `tint_prefix + node` by the canvas that owns them): the mappings
/// preview reads the top canvas directly, without a prefix, and its nodes
/// live at any depth, so it passes the whole path. `ctx` must be the context
/// the canvas published the tints on.
pub fn curve_tint_path(
    ctx: &egui::Context,
    path: &[usize],
    points: &[[f32; 2]],
    biases: &[f32],
) -> Option<(Vec<[f32; 2]>, Vec<f32>, egui::Color32)> {
    curve_tint_keys_path(ctx, path, "points", "biases", points, biases)
}

/// [`curve_tint`] for a curve kept under other params: `points_key`, and `biases_key`
/// ("" for a curve with no bends).
pub fn curve_tint_keys(
    ctx: &egui::Context,
    node: usize,
    points_key: &str,
    biases_key: &str,
    points: &[[f32; 2]],
    biases: &[f32],
) -> Option<(Vec<[f32; 2]>, Vec<f32>, egui::Color32)> {
    let mut path = tint_prefix(ctx);
    path.push(node);
    curve_tint_keys_path(ctx, &path, points_key, biases_key, points, biases)
}

fn curve_tint_keys_path(
    ctx: &egui::Context,
    path: &[usize],
    points_key: &str,
    biases_key: &str,
    points: &[[f32; 2]],
    biases: &[f32],
) -> Option<(Vec<[f32; 2]>, Vec<f32>, egui::Color32)> {
    let tints = tints(ctx);
    let (_, list) = tints.node(path)?;
    let find = |key: &str| (!key.is_empty()).then(|| list.iter().rev().find(|t| t.key == key && !t.armed)).flatten();
    let (pts_t, bias_t) = (find(points_key), find(biases_key));
    let color = pts_t.or(bias_t)?.color;
    // The shape the layer morphs the graph into: the patch's own curve eased
    // toward the layer's by how far the layer is on (`blend_curves` - shared
    // knots, so it lands exactly on either shape at the ends whatever their dot
    // and bend counts). Drawn in the layer's colour over the module's own line,
    // and ridden by the live dot: the coloured line is where the signal goes, so
    // a trigger half-pulled draws the curve half over and the dot sits on it.
    let own_b = biases.to_vec();
    let lp = pts_t.and_then(|t| curve_pts(&t.value)).unwrap_or_else(|| points.to_vec());
    let lb = bias_t.and_then(|t| curve_bends(&t.value)).unwrap_or_else(|| own_b.clone());
    let level = pts_t.or(bias_t).map(|t| t.level).unwrap_or(1.0);
    let (bp, bb) = flexinput_engine::blend_curves(points, biases, &lp, &lb, level);
    (bp.len() >= 2).then_some((bp, bb, color))
}

/// A layer's points param as control points.
fn curve_pts(v: &Value) -> Option<Vec<[f32; 2]>> {
    let a = v.as_array()?;
    a.iter()
        .map(|p| {
            let p = p.as_array()?;
            Some([p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])
        })
        .collect()
}

/// A layer's bends param, one per segment.
fn curve_bends(v: &Value) -> Option<Vec<f32>> {
    Some(v.as_array()?.iter().map(|b| b.as_f64().unwrap_or(0.0) as f32).collect())
}

/// Draw over a graph the curves layers on screen give it, each in its layer's colour: for
/// each curve of the graph (its points param, its bends param or "", its own points and
/// bends), the layer's, mapped to the screen by `line` as the graph maps its own.
pub fn paint_curve_overlays(
    ctx: &egui::Context,
    painter: &egui::Painter,
    node: usize,
    curves: &[(&str, &str, &[[f32; 2]], &[f32])],
    line: impl Fn(&[[f32; 2]], &[f32]) -> Vec<egui::Pos2>,
) {
    for &(points_key, biases_key, points, biases) in curves {
        if let Some((lp, lb, color)) = curve_tint_keys(ctx, node, points_key, biases_key, points, biases) {
            painter.add(egui::Shape::line(line(&lp, &lb), egui::Stroke::new(2.0_f32, color)));
        }
    }
}

/// Whether a pin is a whole module (or a graph) rather than one control: what its module's
/// gamepad table doesn't break down.
pub fn whole_pin(module_id: &str, element_id: &str) -> bool {
    element_keys(module_id, element_id).is_empty()
}

/// A node a layer on screen changes: a frame round it in the layer's colour, and a
/// badge on its top edge listing what the layers set. `path` is its path from the
/// top canvas; `rect` its frame. The top layer's frame is dashed when that layer
/// modulates (marching ants while it is on or being edited); its badge wears a Δ.
pub fn mark_node(ui: &egui::Ui, path: &[usize], rect: egui::Rect) {
    let tints = tints(ui.ctx());
    let Some((_, list)) = tints.node(path) else { return };
    let Some(top) = list.last() else { return };
    let painter = ui.painter().clone().with_clip_rect(ui.clip_rect());
    if top.modulation {
        dash_round_rect(&painter, rect, 6.0, egui::Stroke::new(1.5_f32, top.color), 7.0, 5.0, dash_phase(ui.ctx()));
    } else {
        painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.5_f32, top.color), egui::StrokeKind::Outside);
    }
    let mut layers: Vec<(&str, bool, egui::Color32)> = Vec::new();
    for t in list {
        if !layers.iter().any(|(n, _, _)| *n == t.layer) {
            layers.push((t.layer.as_str(), t.modulation, t.color));
        }
    }
    let font = egui::FontId::proportional(crate::settings::ui_size(10.0));
    let mut x = rect.left() + 10.0;
    let y = rect.top();
    let mut badge = egui::Rect::NOTHING;
    for (name, modulation, color) in &layers {
        let text = crate::widgets::text_on(*color);
        let name = if *modulation { format!("Δ {name}") } else { name.to_string() };
        let galley = painter.layout_no_wrap(name, font.clone(), text);
        let r = egui::Rect::from_min_size(egui::pos2(x, y - galley.size().y / 2.0 - 2.0), galley.size() + egui::vec2(10.0, 4.0));
        painter.rect_filled(r, r.height() / 2.0, *color);
        painter.galley(r.min + egui::vec2(5.0, 2.0), galley, text);
        badge = badge.union(r);
        x = r.right() + 4.0;
    }
    let lines: Vec<String> = list.iter().map(tint_line).collect();
    let resp = ui.interact(badge, ui.id().with(("layer_badge", path.to_vec())), egui::Sense::hover());
    resp.on_hover_text(format!("Layers change this module:\n{}", lines.join("\n")));
}

/// An integer the canvas holds as i64 or u64, widened.
fn tint_int(v: &Value) -> Option<i64> {
    (v.is_i64() || v.is_u64()).then(|| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64))).flatten()
}

/// Two equal-length number lists eased by `w`; the mirror of the engine's.
fn tint_lerp_values(a: &[Value], b: &[Value], w: f32) -> Option<Vec<Value>> {
    if a.is_empty() || a.len() != b.len() { return None; }
    a.iter().zip(b).map(|(x, y)| tint_lerp_value(x, y, w)).collect()
}

fn tint_lerp_value(a: &Value, b: &Value, w: f32) -> Option<Value> {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) { return Some(Value::from(x + (y - x) * w as f64)); }
    if let (Some(x), Some(y)) = (a.as_array(), b.as_array()) { return tint_lerp_values(x, y, w).map(Value::Array); }
    None
}

/// The UI mirror of the engine's `ease_values`: lists that don't share their
/// length, morphed by reading the layer's off the patch's positions - a curve's
/// points at its dot x's, a plain number list along its length.
fn tint_ease_values(a: &[Value], b: &[Value], w: f32) -> Option<Vec<Value>> {
    if a.is_empty() || b.is_empty() { return None; }
    let pairs = |v: &[Value]| -> Option<Vec<[f64; 2]>> {
        (v.len() >= 2).then(|| ()).and_then(|_| {
            v.iter().map(|p| {
                let p = p.as_array()?;
                Some([p.first()?.as_f64()?, p.get(1)?.as_f64()?])
            }).collect()
        })
    };
    if let (Some(pa), Some(pb)) = (pairs(a), pairs(b)) {
        let at = |x: f64| -> f64 {
            if x <= pb[0][0] { return pb[0][1]; }
            if x >= pb[pb.len() - 1][0] { return pb[pb.len() - 1][1]; }
            let i = pb.partition_point(|p| p[0] <= x).saturating_sub(1).min(pb.len() - 2);
            let (p0, p1) = (pb[i], pb[i + 1]);
            let t = (x - p0[0]) / (p1[0] - p0[0]).max(1e-9);
            p0[1] + (p1[1] - p0[1]) * t
        };
        return Some(pa.iter().map(|p| Value::Array(vec![Value::from(p[0]), Value::from(p[1] + (at(p[0]) - p[1]) * w as f64)])).collect());
    }
    let nums = |v: &[Value]| -> Option<Vec<f64>> { v.iter().map(|x| x.as_f64()).collect() };
    let (na, nb) = (nums(a)?, nums(b)?);
    let at = |i: usize| -> f64 {
        if nb.len() == 1 || na.len() == 1 { return nb[0]; }
        let t = i as f64 * (nb.len() - 1) as f64 / (na.len() - 1) as f64;
        let i0 = t.floor() as usize;
        let i1 = (i0 + 1).min(nb.len() - 1);
        nb[i0] + (nb[i1] - nb[i0]) * (t - i0 as f64)
    };
    Some(na.iter().enumerate().map(|(i, x)| Value::from(x + (at(i) - x) * w as f64)).collect())
}

/// Two values the same number, word, switch, list of them: numbers within a hair
/// (the rounding of a blend run back), lists elementwise, anything else by
/// equality. What an edit lands on against what the layer already holds.
fn values_close(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        return (x - y).abs() < 1e-6;
    }
    if let (Some(x), Some(y)) = (a.as_i64().or_else(|| a.as_u64().map(|u| u as i64)), b.as_i64().or_else(|| b.as_u64().map(|u| u as i64))) {
        return x == y;
    }
    match (a.as_array(), b.as_array()) {
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| values_close(p, q)),
        _ => a == b,
    }
}

/// One layer's line in the badge's hover: where the value stands and where the
/// layer lands it. A modulation shift reads `gain 2.5 → 3.0 (+0.5)`; an analog
/// layer part way on notes how far it is blended in.
pub(crate) fn tint_line(t: &Tint) -> String {
    let eff = t.blend();
    let blend = (t.level < 1.0).then(|| format!(" · {:.0}% in", t.level * 100.0)).unwrap_or_default();
    if t.modulation {
        match (t.base.as_ref(), t.value.as_f64()) {
            (Some(b), Some(_)) if b.is_number() => {
                format!("{}: {} {} → {} ({}){}", t.layer, t.key, value_text(b), value_text(&eff), shift_text(&t.value), blend)
            }
            _ => format!("{}: {} = {}{}", t.layer, t.key, shift_text(&t.value), blend),
        }
    } else {
        match t.base.as_ref() {
            Some(b) if b.is_number() && t.value.is_number() && t.level < 1.0 =>
                format!("{}: {} {} → {}{}", t.layer, t.key, value_text(b), value_text(&eff), blend),
            _ => format!("{}: {} = {}{}", t.layer, t.key, value_text(&eff), blend),
        }
    }
}

// ── The chips ────────────────────────────────────────────────────────────────

/// Is layer `id` being edited (armed)?
pub type Armed<'a> = Option<&'a str>;

/// One chip per layer and a + after them: click a chip to turn its layer on or
/// off, right-click it to edit its settings, name, colour or icon. `active` is what
/// the engine has on (`flexinput_engine::active_layers`); `details` lists what each
/// layer changes ([`describe`]), shown on hover. Hovering a chip previews what its
/// layer changes on the canvas.
pub fn chips(
    ui: &mut egui::Ui,
    salt: impl Hash + Copy,
    layers: &[Layer],
    details: &[Vec<String>],
    active: &[String],
    armed: Armed<'_>,
) -> Option<LayerAct> {
    let mut act = None;
    let font = egui::FontId::proportional(crate::settings::ui_size(12.0));
    // Chips appear as an animated count: a layer added now slides its pill open at
    // the end of the row and pushes the `+` along - in the Easy top panel, the tab
    // bar and a sub-patch's canvas header alike, since all of them lay chips out
    // here.
    let shown = ui.ctx().animate_value_with_time(
        egui::Id::new(("layers_chips_count", salt)), layers.len() as f32, 0.18);
    for (i, layer) in layers.iter().enumerate() {
        let color = layer_color(layer, i);
        let on = active.iter().any(|a| a == &layer.id);
        let editing = armed == Some(layer.id.as_str());
        let name = layer_label(layer);
        // A modulation layer wears a Δ: its chip, its hover, the badge on a
        // module it marks.
        let label = if layer.modulation { format!("Δ {name}") } else { name.clone() };
        let text = if editing { format!("● {label}") } else { label.clone() };
        let galley = ui.painter().layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER);
        let pad = egui::vec2(8.0, 3.0);
        let icon_w = if crate::macro_icons::is_icon_key(&layer.icon) { font.size + 4.0 } else { 0.0 };
        let size = galley.size() + pad * 2.0 + egui::vec2(icon_w, 0.0);
        // Chip `i` shows `(shown - i)` of its width: nothing until the animation
        // reaches it, all of it once past. The clip crops the pill's picture to
        // what's revealed, so it opens left to right.
        let frac = (shown - i as f32).clamp(0.0, 1.0);
        let size = if frac < 1.0 { egui::vec2(size.x * frac, size.y) } else { size };
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
        let clip = ui.clip_rect();
        if frac < 1.0 {
            ui.set_clip_rect(clip.intersect(rect));
        }
        let radius = egui::CornerRadius::same((size.y / 2.0) as u8);
        if on {
            ui.painter().rect_filled(rect, radius, color);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, radius, color.gamma_multiply(0.22));
        }
        let width = if editing { 2.0_f32 } else { 1.0 };
        if layer.modulation {
            // A modulation layer's chip is dashed, and its dashes march while it
            // is on (the layer is shifting the patch live) or being edited.
            let phase = if on || editing { dash_phase(ui.ctx()) } else { 0.0 };
            dash_round_rect(ui.painter(), rect.shrink(1.0), size.y * 0.5, egui::Stroke::new(width, color), 4.5, 3.5, phase);
        } else {
            ui.painter().rect_stroke(rect, radius, egui::Stroke::new(width, color), egui::StrokeKind::Inside);
        }
        let text_color = if on { crate::widgets::text_on(color) } else { ui.visuals().text_color() };
        if icon_w > 0.0 {
            let r = egui::Rect::from_min_size(rect.min + pad, egui::Vec2::splat(font.size));
            crate::macro_icons::paint_icon(ui.ctx(), ui.painter(), &layer.icon, r.translate(egui::vec2(0.0, (galley.size().y - font.size) * 0.5)), text_color);
        }
        ui.painter().galley(rect.min + pad + egui::vec2(icon_w, 0.0), galley, text_color);
        if frac < 1.0 {
            ui.set_clip_rect(clip);
        }
        if resp.hovered() {
            let pass = ui.ctx().cumulative_pass_nr();
            ui.ctx().data_mut(|d| d.insert_temp(preview_id(), (pass, layer.id.clone())));
        }
        let lines = details.get(i).cloned().unwrap_or_default();
        let resp = resp.on_hover_ui(|ui| {
            if editing {
                ui.label(format!("Editing {label}: settings you change now are this layer's. \
                                  Right-click › Done editing to finish."));
            } else {
                ui.label(format!("Layer {label}. Click to turn it {}; right-click to edit it. \
                                  Cards turn it on from the Choose picker's Layers tab; one in \
                                  Analog mode blends it in by how far its input is pushed.",
                                 if on { "off" } else { "on" }));
            }
            ui.separator();
            if lines.is_empty() {
                ui.weak("It changes nothing yet.");
            } else {
                for l in lines.iter().take(24) {
                    ui.label(egui::RichText::new(l).color(color));
                }
                if lines.len() > 24 {
                    ui.weak(format!("… and {} more", lines.len() - 24));
                }
                if layer.modulation {
                    ui.weak("A Δ layer shifts the patch's own values; an Analog-mode card holding it blends the shift in by how far it is pushed.");
                }
            }
        });
        if resp.clicked() {
            act = Some(LayerAct::Switch { id: layer.id.clone(), on: !on });
        }
        // Closed by its buttons or a click outside: a click in the name or the icon search
        // is the menu's.
        egui::Popup::context_menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            if editing {
                if ui.button("Done editing").clicked() {
                    act = Some(LayerAct::Disarm);
                    ui.close();
                }
            } else if ui.button("Edit settings")
                .on_hover_text("Settings you change from now on go into this layer, not the patch, until Done editing.")
                .clicked()
            {
                act = Some(LayerAct::Arm(layer.id.clone()));
                ui.close();
            }
            let mod_on = !layer.modulation;
            if ui.button(if layer.modulation { "Modulation mode: on" } else { "Modulation mode: off" })
                .on_hover_text(if layer.modulation {
                    "The layer's numbers are shifts added to the patch's own values, blended in by how far an Analog-mode card is pushed. Click to set values outright; the absolute values it was switched from are kept, so they come back."
                } else {
                    "On, the layer's numbers become shifts added to the patch's own values - its absolute values are kept, so turning modulation off restores them, and an Analog-mode card blends the shift in by how far it is pushed."
                })
                .clicked()
            {
                act = Some(LayerAct::SetModulation { id: layer.id.clone(), on: mod_on });
            }
            let mut buf = layer.name.clone();
            ui.horizontal(|ui| {
                ui.label("Name");
                if ui.text_edit_singleline(&mut buf).changed() {
                    act = Some(LayerAct::Rename { id: layer.id.clone(), name: buf.clone() });
                }
            });
            ui.horizontal(|ui| {
                ui.label("Colour");
                for c in PALETTE {
                    let swatch = egui::Color32::from_rgb(c[0], c[1], c[2]);
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                    ui.painter().circle_filled(r.center(), 7.0, swatch);
                    if swatch == color {
                        ui.painter().circle_stroke(r.center(), 7.5, egui::Stroke::new(2.0_f32, ui.visuals().text_color()));
                    }
                    if resp.clicked() {
                        act = Some(LayerAct::Recolor { id: layer.id.clone(), color: c });
                    }
                }
                let mut picked = [color.r(), color.g(), color.b()];
                if ui.color_edit_button_srgb(&mut picked).changed() {
                    act = Some(LayerAct::Recolor { id: layer.id.clone(), color: picked });
                }
            });
            egui::containers::menu::SubMenuButton::new("Icon")
                .config(egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
                .ui(ui, |ui| {
                if let Some(icon) = crate::easy::subpatches::icon_grid(ui, &layer.icon) {
                    act = Some(LayerAct::SetIcon { id: layer.id.clone(), icon });
                    ui.close();
                }
            });
            ui.separator();
            let settings = layer.settings.len();
            if ui.add_enabled(settings > 0, egui::Button::new(format!("Clear its {settings} settings"))).clicked() {
                act = Some(LayerAct::Clear(layer.id.clone()));
                ui.close();
            }
            if ui.button("Delete layer").clicked() {
                act = Some(LayerAct::Delete(layer.id.clone()));
                ui.close();
            }
        });
        let _ = salt;
    }
    let label = if layers.is_empty() { "+ Layer" } else { "+" };
    let color = ui.visuals().text_color();
    if ui.add(egui::Button::new(egui::RichText::new(label).font(font).color(color)).frame(false))
        .on_hover_text("Add a layer: a set of settings a card (or this chip) turns on and off while the patch runs.")
        .clicked()
    {
        act = Some(LayerAct::Add);
    }
    act
}

#[cfg(test)]
mod tint_path_tests {
    use super::*;

    /// The mappings preview reads a sub-patch curve's layer bend by its full
    /// top-canvas path; a bare local index must not match.
    #[test]
    fn curve_tint_reads_a_bend_by_full_path() {
        let ctx = egui::Context::default();
        let mut tints = LayerTints::default();
        tints.nodes.insert(
            vec![3, 9],
            (
                "Aim".into(),
                vec![Tint {
                    color: egui::Color32::from_rgb(1, 2, 3),
                    layer: "Aim".into(),
                    module: "module.automap_response_curve".into(),
                    key: "points".into(),
                    value: serde_json::json!([[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]]),
                    modulation: false,
                    level: 0.5,
                    base: None,
                    lo: None,
                    hi: None,
                    layer_id: "l1".into(),
                    prefix: vec![],
                    armed: false,
                    own: None,
                }],
            ),
        );
        publish_tints(&ctx, tints);
        let own = vec![[0.0, 0.0], [1.0, 1.0]];
        let bend = curve_tint_path(&ctx, &[3, 9], &own, &[]).expect("the path matches");
        assert_eq!(bend.2, egui::Color32::from_rgb(1, 2, 3));
        assert!(bend.0.len() >= 2, "the blend is a real shape");
        assert!(curve_tint_path(&ctx, &[9], &own, &[]).is_none(), "a local index finds nothing at depth");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexinput_core::{PinDescriptor, SignalType};

    fn node(module_id: &str, params: &[(&str, Value)]) -> NodeData {
        NodeData {
            module_id: module_id.into(),
            display_name: module_id.into(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    fn sub(inner: Snarl<NodeData>, layers: Vec<Layer>) -> NodeData {
        let mut n = node("subpatch", &[]);
        n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            layers,
            ..Default::default()
        }));
        n
    }

    fn layer(id: &str, settings: Vec<LayerSetting>) -> Layer {
        Layer { id: id.into(), name: id.into(), settings, ..Default::default() }
    }

    fn set(path: &[usize], key: &str, v: f64) -> LayerSetting {
        LayerSetting { path: path.to_vec(), key: key.into(), value: Value::from(v), ..Default::default() }
    }

    /// Recording: what changed while armed becomes the layer's, and the patch gets
    /// its own back. The engine's own params and structural ones are never a
    /// layer's.
    #[test]
    fn what_changes_while_armed_is_the_layers() {
        let p = egui::Pos2::ZERO;
        let mut top: Snarl<NodeData> = Snarl::new();
        let gain = top.insert_node(p, node("math.multiply", &[("gain", Value::from(1.0))]));
        let mut base = HashMap::new();
        collect_params(&top, &[], &mut base);
        {
            let n = top.get_node_mut(gain).unwrap();
            n.params.insert("gain".into(), Value::from(2.0));
            n.params.insert("speed".into(), Value::from(3.0));
            n.params.insert("_automap_device_id".into(), Value::from("gilrs:x"));
            n.params.insert("device_id".into(), Value::from("gilrs:y"));
        }
        let got = changed_settings(&top, &[], &base, false);
        // The param's own value rides as the base: an analog blend starts from it.
        assert_eq!(got, vec![
            LayerSetting { path: vec![gain.0], key: "gain".into(), value: Value::from(2.0), base: Some(Value::from(1.0)) },
            LayerSetting { path: vec![gain.0], key: "speed".into(), value: Value::from(3.0), base: None },
        ]);
        restore_baseline(&mut top, &base);
        let n = top.get_node(gain).unwrap();
        assert_eq!(n.params["gain"], Value::from(1.0));
        assert!(!n.params.contains_key("speed"), "a setting the patch didn't have goes again");
        assert_eq!(n.params["device_id"], Value::from("gilrs:y"), "structural params aren't the layer's to put back");
        assert!(put_settings(&mut top, &[], &got, false));
        assert_eq!(top.get_node(gain).unwrap().params["gain"], Value::from(2.0));
    }

    /// The engine's table: a sub-patch's layer reaches only inside it, by the path
    /// from the top; the layer being edited is left out.
    #[test]
    fn the_engine_gets_every_layer_with_paths_from_the_top() {
        let p = egui::Pos2::ZERO;
        let mut inner: Snarl<NodeData> = Snarl::new();
        let g = inner.insert_node(p, node("math.multiply", &[]));
        let mut top: Snarl<NodeData> = Snarl::new();
        let sp = top.insert_node(p, sub(inner, vec![layer("bb", vec![set(&[g.0], "gain", 2.0)])]));
        let patch = vec![layer("aa", vec![set(&[sp.0, g.0], "gain", 3.0)])];
        let table = engine_table(&patch, &top, None);
        assert_eq!(table.len(), 2);
        assert_eq!(table[0].overrides[0].path, vec![sp.0, g.0]);
        assert_eq!(table[1].id, "bb");
        assert_eq!(table[1].overrides[0].path, vec![sp.0, g.0], "prefixed with the sub-patch");
        assert_eq!(engine_table(&patch, &top, Some("bb")).len(), 1, "the armed layer is the patch's graph now");
        let names: Vec<String> = display_entries(&patch, &top).into_iter().map(|e| e.name).collect();
        assert!(names.contains(&"aa — Toggle".to_string()), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("› bb — Hold")), "{names:?}");
    }

    /// The generic icons (letters, numbers) are in the set, first, and draw.
    #[test]
    fn the_generic_icons_are_there() {
        for key in ["generic_letter_a", "generic_letter_b", "generic_number_1", "generic_number_2", "generic_number_3", "generic_number_4"] {
            let svg = crate::macro_icons::macro_icon_svg(key).unwrap_or_else(|| panic!("{key} in the set"));
            let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).unwrap_or_else(|e| panic!("{key}: {e}"));
            assert!(tree.root().has_children(), "{key} draws something");
            assert!(crate::macro_icons::is_icon_key(key));
        }
        assert!(crate::macro_icons::ICON_CATEGORIES.contains(&"Generic"));
        assert!(!crate::macro_icons::is_icon_key("🎯"), "an emoji picked before stays text");
    }

    /// A layer's JSM tab: what it sets the node's active tab to, from the top.
    #[test]
    fn a_layer_knows_the_tab_it_switches_to() {
        let info = LayerInfo {
            id: "aa".into(),
            prefix: vec![4],
            name: "Aim".into(),
            label: "Aim".into(),
            color: egui::Color32::WHITE,
            settings: vec![set(&[7], "jsm_active_tab", 2.0)],
        };
        assert_eq!(info.sets(&[4, 7], "jsm_active_tab").and_then(|v| v.as_f64()), Some(2.0));
        assert_eq!(info.sets(&[7], "jsm_active_tab"), None, "outside its sub-patch");
    }

    /// A control's params come from the module's gamepad table.
    #[test]
    fn a_controls_params_come_from_its_gamepad_table() {
        assert_eq!(element_keys("module.delay", "ms"), vec!["delay_ms"]);
        assert!(element_keys("module.delay", "no_such_control").is_empty());
    }

    #[test]
    fn text_reads_on_any_colour() {
        use crate::widgets::text_on;
        assert_eq!(text_on(egui::Color32::from_rgb(0, 92, 128)), egui::Color32::WHITE, "the default accent");
        assert_ne!(text_on(egui::Color32::from_rgb(240, 230, 140)), egui::Color32::WHITE, "a light yellow");
    }

    /// Modulation mode: enabling turns the layer's numbers into shifts from the
    /// patch's own values and keeps the absolutes; editing it armed shows the
    /// value the shift lands on and records changes as shifts; disabling puts
    /// the absolutes back.
    #[test]
    fn modulation_mode_shifts_values_and_keeps_the_absolutes() {
        let p = egui::Pos2::ZERO;
        let mut top: Snarl<NodeData> = Snarl::new();
        let gain = top.insert_node(p, node("math.multiply", &[("gain", Value::from(2.0))]));
        let mut l = layer("aa", vec![set(&[gain.0], "gain", 5.0)]);
        toggle_modulation(&mut l, &top, &[], true);
        assert!(l.modulation);
        assert_eq!(l.settings[0].value, Value::from(3.0), "5 over a base of 2: a shift of 3");
        assert_eq!(l.abs_settings, vec![set(&[gain.0], "gain", 5.0)], "the absolute is kept");
        assert_eq!(describe(&l, &[], &top), ["math.multiply › gain: +3"], "its list reads the shift");
        // Arming shows the landed value; a change is recorded as a shift.
        let mut base = HashMap::new();
        collect_params(&top, &[], &mut base);
        assert!(put_settings(&mut top, &[], &l.settings, true));
        assert_eq!(top.get_node(gain).unwrap().params["gain"], Value::from(5.0));
        top.get_node_mut(gain).unwrap().params.insert("gain".into(), Value::from(6.0));
        let changes = changed_settings(&top, &[], &base, true);
        assert_eq!(changes[0].value, Value::from(4.0), "6 over 2: a shift of 4");
        restore_baseline(&mut top, &base);
        assert_eq!(top.get_node(gain).unwrap().params["gain"], Value::from(2.0), "the patch's own is back");
        // Off: the kept absolutes replace the shifts.
        toggle_modulation(&mut l, &top, &[], false);
        assert!(!l.modulation);
        assert_eq!(l.settings, vec![set(&[gain.0], "gain", 5.0)]);
        assert!(l.abs_settings.is_empty());
    }

    /// The badge's hover line for a tint: where the value stands, where the
    /// layer lands it, and the shift in brackets - a modulation layer part way
    /// on notes how far it is blended in.
    #[test]
    fn the_badge_line_shows_where_a_shift_lands() {
        let tint = |base: f64, value: f64, modulation: bool, level: f32| Tint {
            color: egui::Color32::WHITE,
            layer: "Aim".into(),
            module: "math.multiply".into(),
            key: "gain".into(),
            value: Value::from(value),
            modulation,
            level,
            base: Some(Value::from(base)),
            lo: None,
            hi: None,
            layer_id: "aa".into(),
            prefix: vec![],
            armed: false,
            own: None,
        };
        assert_eq!(tint_line(&tint(2.5, 0.5, true, 1.0)), "Aim: gain 2.5 → 3 (+0.5)");
        assert_eq!(tint_line(&tint(1.0, 2.0, true, 0.5)), "Aim: gain 1 → 2 (+2) · 50% in");
        assert_eq!(tint_line(&tint(1.0, 3.0, false, 0.5)), "Aim: gain 1 → 2 · 50% in");
        assert_eq!(tint_line(&tint(1.0, 3.0, false, 1.0)), "Aim: gain = 3");
        // The delta chip: the shift at full, what is live when part way in.
        assert_eq!(tint(2.5, 0.5, true, 1.0).shift_label().as_deref(), Some("+0.5"));
        assert_eq!(tint(1.0, 2.0, true, 0.5).shift_label().as_deref(), Some("+1"));
        assert_eq!(tint(1.0, 3.0, false, 0.5).shift_label(), None, "a plain layer shows no chip");
    }

    /// The dashed outline walks a closed rounded rect: 4 corner arcs of 6
    /// chords, and a perimeter near the true one.
    #[test]
    fn the_dashed_outline_is_a_closed_rounded_rect() {
        let pts = rounded_perimeter(egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(40.0, 20.0)), 6.0);
        assert_eq!(pts.first(), pts.last(), "a closed loop");
        assert_eq!(pts.len(), 4 * 7 + 1);
        let len: f32 = pts.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        let want = 2.0 * (40.0 - 12.0) + 2.0 * (20.0 - 12.0) + std::f32::consts::TAU * 6.0;
        assert!((len - want).abs() < 1.0, "sampled perimeter {len} vs {want}");
    }

    /// Two copies of one preset: the second's layers get ids of their own, and its
    /// cards follow them.
    #[test]
    fn a_second_copy_of_a_preset_gets_layers_of_its_own() {
        let p = egui::Pos2::ZERO;
        let card = |id: &str| {
            let mut inner: Snarl<NodeData> = Snarl::new();
            inner.insert_node(p, node("module.remapper", &[(
                "mappings",
                serde_json::json!([{ "in": ["btn_south"], "out": [format!("layer:{id}_toggle")] }]),
            )]));
            inner
        };
        let mut top: Snarl<NodeData> = Snarl::new();
        let a = top.insert_node(p, sub(card("cc"), vec![layer("cc", vec![])]));
        let b = top.insert_node(p, sub(card("cc"), vec![layer("cc", vec![])]));
        assert!(give_layers_own_ids(&[], &mut top));
        let id_of = |n: NodeId| top.get_node(n).unwrap().subpatch.as_ref().unwrap().layers[0].id.clone();
        let out_of = |n: NodeId| {
            let sp = top.get_node(n).unwrap().subpatch.as_ref().unwrap();
            let (_, card) = sp.snarl.nodes_ids_data().next().map(|(i, n)| (i, n.value.clone())).unwrap();
            card.params["mappings"][0]["out"][0].as_str().unwrap().to_string()
        };
        let (ia, ib) = (id_of(a), id_of(b));
        assert_ne!(ia, ib);
        assert_eq!(out_of(a), format!("layer:{ia}_toggle"));
        assert_eq!(out_of(b), format!("layer:{ib}_toggle"), "the card follows its layer");
        assert!(!give_layers_own_ids(&[], &mut top), "nothing clashes now");
    }

    /// Where a value sits on a control's band: linear over a narrow range, and
    /// logarithmically over a decade-wide one - Real World Scale's 0.01..50 puts
    /// its 1.0 default near the middle, where the knob draws it.
    #[test]
    fn the_band_maps_a_decade_range_logarithmically() {
        assert!((band_frac(0.5, 0.0, 1.0, false) - 0.5).abs() < 1e-6);
        assert!((band_frac(-1.0, -1.0, 1.0, false) - 0.0).abs() < 1e-6);
        assert!((band_frac(0.0, -1.0, 1.0, false) - 0.5).abs() < 1e-6);
        // ln(1/0.01) / ln(50/0.01) = ln 100 / ln 5000.
        let f = (100f64).ln() / (5000f64).ln();
        assert!((band_frac(1.0, 0.01, 50.0, true) - f as f32).abs() < 1e-5, "the base of the shift");
        assert!((band_frac(0.2, 0.01, 50.0, true) - ((20f64).ln() / (5000f64).ln()) as f32).abs() < 1e-5);
        assert!(band_frac(0.01, 0.01, 50.0, true) < 1e-6, "its bottom");
        assert!((band_frac(50.0, 0.01, 50.0, true) - 1.0).abs() < 1e-6, "its top");
        // A value outside the range clamps to the band's ends.
        assert!(band_frac(-5.0, 0.0, 1.0, false) <= 1e-6, "clamped low");
        assert!(band_frac(120.0, 0.0, 1.0, false) >= 1.0 - 1e-6, "clamped high");
    }

    /// A tint's blend, mirroring the engine: an int steps through the whole
    /// values as the layer comes on, and a list of numbers (a curve's points)
    /// eases elementwise - then runs back, so an edit of an eased list lands on
    /// the layer's own.
    #[test]
    fn a_tint_blends_like_the_engine_steps_and_eases() {
        let tint = |base: Value, value: Value, modulation: bool, level: f32| Tint {
            color: egui::Color32::WHITE,
            layer: "Aim".into(),
            module: "module.dropdown".into(),
            key: "selected_index".into(),
            value,
            modulation,
            level,
            base: Some(base),
            lo: None,
            hi: None,
            layer_id: "aa".into(),
            prefix: vec![],
            armed: false,
            own: None,
        };
        // An int (a dropdown choice) steps: 0 toward 3 lands on 1, 2, 3.
        let step = |w: f32| tint(Value::from(0i64), Value::from(3i64), false, w).blend();
        assert_eq!(step(0.0), Value::from(0i64));
        assert_eq!(step(0.2), Value::from(1i64), "a fifth in: the first step");
        assert_eq!(step(0.5), Value::from(2i64), "half in: the middle option");
        assert_eq!(step(1.0), Value::from(3i64), "on: the layer's");
        // A u64 (what a dropdown keeps) is read the same way.
        assert_eq!(tint(Value::from(0u64), Value::from(2u64), false, 0.5).blend(), Value::from(1i64));
        // A curve's points ease toward the layer's by the level.
        let own = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let layer_pts = serde_json::json!([[0.0, 1.0], [1.0, 0.0]]);
        let eased = tint(own.clone(), layer_pts.clone(), false, 0.5).blend();
        assert_eq!(eased, serde_json::json!([[0.0, 0.5], [1.0, 0.5]]), "half way between");
        // A modulation shift on an int steps over the base.
        assert_eq!(tint(Value::from(1i64), Value::from(2i64), true, 0.5).blend(), Value::from(2i64), "1 + 2*0.5 = 2");
        // A layer curve with other dots morphs, read off the patch's positions:
        // a dot standing under the layer's curve rides up to it.
        let own3 = serde_json::json!([[0.0, 0.0], [0.5, 0.0], [1.0, 1.0]]);
        let layer_straight = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let eased3 = tint(own3, layer_straight.clone(), false, 0.5).blend();
        assert_eq!(eased3.as_array().unwrap()[1], serde_json::json!([0.5, 0.25]), "half way to the layer's curve over that x");
        assert_eq!(tint(serde_json::json!([[0.0, 0.0], [0.5, 0.0], [1.0, 1.0]]), layer_straight, false, 1.0).blend(),
                   serde_json::json!([[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]]), "the layer's shape at the patch's dots");
        // The bends morph by their place along the list, keeping the patch's count.
        let biases = tint(Value::Array(vec![Value::from(0.0)]), Value::Array(vec![Value::from(0.4), Value::from(-0.4)]), false, 1.0).blend();
        assert_eq!(biases, serde_json::json!([0.4]), "the layer's first bend, at the patch's one place");
        // A modulation layer's list is an absolute value too: a fifth-in eased
        // curve, not a swap at half.
        let eased_mod = tint(
            serde_json::json!([[0.0, 0.0], [1.0, 1.0]]),
            serde_json::json!([[0.0, 1.0], [1.0, 0.0]]),
            true,
            0.5,
        ).blend();
        assert_eq!(eased_mod, serde_json::json!([[0.0, 0.5], [1.0, 0.5]]), "eased, as the engine's is");
        // A list of words stays binary.
        assert_eq!(tint(serde_json::json!(["a", "b"]), serde_json::json!(["a", "b", "c"]), false, 0.5).blend(),
                   serde_json::json!(["a", "b", "c"]), "at half, the layer's");
        assert_eq!(tint(serde_json::json!(["a", "b"]), serde_json::json!(["a", "b", "c"]), false, 0.4).blend(),
                   serde_json::json!(["a", "b"]), "under half, the patch's");
    }
}
