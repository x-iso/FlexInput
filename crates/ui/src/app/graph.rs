//! Processing-graph snapshot building, AutoMap device tracing across
//! sub-patch boundaries, and display-state sync back into the UI snarls.

use super::*;

// ── Processing-thread graph snapshot builder ──────────────────────────────────

/// A linked-list frame used by `find_automap_device` to track the outer snarl(s)
/// when descending into nested subpatches. An inlet in an inner snarl uses the top
/// frame to pop back to the outer snarl and continue tracing the AutoMap wire chain.
pub(crate) struct AutomapParent<'a> {
    snarl: &'a Snarl<NodeData>,
    /// NodeId of the subpatch node in `snarl` that we descended through.
    subpatch_id: NodeId,
    prev: Option<&'a AutomapParent<'a>>,
}

/// Reconstructs the eval-side `outer_uid` value at the depth of `p` by folding
/// `namespaced_uid` over the subpatch-id chain from root to `p`. Matches the
/// chain that `eval_subgraph` builds as it descends recursively.
pub(crate) fn fold_outer_uid(p: &AutomapParent<'_>) -> usize {
    match p.prev {
        None => p.subpatch_id.0,
        Some(prev) => flexinput_engine::namespaced_uid(fold_outer_uid(prev), p.subpatch_id.0),
    }
}

/// Walks `snarl` and (recursively) any subpatch inner snarls, populating
/// `extra.last_signals` and `extra.history` from the latest eval results.
/// `parent_uid` is `None` at the root, `Some(ns_uid)` when recursing into a
/// subpatch — matching the `outer_uid` that `eval_subgraph` used so inner
/// nodes look up their own samples.
pub(crate) fn apply_display_state(
    snarl: &mut Snarl<NodeData>,
    parent_uid: Option<usize>,
    last_inputs: &HashMap<usize, Vec<Option<Signal>>>,
    last_outputs: &HashMap<usize, Vec<Option<Signal>>>,
    scope_lookup: &mut HashMap<usize, Vec<Vec<Option<f32>>>>,
) {
    let ids: Vec<NodeId> = snarl.nodes_ids_data().map(|(id, _)| id).collect();
    for id in ids {
        let uid = match parent_uid {
            None => id.0,
            Some(p) => flexinput_engine::namespaced_uid(p, id.0),
        };
        if let Some(node) = snarl.get_node_mut(id) {
            if let Some(sigs) = last_inputs.get(&uid) {
                node.extra.last_signals = sigs.clone();
            }
            if let Some(outs) = last_outputs.get(&uid) {
                node.extra.last_out = outs.clone();
            }
            // Switch: the engine reconciles UI clicks + direct/latch inputs
            // and emits the resulting Bool as output[0]. Mirror that back into
            // `params["active"]` so the UI body reads a value that's already
            // in sync with the wires next frame.
            if node.module_id == "module.switch" {
                if let Some(Some(flexinput_core::Signal::Bool(b))) = node.extra.last_out.first() {
                    let cur = node.params.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
                    if cur != *b {
                        node.params.insert("active".to_string(), serde_json::Value::Bool(*b));
                    }
                }
            }
            // Scope samples: move (drain) the per-uid bucket out of
            // scope_lookup instead of cloning each `Vec<Option<f32>>`.
            // Each sample becomes a single push_back into the history
            // ring with no intermediate copy.
            if let Some(samples) = scope_lookup.remove(&uid) {
                let is_trigscope = node.module_id == "display.trigscope";
                if is_trigscope {
                    let win_samples = {
                        let win_ms = node.params.get("ts_win_ms").and_then(|v| v.as_f64()).unwrap_or(200.0).clamp(10.0, 10_000.0) as f32;
                        (win_ms / 1000.0 * current_sample_rate() as f32) as usize
                    };
                    for s in samples {
                        let trig_val = s.first().copied().flatten().unwrap_or(0.0);
                        let rising = node.extra.trig_prev <= 0.0 && trig_val > 0.0;
                        node.extra.trig_prev = trig_val;
                        if rising && !node.extra.trig_armed {
                            // A capture starts with what led up to the trigger,
                            // so the scope can scroll back before it.
                            node.extra.trig_armed = true;
                            let pre: Vec<Vec<Option<f32>>> = node.extra.history.iter().cloned().collect();
                            node.extra.trig_acc = std::sync::Arc::new(crate::canvas::node::TrigCapture { t0: pre.len(), rows: pre });
                        }
                        if node.extra.trig_armed {
                            let acc = std::sync::Arc::make_mut(&mut node.extra.trig_acc);
                            acc.rows.push(s.clone());
                            if acc.rows.len() - acc.t0 >= win_samples {
                                node.extra.trig_capture = Some(std::mem::take(&mut node.extra.trig_acc));
                                node.extra.trig_armed = false;
                            }
                        }
                        // The rolling lead-up the next capture starts from.
                        let h = std::sync::Arc::make_mut(&mut node.extra.history);
                        if h.len() >= HISTORY_LEN { h.pop_front(); }
                        h.push_back(s);
                    }
                } else if node.module_id == "display.oscilloscope"
                    && node.params.get("osc_freeze").and_then(|v| v.as_bool()) == Some(true)
                {
                    // Frozen: hold what is shown — the samples are dropped here,
                    // so the body, a sub-patch editor and a pinned copy (which
                    // all show this history) freeze together.
                } else {
                    let h = std::sync::Arc::make_mut(&mut node.extra.history);
                    for s in samples {
                        if h.len() >= HISTORY_LEN { h.pop_front(); }
                        h.push_back(s);
                    }
                }
            }
        }
        // Recurse into subpatch inner snarl.
        let child_uid = uid;
        let is_subpatch = snarl.get_node(id).map(|n| n.module_id == "subpatch").unwrap_or(false);
        if is_subpatch {
            if let Some(node) = snarl.get_node_mut(id) {
                if let Some(sp) = node.subpatch.as_mut() {
                    apply_display_state(&mut sp.snarl, Some(child_uid), last_inputs, last_outputs, scope_lookup);
                }
            }
        }
    }
}

/// Copy live display state (`NodeData.extra`) from `src` snarl into `dst` snarl,
/// matching nodes by `NodeId`, recursing through sub-patches.
///
/// `extra` is `#[serde(skip)]` runtime-only data — scope history, last-signal
/// readouts, meter values — refreshed each frame by `apply_display_state` on the
/// tab canvas (and its nested `node.subpatch.snarl` copies). The sub-patch editor
/// renders a SEPARATE clone of that inner snarl, so its nodes' `extra` would
/// otherwise be frozen at the moment the editor opened. This pushes the fresh
/// `extra` across the boundary every frame WITHOUT touching positions, params,
/// wires, or the node set (all owned by the editor), so live visuals animate in
/// the editor without reverting in-progress edits. NodeIds line up because the
/// editor was seeded from a clone of `sp.snarl` and writes its full snarl back,
/// keeping the slab slots aligned.
/// Drop the live display buffers (scope history, trigger-scope capture) from a
/// snarl that is only kept as an undo/redo snapshot, recursively. They are
/// display-only, and every snapshot used to hold its own copy — up to 20k
/// samples per scope, ×50 snapshots per canvas. Undo/redo hand the live
/// buffers across with [`carry_display_buffers`] instead.
pub(crate) fn strip_display_buffers(snarl: &mut Snarl<NodeData>) {
    for (_, node) in snarl.nodes_ids_data_mut() {
        let extra = &mut node.value.extra;
        extra.history = Default::default();
        extra.trig_acc = Default::default();
        extra.trig_capture = None;
        if let Some(sp) = node.value.subpatch.as_mut() {
            strip_display_buffers(&mut sp.snarl);
        }
    }
}

/// Move the live display buffers from `from` (the snarl being replaced) onto
/// the same nodes of `to` (a restored undo/redo snapshot, stripped), recursing
/// into matching sub-patches — so scopes keep running across an undo instead
/// of starting over empty.
pub(crate) fn carry_display_buffers(to: &mut Snarl<NodeData>, from: &mut Snarl<NodeData>) {
    let ids: Vec<NodeId> = to.nodes_ids_data().map(|(id, _)| id).collect();
    for id in ids {
        let (Some(dst), Some(src)) = (to.get_node_mut(id), from.get_node_mut(id)) else { continue };
        dst.extra.history = std::mem::take(&mut src.extra.history);
        dst.extra.trig_acc = std::mem::take(&mut src.extra.trig_acc);
        dst.extra.trig_capture = src.extra.trig_capture.take();
        dst.extra.trig_prev = src.extra.trig_prev;
        dst.extra.trig_armed = src.extra.trig_armed;
        if let (Some(dsp), Some(ssp)) = (dst.subpatch.as_mut(), src.subpatch.as_mut()) {
            carry_display_buffers(&mut dsp.snarl, &mut ssp.snarl);
        }
    }
}

pub(crate) fn sync_display_state_into(dst: &mut Snarl<NodeData>, src: &Snarl<NodeData>) {
    let ids: Vec<NodeId> = dst.nodes_ids_data().map(|(id, _)| id).collect();
    for id in ids {
        if let Some(src_node) = src.get_node(id) {
            let src_extra = src_node.extra.clone();
            if let Some(dst_node) = dst.get_node_mut(id) {
                dst_node.extra = src_extra;
            }
        }
        // Recurse into matching sub-patch nodes so nested editors (and pinned
        // bodies showing nested scopes) also receive fresh display state.
        let is_sub = dst.get_node(id).map(|n| n.module_id == "subpatch").unwrap_or(false);
        if is_sub {
            // Take the source child snarl out by reborrow to avoid aliasing dst.
            let src_child = src.get_node(id).and_then(|n| n.subpatch.as_ref()).map(|sp| &sp.snarl);
            if let Some(src_child) = src_child {
                if let Some(dst_node) = dst.get_node_mut(id) {
                    if let Some(dst_sp) = dst_node.subpatch.as_mut() {
                        sync_display_state_into(&mut dst_sp.snarl, src_child);
                    }
                }
            }
        }
    }
}

/// True when `id` names a real I/O device (physical pad, MIDI port, or virtual
/// sink) rather than a synthetic AutoMap-bus key (`collector:`, `remap:`,
/// `forksel:`, `combiner:`, `lean:`). Used to decide when to fall back to the
/// underlying physical device for feedback (reverse) routing.
/// True when `id` names a physical GAMEPAD, whichever backend surfaced it:
/// `gilrs:` (native), `sdl:` (the route-all-through-SDL switch), or `jc2:`
/// (Joy-Con 2 over Bluetooth LE).
///
/// Prefer this over hand-written prefix checks. Every time a backend was added,
/// the sites that forgot its prefix failed silently — a pad that produced input
/// fine but could never receive rumble, or was never masked. Sites that
/// deliberately cover only SOME backends spell that out inline instead of
/// calling this.
pub(crate) fn is_physical_pad_id(id: &str) -> bool {
    id.starts_with("gilrs:")
        || id.starts_with("sdl:")
        || id.starts_with("jc2:")
        // Bluetooth Classic pads on our own dongle. Windows binds no driver
        // to these either, so like `jc2:` they can never collide with a
        // gilrs/SDL entry for the same hardware.
        || id.starts_with("btc:")
}

pub(crate) fn is_real_device_id(id: &str) -> bool {
    is_physical_pad_id(id)
        || id.starts_with("midi_in:")
        || id.starts_with("midi_out:")
        || id.starts_with("virtual.")
}

/// Every real device an AutoMap chain draws from, for UI capture — the
/// many-device counterpart of [`find_automap_device_id_for_viewer`].
///
/// Usually that is one device. But an AutoMap Combiner MERGES all of its ports
/// (a gamepad and a MIDI port, say — pins that never compete), and resolving
/// it to one device made a Remapper's Learn hear only whichever sat on port 0.
/// So a Combiner contributes every port's devices; any other node with an
/// AutoMap input is followed upstream; and whatever this walk can't see past (a
/// sub-patch inlet, say) falls back to the single-device resolver.
pub fn find_automap_device_ids_for_viewer(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |id: String, out: &mut Vec<String>| {
        if !out.contains(&id) {
            out.push(id);
        }
    };
    let Some(node) = snarl.get_node(src.node) else { return out };
    let automap_inputs: Vec<usize> = node.inputs.iter().enumerate()
        .filter(|(_, p)| p.signal_type == SignalType::AutoMap)
        .map(|(i, _)| i)
        .collect();
    let upstream_of = |i: usize| snarl.in_pin(InPinId { node: src.node, input: i }).remotes.first().copied();
    // A Fork / Selector output is its own bus key (`forksel:`), which is what
    // the single-device resolver answers for it; a sub-patch inlet continues in
    // the parent snarl, where a Combiner may sit.
    let stops_here = matches!(node.module_id.as_str(), "module.automap_fork" | "module.automap_selector");
    if node.module_id == "subpatch.inlet" {
        if let (Some(p), Some(pin_idx)) = (
            parent,
            node.params.get("pin_index").and_then(|v| v.as_u64()),
        ) {
            let outer_in = p.snarl.in_pin(InPinId { node: p.subpatch_node_id, input: pin_idx as usize });
            if let Some(&up) = outer_in.remotes.first() {
                return find_automap_device_ids_for_viewer(p.snarl, up, p.prev);
            }
        }
    } else if stops_here {
        // Answered by the single-device resolver below.
    } else if node.module_id == "device.source" {
        if let Some(id) = node.params.get("device_id").and_then(|v| v.as_str()) {
            push(id.to_string(), &mut out);
        }
    } else if node.module_id == "module.automap_combiner" {
        for i in automap_inputs {
            if let Some(up) = upstream_of(i) {
                for id in find_automap_device_ids_for_viewer(snarl, up, parent) {
                    push(id, &mut out);
                }
            }
        }
    } else if let Some(up) = automap_inputs.first().and_then(|&i| upstream_of(i)) {
        for id in find_automap_device_ids_for_viewer(snarl, up, parent) {
            push(id, &mut out);
        }
    }
    if out.is_empty() {
        if let Some(id) = find_automap_device_id_for_viewer(snarl, src, parent) {
            out.push(id);
        }
    }
    out
}

/// The canonical pins the bus feeding `node`'s AutoMap `input_idx` carries that no
/// physical device ever publishes — the ones bus-shaping modules **add** to the bus
/// they hand on (`automap::bus_extra_pins`): `gyro_2d` from a 3DOF to 2D, `mouse_move`
/// from RWS Aim. They never appear in `last_signals` (raw device signals only), so a
/// picker that lists only what the upstream pad carries misses them; the Response Curve
/// uses this to offer a module's own output alongside the pad's signals. Follows the
/// same chain as [`find_automap_device_ids_for_viewer`] (through a Fork/Selector's
/// passthrough, every Combiner port, and an inlet back to the parent snarl), stopping
/// at the `device.source`s whose pins the carried test already covers.
pub fn automap_bus_extra_pins(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    input_idx: usize,
    parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let pin = snarl.in_pin(InPinId { node: node_id, input: input_idx });
    if let Some(&src) = pin.remotes.first() {
        automap_chain_extra_pins(snarl, src, parent, 0, &mut out);
    }
    out
}

fn automap_chain_extra_pins(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
    depth: u32,
    out: &mut Vec<&'static str>,
) {
    if depth > 16 {
        return;
    }
    let Some(node) = snarl.get_node(src.node) else { return };
    for p in flexinput_core::automap::bus_extra_pins(&node.module_id) {
        if !out.contains(p) {
            out.push(p);
        }
    }
    // A physical pad is the source; its own pins are matched by the carried test.
    if node.module_id == "device.source" {
        return;
    }
    let automap_inputs: Vec<usize> = node.inputs.iter().enumerate()
        .filter(|(_, p)| p.signal_type == SignalType::AutoMap)
        .map(|(i, _)| i)
        .collect();
    let upstream_of = |i: usize| snarl.in_pin(InPinId { node: src.node, input: i }).remotes.first().copied();
    // An inlet continues in the parent snarl, where the module that feeds it sits.
    if node.module_id == "subpatch.inlet" {
        if let (Some(p), Some(pin_idx)) = (parent, node.params.get("pin_index").and_then(|v| v.as_u64())) {
            let outer_in = p.snarl.in_pin(InPinId { node: p.subpatch_node_id, input: pin_idx as usize });
            if let Some(&up) = outer_in.remotes.first() {
                automap_chain_extra_pins(p.snarl, up, p.prev, depth + 1, out);
            }
        }
        return;
    }
    // A Combiner's bus is the union of its ports, so every port can contribute.
    if node.module_id == "module.automap_combiner" {
        for i in automap_inputs {
            if let Some(up) = upstream_of(i) {
                automap_chain_extra_pins(snarl, up, parent, depth + 1, out);
            }
        }
        return;
    }
    // Everything else (passthroughs, Fork/Selector, a Response Curve…) feeds from
    // its first AutoMap input: keep walking back to the module that shaped it.
    if let Some(up) = automap_inputs.first().and_then(|&i| upstream_of(i)) {
        automap_chain_extra_pins(snarl, up, parent, depth + 1, out);
    }
}

/// Public helper for the viewer: resolve an AutoMap chain back to the
/// originating physical device id (or a sensible fallback) for UI capture.
/// Returns `Some(device_id)` when resolved, or `None` when not wired.
pub fn find_automap_device_id_for_viewer(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
) -> Option<String> {
    // Mirror of `find_automap_device_rec` but accepting the viewer's
    // `AutomapGlowParent` chain so the UI can resolve AutoMap origins when
    // rendering inner canvases. Returns (dev_id, pins, fallback) and we
    // surface the fallback or dev_id to the caller.
    fn rec(
        snarl: &Snarl<NodeData>,
        src: OutPinId,
        parents: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
    ) -> Option<(String, Vec<String>, Option<String>)> {
        let node = snarl.get_node(src.node)?;
        if node.module_id == "device.source" {
            let dev_id = node.params.get("device_id")?.as_str()?.to_string();
            let pin_ids: Vec<String> = node.params.get("output_pin_ids")?.as_array()?
                .iter().map(|v| v.as_str().unwrap_or("").to_string()).collect();
            return Some((dev_id, pin_ids, None));
        }
        // Touch Zones mapping mode = injector under `touchmap:{uid}` (mirror of
        // find_automap_device_rec); ports mode = passthrough (next arm).
        // The Virtual Menu is ALWAYS an injector (`menumap:{uid}`) — its
        // suppression applies in ports mode too.
        if node.module_id == "module.menu"
            || (node.module_id == "module.touch_zones"
                && node.params.get("zone_mode").and_then(|v| v.as_str()) == Some("mapping"))
        {
            let upstream_dev_id = node.inputs.iter()
                .position(|p| p.signal_type == SignalType::AutoMap)
                .and_then(|am_idx| {
                    let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                    in_pin.remotes.first().copied()
                })
                .and_then(|s| rec(snarl, s, parents).map(|(id, _, fallback)| fallback.unwrap_or(id)));
            let map_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let prefix = if node.module_id == "module.menu" { "menumap" } else { "touchmap" };
            let map_id = format!("{prefix}:{map_uid}");
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            return Some((map_id, canonical_pins, upstream_dev_id));
        }
        if node.module_id == "module.automap_split"
            || node.module_id == "module.feedback_control"
            || node.module_id == "module.touch_zones"
            || node.module_id == "module.input_viewer"
        {
            let am_idx = node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap)?;
            let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
            let upstream = *in_pin.remotes.first()?;
            return rec(snarl, upstream, parents);
        }
        if node.module_id == "module.automap_fork" || node.module_id == "module.automap_selector" {
            let node_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let collector_id = format!("forksel:{}:{}", node_uid, src.output);
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            return Some((collector_id, canonical_pins, None));
        }
        // Modules that re-publish the AutoMap bus into their OWN `collector:{uid}`
        // key (see module_ui_info): a node downstream of one must read from that
        // collector key — not recurse past it like feedback_control does.
        if crate::module_ui_info::republishes_automap_bus(&node.module_id) {
            let upstream_dev_id = node.inputs.iter()
                .position(|p| p.signal_type == SignalType::AutoMap)
                .and_then(|am_idx| {
                    let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                    in_pin.remotes.first().copied()
                })
                .and_then(|s| rec(snarl, s, parents).map(|(id, _, fallback)| fallback.unwrap_or(id)));
            let collector_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let collector_id = format!("collector:{}", collector_uid);
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            return Some((collector_id, canonical_pins, upstream_dev_id));
        }
        if node.module_id == "module.automap_combiner" {
            let combiner_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let combiner_id = format!("combiner:{}", combiner_uid);
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            // The one device a single-device reader (skin, touchpad, live analog
            // level, the overlay's pass-through) should use: the first PAD among
            // the ports, whatever port it is on. Taking port 0 made a MIDI port
            // wired there hide the pad beside it. Capture reads every port
            // instead — see `find_automap_device_ids_for_viewer`.
            let candidates: Vec<String> = (0..node.inputs.len())
                .filter_map(|i| {
                    if node.inputs[i].signal_type != SignalType::AutoMap { return None; }
                    let in_pin = snarl.in_pin(InPinId { node: src.node, input: i });
                    let &s = in_pin.remotes.first()?;
                    rec(snarl, s, parents).map(|(id, _, fallback)| fallback.unwrap_or(id))
                })
                .collect();
            let upstream_dev_id = candidates.iter()
                .find(|id| is_physical_pad_id(id))
                .or_else(|| candidates.first())
                .cloned();
            return Some((combiner_id, canonical_pins, upstream_dev_id));
        }
        if node.module_id == "module.remapper" {
            let upstream_dev_id = node.inputs.iter()
                .position(|p| p.signal_type == SignalType::AutoMap)
                .and_then(|am_idx| {
                    let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                    in_pin.remotes.first().copied()
                })
                .and_then(|s| rec(snarl, s, parents).map(|(id, _, fallback)| fallback.unwrap_or(id)));
            let remap_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let remap_id = format!("remap:{}", remap_uid);
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            return Some((remap_id, canonical_pins, upstream_dev_id));
        }
        if node.module_id == "processing.gyro_3dof" {
            let pin_type = node.outputs.get(src.output).map(|p| p.signal_type);
            if pin_type != Some(SignalType::AutoMap) { return None; }
            let lean_uid = match parents {
                None => src.node.0,
                Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid_app(p), src.node.0),
            };
            let lean_id = format!("lean:{}", lean_uid);
            let canonical_pins: Vec<String> = flexinput_core::automap::ALL_PINS
                .iter().map(|p| p.id.to_string()).collect();
            return Some((lean_id, canonical_pins, None));
        }
        if node.module_id == "subpatch" {
            let sp = node.subpatch.as_ref()?;
            let outlet_id: NodeId = sp.snarl.nodes_ids_data()
                .find(|(_, n)| n.value.module_id == "subpatch.outlet"
                    && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                        == Some(src.output as u64))
                .map(|(id, _)| id)?;
            let outlet_in = sp.snarl.in_pin(InPinId { node: outlet_id, input: 0 });
            let inner_upstream = *outlet_in.remotes.first()?;
            let frame = crate::canvas::viewer::AutomapGlowParent { snarl, subpatch_node_id: src.node, prev: parents };
            return rec(&sp.snarl, inner_upstream, Some(&frame));
        }
        if node.module_id == "subpatch.inlet" {
            let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
            let p = parents?;
            let outer_in = p.snarl.in_pin(InPinId { node: p.subpatch_node_id, input: pin_idx });
            let upstream = *outer_in.remotes.first()?;
            return rec(p.snarl, upstream, p.prev);
        }
        None
    }
    rec(snarl, src, parent).map(|(dev, _pins, fallback)| fallback.unwrap_or(dev))
}

// Helper to reconstruct the fold_outer_uid value for the viewer parent chain.
pub(crate) fn fold_outer_uid_app(p: &crate::canvas::viewer::AutomapGlowParent<'_>) -> usize {
    match p.prev {
        None => p.subpatch_node_id.0,
        Some(prev) => flexinput_engine::namespaced_uid(fold_outer_uid_app(prev), p.subpatch_node_id.0),
    }
}

/// A physical INPUT device id (a blockable source), as opposed to a virtual
/// sink (`virtual.*`), a MIDI *output*, or a synthetic AutoMap-bus key
/// (`collector:`, `remap:`, `combiner:`…). The config overlay's source-block
/// and passthrough (M3) operate only on these.
pub(crate) fn is_physical_input_device(id: &str) -> bool {
    is_physical_pad_id(id) || id.starts_with("midi_in:")
}

