//! Layers at run time: which are on, in the order they came on, and the graph a
//! tick runs with their settings in place.
//!
//! The UI builds the patch's graph only when something in it changes (and slowly
//! while its window is frozen behind a game), so a layer can't wait for it: the
//! engine thread keeps the patch's graph as the UI sent it and, while any layer
//! is on, runs a copy with the layers' settings written over it. Node state is
//! kept by node uid, so swapping that copy in or out restarts nothing.
//!
//! Stacking is Steam Input's: the layer turned on last wins a setting two layers
//! change, and turning it off shows the one beneath again.
//!
//! Two ways a layer's settings reach the graph go beyond Steam's:
//!
//! - **Analog activation.** A card in Analog mode passes the live deflection of
//!   its input (a stick, a trigger) onto the layer's Hold pin, and the layer
//!   blends in by that level: half the pull gives half the change to every
//!   numeric setting, and letting go slides it back. The Toggle / On / Off
//!   pins stay digital.
//! - **Modulation mode.** A layer in modulation mode *shifts* the values
//!   beneath it (`gain + 2`) instead of replacing them, and a layer being
//!   turned on keeps the absolute values it had, so turning the mode off
//!   restores them.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};

use flexinput_core::layers::{parse_layer_pin, LayerAction};
use serde_json::Value;

use crate::graph::{NodeSnap, ProcessingGraph};

static REQUESTS: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
static ACTIVE: RwLock<Option<Arc<Vec<String>>>> = RwLock::new(None);
/// The same layers with their analog levels, for the UI to preview a blend
/// with: the ids, and each layer's level (1.0 latched, the analog card's
/// magnitude for a held layer). `publish_active` keeps the two in step.
static ACTIVE_LEVELS: RwLock<Option<Arc<Vec<(String, f32)>>>> = RwLock::new(None);

/// Turn layer `id` on or off from outside the graph: a layer chip clicked in the
/// UI. Taken by the engine's next wakeup, as a press of its On / Off pin would be.
pub fn request_layer(id: &str, on: bool) {
    if let Ok(mut q) = REQUESTS.lock() {
        q.push((id.to_string(), on));
    }
}

/// The layers on right now, the one turned on last at the end.
pub fn active_layers() -> Arc<Vec<String>> {
    ACTIVE.read().ok().and_then(|a| a.clone()).unwrap_or_default()
}

/// The layers on right now, each with its level: 1.0 for a latched press, and
/// the live magnitude of the Analog-mode card holding it. The UI blends the
/// values a layer shows by it, so a module previews a trigger half-pulled at
/// half its change (`Canvas::layer_tints`, `show_layer_values`).
pub fn active_layer_levels() -> Arc<Vec<(String, f32)>> {
    ACTIVE_LEVELS.read().ok().and_then(|a| a.clone()).unwrap_or_default()
}

