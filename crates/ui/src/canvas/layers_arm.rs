//! Editing a layer on a canvas: arming it, recording what changes, and putting
//! the patch's own settings back (see `crate::layers`).

use std::borrow::Cow;
use std::collections::HashMap;

use egui_snarl::Snarl;
use serde_json::Value;

use super::{Canvas, NodeData};
use crate::layers::{self, LayerAct, LayerScope};

/// A layer being edited: what to put back when editing stops.
pub(crate) struct ArmedLayer {
    pub(crate) scope: LayerScope,
    pub(crate) id: String,
    /// Every node's params in the layer's reach as they were before its settings
    /// went in, by path from the top canvas: the patch's own settings.
    baseline: HashMap<Vec<usize>, HashMap<String, Value>>,
    /// The canvas as it was, and its undo history: editing a layer is no step of
    /// the patch's, and nothing undone in the patch's history while editing could
    /// bring a layer's setting back into it.
    before: Snarl<NodeData>,
    undo: Vec<Snarl<NodeData>>,
    redo: Vec<Snarl<NodeData>>,
}

impl Canvas {
    /// The layer being edited: where it lives and its id.
    pub fn armed_layer(&self) -> Option<(&LayerScope, &str)> {
        self.armed.as_ref().map(|a| (&a.scope, a.id.as_str()))
    }

    /// Start editing layer `id` of `scope`: its settings go into the canvas, and
    /// what changes from here on is the layer's. Another layer being edited is
    /// finished first.
    pub fn arm_layer(&mut self, scope: LayerScope, id: &str) {
        self.disarm_layer();
        let Some(layer) = layers::layers_in(&self.layers, &self.snarl, &scope)
            .and_then(|ls| ls.iter().find(|l| l.id == id))
            .cloned()
        else {
            return;
        };
        let Some(reach) = layers::scope_snarl(&self.snarl, &scope) else { return };
        let mut baseline = HashMap::new();
        layers::collect_params(reach, scope.prefix(), &mut baseline);
        let before = self.undo_clone();
        let armed = ArmedLayer {
            id: layer.id.clone(),
            baseline,
            before,
            undo: std::mem::take(&mut self.undo_stack),
            redo: std::mem::take(&mut self.redo_stack),
            scope: scope.clone(),
        };
        layers::put_settings(&mut self.snarl, scope.prefix(), &layer.settings, layer.modulation);
        self.armed = Some(Box::new(armed));
        self.mutation_gen = self.mutation_gen.wrapping_add(1);
        self.sync_committed_fingerprint();
    }

    /// Stop editing: what changed is the layer's now, and the patch's own settings
    /// go back. Changes to the patch itself made meanwhile (a module added, a
    /// wire) stay, as one step to undo.
    pub fn disarm_layer(&mut self) {
        let Some(armed) = self.armed.take() else { return };
        let ArmedLayer { scope, id, baseline, before, undo, redo } = *armed;
        // A modulation layer records its changes as shifts from the patch's own
        // values, so editing it feels like editing the values themselves.
        let modulation = layers::layers_in(&self.layers, &self.snarl, &scope)
            .and_then(|ls| ls.iter().find(|l| l.id == id))
            .is_some_and(|l| l.modulation);
        let settings = layers::changed_settings(&self.snarl, scope.prefix(), &baseline, modulation);
        let views = layers::card_list_views(&self.snarl, &baseline);
        layers::restore_baseline(&mut self.snarl, &baseline);
        // Cards that switch layers are the patch's, whichever layer is being edited: one
        // made, changed or taken away meanwhile is so in the patch.
        layers::keep_switch_cards(&mut self.snarl, &views);
        if let Some(layer) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
            .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
        {
            layer.settings = settings;
        }
        self.undo_stack = undo;
        self.redo_stack = redo;
        let fingerprint = |s: &Snarl<NodeData>| serde_json::to_vec(s).unwrap_or_default();
        if fingerprint(&self.undo_clone()) != fingerprint(&before) {
            self.undo_stack.push(before);
            self.redo_stack.clear();
        }
        self.mutation_gen = self.mutation_gen.wrapping_add(1);
        self.sync_committed_fingerprint();
    }