/// Resolve the upstream PHYSICAL input device that a config tweak-pin's module
/// reads, so the config overlay can pass that device through while the pin is
/// being tweaked (M3.4): you feel the parameter's effect in-game and the pin's
/// live graph dot keeps moving, while every OTHER device stays blocked. Returns
/// the physical device id, or `None` for a source-like pin with no upstream
/// device (a Knob / Constant / Dropdown) or an unresolvable chain — in which
/// case the full block stands.
///
/// M3.4 grain is the WHOLE upstream device (every pin). Narrowing to the exact
/// consumed pin(s) is a later refinement; whole-device is the plan's sanctioned
/// fallback and is what makes the feature testable. Handles tweak-pins on the
/// tab canvas (`source_path == []`) and inside a first-level sub-patch (`[sp]`),
/// reusing [`find_automap_device_id_for_viewer`] to walk the AutoMap chain (it
/// pops back to the outer snarl through the sub-patch inlet on its own).
pub(crate) fn config_passthrough_device(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<String> {
    // Trace the module's inputs back to a physical device, depth first in the
    // order the consumed-pin walk follows (`config_consumed_pins`): a gate's
    // ACTIVE data branch first, else the inputs in order. A module reads its
    // driving signal there (a Response Curve's scalar, a Reshaper's Vec, a gyro's
    // AutoMap bus…), often through plain signal nodes — a curve fed by
    // `multiply ← gyro_3dof ← Combiner` names no device until the walk reaches
    // the gyro's bus. Stopping at the direct upstream fell back to the tab's
    // FIRST device, which on a patch combining a MIDI port with the pad passed
    // the MIDI port's gyro pins and left the pad's gyro blocked. Source-like
    // modules with no inputs (Knob/Constant) simply resolve to None.
    fn trace(
        snarl: &Snarl<NodeData>,
        node_id: NodeId,
        parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
        seen: &mut std::collections::HashSet<usize>,
    ) -> Option<String> {
        if !seen.insert(node_id.0) || seen.len() > 64 {
            return None;
        }
        let node = snarl.get_node(node_id)?;
        let mut order: Vec<usize> = match node.module_id.as_str() {
            "module.selector" => super::config_route::selector_active_ins(snarl, node_id)
                .into_iter()
                .map(|i| i + 1) // skip the select input
                .collect(),
            "module.split" => vec![1],
            _ => Vec::new(),
        };
        for i in 0..node.inputs.len() {
            if !order.contains(&i) {
                order.push(i);
            }
        }
        for i in order {
            let in_pin = snarl.in_pin(InPinId { node: node_id, input: i });
            let Some(&remote) = in_pin.remotes.first() else { continue };
            if let Some(dev) = find_automap_device_id_for_viewer(snarl, remote, parent) {
                if is_physical_input_device(&dev) {
                    return Some(dev);
                }
            }
            if let Some(dev) = trace(snarl, remote.node, parent, seen) {
                return Some(dev);
            }
        }
        None
    }
    let trace = |snarl: &Snarl<NodeData>, node_id: NodeId, parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>| {
        trace(snarl, node_id, parent, &mut std::collections::HashSet::new())
    };
    let traced = match source_path {
        [] => trace(tab_snarl, NodeId(inner_node_id), None),
        [sp] => {
            let sp_node = NodeId(*sp);
            tab_snarl.get_node(sp_node).and_then(|n| n.subpatch.as_ref()).and_then(|inner| {
                let frame = crate::canvas::viewer::AutomapGlowParent {
                    snarl: tab_snarl,
                    subpatch_node_id: sp_node,
                    prev: None,
                };
                trace(&inner.snarl, NodeId(inner_node_id), Some(&frame))
            })
        }
        _ => None,
    };
    // Fallback: when the per-pin trace can't follow the chain (an input type the
    // AutoMap walker doesn't model, an odd wiring…), pass the tab's own physical
    // device.source through. For the common single-device patch this is exactly
    // the device the pin depends on, and it guarantees the tweaked input is
    // never left blocked. Top-level device.source feeds sub-patch pins too.
    traced.or_else(|| tab_physical_source_device(tab_snarl))
}

/// Config-overlay passthrough as `(device, pins)` — the device to pass through
/// and the SPECIFIC pins of it the tweak-pin's module actually consumes (empty =
/// whole device). Narrowing to the consumed pins is what stops e.g. the gyro
/// (→ mouse) leaking to the game while you tweak a stick curve. Falls back to
/// whole-device when the exact pin can't be resolved.
pub(crate) fn config_passthrough_pins(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<(String, Vec<String>)> {
    let device = config_passthrough_device(tab_snarl, source_path, inner_node_id)?;

    // RWS Aim answers on its own terms, WHETHER OR NOT the upstream trace below
    // found something: its rows are felt on the ROTATION input (the gyro) AND on
    // the stick the module aims with. The trace answers gyro-only for most of them,
    // which is what left the stick-aim rows edited with the stick muted and the
    // right stick driving the overlay's pointer.
    let rws = pin_module_id(tab_snarl, source_path, inner_node_id).as_deref()
        == Some("processing.rws");
    let rws_pins =
        rws.then(|| rws_passthrough_pins(&rws_aiming_stick(tab_snarl, source_path, inner_node_id)));

    // Input-driven pin (a stick curve, a mapping card…): trace UPSTREAM to the
    // physical pin(s) it reads.
    if let Some(pins) = config_consumed_pins(tab_snarl, source_path, inner_node_id) {
        return Some((device, merge_pins(pins, rws_pins)));
    }

    // RWS Aim with nothing traced: its calibration ruler/room is driven by the
    // ROTATION input (the gyro), so that input must pass through while you tweak
    // `scale` — otherwise the widget freezes. `scale` only affects the MOUSE
    // output, so the source-like (downstream) resolver below finds nothing when
    // only the STICK output is wired and would block the whole device.
    if let Some(pins) = rws_pins {
        return Some((device, pins));
    }

    // Source-like tweak params (a Knob/Constant with no physical UPSTREAM) can't
    // be traced up to a device — their effect is decided DOWNSTREAM by the patch
    // (which virtual stick a gyro↔stick mix currently drives, chosen live by
    // Selector/Split gates). Derive their passthrough from what they modulate in
    // the current selection state (see `config_route`), so you feel the tweak on
    // the affected stick while the OTHER stick is free to adjust the param.
    //
    // NOTE: co-inputs are assumed to share ONE physical device (the tab's pad),
    // matching the single-`(device, pins)` block channel — true for the gyro↔
    // stick case. A mix spanning two physical devices would need a set channel.
    let pins = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)
        .map(|(snarl, node)| source_passthrough_pins(snarl, node))
        .unwrap_or_default();
    // CRITICAL: for a source-like pin an EMPTY result must BLOCK ALL physical
    // input, never fall through to whole-device (an empty pin list means "whole
    // device" to the block filter) — otherwise the stick used to adjust the
    // param would leak into the game. A sentinel that matches no real pin makes
    // the passthrough device pass nothing; every other device is blocked too.
    let pins = if pins.is_empty() {
        vec![CONFIG_BLOCK_ALL_PIN.to_string()]
    } else {
        pins
    };
    Some((device, pins))
}

/// Sentinel "pin" that matches no real device pin — used as a source-like pin's
/// passthrough when nothing should pass, so the block filter suppresses the
/// whole device instead of interpreting an empty list as whole-device.
pub(crate) const CONFIG_BLOCK_ALL_PIN: &str = "__fxi_block_all__";

/// The snarl owning a config pin and the pin's node id: the tab snarl for a
/// top-level pin (`[]`), or the first-level sub-patch's inner snarl for `[sp]`.
pub(crate) fn resolve_inner_snarl_node<'a>(
    tab_snarl: &'a Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<(&'a Snarl<NodeData>, NodeId)> {
    match source_path {
        [] => Some((tab_snarl, NodeId(inner_node_id))),
        [sp] => {
            let inner = &tab_snarl.get_node(NodeId(*sp))?.subpatch.as_ref()?.snarl;
            Some((inner, NodeId(inner_node_id)))
        }
        _ => None,
    }
}

/// Config-overlay passthrough that knows about MAPPING modules. A Remapper /
/// Map Action pin passes NOTHING through while you navigate or Learn a mapping
/// (so pressing a button to map it never leaks that press to the game). Only
/// while you're editing a mapping card's response curve — `card_edit ==
/// Some(card_idx)` — does that ONE card's physical input pass through, so you
/// feel the curve you're shaping live. Every other module keeps the plain
/// per-pin passthrough of [`config_passthrough_pins`].
pub(crate) fn config_passthrough_pins_for(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
    card_edit: Option<usize>,
    jsm_focus: Option<&str>,
) -> Option<(String, Vec<String>)> {
    // JSM Config: what passes through depends on WHICH setting is being tuned,
    // not on the module — a gyro sensitivity wants the gyro out, a stick deadzone
    // wants that stick. Nothing passes until a setting is focused, so merely
    // having the editor pinned never drives the game.
    if pin_module_id(tab_snarl, source_path, inner_node_id).as_deref() == Some("module.jsm") {
        let device = config_passthrough_device(tab_snarl, source_path, inner_node_id)?;
        let Some(name) = jsm_focus else {
            return Some((device, vec![CONFIG_BLOCK_ALL_PIN.to_string()]));
        };
        let feel = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)
            .and_then(|(snarl, node)| snarl.get_node(node))
            .map(|n| {
                let text = crate::canvas::viewer::jsm_active_text(n);
                let cfg = flexinput_engine::eval::jsm_compile(&text, &[]);
                flexinput_engine::eval::jsm_feel_of(&cfg, name)
            })
            .unwrap_or(flexinput_engine::eval::JsmFeel::Nothing);
        return Some((device, jsm_tuning_passthrough(feel).0));
    }
    if pin_module_id(tab_snarl, source_path, inner_node_id)
        .is_some_and(|m| crate::canvas::viewer::is_automap_curve(&m))
    {
        return automap_curve_passthrough(tab_snarl, source_path, inner_node_id);
    }
    if pin_module_id(tab_snarl, source_path, inner_node_id).as_deref() == Some("module.area_mapper") {
        return area_mapper_passthrough(tab_snarl, source_path, inner_node_id);
    }
    if pin_module_id(tab_snarl, source_path, inner_node_id).as_deref() == Some("module.stick_rotation") {
        return stick_rotation_passthrough(tab_snarl, source_path, inner_node_id);
    }
    let is_mapping = matches!(
        pin_module_id(tab_snarl, source_path, inner_node_id).as_deref(),
        Some("module.remapper") | Some("module.map_action")
    );
    if is_mapping {
        // Block everything unless a mapping card's curve is being edited.
        let card = card_edit?;
        let device = config_passthrough_device(tab_snarl, source_path, inner_node_id)?;
        let pins = config_card_in_pins(tab_snarl, source_path, inner_node_id, card)?;
        return Some((device, pins));
    }
    config_passthrough_pins(tab_snarl, source_path, inner_node_id)
}

/// Config-overlay passthrough for an AutoMap curve: the one signal it reshapes,
/// with the rest of its stick or sensor (see [`expand_pin_group`]), so you feel
/// the curve you're shaping and nothing else gets out. A touch point brings its
/// `_active` flag, without which the game sees the finger move but never land. It comes from the device that
/// carries it — the MIDI port for a MIDI controller, else the pad — since a
/// Combiner can put both on one bus. Nothing passes until a signal is picked.
///
/// The general walk can't find this: it follows the node's AutoMap input to the
/// device's bus pin, which names no signal, and then blocks everything.
fn automap_curve_passthrough(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<(String, Vec<String>)> {
    let (snarl, node_id) = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)?;
    let pin = crate::canvas::viewer::automap_curve_pin(snarl.get_node(node_id)?).to_string();
    if pin.is_empty() {
        let fallback = config_passthrough_device(tab_snarl, source_path, inner_node_id);
        return fallback.map(|d| (d, vec![CONFIG_BLOCK_ALL_PIN.to_string()]));
    }
    let mut pins = expand_pin_group(&pin);
    if let Some(finger) = ["touch1", "touch2"].into_iter().find(|t| pin.starts_with(t)) {
        pins.push(format!("{finger}_active"));
    }
    let is_midi = flexinput_core::midi::is_midi_pin(&pin);
    picked_signal_passthrough(tab_snarl, source_path, inner_node_id, is_midi, pins)
}

/// Config-overlay passthrough for an Area Mapper: its picked XY pair (a stick
/// with its axes and touch flag, or a touch point with its active flag), so
/// you feel the area you're tuning and nothing else gets out.
fn area_mapper_passthrough(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<(String, Vec<String>)> {
    let (snarl, node_id) = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)?;
    let input = crate::canvas::area_body::area_input(snarl.get_node(node_id)?);
    let mut pins: Vec<String> = if input.starts_with("touch") {
        vec![format!("{input}_x"), format!("{input}_y")]
    } else {
        expand_pin_group(&input)
    };
    pins.push(flexinput_engine::eval::area_touch_pin(&input));
    pins.sort();
    pins.dedup();
    picked_signal_passthrough(tab_snarl, source_path, inner_node_id, false, pins)
}

/// Config-overlay passthrough for a Gyro to Stick Rotation: the stick it turns
/// and the motion sensors that turn it, so you feel the rotation you're tuning
/// and nothing else gets out.
fn stick_rotation_passthrough(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<(String, Vec<String>)> {
    let (snarl, node_id) = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)?;
    let stick = crate::canvas::viewer::stick_rotation_stick(snarl.get_node(node_id)?);
    let mut pins = expand_pin_group(stick);
    pins.extend(GYRO_IMU_PINS.iter().map(|p| p.to_string()));
    pins.sort();
    pins.dedup();
    picked_signal_passthrough(tab_snarl, source_path, inner_node_id, false, pins)
}

/// The passthrough of a module that reads chosen signals off its AutoMap
/// input: those `pins`, from the device that carries them — the MIDI port for
/// a MIDI pick, else the pad — since a Combiner can put both on one bus.
///
/// The general walk can't find this: it follows the node's AutoMap input to the
/// device's bus pin, which names no signal, and then blocks everything.
fn picked_signal_passthrough(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
    is_midi: bool,
    pins: Vec<String>,
) -> Option<(String, Vec<String>)> {
    let (snarl, node_id) = resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)?;
    let fallback = config_passthrough_device(tab_snarl, source_path, inner_node_id);
    let upstream = snarl.in_pin(InPinId { node: node_id, input: 0 }).remotes.first().copied();
    let devs = match (upstream, source_path) {
        (Some(src), []) => find_automap_device_ids_for_viewer(snarl, src, None),
        (Some(src), [sp]) => {
            let frame = crate::canvas::viewer::AutomapGlowParent {
                snarl: tab_snarl,
                subpatch_node_id: NodeId(*sp),
                prev: None,
            };
            find_automap_device_ids_for_viewer(snarl, src, Some(&frame))
        }
        _ => Vec::new(),
    };
    let device = devs
        .into_iter()
        .find(|d| if is_midi { d.starts_with("midi_in:") } else { is_physical_pad_id(d) })
        .or(fallback)?;
    Some((device, pins))
}