fn take_requests() -> Vec<(String, bool)> {
    REQUESTS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

fn publish_active(order: &[(String, f32)]) {
    if let Ok(mut a) = ACTIVE.write() {
        *a = Some(Arc::new(order.iter().map(|(id, _)| id.clone()).collect()));
    }
    if let Ok(mut a) = ACTIVE_LEVELS.write() {
        *a = Some(Arc::new(order.to_vec()));
    }
}

/// Analog activation quantization: a held layer's level is rounded to
/// 1/64ths, so a trigger sliding changes the applied graph at most 64
/// times across its travel instead of every single tick.
const ANALOG_STEPS: f32 = 64.0;
/// Below one step the layer counts as off: a released pin carries nothing,
/// and a nudge under 1/64 (the card's curve and deadzone shape what reaches
/// here) is not a press.
const ANALOG_EPS: f32 = 1.0 / ANALOG_STEPS;

fn analog_level(v: f32) -> f32 {
    (v.abs() * ANALOG_STEPS).round() / ANALOG_STEPS
}

/// Which layers are on, in the order they came on, each with its level:
/// 1.0 for a latched press (Toggle, On, the UI), the analog pin's magnitude
/// for a layer a card holds - the weight [`apply`] blends its numeric
/// settings toward by. The layer on last is at the end and wins.
#[derive(Default, Debug)]
pub(crate) struct LayerStack {
    order: Vec<(String, f32)>,
    /// Turned on by a press (On, Toggle, the UI) until turned off again.
    latched: HashSet<String>,
    /// The layer pins cards held (at press level) last tick, for telling a
    /// press from a hold.
    prev: HashSet<String>,
}

impl LayerStack {
    pub(crate) fn order(&self) -> &[(String, f32)] {
        &self.order
    }

    /// The ids on, oldest first: what the UI's chips show. (The runtime
    /// publishes them itself; tests read them here.)
    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<String> {
        self.order.iter().map(|(id, _)| id.clone()).collect()
    }

    /// The UI's requests (a chip clicked): latch each layer on or off, as a press
    /// of its On / Off pin would. The pins cards hold are left as they are, so a
    /// held layer stays on and a held Toggle isn't pressed again. Returns whether
    /// the layers on changed.
    pub(crate) fn request(&mut self, requests: &[(String, bool)]) -> bool {
        let held: Vec<&str> = self.prev.iter()
            .filter_map(|p| parse_layer_pin(p))
            .filter(|(_, a)| *a == LayerAction::Hold)
            .map(|(id, _)| id)
            .collect();
        let mut changed = false;
        for (id, on) in requests {
            if *on {
                self.latched.insert(id.clone());
                if !self.order.iter().any(|(o, _)| o == id) {
                    self.order.push((id.clone(), 1.0));
                    changed = true;
                }
            } else {
                self.latched.remove(id);
                if !held.contains(&id.as_str()) {
                    let before = self.order.len();
                    self.order.retain(|o| &o.0 != id);
                    changed |= self.order.len() != before;
                }
            }
        }
        changed
    }

    /// Take this tick's layer pins, each with its magnitude. A layer a card
    /// *holds* (`layer:{id}`) comes on by how far the card's input is pushed:
    /// an Analog-mode card passes the stick's or trigger's deflection, and the
    /// layer blends in by that level instead of snapping at a threshold. The
    /// Toggle / On / Off pins stay digital - a press, not a nudge, is what
    /// latches them. Returns whether the layers on changed.
    pub(crate) fn update(&mut self, pins: &[(String, f32)]) -> bool {
        // (pin, id, level): a stable order, so layers pressed on in the same
        // tick stack the same way every time. `asserted` is every pin at press
        // level (half way on), the record of last tick's presses that tells a
        // press from a hold - for the latching pins and for the UI's requests.
        let mut held: Vec<(&str, &str, f32)> = Vec::new();
        let mut asserted: Vec<&str> = Vec::new();
        for (p, v) in pins {
            let Some((id, action)) = parse_layer_pin(p) else { continue };
            match action {
                LayerAction::Hold => {
                    let level = analog_level(*v);
                    if level >= ANALOG_EPS {
                        held.push((p.as_str(), id, level.min(1.0)));
                        if v.abs() >= 0.5 {
                            asserted.push(p.as_str());
                        }
                    }
                }
                _ => if v.abs() >= 0.5 {
                    asserted.push(p.as_str());
                },
            }
        }
        held.sort_unstable_by(|a, b| a.0.cmp(b.0));
        held.dedup_by_key(|h| h.1);
        asserted.sort_unstable();
        asserted.dedup();
        let mut came_on: Vec<&str> = Vec::new();
        for &pin in &asserted {
            let Some((id, action)) = parse_layer_pin(pin) else { continue };
            let pressed = !self.prev.contains(pin);
            match action {
                LayerAction::Toggle if pressed => {
                    if !self.latched.remove(id) {
                        self.latched.insert(id.to_string());
                        came_on.push(id);
                    }
                }
                LayerAction::On if pressed => {
                    self.latched.insert(id.to_string());
                    came_on.push(id);
                }
                LayerAction::Off if pressed => {
                    self.latched.remove(id);
                }
                _ => {}
            }
        }
        self.prev = asserted.iter().map(|p| p.to_string()).collect();

        let held_ids: Vec<(&str, f32)> = held.iter().map(|(_, id, l)| (*id, *l)).collect();
        let latched = &self.latched;
        let level_of = |id: &str| -> f32 {
            if latched.contains(id) {
                1.0
            } else {
                held_ids.iter()
                    .filter(|(h, _)| *h == id)
                    .map(|(_, l)| *l)
                    .fold(0.0_f32, f32::max)
            }
        };
        // The layers already on keep their place (the Steam stacking) with
        // their levels refreshed; then the held layers in pin order, then the
        // presses in order, at the end.
        let before = std::mem::take(&mut self.order);
        let mut new: Vec<(String, f32)> = Vec::new();
        for (id, _) in before.clone() {
            let l = level_of(&id);
            if l > 0.0 {
                new.push((id, l));
            }
        }
        for (id, _) in &held_ids {
            if !new.iter().any(|(o, _)| o == id) {
                new.push((id.to_string(), level_of(id)));
            }
        }
        for id in &came_on {
            if !new.iter().any(|(o, _)| o == id) {
                new.push((id.to_string(), level_of(id)));
            }
        }
        self.order = new;
        self.order != before
    }
}

/// `base` with the settings of the layers in `order` (oldest first, each with
/// its level) written over it: the graph a tick runs while they are on. Layers
/// the graph has no entry for (a layer being edited, a tab's layer after
/// switching tabs) change nothing.
///
/// A numeric setting is *blended*: the layer's level - how far the card
/// holding it is pushed - moves the value from what is beneath the layer
/// toward the layer's, so a trigger half-pulled gives a layer half its gyro
/// speed, and letting go slides it back. A layer in modulation mode adds its
/// shift to what is beneath it (and the level scales that shift); a
/// non-numeric setting (a switch, a word, a curve, a card list) cannot be
/// blended, so it flips with the layer at half way on.
///
/// Public under the name `layer_applied_graph` (see `lib.rs`): anything that has
/// to show what is live rather than what the patch literally says - the mappings
/// visualiser most of all - has to read the same blend the processing thread runs,
/// or it shows a mapping the pad is not using.
pub fn apply(base: &ProcessingGraph, order: &[(String, f32)]) -> ProcessingGraph {
    let mut nodes = base.nodes.clone();
    for (id, w) in order {
        if *w <= 0.0 {
            continue;
        }
        let Some(layer) = base.layers.iter().find(|l| &l.id == id) else { continue };
        // A curve's points and its bends are one shape: blend them together
        // (`blend_curve`), so the held level morphs the shape and lands exactly
        // on the layer's dots and bends at full. Their paired keys are consumed
        // there and skipped in the plain pass below.
        let mut paired: Vec<(Vec<usize>, String)> = Vec::new();
        for o in &layer.overrides {
            let (pk, bk) = match curve_keys(&o.key) {
                Some(k) => k,
                None => continue,
            };
            if o.key != pk {
                continue; // the bends half joins its points half below
            }
            let bends = layer.overrides.iter().find(|x| x.path == o.path && x.key == bk).map(|x| &x.value);
            if blend_curve(&mut nodes, &o.path, &o.key, Some(&o.value), bends, *w) {
                paired.push((o.path.clone(), o.key.clone()));
                paired.push((o.path.clone(), bk.clone()));
            }
        }
        for o in &layer.overrides {
            if paired.iter().any(|(p, k)| *p == o.path && *k == o.key) {
                continue;
            }
            // Bends with no points override of their own: morph the shape's bends
            // over the patch's dots.
            if let Some((pk, _)) = curve_keys(&o.key) {
                if o.key != pk && blend_curve(&mut nodes, &o.path, &pk, None, Some(&o.value), *w) {
                    continue;
                }
            }
            blend_param(&mut nodes, &o.path, &o.key, &o.value, o.base.as_ref(), layer.modulation, *w);
        }
    }
    // Fresh caches: a pad's settings (gyro speed, deadzone) are among what a
    // layer changes.
    ProcessingGraph { nodes, layers: base.layers.clone(), ..Default::default() }
}

/// The points and bends keys of a curve param: `points`/`biases`,
/// `points_dn`/`biases_dn`, `hyst_points`/`hyst_biases` - the pairs every curve
/// module keeps its shape in.
fn curve_keys(key: &str) -> Option<(String, String)> {
    let pk = if key == "points" || key.starts_with("points_") || key.ends_with("_points") {
        key.to_string()
    } else if key == "biases" || key.starts_with("biases_") || key.ends_with("_biases") {
        key.replace("biases", "points")
    } else {
        return None;
    };
    let bk = pk.replace("points", "biases");
    Some((pk, bk))
}

/// Blend a node's curve - its points and the bends between them - toward the
/// layer's shape by `w`, writing both params: the shared-knot morph of
/// [`crate::blend_curves`], exact on the patch's shape at 0 and the layer's at
/// 1 whatever the two curves' dot and bend counts. `None` values stand for the
/// node's own - a layer that changes the shape without the bends keeps the
/// patch's bends, and one that changes only the bends morphs them over the
/// patch's dots. `false` when the node or its params aren't a curve the morph
/// can read (the caller blends the keys plainly instead).
fn blend_curve(nodes: &mut [NodeSnap], path: &[usize], pts_key: &str, pts: Option<&Value>, bends: Option<&Value>, w: f32) -> bool {
    let bends_key = pts_key.replace("points", "biases");
    let blend = |node: &mut NodeSnap| -> Option<()> {
        let pairs = |v: Option<&Value>| -> Option<Vec<[f32; 2]>> {
            let a = v?.as_array()?;
            a.iter()
                .map(|p| {
                    let p = p.as_array()?;
                    Some([p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])
                })
                .collect()
        };
        let bends_of = |v: Option<&Value>| -> Vec<f32> {
            v.and_then(|v| v.as_array())
                .map(|a| a.iter().map(|b| b.as_f64().unwrap_or(0.0) as f32).collect())
                .unwrap_or_default()
        };
        let own_p = pairs(node.params.get(pts_key))?;
        let lay_p = pairs(pts.or(node.params.get(pts_key)))?;
        if own_p.len() < 2 || lay_p.len() < 2 {
            return None;
        }
        let own_b = bends_of(node.params.get(&bends_key));
        let lay_b = bends_of(bends.or(node.params.get(&bends_key)));
        let (p, b) = crate::blend_curves(&own_p, &own_b, &lay_p, &lay_b, w);
        let num = |f: f32| Value::from(f as f64);
        node.params.insert(pts_key.to_string(), Value::Array(p.into_iter().map(|q| Value::Array(vec![num(q[0]), num(q[1])])).collect()));
        node.params.insert(bends_key.clone(), Value::Array(b.into_iter().map(num).collect()));
        Some(())
    };
    let Some((&uid, rest)) = path.split_first() else { return false };
    if rest.is_empty() {
        let Some(node) = nodes.iter_mut().find(|n| n.node_uid == uid) else { return false };
        return blend(node).is_some();
    }
    let Some(node) = nodes.iter_mut().find(|n| n.node_uid == uid) else { return false };
    let Some(sg) = node.inline_subgraph.as_mut() else { return false };
    let inner = &mut sg.graph.nodes;
    blend_curve(inner, rest, pts_key, pts, bends, w)
}

/// What a layer's value for param `key` lands on over the graph's current
/// value: `modulation` makes a numeric `value` a shift to add, else the value
/// to take; `w` (0..=1) is how far the layer is on, and blends toward that.
/// `base` is the param's own value as the layer recorded it: a node keeps no
/// param at its module's default, so a shift added to an omitted param starts
/// from there.
///
/// A float blends by the level. An int (a tab index, a dropdown choice) steps
/// through the whole values between the patch's own and the layer's as the
/// level rises - it has no half state, but a trigger pulled further picks the
/// next one. A list (a curve's points, its bends) is an absolute value in either
/// mode - a shift has no meaning for a list - and eases elementwise toward the
/// layer's, so the drawn curve and the value riding it move with the blend.
/// Anything else - a switch, a word - is the layer's at half way on.
fn blend_value(cur: Option<&Value>, value: &Value, base: Option<&Value>, modulation: bool, w: f32) -> Value {
    if let (Some(c), Some(t)) = (
        cur.filter(|v| v.is_f64()).and_then(|v| v.as_f64()).or_else(|| base.filter(|v| v.is_f64()).and_then(|v| v.as_f64())),
        value.as_f64(),
    ) {
        let full = if modulation { c + t } else { t };
        return Value::from(if w >= 1.0 { full } else { c + (full - c) * w as f64 });
    }
    if let (Some(c), Some(t)) = (int_of(cur).or_else(|| int_of(base)), int_of(Some(value))) {
        let full = if modulation { c.wrapping_add(t) } else { t };
        return Value::from(if w >= 1.0 { full } else { (c as f64 + (full - c) as f64 * w as f64).round() as i64 });
    }
    // A list eases in either mode: modulation is about numbers, and the UI keeps
    // a list's setting absolute (a shift on a curve is nothing the module can
    // read). Gating this on `!modulation` is what made an analog modulation layer
    // swap its curve at half way on while its numbers slid.
    let ca = cur.and_then(|v| v.as_array()).or_else(|| base.and_then(|v| v.as_array()));
    if let (Some(ca), Some(va)) = (ca, value.as_array()) {
        if let Some(out) = lerp_values(ca, va, w) {
            return Value::Array(out);
        }
        // Lists that don't share their shape: a curve's points eased by
        // reading the layer's curve off the patch's dot positions, and a
        // list of numbers (a curve's bends) by reading it off the patch's
        // positions along the list. Both morph; neither flips at half.
        if let Some(out) = ease_values(ca, va, w) {
            return Value::Array(out);
        }
    }
    // Everything else (a switch, a word): binary at half way on.
    if w >= 0.5 { value.clone() } else { cur.cloned().unwrap_or(Value::Null) }
}

/// An integer the graph holds as i64 or u64, widened.
fn int_of(v: Option<&Value>) -> Option<i64> {
    v.filter(|x| x.is_i64() || x.is_u64()).and_then(|x| x.as_i64().or_else(|| x.as_u64().map(|u| u as i64)))
}

/// Two equal-length number lists eased by `w`: every number, and every number
/// inside every sublist (a curve's `[[x, y], …]` points). `None` when they
/// aren't lists of numbers of the same length - the caller goes binary.
fn lerp_values(a: &[Value], b: &[Value], w: f32) -> Option<Vec<Value>> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    a.iter().zip(b).map(|(x, y)| lerp_value(x, y, w)).collect()
}

