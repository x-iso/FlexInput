use std::collections::HashMap;
use serde_json::Value;

/// Topologically-sorted, egui-free snapshot of the signal graph.
/// Rebuilt by the UI thread every frame so the processing thread always has current params.
#[derive(Clone, Default)]
pub struct ProcessingGraph {
    pub nodes: Vec<NodeSnap>,
    /// The patch's layers, its sub-patches' among them: the settings each one
    /// changes while it is on (see `crate::layers`). Top level only.
    pub layers: Vec<LayerSnap>,
    /// What a tick needs of `nodes` that doesn't change while this snapshot lives,
    /// worked out on first use. `nodes` must not change after a tick has seen it.
    pub(crate) device_params: std::sync::OnceLock<crate::eval::DeviceParams>,
}

/// By content: the caches are worked out from it.
impl PartialEq for ProcessingGraph {
    fn eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes && self.layers == other.layers
    }
}

/// A layer as the engine runs it: the settings it puts in place while it is on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerSnap {
    /// What its pins carry (`flexinput_core::layers`).
    pub id: String,
    pub overrides: Vec<LayerOverride>,
    /// Modulation mode: each numeric override is a *shift* to add to the value
    /// beneath it, not a value to replace it with (`crate::layers::apply`).
    pub modulation: bool,
}

/// One setting a layer changes: param `key` of the node `path` leads to - a
/// top-level node's uid, then a uid inside each sub-patch on the way down.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerOverride {
    pub path: Vec<usize>,
    pub key: String,
    /// The absolute value, or - in modulation mode - the shift added to what is
    /// beneath.
    pub value: Value,
    /// The param's own value when the layer was recorded: the base a modulation
    /// shift adds to when the graph's node omits the param (a node keeps no
    /// param at its module's default, and a shift has to start somewhere).
    pub base: Option<Value>,
}

impl ProcessingGraph {
    pub fn new(nodes: Vec<NodeSnap>) -> Self {
        Self { nodes, ..Self::default() }
    }
}

/// Inner graph for a sub-patch node, produced by recursively building the inner snarl.
#[derive(Clone, Default, PartialEq)]
pub struct InlineSubgraph {
    pub graph: ProcessingGraph,
    /// For each outer output pin k: (inner flat node index, output pin 0) of the outlet node.
    pub outlet_locs: Vec<Option<(usize, usize)>>,
}

/// A virtual feedback source feeding a physical device's haptic inputs, plus the
/// per-device rumble shaping configured on that virtual device's sink node. The
/// shaping applies ONLY to AutoMap feedback (game/app rumble forwarded back to a
/// physical pad) — the user's own direct rumble wiring is never reshaped.
#[derive(Clone, PartialEq)]
pub struct FeedbackSource {
    /// The virtual device id whose output (rumble/lightbar) flows back.
    pub device_id: String,
    /// HD voice-coil amplitude floor: the min output for any non-zero feedback
    /// (lifts faint game rumble to a perceptible level). 0 = no floor.
    pub rumble_floor: f32,
    /// HD voice-coil amplitude ceiling: output is remapped into floor..max.
    pub rumble_max: f32,
    /// Low-end boost exponent for the floor..max remap (`v^exp`); <1 boosts.
    pub rumble_exp: f32,
    /// The AutoMap Selector / Fork choices between this pad and the virtual one.
    /// The feedback flows back only while every one of them holds, so a Selector
    /// switching between pads (or between sub-patches) rumbles only the one it
    /// passes on. Empty when no Selector or Fork is in the way.
    pub gates: Vec<FeedbackGate>,
}

/// One AutoMap Selector / Fork choice a [`FeedbackSource`] depends on: node `uid`
/// (its effective uid, namespaced inside a sub-patch) has `index` selected - the
/// input port a Selector passes on, the output a Fork sends to. Read from
/// `NodeState::automap_select`.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedbackGate {
    pub uid: usize,
    pub index: usize,
}

/// Routing metadata for device.sink nodes: how to dispatch computed signals to a device.
#[derive(Clone, Default)]
pub struct SinkTarget {
    /// The virtual or physical device_id this sink drives.
    pub device_id: String,
    /// For each input slot: the destination pin_id on the device.
    pub pin_ids: Vec<String>,
    /// For each input slot: ALL upstream sources (multi-source; combined additively).
    pub multi_sources: Vec<Vec<(usize, usize)>>,
    /// If an AutoMap pin is wired: (source_device_id, source_output_pin_ids).
    /// source_device_id may be "collector:{uid}" for AutoMap Collector nodes.
    pub automap_source: Option<(String, Vec<String>)>,
    /// When automap_source is a collector, this holds the upstream real device ID
    /// used as fallback for pins the collector does not override.
    pub automap_fallback_dev: Option<String>,
    /// Virtual sink devices that auto-map FROM this physical device, used to pull
    /// feedback signals (rumble, lightbar) backward along the AutoMap wire.
    /// When this device is itself a sink (has haptic inputs), the engine looks up
    /// matching feedback signals (per FEEDBACK_PAIRS) from these virtual devices.
    /// Each carries the source's per-device rumble shaping (floor/max/exp).
    pub feedback_sources: Vec<FeedbackSource>,
    /// True for device.source nodes whose feedback-input wires loop back to
    /// their own source-half (directly or through Splitter/Math chain). Eval
    /// defers the multi_sources read to a post-pass so the chain has produced
    /// values by the time we read them.
    pub is_self_sink: bool,
    /// When true, the AutoMap digital→analog trigger bridge is allowed for this
    /// sink: a pressed `btn_lt_dig`/`btn_rt_dig` may drive the virtual analog
    /// `left_trigger`/`right_trigger` as a lowest-priority fallback. Set from the
    /// upstream physical source's `digital_triggers` opt-in (always on for
    /// digital-only pads like Switch Pro). Default false.
    pub digital_trigger_bridge: bool,
    /// What a tick needs of the lists above, worked out on first use. They must
    /// not change after a tick has seen them.
    pub compiled: std::sync::OnceLock<CompiledSink>,
}

