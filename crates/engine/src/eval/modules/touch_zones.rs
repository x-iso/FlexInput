//! The Touch Zones evaluator (mapping mode): touchpad position resolved
//! to a zone, then to that zone's mapped output.

use super::*;

/// A Trackball-mode zone's friction (`trackball::TRACKBALL_FRICTION_*`), stored on
/// the zone's cards like `tp_mode`. Trackball mode is Touchpad mode whose pointer
/// (and stick) rolls on when the finger lifts while moving, until a finger lands
/// on the zone again.
pub const TZ_FRICTION_KEY: &str = "friction";
/// A Touchpad- or Trackball-mode zone's haptic ticks as the pointer moves, while
/// the finger moves it and while its ball rolls: their strength, 0..1, 0 (or
/// none) for off. Stored on the zone's cards like `tp_mode`.
pub const TZ_TICK_KEY: &str = "tick";
/// How many of those ticks go a pad's width (`TRACKBALL_TICK_DENSITY_*`), and
/// their softness, 0..1 (0 = the pad's own click).
pub const TZ_TICK_DENSITY_KEY: &str = "tick_density";
pub const TZ_TICK_SOFT_KEY: &str = "tick_soft";
/// A zone's border-cross haptics, as the Area Mapper's cells have them: a
/// `{ "<zone id>": { "s": strength, "hz":.., "ms":.., "soft":.. } }` table, one per
/// field — `tz_zone_haptics` for the first pad, `tz_zone_haptics1` for the second, like
/// the zone trees. Zone ids repeat across the two pads of a split pad, so the table is
/// per pad and a zone with no entry is silent.
pub const TZ_ZONE_HAPTICS_KEY: &str = "tz_zone_haptics";
pub const TZ_ZONE_HAPTICS1_KEY: &str = "tz_zone_haptics1";