fn lerp_value(a: &Value, b: &Value, w: f32) -> Option<Value> {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        return Some(Value::from(x + (y - x) * w as f64));
    }
    if let (Some(x), Some(y)) = (a.as_array(), b.as_array()) {
        return lerp_values(x, y, w).map(Value::Array);
    }
    None
}

/// Two lists that don't share their length, eased by `w`: a curve's points
/// (`[[x, y], …]`) morph with the layer's shape read off the patch's dot
/// positions - every dot keeps its x and moves in y to where the layer's curve
/// stands over it - and a plain list of numbers (a curve's bends) morphs with
/// the layer's read off the same positions along the list. `None` for lists
/// that aren't made of numbers - a card list, a list of words - which stay
/// binary.
fn ease_values(a: &[Value], b: &[Value], w: f32) -> Option<Vec<Value>> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let pairs = |v: &[Value]| -> Option<Vec<[f64; 2]>> {
        (v.len() >= 2).then(|| ()).and_then(|_| {
            v.iter().map(|p| {
                let p = p.as_array()?;
                Some([p.first()?.as_f64()?, p.get(1)?.as_f64()?])
            }).collect()
        })
    };
    if let (Some(pa), Some(pb)) = (pairs(a), pairs(b)) {
        // Piecewise-linear over the layer's points: its shape, read at the
        // patch's x's. Outside its span the curve stands at its end, as the
        // engine's own sampling does.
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
    // A plain number list: read the layer's off the patch's positions along it.
    let nums = |v: &[Value]| -> Option<Vec<f64>> { v.iter().map(|x| x.as_f64()).collect() };
    let (na, nb) = (nums(a)?, nums(b)?);
    let at = |i: usize| -> f64 {
        if nb.len() == 1 || na.len() == 1 { return nb[0]; }
        let t = i as f64 * (nb.len() - 1) as f64 / (na.len() - 1) as f64;
        let i0 = t.floor() as usize;
        let i1 = (i0 + 1).min(nb.len() - 1);
        let f = t - i0 as f64;
        nb[i0] + (nb[i1] - nb[i0]) * f
    };
    Some(na.iter().enumerate().map(|(i, x)| Value::from(x + (at(i) - x) * w as f64)).collect())
}