/// One source pin AutoMap feeds to one pin of a sink.
#[derive(Clone)]
pub(crate) struct AutomapPair {
    pub src: String,
    pub dst: String,
    /// Their fixed slots, where they have one (see `automap::known_pins`).
    pub src_ix: Option<usize>,
    pub dst_ix: Option<usize>,
    /// A direct wire drives `dst`, and beats AutoMap.
    pub wired: bool,
    /// `btn_lt_dig`→`left_trigger` or its twin: a lowest-priority fallback.
    pub digital_trigger_bridge: bool,
    /// A second trackpad's click onto a pad with one touchpad button
    /// (`automap::TOUCHPAD_CLICK_BRIDGE`): it JOINS whatever already drives the
    /// destination rather than losing to it, because the pad has no other pin
    /// for that click.
    pub touchpad_click_bridge: bool,
}

/// A sink's AutoMap pairing and wiring, from [`SinkTarget::compiled`].
#[derive(Clone)]
pub struct CompiledSink {
    pub(crate) pairs: Vec<AutomapPair>,
    /// Pins with at least one actual direct wire.
    pub(crate) directly_wired: std::collections::HashSet<String>,
}

/// By content: the cache is worked out from it.
impl PartialEq for SinkTarget {
    fn eq(&self, other: &Self) -> bool {
        self.device_id == other.device_id
            && self.pin_ids == other.pin_ids
            && self.multi_sources == other.multi_sources
            && self.automap_source == other.automap_source
            && self.automap_fallback_dev == other.automap_fallback_dev
            && self.feedback_sources == other.feedback_sources
            && self.is_self_sink == other.is_self_sink
            && self.digital_trigger_bridge == other.digital_trigger_bridge
    }
}

impl SinkTarget {
    pub(crate) fn compiled(&self) -> &CompiledSink {
        self.compiled.get_or_init(|| {
            use flexinput_core::automap::{known_index, resolve_mapping};
            let directly_wired: std::collections::HashSet<String> = self.pin_ids.iter().enumerate()
                .filter(|(i, pid)| !pid.is_empty() && self.multi_sources.get(*i).is_some_and(|s| !s.is_empty()))
                .map(|(_, pid)| pid.clone())
                .collect();
            let pairs = match &self.automap_source {
                None => Vec::new(),
                Some((_, src_pins)) => {
                    let dst_ids: Vec<&str> = self.pin_ids.iter()
                        .filter(|pid| !pid.is_empty())
                        .map(|pid| pid.as_str())
                        .collect();
                    let src_ids: Vec<&str> = src_pins.iter()
                        .filter(|p| !p.is_empty() && p.as_str() != "automap_out")
                        .map(|p| p.as_str())
                        .collect();
                    resolve_mapping(&src_ids, &dst_ids).into_iter().map(|(s, d)| AutomapPair {
                        src_ix: known_index(s),
                        dst_ix: known_index(d),
                        wired: directly_wired.contains(d),
                        digital_trigger_bridge: matches!((s, d),
                            ("btn_lt_dig", "left_trigger") | ("btn_rt_dig", "right_trigger")),
                        touchpad_click_bridge:
                            flexinput_core::automap::TOUCHPAD_CLICK_BRIDGE.contains(&(s, d)),
                        src: s.to_string(),
                        dst: d.to_string(),
                    }).collect()
                }
            };
            CompiledSink { pairs, directly_wired }
        })
    }
}

#[derive(Clone, PartialEq)]
pub struct NodeSnap {
    /// egui_snarl::NodeId.0 — key into shared state maps.
    pub node_uid: usize,
    pub module_id: String,
    pub params: HashMap<String, Value>,
    pub n_outputs: usize,
    /// For each input pin: (index into `nodes` vec of source node, which output pin).
    /// Empty for device.sink nodes (they use sink_target.multi_sources instead).
    pub input_sources: Vec<Option<(usize, usize)>>,
    /// device.source: device_id and ordered output pin IDs.
    pub device_id: Option<String>,
    pub output_pin_ids: Vec<String>,
    /// Counter reset: if Some, the processing thread overwrites its aux_f32 state.
    pub aux_f32_override: Option<Vec<f32>>,
    /// Populated only for device.sink nodes; None for all others.
    pub sink_target: Option<SinkTarget>,
    /// Populated for subpatch nodes; contains the recursively-built inner graph.
    pub inline_subgraph: Option<Box<InlineSubgraph>>,
}