/// The `module_id` of the node a config pin references (resolved through the
/// pin's `source_path` into the owning snarl).
fn pin_module_id(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<String> {
    let node_id = NodeId(inner_node_id);
    let resolve = |snarl: &Snarl<NodeData>| snarl.get_node(node_id).map(|n| n.module_id.clone());
    match source_path {
        [] => resolve(tab_snarl),
        [sp] => resolve(&tab_snarl.get_node(NodeId(*sp))?.subpatch.as_ref()?.snarl),
        _ => None,
    }
}

/// The physical input pin group of a mapping module's card at `card_idx` — the
/// pins listed in the card's `"in"` array, each expanded to its axis group. The
/// input passes through while that card's response curve is being tweaked.
fn config_card_in_pins(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
    card_idx: usize,
) -> Option<Vec<String>> {
    let node_id = NodeId(inner_node_id);
    let resolve = |snarl: &Snarl<NodeData>| -> Option<Vec<String>> {
        let node = snarl.get_node(node_id)?;
        let mappings = node.params.get("mappings")?.as_array()?;
        let ins = mappings.get(card_idx)?.get("in")?.as_array()?;
        let mut pins = Vec::new();
        for p in ins {
            if let Some(s) = p.as_str() {
                pins.extend(expand_pin_group(s));
            }
        }
        pins.sort();
        pins.dedup();
        (!pins.is_empty()).then_some(pins)
    };
    match source_path {
        [] => resolve(tab_snarl),
        [sp] => resolve(&tab_snarl.get_node(NodeId(*sp))?.subpatch.as_ref()?.snarl),
        _ => None,
    }
}

/// The physical pin group a config pin's module reads on its first connected
/// input, resolved from the upstream node's `output_pin_ids` (both device.source
/// and AutoMap Splitter store the pin IDs there, indexed by output pin). Expands
/// a resolved pin to its whole axis group (Vec2 base + `_x`/`_y`/`_z`) so a stick
/// mapping still passes fully. `None` = couldn't resolve (caller uses whole
/// device).
/// The physical IMU pins a gyro processor (`processing.gyro_3dof`) reads off the
/// AutoMap bus. A curve tweaked DOWNSTREAM of the gyro processor must pass these
/// (so you feel the gyro drive the mouse) while everything else — e.g. a right
/// stick that's also summed into the same mouse delta — stays blocked.
pub(crate) const GYRO_IMU_PINS: &[&str] = &[
    "gyro_x", "gyro_y", "gyro_z", "accel_x", "accel_y", "accel_z",
];

/// One stick's pins, all three forms — the Vec2 a sink prefers and the two
/// floats. Passing only some of them would let a stick through on one axis.
fn stick_pins(hand: flexinput_engine::eval::JsmHand) -> Vec<String> {
    let base = match hand {
        flexinput_engine::eval::JsmHand::Left => "left_stick",
        flexinput_engine::eval::JsmHand::Right => "right_stick",
    };
    vec![base.to_string(), format!("{base}_x"), format!("{base}_y")]
}

/// The pins to let through while a JSM setting is being tuned, and the stick nav
/// must therefore keep its hands off.
///
/// Tuning by feel only works if the input the setting governs still reaches the
/// game. The rest stays blocked — including, crucially, the stick being used to
/// do the adjusting, which is why the free hand is reported back.
pub(crate) fn jsm_tuning_passthrough(
    feel: flexinput_engine::eval::JsmFeel,
) -> (Vec<String>, Option<flexinput_engine::eval::JsmHand>) {
    use flexinput_engine::eval::{JsmFeel as F, JsmHand as H};
    match feel {
        F::Gyro => (GYRO_IMU_PINS.iter().map(|s| s.to_string()).collect(), None),
        // The setting's own stick goes to the game; the other one adjusts it.
        F::Stick(h) => (
            stick_pins(h),
            Some(match h {
                H::Left => H::Right,
                H::Right => H::Left,
            }),
        ),
        // The gyro turning a stick: both have to reach the game to show
        // anything, and the other stick is free to adjust.
        F::GyroAndStick(h) => (
            GYRO_IMU_PINS.iter().map(|s| s.to_string()).chain(stick_pins(h)).collect(),
            Some(match h {
                H::Left => H::Right,
                H::Right => H::Left,
            }),
        ),
        F::Triggers => (
            vec!["left_trigger".to_string(), "right_trigger".to_string()],
            None,
        ),
        // Nothing worth feeling, so nothing gets out — a press timing would have
        // to be judged by pressing buttons, and those are the ones that must not
        // reach a live game while you tune.
        F::Nothing => (vec![CONFIG_BLOCK_ALL_PIN.to_string()], None),
    }
}

fn config_consumed_pins(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> Option<Vec<String>> {
    // Walk up from the tweaked node toward its physical source, narrowing to the
    // pin group it actually consumes. Resolves a direct device.source / splitter
    // pin (via `output_pin_ids`), a gyro processor (the IMU group), and hops
    // through passthrough/processing nodes in between. Bounded to avoid cycles.
    fn walk(
        snarl: &Snarl<NodeData>,
        cur: NodeId,
        seen: &mut std::collections::HashSet<usize>,
    ) -> Option<Vec<String>> {
        if !seen.insert(cur.0) || seen.len() > 64 {
            return None;
        }
        signal_inputs(snarl, cur).into_iter().find_map(|i| {
            let remote = *snarl.in_pin(InPinId { node: cur, input: i }).remotes.first()?;
            let up = snarl.get_node(remote.node)?;
            // A gyro processor terminates the walk: it consumes exactly the IMU
            // pins, so pass those and nothing else.
            if up.module_id == "processing.gyro_3dof" {
                return Some(GYRO_IMU_PINS.iter().map(|s| s.to_string()).collect());
            }
            // device.source / splitter (or anything storing pin ids): a resolvable,
            // non-passthrough pin ends the walk.
            if let Some(pid) = up.params.get("output_pin_ids")
                .and_then(|v| v.as_array())
                .and_then(|a| a.get(remote.output))
                .and_then(|v| v.as_str())
            {
                if pid != "automap_pass" && !pid.is_empty() {
                    return Some(expand_pin_group(pid));
                }
            }
            // Passthrough / unresolved (an intermediate curve, a splitter's bus
            // output…): keep walking up toward the device.
            walk(snarl, remote.node, seen)
        })
    }
    let resolve = |snarl: &Snarl<NodeData>| {
        walk(snarl, NodeId(inner_node_id), &mut std::collections::HashSet::new())
    };
    match source_path {
        [] => resolve(tab_snarl),
        [sp] => {
            let inner = tab_snarl.get_node(NodeId(*sp))?.subpatch.as_ref()?;
            resolve(&inner.snarl)
        }
        _ => None,
    }
}

/// The inputs to follow on a walk from a node toward its physical source, in
/// order. For signal-path GATES that is the ACTIVE DATA branch, not the first
/// input (a Selector's input 0 is the select control, a Split's input 0 is the
/// select and input 1 the data) — otherwise the walk chases the select's
/// dropdown/switch and never reaches the source that's currently routed through.
/// Anything else offers every input, so a walk that dead-ends on one (a Multiply's
/// Knob on `a`) can still find the source on the next.
fn signal_inputs(snarl: &Snarl<NodeData>, id: NodeId) -> Vec<usize> {
    let Some(node) = snarl.get_node(id) else { return Vec::new() };
    match node.module_id.as_str() {
        "module.selector" => {
            let act = super::config_route::selector_active_ins(snarl, id);
            vec![act.first().copied().unwrap_or(0) + 1] // skip the select input
        }
        "module.split" => vec![1],
        _ => (0..node.inputs.len()).collect(),
    }
}

/// A pin id and its whole axis group: the Vec2 base + `_x`/`_y`/`_z` components,
/// so passing e.g. `right_stick_y` also passes `right_stick` + `right_stick_x`
/// (a game mapping may read the Vec2 or either component). Non-existent members
/// are harmless — they simply aren't in the block set.
pub(crate) fn expand_pin_group(pin_id: &str) -> Vec<String> {
    // A trackpad as a stick is made of its touch field: x, y and the contact.
    if let Some(field) = flexinput_core::automap::TOUCH_VECTOR_PINS.iter().find(|p| p[0] == pin_id) {
        return field.iter().map(|s| s.to_string()).collect();
    }
    let base = pin_id
        .strip_suffix("_x")
        .or_else(|| pin_id.strip_suffix("_y"))
        .or_else(|| pin_id.strip_suffix("_z"))
        .unwrap_or(pin_id);
    let mut v = vec![pin_id.to_string(), base.to_string()];
    for suf in ["_x", "_y", "_z"] {
        v.push(format!("{base}{suf}"));
    }
    v.sort();
    v.dedup();
    v
}

/// The stick an RWS Aim module aims (and flicks) with: traced from its Flick input
/// to the physical stick feeding it, falling back to the module's own `flick_stick`
/// dropdown read off the node. NOT the engine's `_rws_flick_stick` stamp — the graph
/// build writes that onto the ENGINE node, and the passthrough is resolved from the
/// UI snarl, where no such param exists. Empty = nothing to be felt on.
pub(crate) fn rws_aiming_stick(
    tab_snarl: &Snarl<NodeData>,
    source_path: &[usize],
    inner_node_id: usize,
) -> String {
    resolve_inner_snarl_node(tab_snarl, source_path, inner_node_id)
        .and_then(|(snarl, node)| {
            trace_rws_flick_source(snarl, node, None)
                .map(|(_, s)| s)
                .or_else(|| {
                    snarl.get_node(node).and_then(|n| {
                        let s = flexinput_engine::eval::rws_flick_stick(&n.params);
                        (!s.is_empty()).then(|| s.to_string())
                    })
                })
        })
        .unwrap_or_default()
}

/// A traced pin set unioned with what a module says it is felt on: sorted, deduped.
fn merge_pins(traced: Vec<String>, module: Option<Vec<String>>) -> Vec<String> {
    let mut a = traced;
    if let Some(b) = module {
        a.extend(b);
    }
    a.sort();
    a.dedup();
    a
}

/// What an RWS Aim pin passes through: the ROTATION input (the IMU), so the
/// calibration ruler and room animate and the calibration is felt; plus the FLICK
/// STICK, so the stick-aim rows are felt on the stick that aims with them (the
/// module reports it as `_rws_flick_stick`). The stick goes as its whole group —
/// the module reads the pair and the axes, an SDL pad reports the axes, and half a
/// stick is an axis that sticks.
///
/// Passing the stick is also the overlay's signal that the stick is the game's: it
/// hands its cursor to the other stick (`nav_drive_config_overlay`), the same deal
/// the JSM tune panel makes in `tuning_passes_the_one_input_through_and_frees_the_other_hand`.
pub(crate) fn rws_passthrough_pins(flick_stick: &str) -> Vec<String> {
    let mut pins: Vec<String> = GYRO_IMU_PINS.iter().map(|s| s.to_string()).collect();
    if !flick_stick.is_empty() {
        pins.extend(expand_pin_group(flick_stick));
    }
    pins.sort();
    pins.dedup();
    pins
}

#[cfg(test)]
mod rws_passthrough_tests {
    use super::{merge_pins, rws_passthrough_pins, GYRO_IMU_PINS};
    use std::collections::HashSet;

    // A row is felt on what it drives. RWS Aim's stick-aim rows are felt on the
    // stick that aims with them — and a blocked stick is invisible to the module
    // that reads it, so the row would be edited blind. Passing the stick is what
    // tells the overlay to hand its cursor to the other stick.
    #[test]
    fn an_rws_row_passes_its_rotation_and_its_aiming_stick() {
        // No flick stick wired (the rotation-only widget): the IMU, as before
        // (sorted, which is what the resolver hands over).
        let p = rws_passthrough_pins("");
        let mut want: Vec<String> = GYRO_IMU_PINS.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(p, want);

        // Aiming with the right stick: all three names of it pass, the left one
        // stays free to edit and to steer the overlay's pointer.
        let p = rws_passthrough_pins("right_stick");
        for pin in ["right_stick", "right_stick_x", "right_stick_y"] {
            assert!(p.iter().any(|x| x == pin), "{pin} must be felt: the aim runs on it");
        }
        assert!(p.iter().any(|x| x == "gyro_y"), "and the rotation is felt, so the widget lives");
        assert!(!p.contains(&"left_stick".to_string()), "the free stick edits, and is the cursor");
        assert_eq!(p.len(), p.iter().collect::<HashSet<_>>().len(), "no duplicates");

        // Aiming with the left stick: the pair swaps, and no right stick leaks.
        let p = rws_passthrough_pins("left_stick");
        assert!(p.iter().any(|x| x == "left_stick") && !p.contains(&"right_stick".to_string()));

        // Aiming with a trackpad: its touch field, not a stick.
        let p = rws_passthrough_pins("touch1_xy");
        assert!(p.iter().any(|x| x.starts_with("touch1")), "the field is what aims");
        assert!(!p.contains(&"right_stick".to_string()), "no stick is felt by a trackpad aim");
    }

    // What the two resolvers each answer, and how they combine. The upstream trace
    // answers the ROTATION input for most RWS rows; the module says the aim runs on
    // a stick. Dropping the stick there is what left the row muted, with the right
    // stick left to steer the overlay's pointer.
    #[test]
    fn a_traced_set_and_the_modules_answer_are_unioned() {
        let traced = vec!["gyro_y".to_string(), "gyro_x".to_string()];
        let felt = rws_passthrough_pins("right_stick");
        let u = merge_pins(traced, Some(felt.clone()));
        for pin in ["right_stick", "right_stick_x", "right_stick_y", "gyro_x", "gyro_y"] {
            assert!(u.iter().any(|p| p == pin), "{pin} is felt on an RWS stick-aim row");
        }
        assert_eq!(u.len(), u.iter().collect::<HashSet<_>>().len(), "deduped");
        // Nothing to add: the traced set passes through untouched.
        assert_eq!(merge_pins(felt.clone(), None), felt);
    }
}

/// The first physical `device.source` device id on the tab canvas, if any.
/// Used as the config-overlay passthrough fallback (single-device patches).
pub(crate) fn tab_physical_source_device(tab_snarl: &Snarl<NodeData>) -> Option<String> {
    tab_snarl
        .nodes_ids_data()
        .filter_map(|(_, n)| {
            if n.value.module_id == "device.source" {
                n.value
                    .params
                    .get("device_id")
                    .and_then(|v| v.as_str())
                    .filter(|d| is_physical_input_device(d))
                    .map(|s| s.to_string())
            } else {
                None
            }
        })
        .next()
}

/// Every physical device behind the AutoMap output `src`: a Combiner gives all
/// of its ports, a card or other node with an AutoMap input is followed up it,
/// and anything else — a sub-patch boundary, a Fork — is answered by
/// [`find_automap_device_rec`]'s single device.
pub(crate) fn upstream_physical_devices(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapParent<'_>>,
    out: &mut Vec<String>,
) {
    let push = |id: String, out: &mut Vec<String>| {
        if !id.is_empty() && !out.contains(&id) { out.push(id); }
    };
    let Some(node) = snarl.get_node(src.node) else { return };
    let follow = |i: usize| snarl.in_pin(InPinId { node: src.node, input: i }).remotes.first().copied();
    let automap_inputs: Vec<usize> = node.inputs.iter().enumerate()
        .filter(|(_, p)| p.signal_type == SignalType::AutoMap)
        .map(|(i, _)| i)
        .collect();
    let walks_up = !matches!(node.module_id.as_str(),
        "device.source" | "subpatch" | "subpatch.inlet" | "module.automap_fork" | "module.automap_selector");
    if node.module_id == "module.automap_combiner" {
        for i in automap_inputs {
            if let Some(up) = follow(i) { upstream_physical_devices(snarl, up, parents, out); }
        }
        return;
    }
    if walks_up {
        if let Some(up) = automap_inputs.first().and_then(|&i| follow(i)) {
            upstream_physical_devices(snarl, up, parents, out);
            return;
        }
    }
    if let Some((dev, _, fallback)) = find_automap_rec_inner(snarl, src, parents, false) {
        let id = fallback.unwrap_or(dev);
        if !flexinput_engine::eval::is_namespaced_source(&id) { push(id, out); }
    }
}

/// Every canonical AutoMap pin id as an owned String, built once: the resolver
/// below hands this list back for every bus module it passes, every UI frame.
fn canonical_pin_ids() -> std::borrow::Cow<'static, [String]> {
    static IDS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    std::borrow::Cow::Borrowed(IDS.get_or_init(|| {
        flexinput_core::automap::ALL_PINS.iter().map(|p| p.id.to_string()).collect()
    }))
}

/// Walk an AutoMap wire chain from `src` back to the originating device.source.
/// Returns (source_dev_id, source_pin_ids, fallback_dev_id).
/// - For device.source: (real_dev_id, output_pins, None).
/// - For automap_split: transparent passthrough (result of upstream).
/// - For automap_collect: ("collector:{uid}", canonical_pins, Some(upstream_real_dev_id)).
/// - For subpatch: descends into the inner snarl through the matching outlet.
/// - For subpatch.inlet (only reached during inner traversal): pops back to outer snarl.
pub(crate) fn find_automap_device_rec(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapParent<'_>>,
) -> Option<(String, std::borrow::Cow<'static, [String]>, Option<String>)> {
    find_automap_rec_inner(snarl, src, parents, true)
}

/// [`find_automap_device_rec`]; with `want_pins` false the pin list comes back
/// empty, for the many callers that only want the ids — building a
/// device.source's pin list for every recursive step cost most of a frame's
/// graph rebuild.
fn find_automap_rec_inner(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapParent<'_>>,
    want_pins: bool,
) -> Option<(String, std::borrow::Cow<'static, [String]>, Option<String>)> {
    let node = snarl.get_node(src.node)?;
    if node.module_id == "device.source" {
        let dev_id = node.params.get("device_id")?.as_str()?.to_string();
        let pins = node.params.get("output_pin_ids")?.as_array()?;
        let pin_ids: Vec<String> = if want_pins {
            pins.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect()
        } else {
            Vec::new()
        };
        return Some((dev_id, std::borrow::Cow::Owned(pin_ids), None));
    }
    // Touch Zones in MAPPING mode is an injector: it publishes per-zone behaviour
    // overrides into collector_sigs under a `touchmap:{uid}` key, exactly like the
    // Remapper. In PORTS mode it's a plain passthrough (zone data lives on the
    // typed outputs, nothing is injected onto the bus) — handled below.
    if node.module_id == "module.menu"
        || (node.module_id == "module.touch_zones"
            && node.params.get("zone_mode").and_then(|v| v.as_str()) == Some("mapping"))
    {
        // The Virtual Menu is ALWAYS an injector (`menumap:{uid}`) — its
        // suppression applies in ports mode too.
        let upstream_dev_id = node.inputs.iter()
            .position(|p| p.signal_type == SignalType::AutoMap)
            .and_then(|am_idx| {
                let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                in_pin.remotes.first().copied()
            })
            .and_then(|s| find_automap_rec_inner(snarl, s, parents, false).map(|(id, _, fallback)| fallback.unwrap_or(id)));
        let map_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        let prefix = if node.module_id == "module.menu" { "menumap" } else { "touchmap" };
        let map_id = format!("{prefix}:{map_uid}");
        let canonical_pins = canonical_pin_ids();
        return Some((map_id, canonical_pins, upstream_dev_id));
    }
    if node.module_id == "module.automap_split"
        || node.module_id == "module.feedback_control"
        || node.module_id == "module.touch_zones"
        || node.module_id == "module.input_viewer"
    {
        // All pass the AutoMap bus through on output 0 from their AutoMap input.
        // (Touch Zones in ports mode injects nothing; its zone data is on the
        // dynamic typed outputs, not the AutoMap passthrough.)
        let am_idx = node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap)?;
        let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
        let upstream = *in_pin.remotes.first()?;
        return find_automap_rec_inner(snarl, upstream, parents, want_pins);
    }
    // Fork and Selector act as gating collectors: they inject signals into collector_sigs
    // only on the active output/input, so non-active paths produce silence.
    // No fallback device — the collector key alone controls what the sink sees.
    if node.module_id == "module.automap_fork"
        || node.module_id == "module.automap_selector"
    {
        let node_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        // Encode which output pin the sink is downstream of so eval can gate per-output.
        let collector_id = format!("forksel:{}:{}", node_uid, src.output);
        let canonical_pins = canonical_pin_ids();
        return Some((collector_id, canonical_pins, None));
    }
    // Modules that re-publish the AutoMap bus into their own `collector:{uid}` key
    // (see module_ui_info): a downstream node must read from that collector key.
    // Without this arm, ASTH fell through unhandled → its AutoMap output resolved
    // to nothing → the port produced no signal.
    if crate::module_ui_info::republishes_automap_bus(&node.module_id) {
        let upstream_dev_id = node.inputs.iter()
            .position(|p| p.signal_type == SignalType::AutoMap)
            .and_then(|am_idx| {
                let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                in_pin.remotes.first().copied()
            })
            .and_then(|s| find_automap_rec_inner(snarl, s, parents, false).map(|(id, _, fallback)| fallback.unwrap_or(id)));
        // The collector ID must match the key the eval thread uses when injecting
        // signals: root-level collectors use NodeId.0, subpatch-nested collectors
        // use namespaced_uid folded through the parent chain.
        let collector_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        let collector_id = format!("collector:{}", collector_uid);
        let canonical_pins = canonical_pin_ids();
        return Some((collector_id, canonical_pins, upstream_dev_id));
    }
    if node.module_id == "module.automap_combiner" {
        // Combiner is a virtual bus: per-pin priority merge of its N AutoMap
        // inputs, written into collector_sigs under "combiner:{uid}". Downstream
        // consumers read it the same way they read any other collector.
        let combiner_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        let combiner_id = format!("combiner:{}", combiner_uid);
        let canonical_pins = canonical_pin_ids();
        // A connected input's underlying physical device as the fallback, so
        // haptic-feedback reverse-routing has something to bind (matches
        // Collector's behaviour) — the first PAD among the ports, not just port
        // 0: a MIDI port wired there has no rumble to send back to, and taking
        // it left the pad beside it without its feedback.
        let candidates: Vec<String> = (0..node.inputs.len())
            .filter_map(|i| {
                if node.inputs[i].signal_type != SignalType::AutoMap { return None; }
                let in_pin = snarl.in_pin(InPinId { node: src.node, input: i });
                let &s = in_pin.remotes.first()?;
                find_automap_rec_inner(snarl, s, parents, false).map(|(id, _, fallback)| {
                    fallback.unwrap_or(id)
                })
            })
            .collect();
        let upstream_dev_id = candidates.iter()
            .find(|id| is_physical_pad_id(id))
            .or_else(|| candidates.first())
            .cloned();
        return Some((combiner_id, canonical_pins, upstream_dev_id));
    }
    if node.module_id == "module.remapper" {
        // Acts as a collector: publishes per-pin signals (pass-through + mapping
        // overrides) into collector_sigs under a `remap:{uid}` key. Downstream
        // sinks find these the same way they find collector / forksel signals.
        let upstream_dev_id = node.inputs.iter()
            .position(|p| p.signal_type == SignalType::AutoMap)
            .and_then(|am_idx| {
                let in_pin = snarl.in_pin(InPinId { node: src.node, input: am_idx });
                in_pin.remotes.first().copied()
            })
            .and_then(|s| find_automap_rec_inner(snarl, s, parents, false).map(|(id, _, fallback)| fallback.unwrap_or(id)));
        let remap_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        let remap_id = format!("remap:{}", remap_uid);
        let canonical_pins = canonical_pin_ids();
        return Some((remap_id, canonical_pins, upstream_dev_id));
    }
    if node.module_id == "processing.gyro_3dof" {
        // Lean dispatch publishes per-pin signals into collector_sigs under
        // `lean:{uid}`. Only the `Map` AutoMap output pin (the last output)
        // resolves to this collector — wires from the other outputs (Out,
        // X, Y, Lean, Lean!) are typed Float / Vec2 / Bool and shouldn't
        // hit this path, but we guard on signal type just in case.
        let pin_type = node.outputs.get(src.output).map(|p| p.signal_type);
        if pin_type != Some(SignalType::AutoMap) { return None; }
        // No upstream fallback — the 3DOF module's Device input feeds gyro
        // data, not a passthrough for other gamepad pins.
        let lean_uid = match parents {
            None => src.node.0,
            Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
        };
        let lean_id = format!("lean:{}", lean_uid);
        let canonical_pins = canonical_pin_ids();
        return Some((lean_id, canonical_pins, None));
    }
    if node.module_id == "subpatch" {
        // Wire enters the subpatch via output pin `src.output`. Find the outlet
        // inside whose pin_index matches, and continue tracing from its input.
        let sp = node.subpatch.as_ref()?;
        let outlet_id: NodeId = sp.snarl.nodes_ids_data()
            .find(|(_, n)| n.value.module_id == "subpatch.outlet"
                && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                    == Some(src.output as u64))
            .map(|(id, _)| id)?;
        let outlet_in = sp.snarl.in_pin(InPinId { node: outlet_id, input: 0 });
        let inner_upstream = *outlet_in.remotes.first()?;
        let frame = AutomapParent { snarl, subpatch_id: src.node, prev: parents };
        return find_automap_rec_inner(&sp.snarl, inner_upstream, Some(&frame), want_pins);
    }
    if node.module_id == "subpatch.inlet" {
        // Inner trace reached an inlet — pop back to the outer snarl and follow
        // the outer subpatch's matching input pin upstream.
        let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
        let parent = parents?;
        let outer_in = parent.snarl.in_pin(InPinId { node: parent.subpatch_id, input: pin_idx });
        let upstream = *outer_in.remotes.first()?;
        return find_automap_rec_inner(parent.snarl, upstream, parent.prev, want_pins);
    }
    None
}

/// Where the game's feedback on a virtual pad fed from `src` goes back to: each
/// device behind the chain, with the Selector / Fork choices that have to hold
/// for it to be the one feeding the pad (`FeedbackGate`). [`find_automap_rec_inner`]
/// stops at a Selector or Fork - its output is a bus of its own, with no device
/// behind it - and the rumble went nowhere; this walks on through every input of
/// a Selector, and through a Fork's input, noting the choice each one makes. A
/// chain with neither gives the one device the resolver names, ungated, as before.
fn feedback_upstreams(
    snarl: &Snarl<NodeData>,
    src: OutPinId,
    parents: Option<&AutomapParent<'_>>,
    gates: &mut Vec<flexinput_engine::FeedbackGate>,
    out: &mut Vec<(String, Vec<flexinput_engine::FeedbackGate>)>,
    depth: u32,
) {
    if depth > 64 { return; }
    let Some(node) = snarl.get_node(src.node) else { return };
    let uid = match parents {
        None => src.node.0,
        Some(p) => flexinput_engine::namespaced_uid(fold_outer_uid(p), src.node.0),
    };
    let follow = |input: usize| snarl.in_pin(InPinId { node: src.node, input }).remotes.first().copied();
    let first_automap_in = || node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap);
    // On up from `up`, with `gate` held for the way there.
    fn through(
        snarl: &Snarl<NodeData>,
        up: OutPinId,
        parents: Option<&AutomapParent<'_>>,
        gate: Option<flexinput_engine::FeedbackGate>,
        gates: &mut Vec<flexinput_engine::FeedbackGate>,
        out: &mut Vec<(String, Vec<flexinput_engine::FeedbackGate>)>,
        depth: u32,
    ) {
        let pushed = gate.map(|g| gates.push(g)).is_some();
        feedback_upstreams(snarl, up, parents, gates, out, depth + 1);
        if pushed { gates.pop(); }
    }
    match node.module_id.as_str() {
        // Input 0 is `select`; port k is input k + 1, as the engine counts them.
        "module.automap_selector" => {
            for input in 1..node.inputs.len() {
                if let Some(up) = follow(input) {
                    let gate = flexinput_engine::FeedbackGate { uid, index: input - 1 };
                    through(snarl, up, parents, Some(gate), gates, out, depth);
                }
            }
        }
        "module.automap_fork" => {
            if let Some(up) = first_automap_in().and_then(follow) {
                let gate = flexinput_engine::FeedbackGate { uid, index: src.output };
                through(snarl, up, parents, Some(gate), gates, out, depth);
            }
        }
        // Into a sub-patch through the outlet the wire leaves by, and back out
        // through an inlet - as the resolver crosses them.
        "subpatch" => {
            let Some(sp) = node.subpatch.as_ref() else { return };
            let Some(outlet) = sp.snarl.nodes_ids_data()
                .find(|(_, n)| n.value.module_id == "subpatch.outlet"
                    && n.value.params.get("pin_index").and_then(|v| v.as_u64()) == Some(src.output as u64))
                .map(|(id, _)| id)
            else { return };
            let Some(&inner) = sp.snarl.in_pin(InPinId { node: outlet, input: 0 }).remotes.first() else { return };
            let frame = AutomapParent { snarl, subpatch_id: src.node, prev: parents };
            through(&sp.snarl, inner, Some(&frame), None, gates, out, depth);
        }
        "subpatch.inlet" => {
            let (Some(parent), Some(pin)) =
                (parents, node.params.get("pin_index").and_then(|v| v.as_u64()))
            else { return };
            let outer = parent.snarl.in_pin(InPinId { node: parent.subpatch_id, input: pin as usize });
            if let Some(&up) = outer.remotes.first() {
                through(parent.snarl, up, parent.prev, None, gates, out, depth);
            }
        }
        _ => {
            let Some((d, _, fallback)) = find_automap_rec_inner(snarl, src, parents, false) else { return };
            let id = if is_real_device_id(&d) { d } else { fallback.unwrap_or(d) };
            if id.starts_with("forksel:") {
                // A Selector or Fork further up, behind this module: on up its bus.
                if let Some(up) = first_automap_in().and_then(follow) {
                    through(snarl, up, parents, None, gates, out, depth);
                }
            } else if !out.iter().any(|(d, g)| *d == id && g == gates) {
                out.push((id, gates.clone()));
            }
        }
    }
}

/// Downstream sibling of [`find_automap_device_rec`]: follow an AutoMap bus
/// FORWARD from an output pin to the destination `device.sink`'s device_id,
/// crossing sub-patch boundaries (out through outlets, in through inlets).
/// Returns the first `device.sink` reached. Used by the Feedback Control node to
/// locate the virtual destination whose feedback request its outlets tap.
pub(crate) fn find_automap_dest_sink_rec(
    snarl: &Snarl<NodeData>,
    dst: InPinId,
    parents: Option<&AutomapParent<'_>>,
    depth: u32,
) -> Option<String> {
    if depth > 64 { return None; }
    let node = snarl.get_node(dst.node)?;
    // Destination device sink — the end of the line.
    if node.module_id == "device.sink" {
        return node.params.get("device_id").and_then(|v| v.as_str()).map(|s| s.to_string());
    }
    // Outlet: pop OUT to the parent snarl, continue from the subpatch node's
    // matching output pin.
    if node.module_id == "subpatch.outlet" {
        let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
        let parent = parents?;
        let out_pin = parent.snarl.out_pin(OutPinId { node: parent.subpatch_id, output: pin_idx });
        for &downstream in &out_pin.remotes {
            if let Some(d) = find_automap_dest_sink_rec(parent.snarl, downstream, parent.prev, depth + 1) {
                return Some(d);
            }
        }
        return None;
    }
    // Wire entered a subpatch via input pin `dst.input`. Pop IN: find the inlet
    // with the matching pin_index and continue from its output downstream.
    if node.module_id == "subpatch" {
        let sp = node.subpatch.as_ref()?;
        let inlet_id: NodeId = sp.snarl.nodes_ids_data()
            .find(|(_, n)| n.value.module_id == "subpatch.inlet"
                && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                    == Some(dst.input as u64))
            .map(|(id, _)| id)?;
        let frame = AutomapParent { snarl, subpatch_id: dst.node, prev: parents };
        let inlet_out = sp.snarl.out_pin(OutPinId { node: inlet_id, output: 0 });
        for &downstream in &inlet_out.remotes {
            if let Some(d) = find_automap_dest_sink_rec(&sp.snarl, downstream, Some(&frame), depth + 1) {
                return Some(d);
            }
        }
        return None;
    }
    // Pass-through AutoMap modules forward the bus on their AutoMap output 0
    // (Splitter, Collector, Fork, Selector, Combiner, Remapper, Feedback Control).
    // Follow output pin 0's downstream remotes.
    let out_pin = snarl.out_pin(OutPinId { node: dst.node, output: 0 });
    for &downstream in &out_pin.remotes {
        if let Some(d) = find_automap_dest_sink_rec(snarl, downstream, parents, depth + 1) {
            return Some(d);
        }
    }
    None
}

/// The viewer's [`find_automap_dest_sink_rec`]: the `device.sink` the AutoMap
/// output of `node` ends at, walked with the viewer's `AutomapGlowParent`
/// chain. Mapping bodies use it to draw their OUTPUT glyphs in the dialect of
/// the device they send to.
pub fn find_automap_dest_sink_for_viewer(
    snarl: &Snarl<NodeData>,
    node: NodeId,
    parent: Option<&crate::canvas::viewer::AutomapGlowParent<'_>>,
) -> Option<String> {
    use crate::canvas::viewer::AutomapGlowParent;
    fn rec(
        snarl: &Snarl<NodeData>,
        dst: InPinId,
        parents: Option<&AutomapGlowParent<'_>>,
        depth: u32,
    ) -> Option<String> {
        if depth > 64 { return None; }
        let node = snarl.get_node(dst.node)?;
        if node.module_id == "device.sink" {
            return node.params.get("device_id").and_then(|v| v.as_str()).map(|s| s.to_string());
        }
        if node.module_id == "subpatch.outlet" {
            let pin_idx = node.params.get("pin_index").and_then(|v| v.as_u64())? as usize;
            let parent = parents?;
            let out_pin = parent.snarl.out_pin(OutPinId { node: parent.subpatch_node_id, output: pin_idx });
            return out_pin.remotes.iter()
                .find_map(|&d| rec(parent.snarl, d, parent.prev, depth + 1));
        }
        if node.module_id == "subpatch" {
            let sp = node.subpatch.as_ref()?;
            let inlet_id: NodeId = sp.snarl.nodes_ids_data()
                .find(|(_, n)| n.value.module_id == "subpatch.inlet"
                    && n.value.params.get("pin_index").and_then(|v| v.as_u64())
                        == Some(dst.input as u64))
                .map(|(id, _)| id)?;
            let frame = AutomapGlowParent { snarl, subpatch_node_id: dst.node, prev: parents };
            let inlet_out = sp.snarl.out_pin(OutPinId { node: inlet_id, output: 0 });
            return inlet_out.remotes.iter()
                .find_map(|&d| rec(&sp.snarl, d, Some(&frame), depth + 1));
        }
        snarl.out_pin(OutPinId { node: dst.node, output: 0 }).remotes.iter()
            .find_map(|&d| rec(snarl, d, parents, depth + 1))
    }
    snarl.out_pin(OutPinId { node, output: 0 }).remotes.iter()
        .find_map(|&d| rec(snarl, d, parent, 0))
}