    /// The canvas with the patch's own settings: what a save writes. The same as
    /// the canvas but while a layer is being edited.
    pub fn base_snarl(&self) -> Cow<'_, Snarl<NodeData>> {
        match &self.armed {
            None => Cow::Borrowed(&self.snarl),
            Some(a) => {
                let mut s = self.snarl.clone();
                layers::restore_baseline(&mut s, &a.baseline);
                // A sub-patch's layer is in the canvas: with what it has so far.
                if a.scope != LayerScope::Patch {
                    let modulation = layers::layers_in(&self.layers, &self.snarl, &a.scope)
                        .and_then(|ls| ls.iter().find(|l| l.id == a.id))
                        .is_some_and(|l| l.modulation);
                    let settings = layers::changed_settings(&self.snarl, a.scope.prefix(), &a.baseline, modulation);
                    let mut none = Vec::new();
                    if let Some(l) = layers::layers_in_mut(&mut none, &mut s, &a.scope)
                        .and_then(|ls| ls.iter_mut().find(|l| l.id == a.id))
                    {
                        l.settings = settings;
                    }
                }
                Cow::Owned(s)
            }
        }
    }

    /// The patch's layers as a save writes them: with the settings the one being
    /// edited has so far.
    pub fn saved_layers(&self) -> Vec<layers::Layer> {
        let mut out = self.layers.clone();
        if let Some(a) = self.armed.as_ref().filter(|a| a.scope == LayerScope::Patch) {
            if let Some(l) = out.iter_mut().find(|l| l.id == a.id) {
                l.settings = layers::changed_settings(&self.snarl, &[], &a.baseline, l.modulation);
            }
        }
        out
    }

    /// What the layers on screen change, to tint: the ones on (`active`, in the
    /// order they came on, with their analog `levels`), the one a chip previews,
    /// and the one being edited on top - its changes so far. A shown layer's
    /// values blend by its live level, so a module previews a trigger
    /// half-pulled at half its change.
    pub fn layer_tints(&self, active: &[String], levels: &[(String, f32)], preview: Option<&str>) -> layers::LayerTints {
        let mut tints = layers::LayerTints::default();
        let all = layers::all_layers(&self.layers, &self.snarl);
        let armed = self.armed.as_ref().map(|a| a.id.as_str());
        let empty: HashMap<Vec<usize>, HashMap<String, Value>> = HashMap::new();
        let shown = active.iter().map(String::as_str)
            .chain(preview)
            .filter(|id| Some(*id) != armed);
        for id in shown {
            if let Some((scope, _, index, l)) = all.iter().find(|(_, _, _, l)| l.id == id) {
                let color = layers::layer_color(l, *index);
                // A layer a card holds blends by its live level; a chip previewing
                // one that is not on shows it whole.
                let level = if active.contains(&id.to_string()) {
                    levels.iter().find(|(i, _)| i == id).map(|(_, v)| *v).unwrap_or(1.0)
                } else {
                    1.0
                };
                tints.add(&self.snarl, scope.prefix(), &l.id, &layers::layer_label(l), color, &l.settings, false, l.modulation, level, &empty);
            }
        }
        if let Some(a) = self.armed.as_ref() {
            if let Some((_, _, index, l)) = all.iter().find(|(_, _, _, l)| l.id == a.id) {
                let changes = layers::changed_settings(&self.snarl, a.scope.prefix(), &a.baseline, l.modulation);
                let color = layers::layer_color(l, *index);
                tints.add(&self.snarl, a.scope.prefix(), &l.id, &layers::layer_label(l), color, &changes, true, l.modulation, 1.0, &a.baseline);
            }
        }
        tints
    }

    /// A value a layer showed was edited where it showed (`layers::hide_layer_values`): it
    /// is the layer's new value. `prefix` is the path to the layer's own canvas, `path`
    /// the node's from the top.
    pub fn edit_layer_value(&mut self, layer_id: &str, prefix: &[usize], path: &[usize], key: &str, value: serde_json::Value) {
        let scope = if prefix.is_empty() { LayerScope::Patch } else { LayerScope::SubPatch(prefix.to_vec()) };
        let Some(rel) = path.strip_prefix(prefix) else { return };
        // The module's own value for the param - its default when the node omits
        // it - is the base: a modulation layer stores the shift from it, and any
        // layer's analog blend starts from it.
        let modulation = layers::layers_in(&self.layers, &self.snarl, &scope)
            .and_then(|ls| ls.iter().find(|l| l.id == layer_id))
            .is_some_and(|l| l.modulation);
        let base = layers::node_at(&self.snarl, path).and_then(|n| layers::base_of(n, key));
        let (value, base) = if modulation && !value.is_null() {
            let shift = layers::shift_of(base.as_ref(), &value);
            (shift, base.filter(|b| *b != value))
        } else {
            let base = base.filter(|b| *b != value);
            (value, base)
        };
        let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
            .and_then(|ls| ls.iter_mut().find(|l| l.id == layer_id))
        else {
            return;
        };
        let at = l.settings.iter().position(|s| s.path == rel && s.key == key);
        match (at, value.is_null()) {
            // `null`: the layer no longer changes it.
            (Some(i), true) => { l.settings.remove(i); }
            (None, true) => return,
            (Some(i), false) if l.settings[i].value == value && l.settings[i].base == base => return,
            (Some(i), false) => { l.settings[i].value = value; l.settings[i].base = base; }
            (None, false) => l.settings.push(layers::LayerSetting { path: rel.to_vec(), key: key.to_string(), value, base }),
        }
        self.mutation_gen = self.mutation_gen.wrapping_add(1);
    }

    /// Give every card an id of its own (`layers::give_cards_ids`): a layer names cards by
    /// it. Not an undo step: the card was the step.
    pub fn give_cards_ids(&mut self) -> bool {
        let changed = layers::give_cards_ids(&mut self.snarl);
        if changed {
            self.mutation_gen = self.mutation_gen.wrapping_add(1);
            self.sync_committed_fingerprint();
        }
        changed
    }

    /// Bring every Layer Activator in the canvas (top level and any sub-patch) in
    /// step with the layers of the canvas it sits on: rows and input pins for layers
    /// that appeared, pins and wires taken away for layers that went. This runs from
    /// the app's update loop (next to `give_layers_own_ids` / `give_cards_ids`) rather
    /// than from the body, so it can bump `mutation_gen` on the frame a layer changed
    /// — a change made during the body with no user input in that frame wouldn't reach
    /// an open sub-patch editor's write-back, and the rows would churn without ever
    /// persisting. One bump for the whole pass, like `give_cards_ids`.
    pub(crate) fn sync_layer_activators(&mut self) -> bool {
        // Owned first: the scope's layers, by canvas prefix, and every activator node's
        // (containing canvas prefix, node id). Then mutate, with no snarl borrow held.
        let mut scopes: HashMap<Vec<usize>, Vec<(String, String)>> = HashMap::new();
        for (scope, _place, _index, l) in layers::all_layers(&self.layers, &self.snarl) {
            scopes
                .entry(scope.prefix().to_vec())
                .or_default()
                .push((l.id.clone(), layers::layer_label(l)));
        }
        let mut nodes: Vec<(Vec<usize>, egui_snarl::NodeId)> = Vec::new();
        collect_activator_nodes(&self.snarl, &[], &mut nodes);

        let mut changed = false;
        for (prefix, node_id) in nodes {
            let empty: &[(String, String)] = &[];
            let here = scopes.get(&prefix).map(|v| &v[..]).unwrap_or(empty);
            let Some(snarl) = subpatch_snarl_mut(&mut self.snarl, &prefix) else { continue };
            if crate::canvas::viewer::simple_bodies::sync_layer_activator_rows(snarl, node_id, here) {
                changed = true;
            }
        }
        if changed {
            self.mutation_gen = self.mutation_gen.wrapping_add(1);
            self.sync_committed_fingerprint();
        }
        changed
    }

    /// What each layer of `scope` changes, a line per setting, for its chip.
    pub fn layer_details(&self, scope: &LayerScope) -> Vec<Vec<String>> {
        let Some(ls) = layers::layers_in(&self.layers, &self.snarl, scope) else { return Vec::new() };
        ls.iter().map(|l| {
            match self.armed.as_ref().filter(|a| a.id == l.id && a.scope == *scope) {
                Some(a) => {
                    let now = layers::Layer {
                        settings: layers::changed_settings(&self.snarl, scope.prefix(), &a.baseline, l.modulation),
                        ..l.clone()
                    };
                    layers::describe(&now, scope.prefix(), &self.snarl)
                }
                None => layers::describe(l, scope.prefix(), &self.snarl),
            }
        }).collect()
    }

    /// Do `act` to a layer of `scope`, from its chip.
    pub fn layer_act(&mut self, scope: LayerScope, act: LayerAct) {
        let editing = |c: &Canvas, id: &str| c.armed_layer().is_some_and(|(s, a)| *s == scope && a == id);
        let edits = !matches!(act, LayerAct::Switch { .. });
        match act {
            LayerAct::Switch { id, on } => flexinput_engine::request_layer(&id, on),
            LayerAct::Arm(id) => self.arm_layer(scope.clone(), &id),
            LayerAct::Disarm => self.disarm_layer(),
            LayerAct::Add => {
                let Some(ls) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope) else { return };
                let name = layers::fresh_name(ls);
                ls.push(layers::Layer { id: flexinput_core::layers::new_layer_id(), name, ..Default::default() });
            }
            LayerAct::Rename { id, name } => {
                if let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
                    .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
                {
                    l.name = name;
                }
            }
            LayerAct::Recolor { id, color } => {
                if let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
                    .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
                {
                    l.color = Some(color);
                }
            }
            LayerAct::SetIcon { id, icon } => {
                if let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
                    .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
                {
                    l.icon = icon;
                }
            }
            LayerAct::SetModulation { id, on } => {
                // The shifts are taken against the patch's own settings, not
                // what the canvas shows while a layer is armed. Scoped so the
                // borrow of the canvas ends before the mutable one below.
                let top = self.base_snarl().into_owned();
                let prefix = scope.prefix().to_vec();
                if let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
                    .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
                {
                    layers::toggle_modulation(l, &top, &prefix, on);
                }
            }
            LayerAct::Clear(id) => {
                if editing(self, &id) {
                    // Back to the patch's own settings, still editing.
                    if let Some(a) = self.armed.as_ref() {
                        let baseline = a.baseline.clone();
                        layers::restore_baseline(&mut self.snarl, &baseline);
                    }
                }
                if let Some(l) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope)
                    .and_then(|ls| ls.iter_mut().find(|l| l.id == id))
                {
                    l.settings.clear();
                }
            }
            LayerAct::Delete(id) => {
                if editing(self, &id) {
                    self.disarm_layer();
                }
                flexinput_engine::request_layer(&id, false);
                if let Some(ls) = layers::layers_in_mut(&mut self.layers, &mut self.snarl, &scope) {
                    ls.retain(|l| l.id != id);
                }
            }
        }
        // The patch changed: the crash-recovery save picks it up, and an open
        // editor of a sub-patch (whose layers are in its node) reloads.
        if edits {
            self.mutation_gen = self.mutation_gen.wrapping_add(1);
        }
    }
}

