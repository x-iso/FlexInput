//! AutoMap Batch Math: the Splitter's shape with arithmetic on the pins it picks.
//!
//! The node takes an AutoMap bus, lists the pins the user picked off it (as a
//! Splitter does: `output_pin_ids[0]` = "automap_pass", `[1..]` = the picked pin
//! ids, parallel to `node.outputs`), names one of four operations in the header
//! (`math_op`), and applies a Float wired into its **Value** pin to every picked
//! pin.
//!
//! The bus is handed on under `collector:{uid}` (as the AutoMap Response Curve
//! and the JSM/ASTH nodes do — the node is in `republishes_automap_bus`), so a
//! downstream node reads the forward bus from that key. For each picked pin:
//!   • its **output port** carries the modified signal, and
//!   • when that port has **no wire**, the modified signal is written back onto
//!     the bus under `collector:{uid}` (with the stick's axis/Vec2 twins kept in
//!     step, via `write_curved_pin`), so it follows the passthrough path.
//! A port that *is* wired leaves the bus untouched for that pin: the user took
//! the value off the bus, so the bus keeps passing the original through.
//!
//! With nothing on the Value pin the node is a pass-through — no math applied.

use super::*;
use glam::Vec4;

/// The module's id.
pub const AUTOMAP_MATH_ID: &str = "module.automap_math";
/// The header dropdown's choice: which operation the **Value** pin applies.
pub const AUTOMAP_MATH_OP_PARAM: &str = "math_op";
/// Per-output "is there a wire on this output port?" flags, stamped by the graph
/// builder (parallel to `output_pin_ids`). An unwired picked pin publishes its
/// modified value onto the passthrough bus; a wired one only drives its port.
pub const AUTOMAP_MATH_OUT_WIRED_PARAM: &str = "_am_math_out_wired";

/// The operations, in the order the header offers them, as `(param, label)`.
pub const AUTOMAP_MATH_OPS: [(&str, &str); 4] = [
    ("add", "Add"),
    ("subtract", "Subtract"),
    ("multiply", "Multiply"),
    ("divide", "Divide"),
];

/// The stored op, defaulting to Add when a node has none.
pub fn automap_math_op(params: &HashMap<String, Value>) -> &'static str {
    params
        .get(AUTOMAP_MATH_OP_PARAM)
        .and_then(|v| v.as_str())
        .and_then(|s| AUTOMAP_MATH_OPS.iter().find(|(id, _)| *id == s))
        .map(|(id, _)| *id)
        .unwrap_or("add")
}

/// The operation's word, for a tooltip. `"add"` → `"Add"`.
pub fn automap_math_op_label(op: &str) -> &'static str {
    AUTOMAP_MATH_OPS
        .iter()
        .find(|(id, _)| *id == op)
        .map(|(_, label)| *label)
        .unwrap_or("Add")
}

/// The operation's glyph, for the **Value** pin's label on a slim module. The
/// same symbols the plain Math modules wear as header marks: `+ − × ÷`.
pub fn automap_math_op_glyph(op: &str) -> &'static str {
    match op {
        "subtract" => "\u{2212}",
        "multiply" => "\u{d7}",
        "divide" => "\u{f7}",
        _ => "+",
    }
}

/// `a <op> k`, one scalar. A divide by zero reads as zero, as the plain Divide
/// module's guards do — never an infinity.
fn math1(op: &str, a: f32, k: f32) -> f32 {
    match op {
        "subtract" => a - k,
        "multiply" => a * k,
        "divide" => {
            if k == 0.0 {
                0.0
            } else {
                a / k
            }
        }
        _ => a + k,
    }
}

