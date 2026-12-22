//! What one pad's inputs are wired to RIGHT NOW, worked out from the built graph.
//!
//! The canvas already shows the wiring where the wiring lives: a mapping card, on
//! the patch, with its `in` row and its `out` row. What nothing shows is the
//! answer to the question you ask while holding a pad: *"this button - where does
//! it go now?"* - now meaning with the layers that are on, the JSM tab that is
//! selected, and the pass-through a card suppressed already applied. That answer
//! exists only as an outcome inside the processing thread, so it has to be
//! re-derived here to be drawn.
//!
//! ⭐ Which is why this reads the graph the app already built, with the layers
//! written over it by the engine's own blend ([`flexinput_engine::layer_applied_graph`])
//! rather than inventing a second interpretation of what a layer does. A visualiser
//! that guessed would show a mapping the pad is not using, which is worse than no
//! visualiser at all: it would be believed.
//!
//! The topology is deliberately structural - pin ids, card identity, which layer
//! put a card here - and says nothing about fonts, glyphs or colours. Those belong
//! to the panel that draws it ([`crate::mapping_overlay`]), and keeping them out
//! keeps this testable without an adapter or a window.

use std::collections::HashMap;

use flexinput_engine::{NodeSnap, ProcessingGraph};

/// What kind of destination a card's `out` pin is, which is all the panel needs
/// to pick a glyph and a wording for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestKind {
    /// Another gamepad pin on the bus - the common case, and the one a game sees.
    Pad,
    /// A MIDI destination (`midi::parse_pin`).
    Midi,
    /// A layer switch (`layer:<id>` + an action suffix): the input turns a layer
    /// on, off or toggles it, which is what makes the rest of this answer change.
    Layer,
    /// A macro port, a Virtual Menu target or a flick pin.
    Macro,
    /// A mouse move or scroll notch, which the engine banks rather than levels.
    Mouse,
    /// Anything this module does not have a name for. Drawn, but plainly odd.
    Other,
}

/// One destination of a card. `id` is the raw pin name; the panel words it.
#[derive(Clone, Debug, PartialEq)]
pub struct Dest {
    pub kind: DestKind,
    pub id: String,
}

/// Classify a card's `out` pin name. Every test here is a core parser rather
/// than a prefix guess, so a new namespace cannot quietly land in `Pad`.
pub fn dest_kind(id: &str) -> DestKind {
    use flexinput_core as core;
    if core::layers::parse_layer_pin(id).is_some() {
        DestKind::Layer
    } else if core::midi::parse_pin(id).is_some() {
        DestKind::Midi
    } else if core::macros::parse_macro_pin(id).is_some()
        || core::menu::parse_target_pin(id).is_some()
        || core::flick::is_flick_pin(id)
    {
        DestKind::Macro
    } else if flexinput_engine::is_displacement_pin(id) || flexinput_engine::is_click_pin(id) {
        DestKind::Mouse
    } else if id.starts_with("key_") {
        // Keyboard keys: the modifier names sit in ALL_PINS; letters, digits
        // and punctuation are sink-side only (the KB/M device's pin list).
        // They ride the chip as their own keycap glyph (the icon table has
        // them), not as raw text.
        DestKind::Pad
    } else if core::automap::ALL_PINS.iter().any(|p| p.id == id) {
        DestKind::Pad
    } else {
        DestKind::Other
    }
}

/// One mapping card, from the point of view of "who does this belong to".
#[derive(Clone, Debug)]
pub struct Card {
    /// The evaluator's uid of the module the card lives on - namespaced through every
    /// enclosing sub-patch, so the panel can name the module and a click could jump
    /// to it.
    /// The preview is click-through and the chip names its card by content, so the
    /// jump is not wired; the field is the address it would need.
    #[allow(dead_code)]
    pub node: usize,
    /// The chain of `node_uid`s from the top canvas down to that module, which is the
    /// same shape as a layer override's `path`. A card buried in a sub-patch is only
    /// findable from the outside by that chain, so the chip spells it.
    #[allow(dead_code)]
    pub path: Vec<usize>,
    /// Which card list it came from (`mappings`, `zone_maps`, `lean_left`,
    /// `lean_right`): a touch zone's card and a Remapper's are different things
    /// even when they share the shape.
    #[allow(dead_code)]
    pub list: &'static str,
    /// Its index in that list, for a stable ordering within a module.
    #[allow(dead_code)]
    pub index: usize,
    /// The card's own id (`CARD_ID`, 8 hex): what a layer names it by.
    /// Read by nothing here: the preview is click-through, so the provenance a hover
    /// would give has nowhere to go, and the chip already says which layer owns the
    /// card. Kept because it is the key a layer cites a card by - the one fact that
    /// ties this answer back to the layer's own list.
    #[allow(dead_code)]
    pub cid: Option<String>,
    /// The chord that fires it. More than one entry means every one has to be
    /// held - and every one of them that belongs to this pad gets a line here.
    pub ins: Vec<String>,
    /// The header glyphs to draw for the chord, parallel to `ins` where it has
    /// an opinion: a JSM's `Lup` reads the bus's single `left_stick` pin, and
    /// this names the `left_stick_up` glyph that shows which direction of the
    /// stick the mapping is. Empty = draw `ins` (every card list's own cards).
    pub src: Vec<String>,
    pub outs: Vec<Dest>,
    /// The layer whose copy of the list this card came from, by layer id. `None`
    /// = the patch's own card. This is what lets the panel say "that mapping is
    /// there because the layer is on", which is the part a card view can't show.
    pub layer: Option<String>,
    /// A Splitter card: the index of the splitter's named output this pin exits
    /// on - the chain walk follows that one wire, not every output (the splitter
    /// is a de-mux; the other outputs carry other pins).
    #[allow(dead_code)]
    pub spout: Option<usize>,
}

/// Where the pad's bus finally lands: a `device.sink`, and the pins it takes by
/// plain name-match (the "default gamepad mapping" the panel compares against).
#[derive(Clone, Debug)]
pub struct Sink {
    /// Which virtual device the bus lands on. The preview says what an input
    /// produces, not which sink carries it, so nothing draws this yet.
    #[allow(dead_code)]
    pub device_id: String,
    /// `(source pin, destination pin)` for the identity pass-through, from
    /// [`flexinput_core::automap::resolve_mapping`].
    pub pairs: Vec<(String, String)>,
}

/// One input pin of the pad, and everything wired off it.
#[derive(Clone, Debug)]
pub struct Route {
    pub pin: String,
    /// Where this pin goes when nothing touches it: the same name on a sink that
    /// takes it. `None` = the pin reaches no sink by name at all, which is usual
    /// for a pad whose bus is only ever read by modules.
    /// The preview draws only what is wired off a pin, so the pass-through
    /// default is computed (it drives `is_remapped`) and not shown.
    #[allow(dead_code)]
    pub default: Option<String>,
    /// Indices into [`PadMap::cards`] of the cards this pin is part of the chord
    /// of.
    pub cards: Vec<usize>,
}

/// The whole answer for one pad: its pins, where they land, and what is wired off
/// each of them.
#[derive(Clone, Debug)]
pub struct PadMap {
    /// The device id this map was worked out for. The overlay picks the pad
    /// before calling, so it never reads the answer back.
    #[allow(dead_code)]
    pub dev: String,
    /// The pad's own published pins, in the order the source publishes them:
    /// the order the panel lists rows in.
    /// `routes` is `pins` mapped, so the preview walks that instead.
    #[allow(dead_code)]
    pub pins: Vec<String>,
    /// Read by nothing in the preview (the chips come from `routes`); it is the
    /// "where the bus lands" half of the answer, for a view that wants it.
    #[allow(dead_code)]
    pub sinks: Vec<Sink>,
    pub cards: Vec<Card>,
    /// One entry per pin in `pins`, in the same order.
    pub routes: Vec<Route>,
}