/// Builds a topologically-sorted [`ProcessingGraph`] from the current Snarl state.
/// Also returns the UIDs of any counter nodes whose reset was just requested
/// (caller must clear the `aux_f32_dirty` flag on those nodes after writing the snapshot).
/// Trace an RWS module's Flick input (pin 1) up to the physical stick feeding it,
/// returning `(device_id, stick_name)` where `stick_name` is `"left_stick"` or
/// `"right_stick"`. Walks through intermediate processing; resolves the device
/// from a direct `device.source` or via `find_automap_device_rec` for an AutoMap
/// splitter. `None` if the source isn't a recognisable stick.
fn trace_rws_flick_source(
    snarl: &Snarl<NodeData>,
    node_id: NodeId,
    parents: Option<&AutomapParent<'_>>,
) -> Option<(String, String)> {
    const FLICK_INPUT: usize = 1;
    fn walk(
        snarl: &Snarl<NodeData>,
        cur: OutPinId,
        parents: Option<&AutomapParent<'_>>,
        seen: &mut std::collections::HashSet<(usize, usize)>,
    ) -> Option<(String, String)> {
        if !seen.insert((cur.node.0, cur.output)) || seen.len() > 64 {
            return None;
        }
        let up = snarl.get_node(cur.node)?;
        // device.source / splitter store their output pin ids; a pin a flick can
        // come from ends the walk: a stick (as itself or an axis of it), the D-pad,
        // or a trackpad as a stick.
        let pid = up.params.get("output_pin_ids")
            .and_then(|v| v.as_array())
            .and_then(|a| a.get(cur.output))
            .and_then(|v| v.as_str());
        if let Some(pid) = pid {
            let base = if flexinput_core::automap::TOUCH_VECTOR_PINS.iter().any(|p| p[0] == pid) {
                Some(pid)
            } else {
                Some(pid.strip_suffix("_x").or_else(|| pid.strip_suffix("_y")).unwrap_or(pid))
                    .filter(|b| matches!(*b, "left_stick" | "right_stick" | "dpad"))
            };
            if let Some(base) = base {
                let dev = if up.module_id == "device.source" {
                    up.params.get("device_id").and_then(|v| v.as_str()).map(|s| s.to_string())
                } else {
                    // AutoMap splitter (or similar): resolve via its AutoMap input.
                    up.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap)
                        .and_then(|i| snarl.in_pin(InPinId { node: cur.node, input: i }).remotes.first().copied())
                        .and_then(|s| find_automap_rec_inner(snarl, s, parents, false))
                        .map(|(id, _, fb)| fb.unwrap_or(id))
                };
                if let Some(dev) = dev {
                    return Some((dev, base.to_string()));
                }
            }
        }
        // Otherwise keep walking up through its inputs.
        signal_inputs(snarl, cur.node).into_iter().find_map(|i| {
            let next = *snarl.in_pin(InPinId { node: cur.node, input: i }).remotes.first()?;
            walk(snarl, next, parents, seen)
        })
    }
    let flick = *snarl.in_pin(InPinId { node: node_id, input: FLICK_INPUT }).remotes.first()?;
    walk(snarl, flick, parents, &mut std::collections::HashSet::new())
}

pub(crate) fn build_processing_graph(
    snarl: &Snarl<NodeData>,
    defaults: crate::canvas::DeviceParamDefaults,
) -> (ProcessingGraph, Vec<usize>) {
    build_processing_graph_rec(snarl, None, defaults)
}

pub(crate) fn build_processing_graph_rec(
    snarl: &Snarl<NodeData>,
    parents: Option<&AutomapParent<'_>>,
    defaults: crate::canvas::DeviceParamDefaults,
) -> (ProcessingGraph, Vec<usize>) {
    use std::collections::{HashSet, VecDeque};
    use flexinput_engine::graph::{InlineSubgraph, SinkTarget};

    // Collect ALL nodes (including device.sink — they're evaluated last).
    let node_list: Vec<(NodeId, &NodeData)> = snarl.nodes_ids_data()
        .map(|(id, n)| (id, &n.value))
        .collect();

    let id_to_orig: HashMap<NodeId, usize> = node_list.iter()
        .enumerate()
        .map(|(i, (id, _))| (*id, i))
        .collect();

    let mut dirty_uids: Vec<usize> = Vec::new();

    // Pre-pass: physical device ids whose source node enabled the digital→analog
    // trigger bridge (or that are digital-only pads, where it's always on). A sink
    // only honours the bridge when its upstream source is in this set.
    let mut digital_trigger_devs: HashSet<String> = HashSet::new();
    for (_id, node) in &node_list {
        if node.module_id != "device.source" { continue; }
        let Some(dev_id) = node.params.get("device_id").and_then(|v| v.as_str()) else { continue; };
        let opted_in = node.params.get("digital_triggers").and_then(|v| v.as_bool()).unwrap_or(false);
        // Every transport and both Joy-Con generations: an SDL-surfaced Switch Pro
        // is digital-only too, and so is a Joy-Con.
        let digital_only = crate::canvas::remapper_icons::phys_pad_slug(dev_id)
            .is_some_and(crate::canvas::remapper_icons::slug_has_digital_triggers);
        if opted_in || digital_only {
            digital_trigger_devs.insert(dev_id.to_string());
        }
    }

    // Pre-pass: collect, for each physical device_id used as an AutoMap source,
    // the list of virtual sink device_ids that auto-map from it. Used to wire
    // feedback signals (rumble, lightbar) backward along AutoMap connections.
    let mut feedback_map: HashMap<String, Vec<flexinput_engine::FeedbackSource>> = HashMap::new();
    for (node_id, node) in &node_list {
        let is_sink = node.module_id == "device.sink"
            || (node.module_id == "device.source" && !node.inputs.is_empty());
        if !is_sink { continue; }
        // Find this sink's AutoMap source device_id (if wired).
        //
        // When the wire passes through an AutoMap module (Collector, Fork,
        // Selector, Remapper, Combiner, 3DOF), `find_automap_device_rec`
        // returns a SYNTHETIC key (`collector:{uid}`, `remap:{uid}`, …) as the
        // first element and the real upstream physical device as the fallback
        // (third element). Feedback flows back to the *physical* device, so the
        // map must be keyed by the physical id — fall back to it whenever the
        // resolved id isn't itself a real device id. Without this, routing a pad
        // through a sub-patch full of AutoMap modules silently drops rumble.
        // Behind an AutoMap Selector there are several, each gated on the
        // Selector passing it on (`feedback_upstreams`).
        let upstreams = (0..node.inputs.len()).find_map(|i| {
            if node.inputs.get(i).map(|p| p.signal_type) != Some(SignalType::AutoMap) {
                return None;
            }
            let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
            let &src = pin.remotes.first()?;
            let mut found = Vec::new();
            feedback_upstreams(snarl, src, parents, &mut Vec::new(), &mut found, 0);
            (!found.is_empty()).then_some(found)
        });
        let Some(upstreams) = upstreams else { continue; };
        let sink_dev = node.params.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
        // Only track virtual sinks (their feedback flows back to physical sources).
        if sink_dev.starts_with("virtual.") {
            // Per-device rumble shaping from the virtual sink node's params.
            // Nodes that never touched their Rumble control have no params and
            // follow the user's Settings defaults (neutral pass-through on a
            // fresh install), same as the node widget displays.
            let p = |k: &str, d: f32| {
                node.params.get(k).and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(d)
            };
            for (src_dev, gates) in upstreams {
                feedback_map.entry(src_dev).or_default().push(flexinput_engine::FeedbackSource {
                    device_id: sink_dev.to_string(),
                    rumble_floor: p("rumble_floor", defaults.rumble_floor).clamp(0.0, 1.0),
                    rumble_max:   p("rumble_max", defaults.rumble_max).clamp(0.0, 1.0),
                    rumble_exp:   p("rumble_exp", defaults.rumble_exp).max(0.01),
                    gates,
                });
            }
        }
    }

    let mut snaps: Vec<NodeSnap> = node_list.iter().map(|(node_id, node)| {
        let is_sink = node.module_id == "device.sink"
            || (node.module_id == "device.source" && !node.inputs.is_empty());

        // Non-sink: single (first) source per input pin, for the existing eval path.
        let input_sources = if !is_sink {
            (0..node.inputs.len())
                .map(|i| {
                    let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
                    pin.remotes.first().and_then(|&src| {
                        id_to_orig.get(&src.node).map(|&idx| (idx, src.output))
                    })
                })
                .collect()
        } else {
            vec![] // sink nodes use sink_target.multi_sources
        };

        let device_id = node.params.get("device_id")
            .and_then(|v| v.as_str()).map(|s| s.to_string());
        let output_pin_ids = node.params.get("output_pin_ids")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default();

        let aux_f32_override = if node.extra.aux_f32_dirty {
            dirty_uids.push(node_id.0);
            Some(node.extra.aux_f32.clone())
        } else {
            None
        };

        // For device.sink: build the full routing metadata.
        let sink_target = if is_sink {
            let sink_dev_id = device_id.clone().unwrap_or_default();
            let mut pin_ids: Vec<String> = node.params
                .get("input_pin_ids")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            // `input_pin_ids` is FROZEN at node creation, so sink pins added to a
            // device's layout AFTER a node was saved (e.g. mouse_move on the keymouse
            // sink) are missing — the AutoMap bus then can't route to them ("touchpad
            // mouse does nothing"). Append any current device sink-pin id not already
            // present: it gains no direct-wire slot (multi_sources is shorter, so the
            // direct path skips it) but becomes automap-routable off the bus.
            if let Some((sinks, _, _)) = flexinput_virtual::kind_pin_metadata(
                &flexinput_virtual::kind_prefix(&sink_dev_id), 0)
            {
                for sp in sinks {
                    if !pin_ids.iter().any(|p| p == sp.id) {
                        pin_ids.push(sp.id.to_string());
                    }
                }
            }

            // For each direct-wire input: collect ALL remotes (multi-source, combined additively).
            let multi_sources: Vec<Vec<(usize, usize)>> = (0..node.inputs.len())
                .map(|i| {
                    if node.inputs.get(i).map(|p| p.signal_type) == Some(SignalType::AutoMap) {
                        return vec![];
                    }
                    let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
                    pin.remotes.iter()
                        .filter_map(|&src| id_to_orig.get(&src.node).map(|&idx| (idx, src.output)))
                        .collect()
                })
                .collect();

            // AutoMap: trace the AutoMap wire chain to find the originating device.source.
            let automap_result = (0..node.inputs.len()).find_map(|i| {
                if node.inputs.get(i).map(|p| p.signal_type) != Some(SignalType::AutoMap) {
                    return None;
                }
                let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
                let &src = pin.remotes.first()?;
                find_automap_device_rec(snarl, src, parents)
            });
            let (automap_source, automap_fallback_dev) = match automap_result {
                Some((dev_id, pins, fallback)) => (Some((dev_id, pins.into_owned())), fallback),
                None => (None, None),
            };

            // Feedback sources: virtual sinks that auto-map FROM this physical device.
            // Their output signals (rumble, lightbar) flow back to this sink's haptic inputs.
            let feedback_sources = feedback_map.get(&sink_dev_id).cloned().unwrap_or_default();

            // Digital→analog trigger bridge: enabled when the upstream PHYSICAL
            // source opted in (or is digital-only). The upstream physical id is the
            // fallback dev when routed through a collector, else the automap source
            // id when it's itself a real device.
            let upstream_phys = automap_fallback_dev.clone().or_else(|| {
                automap_source.as_ref().map(|(d, _)| d.clone())
                    .filter(|d| is_real_device_id(d))
            });
            let digital_trigger_bridge = upstream_phys
                .map(|d| digital_trigger_devs.contains(&d))
                .unwrap_or(false);

            Some(SinkTarget { device_id: sink_dev_id, pin_ids, multi_sources, automap_source, automap_fallback_dev, feedback_sources, is_self_sink: false, digital_trigger_bridge, compiled: Default::default() })
        } else {
            None
        };

        // For modules that read device signals by name, inject the originating device_id.
        let mut params = node.params.clone();
        // An AutoMap curve on a motion sensor runs on the sensor's whole range;
        // its stored In/Out only choose what the graph shows.
        crate::canvas::viewer::apply_motion_run_ranges(node, &mut params);
        // A digital-only pad (a Switch Pro, a Joy-Con of either generation) has no
        // choice about the "Digital triggers" override: it is always on for it, and
        // the engine's source-side trigger stand-in reads that off the node's
        // `digital_triggers` param. Both modes persist the forced value when they
        // DRAW the toggle (the advanced header, the Easy input card), but a pad
        // whose card was never opened has no param at all — so carry the same
        // slug-derived decision the sink-side bridge already uses onto the node,
        // rather than relying on a widget having been rendered once.
        if node.module_id == "device.source" {
            if let Some(dev_id) = device_id.as_deref() {
                if digital_trigger_devs.contains(dev_id) {
                    params.insert("digital_triggers".into(), serde_json::Value::Bool(true));
                }
            }
        }
        // RWS Aim: trace the Flick input (pin 1) to the physical stick feeding it
        // so the engine can source-block that stick downstream while still reading
        // it internally (from the pre-block snapshot).
        // A JSM config can bind one of FlexInput's own targets by name with
        // `@`, which JSM has no vocabulary for because they are ours. The names
        // live in the patch, so the graph carries them to the node the way it
        // carries the device id. Taken from the per-frame registry that exists
        // for exactly this (the graph is rebuilt every frame, so a table that
        // changed this frame is right by the next one).
        if node.module_id == "module.jsm" {
            let ports: Vec<serde_json::Value> = crate::macro_icons::registry()
                .iter()
                .map(|e| serde_json::json!({ "name": e.name, "pin": e.pin }))
                .collect();
            params.insert("_macro_ports".to_string(), serde_json::Value::Array(ports));
        }
        if node.module_id == "processing.rws" {
            if let Some((dev, stick)) = trace_rws_flick_source(snarl, *node_id, parents) {
                params.insert("_rws_flick_device".to_string(), serde_json::Value::String(dev));
                params.insert("_rws_flick_stick".to_string(), serde_json::Value::String(stick));
            } else if let Some(src) = node
                .inputs
                .iter()
                .position(|p| p.signal_type == SignalType::AutoMap)
                .and_then(|i| snarl.in_pin(InPinId { node: *node_id, input: i }).remotes.first().copied())
            {
                // Nothing wired to Flick: the module's own dropdown picks the flick stick
                // (the right stick by default) off the pad on `Device`. Source-blocking
                // works at the physical pad, so resolve to it the way a card's outputs do
                // - the pad behind a Combiner, a Remapper or a 3DOF, not the bus key in
                // front of it.
                let mut devs: Vec<String> = Vec::new();
                upstream_physical_devices(snarl, src, parents, &mut devs);
                if let Some(dev) = devs.into_iter().next() {
                    let stick = flexinput_engine::eval::rws_flick_stick(&node.params).to_string();
                    params.insert("_rws_flick_device".to_string(), serde_json::Value::String(dev));
                    params.insert("_rws_flick_stick".to_string(), serde_json::Value::String(stick));
                }
            }
            // A pin-only flick is on only when its Flick pin goes somewhere.
            let wired = !snarl.out_pin(OutPinId { node: *node_id, output: 2 }).remotes.is_empty();
            params.insert("_rws_flick_out_wired".to_string(), serde_json::Value::Bool(wired));
        }
        // AutoMap Batch Math: which output ports the user wired, parallel to
        // `output_pin_ids`. A picked pin with an unwired port publishes its
        // modified value onto the passthrough bus; a wired one only drives its
        // port (see `eval::automap_math`).
        if node.module_id == "module.automap_math" {
            let wired: Vec<serde_json::Value> = (0..node.outputs.len())
                .map(|i| {
                    serde_json::Value::Bool(
                        !snarl.out_pin(OutPinId { node: *node_id, output: i }).remotes.is_empty(),
                    )
                })
                .collect();
            params.insert(
                flexinput_engine::eval::AUTOMAP_MATH_OUT_WIRED_PARAM.to_string(),
                serde_json::Value::Array(wired),
            );
        }
        if matches!(node.module_id.as_str(),
            "processing.gyro_3dof" | "module.automap_split" | "module.automap_math"
            | "module.automap_fork" | "module.automap_selector"
            | "module.remapper" | "module.map_action"
            | "module.automap_collect" | "module.audio_stream_haptics"
            | "module.touch_zones" | "module.menu" | "module.jsm"
            | "module.network_send"
            | "module.automap_response_curve" | "module.automap_twoway_response_curve"
            | "module.area_mapper" | "module.stick_rotation" | "processing.rws")
        {
            let automap_idx = node.inputs.iter().position(|p| p.signal_type == SignalType::AutoMap);
            if let Some(idx) = automap_idx {
                let pin = snarl.in_pin(InPinId { node: *node_id, input: idx });
                if let Some(&src) = pin.remotes.first() {
                    if let Some((dev_id, _, fallback)) = find_automap_rec_inner(snarl, src, parents, false) {
                        // _automap_device_id = real physical device (fallback when upstream is a collector/forksel).
                        let real_id = fallback.unwrap_or_else(|| dev_id.clone());
                        params.insert("_automap_device_id".to_string(), serde_json::Value::String(real_id));
                        // _automap_collector_id = virtual collector key to read
                        // from collector_sigs first. The engine owns the list of
                        // node-produced source prefixes, so both sides classify
                        // a source the same way by construction.
                        if flexinput_engine::eval::is_namespaced_source(&dev_id) {
                            params.insert("_automap_collector_id".to_string(),
                                serde_json::Value::String(dev_id));
                        }
                    }
                }
            }
            // Every physical pad feeding a card module, for requests that go
            // BACK to the pads (Set Neutral Forward): a Combiner of both
            // Joy-Con 2 halves has to reach both, where `_automap_device_id`
            // names one.
            if matches!(node.module_id.as_str(),
                "module.remapper" | "module.map_action" | "module.touch_zones"
                | "module.menu" | "module.area_mapper" | "processing.gyro_3dof")
            {
                if let Some(src) = automap_idx
                    .and_then(|idx| snarl.in_pin(InPinId { node: *node_id, input: idx }).remotes.first().copied())
                {
                    let mut devs = Vec::new();
                    upstream_physical_devices(snarl, src, parents, &mut devs);
                    params.insert("_upstream_device_ids".to_string(),
                        serde_json::Value::Array(devs.into_iter().map(serde_json::Value::String).collect()));
                }
            }
            // Selector: inject parallel dev / collector strings per port so
            // eval can read overrides from upstream Remapper/Collector/etc.
            // before falling back to raw device samples. Mirrors Combiner.
            if node.module_id == "module.automap_selector" {
                let mut extra_devs: Vec<serde_json::Value> = Vec::new();
                let mut extra_collectors: Vec<serde_json::Value> = Vec::new();
                for i in 1..node.inputs.len() {
                    let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
                    let resolved = pin.remotes.first()
                        .and_then(|&src| find_automap_rec_inner(snarl, src, parents, false));
                    let (dev_str, coll_str) = match resolved {
                        Some((dev_id, _, fallback)) => {
                            let is_collector = dev_id.starts_with("collector:")
                                || dev_id.starts_with("forksel:")
                                || dev_id.starts_with("remap:")
                                || dev_id.starts_with("touchmap:")
                                || dev_id.starts_with("menumap:")
                                || dev_id.starts_with("combiner:")
                                || dev_id.starts_with("lean:");
                            let dev = fallback.unwrap_or_else(|| if is_collector { String::new() } else { dev_id.clone() });
                            let coll = if is_collector { dev_id } else { String::new() };
                            (dev, coll)
                        }
                        None => (String::new(), String::new()),
                    };
                    extra_devs.push(serde_json::Value::String(dev_str));
                    extra_collectors.push(serde_json::Value::String(coll_str));
                }
                params.insert("_automap_input_devs".to_string(), serde_json::Value::Array(extra_devs));
                params.insert("_automap_input_collectors".to_string(), serde_json::Value::Array(extra_collectors));
            }
        }
        // Note: we intentionally do NOT mutate the source `snarl` here.
        // The injected `_automap_*` values are stored in the local `params`
        // and carried forward into the returned `NodeSnap.params`, which
        // the UI body renderers read at runtime. Mutating `snarl` would
        // require a mutable borrow of `snarl` which is not available here.
        // Combiner: all inputs are equal AutoMap buses (no select pin). Record
        // dev_id AND collector_id for each port so eval can read collector
        // overrides (Remapper / Collector / Selector / Fork) before falling
        // back to raw device samples. Parallel arrays indexed by port.
        if node.module_id == "module.automap_combiner" {
            let mut devs: Vec<serde_json::Value> = Vec::new();
            let mut collectors: Vec<serde_json::Value> = Vec::new();
            for i in 0..node.inputs.len() {
                let pin = snarl.in_pin(InPinId { node: *node_id, input: i });
                let resolved = pin.remotes.first()
                    .and_then(|&src| find_automap_rec_inner(snarl, src, parents, false));
                let (dev_str, coll_str) = match resolved {
                    Some((dev_id, _, fallback)) => {
                        let is_collector = dev_id.starts_with("collector:")
                            || dev_id.starts_with("forksel:")
                            || dev_id.starts_with("remap:")
                            || dev_id.starts_with("touchmap:")
                            || dev_id.starts_with("menumap:")
                            || dev_id.starts_with("combiner:")
                            || dev_id.starts_with("lean:");
                        let dev = fallback.unwrap_or_else(|| if is_collector { String::new() } else { dev_id.clone() });
                        let coll = if is_collector { dev_id } else { String::new() };
                        (dev, coll)
                    }
                    None => (String::new(), String::new()),
                };
                devs.push(serde_json::Value::String(dev_str));
                collectors.push(serde_json::Value::String(coll_str));
            }
            params.insert("_automap_input_devs".to_string(), serde_json::Value::Array(devs));
            params.insert("_automap_input_collectors".to_string(), serde_json::Value::Array(collectors));
        }
        // For automap_collect: forward the stable pin-ID list so eval.rs can key collector_sigs.
        // IDs are stored separately in collect_input_pin_ids (parallel to inputs[1..]).
        if node.module_id == "module.automap_collect" {
            let collect_ids = node.params.get("collect_input_pin_ids")
                .and_then(|v| v.as_array()).cloned().unwrap_or_default();
            params.insert("_collect_pin_ids".to_string(), serde_json::Value::Array(collect_ids));
        }

        // Feedback Control: stamp the resolved physical source (inlet injection
        // target) and virtual destination (outlet tap source), plus the fixed
        // inlet/outlet pin-id lists so eval can key collector_sigs / dev_sigs.
        if node.module_id == "module.feedback_control" {
            // Inlet injection target: upstream physical pad on AutoMap input 0.
            let src_dev = {
                let pin = snarl.in_pin(InPinId { node: *node_id, input: 0 });
                pin.remotes.first()
                    .and_then(|&src| find_automap_rec_inner(snarl, src, parents, false))
                    .map(|(dev_id, _, fallback)| {
                        if is_real_device_id(&dev_id) { dev_id } else { fallback.unwrap_or(dev_id) }
                    })
                    // Keep any resolved AutoMap target: a real device, or a
                    // synthetic id (collector:/forksel:/combiner:/remap:/lean:).
                    // Synthetic targets are drained either by the network recv
                    // feedback post-pass (collector:{recv_uid}) or reverse-forwarded
                    // to their upstream source (Selector/Fork) so Feedback Control
                    // placed after an AutoMap routing node still reaches the pad or
                    // network. An id nothing drains is harmless.
                    .filter(|d| !d.is_empty())
            };
            if let Some(d) = src_dev {
                params.insert("_fb_source_dev".to_string(), serde_json::Value::String(d));
            }
            // Outlet tap source: downstream virtual destination on AutoMap output 0.
            let dest_dev = {
                let out_pin = snarl.out_pin(OutPinId { node: *node_id, output: 0 });
                out_pin.remotes.iter().find_map(|&downstream| {
                    find_automap_dest_sink_rec(snarl, downstream, parents, 0)
                        .filter(|d| d.starts_with("virtual."))
                })
            };
            if let Some(d) = dest_dev {
                params.insert("_fb_dest_dev".to_string(), serde_json::Value::String(d));
            }
            // Fixed inlet/outlet pin-id lists (parallel to inputs[1..] / outputs[1..]).
            let inlet_ids: Vec<serde_json::Value> = flexinput_core::automap::FEEDBACK_INLET_PINS
                .iter().map(|p| serde_json::Value::String(p.id.to_string())).collect();
            let outlet_ids: Vec<serde_json::Value> = flexinput_core::automap::FEEDBACK_OUTLET_PINS
                .iter().map(|p| serde_json::Value::String(p.id.to_string())).collect();
            params.insert("_fb_inlet_ids".to_string(), serde_json::Value::Array(inlet_ids));
            params.insert("_fb_outlet_ids".to_string(), serde_json::Value::Array(outlet_ids));
        }

        // Audio Stream Haptics: stamp the physical pad the audio-derived rumble is
        // injected into — the upstream physical source on AutoMap input 0 (same
        // resolution as Feedback Control's `_fb_source_dev`). The eval block keys
        // `feedback_inject:{_asth_dest_dev}`, drained by the feedback post-pass.
        // JSM Config: the same resolution, for the same reason. A config's
        // `RUMBLE`, `LIGHT_BAR` and trigger-effect settings take those kinds of
        // feedback over from the game, which the eval block writes as
        // `feedback_override:{_jsm_dest_dev}`.
        if node.module_id == "module.jsm" {
            let dest_dev = {
                let pin = snarl.in_pin(InPinId { node: *node_id, input: 0 });
                pin.remotes.first()
                    .and_then(|&src| find_automap_rec_inner(snarl, src, parents, false))
                    .map(|(dev_id, _, fallback)| {
                        if is_real_device_id(&dev_id) { dev_id } else { fallback.unwrap_or(dev_id) }
                    })
                    .filter(|d| !d.is_empty())
            };
            if let Some(d) = dest_dev {
                params.insert("_jsm_dest_dev".to_string(), serde_json::Value::String(d));
            }
        }

        if node.module_id == "module.audio_stream_haptics" {
            let dest_dev = {
                let pin = snarl.in_pin(InPinId { node: *node_id, input: 0 });
                pin.remotes.first()
                    .and_then(|&src| find_automap_rec_inner(snarl, src, parents, false))
                    .map(|(dev_id, _, fallback)| {
                        if is_real_device_id(&dev_id) { dev_id } else { fallback.unwrap_or(dev_id) }
                    })
                    // Keep any resolved AutoMap target (real device or synthetic
                    // collector:/forksel:/combiner:/… id), so Audio Stream Haptics
                    // after a Selector/Fork or before a network recv still reaches
                    // its destination. See the matching Feedback Control note above.
                    .filter(|d| !d.is_empty())
            };
            if let Some(d) = dest_dev {
                params.insert("_asth_dest_dev".to_string(), serde_json::Value::String(d));
            }
        }

        // Network Receive feedback: the downstream virtual sinks whose game rumble
        // ships back to the peer are discovered at EVAL time (from resolved
        // `sink_target.automap_source` ids), not stamped here — that traces across
        // sub-patch boundaries, which a per-level stamp can't. See
        // `collect_sink_sources` / `publish_recv_feedback_frames` in engine eval.

        // For subpatch nodes: recursively build the inner graph and locate outlet nodes.
        // The inner build receives a parent frame so any AutoMap traces from inner
        // Splitter / Collector nodes can pop back out through the inlets.
        let inline_subgraph = if node.module_id == "subpatch" {
            node.subpatch.as_ref().map(|sp| {
                let inner_frame = AutomapParent { snarl, subpatch_id: *node_id, prev: parents };
                let (inner_graph, _) = build_processing_graph_rec(&sp.snarl, Some(&inner_frame), defaults);
                let n_out = sp.pins_out.len();
                let mut outlet_locs: Vec<Option<(usize, usize)>> = vec![None; n_out];
                for (flat_idx, inner_snap) in inner_graph.nodes.iter().enumerate() {
                    if inner_snap.module_id == "subpatch.outlet" {
                        let pin_idx = inner_snap.params.get("pin_index")
                            .and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if pin_idx < n_out {
                            outlet_locs[pin_idx] = Some((flat_idx, 0));
                        }
                    }
                }
                Box::new(InlineSubgraph { graph: inner_graph, outlet_locs })
            })
        } else {
            None
        };

        NodeSnap {
            node_uid: node_id.0,
            module_id: node.module_id.clone(),
            params,
            n_outputs: node.outputs.len(),
            input_sources,
            device_id,
            output_pin_ids,
            aux_f32_override,
            sink_target,
            inline_subgraph,
        }
    }).collect();

    // Topological sort (Kahn's algorithm).
    // Sink nodes are leaves (no node depends on them), so they naturally end up last.
    //
    // A device.source node with feedback inputs is both source and sink in one
    // physical node. Its sink-half (multi_sources) can legitimately receive a
    // wire that traces back to its own source-half — directly, or through a
    // Splitter/Math chain. That looks like a graph cycle but isn't a real
    // data-flow cycle: hardware reads happen at frame start (dev_sigs) and
    // hardware writes happen at frame end (sink_outputs), with no within-frame
    // dependency between them. We solve this by suppressing the sink-half's
    // incoming edges in the topo sort (so the source-half sorts early as a
    // pure leaf, releasing downstream consumers in Kahn), and eval runs a
    // second pass over self-sinks' multi_sources after the main loop, by which
    // time every upstream `computed[idx]` slot is filled.
    let n = snaps.len();
    let is_source_self_sink: Vec<bool> = snaps.iter().enumerate().map(|(idx, snap)| {
        if snap.module_id != "device.source" { return false; }
        let Some(ref st) = snap.sink_target else { return false; };
        // Direct self-wire: any multi_source pointing back to this node.
        if st.multi_sources.iter().any(|srcs| srcs.iter().any(|&(s, _)| s == idx)) {
            return true;
        }
        // Indirect self-wire: BFS over input_sources of upstream nodes — does any
        // path through the regular signal graph loop back to this node?
        let mut visited: HashSet<usize> = HashSet::new();
        let mut stack: Vec<usize> = st.multi_sources.iter()
            .flat_map(|srcs| srcs.iter().map(|&(s, _)| s))
            .collect();
        while let Some(cur) = stack.pop() {
            if cur == idx { return true; }
            if !visited.insert(cur) { continue; }
            if let Some(up) = snaps.get(cur) {
                for &(s, _) in up.input_sources.iter().flatten() {
                    stack.push(s);
                }
            }
        }
        false
    }).collect();

    // Propagate the detection back into each SinkTarget so eval can drive its
    // post-pass for these nodes.
    for (i, snap) in snaps.iter_mut().enumerate() {
        if is_source_self_sink[i] {
            if let Some(ref mut st) = snap.sink_target {
                st.is_self_sink = true;
            }
        }
    }

    let mut in_degree = vec![0usize; n];
    let mut dependents: Vec<Vec<usize>> = vec![vec![]; n];
    // Helper: parse an _automap_*_id-style string (e.g. "remap:42", "collector:7",
    // "forksel:3:0", "combiner:9") to the UID of the publishing node. Returns
    // None for empty strings and unrecognised prefixes.
    let uid_from_collector_id = |s: &str| -> Option<usize> {
        let stripped = s.strip_prefix("collector:")
            .or_else(|| s.strip_prefix("combiner:"))
            .or_else(|| s.strip_prefix("remap:"))
            .or_else(|| s.strip_prefix("touchmap:"))
            .or_else(|| s.strip_prefix("menumap:"))
            .or_else(|| s.strip_prefix("lean:"))
            .or_else(|| s.strip_prefix("forksel:").and_then(|t| t.split(':').next()))?;
        stripped.parse::<usize>().ok()
    };
    // Inside a sub-patch, `find_automap_device_rec` returns NAMESPACED uids
    // (folded via `namespaced_uid(outer_chain, node.uid)`) so they match the
    // keys the engine's subgraph eval publishes to. But `snap.node_uid` in
    // the inner snap list is the RAW uid (= NodeId.0), since the inner
    // build hasn't applied namespacing to its own snaps. Compare against
    // the raw-uid equivalent: strip the outer chain.
    let outer_chain_uid: Option<usize> = parents.map(fold_outer_uid);
    let match_inner_uid = |target_uid: usize, snap_uid: usize| -> bool {
        if snap_uid == target_uid { return true; }
        if let Some(outer) = outer_chain_uid {
            if flexinput_engine::namespaced_uid(outer, snap_uid) == target_uid {
                return true;
            }
        }
        false
    };
    for (idx, snap) in snaps.iter().enumerate() {
        // Regular nodes: single-source inputs.
        for &(src_idx, _) in snap.input_sources.iter().flatten() {
            dependents[src_idx].push(idx);
            in_degree[idx] += 1;
        }
        // AutoMap-consuming non-sinks (Combiner, Selector, Fork): the
        // `input_sources` chain only reaches the *immediate* upstream node, but
        // these consumers read from `collector_sigs` keyed by the originating
        // collector/remapper UID found by `find_automap_device_rec`. That UID
        // may belong to a node several hops upstream (e.g. through a Splitter)
        // or even inside a sub-patch — in either case the topo edge from the
        // immediate predecessor is not enough to guarantee the collector
        // publishes before this node reads. Add explicit deps so the
        // Remapper / Collector / Combiner / Fork that backs each AutoMap input
        // is scheduled before this consumer.
        let is_am_consumer = matches!(snap.module_id.as_str(),
            "module.automap_combiner"
            | "module.automap_selector"
            | "module.automap_fork"
            | "module.automap_split"
            | "module.automap_math"
            | "module.automap_collect");
        if is_am_consumer {
            let mut seen: HashSet<usize> = HashSet::new();
            // Combiner: per-port collector IDs are pre-baked in
            // `_automap_input_collectors`. Use them directly to avoid a second
            // call into `find_automap_device_rec`.
            let collector_ids: Vec<String> = snap.params.get("_automap_input_collectors")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|v| v.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default();
            for cid in &collector_ids {
                if let Some(uid) = uid_from_collector_id(cid) {
                    if let Some(am_idx) = snaps.iter().position(|s| match_inner_uid(uid, s.node_uid)) {
                        if am_idx != idx && seen.insert(am_idx) {
                            dependents[am_idx].push(idx);
                            in_degree[idx] += 1;
                        }
                    }
                }
            }
            // Fallback: walk every AutoMap input pin and trace through. Catches
            // Selector / Fork / Split (which don't populate
            // `_automap_input_collectors`) and any case where the param array
            // is missing or stale.
            let (outer_node_id, outer_node) = node_list[idx];
            for i in 0..outer_node.inputs.len() {
                if outer_node.inputs.get(i).map(|p| p.signal_type) != Some(SignalType::AutoMap) {
                    continue;
                }
                let pin = snarl.in_pin(InPinId { node: outer_node_id, input: i });
                let Some(&src) = pin.remotes.first() else { continue };
                let Some((am_dev_id, _, _)) = find_automap_rec_inner(snarl, src, parents, false) else { continue };
                let Some(uid) = uid_from_collector_id(&am_dev_id) else { continue };
                let Some(am_idx) = snaps.iter().position(|s| match_inner_uid(uid, s.node_uid)) else { continue };
                if am_idx != idx && seen.insert(am_idx) {
                    dependents[am_idx].push(idx);
                    in_degree[idx] += 1;
                }
            }
        }
        // Sink nodes: multi-source inputs (deduplicated per source node to avoid double-counting).
        // Skip for device.source self-sinks: their sink-half is handled in a
        // post-pass during eval, so we don't add the cycle-inducing incoming edges here.
        if !is_source_self_sink[idx] {
        if let Some(ref st) = snap.sink_target {
            let mut seen: HashSet<usize> = HashSet::new();
            for sources in &st.multi_sources {
                for &(src_idx, _) in sources {
                    if seen.insert(src_idx) {
                        dependents[src_idx].push(idx);
                        in_degree[idx] += 1;
                    }
                }
            }
            // If the AutoMap source is a Collector / Fork / Selector / Combiner / Remapper,
            // add it as a dependency so it is evaluated before this sink (ensuring
            // collector_sigs is populated).
            if let Some((ref am_dev_id, _)) = st.automap_source {
                // "collector:{uid}" → automap_collect node
                // "forksel:{uid}:{out}" → automap_fork or automap_selector node
                // "combiner:{uid}" → automap_combiner node
                // "remap:{uid}" → remapper node
                let uid_str = am_dev_id.strip_prefix("collector:")
                    .or_else(|| am_dev_id.strip_prefix("combiner:"))
                    .or_else(|| am_dev_id.strip_prefix("remap:"))
                    .or_else(|| am_dev_id.strip_prefix("touchmap:"))
                    .or_else(|| am_dev_id.strip_prefix("menumap:"))
                    .or_else(|| am_dev_id.strip_prefix("forksel:").and_then(|s| s.split(':').next()));
                if let Some(uid_str) = uid_str {
                    if let Ok(uid) = uid_str.parse::<usize>() {
                        if let Some(am_idx) = snaps.iter().position(|s| match_inner_uid(uid, s.node_uid)) {
                            if seen.insert(am_idx) {
                                dependents[am_idx].push(idx);
                                in_degree[idx] += 1;
                            }
                        }
                    }
                }
            }
            // Also depend on the immediate outer-snarl source of every AutoMap
            // input pin. Catches subpatches whose inner graph contains a Collector
            // (whose namespaced UID isn't in `snaps`) — depending on the outer
            // subpatch node still guarantees its inner eval runs and populates
            // collector_sigs before this sink reads it.
            let (outer_node_id, outer_node) = node_list[idx];
            for i in 0..outer_node.inputs.len() {
                if outer_node.inputs.get(i).map(|p| p.signal_type) != Some(SignalType::AutoMap) {
                    continue;
                }
                let pin = snarl.in_pin(InPinId { node: outer_node_id, input: i });
                if let Some(&src) = pin.remotes.first() {
                    if let Some(&src_idx) = id_to_orig.get(&src.node) {
                        if seen.insert(src_idx) {
                            dependents[src_idx].push(idx);
                            in_degree[idx] += 1;
                        }
                    }
                }
            }
        }
        } // end !is_source_self_sink guard
    }

    // ── Macro-port ordering edges ─────────────────────────────────────────
    // module.macro nodes have no wired inputs, so the plain topo sort would
    // run them FIRST — before the mapping evaluators (Remapper / Touch Zones
    // cards / 3DOF-Lean) publish this tick's macro values into the shared
    // macro namespace. Add explicit publisher → macro edges so every macro
    // reader evaluates after every potential publisher. Sub-patch nodes count
    // on both sides (their inner graphs may contain either kind); a subpatch
    // containing both is publisher AND reader, and the self-edge is skipped.
    // A mutual pair of such subpatches would cycle — the topo fallback below
    // appends them in insertion order, costing one tick of macro latency but
    // still evaluating everything.
    fn subpatch_has_module(sp: &UiSubPatch, pred: &dyn Fn(&str) -> bool) -> bool {
        sp.snarl.nodes_ids_data().any(|(_, n)| {
            pred(&n.value.module_id)
                || n.value.subpatch.as_deref().is_some_and(|inner| subpatch_has_module(inner, pred))
        })
    }
    let is_macro_publisher = |mid: &str| matches!(mid,
        "module.remapper" | "module.touch_zones" | "processing.gyro_3dof" | "module.area_mapper");
    // Virtual Menus read their macro-style Show/Select targets from the same
    // namespaces, so they order after the publishers exactly like Macro nodes.
    let is_macro_reader = |mid: &str| mid == "module.macro" || mid == "module.menu";
    let macro_publishers: Vec<usize> = node_list.iter().enumerate().filter(|(_, (_, node))| {
        is_macro_publisher(&node.module_id)
            || node.subpatch.as_deref().is_some_and(|sp| subpatch_has_module(sp, &is_macro_publisher))
    }).map(|(i, _)| i).collect();
    let macro_readers: Vec<usize> = node_list.iter().enumerate().filter(|(_, (_, node))| {
        is_macro_reader(&node.module_id)
            || node.subpatch.as_deref().is_some_and(|sp| subpatch_has_module(sp, &is_macro_reader))
    }).map(|(i, _)| i).collect();
    // An ordering edge that would close a loop is left out: a reader wired into a publisher
    // (a Macro Output's port into 3DOF to 2D's Reset - and 3DOF publishes, for its Lean cards)
    // already runs before it by the wire, and that publisher's own macro values reach it a
    // tick late. Added, the loop left the sort to fall back on the nodes' order for the loop
    // and everything after it, so modules read inputs not yet worked out that tick: the
    // Macro's ports read as nothing, a Selector on them never came on, and the gyro it gated
    // and the RWS flick on it stayed off - the camera frozen, as if Reset were held.
    if !macro_readers.is_empty() {
        let reaches = |dependents: &Vec<Vec<usize>>, from: usize, to: usize| -> bool {
            let mut seen = vec![false; n];
            let mut stack = vec![from];
            while let Some(i) = stack.pop() {
                if i == to {
                    return true;
                }
                if std::mem::replace(&mut seen[i], true) {
                    continue;
                }
                stack.extend(dependents[i].iter().copied());
            }
            false
        };
        for &p in &macro_publishers {
            for &m in &macro_readers {
                if p == m || reaches(&dependents, m, p) { continue; }
                dependents[p].push(m);
                in_degree[m] += 1;
            }
        }
    }

    let mut queue: VecDeque<usize> = (0..n).filter(|&i| in_degree[i] == 0).collect();
    let mut sorted: Vec<usize> = Vec::with_capacity(n);
    while let Some(idx) = queue.pop_front() {
        sorted.push(idx);
        for &dep in &dependents[idx] {
            in_degree[dep] -= 1;
            if in_degree[dep] == 0 { queue.push_back(dep); }
        }
    }
    // Append any remaining nodes (cycles — shouldn't happen in practice).
    for i in 0..n { if !sorted.contains(&i) { sorted.push(i); } }

    // Remap indices from original order → sorted order.
    let mut orig_to_sorted = vec![0usize; n];
    for (new_idx, &orig) in sorted.iter().enumerate() { orig_to_sorted[orig] = new_idx; }

    let nodes = sorted.iter().map(|&orig| {
        let mut snap = snaps[orig].clone();
        // Remap single-source inputs.
        for src in snap.input_sources.iter_mut().flatten() { src.0 = orig_to_sorted[src.0]; }
        // Remap multi-source inputs for sink nodes.
        if let Some(ref mut st) = snap.sink_target {
            for sources in &mut st.multi_sources {
                for src in sources.iter_mut() { src.0 = orig_to_sorted[src.0]; }
            }
        }
        snap
    }).collect();

    (ProcessingGraph::new(nodes), dirty_uids)
}