/// Every `module.layer_activator` node in `snarl` and the sub-patches under it,
/// as (the prefix of the canvas that holds it, its id in that canvas). The prefix
/// is the node ids from the top canvas down to the sub-patch the activator sits
/// on — empty for a top-level activator — and so keys the layer list of the
/// canvas it belongs to (`layers::all_layers`' scope prefixes).
fn collect_activator_nodes(
    snarl: &Snarl<NodeData>,
    prefix: &[usize],
    out: &mut Vec<(Vec<usize>, egui_snarl::NodeId)>,
) {
    for (id, node) in snarl.nodes_ids_data() {
        if node.value.module_id == flexinput_core::layers::LAYER_ACTIVATOR_MODULE {
            out.push((prefix.to_vec(), id));
        }
        if let Some(sp) = node.value.subpatch.as_ref() {
            let mut down = prefix.to_vec();
            down.push(id.0);
            collect_activator_nodes(&sp.snarl, &down, out);
        }
    }
}

/// The inner snarl the node ids `path` lead to, from `top`. An empty path is the
/// top snarl itself. Borrowed mutably, for `sync_layer_activator_rows`.
fn subpatch_snarl_mut<'a>(top: &'a mut Snarl<NodeData>, path: &[usize]) -> Option<&'a mut Snarl<NodeData>> {
    let mut snarl = top;
    for &id in path {
        snarl = &mut snarl.get_node_mut(egui_snarl::NodeId(id))?.subpatch.as_mut()?.snarl;
    }
    Some(snarl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{Layer, LayerSetting};
    use egui_snarl::{InPinId, OutPinId};
    use flexinput_core::{PinDescriptor, SignalType};

    fn gain_node(v: f64) -> NodeData {
        NodeData {
            module_id: "math.multiply".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: [("gain".to_string(), Value::from(v))].into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    fn gain(c: &Canvas, s: &Snarl<NodeData>, n: egui_snarl::NodeId) -> f64 {
        let _ = c;
        s.get_node(n).unwrap().params["gain"].as_f64().unwrap()
    }

    fn knob_node(v: f64) -> NodeData {
        NodeData {
            module_id: "module.knob".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: [("value".to_string(), Value::from(v))].into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    /// The base a shift blends from is the value that is there now, as the
    /// engine's `blend_value` has it: the patch's RWS moved to 1.91 after the
    /// shift of -0.8 was taken over the default 1.0, and a preview computed from
    /// the stale recorded base landed on 0.2 - where the engine lands on 1.11.
    /// A control that echoes what it shows then records `0.2 - 1.91 = -1.71`
    /// as the new shift: the drift. Blending from the live value keeps the
    /// preview, the armed canvas, and the engine on the same number.
    #[test]
    fn a_shift_blends_from_the_value_that_is_there_now() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let mut rws = crate::canvas::node::NodeData::from(
            &flexinput_modules::all_modules().into_iter().map(|r| r.descriptor).find(|d| d.id == "processing.rws").expect("registered"),
        );
        // The patch set RWS to 1.91: the node carries the param now.
        rws.params.insert("rws".into(), Value::from(1.91));
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), rws);
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            // The shift and the base it was taken from, recorded when the node
            // still omitted the param.
            settings: vec![LayerSetting { path: vec![n.0], key: "rws".into(), value: Value::from(-0.8), base: Some(Value::from(1.0)) }],
            ..Default::default()
        });
        let t = c.layer_tints(&["aa".into()], &[], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.base.as_ref().and_then(|v| v.as_f64()), Some(1.91), "the node's own value, not the stale recorded base");
        assert!((tint.blend().as_f64().unwrap() - 1.11).abs() < 1e-9, "where the engine lands");
        assert_eq!(tint.shift_label().as_deref(), Some("-0.8"), "and the shift it adds reads the same");
        // The round trip that drifted: the control shows the blend, and gives the
        // same number back. The shift is measured off the node's own 1.91, so it
        // is the shift it already holds - and no edit lands on the layer.
        layers::publish_tints(&ctx, t);
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("the blend to show");
        assert!((node.params["rws"].as_f64().unwrap() - 1.11).abs() < 1e-9);
        node.params.insert("rws".into(), Value::from(1.11));
        layers::hide_layer_values(&ctx, node, shown);
        assert!(layers::take_layer_edits(&ctx).is_empty(), "echoing the shown value is no edit: the shift can't drift");
        assert_eq!(node.params["rws"], Value::from(1.91), "the patch keeps its own");
    }

    /// Arming and closing a modulation layer is stable: the armed canvas lands on
    /// the same number the preview showed, and closing with nothing edited
    /// re-measures the same shift - against the node's own value, and (for a
    /// param the node omits) the recorded base - never off the bare shift.
    #[test]
    fn arming_a_modulation_layer_never_drifts_its_shift() {
        let mut c = Canvas::default();
        let mut rws = crate::canvas::node::NodeData::from(
            &flexinput_modules::all_modules().into_iter().map(|r| r.descriptor).find(|d| d.id == "processing.rws").expect("registered"),
        );
        rws.params.insert("rws".into(), Value::from(1.91));
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), rws);
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            settings: vec![LayerSetting { path: vec![n.0], key: "rws".into(), value: Value::from(-0.8), base: Some(Value::from(1.0)) }],
            ..Default::default()
        });
        c.arm_layer(LayerScope::Patch, "aa");
        assert!((c.snarl.get_node(n).unwrap().params["rws"].as_f64().unwrap() - 1.11).abs() < 1e-9, "the armed canvas lands where the preview does");
        c.disarm_layer();
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.8), "closing with nothing edited: the same shift");
        assert_eq!(c.snarl.get_node(n).unwrap().params["rws"], Value::from(1.91), "the patch keeps its own");
        // A second cycle: the shift re-measured off the base the armed canvas
        // landed on is the shift it holds; the drift added (recorded base - own
        // value) to the shift every cycle.
        c.arm_layer(LayerScope::Patch, "aa");
        c.disarm_layer();
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.8), "no drift after another cycle");
    }

    /// A shift on a param the node omits keeps the recorded base as the number
    /// it starts from - and arming it lands on the same number, not the bare
    /// shift.
    #[test]
    fn a_shift_on_an_omitted_param_keeps_its_recorded_base() {
        let mut c = Canvas::default();
        let mut rws = crate::canvas::node::NodeData::from(
            &flexinput_modules::all_modules().into_iter().map(|r| r.descriptor).find(|d| d.id == "processing.rws").expect("registered"),
        );
        rws.params.remove("rws");
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), rws);
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            settings: vec![LayerSetting { path: vec![n.0], key: "rws".into(), value: Value::from(-0.8), base: Some(Value::from(1.0)) }],
            ..Default::default()
        });
        let t = c.layer_tints(&["aa".into()], &[], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.base.as_ref().and_then(|v| v.as_f64()), Some(1.0), "the recorded base: the node has no value of its own");
        assert!((tint.blend().as_f64().unwrap() - 0.2).abs() < 1e-9);
        c.arm_layer(LayerScope::Patch, "aa");
        assert!((c.snarl.get_node(n).unwrap().params["rws"].as_f64().unwrap() - 0.2).abs() < 1e-9, "the armed canvas lands on the preview, not the bare shift");
        c.disarm_layer();
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.8), "the shift closes unchanged");
        assert!(c.snarl.get_node(n).unwrap().params.get("rws").is_none(), "the param the node omitted is omitted again");
    }

    fn dropdown_node(at: u64) -> NodeData {
        NodeData {
            module_id: "module.dropdown".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("shift", SignalType::Float).optional()],
            outputs: vec![PinDescriptor::new("out", SignalType::Any)],
            params: [
                ("options".to_string(), serde_json::json!(["Alpha", "Beta", "Gamma", "Delta"])),
                ("selected_index".to_string(), Value::from(at)),
            ].into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    /// Editing a layer: its settings show while armed, what changes is the layer's,
    /// a save meanwhile gets the patch's own, and the patch gets them back after.
    #[test]
    fn editing_a_layer_never_touches_the_patch() {
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Aim".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.5) , base: None}],
            ..Default::default()
        });
        c.arm_layer(LayerScope::Patch, "aa");
        assert_eq!(gain(&c, &c.snarl, n), 0.5, "the layer's setting shows while editing");
        c.snarl.get_node_mut(n).unwrap().params.insert("gain".into(), Value::from(0.25));
        assert_eq!(gain(&c, &c.base_snarl(), n), 1.0, "a save gets the patch's own");
        assert_eq!(c.saved_layers()[0].settings[0].value, Value::from(0.25), "and the layer as it is so far");
        c.disarm_layer();
        assert_eq!(gain(&c, &c.snarl, n), 1.0, "the patch's own setting is back");
        assert_eq!(c.layers[0].settings, vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.25), base: Some(Value::from(1.0)) }]);
        assert!(c.undo_stack.is_empty(), "editing a layer is no step of the patch's");
    }

    /// What a layer on changes is tinted in its colour; while it's edited, what it
    /// changes so far.
    #[test]
    fn what_a_layer_changes_is_tinted_in_its_colour() {
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Aim".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.5) , base: None}],
            color: Some([10, 20, 30]),
            ..Default::default()
        });
        assert!(c.layer_tints(&[], &[], None).nodes.is_empty(), "off: nothing to tint");
        let t = c.layer_tints(&["aa".into()], &[], None);
        let (module, list) = t.node(&[n.0]).expect("the module it changes");
        assert_eq!(module, "math.multiply");
        assert_eq!((list[0].key.as_str(), list[0].color), ("gain", eframe::egui::Color32::from_rgb(10, 20, 30)));
        assert!(c.layer_tints(&[], &[], Some("aa")).node(&[n.0]).is_some(), "a chip under the pointer previews it");
        c.arm_layer(LayerScope::Patch, "aa");
        c.snarl.get_node_mut(n).unwrap().params.insert("gain".into(), Value::from(0.25));
        let t = c.layer_tints(&[], &[], None);
        assert_eq!(t.node(&[n.0]).unwrap().1[0].value, Value::from(0.25), "being edited: as it is now");
        assert_eq!(c.layer_details(&LayerScope::Patch), vec![vec![" › gain: 0.25".to_string()]]);
    }

    /// A layer on shows its value in the module while it's drawn, and an edit made there
    /// goes to the layer; the patch keeps its own.
    #[test]
    fn a_value_a_layer_shows_is_edited_into_the_layer() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.5) , base: None}],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("a value to show");
        assert_eq!(node.params["gain"], Value::from(0.5), "drawn with the layer's value");
        node.params.insert("gain".into(), Value::from(0.75));
        layers::hide_layer_values(&ctx, node, shown);
        assert_eq!(gain(&c, &c.snarl, n), 1.0, "the patch keeps its own");
        for (layer, prefix, path, key, value) in layers::take_layer_edits(&ctx) {
            c.edit_layer_value(&layer, &prefix, &path, &key, value);
        }
        assert_eq!(c.layers[0].settings[0].value, Value::from(0.75), "the edit is the layer's");
    }

    /// A modulation shift on a param the node omits (the module's default) is
    /// taken against that default, not the bare value: the RWS scale at 1.0
    /// moved to 0.2 is a shift of -0.8, and the badge reads "1 → 0.2 (-0.8)".
    #[test]
    fn a_shift_on_a_defaulted_param_is_taken_against_the_default() {
        let p = eframe::egui::pos2(0.0, 0.0);
        let mut c = Canvas::default();
        let mut rws = crate::canvas::node::NodeData::from(
            &flexinput_modules::all_modules().into_iter().map(|r| r.descriptor).find(|d| d.id == "processing.rws").expect("registered"),
        );
        // The node leaves `rws` out: a node keeps no param at its module's
        // default, and the RWS engine reads `params.get("rws").unwrap_or(1.0)`.
        rws.params.remove("rws");
        let n = c.snarl.insert_node(p, rws);
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Layer 1".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "rws".into(), value: Value::from(0.2), ..Default::default() }],
            ..Default::default()
        });
        // The preview blends from the default: the layer lands on 0.2.
        let t = c.layer_tints(&["aa".into()], &[], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.base, Some(Value::from(1.0)), "the table's default rides as the base");
        assert!((tint.blend().as_f64().unwrap() - 0.2).abs() < 1e-9);
        assert_eq!(layers::tint_line(tint), "Layer 1: rws = 0.2", "an absolute layer sets the value");
        // Turning modulation on turns 0.2 into a shift of -0.8 over the default,
        // and the badge reads the change - not the landed number.
        c.layer_act(LayerScope::Patch, LayerAct::SetModulation { id: "aa".into(), on: true });
        let s = &c.layers[0].settings[0];
        assert_eq!(s.value, Value::from(-0.8), "0.2 over the default 1: a shift of -0.8");
        assert_eq!(s.base, Some(Value::from(1.0)));
        let t = c.layer_tints(&["aa".into()], &[], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.blend().as_f64().unwrap(), 1.0 + -0.8, "the same base the shift was taken from");
        assert_eq!(layers::tint_line(tint), "Layer 1: rws 1 → 0.2 (-0.8)");
        assert_eq!(tint.shift_label().as_deref(), Some("-0.8"));
    }

    /// A modulation shift on a dial: the knob keeps its own value (its dot is
    /// where the patch sets it) and the shift is handed to the widget as a hint -
    /// the base and where it lands - for it to draw the line from the dot.
    #[test]
    fn a_shift_on_a_dial_lands_on_a_hint_not_on_the_knob() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), knob_node(0.4));
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            settings: vec![LayerSetting { path: vec![n.0], key: "value".into(), value: Value::from(0.3), base: Some(Value::from(0.4)) }],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        assert!(layers::show_layer_values(&ctx, &[n.0], node).is_none(), "the dial shows its own value");
        assert_eq!(node.params["value"], Value::from(0.4), "the dial is not turned");
        let hints = layers::mod_hints(&ctx, n.0);
        assert_eq!(hints.len(), 1, "the widget gets the shift to draw");
        assert_eq!(hints[0].0, "value");
        assert_eq!(hints[0].1.base, 0.4);
        assert!((hints[0].1.landed - 0.7).abs() < 1e-9, "0.4 + 0.3");
        // Part way on, the line runs part way: the landed end fades in with the level.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        layers::show_layer_values(&ctx, &[n.0], node);
        let h = &layers::mod_hints(&ctx, n.0)[0].1;
        assert!((h.landed - 0.55).abs() < 1e-9, "half the shift from the dot");
        // A plain (absolute) layer is different: it does set the value the dial shows.
        let mut c2 = Canvas::default();
        let m = c2.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), knob_node(0.4));
        c2.layers.push(Layer {
            id: "bb".into(),
            settings: vec![LayerSetting { path: vec![m.0], key: "value".into(), value: Value::from(0.8), base: None }],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c2.layer_tints(&["bb".into()], &[], None));
        let node = c2.snarl.get_node_mut(m).unwrap();
        let shown = layers::show_layer_values(&ctx, &[m.0], node).expect("an absolute value to show");
        assert_eq!(node.params["value"], Value::from(0.8), "an absolute layer turns the dial");
        layers::hide_layer_values(&ctx, node, shown);
        assert_eq!(node.params["value"], Value::from(0.4), "the patch's own is back");
    }

    /// A modulation shift on a list: the option the module was set to stays drawn,
    /// and the shift is handed to the widget as a hint - the base option and the
    /// one it lands on - for it to mark the line between the two.
    #[test]
    fn a_shift_on_a_list_lands_on_a_hint_not_on_the_option() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), dropdown_node(0));
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            settings: vec![LayerSetting { path: vec![n.0], key: "selected_index".into(), value: Value::from(2i64), base: Some(Value::from(0i64)) }],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        assert!(layers::show_layer_values(&ctx, &[n.0], node).is_none(), "the list shows its own option");
        assert_eq!(node.params["selected_index"], Value::from(0u64), "the list is not moved");
        let hints = layers::mod_hints(&ctx, n.0);
        assert_eq!(hints.len(), 1, "the widget gets the shift to draw");
        assert_eq!(hints[0].0, "selected_index");
        assert_eq!(hints[0].1.base, 0.0);
        assert_eq!(hints[0].1.landed, 2.0, "option 0 with a shift of two: option 2");
        // Half on, the line has travelled one option: ints step, they do not half.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        layers::show_layer_values(&ctx, &[n.0], node);
        assert_eq!(layers::mod_hints(&ctx, n.0)[0].1.landed, 1.0, "half the shift: one option");
    }

    /// A layer's curve is not written into the module: the module draws its own
    /// shape and keeps its own dots to drag. The layer's change is drawn over it -
    /// the shape it morphs toward by the level (`curve_tint`) - and the live dot
    /// rides that line.
    #[test]
    fn a_layer_curve_is_drawn_over_the_module_not_in_it() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let own = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let curve = NodeData {
            module_id: "module.response_curve".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: [("points".to_string(), own.clone())].into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        };
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), curve);
        c.layers.push(Layer {
            id: "aa".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "points".into(), value: serde_json::json!([[0.0, 1.0], [1.0, 0.0]]), base: None }],
            ..Default::default()
        });
        // Half way on: the module keeps its own curve, and the morph is the line
        // halfway between.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        assert!(layers::show_layer_values(&ctx, &[n.0], node).is_none(), "a curve is not written into the module");
        assert_eq!(node.params["points"], own, "its own shape stands, dots and all, and stays editable");
        let (lp, _, _) = layers::curve_tint(&ctx, n.0, &own_pts(&own), &[]).expect("the morph");
        assert_eq!(lp, vec![[0.0, 0.5], [1.0, 0.5]], "half way between");
    }

    /// The coloured line morphs between the two shapes exactly: at full on it is
    /// the layer's curve - its dots and its bends, however different from the
    /// patch's - and barely on it is still the patch's own, sampling as the two
    /// curves' samples lerped at every x in between.
    #[test]
    fn the_layer_line_morphs_exactly_between_the_shapes() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        // The patch: two dots and one bend. The layer: three dots and two bends.
        let own = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let own_b = serde_json::json!([0.3]);
        let layer = serde_json::json!([[0.0, 0.0], [0.5, 1.0], [1.0, 1.0]]);
        let layer_b = serde_json::json!([0.5, -0.5]);
        let curve = NodeData {
            module_id: "module.response_curve".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: [("points".to_string(), own.clone()), ("biases".to_string(), own_b.clone())].into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        };
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), curve);
        c.layers.push(Layer {
            id: "aa".into(),
            settings: vec![
                LayerSetting { path: vec![n.0], key: "points".into(), value: layer.clone(), base: None },
                LayerSetting { path: vec![n.0], key: "biases".into(), value: layer_b.clone(), base: None },
            ],
            ..Default::default()
        });
        // Full on: the coloured line is exactly the layer's shape.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 1.0)], None));
        let (lp, lb, _) = layers::curve_tint(&ctx, n.0, &own_pts(&own), &nums(&own_b)).expect("the layer's shape");
        assert_eq!(lp, own_pts(&layer), "the layer's dots, whole");
        assert_eq!(lb, nums(&layer_b), "and its bends");
        // Barely on: still the patch's shape, read at the layer's extra dot too:
        // the patch's bend lifts its middle to 0.8, and the layer's dot barely
        // pulls at it.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.01)], None));
        let (lp, lb, _) = layers::curve_tint(&ctx, n.0, &own_pts(&own), &nums(&own_b)).expect("nearly the patch's shape");
        let at = |x: f32| lp.iter().position(|p| (p[0] - x).abs() < 1e-6).map(|i| lp[i][1]);
        assert!((at(0.5).unwrap() - 0.802).abs() < 1e-3, "the layer's dot barely off the patch's bent curve: {lp:?}");
        // The patch's one bend splits across the two new segments (a bent segment
        // halved keeps a quarter of its bend each), and the layer's barely shows.
        assert!((lb[0] - 0.0793).abs() < 1e-3 && (lb[1] - 0.0693).abs() < 1e-3, "the bends morph from the patch's: {lb:?}");
        // Half way: both curves' dots stand, and the line samples as the two
        // curves' samples lerped - the transition is the shape, not a sketch.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None));
        let (lp, lb, _) = layers::curve_tint(&ctx, n.0, &own_pts(&own), &nums(&own_b)).expect("the morph");
        assert_eq!(lp.len(), 3, "the dots of both curves");
        let (ap, ab) = (own_pts(&own), nums(&own_b));
        let (cp, cb) = (own_pts(&layer), nums(&layer_b));
        for x in [0.05f32, 0.2, 0.35, 0.6, 0.8, 0.95] {
            let want = flexinput_engine::sample_curve(&ap, x, &ab) * 0.5 + flexinput_engine::sample_curve(&cp, x, &cb) * 0.5;
            let got = flexinput_engine::sample_curve(&lp, x, &lb);
            assert!((got - want).abs() < 1e-4, "at x={x}: morph {got} vs lerped samples {want}");
        }
    }

    /// A layer in modulation mode morphs a curve exactly like a plain one (a
    /// list's setting is absolute there, a shift has no meaning for it), while
    /// its numbers fade by the level as usual.
    #[test]
    fn a_modulation_layer_morphs_a_curve_like_a_plain_one() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let own = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let curve = NodeData {
            module_id: "module.response_curve".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![PinDescriptor::new("in", SignalType::Float)],
            outputs: vec![PinDescriptor::new("out", SignalType::Float)],
            params: [("points".to_string(), own.clone()), ("rws".to_string(), Value::from(1.91))]
                .into_iter().collect(),
            subpatch: None,
            extra: Default::default(),
        };
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), curve);
        c.layers.push(Layer {
            id: "aa".into(),
            modulation: true,
            settings: vec![
                LayerSetting { path: vec![n.0], key: "points".into(), value: serde_json::json!([[0.0, 1.0], [1.0, 0.0]]), base: None },
                LayerSetting { path: vec![n.0], key: "rws".into(), value: Value::from(-0.8), base: Some(Value::from(1.91)) },
            ],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        layers::show_layer_values(&ctx, &[n.0], node).expect("the eased number to show");
        assert_eq!(node.params["points"], own, "the module's curve stands");
        assert!((node.params["rws"].as_f64().unwrap() - 1.51).abs() < 1e-9, "half the shift: 1.91 - 0.4");
        let (lp, _, _) = layers::curve_tint(&ctx, n.0, &own_pts(&own), &[]).expect("the morph");
        assert_eq!(lp, vec![[0.0, 0.5], [1.0, 0.5]], "the curve morphs half way, like the number");
    }

    /// A saved curve as control points, for the assertions.
    fn own_pts(v: &serde_json::Value) -> Vec<[f32; 2]> {
        v.as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap() as f32, p[1].as_f64().unwrap() as f32]).collect()
    }

    fn nums(v: &serde_json::Value) -> Vec<f32> {
        v.as_array().unwrap().iter().map(|b| b.as_f64().unwrap() as f32).collect()
    }

    /// An analog layer part way on shows its values part way blended - live, at
    /// the level the engine reports - and an edit made on the blended value
    /// records the layer's full value.
    #[test]
    fn an_analog_layer_blends_its_values_live() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Aim".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(3.0) , base: None}],
            ..Default::default()
        });
        // Half way on: the tint carries the level and the control shows the blend.
        let t = c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.level, 0.5, "the level rides through");
        assert_eq!(tint.blend(), Value::from(2.0), "1 + (3 - 1) * 0.5");
        layers::publish_tints(&ctx, t);
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("a blended value");
        assert_eq!(node.params["gain"].as_f64().unwrap(), 2.0, "drawn half in");
        // An edit made on the blended value is the layer's full value at 1.0.
        node.params.insert("gain".into(), Value::from(2.5));
        layers::hide_layer_values(&ctx, node, shown);
        for (layer, prefix, path, key, value) in layers::take_layer_edits(&ctx) {
            c.edit_layer_value(&layer, &prefix, &path, &key, value);
        }
        assert_eq!(c.layers[0].settings[0].value, Value::from(4.0), "2.5 at half in: the layer's 4.0");
        assert_eq!(gain(&c, &c.snarl, n), 1.0, "the patch keeps its own");
        // A preview (a chip under the pointer) is full: the layer shown whole.
        let t = c.layer_tints(&[], &[("aa".into(), 0.5)], Some("aa"));
        assert_eq!(t.node(&[n.0]).unwrap().1[0].level, 1.0, "a preview is full, not half");
    }

    /// A modulation layer part way on: the control shows the shift scaled by
    /// the level, and an edit there records the full shift.
    #[test]
    fn a_modulation_layer_blends_its_shift_live() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Aim".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(2.0) , base: None}],
            modulation: true,
            ..Default::default()
        });
        let t = c.layer_tints(&["aa".into()], &[("aa".into(), 0.5)], None);
        let tint = &t.node(&[n.0]).unwrap().1[0];
        assert_eq!(tint.blend(), Value::from(2.0), "1 + 2 * 0.5");
        assert_eq!(tint.shift_label().as_deref(), Some("+1"), "half of +2 is live");
        layers::publish_tints(&ctx, t);
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("a blended value");
        node.params.insert("gain".into(), Value::from(3.0));
        layers::hide_layer_values(&ctx, node, shown);
        for (layer, prefix, path, key, value) in layers::take_layer_edits(&ctx) {
            c.edit_layer_value(&layer, &prefix, &path, &key, value);
        }
        // 3.0 shown at half in: the full shift is (3 - 1) / 0.5 = 4.
        assert_eq!(c.layers[0].settings[0].value, Value::from(4.0));
    }

    /// A modulation layer on shows the value its shift lands on over the module's
    /// own, and an edit made there goes back to the layer as a shift; the patch
    /// keeps its own. Enabling and disabling the mode converts in place.
    #[test]
    fn a_modulation_layer_shows_what_it_shifts_to() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            name: "Aim".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.5) , base: None}],
            ..Default::default()
        });
        // Enabling: 0.5 over the patch's own 1.0 is a shift of -0.5, and the
        // absolute stays on the layer.
        c.layer_act(LayerScope::Patch, LayerAct::SetModulation { id: "aa".into(), on: true });
        assert!(c.layers[0].modulation);
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.5));
        assert_eq!(c.layers[0].abs_settings[0].value, Value::from(0.5));
        // Arming: the canvas shows the landed value; a change is recorded as a shift.
        c.arm_layer(LayerScope::Patch, "aa");
        assert_eq!(gain(&c, &c.snarl, n), 0.5, "1 + (-0.5)");
        c.snarl.get_node_mut(n).unwrap().params.insert("gain".into(), Value::from(0.25));
        c.disarm_layer();
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.75), "0.25 over 1: a shift of -0.75");
        assert_eq!(gain(&c, &c.snarl, n), 1.0, "the patch keeps its own");
        // The layer on: the control shows the landed value; an edit there is the
        // layer's shift, not the patch's value.
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("a value to show");
        assert_eq!(node.params["gain"], Value::from(0.25), "1 + (-0.75)");
        node.params.insert("gain".into(), Value::from(0.75));
        layers::hide_layer_values(&ctx, node, shown);
        assert_eq!(gain(&c, &c.snarl, n), 1.0, "the patch keeps its own");
        for (layer, prefix, path, key, value) in layers::take_layer_edits(&ctx) {
            c.edit_layer_value(&layer, &prefix, &path, &key, value);
        }
        assert_eq!(c.layers[0].settings[0].value, Value::from(-0.25), "0.75 over 1: a shift of -0.25");
        // Disabling: the absolutes come back, and the layer is plain again.
        c.layer_act(LayerScope::Patch, LayerAct::SetModulation { id: "aa".into(), on: false });
        assert!(!c.layers[0].modulation);
        assert_eq!(c.layers[0].settings[0].value, Value::from(0.5));
        assert!(c.layers[0].abs_settings.is_empty());
    }

    fn remapper(cards: serde_json::Value) -> NodeData {
        let mut n = gain_node(1.0);
        n.module_id = "module.remapper".into();
        n.params.insert("mappings".into(), cards);
        n
    }

    fn card_ids(v: &Value) -> Vec<String> {
        v.as_array().unwrap().iter().filter_map(|c| flexinput_core::layers::card_id(c).map(str::to_string)).collect()
    }

    /// A layer edited by arming keeps only the cards it changes, adds and takes away; the
    /// patch keeps its own; with the layer on, the module shows the layer's cards, and an edit
    /// of one there is the layer's.
    #[test]
    fn a_layer_changes_cards_by_id() {
        use serde_json::json;
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), remapper(json!([
            { "in": ["btn_south"], "out": ["btn_east"] },
            { "in": ["btn_north"], "out": ["btn_west"] },
        ])));
        assert!(c.give_cards_ids());
        let own = c.snarl.get_node(n).unwrap().params["mappings"].clone();
        let ids = card_ids(&own);
        assert_eq!(ids.len(), 2);
        c.layer_act(LayerScope::Patch, LayerAct::Add);
        let lid = c.layers[0].id.clone();
        c.arm_layer(LayerScope::Patch, &lid);
        {
            let cards = c.snarl.get_node_mut(n).unwrap().params.get_mut("mappings").unwrap().as_array_mut().unwrap();
            cards[0]["out"] = json!(["btn_north"]);
            cards.remove(1);
            cards.push(json!({ "in": ["btn_lb"], "out": ["key_q"] }));
        }
        c.give_cards_ids();
        c.disarm_layer();
        assert_eq!(c.snarl.get_node(n).unwrap().params["mappings"], own, "the patch keeps its own cards");
        let diff = &c.layers[0].settings[0].value;
        assert_eq!(diff["$removed"], json!([ids[1].clone()]));
        assert_eq!(diff["$cards"].as_array().unwrap().len(), 2, "one changed, one added");
        // On: the module shows the layer's cards.
        layers::publish_tints(&ctx, c.layer_tints(&[lid.clone()], &[], None));
        let node = c.snarl.get_node_mut(n).unwrap();
        let shown = layers::show_layer_values(&ctx, &[n.0], node).expect("cards to show");
        let view = node.params["mappings"].clone();
        assert_eq!(card_ids(&view).len(), 2);
        assert_eq!(view[0]["out"], json!(["btn_north"]));
        // An edit of the shown card goes to the layer.
        node.params.get_mut("mappings").unwrap()[0]["out"] = json!(["btn_west"]);
        layers::hide_layer_values(&ctx, node, shown);
        assert_eq!(c.snarl.get_node(n).unwrap().params["mappings"], own);
        for (layer, prefix, path, key, value) in layers::take_layer_edits(&ctx) {
            c.edit_layer_value(&layer, &prefix, &path, &key, value);
        }
        let changed = c.layers[0].settings[0].value["$cards"].as_array().unwrap().clone();
        assert!(changed.iter().any(|card| card["out"] == json!(["btn_west"])), "{changed:?}");
        // The engine runs the same.
        let table = layers::engine_table(&c.layers, &c.snarl, None);
        let merged = flexinput_core::layers::merge_cards(Some(&own), &table[0].overrides[0].value);
        assert_eq!(merged[0]["out"], json!(["btn_west"]));
    }

    /// A card a layer changes draws its curve in the layer's colour over the patch's own
    /// card's; Touch Zones' and Lean's cards get ids as the Remapper's do.
    #[test]
    fn a_layer_changed_cards_curve_has_the_patchs_under_it() {
        use serde_json::json;
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), remapper(json!([
            { "in": ["left_trigger"], "out": ["right_trigger"], "curve": [[0.0, 0.0], [1.0, 1.0]] },
        ])));
        let mut tz = gain_node(1.0);
        tz.module_id = "module.touch_zones".into();
        tz.params.insert("zone_maps".into(), json!([{ "in": ["tz_touch"], "out": ["key_a"] }]));
        let z = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), tz);
        assert!(c.give_cards_ids());
        assert!(flexinput_core::layers::card_id(&c.snarl.get_node(z).unwrap().params["zone_maps"][0]).is_some());
        let card = c.snarl.get_node(n).unwrap().params["mappings"][0].clone();
        let id = flexinput_core::layers::card_id(&card).unwrap().to_string();
        let mut layered = card.clone();
        layered["curve"] = json!([[0.0, 0.0], [0.5, 0.9], [1.0, 1.0]]);
        c.layers.push(Layer {
            id: "aa".into(),
            color: Some([1, 2, 3]),
            settings: vec![LayerSetting {
                path: vec![n.0],
                key: "mappings".into(),
                value: json!({ "$cards": [layered.clone()], "$removed": [] }),
                base: None,
            }],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let (color, own) = layers::card_curve_tint(&ctx, n.0, "mappings", layered.as_object().unwrap())
            .expect("the layer changes this card");
        assert_eq!(color, eframe::egui::Color32::from_rgb(1, 2, 3));
        assert_eq!(own, Some(vec![[0.0, 0.0], [1.0, 1.0]]), "the patch's own card's curve");
        assert_eq!(id.len(), 8);
    }

    /// Values shown for gamepad nav aren't in an undo step.
    #[test]
    fn an_undo_step_never_carries_a_shown_value() {
        let ctx = eframe::egui::Context::default();
        let mut c = Canvas::default();
        let n = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layers.push(Layer {
            id: "aa".into(),
            settings: vec![LayerSetting { path: vec![n.0], key: "gain".into(), value: Value::from(0.5) , base: None}],
            ..Default::default()
        });
        layers::publish_tints(&ctx, c.layer_tints(&["aa".into()], &[], None));
        let shown = layers::show_all_layer_values(&ctx, &mut c.snarl);
        assert_eq!(gain(&c, &c.snarl, n), 0.5, "nav sees the layer's value");
        assert_eq!(gain(&c, &c.undo_clone(), n), 1.0, "an undo step the patch's");
        layers::hide_all_layer_values(&ctx, &mut c.snarl, shown);
        assert_eq!(gain(&c, &c.snarl, n), 1.0);
    }

    /// A module added while editing stays, as one step to undo.
    #[test]
    fn a_patch_change_while_editing_is_one_undo_step() {
        let mut c = Canvas::default();
        c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        c.layer_act(LayerScope::Patch, LayerAct::Add);
        let id = c.layers[0].id.clone();
        assert_eq!(c.layers[0].name, "Layer 1");
        c.arm_layer(LayerScope::Patch, &id);
        c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(2.0));
        c.disarm_layer();
        assert_eq!(c.snarl.nodes_ids_data().count(), 2);
        assert!(c.layers[0].settings.is_empty(), "a new module's settings are the patch's");
        assert_eq!(c.undo_stack.len(), 1);
        c.undo();
        assert_eq!(c.snarl.nodes_ids_data().count(), 1);
    }

    // ── Layer Activator sync ──────────────────────────────────────────────────

    fn activator_node() -> NodeData {
        NodeData {
            module_id: "module.layer_activator".into(),
            display_name: String::new(),
            category: String::new(),
            inputs: vec![],
            outputs: vec![],
            params: Default::default(),
            subpatch: None,
            extra: Default::default(),
        }
    }

    fn layer_with(name: &str, id: &str) -> Layer {
        Layer { id: id.into(), name: name.into(), ..Default::default() }
    }

    /// The node's rows and pins, from `layer_rows` + `input_pin_ids`.
    fn activator_state(c: &Canvas, n: egui_snarl::NodeId) -> (Vec<String>, Vec<String>) {
        let node = c.snarl.get_node(n).expect("the activator");
        let rows = flexinput_core::layers::rows_from_params(&node.params)
            .into_iter().map(|r| r.id).collect();
        let pins = node.params.get("input_pin_ids").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        (rows, pins)
    }

    /// Rows and input pins follow the canvas's layers: added on layer add,
    /// removed (with the pin's wires) on layer delete, never duplicated, and a
    /// rename re-titles the socket without churning.
    #[test]
    fn a_layer_activator_follows_the_layers_of_its_canvas() {
        let mut c = Canvas::default();
        let a = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), activator_node());
        c.layers.push(layer_with("Aim", "aa"));
        c.layers.push(layer_with("Drive", "bb"));
        assert!(c.sync_layer_activators(), "first pass fills the empty node");
        let (rows, pins) = activator_state(&c, a);
        assert_eq!(rows, ["aa", "bb"], "one row per layer, in list order");
        assert_eq!(pins, ["layeract:aa", "layeract:bb"], "one pin id per row");
        assert_eq!(c.snarl.get_node(a).unwrap().inputs.len(), 2, "and one input pin per row");

        // Steady state: nothing changed.
        assert!(!c.sync_layer_activators(), "no churn when rows already match");

        // A layer rename retitles the socket but leaves rows and pin ids alone.
        c.layers[0].name = "Aiming".into();
        assert!(c.sync_layer_activators(), "the rename lands on the socket");
        assert_eq!(c.snarl.get_node(a).unwrap().inputs[0].name, "Aiming", "the socket reads the new name");
        assert_eq!(activator_state(&c, a).0, ["aa", "bb"], "ids are stable");

        // A new layer gets a row appended, in Hold mode.
        c.layers.push(layer_with("Sneak", "cc"));
        assert!(c.sync_layer_activators());
        let (rows, pins) = activator_state(&c, a);
        assert_eq!(rows, ["aa", "bb", "cc"], "appended in the layer list's order");
        assert_eq!(pins, ["layeract:aa", "layeract:bb", "layeract:cc"]);
        assert_eq!(
            flexinput_core::layers::rows_from_params(&c.snarl.get_node(a).unwrap().params)[2].action,
            flexinput_core::layers::LayerAction::Hold,
            "the default row is Hold",
        );

        // A removed layer takes its row and its pin (and the wire on it) away.
        let src = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), gain_node(1.0));
        let wire_from = OutPinId { node: src, output: 0 };
        let pin_at = pins.iter().position(|p| p == "layeract:bb").unwrap();
        c.snarl.connect(wire_from, InPinId { node: a, input: pin_at });
        c.layers.remove(1); // Drive ("bb") goes
        assert!(c.sync_layer_activators());
        let (rows, pins) = activator_state(&c, a);
        assert_eq!(rows, ["aa", "cc"], "bb's row is gone");
        assert_eq!(pins, ["layeract:aa", "layeract:cc"], "and its pin id");
        let node = c.snarl.get_node(a).unwrap();
        assert_eq!(node.inputs.len(), 2, "bb's input pin went too");
        assert_eq!(node.inputs[1].name, "Sneak", "the survivor kept its place");
        assert_eq!(c.snarl.wires().count(), 0, "its wire went with the pin");
    }

    /// A Layer Activator inside a sub-patch follows *that* sub-patch's layers — not
    /// the patch's, not a sibling sub-patch's.
    #[test]
    fn an_activator_in_a_sub_patch_follows_that_sub_patchs_layers() {
        let mut c = Canvas::default();
        c.layers.push(layer_with("Outer", "ou"));
        c.layers.push(layer_with("Other", "ot"));
        let outer = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), activator_node());

        // A sub-patch with its own one layer and its own activator.
        let mut inner = Snarl::new();
        let inner_act = inner.insert_node(eframe::egui::pos2(0.0, 0.0), activator_node());
        let mut sp = crate::canvas::node::UiSubPatch::default();
        sp.snarl = Box::new(inner);
        sp.layers = vec![layer_with("Inner", "in")];
        let mut node = gain_node(1.0);
        node.module_id = "subpatch".into();
        node.subpatch = Some(Box::new(sp));
        let spn = c.snarl.insert_node(eframe::egui::pos2(0.0, 0.0), node);

        assert!(c.sync_layer_activators());
        let (rows, _) = activator_state(&c, outer);
        assert_eq!(rows, ["ou", "ot"], "the top activator lists the patch's layers");

        // The inner activator reads the sub-patch's own layers, found via the scope
        // of its path (`[spn]`).
        let inner_snarl = c.snarl.get_node(spn).unwrap().subpatch.as_ref().unwrap().snarl.clone();
        let inner_rows = flexinput_core::layers::rows_from_params(
            &inner_snarl.get_node(inner_act).unwrap().params,
        ).into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(inner_rows, ["in"], "the sub-patch activator lists only its own layer");

        // Adding a layer to the sub-patch appends a row only inside it.
        if let Some(sp) = c.snarl.get_node_mut(spn).and_then(|n| n.subpatch.as_mut()) {
            sp.layers.push(layer_with("Inner 2", "in2"));
        }
        assert!(c.sync_layer_activators());
        let inner_snarl = c.snarl.get_node(spn).unwrap().subpatch.as_ref().unwrap().snarl.clone();
        let inner_rows = flexinput_core::layers::rows_from_params(
            &inner_snarl.get_node(inner_act).unwrap().params,
        ).into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(inner_rows, ["in", "in2"], "the new sub-patch layer gets its row");
        assert_eq!(activator_state(&c, outer).0, ["ou", "ot"], "and the top one is untouched");
    }
}