impl PadMap {
    /// Whether a card is firing on the current input state: every pin of its
    /// chord held. `on` answers "is this bus pin active right now" - the panel
    /// feeds it from the live signals, so the diagram lights up as you press.
    /// The preview lights a chip from the pin being pressed (which is what a
    /// hand on a chord shows), so this chord-true test is used by the tests
    /// that check the topology, not by the drawing.
    #[allow(dead_code)]
    pub fn fires(&self, card: &Card, on: &dyn Fn(&str) -> bool) -> bool {
        !card.ins.is_empty() && card.ins.iter().all(|p| on(p))
    }

    /// The route for a pin, if this pad publishes it.
    #[allow(dead_code)]
    pub fn route(&self, pin: &str) -> Option<&Route> {
        self.routes.iter().find(|r| r.pin == pin)
    }

    /// Whether a pin's wiring is anything other than the plain pass-through -
    /// what the panel draws by default, with the untouched pins folded away.
    /// The preview's rule is the direct one (a pin is remapped when a card
    /// names it), which is `!route.cards.is_empty()`; this is the fuller test
    /// a list view uses to fold the untouched pins away.
    #[allow(dead_code)]
    pub fn is_remapped(&self, pin: &str) -> bool {
        self.route(pin).is_some_and(|r| {
            !r.cards.is_empty()
                || (r.default.is_none() && self.sinks.iter().any(|s| s.pairs.iter().any(|(_, d)| d == pin)))
        })
    }
}

/// One module the graph runs, at any depth.
pub struct Seen<'a> {
    pub node: &'a NodeSnap,
    /// The uid the evaluator keys this module's state by: its own uid on the top
    /// canvas, namespaced through every enclosing sub-patch below it.
    pub uid: usize,
    /// The chain of raw `node_uid`s from the top canvas down to it - exactly what a
    /// layer override's `path` spells.
    pub path: Vec<usize>,
}

/// Every module in the graph, top canvas first, descending into sub-patches.
///
/// ⭐ The walk has to be recursive because the BUILDER is: it stamps
/// `_automap_device_id` on the injector modules inside a sub-patch too (its AutoMap
/// trace pops back out through the inlets to the real source), and the evaluator runs
/// those cards. A visualiser that read only the top canvas would tell a person whose
/// patch maps everything inside sub-patches that nothing is remapped - which is worse
/// than showing nothing, because it is believed.
///
/// `uid` follows the evaluator's own convention (`namespaced_uid` over each enclosing
/// sub-patch, as `request_gyro_reset` does), so it identifies the same state the tick
/// runs - and `path` is what a layer override names, so the two can be tied together.
pub fn walk(graph: &ProcessingGraph) -> Vec<Seen<'_>> {
    let mut out = Vec::new();
    walk_into(&graph.nodes, 0, true, &mut Vec::new(), &mut out);
    out
}

fn walk_into<'a>(
    nodes: &'a [NodeSnap],
    parent_ns: usize,
    top: bool,
    path: &mut Vec<usize>,
    out: &mut Vec<Seen<'a>>,
) {
    for n in nodes {
        path.push(n.node_uid);
        let uid = if top { n.node_uid } else { flexinput_engine::namespaced_uid(parent_ns, n.node_uid) };
        out.push(Seen { node: n, uid, path: path.clone() });
        if let Some(sg) = &n.inline_subgraph {
            walk_into(&sg.graph.nodes, uid, false, path, out);
        }
        path.pop();
    }
}

/// Work the answer out for `dev`.
///
/// `live` is the built graph with the active layers already written over it
/// ([`flexinput_engine::layer_applied_graph`]), `patch` the same graph without
/// them - only needed to say which layer a card came from - and `active` the
/// layers that are on, oldest first with their levels, exactly as
/// [`flexinput_engine::active_layer_levels`] hands them out.
///
/// `None` when the pad has no `device.source` in this graph (a different tab is
/// shown, or the pad is wired only through a sub-patch).
///
/// The whole graph is read, sub-patches included: the builder stamps the device id on
/// the injector modules INSIDE a sub-patch and the evaluator runs their cards, so a
/// patch that maps everything inside one has its wiring read the same way the tick
/// runs it.
/// A parent frame for tracing a pin's bus up through a sub-patch inlet:
/// the enclosing snarl and the index of the sub-patch node inside it.
struct Up<'a, 'b> {
    nodes: &'a [NodeSnap],
    idx: usize,
    prev: Option<&'b Up<'a, 'b>>,
}

/// Does the wire at node index `si` (whichever output) come, through the
/// chain of inputs (popping back out of the canvas at a sub-patch inlet),
/// from a `device.source` for `dev`? The output number does not change the
/// answer - only the node chain to a source does.
fn feeds_dev(nodes: &[NodeSnap], up: Option<&Up>, mut si: usize, dev: &str) -> bool {
    let mut nodes = nodes;
    let mut up = up;
    for _ in 0..32 {
        let Some(src) = nodes.get(si) else { return false };
        match src.module_id.as_str() {
            "device.source" => return src.device_id.as_deref() == Some(dev),
            "subpatch.inlet" => {
                let p = src.params.get("pin_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let Some(u) = up else { return false };
                let Some(node) = u.nodes.get(u.idx) else { return false };
                let Some(pi) = node.input_sources.get(p).and_then(|x| x.as_ref()).map(|(pi, _)| *pi) else {
                    return false
                };
                nodes = u.nodes;
                up = u.prev;
                si = pi;
            }
            _ => {
                let Some(pi) = src.input_sources.first().and_then(|x| x.as_ref()).map(|(pi, _)| *pi) else {
                    return false
                };
                si = pi;
            }
        }
    }
    false
}

/// The pad a shaper node must serve, and what names a card's layer: carried
/// down the recursion beside the walk.
struct ShapeCtx<'a> {
    dev: &'a str,
    pins: &'a [String],
    owned_by: &'a std::collections::HashMap<(usize, String), String>,
}