#[cfg(test)]
mod macro_order_tests {
    use super::*;
    use flexinput_core::{PinDescriptor, SignalType};

    fn node(module_id: &str, ins: &[SignalType], outs: &[SignalType]) -> NodeData {
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: "test".to_string(),
            inputs: ins.iter().enumerate().map(|(i, t)| PinDescriptor::new(format!("in{i}"), *t)).collect(),
            outputs: outs.iter().enumerate().map(|(i, t)| PinDescriptor::new(format!("out{i}"), *t)).collect(),
            params: std::collections::HashMap::new(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    /// A Macro Output's port wired into 3DOF to 2D's Reset - 3DOF publishes macro values
    /// itself, for its Lean cards - with a Selector on the Macro's other ports. Every module
    /// still runs after what it reads: the Macro before 3DOF (its wire) and before the
    /// Selector. The ordering edge 3DOF -> Macro closed a loop, and the sort fell back on the
    /// nodes' order: 3DOF and the Selector ran before the Macro and read nothing from it.
    #[test]
    fn a_macro_wired_into_a_publisher_runs_before_it() {
        use SignalType::{Bool, Float, Vec2};
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        // Made in this order on purpose: the fallback ran them in it.
        let gyro = s.insert_node(p, node("processing.gyro_3dof", &[SignalType::AutoMap, Bool, Float], &[Vec2, Float]));
        let sel = s.insert_node(p, node("module.selector", &[Bool, Bool], &[Bool]));
        let remap = s.insert_node(p, node("module.remapper", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        let mac = s.insert_node(p, node("module.macro", &[], &[Bool, Bool]));
        let mul = s.insert_node(p, node("math.multiply", &[Float, Float], &[Float]));
        s.connect(OutPinId { node: mac, output: 1 }, InPinId { node: gyro, input: 1 });
        s.connect(OutPinId { node: mac, output: 0 }, InPinId { node: sel, input: 0 });
        s.connect(OutPinId { node: gyro, output: 1 }, InPinId { node: mul, input: 0 });
        s.connect(OutPinId { node: sel, output: 0 }, InPinId { node: mul, input: 1 });
        let (graph, _) = build_processing_graph(&s, Default::default());
        let at = |id: NodeId| graph.nodes.iter().position(|n| n.node_uid == id.0).expect("in the graph");
        assert!(at(remap) < at(mac), "the Remapper publishes before the Macro reads");
        assert!(at(mac) < at(gyro), "the Macro runs before the 3DOF it's wired into");
        assert!(at(mac) < at(sel), "the Macro runs before the Selector on it");
        assert!(at(gyro) < at(mul) && at(sel) < at(mul), "the multiply after both its inputs");
        // Every input reads a module that ran before it.
        for (i, n) in graph.nodes.iter().enumerate() {
            for src in n.input_sources.iter().flatten() {
                assert!(src.0 < i, "{} reads node {} that runs after it", n.module_id, graph.nodes[src.0].module_id);
            }
        }
    }
}

#[cfg(test)]
mod jsm_passthrough_tests {
    use super::{jsm_tuning_passthrough, CONFIG_BLOCK_ALL_PIN, GYRO_IMU_PINS};
    use flexinput_engine::eval::{JsmFeel as F, JsmHand as H};

    // Whatever reaches the game must be the ONE input the setting governs, and
    // the thumb doing the adjusting must be on the other stick — otherwise you
    // are aiming and tuning with the same hand, and every adjustment drives the
    // game as a side effect.
    #[test]
    fn tuning_passes_the_one_input_through_and_frees_the_other_hand() {
        let (pins, free) = jsm_tuning_passthrough(F::Gyro);
        assert_eq!(pins, GYRO_IMU_PINS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(free, None, "both sticks stay nav's while you feel the gyro");

        let (pins, free) = jsm_tuning_passthrough(F::Stick(H::Left));
        assert_eq!(pins, ["left_stick", "left_stick_x", "left_stick_y"]);
        assert_eq!(free, Some(H::Right), "adjust with the hand that isn't in the game");
        // All three forms, or the stick leaks through on one axis only.
        assert_eq!(pins.len(), 3);

        let (pins, free) = jsm_tuning_passthrough(F::Stick(H::Right));
        assert_eq!(pins, ["right_stick", "right_stick_x", "right_stick_y"]);
        assert_eq!(free, Some(H::Left));

        let (pins, _) = jsm_tuning_passthrough(F::Triggers);
        assert_eq!(pins, ["left_trigger", "right_trigger"]);

        // Nothing to feel means nothing gets out — and NOT an empty list, which
        // the block filter reads as "the whole device passes".
        let (pins, free) = jsm_tuning_passthrough(F::Nothing);
        assert_eq!(pins, [CONFIG_BLOCK_ALL_PIN]);
        assert_eq!(free, None);
        assert!(!pins.is_empty(), "an empty list would pass the WHOLE pad");
    }
}

#[cfg(test)]
mod subpatch_bus_tests {
    use super::*;
    use flexinput_core::{PinDescriptor, SignalType};
    use serde_json::json;

    fn node(module_id: &str, ins: &[SignalType], outs: &[SignalType]) -> NodeData {
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: "test".to_string(),
            inputs: ins
                .iter()
                .enumerate()
                .map(|(i, t)| PinDescriptor::new(format!("in{i}"), *t))
                .collect(),
            outputs: outs
                .iter()
                .enumerate()
                .map(|(i, t)| PinDescriptor::new(format!("out{i}"), *t))
                .collect(),
            params: std::collections::HashMap::new(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    fn wire(s: &mut Snarl<NodeData>, from: NodeId, o: usize, to: NodeId, i: usize) {
        s.connect(OutPinId { node: from, output: o }, InPinId { node: to, input: i });
    }

    /// A Response Curve behind a bus-shaping module can pick the pin that module
    /// puts on the bus (`gyro_2d` from a 3DOF to 2D, `mouse_move` from RWS Aim),
    /// which no pad publishes — and a bare pad adds nothing.
    #[test]
    fn a_curve_behind_a_bus_module_sees_the_pins_it_adds() {
        use SignalType::{AutoMap as A, Bool, Vec2};
        let p = egui::Pos2::ZERO;
        let pad = || {
            let mut n = node("device.source", &[], &[A]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        };
        let curve = |s: &mut Snarl<NodeData>| s.insert_node(p, node("module.automap_response_curve", &[A], &[A]));

        // pad → 3DOF (AutoMap in 0, Map out 6) → curve
        let mut s = Snarl::new();
        let dev = s.insert_node(p, pad());
        let dof = s.insert_node(p, node("processing.gyro_3dof",
            &[A, Bool, Vec2, Vec2, Vec2, Vec2, Vec2, Vec2],
            &[Vec2, Vec2, Vec2, Vec2, Bool, Vec2, A]));
        let c1 = curve(&mut s);
        wire(&mut s, dev, 0, dof, 0);
        wire(&mut s, dof, 6, c1, 0);
        let extra = automap_bus_extra_pins(&s, c1, 0, None);
        assert!(extra.contains(&flexinput_core::automap::GYRO_2D_PIN), "3DOF adds gyro_2d: {extra:?}");

        // pad → RWS Aim (AutoMap in 3, Map out 3) → curve
        let mut s2 = Snarl::new();
        let dev2 = s2.insert_node(p, pad());
        let rws = s2.insert_node(p, node("processing.rws", &[Vec2, Vec2, Bool, A], &[Vec2, Vec2, Vec2, A]));
        let c2 = curve(&mut s2);
        wire(&mut s2, dev2, 0, rws, 3);
        wire(&mut s2, rws, 3, c2, 0);
        let extra2 = automap_bus_extra_pins(&s2, c2, 0, None);
        assert!(extra2.contains(&flexinput_core::automap::MOUSE_MOVE_PIN), "RWS adds mouse_move: {extra2:?}");

        // pad → curve straight: no module, nothing extra.
        let mut s3 = Snarl::new();
        let dev3 = s3.insert_node(p, pad());
        let c3 = curve(&mut s3);
        wire(&mut s3, dev3, 0, c3, 0);
        assert!(automap_bus_extra_pins(&s3, c3, 0, None).is_empty(), "a bare pad adds no bus pin");
    }

    /// An AutoMap curve republishes the bus it reshapes: it is stamped with the
    /// pad it reads, and a sink behind it reads the curve's bus — never the raw
    /// pad, which would skip the curve.
    #[test]
    fn a_sink_behind_an_automap_curve_reads_the_curved_bus() {
        for module in ["module.automap_response_curve", "module.automap_twoway_response_curve"] {
            let p = egui::Pos2::ZERO;
            let mut s: Snarl<NodeData> = Snarl::new();
            let dev = s.insert_node(p, {
                let mut n = node("device.source", &[], &[SignalType::AutoMap]);
                n.params.insert("device_id".into(), json!("gilrs:pad:0"));
                n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
                n
            });
            let curve = s.insert_node(p, node(module, &[SignalType::AutoMap], &[SignalType::AutoMap]));
            wire(&mut s, dev, 0, curve, 0);

            let (id, _, upstream) = find_automap_device_rec(&s, OutPinId { node: curve, output: 0 }, None)
                .expect("the curve's output resolves");
            assert_eq!(id, format!("collector:{}", curve.0), "{module}");
            assert_eq!(upstream.as_deref(), Some("gilrs:pad:0"), "{module}");

            let (graph, _) = build_processing_graph(&s, Default::default());
            let snap = graph.nodes.iter().find(|n| n.module_id == module).expect("curve in graph");
            assert_eq!(snap.params.get("_automap_device_id").and_then(|v| v.as_str()), Some("gilrs:pad:0"), "{module}");
        }
    }

    /// Two curves in series, then a JSM node: each still knows the PAD it comes
    /// from, not the curve before it. The second curve used to hand on the
    /// first's `collector:` key as the device, so the JSM node read pad facts
    /// (its Tune graph's gyro dot, the buttons it has) off a device that
    /// doesn't exist.
    #[test]
    fn a_chain_of_republishers_still_knows_its_pad() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let am = |m: &str| node(m, &[SignalType::AutoMap], &[SignalType::AutoMap]);
        let c1 = s.insert_node(p, am("module.automap_response_curve"));
        let c2 = s.insert_node(p, am("module.automap_response_curve"));
        let remap = s.insert_node(p, am("module.remapper"));
        let jsm = s.insert_node(p, am("module.jsm"));
        wire(&mut s, dev, 0, c1, 0);
        wire(&mut s, c1, 0, c2, 0);
        wire(&mut s, c2, 0, remap, 0);
        wire(&mut s, remap, 0, jsm, 0);

        for (at, key) in [(c2, format!("collector:{}", c2.0)), (remap, format!("remap:{}", remap.0))] {
            let (id, _, upstream) = find_automap_device_rec(&s, OutPinId { node: at, output: 0 }, None)
                .expect("resolves");
            assert_eq!(id, key);
            assert_eq!(upstream.as_deref(), Some("gilrs:pad:0"), "{key}: the pad, not the hop before");
            assert_eq!(
                find_automap_device_id_for_viewer(&s, OutPinId { node: at, output: 0 }, None).as_deref(),
                Some("gilrs:pad:0"),
                "{key}: the viewer agrees"
            );
        }
        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.module_id == "module.jsm").expect("jsm in graph");
        assert_eq!(snap.params.get("_automap_device_id").and_then(|v| v.as_str()), Some("gilrs:pad:0"));
        assert_eq!(
            snap.params.get("_automap_collector_id").and_then(|v| v.as_str()),
            Some(format!("remap:{}", remap.0).as_str()),
            "and still reads the bus from the node right before it"
        );
    }

    /// A gyro / accel pick draws its three axes as three labelled channels on the
    /// one graph, and tuning it from the config overlay passes that sensor alone.
    #[test]
    fn a_gyro_pick_is_three_labelled_channels_and_passes_only_the_gyro() {
        use crate::canvas::viewer::{curve_channel_labels, curve_channels, curve_ui_module_id};
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let curve = s.insert_node(p, {
            let mut n = node("module.automap_response_curve", &[SignalType::AutoMap], &[SignalType::AutoMap]);
            n.params.insert("am_curve_pin".into(), json!("gyro"));
            n
        });
        wire(&mut s, dev, 0, curve, 0);

        let n = s.get_node(curve).unwrap();
        assert_eq!(curve_channels(n), 3);
        assert_eq!(curve_channel_labels(n).map(|l| l.len()), Some(3));
        assert_eq!(curve_ui_module_id(n), "module.response_curve", "three floats, not a vec");

        let (_, pins) = config_passthrough_pins_for(&s, &[], curve.0, None, None).expect("a passthrough");
        for p in ["gyro_x", "gyro_y", "gyro_z"] {
            assert!(pins.contains(&p.to_string()), "{p} in {pins:?}");
        }
        assert!(!pins.iter().any(|p| p.starts_with("accel")), "{pins:?}");

        // A touch point is X and Y, and passes with its touch flag — the game
        // has to see the finger land, not just move.
        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("touch1"));
        let n = s.get_node(curve).unwrap();
        assert_eq!(curve_channels(n), 2);
        assert_eq!(curve_channel_labels(n), Some(&["X", "Y"][..]));
        let (_, pins) = config_passthrough_pins_for(&s, &[], curve.0, None, None).expect("a passthrough");
        for p in ["touch1_x", "touch1_y", "touch1_active"] {
            assert!(pins.contains(&p.to_string()), "{p} in {pins:?}");
        }
        assert!(!pins.iter().any(|p| p.starts_with("touch2")), "{pins:?}");

        // One touch axis alone brings the flag too.
        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("touch2_y"));
        let (_, pins) = config_passthrough_pins_for(&s, &[], curve.0, None, None).expect("a passthrough");
        assert!(pins.contains(&"touch2_active".to_string()), "{pins:?}");

        // A single pin is one channel, with no legend.
        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("left_trigger"));
        let n = s.get_node(curve).unwrap();
        assert_eq!(curve_channels(n), 1);
        assert!(curve_channel_labels(n).is_none());
    }

    /// The Area Mapper republishes the bus it maps: stamped with the pad it
    /// reads, and a sink behind it reads its bus, never the raw pad.
    #[test]
    fn a_sink_behind_an_area_mapper_reads_the_mapped_bus() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let area = s.insert_node(p, node("module.area_mapper", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        wire(&mut s, dev, 0, area, 0);

        let (id, _, upstream) = find_automap_device_rec(&s, OutPinId { node: area, output: 0 }, None)
            .expect("the mapper's output resolves");
        assert_eq!(id, format!("collector:{}", area.0));
        assert_eq!(upstream.as_deref(), Some("gilrs:pad:0"));

        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.module_id == "module.area_mapper").expect("mapper in graph");
        assert_eq!(snap.params.get("_automap_device_id").and_then(|v| v.as_str()), Some("gilrs:pad:0"));
    }

    /// Tuning an Area Mapper from the config overlay passes its picked pair
    /// through, and nothing else.
    #[test]
    fn an_area_mapper_passes_its_input_through_the_config_overlay() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let area = s.insert_node(p, node("module.area_mapper", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        wire(&mut s, dev, 0, area, 0);
        let (d, pins) = config_passthrough_pins_for(&s, &[], area.0, None, None).expect("a passthrough");
        assert_eq!(d, "gilrs:pad:0");
        for p in ["left_stick", "left_stick_x", "left_stick_y", "left_stick_touch"] {
            assert!(pins.contains(&p.to_string()), "{p} in {pins:?}");
        }
        assert!(!pins.iter().any(|p| p.starts_with("right_")), "{pins:?}");
        // The left stick is felt, so the right one drives the editor.
        assert_eq!(control_input_from_pins(&pins), ControlInput::RightStick);

        s.get_node_mut(area).unwrap().params.insert("area_input".into(), json!("touch2"));
        let (_, pins) = config_passthrough_pins_for(&s, &[], area.0, None, None).expect("a passthrough");
        assert_eq!(pins, vec!["touch2_active", "touch2_x", "touch2_y"]);
    }

    /// A sink behind a Gyro to Stick Rotation reads the node's own bus (the
    /// turned stick), and the node reads the pad.
    #[test]
    fn a_sink_behind_a_stick_rotation_reads_the_turned_bus() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let rot = s.insert_node(p, node("module.stick_rotation", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        wire(&mut s, dev, 0, rot, 0);

        let (id, _, upstream) = find_automap_device_rec(&s, OutPinId { node: rot, output: 0 }, None)
            .expect("the rotation's output resolves");
        assert_eq!(id, format!("collector:{}", rot.0));
        assert_eq!(upstream.as_deref(), Some("gilrs:pad:0"));

        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.module_id == "module.stick_rotation").expect("in graph");
        assert_eq!(snap.params.get("_automap_device_id").and_then(|v| v.as_str()), Some("gilrs:pad:0"));
    }

    /// Tuning a Gyro to Stick Rotation from the config overlay passes the stick
    /// it turns and the motion sensors through — the rotation can't be felt
    /// with either alone — and leaves the other stick to drive the editor.
    #[test]
    fn a_stick_rotation_passes_its_stick_and_the_gyro_through_the_config_overlay() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let rot = s.insert_node(p, node("module.stick_rotation", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        wire(&mut s, dev, 0, rot, 0);
        let (d, pins) = config_passthrough_pins_for(&s, &[], rot.0, None, None).expect("a passthrough");
        assert_eq!(d, "gilrs:pad:0");
        for p in ["right_stick", "right_stick_x", "right_stick_y", "gyro_z", "accel_z"] {
            assert!(pins.contains(&p.to_string()), "{p} in {pins:?}");
        }
        assert!(!pins.iter().any(|p| p.starts_with("left_")), "{pins:?}");
        assert_eq!(control_input_from_pins(&pins), ControlInput::LeftStick);

        s.get_node_mut(rot).unwrap().params.insert("rot_stick".into(), json!("left_stick"));
        let (_, pins) = config_passthrough_pins_for(&s, &[], rot.0, None, None).expect("a passthrough");
        assert!(pins.contains(&"left_stick".to_string()) && !pins.iter().any(|p| p.starts_with("right_")), "{pins:?}");
    }

    /// A Two-way Curve's `.fxc` preset carries both lanes, the Hyst graph and
    /// every hysteresis / peak-hold setting, and loading it replaces them all;
    /// a plain curve's preset has no two-way section.
    #[test]
    fn a_two_way_preset_round_trips_its_whole_setup() {
        use crate::canvas::viewer::{apply_twoway_preset, twoway_preset_section, CurveFile};
        let mut src = node("module.twoway_response_curve", &[SignalType::Float], &[SignalType::Float]);
        for (k, v) in [
            ("points", json!([[0.0, 0.0], [0.02, 1.0], [1.0, 1.0]])), ("biases", json!([0.0, 0.0])),
            ("points_dn", json!([[0.0, 0.0], [0.84, 0.0], [1.0, 1.0]])), ("biases_dn", json!([0.0, 0.0])),
            ("hyst_points", json!([[0.0, 0.0], [0.5, 0.4]])), ("hyst_biases", json!([0.0])),
            ("hysteresis_pct", json!(1.5)), ("hyst_dir", json!("down")), ("hyst_start_up", json!(true)),
            ("interp_ms", json!(0.0)), ("peak_hold_ms", json!(25.0)), ("peak_hold_dir", json!("up")),
        ] { src.params.insert(k.into(), v); }

        let section = twoway_preset_section(&src).expect("a two-way section");
        let file = CurveFile {
            points: vec![[0.0, 0.0], [1.0, 1.0]], biases: vec![], absolute: true,
            in_min: -1.0, in_max: 1.0, out_min: -1.0, out_max: 1.0, grid_x: 4, grid_y: 4,
            snap: false, scale_t: 0.0, trail_ms: 300, show_scaled_grid: false, show_grid_labels: false,
            twoway: Some(section),
        };
        let back: CurveFile = serde_json::from_str(&serde_json::to_string(&file).unwrap()).unwrap();

        let mut dst = node("module.twoway_response_curve", &[SignalType::Float], &[SignalType::Float]);
        dst.params.insert("hyst_points".into(), json!([[0.0, 0.9], [1.0, 0.9]]));
        dst.params.insert("hyst_biases".into(), json!([0.0]));
        apply_twoway_preset(&mut dst, back.twoway.as_ref().unwrap());
        for k in crate::canvas::viewer::TWOWAY_PRESET_KEYS {
            assert_eq!(dst.params.get(*k), src.params.get(*k), "{k}");
        }

        let plain = node("module.response_curve", &[SignalType::Float], &[SignalType::Float]);
        assert!(twoway_preset_section(&plain).is_none());
        let old: CurveFile = serde_json::from_str(r#"{"points":[[0,0],[1,1]]}"#).unwrap();
        assert!(old.twoway.is_none(), "an older file still loads");
    }

    /// A gyro / accel pick reads in its sensor's units, and its In/Out only
    /// zoom the graph: the engine is handed the whole sensor as the range, so
    /// nothing is rescaled — while a trigger pick keeps scaling by its own
    /// stored ranges, untouched by the gyro's view.
    #[test]
    fn a_motion_pick_shows_units_and_only_zooms() {
        use crate::canvas::viewer::{CurveView, MotionUnit};
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let curve = s.insert_node(p, {
            let mut n = node("module.automap_response_curve", &[SignalType::AutoMap], &[SignalType::AutoMap]);
            n.params.insert("am_curve_pin".into(), json!("gyro"));
            n.params.insert("in_min".into(), json!(-0.3));
            n.params.insert("in_max".into(), json!(0.3));
            n.params.insert("out_max".into(), json!(0.6));
            n
        });

        let n = s.get_node(curve).unwrap();
        assert_eq!(MotionUnit::of(n), Some(MotionUnit::Gyro));
        // Default view: ±500 °/s of a ±2000 °/s sensor, so a quarter of the graph.
        let v = CurveView::of(n, true, 0.0);
        assert!((v.x_hi - 0.25).abs() < 1e-6 && (v.y_hi - 0.25).abs() < 1e-6, "{v:?}");
        assert_eq!(v.labels_in(&[0.25])[0], "500°/s");
        assert_eq!((v.in_max, v.out_max), (1.0, 1.0), "values read against the whole sensor");

        // Zooming out to the whole sensor is a view change only.
        s.get_node_mut(curve).unwrap().params.insert("gyro_view_in_max".into(), json!(2000.0));
        let v = CurveView::of(s.get_node(curve).unwrap(), true, 0.0);
        assert!((v.x_hi - 1.0).abs() < 1e-6, "{v:?}");
        assert_eq!(v.labels_in(&[0.5])[0], "1000°/s");

        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.node_uid == curve.0).unwrap();
        for k in ["in_max", "out_max"] {
            assert_eq!(snap.params.get(k).and_then(|v| v.as_f64()), Some(1.0), "{k} runs on the whole sensor");
        }

        // Accel reads in G.
        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("accel_z"));
        let v = CurveView::of(s.get_node(curve).unwrap(), true, 0.0);
        assert_eq!(MotionUnit::of(s.get_node(curve).unwrap()), Some(MotionUnit::Accel));
        assert_eq!(v.labels_in(&[v.x_hi])[0], "2.0 G");

        // A trigger keeps its own stored ranges, and its labels stay percent.
        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("left_trigger"));
        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.node_uid == curve.0).unwrap();
        assert_eq!(snap.params.get("in_max").and_then(|v| v.as_f64()), Some(0.3));
        let v = CurveView::of(s.get_node(curve).unwrap(), true, 0.0);
        assert!(v.unit.is_none() && (v.x_hi - 1.0).abs() < 1e-6, "{v:?}");
        assert_eq!(v.labels_in(&[1.0])[0], "30%");
    }

    /// Grid labels carry as many decimals as their spacing needs, and a value
    /// under 10 always shows a fraction.
    #[test]
    fn axis_labels_show_the_precision_the_scale_needs() {
        use crate::canvas::viewer::axis_labels;
        assert_eq!(axis_labels(&[0.0, 125.0, 250.0, 500.0], "°/s"), ["0°/s", "125°/s", "250°/s", "500°/s"]);
        assert_eq!(axis_labels(&[0.0, 2.5, 5.0, 12.5], ""), ["0", "2.5", "5.0", "12.5"]);
        assert_eq!(axis_labels(&[0.0, 0.05, 0.1], " G"), ["0 G", "0.05 G", "0.10 G"]);
        assert_eq!(axis_labels(&[0.0, 2.0, 4.0, 20.0], "%"), ["0%", "2.0%", "4.0%", "20%"]);
    }

    /// A plain curve fed from a motion sensor knows it: from a pad's gyro pin,
    /// from a 3DOF to 2D in Pointer mode (not Steering), across a sub-patch
    /// inlet — and not when its inputs disagree.
    #[test]
    fn plain_curves_trace_a_motion_source_through_their_wires() {
        use crate::canvas::viewer::{refresh_motion_units, MotionUnit};
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::Float, SignalType::Float, SignalType::Float]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["gyro_x", "accel_z", "left_trigger"]));
            n
        });
        let gyro_curve = s.insert_node(p, node("module.response_curve", &[SignalType::Float], &[SignalType::Float]));
        wire(&mut s, pad, 0, gyro_curve, 0);
        let mixed = s.insert_node(p, node("module.response_curve", &[SignalType::Float, SignalType::Float], &[SignalType::Float, SignalType::Float]));
        wire(&mut s, pad, 0, mixed, 0);
        wire(&mut s, pad, 1, mixed, 1);
        let trigger = s.insert_node(p, node("module.response_curve", &[SignalType::Float], &[SignalType::Float]));
        wire(&mut s, pad, 2, trigger, 0);
        // A curve after a motion curve still carries the gyro.
        let chained = s.insert_node(p, node("module.twoway_response_curve", &[SignalType::Float], &[SignalType::Float]));
        wire(&mut s, gyro_curve, 0, chained, 0);
        let dof = s.insert_node(p, {
            let mut n = node("processing.gyro_3dof", &[SignalType::AutoMap], &[SignalType::Vec2, SignalType::Float, SignalType::Float]);
            n.params.insert("family".into(), json!("pointer"));
            n
        });
        let vec_curve = s.insert_node(p, node("module.vec_response_curve", &[SignalType::Vec2], &[SignalType::Vec2]));
        wire(&mut s, dof, 0, vec_curve, 0);
        // Inside a sub-patch, fed through its inlet.
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inlet = inner.insert_node(p, {
            let mut n = node("subpatch.inlet", &[], &[SignalType::Float]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        let inner_curve = inner.insert_node(p, node("module.response_curve", &[SignalType::Float], &[SignalType::Float]));
        wire(&mut inner, inlet, 0, inner_curve, 0);
        let sp = s.insert_node(p, {
            let mut n = node("subpatch", &[SignalType::Float], &[]);
            n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch { snarl: Box::new(inner), ..Default::default() }));
            n
        });
        wire(&mut s, pad, 1, sp, 0);

        refresh_motion_units(&mut s);
        let unit = |s: &Snarl<NodeData>, id| MotionUnit::of(s.get_node(id).unwrap());
        assert_eq!(unit(&s, gyro_curve), Some(MotionUnit::Gyro));
        assert_eq!(unit(&s, chained), Some(MotionUnit::Gyro));
        assert_eq!(unit(&s, vec_curve), Some(MotionUnit::Gyro), "3DOF Pointer hands on gyro rates");
        assert_eq!(unit(&s, mixed), None, "gyro and accel disagree");
        assert_eq!(unit(&s, trigger), None);
        let inner_unit = s.get_node(sp).unwrap().subpatch.as_ref().unwrap().snarl.get_node(inner_curve).unwrap().extra.motion_unit;
        assert_eq!(inner_unit, Some(MotionUnit::Accel), "traced out through the inlet");

        // The engine runs it on the whole sensor.
        s.get_node_mut(gyro_curve).unwrap().params.insert("in_max".into(), json!(0.2));
        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.node_uid == gyro_curve.0).unwrap();
        assert_eq!(snap.params.get("in_max").and_then(|v| v.as_f64()), Some(1.0));

        // Steering integrates the rates: not gyro units any more.
        s.get_node_mut(dof).unwrap().params.insert("family".into(), json!("steering"));
        refresh_motion_units(&mut s);
        assert_eq!(unit(&s, vec_curve), None);
    }

    /// A Knob wired through a Response Curve to a Feedback Control's HD-rumble pitch: the
    /// curve's Out axis reads in Hz, and the Knob takes the pin's name and reads its value
    /// through the curve in Hz - until it is named by hand. A Readout on a Feedback Control's
    /// rumble outlet reads in %.
    #[test]
    fn a_knob_and_a_curve_on_a_feedback_pin_read_in_its_units() {
        use crate::canvas::viewer::refresh_motion_units;
        use crate::canvas::viewer::units::PinUnit;
        const F: SignalType = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let knob = s.insert_node(p, {
            let mut n = node("module.knob", &[], &[F]);
            n.display_name = "Knob".into();
            n
        });
        let curve = s.insert_node(p, node("module.response_curve", &[F], &[F]));
        let n_in = flexinput_core::automap::FEEDBACK_INLET_PINS.len();
        let fb = s.insert_node(p, node("module.feedback_control", &vec![F; n_in + 1], &[SignalType::AutoMap, F, F, F, F, F]));
        let hd_l_freq = flexinput_core::automap::FEEDBACK_INLET_PINS.iter().position(|p| p.id == "hd_l_freq").unwrap() + 1;
        wire(&mut s, knob, 0, curve, 0);
        wire(&mut s, curve, 0, fb, hd_l_freq);
        let readout = s.insert_node(p, node("display.readout", &[F], &[]));
        wire(&mut s, fb, 1, readout, 0); // Rumble (strong), as the game asks it

        refresh_motion_units(&mut s);
        let k = s.get_node(knob).unwrap();
        let t = k.extra.out_target.clone().expect("the knob found the pin");
        assert!(matches!(t.unit, PinUnit::Hz(_)), "{t:?}");
        assert_eq!(k.display_name, "HD Rumble L: Frequency", "it takes the pin's name");
        assert!(matches!(s.get_node(curve).unwrap().extra.out_target.as_ref().map(|t| t.unit), Some(PinUnit::Hz(_))));
        assert_eq!(s.get_node(readout).unwrap().extra.out_target.as_ref().map(|t| t.unit), Some(PinUnit::Percent));
        // The knob reads its own value in Hz, and the curve it feeds reads its In axis in Hz
        // too; a curve fed by something else keeps its own In scale.
        let reading = crate::canvas::viewer::knob_reading(&s, knob, 0.5);
        assert!(reading.ends_with(" Hz"), "{reading}");
        assert!(matches!(s.get_node(curve).unwrap().extra.curve_in_target, Some(PinUnit::Hz(_))));
        let constant = s.insert_node(p, node("module.constant", &[], &[F]));
        s.disconnect(OutPinId { node: knob, output: 0 }, InPinId { node: curve, input: 0 });
        wire(&mut s, constant, 0, curve, 0);
        refresh_motion_units(&mut s);
        assert!(s.get_node(curve).unwrap().extra.curve_in_target.is_none(), "a Constant keeps its own scale");
        assert!(s.get_node(curve).unwrap().extra.out_target.is_some(), "the Out axis still reads in Hz");
        s.disconnect(OutPinId { node: constant, output: 0 }, InPinId { node: curve, input: 0 });
        wire(&mut s, knob, 0, curve, 0);
        refresh_motion_units(&mut s);

        // Named by hand, it keeps the name; unwired, a name it took goes back to "Knob".
        s.get_node_mut(knob).unwrap().display_name = "Pitch".into();
        refresh_motion_units(&mut s);
        assert_eq!(s.get_node(knob).unwrap().display_name, "Pitch");
        s.get_node_mut(knob).unwrap().display_name = "HD Rumble L: Frequency".into();
        s.disconnect(OutPinId { node: curve, output: 0 }, InPinId { node: fb, input: hd_l_freq });
        refresh_motion_units(&mut s);
        assert_eq!(s.get_node(knob).unwrap().display_name, "Knob");
        assert!(s.get_node(curve).unwrap().extra.out_target.is_none());
    }

    /// A signal's source survives the modules that only shape it, in curves and
    /// scope channels alike, and what's on the way decides how they combine.
    #[test]
    fn the_source_is_traced_through_modules_that_shape_a_signal() {
        use crate::canvas::viewer::{refresh_motion_units, MotionUnit};
        const F: SignalType = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, {
            let mut n = node("device.source", &[], &[F, F, F, F]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["gyro_x", "gyro_y", "accel_z", "left_trigger"]));
            for (o, name) in n.outputs.iter_mut().zip(["Gyro X", "Gyro Y", "Accel Z", "LT"]) {
                o.name = name.into();
            }
            n
        });
        let knob = s.insert_node(p, node("module.knob", &[], &[F]));
        // A module fed from `ins`, with an Oscilloscope channel and a curve on it.
        let via = |s: &mut Snarl<NodeData>, module: &str, name: &str, ins: &[Option<(NodeId, usize)>]| {
            let n = s.insert_node(p, {
                let outs: &[SignalType] = if module == "module.vec_to_deflection" { &[F, F] } else { &[F] };
                let mut n = node(module, &vec![F; ins.len()], outs);
                n.display_name = name.into();
                n
            });
            for (i, from) in ins.iter().enumerate() {
                if let Some((from, o)) = *from {
                    wire(s, from, o, n, i);
                }
            }
            let curve = s.insert_node(p, node("module.response_curve", &[F], &[F]));
            wire(s, n, 0, curve, 0);
            let scope = s.insert_node(p, node("display.oscilloscope", &[F], &[]));
            wire(s, n, 0, scope, 0);
            (n, curve, scope)
        };
        let gyro = Some((pad, 0));
        let gyro_y = Some((pad, 1));
        let accel = Some((pad, 2));
        let trigger = Some((pad, 3));
        let knob = Some((knob, 0));

        let (_, gain_first, _) = via(&mut s, "math.multiply", "Multiply", &[knob, gyro]);
        let (_, gated, gated_scope) = via(&mut s, "math.multiply", "Multiply", &[trigger, gyro]);
        let (_, bad_product, _) = via(&mut s, "math.multiply", "Multiply", &[gyro, accel]);
        let (_, offset, _) = via(&mut s, "math.add", "Add", &[gyro, knob]);
        let (_, stick_mix, mix_scope) = via(&mut s, "math.add", "Add", &[gyro, trigger]);
        let (_, same_kind, kind_scope) = via(&mut s, "math.add", "Add", &[gyro, gyro_y]);
        let (_, same_pin, _) = via(&mut s, "math.subtract", "Subtract", &[gyro, gyro]);
        let (_, numerator, _) = via(&mut s, "math.divide", "Divide", &[gyro, trigger]);
        let (_, denominator, _) = via(&mut s, "math.divide", "Divide", &[trigger, gyro]);
        // In Sample and Hold's signal pin, not its trigger.
        let (_, sampled, sampled_scope) = via(&mut s, "module.sample_hold", "Sample and Hold", &[gyro, trigger]);
        let (_, by_trigger_only, _) = via(&mut s, "module.sample_hold", "Sample and Hold", &[trigger, gyro]);
        // A Selector's select and a Split's select aren't its signal.
        let (_, selected, _) = via(&mut s, "module.selector", "Selector", &[trigger, gyro, gyro_y]);
        let (_, either, _) = via(&mut s, "module.selector", "Selector", &[knob, gyro, trigger]);
        let (_, split, _) = via(&mut s, "module.split", "Split", &[trigger, gyro]);
        let (_, compared, _) = via(&mut s, "logic.greater_than", "Greater Than", &[gyro, knob]);
        let (_, nothing, knob_scope) = via(&mut s, "math.multiply", "Multiply", &[knob, knob]);

        // A chain, ending on the module that shaped it last.
        let (held, _, _) = via(&mut s, "module.sample_hold", "Sample and Hold", &[gyro, trigger]);
        let (scaled, _, _) = via(&mut s, "math.multiply", "Gyro pass", &[Some((held, 0)), knob]);
        let (_, chained, chained_scope) = via(&mut s, "module.average", "Average", &[Some((scaled, 0))]);
        // A module's other output is its own signal.
        let (deflect, _, _) = via(&mut s, "module.vec_to_deflection", "Vec to Deflection", &[gyro]);
        let angle = s.insert_node(p, node("module.response_curve", &[F], &[F]));
        wire(&mut s, deflect, 1, angle, 0);

        refresh_motion_units(&mut s);
        let unit = |id| MotionUnit::of(s.get_node(id).unwrap());
        let gyro_unit = Some(MotionUnit::Gyro);
        assert_eq!(unit(gain_first), gyro_unit, "the Knob on the first pin is only a gain");
        assert_eq!(unit(gated), gyro_unit, "a trigger times a gyro still reads in °/s");
        assert_eq!(unit(bad_product), None, "gyro times accel is neither");
        assert_eq!(unit(offset), gyro_unit, "a Knob is an offset");
        assert_eq!(unit(stick_mix), None, "adding a real signal with no unit mixes them");
        assert_eq!(unit(same_kind), gyro_unit);
        assert_eq!(unit(same_pin), gyro_unit);
        assert_eq!(unit(numerator), gyro_unit);
        assert_eq!(unit(denominator), None, "only the first pin of a Divide is its signal");
        assert_eq!(unit(sampled), gyro_unit);
        assert_eq!(unit(by_trigger_only), None, "the trigger isn't what it holds");
        assert_eq!(unit(selected), gyro_unit, "every branch is a gyro");
        assert_eq!(unit(either), None, "not every branch is a gyro");
        assert_eq!(unit(split), gyro_unit);
        assert_eq!(unit(compared), None, "a comparison is a new signal");
        assert_eq!(unit(nothing), None);
        assert_eq!(unit(chained), gyro_unit);
        assert_eq!(unit(angle), None, "a Deflection's Angle isn't in °/s");

        let legend = |id: NodeId| s.get_node(id).unwrap().extra.scope_channels[0].clone();
        assert_eq!(legend(gated_scope).name, "Gyro X · Multiply");
        assert_eq!(legend(gated_scope).unit, gyro_unit);
        assert_eq!(legend(sampled_scope).name, "Gyro X · Sample and Hold");
        assert_eq!(legend(chained_scope).name, "Gyro X · Average");
        assert_eq!(legend(mix_scope).name, "Add", "no one source to name");
        assert_eq!(legend(mix_scope).unit, None);
        assert_eq!(legend(kind_scope).name, "Add");
        assert_eq!(legend(kind_scope).unit, gyro_unit);
        assert_eq!(legend(knob_scope).name, "Multiply");
    }

    /// Every stock preset's gyro curves take the 3DOF through their gates (a
    /// Multiply, and in some a filter branch of Selector and Split): they read
    /// in °/s, and the engine runs them on the ranges the preset stores. Swept
    /// over the factory folder, so presets ship and retire and the sweep
    /// follows; a preset without a gyro curve (the JSM setup) is not this
    /// test's business.
    #[test]
    fn the_presets_gyro_curves_keep_their_source_and_their_response() {
        use crate::canvas::viewer::{refresh_motion_units, MotionUnit};
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../app/assets/sub-patches");
        let mut swept = 0;
        for entry in std::fs::read_dir(&dir).expect("the preset folder is there").flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("fxsp") { continue; }
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
            let json = std::fs::read_to_string(&path).expect("the preset is there");
            let file: crate::app::subpatch::SubPatchFile = serde_json::from_str(&json).expect("it parses");
            let mut snarl = *file.sub_patch.snarl;
            refresh_motion_units(&mut snarl);
            let curves: Vec<egui_snarl::NodeId> = snarl.nodes_ids_data()
                .filter(|(_, n)| n.value.display_name == "Gyro Response Curve")
                .map(|(id, _)| id)
                .collect();
            for id in curves {
                swept += 1;
                let n = snarl.get_node(id).unwrap();
                assert_eq!(MotionUnit::of(n), Some(MotionUnit::Gyro), "{name}");
                for (key, stored_default) in [("in_max", 1.0), ("out_max", 1.0)] {
                    let stored = n.params.get(key).and_then(|v| v.as_f64()).unwrap_or(stored_default);
                    assert_eq!(stored, 1.0, "{name}: {key} is what the whole sensor runs on anyway");
                }
            }
        }
        assert!(swept >= 1, "the factory folder ships at least one gyro curve");
    }

    /// Where a gyro curve's output lands is wiring-specific, and wiring moves
    /// when presets ship, so this case runs on a fixture: the stock preset
    /// copied in, pinned. The gyro curve goes through a Multiply gate into RWS
    /// Aim's 3DOF input - aim, not a stick's share - so the Out axis is angular
    /// velocity: no deflection.
    #[test]
    fn the_gyro_curve_feeding_rws_reads_as_aim_not_deflection() {
        use crate::canvas::viewer::{refresh_motion_units, MotionUnit};
        let path = format!("{}/tests/fixtures/gyro_curve_into_rws.fxsp", env!("CARGO_MANIFEST_DIR"));
        let json = std::fs::read_to_string(&path).expect("the fixture is there");
        let file: crate::app::subpatch::SubPatchFile = serde_json::from_str(&json).expect("it parses");
        let mut snarl = *file.sub_patch.snarl;
        refresh_motion_units(&mut snarl);
        let (id, _) = snarl.nodes_ids_data()
            .find(|(_, n)| n.value.display_name == "Gyro Response Curve")
            .expect("the fixture has its gyro curve");
        let n = snarl.get_node(id).unwrap();
        assert_eq!(MotionUnit::of(n), Some(MotionUnit::Gyro));
        assert!(!n.extra.curve_out_deflects,
            "RWS Aim's input is the sensor's own, so the Out axis is not a stick's share");
    }

    /// A gyro curve's Out axis reads as a share of the range it drives, when what
    /// it drives has one: In stays in °/s, and the engine sees no difference.
    #[test]
    fn a_curve_driving_a_stick_reads_its_output_as_a_share_of_it() {
        use crate::canvas::viewer::{refresh_motion_units, CurveView, MotionUnit};
        const F: SignalType = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, {
            let mut n = node("device.source", &[], &[F]);
            n.params.insert("output_pin_ids".into(), json!(["gyro_x"]));
            n
        });
        let collect = s.insert_node(p, {
            let mut n = node("module.automap_collect", &[SignalType::AutoMap, F, F, F, F], &[]);
            n.params.insert("collect_input_pin_ids".into(), json!(["right_stick", "gyro_y", "mouse_move", "left_trigger"]));
            n
        });
        let curve = |s: &mut Snarl<NodeData>| {
            let c = s.insert_node(p, node("module.response_curve", &[F], &[F]));
            wire(s, pad, 0, c, 0);
            c
        };
        let deflects = |s: &Snarl<NodeData>, id| s.get_node(id).unwrap().extra.curve_out_deflects;

        // Direct, and through a Multiply and a Split's data pin.
        let to_stick = curve(&mut s);
        wire(&mut s, to_stick, 0, collect, 1);
        let through = curve(&mut s);
        let mul = s.insert_node(p, node("math.multiply", &[F, F], &[F]));
        wire(&mut s, through, 0, mul, 0);
        let split = s.insert_node(p, node("module.split", &[F, F], &[F, F]));
        wire(&mut s, mul, 0, split, 1);
        wire(&mut s, split, 1, collect, 4);
        // Into a sub-patch and out the other side, to a sink.
        let across = curve(&mut s);
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inlet = inner.insert_node(p, {
            let mut n = node("subpatch.inlet", &[], &[F]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        let outlet = inner.insert_node(p, {
            let mut n = node("subpatch.outlet", &[F], &[]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        wire(&mut inner, inlet, 0, outlet, 0);
        let sp = s.insert_node(p, {
            let mut n = node("subpatch", &[F], &[F]);
            n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch { snarl: Box::new(inner), ..Default::default() }));
            n
        });
        wire(&mut s, across, 0, sp, 0);
        let sink = s.insert_node(p, {
            let mut n = node("device.sink", &[SignalType::AutoMap, F], &[]);
            n.params.insert("input_pin_ids".into(), json!(["", "left_stick"]));
            n
        });
        wire(&mut s, sp, 0, sink, 1);

        // These keep their units: a gyro pin, RWS's Rotation, and only a scope.
        let to_gyro = curve(&mut s);
        wire(&mut s, to_gyro, 0, collect, 2);
        let to_rws = curve(&mut s);
        let rws = s.insert_node(p, node("processing.rws", &[F, F], &[F]));
        wire(&mut s, to_rws, 0, rws, 0);
        let to_scope = curve(&mut s);
        let scope = s.insert_node(p, node("display.oscilloscope", &[F], &[]));
        wire(&mut s, to_scope, 0, scope, 0);
        // The mouse isn't a 0..1 range, so it neither asks for % nor rules it out.
        let to_mouse = curve(&mut s);
        wire(&mut s, to_mouse, 0, collect, 3);
        let mouse_and_stick = curve(&mut s);
        wire(&mut s, mouse_and_stick, 0, collect, 3);
        wire(&mut s, mouse_and_stick, 0, collect, 1);
        // Something that needs °/s wins over a stick on the same wire.
        let rws_and_stick = curve(&mut s);
        wire(&mut s, rws_and_stick, 0, rws, 0);
        wire(&mut s, rws_and_stick, 0, collect, 1);
        // Driving a Split's select isn't carrying the signal.
        let selects = curve(&mut s);
        let gate = s.insert_node(p, node("module.split", &[F, F], &[F, F]));
        wire(&mut s, selects, 0, gate, 0);
        wire(&mut s, gate, 0, collect, 1);
        // A stick on the output but no sensor on the input: not a motion curve.
        let stick_in = s.insert_node(p, node("module.response_curve", &[F], &[F]));
        wire(&mut s, stick_in, 0, collect, 1);

        refresh_motion_units(&mut s);
        for id in [to_stick, through, across, mouse_and_stick] {
            assert!(deflects(&s, id), "node {}", id.0);
            assert_eq!(MotionUnit::of(s.get_node(id).unwrap()), Some(MotionUnit::Gyro));
        }
        for id in [to_gyro, to_rws, to_scope, to_mouse, rws_and_stick, selects, stick_in] {
            assert!(!deflects(&s, id), "node {}", id.0);
        }

        // In reads ±500 °/s until set, Out the stick's whole range in %.
        let n = s.get_node(to_stick).unwrap();
        let v = CurveView::of(n, true, 0.0);
        assert!((v.x_hi - 0.25).abs() < 1e-6 && (v.y_hi - 1.0).abs() < 1e-6, "{v:?}");
        assert_eq!(v.labels_in(&[0.25])[0], "500°/s");
        assert_eq!(v.labels_out(&[0.5, 1.0]), ["50%", "100%"]);
        assert_eq!(v.value_in(0.25), "500°/s");
        assert_eq!(v.value_out(0.5), "50.0%");
        let kept = CurveView::of(s.get_node(to_gyro).unwrap(), true, 0.0);
        assert_eq!(kept.labels_out(&[0.25])[0], "500°/s");

        // Out zooms on its own keys, leaving the °/s view it would come back to.
        let n = s.get_node_mut(to_stick).unwrap();
        n.params.insert("gyro_view_out_max".into(), json!(1000.0));
        let unit = MotionUnit::Gyro;
        unit.set_view(n, [-500.0, 500.0, -50.0, 150.0]);
        assert_eq!(n.params.get("deflection_view_out_min").and_then(|v| v.as_f64()), Some(-50.0));
        assert_eq!(n.params.get("deflection_view_out_max").and_then(|v| v.as_f64()), Some(100.0), "no further than all of it");
        assert_eq!(n.params.get("gyro_view_out_max").and_then(|v| v.as_f64()), Some(1000.0));

        // The label is all it changes: both still run on the whole sensor.
        let (graph, _) = build_processing_graph(&s, Default::default());
        for id in [to_stick, to_gyro] {
            let snap = graph.nodes.iter().find(|n| n.node_uid == id.0).unwrap();
            for k in ["in_min", "out_min"] {
                assert_eq!(snap.params.get(k).and_then(|v| v.as_f64()), Some(-1.0), "{k}");
            }
            for k in ["in_max", "out_max"] {
                assert_eq!(snap.params.get(k).and_then(|v| v.as_f64()), Some(1.0), "{k}");
            }
        }
    }

    /// Has Changed's hysteresis reads in the units of what's on its wire, stored
    /// the same either way. Knowing the sensor doesn't touch what the engine gets.
    #[test]
    fn has_changed_hysteresis_reads_in_its_inputs_units() {
        use crate::canvas::viewer::{refresh_motion_units, HysteresisField, MotionUnit};
        let f = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, {
            let mut n = node("device.source", &[], &[f, f]);
            n.params.insert("output_pin_ids".into(), json!(["gyro_x", "left_trigger"]));
            n
        });
        let mul = s.insert_node(p, node("math.multiply", &[f, f], &[f]));
        wire(&mut s, pad, 0, mul, 0);
        let on_gyro = s.insert_node(p, node("logic.has_changed", &[SignalType::Any], &[f, f, f]));
        wire(&mut s, mul, 0, on_gyro, 0);
        let on_trigger = s.insert_node(p, node("logic.has_changed", &[SignalType::Any], &[f, f, f]));
        wire(&mut s, pad, 1, on_trigger, 0);
        s.get_node_mut(on_gyro).unwrap().params.insert("hysteresis_pct".into(), json!(0.25));
        refresh_motion_units(&mut s);

        let gyro = HysteresisField::of(s.get_node(on_gyro).unwrap());
        assert_eq!((gyro.suffix, gyro.scale * 0.25), ("°/s", 5.0), "0.25% of ±2000 °/s");
        let plain = HysteresisField::of(s.get_node(on_trigger).unwrap());
        assert_eq!((plain.suffix, plain.scale), ("%", 1.0));

        assert_eq!(MotionUnit::of(s.get_node(on_gyro).unwrap()), None, "not a curve");
        let (graph, _) = build_processing_graph(&s, Default::default());
        let snap = graph.nodes.iter().find(|n| n.node_uid == on_gyro.0).unwrap();
        assert_eq!(snap.params.get("hysteresis_pct").and_then(|v| v.as_f64()), Some(0.25));
    }

    /// A feedback loop ends the trace instead of hanging the frame.
    #[test]
    fn a_trace_survives_a_feedback_loop() {
        use crate::canvas::viewer::{refresh_motion_units, MotionUnit};
        let f = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let a = s.insert_node(p, node("math.add", &[f, f], &[f]));
        let b = s.insert_node(p, node("math.add", &[f, f], &[f]));
        wire(&mut s, a, 0, b, 0);
        wire(&mut s, a, 0, b, 1);
        wire(&mut s, b, 0, a, 0);
        wire(&mut s, b, 0, a, 1);
        let curve = s.insert_node(p, node("module.response_curve", &[f], &[f]));
        wire(&mut s, b, 0, curve, 0);
        refresh_motion_units(&mut s);
        assert_eq!(MotionUnit::of(s.get_node(curve).unwrap()), None);
    }

    /// A Knob on a Multiply's first pin doesn't hide the stick on its second, from
    /// RWS's flick detection or from the config overlay's passthrough.
    #[test]
    fn a_walk_to_the_source_gets_past_a_gain_on_the_first_pin() {
        let v = SignalType::Vec2;
        let f = SignalType::Float;
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, {
            let mut n = node("device.source", &[], &[f, v]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["left_trigger", "right_stick"]));
            n
        });
        let knob = s.insert_node(p, node("module.knob", &[], &[f]));
        let mul = s.insert_node(p, node("math.multiply", &[f, v], &[v]));
        wire(&mut s, knob, 0, mul, 0);
        wire(&mut s, pad, 1, mul, 1);
        let held = s.insert_node(p, node("module.sample_hold", &[v, f], &[v]));
        wire(&mut s, mul, 0, held, 0);
        wire(&mut s, pad, 0, held, 1);
        let rws = s.insert_node(p, node("processing.rws", &[v, v], &[v, v]));
        wire(&mut s, held, 0, rws, 1);

        assert_eq!(
            trace_rws_flick_source(&s, rws, None),
            Some(("gilrs:pad:0".to_string(), "right_stick".to_string())),
        );
        let pins = config_consumed_pins(&s, &[], rws.0).expect("the pins it consumes");
        assert!(pins.contains(&"right_stick".to_string()), "{pins:?}");
        assert!(!pins.contains(&"left_trigger".to_string()), "{pins:?}");
    }

    /// The Flick input finds the D-pad and a trackpad as a stick as it finds a stick,
    /// so RWS Aim can block them from their own mappings; a trigger isn't one.
    #[test]
    fn the_flick_input_finds_a_dpad_or_a_trackpad() {
        let v = SignalType::Vec2;
        let f = SignalType::Float;
        let p = egui::Pos2::ZERO;
        for (pin, ty, want) in [
            ("dpad", v, Some("dpad")),
            ("touch1_xy", v, Some("touch1_xy")),
            ("touch2_xy", v, Some("touch2_xy")),
            ("left_stick_x", f, Some("left_stick")),
            ("left_trigger", f, None),
        ] {
            let mut s: Snarl<NodeData> = Snarl::new();
            let pad = s.insert_node(p, {
                let mut n = node("device.source", &[], &[ty]);
                n.params.insert("device_id".into(), json!("sdl:pad:0"));
                n.params.insert("output_pin_ids".into(), json!([pin]));
                n
            });
            let rws = s.insert_node(p, node("processing.rws", &[v, v], &[v, v]));
            wire(&mut s, pad, 0, rws, 1);
            assert_eq!(
                trace_rws_flick_source(&s, rws, None),
                want.map(|w| ("sdl:pad:0".to_string(), w.to_string())),
                "{pin}",
            );
        }
        let pins = expand_pin_group("touch1_xy");
        assert_eq!(pins, ["touch1_xy", "touch1_x", "touch1_y", "touch1_active"], "the whole touch field");
    }

    /// Moving an AutoMap curve between a trigger and a stick changes which curve
    /// it draws as — never the curve itself.
    #[test]
    fn switching_an_automap_curves_signal_keeps_the_curve() {
        use crate::canvas::viewer::{curve_ui_module_id, twoway_vec_mode};
        for (module, float_as, vec_as) in [
            ("module.automap_response_curve", "module.response_curve", "module.vec_response_curve"),
            ("module.automap_twoway_response_curve", "module.twoway_response_curve", "module.twoway_response_curve"),
        ] {
            let mut n = node(module, &[SignalType::AutoMap], &[SignalType::AutoMap]);
            n.params.insert("points".into(), json!([[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]]));
            n.params.insert("absolute".into(), json!(false));
            n.params.insert("am_curve_pin".into(), json!("left_trigger"));
            let before = n.params.clone();
            assert_eq!(curve_ui_module_id(&n), float_as);
            assert!(!twoway_vec_mode(&n));

            n.params.insert("am_curve_pin".into(), json!("right_stick"));
            assert_eq!(curve_ui_module_id(&n), vec_as);
            assert!(twoway_vec_mode(&n));

            n.params.insert("am_curve_pin".into(), json!("left_trigger"));
            assert_eq!(n.params, before, "{module}: the curve is untouched by the round trip");
        }
    }

    /// Tuning an AutoMap curve from the config overlay lets exactly its picked
    /// signal (with the rest of its stick) through to the game, and nothing at
    /// all before a signal is picked.
    #[test]
    fn an_automap_curve_passes_its_picked_signal_through_the_config_overlay() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let dev = s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let curve = s.insert_node(p, node("module.automap_response_curve", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        wire(&mut s, dev, 0, curve, 0);

        assert_eq!(
            config_passthrough_pins_for(&s, &[], curve.0, None, None),
            Some(("gilrs:pad:0".to_string(), vec![CONFIG_BLOCK_ALL_PIN.to_string()])),
            "nothing picked, nothing passes",
        );

        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("right_trigger"));
        let (d, pins) = config_passthrough_pins_for(&s, &[], curve.0, None, None).expect("a passthrough");
        assert_eq!(d, "gilrs:pad:0");
        assert!(pins.contains(&"right_trigger".to_string()), "{pins:?}");
        assert!(!pins.contains(&"left_trigger".to_string()), "{pins:?}");

        s.get_node_mut(curve).unwrap().params.insert("am_curve_pin".into(), json!("left_stick_x"));
        let (_, pins) = config_passthrough_pins_for(&s, &[], curve.0, None, None).expect("a passthrough");
        for p in ["left_stick", "left_stick_x", "left_stick_y"] {
            assert!(pins.contains(&p.to_string()), "{p} in {pins:?}");
        }
    }

    /// A Combiner merging a MIDI port (port 0) and a pad (port 1): capture has to
    /// hear BOTH, and anything that reads one device — skin, touchpad, live level,
    /// pass-through — has to get the pad, not whatever happens to sit on port 0.
    #[test]
    fn a_combiner_resolves_to_all_its_ports_and_prefers_the_pad_alone() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let src = |s: &mut Snarl<NodeData>, dev: &str| s.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!(dev));
            n.params.insert("output_pin_ids".into(), json!(["automap_out"]));
            n
        });
        let midi = src(&mut s, "midi_in:0");
        let pad = src(&mut s, "gilrs:pad:0");
        let comb = s.insert_node(p, node(
            "module.automap_combiner",
            &[SignalType::AutoMap, SignalType::AutoMap],
            &[SignalType::AutoMap],
        ));
        wire(&mut s, midi, 0, comb, 0);
        wire(&mut s, pad, 0, comb, 1);
        let out = OutPinId { node: comb, output: 0 };

        let all = find_automap_device_ids_for_viewer(&s, out, None);
        assert_eq!(all, vec!["midi_in:0".to_string(), "gilrs:pad:0".to_string()]);
        assert_eq!(
            find_automap_device_id_for_viewer(&s, out, None).as_deref(),
            Some("gilrs:pad:0"),
            "the one-device answer is the pad, though MIDI sits on port 0"
        );
    }

    /// A JSM module inside a sub-patch, its bus taken out through an outlet — the
    /// shape anyone wraps a config in. What a consumer on the PARENT canvas
    /// resolves the sub-patch's output to has to be the JSM node's own collector
    /// key, or it reads the raw pad instead and every pin the config PRODUCES
    /// (`mouse_move` above all) is simply absent.
    #[test]
    fn a_jsm_bus_keeps_its_collector_identity_out_through_a_subpatch() {
        let p = egui::Pos2::ZERO;
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inlet = inner.insert_node(p, {
            let mut n = node("subpatch.inlet", &[], &[SignalType::AutoMap]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        let jsm = inner.insert_node(
            p,
            node("module.jsm", &[SignalType::AutoMap], &[SignalType::AutoMap]),
        );
        let outlet = inner.insert_node(p, {
            let mut n = node("subpatch.outlet", &[SignalType::AutoMap], &[]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        wire(&mut inner, inlet, 0, jsm, 0);
        wire(&mut inner, jsm, 0, outlet, 0);

        let mut parent: Snarl<NodeData> = Snarl::new();
        let dev = parent.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let sp = parent.insert_node(p, {
            let mut n = node("subpatch", &[SignalType::AutoMap], &[SignalType::AutoMap]);
            n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
                snarl: Box::new(inner),
                ..Default::default()
            }));
            n
        });
        wire(&mut parent, dev, 0, sp, 0);

        let resolved = find_automap_device_rec(
            &parent,
            OutPinId { node: sp, output: 0 },
            None,
        );
        let (id, pins, fallback) = resolved.expect("the sub-patch's bus resolves to something");
        assert!(
            id.starts_with("collector:"),
            "a consumer outside the sub-patch must read the JSM node's collector, got `{id}`"
        );
        assert_eq!(
            fallback.as_deref(),
            Some("gilrs:pad:0"),
            "with the real pad behind it for feedback routing"
        );
        assert!(
            pins.iter().any(|p| p == "mouse_move"),
            "and `mouse_move` among the pins it carries — the whole point of a gyro config"
        );

        // ...and it must be the SAME key a consumer INSIDE the sub-patch resolves,
        // or the two sides of the boundary read different collectors and only the
        // inner one finds anything. This is the comparison that matters: both
        // sides starting with "collector:" proves nothing on its own.
        let inner_snarl = &parent.get_node(sp).unwrap().subpatch.as_ref().unwrap().snarl;
        let jsm_inner = inner_snarl
            .nodes_ids_data()
            .find(|(_, n)| n.value.module_id == "module.jsm")
            .map(|(id, _)| id)
            .unwrap();
        let frame = AutomapParent { snarl: &parent, subpatch_id: sp, prev: None };
        let (inner_id, _, inner_fallback) = find_automap_device_rec(
            inner_snarl,
            OutPinId { node: jsm_inner, output: 0 },
            Some(&frame),
        )
        .expect("the same bus, seen from inside");
        assert_eq!(
            id, inner_id,
            "both sides of the sub-patch boundary must name the same collector"
        );
        assert_eq!(fallback, inner_fallback, "and the same pad behind it");
    }

    /// The real fault behind "the JSM module's output doesn't leave the
    /// sub-patch": one declared output pin, but the outlet inside still carrying
    /// `pin_index = 1` from a second port that had been deleted.
    ///
    /// Every consumer matches an outer pin to an outlet by that number, so pin 0
    /// found no outlet and the sub-patch's output was dead — while everything
    /// INSIDE it kept working, which is exactly how it presented. Nothing
    /// reported an error: the outer pins are rebuilt densely from the outlets, so
    /// each half was doing what it was told.
    #[test]
    fn a_subpatch_whose_outlet_kept_a_deleted_ports_number_is_repaired_on_load() {
        let p = egui::Pos2::ZERO;
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inlet = inner.insert_node(p, {
            let mut n = node("subpatch.inlet", &[], &[SignalType::AutoMap]);
            n.params.insert("pin_index".into(), json!(0));
            n
        });
        let jsm = inner.insert_node(
            p,
            node("module.jsm", &[SignalType::AutoMap], &[SignalType::AutoMap]),
        );
        let outlet = inner.insert_node(p, {
            let mut n = node("subpatch.outlet", &[SignalType::AutoMap], &[]);
            // The gap: one output pin exists, and it is index 0.
            n.params.insert("pin_index".into(), json!(1));
            n
        });
        wire(&mut inner, inlet, 0, jsm, 0);
        wire(&mut inner, jsm, 0, outlet, 0);

        let mut parent: Snarl<NodeData> = Snarl::new();
        let dev = parent.insert_node(p, {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!("gilrs:pad:0"));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        });
        let sp = parent.insert_node(p, {
            let mut n = node("subpatch", &[SignalType::AutoMap], &[SignalType::AutoMap]);
            n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
                snarl: Box::new(inner),
                ..Default::default()
            }));
            n
        });
        wire(&mut parent, dev, 0, sp, 0);

        let out0 = OutPinId { node: sp, output: 0 };
        assert!(
            find_automap_device_rec(&parent, out0, None).is_none(),
            "this is the broken state: output 0 resolves to nothing at all"
        );

        crate::canvas::migrate_loaded_snarl(&mut parent);

        let (id, _, _) = find_automap_device_rec(&parent, out0, None)
            .expect("after the repair the sub-patch's output resolves");
        assert!(id.starts_with("collector:"), "to the JSM module's bus, got `{id}`");
        let fixed = &parent.get_node(sp).unwrap().subpatch.as_ref().unwrap().snarl;
        assert_eq!(
            fixed.get_node(outlet).unwrap().params["pin_index"],
            json!(0),
            "the outlet is renumbered to its position"
        );

        // The same resolution HidHide keys on: it collects the physical pads
        // feeding a virtual sink, so while this returned nothing the pad was
        // never blacklisted and Steam went on seeing it. One fault, three
        // symptoms — dead mouse output, dead pad output, and no cloaking.
        assert_eq!(
            find_automap_device_id_for_viewer(&parent, out0, None).as_deref(),
            Some("gilrs:pad:0"),
            "the physical pad behind the sub-patch is findable again"
        );

        // Idempotent: a healthy sub-patch is left exactly as it was.
        crate::canvas::migrate_loaded_snarl(&mut parent);
        let fixed = &parent.get_node(sp).unwrap().subpatch.as_ref().unwrap().snarl;
        assert_eq!(fixed.get_node(outlet).unwrap().params["pin_index"], json!(0));
        assert_eq!(fixed.get_node(inlet).unwrap().params["pin_index"], json!(0));
    }

    /// A gyro curve's pass-through names the pad the gyro module reads, however
    /// many plain signal nodes sit between them. The walk used to stop at the
    /// curve's direct upstream (a Multiply, which names no device) and fall back
    /// to the tab's FIRST device — here a MIDI port — so tweaking the curve, or
    /// running an RWS sweep, passed the MIDI port's gyro and left the pad's
    /// blocked.
    #[test]
    fn a_gyro_curve_passes_the_pad_its_gyro_module_reads() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = |s: &mut Snarl<NodeData>, id: &str| {
            s.insert_node(p, {
                let mut n = node("device.source", &[], &[SignalType::AutoMap]);
                n.params.insert("device_id".into(), json!(id));
                n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
                n
            })
        };
        // The MIDI port is the tab's first device, and on the Combiner's port 0.
        let midi = source(&mut s, "midi_in:1");
        let pad = source(&mut s, "gilrs:pad:0");
        let comb = s.insert_node(p, node("module.automap_combiner",
            &[SignalType::AutoMap, SignalType::AutoMap], &[SignalType::AutoMap]));
        let gyro = s.insert_node(p, node("processing.gyro_3dof",
            &[SignalType::AutoMap], &[SignalType::Vec2]));
        let mul = s.insert_node(p, node("math.multiply",
            &[SignalType::Vec2, SignalType::Float], &[SignalType::Vec2]));
        let curve = s.insert_node(p, node("module.vec_response_curve",
            &[SignalType::Vec2], &[SignalType::Vec2]));
        let rws = s.insert_node(p, node("processing.rws",
            &[SignalType::Vec2, SignalType::Vec2], &[SignalType::Vec2, SignalType::Vec2]));
        wire(&mut s, midi, 0, comb, 0);
        wire(&mut s, pad, 0, comb, 1);
        wire(&mut s, comb, 0, gyro, 0);
        wire(&mut s, gyro, 0, mul, 0);
        wire(&mut s, mul, 0, curve, 0);
        wire(&mut s, curve, 0, rws, 0);

        for n in [curve, rws] {
            let (dev, pins) = config_passthrough_pins_for(&s, &[], n.0, None, None).expect("a passthrough");
            assert_eq!(dev, "gilrs:pad:0", "node {}", n.0);
            assert!(pins.contains(&"gyro_x".to_string()), "{pins:?}");
            assert_eq!(config_passthrough_device(&s, &[], n.0).as_deref(), Some("gilrs:pad:0"));
        }
    }

    /// The override a digital-only pad has no choice about must reach the engine
    /// from the pad's SLUG, not from a toggle that happens to have been drawn: the
    /// engine's source-side trigger stand-in reads the node's `digital_triggers`
    /// param, and a pad whose controls were never opened carries no such param.
    #[test]
    fn a_digital_only_pad_carries_the_trigger_override_it_cannot_turn_off() {
        let p = egui::Pos2::ZERO;
        let pad = |id: &str| {
            let mut n = node("device.source", &[], &[SignalType::AutoMap]);
            n.params.insert("device_id".into(), json!(id));
            n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
            n
        };
        for (id, want) in [
            ("btc:switch_pro:da2d160f0169", Some(true)),
            ("jc2:joycon2_r:001122334455", Some(true)),
            ("gilrs:xinput:0", None),
        ] {
            let mut s: Snarl<NodeData> = Snarl::new();
            s.insert_node(p, pad(id));
            let (graph, _) = build_processing_graph(&s, Default::default());
            let snap = graph.nodes.iter().find(|n| n.module_id == "device.source").expect("the pad");
            assert_eq!(
                snap.params.get("digital_triggers").and_then(|v| v.as_bool()),
                want,
                "{id}"
            );
        }
    }

    // ── Game rumble back through an AutoMap Selector ─────────────────────────

    /// A pad whose haptic input makes it a feedback target.
    fn rumble_pad(id: &str) -> NodeData {
        let mut n = node("device.source", &[SignalType::Float], &[SignalType::AutoMap]);
        n.params.insert("device_id".into(), json!(id));
        n.params.insert("output_pin_ids".into(), json!(["automap_pass"]));
        n.params.insert("input_pin_ids".into(), json!(["rumble_strong"]));
        n
    }

    fn virtual_pad(id: &str) -> NodeData {
        let mut n = node("device.sink", &[SignalType::AutoMap], &[]);
        n.params.insert("device_id".into(), json!(id));
        n
    }

    fn selector() -> NodeData {
        use SignalType::{AutoMap, Float};
        node("module.automap_selector", &[Float, AutoMap, AutoMap], &[AutoMap])
    }

    fn sub_patch(inner: Snarl<NodeData>, ins: &[SignalType]) -> NodeData {
        let mut n = node("subpatch", ins, &[SignalType::AutoMap]);
        n.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            ..Default::default()
        }));
        n
    }

    fn inlet(i: u64) -> NodeData {
        let mut n = node("subpatch.inlet", &[], &[SignalType::AutoMap]);
        n.params.insert("pin_index".into(), json!(i));
        n
    }

    fn outlet() -> NodeData {
        let mut n = node("subpatch.outlet", &[SignalType::AutoMap], &[]);
        n.params.insert("pin_index".into(), json!(0));
        n
    }

    /// A sub-patch with a Remapper between its inlet and its outlet.
    fn remap_subpatch() -> NodeData {
        let p = egui::Pos2::ZERO;
        let mut inner: Snarl<NodeData> = Snarl::new();
        let i = inner.insert_node(p, inlet(0));
        let remap = inner.insert_node(p, node("module.remapper", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        let o = inner.insert_node(p, outlet());
        wire(&mut inner, i, 0, remap, 0);
        wire(&mut inner, remap, 0, o, 0);
        sub_patch(inner, &[SignalType::AutoMap])
    }

    /// The virtual pads whose game feedback pad `dev` gets, each with the
    /// (Selector uid, port) choices it waits on.
    fn feedback_of(graph: &flexinput_engine::ProcessingGraph, dev: &str) -> Vec<(String, Vec<(usize, usize)>)> {
        graph.nodes.iter()
            .filter_map(|n| n.sink_target.as_ref())
            .find(|st| st.device_id == dev)
            .map(|st| st.feedback_sources.iter()
                .map(|f| (f.device_id.clone(), f.gates.iter().map(|g| (g.uid, g.index)).collect()))
                .collect())
            .unwrap_or_default()
    }

    const VIRT: &str = "virtual.x360.0";

    /// Straight from the pad, nothing in the way: one entry and no gate, as before.
    #[test]
    fn rumble_straight_back_to_the_pad_is_ungated() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, pad, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        assert_eq!(feedback_of(&graph, "gilrs:a:0"), vec![(VIRT.to_string(), vec![])]);
    }

    /// Two pads into a Selector, a virtual pad after it: each pad gets the game's
    /// rumble while the Selector passes it on. Neither got any: the Selector's
    /// output resolved to a bus with no pad behind it.
    #[test]
    fn rumble_through_a_selector_goes_back_to_the_pad_it_passes_on() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let a = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let b = s.insert_node(p, rumble_pad("gilrs:b:0"));
        let sel = s.insert_node(p, selector());
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, a, 0, sel, 1);
        wire(&mut s, b, 0, sel, 2);
        wire(&mut s, sel, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        assert_eq!(feedback_of(&graph, "gilrs:a:0"), vec![(VIRT.to_string(), vec![(sel.0, 0)])]);
        assert_eq!(feedback_of(&graph, "gilrs:b:0"), vec![(VIRT.to_string(), vec![(sel.0, 1)])]);
    }

    /// Easy mode's switch: one pad into two sub-patches, both into a Selector, the
    /// virtual pad after it. The pad gets the rumble whichever one is selected,
    /// from behind the Remapper in each.
    #[test]
    fn rumble_through_sub_patches_into_a_selector_reaches_the_pad_either_way() {
        let p = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let one = s.insert_node(p, remap_subpatch());
        let two = s.insert_node(p, remap_subpatch());
        let sel = s.insert_node(p, selector());
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, pad, 0, one, 0);
        wire(&mut s, pad, 0, two, 0);
        wire(&mut s, one, 0, sel, 1);
        wire(&mut s, two, 0, sel, 2);
        wire(&mut s, sel, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        assert_eq!(
            feedback_of(&graph, "gilrs:a:0"),
            vec![(VIRT.to_string(), vec![(sel.0, 0)]), (VIRT.to_string(), vec![(sel.0, 1)])]
        );
    }

    /// A Selector inside a sub-patch, behind a Remapper on the parent canvas: the
    /// walk goes up the Remapper, into the sub-patch, and the gate names the
    /// Selector by its namespaced uid - the one the engine keeps its choice under,
    /// and the one its bus key carries.
    #[test]
    fn a_selector_in_a_sub_patch_is_named_as_the_engine_knows_it() {
        let p = egui::Pos2::ZERO;
        let mut inner: Snarl<NodeData> = Snarl::new();
        let in0 = inner.insert_node(p, inlet(0));
        let in1 = inner.insert_node(p, inlet(1));
        let sel = inner.insert_node(p, selector());
        let o = inner.insert_node(p, outlet());
        wire(&mut inner, in0, 0, sel, 1);
        wire(&mut inner, in1, 0, sel, 2);
        wire(&mut inner, sel, 0, o, 0);

        let mut s: Snarl<NodeData> = Snarl::new();
        let a = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let b = s.insert_node(p, rumble_pad("gilrs:b:0"));
        let sp = s.insert_node(p, sub_patch(inner, &[SignalType::AutoMap, SignalType::AutoMap]));
        let remap = s.insert_node(p, node("module.remapper", &[SignalType::AutoMap], &[SignalType::AutoMap]));
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, a, 0, sp, 0);
        wire(&mut s, b, 0, sp, 1);
        wire(&mut s, sp, 0, remap, 0);
        wire(&mut s, remap, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        let ns = flexinput_engine::namespaced_uid(sp.0, sel.0);
        assert_eq!(feedback_of(&graph, "gilrs:a:0"), vec![(VIRT.to_string(), vec![(ns, 0)])]);
        assert_eq!(feedback_of(&graph, "gilrs:b:0"), vec![(VIRT.to_string(), vec![(ns, 1)])]);
        let frame = AutomapParent { snarl: &s, subpatch_id: sp, prev: None };
        let inner = &s.get_node(sp).unwrap().subpatch.as_ref().unwrap().snarl;
        let (key, _, _) = find_automap_device_rec(inner, OutPinId { node: sel, output: 0 }, Some(&frame)).unwrap();
        assert_eq!(key, format!("forksel:{ns}:0"));
    }

    /// A Feedback Control's stamps - the pad its inlets drive, the virtual pad its
    /// outlets tap, and the pin lists they're wired against - are the same one
    /// sub-patch deep as at the top level. The engine reads the device ids directly
    /// (not a namespaced uid), so a module inside a sub-patch reaches both pads
    /// through the boundary; that's what lets a patch tap a game's haptics, reshape
    /// them and hand them back from inside a sub-patch, where device pins aren't
    /// reachable at all.
    #[test]
    fn a_feedback_control_knows_both_pads_at_either_depth() {
        use flexinput_core::automap::{FEEDBACK_INLET_PINS, FEEDBACK_OUTLET_PINS};
        let fb_ins: Vec<SignalType> = std::iter::once(SignalType::AutoMap)
            .chain(std::iter::repeat(SignalType::Float).take(FEEDBACK_INLET_PINS.len()))
            .collect();
        let fb_outs: Vec<SignalType> = std::iter::once(SignalType::AutoMap)
            .chain(std::iter::repeat(SignalType::Float).take(FEEDBACK_OUTLET_PINS.len()))
            .collect();
        let fb = || node("module.feedback_control", &fb_ins, &fb_outs);
        let outlet_ids: Vec<serde_json::Value> = FEEDBACK_OUTLET_PINS.iter()
            .map(|p| serde_json::Value::String(p.id.to_string())).collect();
        let inlet_ids: Vec<serde_json::Value> = FEEDBACK_INLET_PINS.iter()
            .map(|p| serde_json::Value::String(p.id.to_string())).collect();

        let check = |snap: &flexinput_engine::NodeSnap, at: &str| {
            assert_eq!(snap.params.get("_fb_source_dev").and_then(|v| v.as_str()),
                Some("gilrs:a:0"), "{at}: the pad its inlets drive");
            assert_eq!(snap.params.get("_fb_dest_dev").and_then(|v| v.as_str()),
                Some(VIRT), "{at}: the virtual pad its outlets tap");
            assert_eq!(snap.params.get("_fb_outlet_ids").and_then(|v| v.as_array()),
                Some(&outlet_ids), "{at}: every feedback pin a virtual pad publishes");
            assert_eq!(snap.params.get("_fb_inlet_ids").and_then(|v| v.as_array()),
                Some(&inlet_ids), "{at}: every pin it can drive, the wide-scale pitch handover included");
        };
        fn find_fb(nodes: &[flexinput_engine::NodeSnap]) -> Option<&flexinput_engine::NodeSnap> {
            nodes.iter().find(|n| n.module_id == "module.feedback_control")
        }

        let p = egui::Pos2::ZERO;

        // Top level: pad -> Feedback Control -> virtual pad.
        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let control = s.insert_node(p, fb());
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, pad, 0, control, 0);
        wire(&mut s, control, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        check(find_fb(&graph.nodes).expect("the Feedback Control node"), "top level");

        // The same three hops, the module one sub-patch deep.
        let mut inner: Snarl<NodeData> = Snarl::new();
        let i = inner.insert_node(p, inlet(0));
        let c = inner.insert_node(p, fb());
        let o = inner.insert_node(p, outlet());
        wire(&mut inner, i, 0, c, 0);
        wire(&mut inner, c, 0, o, 0);

        let mut s: Snarl<NodeData> = Snarl::new();
        let pad = s.insert_node(p, rumble_pad("gilrs:a:0"));
        let sp = s.insert_node(p, sub_patch(inner, &[SignalType::AutoMap]));
        let virt = s.insert_node(p, virtual_pad(VIRT));
        wire(&mut s, pad, 0, sp, 0);
        wire(&mut s, sp, 0, virt, 0);
        let (graph, _) = build_processing_graph(&s, Default::default());
        let nested = graph.nodes.iter().find(|n| n.module_id == "subpatch")
            .and_then(|n| n.inline_subgraph.as_ref())
            .expect("the inline sub-patch");
        check(find_fb(&nested.graph.nodes).expect("the same node, nested"), "sub-patch");
    }
}