fn blend_param(nodes: &mut [NodeSnap], path: &[usize], key: &str, value: &Value, base: Option<&Value>, modulation: bool, w: f32) -> bool {
    let Some((&uid, rest)) = path.split_first() else { return false };
    let Some(node) = nodes.iter_mut().find(|n| n.node_uid == uid) else { return false };
    if rest.is_empty() {
        if flexinput_core::layers::is_layer_activation_key(&node.module_id, key) {
            return false;
        }
        if flexinput_core::layers::is_card_list(key) {
            // A card list is not a number: it switches with the layer at half
            // way on, and keeps the patch's cards that switch layers.
            if w >= 0.5 {
                let merged = flexinput_core::layers::merge_cards(node.params.get(key), value);
                node.params.insert(key.to_string(), merged);
            }
            return true;
        }
        let new = blend_value(node.params.get(key), value, base, modulation, w);
        node.params.insert(key.to_string(), new);
        return true;
    }
    let Some(sg) = node.inline_subgraph.as_mut() else { return false };
    let changed = blend_param(&mut sg.graph.nodes, rest, key, value, base, modulation, w);
    if changed {
        let inner = std::mem::take(&mut sg.graph);
        sg.graph = ProcessingGraph { nodes: inner.nodes, layers: inner.layers, ..Default::default() };
    }
    changed
}

/// The engine thread's layers: the stack, and the graph with them applied for
/// the patch graph it was worked out from.
#[derive(Default)]
pub(crate) struct LayerRuntime {
    stack: LayerStack,
    /// The patch graph `effective` was made from.
    base: Option<Arc<ProcessingGraph>>,
    effective: Option<Arc<ProcessingGraph>>,
}

impl LayerRuntime {
    /// At a wakeup, with the patch graph the UI last sent: take the UI's requests
    /// and work the applied graph out again if either changed.
    pub(crate) fn wake(&mut self, base: &Arc<ProcessingGraph>) {
        let requests = take_requests();
        let changed = !requests.is_empty() && self.stack.request(&requests);
        if changed {
            publish_active(self.stack.order());
        }
        let rebased = !self.base.as_ref().is_some_and(|b| Arc::ptr_eq(b, base));
        if changed || rebased {
            self.rebuild(base);
        }
    }