/// Per-pin shapers the card lists never mention: an AutoMap Response Curve
/// with `am_curve_pin` re-shapes one named pin of the bus, and an RWS with
/// `flick_stick` turns one named stick into the mouse - its "stick→gyro"
/// header switch turns the same stick into the pad's gyro, injected onto the
/// Map bus's gyro axes. These ARE mappings of that pin, and the only record
/// is the module's own param, so the chip has to come from the module -
/// walking its outputs to the sinks behind it.
fn shapers_into<'a>(
    nodes: &'a [NodeSnap],
    parent_ns: usize,
    up: Option<&Up<'a, '_>>,
    path: &mut Vec<usize>,
    ctx: &ShapeCtx<'a>,
    out: &mut Vec<Card>,
) {
    for (i, n) in nodes.iter().enumerate() {
        path.push(n.node_uid);
        let uid = if path.len() == 1 {
            n.node_uid
        } else {
            flexinput_engine::namespaced_uid(parent_ns, n.node_uid)
        };
        let shapers: Vec<(&'static str, String)> = match n.module_id.as_str() {
            "module.automap_response_curve" => n
                .params
                .get("am_curve_pin")
                .and_then(|v| v.as_str())
                .map(|p| vec![("am_curve_pin", p.to_string())])
                .unwrap_or_default(),
            "processing.rws" => {
                let mut v: Vec<(&'static str, String)> = Vec::new();
                if let Some(p) = n.params.get("flick_stick").and_then(|v| v.as_str()) {
                    v.push(("flick_stick", p.to_string()));
                }
                // stick→gyro: the aim stick's rotation rides the gyro axes -
                // the same stick the flick runs on (the engine's own answer,
                // default the right stick).
                if n.params.get("stick_gyro").and_then(|v| v.as_bool()).unwrap_or(false) {
                    v.push(("stick_gyro", flexinput_engine::eval::rws_flick_stick(&n.params).to_string()));
                }
                v
            }
            _ => Vec::new(),
        };
        for (list, pin) in shapers {
            if ctx.pins.iter().any(|p| p == &pin)
                && n
                    .input_sources
                    .iter()
                    .flatten()
                    .any(|&(si, _)| feeds_dev(nodes, up, si, ctx.dev))
            {
                out.push(Card {
                    node: uid,
                    path: path.clone(),
                    list,
                    index: 0,
                    cid: None,
                    ins: vec![pin],
                    src: vec![],
                    outs: vec![],
                    layer: None,
                    spout: None,
                });
            }
        }
        // An Area Mapper's zone cards (touchpad to stick, zone to button) are
        // mappings of the zone's input pin. The builder stamps no device id on
        // the module, so its claim on this pad is traced up the wires, the way
        // the RWS and the named curves' is.
        if n.module_id == "module.area_mapper"
            && n.input_sources.iter().flatten().any(|&(si, _)| feeds_dev(nodes, up, si, ctx.dev))
        {
            if let Some(arr) = n.params.get("zone_maps").and_then(|v| v.as_array()) {
                for (index, m) in arr.iter().enumerate() {
                    let mut ins = str_list(m.get("in"));
                    // A zone card's `in` names the module's trigger input
                    // ("area_in"), not the pad pin; the pad pin it listens to
                    // is the module's `area_input` - the chip's route needs
                    // that one ("touch1" -> the bus's "touch1_xy").
                    if ins.iter().any(|p| p == "area_in") {
                        ins = n
                            .params
                            .get("area_input")
                            .and_then(|v| v.as_str())
                            .and_then(|ai| {
                                ctx.pins
                                    .iter()
                                    .find(|p| p.as_str() == ai)
                                    .cloned()
                                    .or_else(|| ctx.pins.iter().find(|p| p.starts_with(ai)).cloned())
                                    .map(|p| vec![p])
                            })
                            .unwrap_or_default();
                    }
                    if ins.is_empty() {
                        continue;
                    }
                    let outs = str_list(m.get("out"))
                        .into_iter()
                        .map(|id| Dest { kind: dest_kind(&id), id })
                        .collect();
                    let cid = m
                        .get(flexinput_core::layers::CARD_ID)
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let layer = cid.as_ref().and_then(|c| ctx.owned_by.get(&(uid, c.clone())).cloned());
                    out.push(Card {
                        node: uid,
                        path: path.clone(),
                        list: "zone_maps",
                        index,
                        cid,
                        ins,
                        src: vec![],
                        outs,
                        layer,
                        spout: None,
                    });
                }
            }
        }
        if let Some(sg) = &n.inline_subgraph {
            let u = Up { nodes, idx: i, prev: up };
            shapers_into(&sg.graph.nodes, uid, Some(&u), path, ctx, out);
        }
        path.pop();
    }
}

pub fn pad_map(
    live: &ProcessingGraph,
    patch: &ProcessingGraph,
    active: &[(String, f32)],
    dev: &str,
) -> Option<PadMap> {
    let seen = walk(live);
    let src = seen
        .iter()
        .find(|s| s.node.module_id == "device.source" && s.node.device_id.as_deref() == Some(dev))?;
    let pins = src.node.output_pin_ids.clone();
    if pins.is_empty() {
        return None;
    }

    // Where the bus lands. A sink wired straight to this pad pairs its pins by
    // name (`resolve_mapping`), which IS the default mapping the panel compares
    // against. A sink fed by a Collector instead names the collector, and takes
    // this pad's pins as the fallback for whatever that collector does not
    // override: same names, so the identity pairing is the honest reading.
    let mut sinks: Vec<Sink> = Vec::new();
    for s in seen.iter() {
        let Some(st) = s.node.sink_target.as_ref() else { continue };
        let wired_here = st
            .automap_source
            .as_ref()
            .is_some_and(|(s, _)| s == dev);
        let fallback_here = st.automap_fallback_dev.as_deref() == Some(dev);
        if !wired_here && !fallback_here {
            continue;
        }
        let pairs = match st.automap_source.as_ref() {
            Some((_, src_pins)) if wired_here => flexinput_core::automap::resolve_mapping(
                &src_pins.iter().map(String::as_str).collect::<Vec<_>>(),
                &st.pin_ids.iter().map(String::as_str).collect::<Vec<_>>(),
            )
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
            // The fallback's own pin list is the collector's, which is not this
            // pad's: pair by name on the sink's side and let unmatched pins go.
            _ => st.pin_ids.iter().map(|p| (p.clone(), p.clone())).collect(),
        };
        sinks.push(Sink { device_id: st.device_id.clone(), pairs });
    }

    // Which layer last wrote each card, by card id. Later layers win, as they do
    // in the blend; a card a layer does not mention keeps no attribution.
    let owned_by = layer_ownership(patch, active);

    let mut cards: Vec<Card> = Vec::new();
    for s in seen.iter() {
        let n = s.node;
        // Only the modules sitting on THIS pad's bus. The graph builder stamps
        // that onto every injector, sub-patches included, so this is the same fact
        // the evaluator runs on rather than a second walk of the wires.
        if n.params.get("_automap_device_id").and_then(|v| v.as_str()) != Some(dev) {
            continue;
        }
        for &list in &flexinput_core::layers::CARD_LISTS {
            let Some(arr) = n.params.get(list).and_then(|v| v.as_array()) else { continue };
            for (index, m) in arr.iter().enumerate() {
                let ins = str_list(m.get("in"));
                // A lean card's trigger is the pad's tilt, not a bus pin, so it
                // has no `in`. It is still a mapping - the gyro widget lists
                // them - it just never rides a pin's chip.
                if ins.is_empty() && !matches!(list, "lean_left" | "lean_right") {
                    continue;
                }
                let outs = str_list(m.get("out"))
                    .into_iter()
                    .map(|id| Dest { kind: dest_kind(&id), id })
                    .collect();
                let cid = m
                    .get(flexinput_core::layers::CARD_ID)
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                // A card a layer wrote is attributed to the last active layer that
                // claimed its id on this node; the patch's own cards answer `None`.
                let layer = cid
                    .as_ref()
                    .and_then(|c| owned_by.get(&(s.uid, c.clone())).cloned());
                cards.push(Card {
                    node: s.uid,
                    path: s.path.clone(),
                    list,
                    index,
                    cid,
                    ins,
                    src: vec![],
                    outs,
                    layer,
                    spout: None,
                });
            }
        }
        // A JSM's mappings live in its config text, not a card list, so the
        // preview asks the compiler: each binding as the bus pins its trigger
        // reads (chord members included, aliased controls under whichever
        // name this pad publishes) onto the pins its steps hold. A trigger
        // nothing on the bus carries rides no chip and is dropped.
        if n.module_id == "module.jsm" {
            let text = n
                .params
                .get("jsm_tabs")
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    let at = n
                        .params
                        .get("jsm_active_tab")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as usize;
                    let at = if at >= arr.len() { 0 } else { at };
                    arr.get(at)?.get("text")?.as_str()
                });
            if let Some(text) = text {
                let cfg = flexinput_engine::eval::jsm_compile(text, &[]);
                for (index, (ins, src, outs)) in
                    flexinput_engine::eval::jsm_maps(&cfg).into_iter().enumerate()
                {
                    // Keep the pins this pad publishes, and the display names
                    // beside them: a stick direction reads the bus's one stick
                    // pin and shows its own glyph.
                    let keep: Vec<usize> = (0..ins.len())
                        .filter(|i| pins.iter().any(|q| q == &ins[*i]))
                        .collect();
                    if keep.is_empty() {
                        continue;
                    }
                    let ins: Vec<String> = keep.iter().map(|i| ins[*i].clone()).collect();
                    let src: Vec<String> = keep.iter().map(|i| src[*i].clone()).collect();
                    let outs = outs
                        .into_iter()
                        .map(|o| match o {
                            flexinput_engine::eval::JsmOut::Pin(p) => Dest { kind: dest_kind(&p), id: p },
                            flexinput_engine::eval::JsmOut::Text(t) => Dest { kind: DestKind::Other, id: t },
                        })
                        .collect();
                    cards.push(Card {
                        node: s.uid,
                        path: s.path.clone(),
                        list: "jsm",
                        index,
                        cid: None,
                        ins,
                        src,
                        outs,
                        layer: None,
                        spout: None,
                    });
                }
            }
        }
    }

    // A Splitter lifts a pin off the bus onto its named output - the pin stops
    // riding the bus and takes its own wire, curve, and mouse. That IS a
    // mapping, and the panel's card lists don't say it, so the chip has to
    // come from the splitter itself: one per pad pin whose output is wired.
    for s in seen.iter() {
        if s.node.module_id != "module.automap_split" {
            continue;
        }
        if s.node.params.get("_automap_device_id").and_then(|v| v.as_str()) != Some(dev) {
            continue;
        }
        let Some(ids) = s.node.params.get("output_pin_ids").and_then(|v| v.as_array()) else {
            continue;
        };
        if s.path.is_empty() {
            continue;
        }
        let scope = &s.path[..s.path.len() - 1];
        // `input_sources` spells (index into the snarl's node vec, output pin),
        // and the walk visits each snarl's vec in order - so the splitter's
        // slot is its rank among the seen nodes of this scope.
        let my_idx = seen
            .iter()
            .filter(|o| o.path.len() == s.path.len() && &o.path[..o.path.len() - 1] == scope)
            .position(|o| o.path == s.path)
            .unwrap_or(usize::MAX);
        for (k, pid) in ids.iter().enumerate() {
            let Some(pid) = pid.as_str() else { continue };
            if pid == flexinput_core::touchzones::PASS_PIN_ID
                || !pins.iter().any(|p| p == pid)
            {
                continue;
            }
            // Unwired takes are not a mapping: the pin vanishes into the
            // splitter's mouth, which is a patch bug, not a chip. A sink
            // keeps its wires in `sink_target.multi_sources`, not in
            // `input_sources`, so the check reads both.
            let wired = seen.iter().any(|o| {
                o.path.len() == s.path.len()
                    && &o.path[..o.path.len() - 1] == scope
                    && (o.node.input_sources.contains(&Some((my_idx, k)))
                        || o.node.sink_target.iter().flat_map(|st| st.multi_sources.iter()).any(
                            |slot| slot.iter().any(|&(src, out)| src == my_idx && out == k),
                        ))
            });
            if !wired {
                continue;
            }
            cards.push(Card {
                node: s.uid,
                path: s.path.clone(),
                list: "output_pin_ids",
                index: k,
                cid: None,
                ins: vec![pid.to_string()],
                src: vec![],
                outs: vec![],
                layer: None,
                spout: Some(k),
            });
        }
    }

    // A pad whose digital triggers stand in for analog ones (the "Digital
    // triggers -> analog" source setting, forced on for digital-only pads):
    // a digital press drives the ANALOG trigger's travel on the bus. The card
    // lists never spell that source-level bridge, so the chip has to learn it
    // from the source node - the digital button's destination IS the analog
    // trigger.
    if src.node.params.get("digital_triggers").and_then(|v| v.as_bool()).unwrap_or(false) {
        for (dig, ana) in [("btn_lt_dig", "left_trigger"), ("btn_rt_dig", "right_trigger")] {
            if pins.iter().any(|p| p == dig) && pins.iter().any(|p| p == ana) {
                cards.push(Card {
                    node: src.uid,
                    path: src.path.clone(),
                    list: "digital_triggers",
                    index: 0,
                    cid: None,
                    ins: vec![dig.to_string()],
                    src: vec![],
                    outs: vec![Dest { kind: dest_kind(ana), id: ana.to_string() }],
                    layer: None,
                    spout: None,
                });
            }
        }
    }

    // The per-pin shapers (a curve's `am_curve_pin`, an RWS's `flick_stick`)
    // are mappings the card lists never spell out, and an Area Mapper's zone
    // cards live on a node the builder never stamps.
    let mut shaper_cards: Vec<Card> = Vec::new();
    let sctx = ShapeCtx { dev, pins: &pins, owned_by: &owned_by };
    shapers_into(&live.nodes, 0, None, &mut Vec::new(), &sctx, &mut shaper_cards);
    cards.extend(shaper_cards);

    let routes = pins
        .iter()
        .map(|pin| Route {
            pin: pin.clone(),
            default: sinks.iter().find_map(|s| {
                s.pairs
                    .iter()
                    .find(|(a, _)| a == pin)
                    .map(|(_, b)| b.clone())
            }),
            cards: (0..cards.len()).filter(|i| cards[*i].ins.iter().any(|p| p == pin)).collect(),
        })
        .collect();

    Some(PadMap { dev: dev.to_string(), pins, sinks, cards, routes })
}