/// Apply the chosen operation to one signal with scalar `k`. A vector is
/// operated on componentwise against `k` splatted; scalars (Float, Int, Bool,
/// and the components of a Vec4) are read as floats, as the plain Math modules
/// coerce them — so Add on a button reads it as 0/1 and emits a Float.
fn apply_math(op: &str, sig: Signal, k: f32) -> Signal {
    match sig {
        Signal::Float(f) => Signal::Float(math1(op, f, k)),
        Signal::Int(i) => Signal::Float(math1(op, i as f32, k)),
        Signal::Bool(b) => Signal::Float(math1(op, b as u8 as f32, k)),
        Signal::Vec2(v) => Signal::Vec2(Vec2::new(math1(op, v.x, k), math1(op, v.y, k))),
        Signal::Vec4(o) => Signal::Vec4(Vec4::new(
            math1(op, o.x, k),
            math1(op, o.y, k),
            math1(op, o.z, k),
            math1(op, o.w, k),
        )),
    }
}

/// Evaluate one AutoMap Batch Math node: republish the forward bus under
/// `collector:{uid}`, compute the modified value for every picked pin, publish
/// each unwired pin's modified value onto that bus, and return the per-output
/// values (slot 0 = the passthrough sentinel = None). `inputs[1]` is the **Value**
/// pin's Float.
pub(crate) fn eval_automap_math_node(
    snap: &NodeSnap,
    uid: usize,
    dev_sigs: &BusMap,
    collector_sigs: &mut BusMap,
    inputs: &[Option<Signal>],
) -> Vec<Option<Signal>> {
    republish_bus_as_collector(snap, uid, dev_sigs, collector_sigs);
    let key = format!("collector:{uid}");
    let op = automap_math_op(&snap.params);
    let dev_id = snap
        .params
        .get("_automap_device_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    // The Value pin: no wire means no math (a pass-through).
    let k = inputs.get(1).and_then(|s| *s).map(|s| s.as_float());

    // Per-output wiredness, parallel to output_pin_ids; absent ⇒ treat every
    // port as wired (the conservative reading: publish only where the graph
    // builder told us a port is empty).
    let wired: Vec<bool> = snap
        .params
        .get(AUTOMAP_MATH_OUT_WIRED_PARAM)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| v.as_bool().unwrap_or(true)).collect())
        .unwrap_or_default();

    let mut out: Vec<Option<Signal>> = Vec::with_capacity(snap.n_outputs.max(1));
    out.push(None); // slot 0: the AutoMap passthrough carries no Signal value.
    for i in 1..snap.n_outputs {
        let pin = snap.output_pin_ids.get(i).map(|s| s.as_str()).unwrap_or("");
        if pin.is_empty() || pin == "automap_pass" {
            out.push(None);
            continue;
        }
        // The pin's value on the bus it was picked from: the republished
        // collector key first, then the raw device samples, then a MIDI pin's
        // rest (MIDI publishes only pins away from rest).
        let raw = collector_sigs
            .get_pin(&key, &pin)
            .copied()
            .or_else(|| dev_sigs.get_pin(&dev_id, &pin).copied())
            .or_else(|| flexinput_core::midi::parse_pin(pin).map(|p| p.rest_value()));
        let modified = match (raw, k) {
            (Some(sig), Some(k)) => Some(apply_math(op, sig, k)),
            (Some(sig), None) => Some(sig), // Value unwired: pass through unchanged.
            (None, _) => None,
        };
        // Unwired port ⇒ the modified signal rides the bus downstream.
        if !wired.get(i).copied().unwrap_or(true) {
            if let Some(m) = modified {
                write_curved_pin(&key, pin, m, collector_sigs);
                mark_produced(&key, pin, collector_sigs);
            }
        }
        out.push(modified);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(op: &str, pins: &[&str], wired: &[bool]) -> NodeSnap {
        let mut params = HashMap::new();
        params.insert(AUTOMAP_MATH_OP_PARAM.into(), Value::String(op.into()));
        params.insert("_automap_device_id".into(), Value::String("pad".into()));
        params.insert(
            AUTOMAP_MATH_OUT_WIRED_PARAM.into(),
            Value::Array(wired.iter().map(|&b| Value::Bool(b)).collect()),
        );
        NodeSnap {
            node_uid: 7,
            module_id: AUTOMAP_MATH_ID.into(),
            params,
            n_outputs: pins.len(),
            input_sources: vec![None; pins.len()],
            device_id: None,
            output_pin_ids: pins.iter().map(|s| s.to_string()).collect(),
            aux_f32_override: None,
            sink_target: None,
            inline_subgraph: None,
        }
    }

    fn dev_sigs_with(pins: &[(&str, Signal)]) -> BusMap {
        let mut m = BusMap::default();
        for (pin, sig) in pins {
            m.set_pin("pad", pin, *sig);
        }
        m
    }

    #[test]
    fn an_unwired_pick_publishes_the_modified_pin_onto_the_bus() {
        let mut snap = snap("multiply", &["automap_pass", "left_stick"], &[false, false]);
        // slot 0 wired flag is unused. A pad carries each stick as a Vec2 AND as
        // its two axes, so the bus has all three forms to keep in step.
        let dev = dev_sigs_with(&[
            ("left_stick", Signal::Vec2(Vec2::new(0.4, -0.4))),
            ("left_stick_x", Signal::Float(0.4)),
            ("left_stick_y", Signal::Float(-0.4)),
        ]);
        let mut coll = BusMap::default();
        let out = eval_automap_math_node(
            &mut snap,
            7,
            &dev,
            &mut coll,
            &[None, Some(Signal::Float(2.0))],
        );
        assert_eq!(out[1], Some(Signal::Vec2(Vec2::new(0.8, -0.8))));
        // The bus carries the modified stick, and its twin axes in step.
        assert_eq!(
            coll.get_pin("collector:7", "left_stick"),
            Some(&Signal::Vec2(Vec2::new(0.8, -0.8)))
        );
        assert_eq!(
            coll.get_pin("collector:7", "left_stick_x"),
            Some(&Signal::Float(0.8))
        );
        assert_eq!(
            coll.get_pin("collector:7", "left_stick_y"),
            Some(&Signal::Float(-0.8))
        );
    }

    #[test]
    fn a_wired_pick_drives_its_port_but_leaves_the_bus_raw() {
        let mut snap = snap("add", &["automap_pass", "left_stick_x"], &[false, true]);
        let dev = dev_sigs_with(&[("left_stick_x", Signal::Float(0.25))]);
        let mut coll = BusMap::default();
        let out = eval_automap_math_node(
            &mut snap,
            7,
            &dev,
            &mut coll,
            &[None, Some(Signal::Float(0.5))],
        );
        assert_eq!(out[1], Some(Signal::Float(0.75)));
        // The bus keeps the raw value: the port is wired, so the bus is untouched.
        assert_eq!(
            coll.get_pin("collector:7", "left_stick_x"),
            Some(&Signal::Float(0.25))
        );
    }

    #[test]
    fn no_value_wired_is_a_pass_through() {
        let mut snap = snap("divide", &["automap_pass", "left_stick"], &[false, false]);
        let dev = dev_sigs_with(&[("left_stick", Signal::Vec2(Vec2::new(0.1, 0.2)))]);
        let mut coll = BusMap::default();
        let out = eval_automap_math_node(&mut snap, 7, &dev, &mut coll, &[None, None]);
        assert_eq!(out[1], Some(Signal::Vec2(Vec2::new(0.1, 0.2))));
        assert_eq!(
            coll.get_pin("collector:7", "left_stick"),
            Some(&Signal::Vec2(Vec2::new(0.1, 0.2)))
        );
    }

    #[test]
    fn divide_by_zero_reads_as_zero() {
        let mut snap = snap("divide", &["automap_pass", "accel_x"], &[false, false]);
        let dev = dev_sigs_with(&[("accel_x", Signal::Float(0.5))]);
        let mut coll = BusMap::default();
        let out = eval_automap_math_node(
            &mut snap,
            7,
            &dev,
            &mut coll,
            &[None, Some(Signal::Float(0.0))],
        );
        assert_eq!(out[1], Some(Signal::Float(0.0)));
    }
}