/// Evaluate a Touch Zones node in MAPPING mode — shared by the top-level and
/// sub-patch loops. Resolves each active finger to its zone (per field), then
/// applies every mapping card, publishing bus overrides into
/// `collector_sigs[("touchmap:{uid}", pin)]` (mirrors [`eval_remapper_node`]).
///
/// Card schema (node.params["zone_maps"], array of objects):
///   { "f": field, "z": zone, "behavior": "button"|"analog"|..., ... }
///   button → { "src": "touch"|"click", "out": [bus_pin, …] }
///   analog → { "out_stick": "left_stick"|"right_stick" }  (absolute: zone-local
///            X/Y → axis pair, +Y = up)
/// Stateful gestures (tap / double-tap / hold / swipe) are handled by a later
/// pass; only `button` and `analog` are wired here.
pub(crate) fn eval_touch_zones_map_node(
    snap: &NodeSnap,
    uid: usize,
    dev_sigs: &BusMap,
    collector_sigs: &mut BusMap,
    state: &mut HashMap<usize, NodeState>,
    dt: f32,
) {
    use flexinput_core::touchzones as tz;
    let dev_id = snap.params.get("_automap_device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let collector_id = snap.params.get("_automap_collector_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let key = format!("touchmap:{}", uid);

    // Snapshot every canonical upstream pin once (collector override first, else
    // raw device) into an owned map, so the publish pass can mutate collector_sigs
    // without aliasing the read side. Mirrors eval_remapper_node's `upstream`.
    let mut upstream: PinSigs = PinSigs::default();
    upstream.fill_canonical(collector_sigs.view(&collector_id), dev_sigs.view(&dev_id));
    let read = |pin: &str| -> Option<Signal> { upstream.get(pin).copied() };
    let read_edges = |field: usize, which: &str| -> Vec<f32> {
        let k = if field == 0 { which.to_string() } else { format!("{which}{field}") };
        snap.params.get(&k).and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect())
            .unwrap_or_default()
    };

    // Resolve which zone each active finger occupies, per field, keeping local
    // coords — identical to the ports-mode arm in compute_node.
    let split = snap.params.get("field_mode").and_then(|v| v.as_str()) == Some("split");
    // Per-finger aux: 0-8 as below, 9-10 = prev-frame pos (touchpad), 11-12 =
    // the finger's motion (`trackball::pad_motion`), 13-15 = the ball a flick let
    // go [vx, vy, rolling], 16-17 = the zone it rolls in [field, zone], 18 = the
    // travel toward the next haptic tick, 19 = the pad the ticks play on (+1),
    // then the flick the finger may lift with (`trackball::flick_follow`), the path
    // it took through the zones (`area_border_crossings`) and its haptics going out
    // (`area_haptic_pulses`).
    const BALL_AT: usize = 13;
    const BALL_ZONE_AT: usize = BALL_AT + BALL_SLOTS;
    const TRAVEL_AT: usize = BALL_ZONE_AT + 2;
    const PAD_AT: usize = TRAVEL_AT + 1;
    const FLICK_AT: usize = PAD_AT + 1;
    const CROSS_AT: usize = FLICK_AT + FLICK_SLOTS;
    const PULSE_AT: usize = CROSS_AT + HAPTIC_LAYER_SLOTS;
    const SLOTS_PER: usize = PULSE_AT + HAPTIC_PULSE_SLOTS;
    // Zones the user marked "hold": once a gesture STARTS in one, that finger
    // stays attributed to it for the whole touch even if it slides into a
    // neighbour — so the neighbour doesn't also fire ("hold zone" option). Only
    // the `zone_hit` gate (tz_touch / tz_click) needs this; analog + swipe are
    // already attributed to the start zone.
    let hold_zones: std::collections::HashSet<(usize, usize)> =
        snap.params.get("hold_zones").and_then(|v| v.as_array()).map(|a| {
            a.iter().filter_map(|p| {
                let q = p.as_array()?;
                Some((q.first()?.as_u64()? as usize, q.get(1)?.as_u64()? as usize))
            }).collect()
        }).unwrap_or_default();
    // Read-only peek at last frame's per-finger tracking (start zone lives in
    // aux_f32[base+4]); absent on the first frame → no holds yet.
    let prev_aux: Vec<f32> = state.get(&uid).map(|s| s.aux_f32.clone()).unwrap_or_default();
    // Zone geometry: an explicit BSP tree (`zone_tree`/`zone_tree{field}`) once the
    // user has added partial dividers, else derived from the legacy grid (lossless
    // migration — leaf ids == the old row-major indices, so cards keep binding).
    let field_tree = |field: usize| -> tz::ZoneNode {
        let key = if field == 0 { "zone_tree".to_string() } else { format!("zone_tree{field}") };
        snap.params.get(&key).and_then(tz::ZoneNode::from_value)
            .unwrap_or_else(|| tz::ZoneNode::from_grid(
                &read_edges(field, "col_edges"), &read_edges(field, "row_edges")))
    };
    let trees = [field_tree(0), field_tree(1)];
    let mut zone_hit: HashMap<(usize, usize), (f32, f32)> = HashMap::new();
    // The press of the finger in each zone, on a pad that reports one, and which
    // pad it is (the harder, with a finger of each in one zone).
    let mut zone_press: HashMap<(usize, usize), f32> = HashMap::new();
    let mut zone_press_side: HashMap<(usize, usize), usize> = HashMap::new();
    for finger in 0..2usize {
        let (px, py, pa) = [("touch1_x", "touch1_y", "touch1_active"),
                            ("touch2_x", "touch2_y", "touch2_active")][finger];
        let field = if split { finger } else { 0 };
        if !read(pa).map(|s| s.as_bool()).unwrap_or(false) { continue; }
        let (x, y) = tz::pad_point_to_unit(
            read(px).map(|s| s.as_float()).unwrap_or(0.0),
            read(py).map(|s| s.as_float()).unwrap_or(0.0),
        );
        let (idx, lx, ly) = { let (i, lx, ly) = trees[field].locate(x, y); (i as usize, lx, ly) };
        // If this finger was already down and its START zone is a hold zone, lock
        // the hit to that start zone; the wandered-into zone gets no hit from it.
        let base = finger * SLOTS_PER;
        let prev_active = prev_aux.get(base).copied().unwrap_or(0.0) > 0.5;
        let start_zone = prev_aux.get(base + 4).copied().unwrap_or(0.0) as usize;
        let eff = if prev_active && hold_zones.contains(&(field, start_zone)) {
            start_zone
        } else { idx };
        zone_hit.insert((field, eff), (lx, ly));
        if let Some(p) = read(automap::TOUCH_PRESSURE_PINS[finger]) {
            let p = p.as_float().clamp(0.0, 1.0);
            let e = zone_press.entry((field, eff)).or_insert(-1.0);
            if p > *e {
                *e = p;
                zone_press_side.insert((field, eff), finger);
            }
        }
    }
    let click = |field: usize| -> bool {
        tz::field_click_pins(field).iter().any(|p| read(p).map(|s| s.as_bool()).unwrap_or(false))
    };

    // ── Apply mapping cards ───────────────────────────────────────────────
    let cards = snap.params.get("zone_maps").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]);
    // Button out pins: OR every card targeting the same pin so two zones can
    // share a button. `button_pins` tracks the full set for the release pass.
    let mut button_on: HashMap<String, bool> = HashMap::new();
    // Relative analog (adaptive-center): stick target → (x, y). Last card wins.
    let mut sticks: HashMap<&'static str, (f32, f32)> = HashMap::new();
    // Stick directions held by zones: a full push that way, added to `sticks`.
    let mut stick_pushes: HashMap<&'static str, (f32, f32)> = HashMap::new();
    // Relative mouse delta accumulator. The `mouse`/`mouse_x`/`mouse_y` pins use
    // the +Y-UP convention (the keymouse sink negates y to screen space itself),
    // so we accumulate the deflection directly WITHOUT flipping y.
    let mut mouse_dx = 0.0f32;
    let mut mouse_dy = 0.0f32;
    let mut mouse_active = false;
    // Analog scroll rate from a zone deflection (+Y up, +X right). Published as
    // the Float scroll_y/scroll_x pins; the KB/M sink integrates them over time.
    let mut scroll_vx = 0.0f32;
    let mut scroll_vy = 0.0f32;
    let mut scroll_active = false;
    // Analog triggers driven by Analog cards: the strongest press on each.
    let mut triggers: HashMap<String, f32> = HashMap::new();
    // Mouse gain. The emitted value stacks with the SINK's own mouse_sensitivity
    // (like gyro / right-stick sources do), so a raw ±1 deflection would be wildly
    // hot at typical sink sensitivities. `MOUSE_RATE_BASE` attenuates a full-zone
    // deflection to a firm-but-controlled velocity comparable to gyro/RS at the
    // same sink sensitivity; the per-node `mouse_speed` multiplier (default 1.0)
    // tunes it from there. It is the same number a mapping card driving `mouse_x`
    // on its own uses (see `analog_rate_out`), so a zone and a swipe move the
    // cursor alike.
    const TZ_MOUSE_BASE: f32 = MOUSE_RATE_BASE;
    // Legacy node-global speed, kept only as the migration fallback for patches
    // saved before the multiplier became per-zone.
    let node_mouse_speed = snap.params.get("mouse_speed").and_then(|v| v.as_f64()).map(|v| v as f32);
    // Analog scroll shares the same node multiplier so the "Relative sensitivity"
    // slider also scales max scroll speed. The sink applies the per-notch base
    // rate (SCROLL_REF), so here we pass the shaped deflection × the multiplier.

    // Cards use the shared Remapper schema: "in" = trigger token(s), "out" =
    // target bus pins, "mode"/"window_ms"/"sustain"/"turbo" = the Remapper press
    // pipeline. Per card: derive a raw gate from the zone trigger (touch/click),
    // run it through the SAME `apply_press_mode` (+`apply_turbo`) the Remapper
    // uses, then assert the target — button gets the shaped gate, a stick target
    // is driven with the absolute zone-local position while active.
    let ns = state.entry(uid).or_insert_with(NodeState::default);

    // ── Per-finger tracking: swipe detection + relative analog ─────────────
    // Track each finger (touch1/touch2) across frames. On touch-down record its
    // start field/zone/position AND an ADAPTIVE CENTER: if the finger lands in the
    // inner 30% of the zone, that landing point is the center (relative from where
    // you touched); otherwise the zone's geometric center is used. While held we
    // (a) latch a swipe direction once displacement passes a threshold (attributed
    // to the START zone), and (b) emit a relative analog deflection = (current −
    // center) / zone-half-extent, clamped to ±1. 9 aux_f32 slots per finger:
    // [active, sx, sy, field, zone, dir, pulse_ms, cx, cy].
    const SWIPE_THRESH: f32 = 0.18;   // fraction of the field
    const SWIPE_PULSE_MS: f32 = 120.0;
    // Per-zone "adaptive centre" inner fraction (0..1): the central region within
    // which a touchdown becomes the RELATIVE centre. 0 = always the zone centre
    // (absolute deflection across the whole zone); 1 = wherever you land is the
    // centre (fully relative). Stored on the zone's analog card ("adaptive"),
    // edited below the response-curve graph. Default 0.30.
    let adaptive_for = |field: usize, zone: usize| -> f32 {
        cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get("adaptive").and_then(|v| v.as_f64()))
            .map(|v| (v as f32).clamp(0.0, 1.0)).unwrap_or(0.30)
    };
    // Node "Touchpad mode": how analog deflection is derived.
    //   synced   → every card in a zone uses the zone's TOP analog card's adaptive
    //              value (adaptive_for above) — the pre-existing behaviour.
    //   percard  → each card uses its OWN `adaptive` value (centre recomputed from
    //              the finger's landing point, per card, in the card loop below).
    //   touchpad → the mouse and stick outputs track the finger's motion (a
    //              laptop-touchpad feel); scroll keeps using deflection.
    //   trackball → touchpad, and lifted while moving the motion rolls on and
    //              slows by the zone's friction until a finger lands on it again.
    // PER-ZONE mode: read from the zone's first card's `tp_mode` (stored like
    // `adaptive`), default "synced". Each zone picks its own mode.
    let mode_for = |field: usize, zone: usize| -> String {
        cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get("tp_mode").and_then(|v| v.as_str()).map(String::from))
            .unwrap_or_else(|| "synced".into())
    };
    let card_adaptive = |card: &Value| -> f32 {
        card.get("adaptive").and_then(|v| v.as_f64())
            .map(|v| (v as f32).clamp(0.0, 1.0)).unwrap_or(0.30)
    };
    // Per-zone relative-mouse / scroll speed multiplier, stored on the zone's cards
    // like `tp_mode`/`adaptive` (default 1.0, migrating from the old node-global
    // value). Each zone tunes its own pointer/scroll speed.
    let mouse_speed_for = |field: usize, zone: usize| -> f32 {
        cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get("mouse_speed").and_then(|v| v.as_f64()).map(|v| v as f32))
            .unwrap_or_else(|| node_mouse_speed.unwrap_or(1.0))
            .clamp(0.1, 10.0)
    };
    // A Trackball-mode zone's friction; None for any other mode.
    let friction_for = |field: usize, zone: usize| -> Option<f32> {
        if mode_for(field, zone) != "trackball" {
            return None;
        }
        Some(cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get(TZ_FRICTION_KEY).and_then(|v| v.as_f64()).map(|v| v as f32))
            .unwrap_or(TRACKBALL_FRICTION_DEFAULT)
            .clamp(TRACKBALL_FRICTION_MIN, TRACKBALL_FRICTION_MAX))
    };
    // A Touchpad- or Trackball-mode zone's haptic ticks; None while off or in
    // any other mode.
    let tick_for = |field: usize, zone: usize| -> Option<TickSet> {
        if !matches!(mode_for(field, zone).as_str(), "touchpad" | "trackball") {
            return None;
        }
        let num = |key: &str| cards.iter().filter(|c|
            c.get("f").and_then(|v| v.as_u64()).unwrap_or(0) == field as u64 &&
            c.get("z").and_then(|v| v.as_u64()).unwrap_or(0) == zone as u64)
            .find_map(|c| c.get(key).and_then(|v| v.as_f64()));
        TickSet::read(num(TZ_TICK_KEY), num(TZ_TICK_DENSITY_KEY), num(TZ_TICK_SOFT_KEY))
    };
    // A zone's border-cross haptic, per pad, keyed by zone id in that pad's own tree:
    // the Area Mapper's cell clicks, on the way into a zone and on the way out.
    let zone_haptics_for = |field: usize| -> HashMap<u32, CellHaptic> {
        zone_haptics(snap.params.get(if field == 0 { TZ_ZONE_HAPTICS_KEY } else { TZ_ZONE_HAPTICS1_KEY }))
    };
    let pads = haptic_pads(snap);
    // Each finger's tick due this tick, and the border crossings it made.
    let mut ticks: [Option<[f32; HAPTIC_BUMP]>; 2] = [None, None];
    let mut cross: [Vec<[f32; HAPTIC_BUMP]>; 2] = [Vec::new(), Vec::new()];
    // Adaptive centre from a landing point + zone rect (both-axes rule, matching the
    // touchdown capture): landing inside the inner region → relative centre, else
    // the zone's geometric centre. Used to recompute a per-card centre.
    let centre_for = |landing: (f32, f32), zrect: [f32; 4], a: f32| -> (f32, f32) {
        let [x0, y0, x1, y1] = zrect;
        let (zcx, zcy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (hw, hh) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        if (landing.0 - zcx).abs() <= a * hw && (landing.1 - zcy).abs() <= a * hh {
            landing
        } else {
            (zcx, zcy)
        }
    };
    let slots_per = SLOTS_PER;
    while ns.aux_f32.len() < 2 * slots_per { ns.aux_f32.push(0.0); }
    let mut swipes: Vec<(usize, usize, u8)> = Vec::new(); // (field, zone, dir 1=U 2=D 3=L 4=R)
    let mut analog_by_zone: HashMap<(usize, usize), (f32, f32)> = HashMap::new(); // deflection, +Y up
    // Raw finger data per zone for percard deflection: (landing_x, landing_y, cur_x, cur_y).
    let mut zone_finger: HashMap<(usize, usize), (f32, f32, f32, f32)> = HashMap::new();
    // Per-zone touchpad-mode STICK trackball (leaky integrator, +Y up, ±1): finger
    // delta accumulated with per-tick decay, so a stick follows finger MOTION and
    // self-centres when the finger stops — robust to touch-sensor aliasing (the raw
    // delta/dt is spiky: 0 on most 500 Hz ticks, a jump on the rare sensor update).
    let mut stick_by_zone: HashMap<(usize, usize), (f32, f32)> = HashMap::new();
    for finger in 0..2 {
        let (px, py, pa) = [("touch1_x", "touch1_y", "touch1_active"),
                            ("touch2_x", "touch2_y", "touch2_active")][finger];
        let field = if split { finger } else { 0 };
        let base = finger * slots_per;
        let active = read(pa).map(|s| s.as_bool()).unwrap_or(false);
        let prev_active = ns.aux_f32[base] > 0.5;
        if active {
            let (ux, uy) = tz::pad_point_to_unit(
                read(px).map(|s| s.as_float()).unwrap_or(0.0),
                read(py).map(|s| s.as_float()).unwrap_or(0.0));
            if !prev_active {
                let (zid, _, _) = trees[field].locate(ux, uy);
                let zidx = zid as usize;
                let [x0, y0, x1, y1] = trees[field].zone_rect(zid).unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let (zcx, zcy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                let (hw, hh) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
                // Adaptive centre: landing inside the (configurable) inner region
                // → centre = landing (relative); otherwise the zone's centre.
                let inner = adaptive_for(field, zidx);
                let (cx, cy) = if (ux - zcx).abs() <= inner * hw && (uy - zcy).abs() <= inner * hh {
                    (ux, uy)
                } else { (zcx, zcy) };
                ns.aux_f32[base + 1] = ux;
                ns.aux_f32[base + 2] = uy;
                ns.aux_f32[base + 3] = field as f32;
                ns.aux_f32[base + 4] = zidx as f32;
                ns.aux_f32[base + 5] = 0.0;
                ns.aux_f32[base + 6] = 0.0;
                ns.aux_f32[base + 7] = cx;
                ns.aux_f32[base + 8] = cy;
                // Seed the touchpad prev-frame position to the landing so the first
                // frame's delta is 0 (no pointer jump on touchdown).
                ns.aux_f32[base + 9] = ux;
                ns.aux_f32[base + 10] = uy;
                // Fresh touch → stick trackball starts centred, and the ticks
                // count from here.
                ns.aux_f32[base + 11] = 0.0;
                ns.aux_f32[base + 12] = 0.0;
                ns.aux_f32[base + TRAVEL_AT] = 0.0;
            } else if ns.aux_f32[base + 5] < 0.5 {
                let dx = ux - ns.aux_f32[base + 1];
                let dy = uy - ns.aux_f32[base + 2];
                if dx.abs().max(dy.abs()) > SWIPE_THRESH {
                    // Field space is y-down, so an upward swipe has dy < 0.
                    let dir: u8 = if dx.abs() >= dy.abs() {
                        if dx > 0.0 { 4 } else { 3 }
                    } else if dy < 0.0 { 1 } else { 2 };
                    ns.aux_f32[base + 5] = dir as f32;
                    ns.aux_f32[base + 6] = SWIPE_PULSE_MS;
                }
            }
            ns.aux_f32[base] = 1.0;

            // Relative analog deflection from the adaptive centre, scaled by the
            // START zone's half-extent (so a half-zone move = full deflection).
            let sz = ns.aux_f32[base + 4] as usize;
            let (cx, cy) = (ns.aux_f32[base + 7], ns.aux_f32[base + 8]);
            let [x0, y0, x1, y1] = trees[field].zone_rect(sz as u32).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let hw = ((x1 - x0) * 0.5).max(1e-3);
            let hh = ((y1 - y0) * 0.5).max(1e-3);
            let ax = ((ux - cx) / hw).clamp(-1.0, 1.0);
            let ay = (-(uy - cy) / hh).clamp(-1.0, 1.0); // +Y up
            analog_by_zone.insert((field, sz), (ax, ay));
            // Raw landing + current for percard deflection (centre recomputed per
            // card in the card loop). Landing lives in base+1/2 (set at touchdown).
            zone_finger.insert((field, sz), (ns.aux_f32[base + 1], ns.aux_f32[base + 2], ux, uy));
            // Touchpad frame delta (+Y up): current − previous frame. Update prev.
            // Feeds the trackball leaky integrator below (finger MOTION → deflection).
            let (dpx, dpy) = (ux - ns.aux_f32[base + 9], uy - ns.aux_f32[base + 10]);
            ns.aux_f32[base + 9] = ux;
            ns.aux_f32[base + 10] = uy;
            // The finger's motion (+Y up, `trackball::pad_motion`): it follows the
            // finger's speed and settles when the finger stops, the same at any
            // processing rate.
            let motion = pad_motion(&mut ns.aux_f32[base + 11..base + 13], (dpx, -dpy), dt);
            stick_by_zone.insert((field, sz), motion);
            // The flick it may lift with (+Y up, as the motion).
            flick_follow(&mut ns.aux_f32[base + FLICK_AT..base + CROSS_AT], (ux, -uy), !prev_active, dt);
            // Its ticks, on the trackpad it's on.
            let pad = area_haptic_pad(&pads, ["touch1", "touch2"][finger], dev_sigs).map_or(0.0, |i| i as f32 + 1.0);
            ns.aux_f32[base + PAD_AT] = pad;
            if let Some(t) = tick_for(field, sz)
                .filter(|t| trackball_tick(&mut ns.aux_f32[base + TRAVEL_AT], dpx.hypot(dpy), t.density))
            {
                ticks[finger] = Some(t.bump(pad));
            }
            // Its border crossings: a step into a neighbouring zone plays that zone's
            // haptic, as an Area Mapper cell's does. The path between two touch reports
            // is walked, so a swipe over thin zones gives one bump per border; landing
            // and lifting cross nothing.
            let haptics = zone_haptics_for(field);
            if !haptics.is_empty() {
                let locate = |x: f32, y: f32| Some(trees[field].locate(x, y).0 as u32);
                let st = &mut ns.aux_f32[base + CROSS_AT..base + CROSS_AT + HAPTIC_LAYER_SLOTS];
                for (from, to) in area_border_crossings(Some(glam::Vec2::new(ux, uy)), locate, st) {
                    if let Some(h) = haptics.get(&to).or_else(|| haptics.get(&from)) {
                        let [hz, ms, soft] = h.tone.map_or([0.0; 3], |t| [t.hz, t.ms, t.soft]);
                        cross[finger].push([h.strength.clamp(0.0, 1.0), pad, hz, ms, soft]);
                    }
                }
            }
        } else {
            // Lifted: a Trackball zone lets its ball go at the finger's flick.
            if prev_active {
                let (f, z) = (ns.aux_f32[base + 3], ns.aux_f32[base + 4]);
                if friction_for(f as usize, z as usize).is_some() {
                    let (head, flick) = ns.aux_f32[base..base + CROSS_AT].split_at_mut(FLICK_AT);
                    trackball_let_go(&mut head[BALL_AT..BALL_ZONE_AT], flick);
                    ns.aux_f32[base + BALL_ZONE_AT] = f;
                    ns.aux_f32[base + BALL_ZONE_AT + 1] = z;
                }
            }
            ns.aux_f32[base] = 0.0;
            ns.aux_f32[base + 11] = 0.0;
            ns.aux_f32[base + 12] = 0.0;
            // A lifted finger crosses nothing, and starts its next touch fresh: the
            // path's last point and the hysteresis anchor are forgotten.
            let st = &mut ns.aux_f32[base + CROSS_AT..base + CROSS_AT + HAPTIC_LAYER_SLOTS];
            area_border_crossings(None, |_, _| None, st);
        }
        if ns.aux_f32[base + 6] > 0.0 {
            swipes.push((ns.aux_f32[base + 3] as usize,
                         ns.aux_f32[base + 4] as usize,
                         ns.aux_f32[base + 5] as u8));
            ns.aux_f32[base + 6] = (ns.aux_f32[base + 6] - dt * 1000.0).max(0.0);
        }
    }

    // The balls rolling, ticking as they go: a finger on a ball's zone catches it,
    // and a zone no longer in Trackball mode stops its ball.
    let mut rolling: HashMap<(usize, usize), (f32, f32)> = HashMap::new();
    for finger in 0..2 {
        let base = finger * slots_per;
        let at = (ns.aux_f32[base + BALL_ZONE_AT] as usize, ns.aux_f32[base + BALL_ZONE_AT + 1] as usize);
        let ball = &mut ns.aux_f32[base + BALL_AT..base + BALL_ZONE_AT];
        if ball[2] == 0.0 {
            continue;
        }
        let caught = zone_hit.contains_key(&at) || stick_by_zone.contains_key(&at);
        match friction_for(at.0, at.1).filter(|_| !caught) {
            Some(friction) => {
                if let Some((vx, vy)) = trackball_roll(ball, friction, dt) {
                    let e = rolling.entry(at).or_insert((0.0, 0.0));
                    e.0 += vx;
                    e.1 += vy;
                    let moved = motion_travel((vx, vy), dt);
                    if let Some(t) = tick_for(at.0, at.1)
                        .filter(|t| trackball_tick(&mut ns.aux_f32[base + TRAVEL_AT], moved, t.density))
                    {
                        ticks[finger] = Some(t.bump(ns.aux_f32[base + PAD_AT]));
                    }
                }
            }
            None => ball.fill(0.0),
        }
    }
    // Cards reading the press in their zone own that pad's click (`pad_press`).
    let mut press_st = ns.pad_press.take();
    let mut press_pass = PadPress::default();

    for (i, card) in cards.iter().enumerate() {
        let field = card.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let zone = card.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        // This card's zone mode governs how its analog deflection is derived.
        let zmode = mode_for(field, zone);
        // Trackball mode is Touchpad mode whose ball rolls on after a lift.
        let touchpad = zmode == "touchpad" || zmode == "trackball";
        let percard = zmode == "percard";
        // Per-zone pointer/scroll speed (see mouse_speed_for).
        let mouse_speed = mouse_speed_for(field, zone);
        let mouse_gain = mouse_speed * TZ_MOUSE_BASE;
        let hit = zone_hit.get(&(field, zone)).copied();
        let trigger = card.get("in").and_then(|v| v.as_array())
            .and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or("tz_touch");
        let swipe_code: Option<u8> = match trigger {
            "tz_swipe_up" => Some(1), "tz_swipe_down" => Some(2),
            "tz_swipe_left" => Some(3), "tz_swipe_right" => Some(4),
            _ => None,
        };
        // Response curve + raw deflection, needed BEFORE the swipe gate (a
        // thresholded swipe reads the directional deflection). percard recomputes
        // the centre from THIS card's own adaptive value; synced reuses the shared
        // per-zone value (the zone's top analog card). Present only while a finger
        // is down in the zone.
        let shape = MappingShape::from_card(card);
        let raw_defl = if percard {
            zone_finger.get(&(field, zone)).map(|&(lx, ly, cxr, cyr)| {
                let zrect = trees[field].zone_rect(zone as u32).unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let (cex, cey) = centre_for((lx, ly), zrect, card_adaptive(card));
                let [x0, y0, x1, y1] = zrect;
                let hw = ((x1 - x0) * 0.5).max(1e-3);
                let hh = ((y1 - y0) * 0.5).max(1e-3);
                (((cxr - cex) / hw).clamp(-1.0, 1.0), (-(cyr - cey) / hh).clamp(-1.0, 1.0))
            })
        } else {
            analog_by_zone.get(&(field, zone)).copied()
        };

        // A swipe-direction card with a per-card `threshold` becomes a HOLD gated by
        // how far the finger is pushed IN that direction: the curve-shaped directional
        // deflection ≥ threshold ("swipe → directional analog, thresholded"; the
        // adaptive/relative setting decides how off-centre the landing may be). With
        // no threshold it keeps the original one-shot flick detection.
        let swipe_threshold: Option<f32> =
            card.get("threshold").and_then(|v| v.as_f64()).map(|v| v as f32);
        // On a pad that reports its press, a touch or click card with a
        // threshold goes by the press instead: on once the finger in the zone
        // presses that hard, through the card's curve.
        let pressed_now = zone_press.get(&(field, zone)).copied().filter(|_| hit.is_some());
        let raw_held = match swipe_code {
            Some(code) => match swipe_threshold {
                Some(thr) => {
                    let (ax, ay) = raw_defl.unwrap_or((0.0, 0.0));
                    let dir = (match code { 1 => ay, 2 => -ay, 3 => -ax, _ => ax }).clamp(0.0, 1.0);
                    shape.shaped(dir) >= thr
                }
                None => swipes.iter().any(|&(f, z, d)| f == field && z == zone && d == code),
            },
            None => match (swipe_threshold, pressed_now) {
                (Some(thr), Some(p)) => shape.shaped(p) >= thr,
                _ => match trigger {
                    "tz_click" => hit.is_some() && click(field),
                    _          => hit.is_some(), // tz_touch (default)
                },
            },
        };

        let press = PressParams::from_card(card);
        let held = press.gate(raw_held, press_state_get(ns, i), dt);
        // Reading the press in its zone, a card owns that pad's click: a touch or
        // click card with a threshold clicks at it, and an Analog card driving a
        // trigger ticks through the press when set to.
        if let (None, Some(p)) = (swipe_code, pressed_now) {
            let drives_trigger = press.is_analog() && card.get("out").and_then(|v| v.as_array()).is_some_and(|a| {
                a.iter().any(|o| matches!(o.as_str(), Some("left_trigger" | "right_trigger")))
            });
            if swipe_threshold.is_some() || drives_trigger {
                let side = zone_press_side.get(&(field, zone)).copied().unwrap_or(field.min(1));
                let click = match swipe_threshold {
                    Some(at) => ClickPoint::At { value: shape.shaped(p), at },
                    None => ClickPoint::None,
                };
                let ticks = if drives_trigger { PressTicks::read(card) } else { None };
                let st = press_st.get_or_insert_with(Default::default);
                press_pass.card(st, (0, i), side, p, true, click, ticks.as_ref());
            }
        }

        // Touchpad-mode STICK deflection = the leaky-integrator trackball (finger
        // motion → deflection, self-centres when the finger stops), amplified by a
        // fixed TZ_STICK_GAIN then the per-zone mouse_speed. Present only while a
        // finger drives the zone. The raw trackball value is small (~0.1 for a firm
        // flick), so without the gain a stick barely deflects; TZ_STICK_GAIN lifts a
        // firm flick to near-full deflection at mouse_speed 1, and mouse_speed tunes
        // it 0.1–10× from there. This is INDEPENDENT of the mouse-velocity path (its
        // TZ_TRACKBALL_BASE), so amplifying the stick doesn't speed up the pointer.
        const TZ_STICK_GAIN: f32 = 8.0;
        // The finger's motion, or the ball it let go still rolling.
        let tp_motion = stick_by_zone.get(&(field, zone)).or_else(|| rolling.get(&(field, zone))).copied();
        let tp_stick = if touchpad {
            tp_motion.map(|(x, y)| {
                let g = TZ_STICK_GAIN * mouse_speed;
                ((x * g).clamp(-1.0, 1.0), (y * g).clamp(-1.0, 1.0))
            })
        } else {
            None
        };

        // Relative analog deflection (curve-shaped magnitude) for analog outputs.
        // Analog outputs ignore the press-mode gate — the contact itself drives them.
        let deflect = raw_defl.map(|(ax, ay)| {
            // Reshape the MAGNITUDE and rescale, so the curve changes how far
            // the zone pushes without rotating which way it points. Without a
            // curve `shaped` is the identity, so the scale falls out to 1.
            let mag = (ax * ax + ay * ay).sqrt().min(1.0);
            if mag > 1e-4 {
                let s = shape.shaped(mag) / mag;
                (ax * s, ay * s)
            } else {
                (ax, ay)
            }
        });
        // Which of the card's button-like outputs are on: all of them while
        // it's held, or those its timeline has on.
        let outs: Vec<String> = card.get("out").and_then(|v| v.as_array()).into_iter().flatten()
            .filter_map(|v| v.as_str().map(String::from)).collect();
        let on_now: Vec<String> = card_outs_on(card, &outs, held, ns, 0, i, dt)
            .into_iter().cloned().collect();
        for p in outs.iter().map(String::as_str) {
            let held = on_now.iter().any(|o| o == p);
            match p {
                "left_stick" | "right_stick" => {
                    // Touchpad mode → finger-velocity trackball; else position deflection.
                    if let Some((ax, ay)) = if touchpad { tp_stick } else { deflect } {
                        sticks.insert(if p == "left_stick" { "left_stick" } else { "right_stick" }, (ax, ay));
                    }
                }
                // An analog trigger from an Analog card: the press of the finger
                // in the zone, through the card's curve, from its threshold, on a
                // pad that reports one; elsewhere full while the card holds, as a
                // button does.
                "left_trigger" | "right_trigger" if press.is_analog() => {
                    let v = match pressed_now {
                        Some(pressed) => shape.shaped(pressed),
                        None if held => 1.0,
                        None => continue,
                    };
                    if swipe_threshold.is_some_and(|t| v < t) {
                        continue;
                    }
                    let e = triggers.entry(p.to_string()).or_insert(0.0);
                    *e = e.max(v);
                }
                // A stick direction: pushed fully that way while the card holds.
                // Sinks read a stick's axes, never its derived direction pins.
                p if analog_axis_for_cardinal(p).is_some() => {
                    if held {
                        let (axis, sign) = analog_axis_for_cardinal(p).unwrap_or(("", 0.0));
                        let stick = if axis.starts_with("left") { "left_stick" } else { "right_stick" };
                        let e = stick_pushes.entry(stick).or_insert((0.0, 0.0));
                        if axis.ends_with("_x") { e.0 += sign } else { e.1 += sign }
                    }
                }
                // Relative mouse. Two derivations, BOTH emitted as a VELOCITY on the
                // "mouse" pins (the sink integrates it over its own dt):
                //  • touchpad mode → the leaky-integrator trackball value (a bounded
                //    finger-SPEED proxy, +Y up), scaled by TZ_TRACKBALL_BASE × mouse_speed.
                //    This MUST be a sustained velocity, not a per-tick displacement: the
                //    engine runs several sub-ticks per wakeup but publishes ONLY the last
                //    tick's sink_outputs, so a displacement banked on ticks 0..N-1 is
                //    discarded — the cursor never moved. A velocity is present on every
                //    finger-down tick, so the last-tick sample carries the current speed.
                //    (Same value drives right_stick above, so mouse & stick stay in sync.)
                //  • otherwise → position deflection → velocity, +Y up. "mouse" drives
                //    both axes.
                "mouse" | "mouse_x" | "mouse_y" => {
                    // Trackball value is RAW (un-speed-scaled); mouse_speed is applied
                    // once here. TZ_TRACKBALL_BASE tunes the finger-speed→cursor-speed
                    // ratio (tunable; the per-zone mouse_speed multiplies it further).
                    const TZ_TRACKBALL_BASE: f32 = 1.0;
                    let vel = if touchpad {
                        tp_motion.map(|(vx, vy)| {
                            let g = mouse_speed * TZ_TRACKBALL_BASE;
                            (vx * g, vy * g)
                        })
                    } else {
                        deflect.map(|(ax, ay)| (ax * mouse_gain, ay * mouse_gain))
                    };
                    if let Some((vx, vy)) = vel {
                        if p == "mouse" || p == "mouse_x" { mouse_dx += vx; }
                        if p == "mouse" || p == "mouse_y" { mouse_dy += vy; }
                        mouse_active = true;
                    }
                }
                // Analog scroll: the (curve-shaped) deflection IS the scroll rate.
                // +Y up, +X right; the sink applies its own per-notch scaling.
                "scroll_x" | "scroll_y" => {
                    if let Some((ax, ay)) = deflect {
                        if p == "scroll_x" { scroll_vx += ax * mouse_speed; }
                        if p == "scroll_y" { scroll_vy += ay * mouse_speed; }
                        scroll_active = true;
                    }
                }
                _ => {
                    // Macro-port target: the shaped gate drives the Bool
                    // aspect; the zone's (curve-shaped) relative deflection
                    // publishes the Vec2 aspect for Vec2/Float ports. Macro
                    // pins never enter `button_on` — they aren't bus pins.
                    if is_macro_style_target(p) {
                        if held {
                            merge_macro_scalar(collector_sigs, p, Signal::Bool(true));
                        }
                        if let Some((ax, ay)) = deflect {
                            merge_macro_vec2(collector_sigs, p, Vec2::new(ax, ay));
                        }
                        continue;
                    }
                    let e = button_on.entry(p.to_string()).or_insert(false);
                    *e = *e || held;
                }
            }
        }
    }

    // The press cards' clicks and ticks: each pad told what its cards own and pass,
    // and the ticks queued behind that finger's zone crossings.
    let mut press_ticks: [Vec<[f32; HAPTIC_BUMP]>; 2] = [Vec::new(), Vec::new()];
    if let Some(mut st) = press_st {
        let press_to = [0, 1].map(|side| press_pads(snap, &dev_id, dev_sigs, side));
        press_ticks = press_pass.publish(&mut st, press_to, collector_sigs);
        ns.pad_press = Some(st);
    }
    // Each finger's haptics go out on its trackpad's click pin, one after another: the
    // zone borders it crossed play first, then its press's ticks, and its travel tick
    // only when nothing waits, so the ticks never lag the crossings.
    let min_secs = haptic_min_secs();
    for finger in 0..2 {
        let pad = ns.aux_f32[finger * slots_per + PAD_AT];
        let pulse = &mut ns.aux_f32[finger * slots_per + PULSE_AT..(finger + 1) * slots_per];
        let mut new = std::mem::take(&mut cross[finger]);
        new.extend(std::mem::take(&mut press_ticks[finger]).into_iter().map(|mut b| {
            b[1] = pad;
            b
        }));
        if let Some(t) = ticks[finger].filter(|_| new.is_empty() && haptic_queue_empty(pulse)) {
            new.push(t);
        }
        if let Some(bump) = area_haptic_pulses(&new, pulse, min_secs, dt) {
            play_haptic_bump(collector_sigs, &pads, &dev_id, ["touch1", "touch2"][finger], bump);
        }
    }

    // Publish button pins. We OWN each targeted pin: assert true when any card
    // is active, else write the released value only if upstream doesn't already
    // emit it (matches the Remapper release rule so passthrough stays intact).
    for (pin, on) in &button_on {
        // A MIDI pin is typed, carries the card's levels and is marked
        // produced — the Remapper's rules, shared.
        if flexinput_core::midi::is_midi_pin(pin) {
            let state = if *on { CardMidi::On } else { CardMidi::Off };
            publish_card_midi(&key, pin, state, card_levels_for(&cards, pin), collector_sigs);
            continue;
        }
        let sig_type = automap::ALL_PINS.iter()
            .find(|ap| ap.id == pin.as_str())
            .map(|ap| ap.signal_type).unwrap_or(SignalType::Bool);
        if *on {
            let sig = match sig_type {
                SignalType::Float => Signal::Float(1.0),
                SignalType::Int   => Signal::Int(1),
                SignalType::Vec2  => continue,
                _                 => Signal::Bool(true),
            };
            collector_sigs.set_pin(&key, &pin, sig);
        } else {
            // Upstream already carries this pin (e.g. a real gamepad button) →
            // leave it to passthrough instead of forcing a released value.
            if read(pin).is_some() { continue; }
            let sig = match sig_type {
                SignalType::Float => Signal::Float(0.0),
                SignalType::Int   => Signal::Int(0),
                SignalType::Vec2  => continue,
                _                 => Signal::Bool(false),
            };
            collector_sigs.set_pin(&key, &pin, sig);
        }
    }

    // Publish the pressed triggers, the pad's own trigger still counting. Not
    // pressed, a trigger passes through from upstream.
    for (pin, v) in &triggers {
        let own = read(pin).map(|s| s.as_float()).unwrap_or(0.0);
        collector_sigs.set_pin(&key, pin, Signal::Float(v.max(own).clamp(0.0, 1.0)));
    }
    // Publish analog sticks (Vec2 authoritative + component floats). Only when a
    // finger is in the zone this frame; absent, the pin falls back to upstream so
    // the physical stick still passes through.
    for (stick, (dx, dy)) in stick_pushes {
        let e = sticks.entry(stick).or_insert((0.0, 0.0));
        *e = ((e.0 + dx).clamp(-1.0, 1.0), (e.1 + dy).clamp(-1.0, 1.0));
    }
    for (target, (x, y)) in &sticks {
        let (xp, yp) = match *target {
            "left_stick" => ("left_stick_x", "left_stick_y"),
            _            => ("right_stick_x", "right_stick_y"),
        };
        collector_sigs.set_pin(&key, &target, Signal::Vec2(Vec2::new(*x, *y)));
        collector_sigs.set_pin(&key, &xp, Signal::Float(*x));
        collector_sigs.set_pin(&key, &yp, Signal::Float(*y));
    }
    // Publish relative mouse delta (Vec2 authoritative + component floats) while
    // a finger drives it. Absent, the pins fall back to upstream.
    if mouse_active {
        collector_sigs.set_pin(&key, "mouse", Signal::Vec2(Vec2::new(mouse_dx, mouse_dy)));
        collector_sigs.set_pin(&key, "mouse_x", Signal::Float(mouse_dx));
        collector_sigs.set_pin(&key, "mouse_y", Signal::Float(mouse_dy));
    }
    // Publish analog scroll rate while a finger drives it; else fall back upstream.
    if scroll_active {
        collector_sigs.set_pin(&key, "scroll_x", Signal::Float(scroll_vx));
        collector_sigs.set_pin(&key, "scroll_y", Signal::Float(scroll_vy));
    }
    request_pad_actions(snap, &key, state.entry(uid).or_default(), collector_sigs);
}