/// `(node uid, card id) -> layer id`, for the layers in `active` (oldest first, so
/// the last one to claim a card wins). Read off the PATCH graph, because that is
/// where the layers themselves are declared.
///
/// The blend merges a card list at `w >= 0.5` (`blend_param`), so a layer below that
/// has contributed no cards to the live graph: claiming its cards there would tag the
/// patch's own card of the same id as the layer's, which is the one mistake that
/// makes a diagram untrustworthy.
fn layer_ownership(
    patch: &ProcessingGraph,
    active: &[(String, f32)],
) -> HashMap<(usize, String), String> {
    let mut owner: HashMap<(usize, String), String> = HashMap::new();
    // A layer override's `path` spells raw uids level by level; the cards are keyed by
    // the evaluator's namespaced uid, so the two are tied together by this table.
    let by_path: HashMap<Vec<usize>, usize> =
        walk(patch).into_iter().map(|s| (s.path, s.uid)).collect();
    for (id, w) in active {
        if *w < 0.5 {
            continue;
        }
        let Some(layer) = patch.layers.iter().find(|l| &l.id == id) else { continue };
        for o in &layer.overrides {
            if !flexinput_core::layers::is_card_list(&o.key) {
                continue;
            }
            // Resolved through sub-patches, the way `blend_param` walks the same path.
            let Some(&uid) = by_path.get(&o.path) else { continue };
            let Some(arr) = o.value.as_array() else { continue };
            for m in arr {
                if let Some(cid) = m
                    .get(flexinput_core::layers::CARD_ID)
                    .and_then(|v| v.as_str())
                {
                    owner.insert((uid, cid.to_string()), id.clone());
                }
            }
        }
    }
    owner
}