    /// After a tick, with the layer pins its cards held, each with its level.
    /// Returns whether the graph the next tick runs changed.
    pub(crate) fn after_tick(&mut self, pins: &[(String, f32)], base: &Arc<ProcessingGraph>) -> bool {
        if pins.is_empty() && self.stack.prev.is_empty() && self.stack.order.is_empty() {
            return false; // no card has touched a layer: the common case, for free
        }
        if !self.stack.update(pins) {
            return false;
        }
        publish_active(self.stack.order());
        self.rebuild(base);
        true
    }

    fn rebuild(&mut self, base: &Arc<ProcessingGraph>) {
        self.base = Some(base.clone());
        let applies = self.stack.order().iter().any(|(id, _)| base.layers.iter().any(|l| &l.id == id));
        self.effective = applies.then(|| Arc::new(apply(base, self.stack.order())));
    }

    /// The graph the next tick runs.
    pub(crate) fn graph(&self, base: &Arc<ProcessingGraph>) -> Arc<ProcessingGraph> {
        self.effective.clone().unwrap_or_else(|| base.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::LayerSnap;
    use flexinput_core::layers::layer_pin;

    fn pins(list: &[&str]) -> Vec<(String, f32)> {
        list.iter().map(|p| (p.to_string(), 1.0)).collect()
    }

    #[test]
    fn hold_is_on_while_held() {
        let mut s = LayerStack::default();
        let hold = layer_pin("a", LayerAction::Hold);
        assert!(s.update(&pins(&[&hold])));
        assert_eq!(s.ids(), ["a"]);
        assert!(!s.update(&pins(&[&hold])), "still held");
        assert!(s.update(&[]));
        assert!(s.ids().is_empty());
    }

    /// A card in Analog mode passes the live deflection of its input onto the
    /// layer's Hold pin: the layer comes on by how far the stick is pushed,
    /// and its level rides down as the stick returns.
    #[test]
    fn a_held_layer_rides_the_analog_level_of_its_card() {
        let mut s = LayerStack::default();
        let hold = layer_pin("a", LayerAction::Hold);
        // Nothing on the pin: no layer on.
        assert!(!s.update(&[(hold.clone(), 0.0)]), "no layer on for nothing");
        s.update(&[(hold.clone(), 0.5)]);
        assert_eq!(s.ids(), ["a"]);
        assert_eq!(s.order()[0].1, 0.5, "half way on");
        s.update(&[(hold.clone(), 0.75)]);
        assert_eq!(s.order()[0].1, 0.75, "further");
        s.update(&[(hold.clone(), 0.0)]);
        assert!(s.ids().is_empty(), "the stick is back: the layer is off");
    }

    /// A Toggle / On / Off pin is digital: an analog nudge below half is not a
    /// press, so a stick pushed a little does not latch a layer.
    #[test]
    fn a_toggle_pin_needs_a_press_not_a_nudge() {
        let mut s = LayerStack::default();
        let t = layer_pin("a", LayerAction::Toggle);
        s.update(&[(t.clone(), 0.4)]);
        assert!(s.ids().is_empty(), "under half is not a press");
        s.update(&[(t.clone(), 1.0)]);
        s.update(&[]);
        assert_eq!(s.ids(), ["a"], "a full press latches it, at full level");
        assert_eq!(s.order()[0].1, 1.0);
    }

    #[test]
    fn toggle_flips_on_each_press_and_on_off_latch() {
        let mut s = LayerStack::default();
        let t = layer_pin("a", LayerAction::Toggle);
        s.update(&pins(&[&t]));
        s.update(&pins(&[&t])); // still the same press
        s.update(&[]);
        assert_eq!(s.ids(), ["a"], "on after the first press");
        s.update(&pins(&[&t]));
        assert!(s.ids().is_empty(), "off after the second");
        s.update(&pins(&[&layer_pin("b", LayerAction::On)]));
        s.update(&[]);
        assert_eq!(s.ids(), ["b"]);
        s.update(&pins(&[&layer_pin("b", LayerAction::Off)]));
        assert!(s.ids().is_empty());
    }

    /// Steam's stacking: the layer on last is at the end, and wins.
    #[test]
    fn the_layer_on_last_is_on_top() {
        let mut s = LayerStack::default();
        s.request(&[("a".into(), true)]);
        s.request(&[("b".into(), true)]);
        assert_eq!(s.ids(), ["a", "b"]);
        s.request(&[("a".into(), false)]);
        s.request(&[("a".into(), true)]);
        assert_eq!(s.ids(), ["b", "a"]);
    }

    /// A chip clicked while a card holds a Toggle: the press isn't seen again, and
    /// a layer a card holds stays on.
    #[test]
    fn a_chip_leaves_what_cards_hold_alone() {
        let mut s = LayerStack::default();
        let t = layer_pin("a", LayerAction::Toggle);
        s.update(&pins(&[&t]));
        assert_eq!(s.ids(), ["a"]);
        s.request(&[("b".into(), true)]);
        s.update(&pins(&[&t]));
        assert_eq!(s.ids(), ["a", "b"], "the held Toggle isn't a second press");
        let hold = layer_pin("c", LayerAction::Hold);
        s.update(&pins(&[&t, &hold]));
        s.request(&[("c".into(), false)]);
        assert!(s.ids().contains(&"c".to_string()), "held by a card, it stays on");
    }

    fn node(uid: usize, gain: f64) -> NodeSnap {
        NodeSnap {
            node_uid: uid,
            module_id: "math.multiply".into(),
            params: [("gain".to_string(), Value::from(gain))].into_iter().collect(),
            n_outputs: 1,
            input_sources: Vec::new(),
            device_id: None,
            output_pin_ids: Vec::new(),
            aux_f32_override: None,
            sink_target: None,
            inline_subgraph: None,
        }
    }

    #[test]
    fn layers_write_their_settings_in_order_down_into_sub_patches() {
        let mut sub = node(7, 1.0);
        sub.module_id = "subpatch".into();
        sub.inline_subgraph = Some(Box::new(crate::graph::InlineSubgraph {
            graph: ProcessingGraph::new(vec![node(3, 1.0)]),
            outlet_locs: Vec::new(),
        }));
        let set = |path: Vec<usize>, v: f64| crate::graph::LayerOverride { path, key: "gain".into(), value: Value::from(v), base: None };
        let base = ProcessingGraph {
            nodes: vec![node(1, 1.0), sub],
            layers: vec![
                LayerSnap { id: "a".into(), overrides: vec![set(vec![1], 0.5), set(vec![7, 3], 2.0)], ..Default::default() },
                LayerSnap { id: "b".into(), overrides: vec![set(vec![1], 3.0)], ..Default::default() },
            ],
            ..Default::default()
        };
        let gain = |g: &ProcessingGraph, path: &[usize]| {
            let mut nodes = &g.nodes;
            let mut n = None;
            for (i, uid) in path.iter().enumerate() {
                let found = nodes.iter().find(|n| n.node_uid == *uid).unwrap();
                if i + 1 < path.len() {
                    nodes = &found.inline_subgraph.as_ref().unwrap().graph.nodes;
                }
                n = Some(found);
            }
            n.unwrap().params["gain"].as_f64().unwrap()
        };
        let on = |ids: &[&str]| -> Vec<(String, f32)> {
            ids.iter().map(|i| (i.to_string(), 1.0)).collect()
        };
        let g = apply(&base, &on(&["a", "b"]));
        assert_eq!(gain(&g, &[1]), 3.0, "the later layer wins");
        assert_eq!(gain(&g, &[7, 3]), 2.0, "inside the sub-patch");
        let g = apply(&base, &on(&["b", "a"]));
        assert_eq!(gain(&g, &[1]), 0.5);
        assert_eq!(gain(&base, &[1]), 1.0, "the patch's own graph is untouched");
        let g = apply(&base, &on(&["gone"]));
        assert_eq!(gain(&g, &[1]), 1.0);
    }

    /// The runtime, end to end: a card in Analog mode holding a layer's pin
    /// part way on blends the graph by that level, rides up and back down as
    /// the input moves, and leaves the patch's own graph when released.
    #[test]
    fn the_runtime_blends_a_held_layer_by_its_level() {
        let base = Arc::new(ProcessingGraph {
            nodes: vec![node(1, 1.0)],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![crate::graph::LayerOverride { path: vec![1], key: "gain".into(), value: Value::from(3.0), base: None }],
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut rt = LayerRuntime::default();
        let hold = layer_pin("a", LayerAction::Hold);
        let gain = |rt: &LayerRuntime| rt.graph(&base).nodes[0].params["gain"].as_f64().unwrap();
        assert!(rt.after_tick(&[(hold.clone(), 0.5)], &base), "a new layer on: the graph changed");
        assert_eq!(gain(&rt), 2.0, "1 + (3 - 1) * 0.5");
        rt.after_tick(&[(hold.clone(), 1.0)], &base);
        assert_eq!(gain(&rt), 3.0, "full");
        rt.after_tick(&[(hold.clone(), 0.25)], &base);
        assert_eq!(gain(&rt), 1.5, "back down");
        assert!(!rt.after_tick(&[(hold.clone(), 0.25)], &base), "the same level: nothing to do");
        rt.after_tick(&[], &base);
        assert_eq!(gain(&rt), 1.0, "released: the patch's own");
    }

    /// Analog activation: a layer a card holds at half way on moves each numeric
    /// setting half of the way from the patch's own value toward the layer's, and
    /// a setting that isn't a number switches at half way on.
    #[test]
    fn an_analog_layer_blends_its_numbers_in() {
        let set = |path: Vec<usize>, key: &str, v: Value| crate::graph::LayerOverride { path, key: key.into(), value: v, base: None };
        let mut one = node(1, 1.0);
        one.params.insert("mode".into(), Value::String("slow".into()));
        let base = ProcessingGraph {
            nodes: vec![one],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![
                    set(vec![1], "gain", Value::from(3.0)),
                    set(vec![1], "mode", Value::String("fast".into())),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert_eq!(g.nodes[0].params["gain"].as_f64().unwrap(), 2.0, "1 + (3 - 1) * 0.5");
        assert_eq!(g.nodes[0].params["mode"], Value::String("fast".into()), "a word switches at half");
        let g = apply(&base, &[("a".into(), 0.25)]);
        assert_eq!(g.nodes[0].params["gain"].as_f64().unwrap(), 1.5);
        assert_eq!(g.nodes[0].params["mode"], Value::String("slow".into()), "under half, the patch's");
        // An int (a tab index, a count) has no half state: it steps through the
        // whole values between the patch's and the layer's as the layer comes on.
        let mut int_node = node(1, 1.0);
        int_node.params.insert("gain".into(), Value::from(1i64));
        let base = ProcessingGraph {
            nodes: vec![int_node],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![set(vec![1], "gain", Value::from(3i64))], ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(3i64), "on: the layer's");
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(2i64), "half way: the step between");
        let g = apply(&base, &[("a".into(), 0.1)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(1i64), "barely on: the patch's");
    }

    /// Modulation mode: a numeric setting is a shift added to what is beneath
    /// the layer - and the analog level scales that shift, so a layer in
    /// modulation mode fades its shift in as the trigger is pulled.
    #[test]
    fn a_modulation_layer_adds_its_shifts() {
        let set = |path: Vec<usize>, v: f64| crate::graph::LayerOverride { path, key: "gain".into(), value: Value::from(v), base: None };
        let base = ProcessingGraph {
            nodes: vec![node(1, 1.0)],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![set(vec![1], 2.0)], modulation: true, ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert_eq!(gain_of(&g, 1), 3.0, "1 + 2, not 2");
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert_eq!(gain_of(&g, 1), 2.0, "half the shift: 1 + 2 * 0.5");
        // A shift can take a value below its start.
        let base = ProcessingGraph {
            nodes: vec![node(1, 1.0)],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![set(vec![1], -1.5)], modulation: true, ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert_eq!(gain_of(&g, 1), -0.5);
        // An int steps through the whole values as the trigger rises: a dropdown
        // option 0 pushed toward 3 lands on 1, 2, 3 part way in.
        let int_base = ProcessingGraph {
            nodes: vec![node(1, 1.0)],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![crate::graph::LayerOverride { path: vec![1], key: "gain".into(), value: Value::from(2i64), base: None }],
                modulation: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut n = node(1, 1.0);
        n.params.insert("gain".into(), Value::from(1i64));
        let int_base = ProcessingGraph { nodes: vec![n], ..int_base };
        let g = apply(&int_base, &[("a".into(), 1.0)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(3i64), "1 + 2");
        let g = apply(&int_base, &[("a".into(), 0.25)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(2i64), "a quarter in: one step of the two");
        let g = apply(&int_base, &[("a".into(), 0.0)]);
        assert_eq!(g.nodes[0].params["gain"], Value::from(1i64), "off: the patch's own");
    }

    /// A shift adds to the value that is there now, not to the base recorded
    /// when it was taken: the patch moved `gain` to 1.91 after the shift of
    /// -0.8 was measured from the default 1.0, and the layer lands on 1.11. The
    /// recorded base is the fallback for a param the graph omits - the number
    /// the module runs on when it stores none - not an override of a value the
    /// node has. Blending from it first is what let a preview land somewhere
    /// the engine does not, and the shift get re-measured against the live
    /// value and drift.
    #[test]
    fn a_shift_adds_to_the_value_that_is_there_now() {
        let ov = |base: Option<Value>| crate::graph::LayerOverride { path: vec![1], key: "gain".into(), value: Value::from(-0.8), base };
        let mut n = node(1, 1.91);
        let base = ProcessingGraph {
            nodes: vec![n.clone()],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![ov(Some(Value::from(1.0)))], modulation: true, ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert!((gain_of(&g, 1) - 1.11).abs() < 1e-9, "1.91 - 0.8, not the stale base's 1.0 - 0.8");
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert!((gain_of(&g, 1) - 1.51).abs() < 1e-9, "half the shift off the live value");
        // With no param to speak of, the recorded base is what it starts from.
        n.params.remove("gain");
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: base.layers,
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert!((g.nodes[0].params["gain"].as_f64().unwrap() - 0.2).abs() < 1e-9, "the recorded base is the fallback");
    }

    /// A curve's points ease toward the layer's by the analog level, so the drawn
    /// curve and the value riding it move with the blend.
    #[test]
    fn a_curve_eases_toward_the_layer_by_the_level() {
        let set = |v: Value| crate::graph::LayerOverride { path: vec![1], key: "points".into(), value: v, base: None };
        let mut n = node(1, 1.0);
        n.params.insert("points".into(), serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![set(serde_json::json!([[0.0, 1.0], [1.0, 0.0]]))],
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.5)]);
        let pts = g.nodes[0].params["points"].as_array().unwrap();
        let y0 = pts[0].as_array().unwrap()[1].as_f64().unwrap();
        assert!((y0 - 0.5).abs() < 1e-6, "half way from 0.0 toward 1.0: {y0}");
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert_eq!(g.nodes[0].params["points"], serde_json::json!([[0.0, 1.0], [1.0, 0.0]]), "the layer's own at full");
    }

    /// A list is an absolute value in modulation mode too - a shift has no
    /// meaning for a curve, and the UI keeps such a setting absolute - so an
    /// analog layer in modulation mode eases the curve by its level, the same as
    /// a plain layer. Gating the blend on `!modulation` swapped the curve at half
    /// way on while the layer's numbers slid, and the live values jumped with it.
    #[test]
    fn a_modulation_layer_eases_its_curve_by_the_level() {
        let mut n = node(1, 1.0);
        n.params.insert("points".into(), serde_json::json!([[0.0, 0.0], [1.0, 1.0]]));
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap {
                id: "a".into(),
                modulation: true,
                overrides: vec![crate::graph::LayerOverride { path: vec![1], key: "points".into(), value: serde_json::json!([[0.0, 1.0], [1.0, 0.0]]), base: None }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert_eq!(g.nodes[0].params["points"], serde_json::json!([[0.0, 0.5], [1.0, 0.5]]), "half way between, like a number in modulation mode");
        // A morph across dot counts rides the level too.
        let mut n = node(1, 1.0);
        n.params.insert("points".into(), serde_json::json!([[0.0, 0.0], [0.5, 0.0], [1.0, 1.0]]));
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap {
                id: "a".into(),
                modulation: true,
                overrides: vec![crate::graph::LayerOverride { path: vec![1], key: "points".into(), value: serde_json::json!([[0.0, 0.0], [1.0, 1.0]]), base: None }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.5)]);
        let got = g.nodes[0].params["points"].as_array().unwrap();
        assert_eq!(got[1], serde_json::json!([0.5, 0.25]), "the middle dot rides half way up the layer's curve");
    }

    /// A layer curve that doesn't share the patch's dots morphs too: the layer's
    /// A layer curve with a different number of dots and bends morphs exactly:
    /// every dot of either curve is a dot of the blend, so the shape lands on the
    /// patch's curve at 0 and the layer's - dots and bends - at 1, and between
    /// them the blend samples exactly as the two curves' samples lerped.
    #[test]
    fn a_curve_morphs_when_the_layer_has_other_dots() {
        let pts = |v: Value| crate::graph::LayerOverride { path: vec![1], key: "points".into(), value: v, base: None };
        let bias = |v: Value| crate::graph::LayerOverride { path: vec![1], key: "biases".into(), value: v, base: None };
        let own_p = serde_json::json!([[0.0, 0.0], [1.0, 1.0]]);
        let own_b = serde_json::json!([0.0]);
        let lay_p = serde_json::json!([[0.0, 0.0], [0.5, 1.0], [1.0, 1.0]]);
        let lay_b = serde_json::json!([0.4, -0.4]);
        let parse = |v: &Value| -> Vec<[f32; 2]> {
            v.as_array().unwrap().iter().map(|q| {
                let q = q.as_array().unwrap();
                [q[0].as_f64().unwrap() as f32, q[1].as_f64().unwrap() as f32]
            }).collect()
        };
        let nums = |v: &Value| -> Vec<f32> {
            v.as_array().unwrap().iter().map(|b| b.as_f64().unwrap() as f32).collect()
        };
        let close = |a: &[f32], b: &[f32]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
        };
        let mut n = node(1, 1.0);
        n.params.insert("points".into(), own_p.clone());
        n.params.insert("biases".into(), own_b.clone());
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![pts(lay_p.clone()), bias(lay_b.clone())],
                ..Default::default()
            }],
            ..Default::default()
        };
        // On: exactly the layer's - the target shape lands whole, dots and bends.
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert_eq!(parse(&g.nodes[0].params["points"]), parse(&lay_p), "on: the layer's dots");
        assert!(close(&nums(&g.nodes[0].params["biases"]), &nums(&lay_b)), "and its bends");
        // Barely on: the patch's own shape still stands, read wherever the layer
        // puts an extra dot.
        let g = apply(&base, &[("a".into(), 0.01)]);
        assert!(close(&nums(&g.nodes[0].params["biases"]), &[0.004, -0.004]), "the bends barely moved: {:?}", nums(&g.nodes[0].params["biases"]));
        // Half way: both curves' dots stand, at heights lerped between the two
        // curves' samples, and the bends morph with them.
        let g = apply(&base, &[("a".into(), 0.5)]);
        let got = &g.nodes[0].params;
        let bp = parse(&got["points"]);
        let bb = nums(&got["biases"]);
        assert_eq!(bp.len(), 3, "the dots of both curves");
        assert_eq!(bp[1], [0.5, 0.75], "the layer's middle dot, at half its height");
        assert!(close(&bb, &[0.2, -0.2]), "the bends morph: {bb:?}");
        // And the blended shape samples as the two curves' samples lerped - the
        // transition is the shape, not a resampled sketch of it.
        let ap = parse(&own_p);
        let cp = parse(&lay_p);
        let ab = nums(&own_b);
        let cb = nums(&lay_b);
        for x in [0.05f32, 0.2, 0.35, 0.6, 0.8, 0.95] {
            let want = crate::sample_curve(&ap, x, &ab) * 0.5 + crate::sample_curve(&cp, x, &cb) * 0.5;
            let got = crate::sample_curve(&bp, x, &bb);
            assert!((got - want).abs() < 1e-4, "at x={x}: blended {got} vs lerped samples {want}");
        }
        // A layer that shifts only the bends morphs them over the patch's dots.
        let mut n = node(1, 1.0);
        n.params.insert("points".into(), own_p.clone());
        n.params.insert("biases".into(), own_b);
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![bias(serde_json::json!([0.6]))], ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert_eq!(parse(&g.nodes[0].params["points"]), parse(&own_p), "dots unmoved");
        assert!(close(&nums(&g.nodes[0].params["biases"]), &[0.3]), "the bend at half: {:?}", nums(&g.nodes[0].params["biases"]));
        // A list of words stays binary, as it was.
        let mut n = node(1, 1.0);
        n.params.insert("labels".into(), serde_json::json!(["a", "b"]));
        let base = ProcessingGraph {
            nodes: vec![n],
            layers: vec![LayerSnap { id: "a".into(), overrides: vec![crate::graph::LayerOverride { path: vec![1], key: "labels".into(), value: serde_json::json!(["a", "b", "c"]), base: None }], ..Default::default() }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 0.4)]);
        assert_eq!(g.nodes[0].params["labels"], serde_json::json!(["a", "b"]), "a word list is no morph");
    }

    /// A shift on a param the node omits - a node keeps no param at its module's
    /// default - blends from the base recorded on the override, landing on the
    /// number the UI preview showed. RWS's `rws` at its default 1.0, shifted by
    /// -0.8, gives 0.2.
    #[test]
    fn a_shift_on_an_omitted_param_adds_to_the_recorded_base() {
        let mut one = node(1, 1.0);
        one.params.remove("gain"); // the node omits it, standing at its default
        let base = ProcessingGraph {
            nodes: vec![one],
            layers: vec![LayerSnap {
                id: "a".into(),
                overrides: vec![crate::graph::LayerOverride {
                    path: vec![1],
                    key: "gain".into(),
                    value: Value::from(-0.8),
                    base: Some(Value::from(1.0)),
                }],
                modulation: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let g = apply(&base, &[("a".into(), 1.0)]);
        assert!((g.nodes[0].params["gain"].as_f64().unwrap() - 0.2).abs() < 1e-9, "1 + (-0.8)");
        let g = apply(&base, &[("a".into(), 0.5)]);
        assert!((g.nodes[0].params["gain"].as_f64().unwrap() - 0.6).abs() < 1e-9, "1 + (-0.8) * 0.5");
    }

    fn gain_of(g: &ProcessingGraph, uid: usize) -> f64 {
        g.nodes.iter().find(|n| n.node_uid == uid).unwrap().params["gain"].as_f64().unwrap()
    }
}