/// The strings of a JSON array of names.
fn str_list(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The graph as the tick runs it: `patch` with the layers in `active` written
/// over it by the engine's own blend. Split out so a caller can't forget that
/// "live" means layered. The app publishes its layered graph already (it is the
/// graph the tick runs), so the preview reads that and only the tests call this.
#[allow(dead_code)]
pub fn layered(patch: &ProcessingGraph, active: &[(String, f32)]) -> ProcessingGraph {
    flexinput_engine::layer_applied_graph(patch, active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::graph::build_processing_graph;
    use crate::canvas::node::NodeData;
    use egui_snarl::{InPinId, OutPinId, Snarl};
    use flexinput_core::{PinDescriptor, SignalType};

    const DEV: &str = "gilrs:test:0";
    /// The pad's published pins, and the same list on the sink: the identity
    /// wiring every route here is measured against.
    const PINS: [&str; 3] = ["btn_south", "btn_east", "btn_lb"];

    fn node(module_id: &str, params: serde_json::Value, auto_in: bool, auto_out: bool) -> NodeData {
        let pin = |name: &str| PinDescriptor::new(name, SignalType::AutoMap);
        NodeData {
            module_id: module_id.to_string(),
            display_name: module_id.to_string(),
            category: "test".to_string(),
            inputs: auto_in.then(|| pin("in")).into_iter().collect(),
            outputs: auto_out.then(|| pin("out")).into_iter().collect(),
            params: params
                .as_object()
                .expect("an object of params")
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            subpatch: None,
            extra: crate::canvas::node::NodeExtra::default(),
        }
    }

    /// `device.source` → these injectors → `device.sink`, one AutoMap bus, put
    /// through the graph builder the app itself uses.
    ///
    /// Built rather than written out by hand because the answers this module gives
    /// depend on what the builder STAMPS - `_automap_device_id` on the injector,
    /// `SinkTarget.automap_source` on the sink - and hand-written copies of those
    /// would keep passing even after the builder stopped producing them.
    /// Returns the graph and the uid of its first injector, which is what a layer
    /// override's path names.
    fn cards_graph(injectors: &[(&str, serde_json::Value)]) -> (ProcessingGraph, usize) {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": PINS }),
                false,
                true,
            ),
        );
        let mut bus = OutPinId { node: source, output: 0 };
        let mut first_injector = 0usize;
        for (i, (module_id, cards)) in injectors.iter().enumerate() {
            let n = s.insert_node(
                at,
                node(
                    module_id,
                    serde_json::json!({
                        flexinput_core::layers::CARDS_KEY: cards,
                    }),
                    true,
                    true,
                ),
            );
            s.connect(bus, InPinId { node: n, input: 0 });
            bus = OutPinId { node: n, output: 0 };
            if i == 0 {
                first_injector = n.0;
            }
        }
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": PINS }),
                true,
                false,
            ),
        );
        s.connect(bus, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        (g, first_injector)
    }

    /// An Area Mapper's zone card names the module's trigger input ("area_in"),
    /// not a pad pin; the route has to land on the pin the module listens to
    /// (`area_input` = "touch1" -> the bus's "touch1_xy"), so the touchpad's
    /// chip carries the mapping. The builder stamps no device id on this
    /// module - the wire trace is what proves its claim on the pad.
    #[test]
    fn area_mapper_zone_cards_route_the_zone_input_pin() {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": ["touch1_xy", "left_stick"] }),
                false,
                true,
            ),
        );
        let am = s.insert_node(
            at,
            node(
                "module.area_mapper",
                serde_json::json!({
                    "area_input": "touch1",
                    "zone_maps": [{ "id": "eb4124d7", "in": ["area_in"], "out": ["left_stick"], "mode": "down" }]
                }),
                true,
                true,
            ),
        );
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": ["touch1_xy"] }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: am, input: 0 });
        s.connect(OutPinId { node: am, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad's map");
        let r = map.routes.iter().find(|r| r.pin == "touch1_xy").expect("the zone's pin route");
        let c = &map.cards[r.cards[0]];
        assert_eq!(c.list, "zone_maps");
        assert_eq!(c.ins, vec!["touch1_xy"], "the alias remapped to the bus pin");
        assert_eq!(c.outs[0].id, "left_stick");
    }

    /// A Remapper with one card: South fires `to`.
    fn one_card(to: &str) -> (ProcessingGraph, usize) {
        cards_graph(&[(
            "module.remapper",
            serde_json::json!([
                { "id": "aaaaaaaa", "in": ["btn_south"], "out": [to] }
            ]),
        )])
    }

    /// A JSM's bindings are mappings too, and they live in the config text:
    /// a `W = PS_TRIANGLE` line belongs on the west button's chip with the
    /// north button as its destination, a chord (`Zr,E = PS_CROSS`) on both
    /// members' pins, and a Steam Controller's three-dot button (JSM's
    /// CAPTURE, aliased to `btn_misc1` through SDL) lands on the pin THIS pad
    /// publishes. A stick direction (`LUP = W`) rides the bus's one stick pin
    /// and carries the direction's own glyph name for the header.
    #[test]
    fn jsm_bindings_land_on_their_trigger_pins() {
        let at = egui::Pos2::ZERO;
        let pins = ["btn_west", "btn_north", "btn_east", "btn_south", "btn_rt_dig", "btn_misc1", "btn_capture", "left_stick"];
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node("device.source", serde_json::json!({ "device_id": DEV, "output_pin_ids": pins }), false, true),
        );
        let jsm = s.insert_node(
            at,
            node(
                "module.jsm",
                serde_json::json!({
                    "jsm_active_tab": 0,
                    "jsm_tabs": [{ "name": "default", "text": "W = PS_TRIANGLE\nZr,E = PS_CROSS\nCAPTURE = PS_TRIANGLE\nLUP = W\n" }]
                }),
                true,
                true,
            ),
        );
        let sink = s.insert_node(
            at,
            node("device.sink", serde_json::json!({ "device_id": "xiso", "input_pin_ids": pins }), true, false),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: jsm, input: 0 });
        s.connect(OutPinId { node: jsm, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad's map");
        let for_pin = |pin: &str| -> Vec<(String, Vec<String>)> {
            map.routes
                .iter()
                .find(|r| r.pin == pin)
                .map(|r| {
                    r.cards
                        .iter()
                        .map(|i| {
                            let c = &map.cards[*i];
                            (c.list.to_string(), c.outs.iter().map(|o| o.id.clone()).collect())
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(
            for_pin("btn_west"),
            vec![("jsm".to_string(), vec!["btn_north".to_string()])],
            "`W = N`: west rides with north as its destination"
        );
        // The chord rides both members. `Zr` is JSM's trigger: the digital
        // pin's name, the one that groups onto the analog trigger's chip.
        assert!(
            for_pin("btn_east").iter().any(|(l, o)| l == "jsm" && o.contains(&"btn_south".to_string())),
            "the chord's target button: {:?}",
            for_pin("btn_east")
        );
        assert!(
            for_pin("btn_rt_dig").iter().any(|(l, _)| l == "jsm"),
            "the chord's holder: {:?}",
            for_pin("btn_rt_dig")
        );
        // CAPTURE reads `btn_capture` on this pad (it publishes it) and drops
        // the SDL alias - one chip, not two.
        assert!(
            for_pin("btn_capture").iter().any(|(l, o)| l == "jsm" && o.contains(&"btn_north".to_string())),
            "the three-dot button's own binding: {:?}",
            for_pin("btn_capture")
        );
        assert!(for_pin("btn_misc1").is_empty(), "the alias name publishes, this pad's word wins");
        // `LUP = W`: one direction of the stick mapped to a key, shown as that
        // direction. The
        // route rides the bus's single `left_stick` pin; the header draws the
        // stick-up glyph the icon table has.
        let stick = map
            .cards
            .iter()
            .find(|c| c.list == "jsm" && c.ins.iter().any(|p| p == "left_stick"))
            .expect("the stick direction's card");
        assert_eq!(stick.src, vec!["left_stick_up".to_string()], "the direction's own glyph");
        assert_eq!(stick.ins, vec!["left_stick".to_string()], "and the pin that fires it");
        // A motion trigger has no bus pin: no card invented for it.
        assert!(map.cards.iter().all(|c| c.list != "jsm" || !c.ins.iter().any(|p| p.starts_with("accel"))));
    }

    /// A pad whose source runs the "Digital triggers -> analog" bridge (opt-in
    /// for a pad with travel, forced on for a digital-only one): a digital
    /// trigger press IS the analog trigger's travel on the bus. The card lists
    /// never spell that source-level bridge, so the route has to learn it from
    /// the source node - the digital button's destination is the analog
    /// trigger. Without the param, no such destination is invented.
    #[test]
    fn digital_triggers_bridge_to_the_analog_ones() {
        let at = egui::Pos2::ZERO;
        let pins = ["btn_lt_dig", "left_trigger", "btn_south"];
        let mk = |bridge: bool| {
            let mut s: Snarl<NodeData> = Snarl::new();
            let mut src_params = serde_json::json!({ "device_id": DEV, "output_pin_ids": pins });
            if bridge {
                src_params["digital_triggers"] = serde_json::json!(true);
            }
            let source = s.insert_node(at, node("device.source", src_params, false, true));
            let sink = s.insert_node(
                at,
                node("device.sink", serde_json::json!({ "device_id": "xiso", "input_pin_ids": pins }), true, false),
            );
            s.connect(OutPinId { node: source, output: 0 }, InPinId { node: sink, input: 0 });
            build_processing_graph(&s, Default::default()).0
        };
        let g = mk(true);
        let map = pad_map(&g, &g, &[], DEV).expect("the pad's map");
        let r = map.routes.iter().find(|r| r.pin == "btn_lt_dig").expect("the digital trigger's route");
        assert!(
            r.cards.iter().any(|i| {
                let c = &map.cards[*i];
                c.list == "digital_triggers" && c.outs.iter().any(|o| o.id == "left_trigger")
            }),
            "the digital press names the analog trigger it drives: {:?}",
            r.cards.iter().map(|i| &map.cards[*i]).collect::<Vec<_>>()
        );
        // The south button is not a trigger: no bridge card touches it.
        let r = map.routes.iter().find(|r| r.pin == "btn_south").expect("the south route");
        assert!(r.cards.is_empty(), "only the triggers are bridged");
        // Without the setting, the digital button rides the bus like any other
        // pin: nothing is invented for it.
        let g = mk(false);
        let map = pad_map(&g, &g, &[], DEV).expect("the pad's map");
        let r = map.routes.iter().find(|r| r.pin == "btn_lt_dig").expect("the digital trigger's route");
        assert!(r.cards.is_empty(), "no bridge, no invented destination");
    }

    /// A remapper buried one level down, on this pad's bus. Written by hand rather
    /// than through the builder (which the other rig uses, and rightly): the fact
    /// under test here is the NESTING, and the builder's own stamping of
    /// `_automap_device_id` on inner modules is what the rig above already pins.
    fn nested_card_graph() -> ProcessingGraph {
        let inner = NodeSnap {
            node_uid: 20,
            module_id: "module.remapper".into(),
            params: HashMap::from([
                ("_automap_device_id".to_string(), serde_json::json!(DEV)),
                (
                    flexinput_core::layers::CARDS_KEY.to_string(),
                    serde_json::json!([{ "id": "bbbbbbbb", "in": ["btn_south"], "out": ["btn_north"] }]),
                ),
            ]),
            n_outputs: 1,
            input_sources: vec![Some((0, 0))],
            device_id: None,
            output_pin_ids: vec![],
            aux_f32_override: None,
            sink_target: None,
            inline_subgraph: None,
        };
        let sp = NodeSnap {
            node_uid: 2,
            module_id: "subpatch".into(),
            params: HashMap::new(),
            n_outputs: 1,
            input_sources: vec![Some((0, 0))],
            device_id: None,
            output_pin_ids: vec![],
            aux_f32_override: None,
            sink_target: None,
            inline_subgraph: Some(Box::new(flexinput_engine::InlineSubgraph {
                graph: ProcessingGraph::new(vec![inner]),
                outlet_locs: vec![Some((0, 0))],
            })),
        };
        let src = NodeSnap {
            node_uid: 1,
            module_id: "device.source".into(),
            params: HashMap::new(),
            n_outputs: 1,
            input_sources: vec![],
            device_id: Some(DEV.into()),
            output_pin_ids: PINS.iter().map(|p| p.to_string()).collect(),
            aux_f32_override: None,
            sink_target: None,
            inline_subgraph: None,
        };
        ProcessingGraph::new(vec![src, sp])
    }

    /// The point of the recursive walk: a patch that maps everything inside
    /// sub-patches is not a patch with nothing remapped, and saying so is a lie that
    /// gets believed.
    #[test]
    fn a_card_inside_a_sub_patch_is_found() {
        let g = nested_card_graph();
        let m = pad_map(&g, &g, &[], DEV).expect("the pad's map");
        assert_eq!(m.cards.len(), 1, "the card is one level down and must still answer");
        assert_eq!(m.cards[0].path, vec![2, 20], "the module's chain, top canvas down");
        assert_eq!(m.cards[0].node, flexinput_engine::namespaced_uid(2, 20));
        assert!(m.is_remapped("btn_south"), "South is remapped by a buried card");
        assert_eq!(m.route("btn_south").map(|r| r.cards.len()), Some(1));
    }

    /// A layer overriding a card list on a module INSIDE a sub-patch: the blend
    /// resolves that path (`blend_param` descends), so the credit has to follow the
    /// same path down, not just the top uid.
    #[test]
    fn a_layer_writing_a_card_inside_a_sub_patch_is_credited() {
        let mut patch = nested_card_graph();
        // Take the card off the module and give it to the layer, so the card exists
        // only while the layer is on - which is the case the credit is for.
        patch.nodes[1]
            .inline_subgraph
            .as_mut()
            .unwrap()
            .graph
            .nodes[0]
            .params
            .remove(flexinput_core::layers::CARDS_KEY);
        let on = vec![("L1".to_string(), 1.0f32)];
        patch.layers = vec![flexinput_engine::LayerSnap {
            id: "L1".into(),
            overrides: vec![flexinput_engine::LayerOverride {
                path: vec![2, 20],
                key: flexinput_core::layers::CARDS_KEY.into(),
                value: serde_json::json!([
                    { "id": "bbbbbbbb", "in": ["btn_south"], "out": ["btn_north"] }
                ]),
                base: None,
            }],
            modulation: false,
        }];
        let live = layered(&patch, &on);
        let m = pad_map(&live, &patch, &on, DEV).expect("the pad's map");
        assert_eq!(m.cards.len(), 1, "the layer's card is in the graph the tick runs");
        assert_eq!(m.cards[0].layer.as_deref(), Some("L1"), "and credited to the layer that wrote it");
    }

    /// ⭐ The user's case, built the way the app builds it: the pad's bus runs into a
    /// sub-patch and the mapping card is on a module INSIDE it. The nested rig above
    /// writes the nesting (and the stamp) by hand, so it keeps passing even if the
    /// builder stops stamping modules it builds inside an `inline_subgraph` - which is
    /// precisely the failure that makes the preview say "nothing is remapped" about a
    /// patch that remaps everything. Only going through the builder catches it.
    #[test]
    fn a_card_in_a_sub_patch_survives_the_real_builder() {
        use flexinput_core::SubPatchPin;
        let at = egui::Pos2::ZERO;
        let auto = || SubPatchPin { name: "bus".into(), signal_type: SignalType::AutoMap };

        // Inner: inlet → remapper (one card: South fires East) → outlet.
        let mut inner: Snarl<NodeData> = Snarl::new();
        let inlet = inner.insert_node(
            at,
            node("subpatch.inlet", serde_json::json!({ "pin_index": 0 }), false, true),
        );
        let remap = inner.insert_node(
            at,
            node(
                "module.remapper",
                serde_json::json!({
                    flexinput_core::layers::CARDS_KEY: [
                        { "id": "dddddddd", "in": ["btn_south"], "out": ["btn_east"] }
                    ]
                }),
                true,
                true,
            ),
        );
        let outlet = inner.insert_node(
            at,
            node("subpatch.outlet", serde_json::json!({ "pin_index": 0 }), true, false),
        );
        inner.connect(
            OutPinId { node: inlet, output: 0 },
            InPinId { node: remap, input: 0 },
        );
        inner.connect(
            OutPinId { node: remap, output: 0 },
            InPinId { node: outlet, input: 0 },
        );

        // Top: source → sub-patch → sink.
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": PINS }),
                false,
                true,
            ),
        );
        let mut sp = node("subpatch", serde_json::json!({}), true, true);
        sp.subpatch = Some(Box::new(crate::canvas::node::UiSubPatch {
            snarl: Box::new(inner),
            pins_in: vec![auto()],
            pins_out: vec![auto()],
            ..Default::default()
        }));
        let sub = s.insert_node(at, sp);
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": PINS }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: sub, input: 0 });
        s.connect(OutPinId { node: sub, output: 0 }, InPinId { node: sink, input: 0 });

        let (g, _) = build_processing_graph(&s, Default::default());
        let m = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        assert_eq!(
            m.cards.len(),
            1,
            "the builder stamps its own AutoMap device id on the module it built \
             inside the sub-patch, so the card is found: {:?}",
            m.cards.iter().map(|c| (&c.path, &c.ins)).collect::<Vec<_>>()
        );
        assert_eq!(m.cards[0].path, vec![sub.0, remap.0]);
        assert!(m.is_remapped("btn_south"), "South is remapped, one level down");
    }

    /// An unmapped pad: every pin it publishes reaches the sink under its own
    /// name, and nothing is wired off it.
    #[test]
    fn an_unmapped_pin_is_its_own_destination() {
        let (g, _) = cards_graph(&[]);
        let m = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        assert_eq!(m.pins.len(), PINS.len());
        assert_eq!(m.sinks.len(), 1, "the sink the bus is wired to");
        let south = m.route("btn_south").expect("south is published");
        assert_eq!(south.default.as_deref(), Some("btn_south"));
        assert!(south.cards.is_empty());
        assert!(!m.is_remapped("btn_south"), "an identity wire is not a remap");
    }

    /// A pad with no `device.source` (a different tab, or a pad wired only inside
    /// a sub-patch): no answer rather than a wrong one.
    #[test]
    fn a_pad_that_is_not_in_the_graph_has_no_map() {
        let (g, _) = cards_graph(&[]);
        assert!(pad_map(&g, &g, &[], "gilrs:absent:0").is_none());
    }

    /// A card is the whole difference: South now fires East, and that is a remap.
    #[test]
    fn a_card_moves_a_pin_and_says_so() {
        let (g, _) = one_card("btn_east");
        let m = pad_map(&g, &g, &[], DEV).expect("the map");
        let south = m.route("btn_south").expect("south");
        assert_eq!(south.cards.len(), 1);
        let card = &m.cards[south.cards[0]];
        assert_eq!(card.outs, vec![Dest { kind: DestKind::Pad, id: "btn_east".into() }]);
        assert_eq!(card.list, flexinput_core::layers::CARDS_KEY);
        assert!(m.is_remapped("btn_south"));
        assert!(!m.is_remapped("btn_lb"), "an untouched pin stays untouched");
    }

    /// A chord hangs its destinations off every pad pin in it, so a modifier gets
    /// its own line - and firing needs all of them held.
    #[test]
    fn a_chord_belongs_to_every_pin_in_it() {
        let (g, _) = cards_graph(&[(
            "module.remapper",
            serde_json::json!([
                { "id": "bbbbbbbb", "in": ["btn_lb", "btn_south"], "out": ["key_a"] }
            ]),
        )]);
        let m = pad_map(&g, &g, &[], DEV).expect("the map");
        for pin in ["btn_lb", "btn_south"] {
            assert_eq!(m.route(pin).expect(pin).cards.len(), 1, "{pin} should carry the chord");
        }
        let card = &m.cards[m.route("btn_south").expect("s").cards[0]];
        assert_eq!(card.outs[0].kind, DestKind::Pad, "a keyboard key rides its keycap glyph");
        assert!(!m.fires(card, &|p| p == "btn_south"), "half a chord is not a press");
        assert!(m.fires(card, &|p| p == "btn_south" || p == "btn_lb"), "the whole chord fires");
    }

    /// ⭐ The point of the whole module: a layer's cards are the live mapping, so
    /// the same pad answers differently while the layer is on - and the card says
    /// which layer it came from.
    #[test]
    fn an_active_layer_changes_the_answer() {
        let (patch, uid) = one_card("btn_east");
        let own = patch
            .nodes
            .iter()
            .find(|n| n.node_uid == uid)
            .expect("the injector is in its own graph")
            .params[flexinput_core::layers::CARDS_KEY]
            .clone();
        // The layer replaces the whole list: South fires North instead.
        let mut with_layer = patch.clone();
        with_layer.layers = vec![flexinput_engine::LayerSnap {
            id: "red".to_string(),
            modulation: false,
            overrides: vec![flexinput_engine::LayerOverride {
                path: vec![uid],
                key: flexinput_core::layers::CARDS_KEY.to_string(),
                value: serde_json::json!([
                    { "id": "aaaaaaaa", "in": ["btn_south"], "out": ["btn_north"] }
                ]),
                base: Some(own),
            }],
        }];

        // Off: the patch's own answer, unattributed.
        let off = pad_map(&patch, &patch, &[], DEV).expect("off map");
        let c = &off.cards[off.route("btn_south").expect("s").cards[0]];
        assert_eq!(c.outs[0].id, "btn_east");
        assert_eq!(c.layer, None);

        // On: the engine's blend, then the same read.
        let live = layered(&with_layer, &[("red".into(), 1.0)]);
        let on = pad_map(&live, &with_layer, &[("red".into(), 1.0)], DEV).expect("on map");
        let c = &on.cards[on.route("btn_south").expect("s").cards[0]];
        assert_eq!(c.outs[0].id, "btn_north", "the layer must be what shows");
        assert_eq!(c.layer.as_deref(), Some("red"));

        // A level of zero is not on: the patch's answer stands.
        let zero = [("red".to_string(), 0.0f32)];
        let off2 = pad_map(&layered(&with_layer, &zero), &with_layer, &zero, DEV).expect("zero map");
        assert_eq!(off2.cards[off2.route("btn_south").expect("s").cards[0]].outs[0].id, "btn_east");
    }

    /// A layer pin in a card's `out` row is a layer switch, which is how an input
    /// changes this very answer - and it has to read as such, not as a button.
    #[test]
    fn a_card_that_switches_a_layer_reads_as_one() {
        let (g, _) = cards_graph(&[(
            "module.remapper",
            serde_json::json!([
                { "id": "cccccccc", "in": ["btn_lb"], "out": ["layer:red_toggle"] }
            ]),
        )]);
        let m = pad_map(&g, &g, &[], DEV).expect("the map");
        let card = &m.cards[m.route("btn_lb").expect("lb").cards[0]];
        assert_eq!(card.outs[0].kind, DestKind::Layer);
    }

    /// Destination kinds come from the parsers, so each namespace lands where a
    /// human would put it.
    #[test]
    fn destinations_are_classified_by_their_own_names() {
        for (id, kind) in [
            ("btn_west", DestKind::Pad),
            ("midi:cc:1:5", DestKind::Midi),
            ("layer:x_on", DestKind::Layer),
            ("mouse_move", DestKind::Mouse),
            ("scroll_up", DestKind::Mouse),
            ("nonsense", DestKind::Other),
        ] {
            assert_eq!(dest_kind(id), kind, "{id}");
        }
    }

    /// The Splitter takes a pin off the bus - the pin stops riding it and
    /// takes its own wire, curve, and mouse. No card list says so, so the
    /// take itself has to read as a mapping, or a pad that remaps its sticks
    /// through splitters shows a clean overlay while the game says otherwise.
    #[test]
    fn a_pin_taken_by_a_splitter_is_a_mapping() {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": PINS }),
                false,
                true,
            ),
        );
        let mut sp = node(
            "module.automap_split",
            serde_json::json!({ "output_pin_ids": ["automap_pass", "btn_south"] }),
            true,
            true,
        );
        sp.outputs = vec![
            flexinput_core::PinDescriptor::new("a", flexinput_core::SignalType::AutoMap),
            flexinput_core::PinDescriptor::new("b", flexinput_core::SignalType::AutoMap),
        ];
        let sp = s.insert_node(at, sp);
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: sp, input: 0 });
        // The taken pin rides to a Collector (the usual shape); the rest of
        // the bus continues on the pass output.
        let mut coll = node(
            "module.automap_collect",
            serde_json::json!({ "collect_input_pin_ids": ["btn_south"] }),
            true,
            true,
        );
        coll.inputs = vec![
            flexinput_core::PinDescriptor::new("Device", flexinput_core::SignalType::AutoMap),
            flexinput_core::PinDescriptor::new("pin", flexinput_core::SignalType::AutoMap),
        ];
        let coll = s.insert_node(at, coll);
        s.connect(OutPinId { node: sp, output: 1 }, InPinId { node: coll, input: 1 });
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": PINS }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: sp, output: 0 }, InPinId { node: sink, input: 0 });
        s.connect(OutPinId { node: coll, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        let stick = map.route("btn_south").unwrap();
        assert!(
            stick.cards.iter().any(|i| map.cards[*i].spout == Some(1)),
            "the take is a card: {:?}",
            map.cards
        );
        let lb = map.route("btn_lb").unwrap();
        assert!(
            lb.cards.iter().all(|i| map.cards[*i].spout.is_none()),
            "an untaken pin gets no splitter card: {:?}",
            map.cards
        );
    }

    /// A Response Curve naming a pin on the bus (`am_curve_pin`) re-shapes
    /// that pin - the right stick run through a curve on its way to the mouse
    /// is remapped, and no card list says so.
    #[test]
    fn a_pin_curved_on_the_bus_is_a_mapping() {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": ["left_stick"] }),
                false,
                true,
            ),
        );
        let curve = s.insert_node(
            at,
            node(
                "module.automap_response_curve",
                serde_json::json!({ "am_curve_pin": "left_stick" }),
                true,
                true,
            ),
        );
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: curve, input: 0 });
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": ["left_stick"] }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: curve, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        let stick = map.route("left_stick").unwrap();
        assert!(
            stick.cards.iter().any(|i| map.cards[*i].list == "am_curve_pin"),
            "the curve is the mapping: {:?}",
            map.cards
        );
    }

    /// An RWS's `flick_stick` turns one named stick into the mouse: the stick
    /// is remapped, and only the module's own param says so.
    #[test]
    fn the_flick_stick_of_an_rws_is_a_mapping() {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": ["right_stick"] }),
                false,
                true,
            ),
        );
        let mut rws = node(
            "processing.rws",
            serde_json::json!({ "flick_stick": "right_stick", "rws": 22.0 }),
            false,
            false,
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at, rws);
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: rws, input: 3 });
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": ["right_stick"] }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: rws, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        let stick = map.route("right_stick").unwrap();
        assert!(
            stick.cards.iter().any(|i| map.cards[*i].list == "flick_stick"),
            "the flick stick is the mapping: {:?}",
            map.cards
        );
    }

    /// The RWS Aim "stick→gyro" switch turns the aim stick's rotation into the
    /// pad's gyro: the stick is remapped onto the gyro, and only the module's
    /// own param says so. The stick is the flick's own (`flick_stick`, default
    /// the right stick); a switch off is no mapping at all.
    #[test]
    fn the_stick_gyro_of_an_rws_is_a_mapping() {
        let at = egui::Pos2::ZERO;
        let mut s: Snarl<NodeData> = Snarl::new();
        let source = s.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": ["right_stick", "left_stick"] }),
                false,
                true,
            ),
        );
        let mut rws = node(
            "processing.rws",
            serde_json::json!({ "stick_gyro": true, "gyro_scale": 2.0 }),
            false,
            false,
        );
        rws.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws = s.insert_node(at, rws);
        s.connect(OutPinId { node: source, output: 0 }, InPinId { node: rws, input: 0 });
        let sink = s.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": ["right_stick", "gyro_2d"] }),
                true,
                false,
            ),
        );
        s.connect(OutPinId { node: rws, output: 0 }, InPinId { node: sink, input: 0 });
        let (g, _) = build_processing_graph(&s, Default::default());
        let map = pad_map(&g, &g, &[], DEV).expect("the pad is in the graph");
        let stick = map.route("right_stick").expect("the aim stick is remapped");
        assert!(
            stick.cards.iter().any(|i| map.cards[*i].list == "stick_gyro"),
            "stick→gyro is the mapping: {:?}",
            map.cards
        );
        assert!(
            map.route("left_stick").map_or(true, |r| r.cards.is_empty()),
            "the other stick rides the bus: {:?}",
            map.cards
        );
        // The switch off: the module is a passthrough, no mapping.
        let mut s2: Snarl<NodeData> = Snarl::new();
        let source2 = s2.insert_node(
            at,
            node(
                "device.source",
                serde_json::json!({ "device_id": DEV, "output_pin_ids": ["right_stick"] }),
                false,
                true,
            ),
        );
        let mut rws2 = node("processing.rws", serde_json::json!({}), false, false);
        rws2.inputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("i{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        rws2.outputs = (0..4)
            .map(|i| flexinput_core::PinDescriptor::new(format!("o{i}"), flexinput_core::SignalType::AutoMap))
            .collect();
        let rws2 = s2.insert_node(at, rws2);
        s2.connect(OutPinId { node: source2, output: 0 }, InPinId { node: rws2, input: 0 });
        s2.insert_node(
            at,
            node(
                "device.sink",
                serde_json::json!({ "device_id": "xiso", "input_pin_ids": ["right_stick"] }),
                true,
                false,
            ),
        );
        let (g2, _) = build_processing_graph(&s2, Default::default());
        let map2 = pad_map(&g2, &g2, &[], DEV).expect("the pad is in the graph");
        assert!(
            map2.route("right_stick").map_or(true, |r| r.cards.is_empty()),
            "nothing remapped: {:?}",
            map2.cards
        );
    }
}
