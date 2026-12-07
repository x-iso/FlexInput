//! The Area Mapper evaluator: one XY pair of an AutoMap bus laid onto the
//! cells of one or more LAYERS — each an [`AreaLayout`] with its own cards —
//! every cell driving its mapping cards. All layers act together on the same
//! point (an outer-ring layer can hold Shift whichever way the stick points).
//!
//! The node hands its bus on under `collector:{uid}` like the AutoMap curves,
//! with the picked pair consumed (zeroed) unless `area_pass_source` is on, and
//! the cards' outputs written over it.
//!
//! A cell's WEIGHT is its share of the point: 1 inside it, 0 outside, and in
//! between across a gradient border, where the border's curve shapes the fade.
//! Analog outputs (stick directions, triggers) take the weight. Digital outputs
//! follow the gradient that governs the cell (see [`CellWeight::governor`]):
//! PWM with the cells taking turns (Alternate) or on their own clocks
//! (Independent), a tap train, or a threshold. An ANALOG layer ignores its
//! borders and turns the stick's deflection into key pulses on its direction
//! cells. It mixes by DIRECTION (`AreaLayout::analog_moves`: steer between a
//! key and the diagonal, the push is how much of the time either holds) or
//! PER KEY (`AreaLayout::analog_shares`: each key its own axis). It pulses
//! SMOOTH (error diffusion: every press and gap at least the minimum, as many
//! as the share allows, debt paid back at once) or at a FIXED PWM period.
//!
//! A cell can also give a HAPTIC as the point crosses its border, played on the
//! pad under the input: that trackpad, or that side's grip motor for a stick. Pads
//! without those actuators get a short rumble (`automap::FEEDBACK_PAIRS`).
//!
//! [`AreaLayout`]: flexinput_core::area::AreaLayout
//! [`CellWeight::governor`]: flexinput_core::area::CellWeight

use super::*;
use flexinput_core::area::{AnalogTune, AreaLayout, CellWeight, DigitalMode, Gradient, Phase, Shape};

/// Stable module id.
pub const AREA_MAPPER_ID: &str = "module.area_mapper";
/// The XY pair the node reads: `left_stick`, `right_stick`, `touch1`, `touch2`.
pub const AREA_INPUT_PARAM: &str = "area_input";
/// The loaded layer's layout, as [`AreaLayout::to_value`].
pub const AREA_LAYOUT_PARAM: &str = "area_layout";
/// Keep the picked pair on the passthrough bus instead of consuming it.
pub const AREA_PASS_SOURCE_PARAM: &str = "area_pass_source";
/// The loaded layer's cell ids that only count while the input is touched.
pub const AREA_TOUCH_CELLS_PARAM: &str = "area_touch_cells";
/// Every layer, each an object holding [`AREA_LAYER_KEYS`]. Absent on a node
/// with one layer, which lives in the loaded keys alone.
pub const AREA_LAYERS_PARAM: &str = "area_layers";
/// Which layer's data sits in the loaded keys (the one being edited); the
/// other layers are read from [`AREA_LAYERS_PARAM`].
pub const AREA_LAYER_LOADED_PARAM: &str = "_area_layer_loaded";
/// The loaded layer's colour, `[r, g, b, a]`.
pub const AREA_LAYER_COLOR_PARAM: &str = "area_layer_color";
/// The loaded layer is an analog layer (see the module docs).
pub const AREA_LAYER_ANALOG_PARAM: &str = "area_layer_analog";
/// The loaded analog layer's PWM period, ms (Fixed pulses).
pub const AREA_LAYER_MS_PARAM: &str = "area_layer_ms";
/// The loaded analog layer's mix: `direction` or `keys`.
pub const AREA_LAYER_MIX_PARAM: &str = "area_layer_mix";
/// The loaded analog layer's pulses: `smooth` or `pwm` (fixed period).
pub const AREA_LAYER_PULSE_PARAM: &str = "area_layer_pulse";
/// The loaded analog layer's shortest press or gap, ms (Smooth pulses).
pub const AREA_LAYER_HOLD_PARAM: &str = "area_layer_hold_ms";
/// The loaded analog layer's model of the game's acceleration: ms from
/// standing to full speed (Smooth pulses; 0 = the game moves at once).
pub const AREA_LAYER_RAMP_PARAM: &str = "area_layer_ramp_ms";
/// The loaded analog layer's full-push radius (0..1): beyond it the push is
/// full, a stable zone for holding the keys.
pub const AREA_LAYER_FULL_PARAM: &str = "area_layer_full";
/// The loaded analog layer's midpoint: the push (0..1) that holds half the
/// time (0.5 = linear).
pub const AREA_LAYER_MID_PARAM: &str = "area_layer_mid";
/// The keys a layer carries: the loaded layer under these params, every
/// layer under the same names inside its [`AREA_LAYERS_PARAM`] object.
pub const AREA_LAYER_KEYS: &[&str] = &[
    AREA_LAYOUT_PARAM, "zone_meta", AREA_TOUCH_CELLS_PARAM,
    AREA_LAYER_COLOR_PARAM, AREA_LAYER_ANALOG_PARAM, AREA_LAYER_MS_PARAM,
    AREA_LAYER_MIX_PARAM, AREA_LAYER_PULSE_PARAM, AREA_LAYER_HOLD_PARAM,
    AREA_LAYER_RAMP_PARAM, AREA_LAYER_FULL_PARAM, AREA_LAYER_MID_PARAM,
    AREA_CELL_HAPTICS_PARAM,
];
/// The loaded layer's cells that give a haptic as their border is crossed, as
/// `{ "<cell id>": CellHaptic }`.
pub const AREA_CELL_HAPTICS_PARAM: &str = "area_cell_haptics";
/// One press mode for every card (`area_press_*` then rule them all).
pub const AREA_PRESS_LOCK_PARAM: &str = "area_press_lock";
pub const AREA_PRESS_MODE_PARAM: &str = "area_press_mode";
pub const AREA_PRESS_MS_PARAM: &str = "area_press_ms";
pub const AREA_PRESS_HOLD_PARAM: &str = "area_press_hold";
pub const AREA_PRESS_TURBO_PARAM: &str = "area_press_turbo";
/// The press modes the global setting offers, in its menu's order.
pub const AREA_PRESS_MODES: &[&str] = &["down", "short", "long", "double", "on_press", "on_release"];
/// Default analog-layer PWM period.
pub const AREA_ANALOG_MS_DEFAULT: f32 = 50.0;
/// Default analog-layer shortest press: two frames at 60 fps, so a game that
/// reads keys once a frame sees every press.
pub const AREA_ANALOG_HOLD_DEFAULT: f32 = 34.0;
/// Default analog-layer full-push radius.
pub const AREA_ANALOG_FULL_DEFAULT: f32 = 0.95;
/// The live mirror tags each cell with its layer as `layer * AREA_LAYER_STRIDE + id`.
pub const AREA_LAYER_STRIDE: u32 = 4096;

/// Card trigger tokens.
pub const AREA_TRIG_IN: &str = "area_in";
pub const AREA_TRIG_ENTER: &str = "area_enter";
pub const AREA_TRIG_LEAVE: &str = "area_leave";

/// A full-share cell at full deflection drives the mouse at this velocity
/// (times the card's `mouse_speed`) — the Touch Zones gain, so the two feel
/// alike against the same sink sensitivity.
const AREA_MOUSE_BASE: f32 = 0.03;

/// What a touchpad's point gives a cell's whole-stick and mouse outputs:
/// `relative` (the point where it is, the default), `touchpad` (the finger's
/// motion, as Touch Zones' Touchpad mode) or `trackball` (touchpad, and the
/// motion rolls on after a lift, slowing by [`AREA_FRICTION_PARAM`]). A stick
/// input always gives the point.
pub const AREA_MOTION_PARAM: &str = "area_motion";
pub const AREA_MOTIONS: &[&str] = &["relative", "touchpad", "trackball"];
/// Trackball mode's friction (`TRACKBALL_FRICTION_*`).
pub const AREA_FRICTION_PARAM: &str = "area_friction";
/// Touchpad and Trackball modes' haptic ticks as the finger and the ball go:
/// their strength, 0..1, 0 (or none) for off; how many go a pad's width
/// (`TRACKBALL_TICK_DENSITY_*`); and their softness, 0..1 (0 = the pad's own
/// click, see [`TickSet`]).
pub const AREA_TICK_PARAM: &str = "area_tick";
pub const AREA_TICK_DENSITY_PARAM: &str = "area_tick_density";
pub const AREA_TICK_SOFT_PARAM: &str = "area_tick_soft";
/// Touchpad motion on a whole stick: what Touch Zones' Touchpad mode gives it.
const AREA_MOTION_STICK_GAIN: f32 = 8.0;
/// The motion's state: `[down, last x, last y, motion x, y, ball (BALL_SLOTS),
/// gains: mouse x, mouse y, left stick, right stick, travel toward the next tick,
/// the pad the ticks play on (+1), the flick (FLICK_SLOTS)]`.
const AREA_MOTION_BALL: usize = 5;
const AREA_MOTION_GAINS: usize = AREA_MOTION_BALL + BALL_SLOTS;
const AREA_MOTION_TRAVEL: usize = AREA_MOTION_GAINS + 4;
const AREA_MOTION_PAD: usize = AREA_MOTION_TRAVEL + 1;
const AREA_MOTION_FLICK: usize = AREA_MOTION_PAD + 1;
const AREA_MOTION_SLOTS: usize = AREA_MOTION_FLICK + FLICK_SLOTS;

/// A cell's click: how strong, 0..1, and optionally its own shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellHaptic {
    pub strength: f32,
    pub tone: Option<CellTone>,
}

/// What a cell's click plays: pitch in Hz, length in ms, softness 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellTone {
    pub hz: f32,
    pub ms: f32,
    pub soft: f32,
}

impl CellHaptic {
    /// 0.16.6 stored a plain strength, which still reads as a click with no tone.
    pub fn from_value(v: &Value) -> Option<Self> {
        if let Some(strength) = v.as_f64() {
            return Some(Self { strength: strength as f32, tone: None });
        }
        let num = |k: &str| v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
        let tone = num("hz").map(|hz| CellTone {
            hz,
            ms: num("ms").unwrap_or(automap::PAD_CLICK_MS),
            soft: num("soft").unwrap_or(0.0),
        });
        Some(Self { strength: num("s")?, tone })
    }

    pub fn to_value(self) -> Value {
        match self.tone {
            Some(t) => serde_json::json!({ "s": self.strength, "hz": t.hz, "ms": t.ms, "soft": t.soft }),
            None => serde_json::json!({ "s": self.strength }),
        }
    }
}

/// A `{ "<zone id>": CellHaptic }` param read as a table, the way every module that
/// offers border-cross haptics stores one: the Area Mapper's cells, a Touch Zones pad's
/// zones, a Menu ring's zones. A zone id with nothing readable on it has no haptic.
pub fn zone_haptics(v: Option<&Value>) -> HashMap<u32, CellHaptic> {
    v.and_then(|v| v.as_object().cloned())
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.parse().ok()?, CellHaptic::from_value(v)?))).collect())
        .unwrap_or_default()
}

/// The XY pairs an Area Mapper can read, in the header's order.
pub const AREA_INPUTS: &[&str] = &["left_stick", "right_stick", "touch1", "touch2"];

/// The loaded layer's layout: the stored one, else the default circle.
pub fn area_layout_of(params: &HashMap<String, Value>) -> AreaLayout {
    params.get(AREA_LAYOUT_PARAM).and_then(AreaLayout::from_value)
        .unwrap_or_else(|| AreaLayout::default_for(Shape::Circle))
}

/// One layer as the evaluator needs it.
pub struct AreaLayerSpec {
    pub layout: AreaLayout,
    pub touch_cells: HashSet<u32>,
    /// Cell id → its border-cross haptic.
    pub haptics: HashMap<u32, CellHaptic>,
    pub analog: bool,
    pub analog_ms: f32,
    /// Mix by direction (else per key).
    pub by_direction: bool,
    /// Smooth pulses (else a fixed PWM period).
    pub smooth: bool,
    pub hold_ms: f32,
    pub ramp_ms: f32,
    pub tune: AnalogTune,
}

impl AreaLayerSpec {
    fn read(get: impl Fn(&str) -> Option<Value>) -> AreaLayerSpec {
        AreaLayerSpec {
            layout: get(AREA_LAYOUT_PARAM).as_ref().and_then(AreaLayout::from_value)
                .unwrap_or_else(|| AreaLayout::default_for(Shape::Circle)),
            touch_cells: get(AREA_TOUCH_CELLS_PARAM).and_then(|v| v.as_array().cloned())
                .map(|a| a.iter().filter_map(|v| v.as_u64().map(|i| i as u32)).collect())
                .unwrap_or_default(),
            haptics: zone_haptics(get(AREA_CELL_HAPTICS_PARAM).as_ref()),
            analog: get(AREA_LAYER_ANALOG_PARAM).and_then(|v| v.as_bool()).unwrap_or(false),
            analog_ms: get(AREA_LAYER_MS_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
                .unwrap_or(AREA_ANALOG_MS_DEFAULT).max(1.0),
            by_direction: get(AREA_LAYER_MIX_PARAM).and_then(|v| v.as_str().map(|s| s != "keys")).unwrap_or(true),
            smooth: get(AREA_LAYER_PULSE_PARAM).and_then(|v| v.as_str().map(|s| s != "pwm")).unwrap_or(true),
            hold_ms: get(AREA_LAYER_HOLD_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
                .unwrap_or(AREA_ANALOG_HOLD_DEFAULT).max(1.0),
            ramp_ms: get(AREA_LAYER_RAMP_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
                .unwrap_or(0.0).max(0.0),
            tune: AnalogTune {
                full: get(AREA_LAYER_FULL_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
                    .unwrap_or(AREA_ANALOG_FULL_DEFAULT).clamp(0.05, 1.0),
                mid: get(AREA_LAYER_MID_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
                    .unwrap_or(0.5).clamp(0.05, 0.95),
            },
        }
    }
}

/// Every layer, in order: the loaded one from the loaded keys, the rest from
/// their stored copies.
pub fn area_layers_of(params: &HashMap<String, Value>) -> Vec<AreaLayerSpec> {
    let from_params = || AreaLayerSpec::read(|k| params.get(k).cloned());
    let Some(stored) = params.get(AREA_LAYERS_PARAM).and_then(|v| v.as_array()).filter(|a| !a.is_empty()) else {
        return vec![from_params()];
    };
    let loaded = params.get(AREA_LAYER_LOADED_PARAM).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    stored.iter().enumerate().map(|(k, l)| {
        if k == loaded { from_params() } else { AreaLayerSpec::read(|key| l.get(key).cloned()) }
    }).collect()
}

/// The touch flag that gates a picked input: a touchpad point's `_active`, a
/// stick's capacitive `_touch` (a pin no backend publishes yet).
pub fn area_touch_pin(input: &str) -> String {
    if input.starts_with("touch") { format!("{input}_active") } else { format!("{input}_touch") }
}

/// How far the point has to get from where the last border was crossed before
/// it crosses another (centred units, the area is 2 across): a finger or stick at
/// rest on a border, its reading wobbling, gives one bump and not a buzz, while a
/// swipe over rings as thin as this gives one bump per ring.
pub(crate) const HAPTIC_HYSTERESIS: f32 = 0.02;
/// The point's path from one tick to the next is walked in steps this long, so a
/// fast swipe that jumps over several thin rings between two touch reports
/// crosses each of them.
const HAPTIC_PATH_STEP: f32 = HAPTIC_HYSTERESIS * 0.5;
/// The most steps one tick's path is walked in.
const HAPTIC_PATH_STEPS_MAX: usize = 128;
/// How long a lone haptic's pin stays up: enough for a rumble motor to answer.
pub(crate) const HAPTIC_PULSE_SECS: f32 = 0.04;
/// With more bumps waiting, a pin stays up and then down at least this long, and
/// at least a period and a half of the output rate, so every pad sees each one.
const HAPTIC_PULSE_MIN_SECS: f32 = 0.003;
/// Bumps that may wait to go out: past this, a swipe's bumps come faster than
/// the pin can carry them and the extra ones are dropped, so the bumps can lag
/// the finger by a few periods at most.
pub(crate) const HAPTIC_QUEUE: usize = 4;
/// One bump: `[strength, pad, hz, ms, soft]`.
pub(crate) const HAPTIC_BUMP: usize = 5;
/// The bumps going out: `[phase, time in it, the bump up (HAPTIC_BUMP), waiting,
/// the waiting bumps (HAPTIC_QUEUE × HAPTIC_BUMP)]`.
pub(crate) const HAPTIC_PULSE_SLOTS: usize = 2 + HAPTIC_BUMP + 1 + HAPTIC_QUEUE * HAPTIC_BUMP;
/// State per layer for [`area_border_crossings`].
pub(crate) const HAPTIC_LAYER_SLOTS: usize = 6;

/// The node's state in `NodeState::aux_f32`, laid out so that editing the layout moves
/// none of it: the bumps going out at the node's own fixed address, then the touchpad's
/// motion, then one crossing block per layer, then the layers' PWM phases - the only part
/// whose size follows the layout, its cell ids included. A block that sits after a
/// variable one reads the bytes the block before it left, and a pulse phase out of range
/// there leaves the node mute: deleting a cell is what shifts them.
pub(crate) const PULSE_AT: usize = 0;
pub(crate) const MOTION_AT: usize = PULSE_AT + HAPTIC_PULSE_SLOTS;
pub(crate) const CROSS_AT: usize = MOTION_AT + AREA_MOTION_SLOTS;
/// Where the layers' PWM phase blocks start: after the crossing blocks.
pub(crate) fn pwm_at(layers: usize) -> usize {
    CROSS_AT + layers * HAPTIC_LAYER_SLOTS
}

/// The pin a haptic plays on for this input.
pub(crate) fn area_haptic_pin(input: &str) -> &'static str {
    match input {
        "touch1" => "tp_l_click",
        "touch2" => "tp_r_click",
        "right_stick" => "grip_r_click",
        _ => "grip_l_click",
    }
}

/// Which of the pads behind the node a crossing belongs to: behind a Combiner
/// there can be several, and `_automap_device_id` only names the first. The one
/// with a finger on that touchpad, or the one pushing that stick furthest.
pub(crate) fn area_haptic_pad(devs: &[&str], input: &str, dev_sigs: &BusMap) -> Option<usize> {
    if input.starts_with("touch") {
        let active = area_touch_pin(input);
        return devs.iter().position(|d| dev_sigs.get_pin(d, &active).is_some_and(|s| s.as_bool()));
    }
    let (x, y) = (format!("{input}_x"), format!("{input}_y"));
    let push = |d: &str| {
        let axis = |pin: &str| dev_sigs.get_pin(&d, &pin).map_or(0.0, |s| s.as_float());
        axis(&x).hypot(axis(&y))
    };
    (0..devs.len()).max_by(|a, b| push(devs[*a]).total_cmp(&push(devs[*b])))
}

/// Follow one layer's hard cell along the point's path: every `(from, to)` border
/// it crossed since the last tick, in order. The path is walked in short steps, so
/// a point that jumped over cells crosses each of them; a crossing counts once the
/// point is [`HAPTIC_HYSTERESIS`] from where the last one was (or from where the
/// finger landed), so a reading wobbling on a border gives nothing more, and a
/// crossing it held back is counted once the point gets that far. A finger landing
/// or lifting crosses nothing. `locate` is the cell under a centred point, None
/// for none. `st` is `[following, cell + 1 (0 = none), last point x, y, last
/// crossing x, y]`, zeroed to start.
pub(crate) fn area_border_crossings(
    point: Option<Vec2>,
    locate: impl Fn(f32, f32) -> Option<u32>,
    st: &mut [f32],
) -> Vec<(u32, u32)> {
    let Some(p) = point else {
        st.fill(0.0);
        return Vec::new();
    };
    let code = |x: f32, y: f32| locate(x, y).map_or(0.0, |c| c as f32 + 1.0);
    if st[0] == 0.0 {
        st.copy_from_slice(&[1.0, code(p.x, p.y), p.x, p.y, p.x, p.y]);
        return Vec::new();
    }
    let (q, spot) = (Vec2::new(st[2], st[3]), Vec2::new(st[4], st[5]));
    let path = p - q;
    let len = path.length();
    // Standing still crosses nothing new: neither the cell nor the distance from
    // the last crossing has changed.
    if len <= 0.0 {
        return Vec::new();
    }
    let steps = ((len / HAPTIC_PATH_STEP).ceil() as usize).clamp(1, HAPTIC_PATH_STEPS_MAX);
    let (mut cell, mut spot) = (st[1], spot);
    let mut out = Vec::new();
    for k in 1..=steps {
        let s = q + path * (k as f32 / steps as f32);
        let c = code(s.x, s.y);
        if c == cell || (s - spot).length() < HAPTIC_HYSTERESIS {
            continue;
        }
        if cell > 0.0 && c > 0.0 {
            out.push((cell as u32 - 1, c as u32 - 1));
        }
        cell = c;
        spot = s;
    }
    st.copy_from_slice(&[1.0, cell, p.x, p.y, spot.x, spot.y]);
    out
}

/// The bumps going out on a haptic's pin, one after another: each holds the pin
/// up, then down, long enough for every pad to see it rise again for the next. A
/// lone bump stays up [`HAPTIC_PULSE_SECS`]; with more waiting it gives way after
/// `min_secs`. `new` are this tick's bumps, queued behind any waiting (past
/// [`HAPTIC_QUEUE`] they're dropped). `st` is the [`HAPTIC_PULSE_SLOTS`] block,
/// zeroed to start. Returns the bump up this tick.
pub(crate) fn area_haptic_pulses(
    new: &[[f32; HAPTIC_BUMP]],
    st: &mut [f32],
    min_secs: f32,
    dt: f32,
) -> Option<[f32; HAPTIC_BUMP]> {
    const IDLE: f32 = 0.0;
    const UP: f32 = 1.0;
    const DOWN: f32 = 2.0;
    let (head, queue) = st.split_at_mut(2 + HAPTIC_BUMP + 1);
    let waiting = &mut head[2 + HAPTIC_BUMP];
    for bump in new {
        let n = *waiting as usize;
        if n < HAPTIC_QUEUE {
            queue[n * HAPTIC_BUMP..(n + 1) * HAPTIC_BUMP].copy_from_slice(bump);
            *waiting = (n + 1) as f32;
        }
    }
    let more = *waiting > 0.0;
    match head[0] {
        UP => {
            head[1] += dt;
            if head[1] >= HAPTIC_PULSE_SECS || (more && head[1] >= min_secs) {
                head[0] = DOWN;
                head[1] = 0.0;
            }
        }
        DOWN => {
            head[1] += dt;
            if head[1] >= min_secs {
                head[0] = IDLE;
            }
        }
        // A phase that is none of the three is state someone else left in the block:
        // start over, rather than sit in it with bumps queued and the pin never up.
        _ => head[0] = IDLE,
    }
    if head[0] == IDLE && more {
        head[2..2 + HAPTIC_BUMP].copy_from_slice(&queue[..HAPTIC_BUMP]);
        queue.copy_within(HAPTIC_BUMP.., 0);
        head[2 + HAPTIC_BUMP] -= 1.0;
        head[0] = UP;
        head[1] = 0.0;
    }
    (head[0] == UP).then(|| {
        let mut bump = [0.0; HAPTIC_BUMP];
        bump.copy_from_slice(&head[2..2 + HAPTIC_BUMP]);
        bump
    })
}

/// How a Touchpad / Trackball motion ticks: strength 0..1 (0 = off), ticks a pad
/// width, softness 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TickSet {
    pub strength: f32,
    pub density: f32,
    pub soft: f32,
}

impl TickSet {
    /// From its three numbers as stored, each missing one its default; None while
    /// off.
    pub(crate) fn read(strength: Option<f64>, density: Option<f64>, soft: Option<f64>) -> Option<TickSet> {
        let strength = strength.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
        (strength > 0.0).then(|| TickSet {
            strength,
            density: density.map_or(TRACKBALL_TICK_DENSITY_DEFAULT, |d| d as f32)
                .clamp(TRACKBALL_TICK_DENSITY_MIN, TRACKBALL_TICK_DENSITY_MAX),
            soft: soft.unwrap_or(0.0).clamp(0.0, 1.0) as f32,
        })
    }

    /// The bump a tick plays on pad `pad` (+1): the pad's own click, or with any
    /// softness a tone at the pad click's pitch and length, faded in and out by it.
    pub(crate) fn bump(self, pad: f32) -> [f32; HAPTIC_BUMP] {
        if self.soft > 0.0 {
            [self.strength, pad, automap::PAD_CLICK_HZ, automap::PAD_CLICK_MS, self.soft]
        } else {
            [self.strength, pad, 0.0, 0.0, 0.0]
        }
    }
}

/// No bump is waiting in an [`area_haptic_pulses`] block: a trackball tick goes
/// in only then, so the ticks never lag the motion.
pub(crate) fn haptic_queue_empty(st: &[f32]) -> bool {
    st[2 + HAPTIC_BUMP] == 0.0
}

/// The upstream pads a node's haptics may go to (`_upstream_device_ids`).
pub(crate) fn haptic_pads(snap: &NodeSnap) -> Vec<&str> {
    snap.params.get("_upstream_device_ids")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

/// Put the bump up this tick on `input`'s haptic pin of a pad: `pad` in the bump
/// is its place in `pads` + 1, 0 (or one gone) for `fallback`, the node's own.
/// No pitch = no tone of its own.
pub(crate) fn play_haptic_bump(
    collector_sigs: &mut BusMap,
    pads: &[&str],
    fallback: &str,
    input: &str,
    [strength, pad, hz, ms, soft]: [f32; HAPTIC_BUMP],
) {
    let pad = (pad as usize).checked_sub(1).and_then(|i| pads.get(i).copied()).unwrap_or(fallback);
    if pad.is_empty() {
        return;
    }
    let target = format!("{FEEDBACK_INJECT}{pad}");
    let sig = Signal::Float(strength);
    let click = area_haptic_pin(input);
    collector_sigs.merge_pin(&target, click, sig, |cur| *cur = combine_signals(*cur, sig));
    if hz > 0.0 {
        if let Some((_, pins)) = automap::CLICK_TONE_PINS.iter().find(|(c, _)| *c == click) {
            let key = format!("{FEEDBACK_CLICK_TONE}{pad}");
            for (pin, v) in pins.iter().zip([hz, ms, soft]) {
                collector_sigs.set_pin(&key, pin, Signal::Float(v));
            }
        }
    }
}

/// Up and down for a period and a half of the output rate at least, so that
/// every send catches a haptic pin's level at least once each way.
pub(crate) fn haptic_min_secs() -> f32 {
    (1.5 / crate::thread::current_output_rate() as f32).max(HAPTIC_PULSE_MIN_SECS)
}

/// A gradient's crossfade through its curve (linear without one).
fn shape_fade(g: &Gradient, t: f32) -> f32 {
    shape_mag(&g.curve, t)
}

/// Error-diffusion pulsing: of several states, each owed its share of the
/// time (`targets`, summing to 1), hold one; once it has been held `min_hold`
/// seconds, switch to the state most owed. Every press and gap lasts at least
/// `min_hold` (a game reading keys once a frame sees each one), they come as
/// often as that allows, and time owed is paid back as soon as it can be, so a
/// change of push shows at once instead of at the next period. A state whose
/// target drops to nothing lets go at once. `st` is `[current, lock left,
/// owed per state…]`, zeroed to start; returns the state held.
pub(crate) fn smooth_pick(targets: &[f32], st: &mut [f32], min_hold: f32, dt: f32) -> usize {
    let k = targets.len();
    let mut cur = st[0] as usize;
    if cur >= k {
        cur = 0;
    }
    let lim = min_hold.max(dt) * 2.0;
    let owed = &mut st[2..2 + k];
    for (o, t) in owed.iter_mut().zip(targets) {
        *o += t * dt;
        // Nothing is owed a state nobody wants any more.
        if *t <= 0.0 {
            *o = o.min(0.0);
        }
    }
    owed[cur] -= dt;
    for o in owed.iter_mut() {
        *o = o.clamp(-lim, lim);
    }
    st[1] -= dt;
    if st[1] <= 0.0 || targets[cur] <= 0.0 {
        let owed = &st[2..2 + k];
        let mut best = cur;
        for i in 0..k {
            if targets[i] > 0.0 && (targets[best] <= 0.0 || owed[i] > owed[best]) {
                best = i;
            }
        }
        if best != cur {
            cur = best;
            st[1] = min_hold;
        }
    }
    st[0] = cur as f32;
    cur
}

/// One key pulsed against a model of the game's acceleration: the game's
/// speed `v` climbs while the key is down and falls while it is up, taking
/// `ramp` seconds end to end; the key goes down while the model runs short of
/// `target` (plus what it has run short so far) and up while it runs over —
/// each press and gap at least `min_hold`. So the game's own smoothing does
/// the averaging and the presses hold its speed at the push, instead of
/// stopping and starting. `st` is `[down, lock left, owed, v]`, zeroed to
/// start; returns whether the key is down.
pub(crate) fn ramp_pick(target: f32, st: &mut [f32], min_hold: f32, ramp: f32, dt: f32) -> bool {
    let down = st[0] > 0.5;
    let step = dt / ramp.max(1e-4);
    st[3] = if down { (st[3] + step).min(1.0) } else { (st[3] - step).max(0.0) };
    let lim = ramp * 0.25;
    st[2] = (st[2] + (target - st[3]) * dt).clamp(-lim, lim);
    st[1] -= dt;
    let want = if target <= 0.0 {
        false
    } else if target >= 1.0 {
        true
    } else {
        (target - st[3]) + st[2] / ramp.max(1e-4) > 0.0
    };
    if want != down && (st[1] <= 0.0 || target <= 0.0 || target >= 1.0) {
        st[0] = if want { 1.0 } else { 0.0 };
        st[1] = min_hold;
    }
    st[0] > 0.5
}

/// An analog layer's shares and key gates this tick. `slots` is the layer's
/// state block (see [`analog_block`]).
fn analog_layer(
    spec: &AreaLayerSpec,
    point: Option<Vec2>,
    gated: &dyn Fn(u32) -> bool,
    slots: &mut [f32],
    dt: f32,
) -> (Vec<CellWeight>, HashMap<u32, bool>) {
    let layout = &spec.layout;
    let ids = analog_ids(layout);
    let mut digital = HashMap::new();
    let Some(p) = point else {
        slots.fill(0.0);
        return (Vec::new(), digital);
    };
    let (phase, rest) = slots.split_at_mut(1);
    let (per_cell, dir_st) = rest.split_at_mut(4 * ids);
    let hold = spec.hold_ms / 1000.0;
    let ramp = spec.ramp_ms / 1000.0;
    let period = (spec.analog_ms / 1000.0).max(0.001);
    let modelled = spec.smooth && ramp > 0.0;

    // The shares, and for a direction mix its moves.
    let (weights, band_moves): (Vec<CellWeight>, Option<(usize, Vec<flexinput_core::area::AnalogMove>)>) =
        if spec.by_direction {
            let (band, mut moves) = layout.analog_moves(p.x, p.y, &spec.tune);
            for m in &mut moves {
                m.ids.retain(|id| !gated(*id));
            }
            // Each cell's share is the time it is held, across the moves it is in.
            let mut weights: Vec<CellWeight> = Vec::new();
            for m in &moves {
                for &id in &m.ids {
                    match weights.iter_mut().find(|c| c.id == id) {
                        Some(c) => c.weight += m.share,
                        None => {
                            let index = layout.bands[band].cells.iter().position(|c| *c == id).unwrap_or(0);
                            weights.push(CellWeight { band, index, id, weight: m.share, governor: None });
                        }
                    }
                }
            }
            for c in &mut weights {
                c.weight = c.weight.min(1.0);
            }
            (weights, Some((band, moves)))
        } else {
            let w = layout.analog_shares(p.x, p.y, &spec.tune).into_iter().filter(|c| !gated(c.id)).collect();
            (w, None)
        };

    match band_moves.filter(|_| !modelled) {
        // Per key: each cell on its own (fixed PWM, smooth, or against the
        // game's ramp — a ramp also takes a direction mix's per-key shares).
        None => {
            for c in &weights {
                let st = &mut per_cell[4 * c.id as usize..4 * c.id as usize + 4];
                let on = if modelled {
                    ramp_pick(c.weight, st, hold, ramp, dt)
                } else {
                    c.weight >= 1.0 - 1e-6 || if spec.smooth {
                        smooth_pick(&[1.0 - c.weight, c.weight], st, hold, dt) == 1
                    } else {
                        analog_digital_pulse(c.weight, spec.analog_ms, true, false, &mut st[..1], dt)
                    }
                };
                digital.insert(c.id, on);
            }
            // A cell that lost its share starts over next time (a modelled
            // one keeps its speed running down).
            for id in 0..ids {
                if !digital.contains_key(&(id as u32)) {
                    let st = &mut per_cell[4 * id..4 * id + 4];
                    if modelled && st[3] > 0.0 {
                        ramp_pick(0.0, st, hold, ramp, dt);
                    } else {
                        st.fill(0.0);
                    }
                }
            }
            phase[0] = 0.0;
            dir_st.fill(0.0);
        }
        Some((band, moves)) => {
            per_cell.fill(0.0);
            // The state starts over in another band (its slots mean other cells).
            let k = layout.analog_slot_count();
            let (tag, st) = dir_st.split_first_mut().expect("analog block");
            if *tag != (band + 1) as f32 {
                st.fill(0.0);
                *tag = (band + 1) as f32;
            }
            let held: Vec<u32> = if spec.smooth {
                let mut targets = vec![0.0f32; k];
                for m in &moves {
                    if m.slot < k {
                        targets[m.slot] += m.share;
                    }
                }
                let s = smooth_pick(&targets, &mut st[..2 + k], hold, dt);
                moves.iter().find(|m| m.slot == s).map(|m| m.ids.clone()).unwrap_or_default()
            } else {
                // One period: each move in turn for its share, nothing last.
                let mut t = phase[0] + dt;
                if t >= period { t -= period * (t / period).floor(); }
                phase[0] = t;
                let at = t / period;
                let mut cum = 0.0f32;
                let mut held = Vec::new();
                for m in &moves {
                    if at >= cum && at < cum + m.share {
                        held = m.ids.clone();
                        break;
                    }
                    cum += m.share;
                }
                held
            };
            for c in &weights {
                digital.insert(c.id, held.contains(&c.id));
            }
        }
    }
    (weights, digital)
}

/// Cell slots an analog layer keeps state for (its highest id + 1).
fn analog_ids(layout: &AreaLayout) -> usize {
    layout.cell_ids().into_iter().max().unwrap_or(0) as usize + 1
}

/// An analog layer's state block: `[PWM phase][4 per cell id: per-key
/// pulses][band tag, current, lock, owed per move slot…]`.
fn analog_block(layout: &AreaLayout) -> usize {
    1 + 4 * analog_ids(layout) + 1 + 2 + layout.analog_slot_count()
}

/// One layer's live state this tick.
struct LayerLive {
    weights: Vec<CellWeight>,
    hard: Option<u32>,
    digital: HashMap<u32, bool>,
}

/// Evaluate an Area Mapper node — shared by the top-level and sub-patch loops.
///
/// Returns the live mirror the body draws from (beyond the one real AutoMap
/// port, so the UI reads it by position): `[0]` None (the AutoMap port),
/// `[1]` the point as a centred Vec2 (+Y up) or None when there is none (a
/// lifted finger), `[2..]` one `Vec2(layer * AREA_LAYER_STRIDE + cell id,
/// weight)` per cell with a share.
pub(crate) fn eval_area_mapper_node(
    snap: &NodeSnap,
    uid: usize,
    dev_sigs: &BusMap,
    collector_sigs: &mut BusMap,
    state: &mut HashMap<usize, NodeState>,
    dt: f32,
) -> Vec<Option<Signal>> {
    republish_bus_as_collector(snap, uid, dev_sigs, collector_sigs);
    let key = format!("collector:{uid}");
    let dev_id = snap.params.get("_automap_device_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let bus = |pin: &str, cs: &BusMap| -> Option<Signal> {
        cs.get_pin(&key, &pin).copied()
            .or_else(|| dev_sigs.get_pin(&dev_id, &pin).copied())
    };

    let input = snap.params.get(AREA_INPUT_PARAM).and_then(|v| v.as_str()).unwrap_or("left_stick");
    let layers = area_layers_of(&snap.params);
    let pass_source = snap.params.get(AREA_PASS_SOURCE_PARAM).and_then(|v| v.as_bool()).unwrap_or(false);
    let touchpad = input.starts_with("touch");
    let touched = bus(&area_touch_pin(input), collector_sigs).is_some_and(|s| s.as_bool());

    // ── The point, centred, +Y up. A touchpad has none while no finger is down.
    let point: Option<Vec2> = if touchpad {
        touched.then(|| {
            let (ux, uy) = flexinput_core::touchzones::pad_point_to_unit(
                bus(&format!("{input}_x"), collector_sigs).map(|s| s.as_float()).unwrap_or(0.0),
                bus(&format!("{input}_y"), collector_sigs).map(|s| s.as_float()).unwrap_or(0.0),
            );
            Vec2::new(ux * 2.0 - 1.0, 1.0 - uy * 2.0)
        })
    } else {
        Some(match bus(input, collector_sigs) {
            Some(Signal::Vec2(v)) => v,
            _ => Vec2::new(
                bus(&format!("{input}_x"), collector_sigs).map(|s| s.as_float()).unwrap_or(0.0),
                bus(&format!("{input}_y"), collector_sigs).map(|s| s.as_float()).unwrap_or(0.0),
            ),
        })
    };

    // ── Per layer: weights, the hard cell, and each cell's digital gate. State
    // per layer in NodeState.aux_f32: [base] the Alternate PWM phase, then one
    // phase slot per cell id (Independent PWM, tap trains, analog layers). Those
    // blocks are as wide as the layout's highest cell id, so they go last, past the
    // fixed blocks of [`PULSE_AT`]: cutting a cell must not move what counts a phase
    // of its own.
    let ns = state.entry(uid).or_insert_with(NodeState::default);
    let pwm_from = pwm_at(layers.len());
    if ns.aux_f32.len() < pwm_from {
        ns.aux_f32.resize(pwm_from, 0.0);
    }
    let mut base = pwm_from;
    let mut live: Vec<LayerLive> = Vec::with_capacity(layers.len());
    for spec in &layers {
        let layout = &spec.layout;
        let block = if spec.analog {
            analog_block(layout)
        } else {
            1 + layout.cell_ids().into_iter().max().unwrap_or(0) as usize + 1
        };
        if ns.aux_f32.len() < base + block {
            ns.aux_f32.resize(base + block, 0.0);
        }
        let slots = &mut ns.aux_f32[base..base + block];
        base += block;

        let gated = |id: u32| spec.touch_cells.contains(&id) && !touched;
        let hard: Option<u32> = point.map(|p| layout.locate_id(p.x, p.y)).filter(|id| !gated(*id));
        if spec.analog {
            let (weights, digital) = analog_layer(spec, point, &gated, slots, dt);
            live.push(LayerLive { weights, hard, digital });
            continue;
        }
        let weights: Vec<CellWeight> = point
            .map(|p| layout.weights(p.x, p.y, shape_fade))
            .unwrap_or_default()
            .into_iter()
            .filter(|c| !gated(c.id))
            .collect();

        let mut digital: HashMap<u32, bool> = HashMap::new();
        {
            let gradient_of = |c: &CellWeight| -> Option<&Gradient> {
                c.governor.and_then(|(r, _)| layout.border(r)).and_then(|b| b.gradient.as_ref())
            };
            // Alternate PWM: every cell governed by an Alternate PWM gradient
            // takes a turn within one shared period, for its weight's share, in
            // a fixed order — exactly one on at a time, so keys emulate a
            // direction.
            let alternating: Vec<&CellWeight> = weights.iter()
                .filter(|c| gradient_of(c).is_some_and(|g| g.digital == DigitalMode::Pwm && g.phase == Phase::Alternate))
                .collect();
            let alt_on: HashSet<u32> = if alternating.is_empty() {
                slots[0] = 0.0;
                HashSet::new()
            } else {
                let period = alternating.iter()
                    .filter_map(|c| gradient_of(c).map(|g| g.period_ms))
                    .fold(f32::INFINITY, f32::min) / 1000.0;
                let period = period.max(0.001);
                let mut phase = slots[0] + dt;
                if phase >= period { phase -= period * (phase / period).floor(); }
                slots[0] = phase;
                let at = phase / period;
                let mut cum = 0.0f32;
                let mut on = HashSet::new();
                for c in &alternating {
                    if at >= cum && at < cum + c.weight { on.insert(c.id); }
                    cum += c.weight;
                }
                on
            };
            for c in &weights {
                let on = match gradient_of(c) {
                    None => c.weight >= 0.5,
                    Some(_) if c.weight >= 1.0 - 1e-6 => true,
                    Some(g) => match g.digital {
                        DigitalMode::Threshold => c.weight >= g.threshold,
                        DigitalMode::Pwm if g.phase == Phase::Alternate => alt_on.contains(&c.id),
                        mode => {
                            let slot = 1 + c.id as usize;
                            analog_digital_pulse(c.weight, g.period_ms, mode == DigitalMode::Pwm, false,
                                &mut slots[slot..slot + 1], dt)
                        }
                    },
                };
                digital.insert(c.id, on);
            }
        }
        // A cell that lost its share restarts its own clock next time.
        for id in layout.cell_ids() {
            if !digital.contains_key(&id) {
                slots[1 + id as usize] = 0.0;
            }
        }
        live.push(LayerLive { weights, hard, digital });
    }

    // ── Touchpad motion (Touchpad / Trackball modes): the finger's movement as a
    // velocity for the cells' whole-stick and mouse outputs, the ball a Trackball
    // flick lets go, which carries on through the outputs that were moving as the
    // finger lifted, and the haptic ticks of their travel (played with the
    // borders' bumps below). State after the haptics'.
    let pads = haptic_pads(snap);
    let motion_mode = snap.params.get(AREA_MOTION_PARAM).and_then(|v| v.as_str())
        .filter(|m| touchpad && matches!(*m, "touchpad" | "trackball"));
    let trackball = motion_mode == Some("trackball");
    let friction = snap.params.get(AREA_FRICTION_PARAM).and_then(|v| v.as_f64()).map(|v| v as f32)
        .unwrap_or(TRACKBALL_FRICTION_DEFAULT);
    let num = |k: &str| snap.params.get(k).and_then(|v| v.as_f64());
    let ticks = TickSet::read(num(AREA_TICK_PARAM), num(AREA_TICK_DENSITY_PARAM), num(AREA_TICK_SOFT_PARAM));
    let motion_at = MOTION_AT;
    let mut motion: Option<Vec2> = None;
    let mut ball: Option<(Vec2, [f32; 4])> = None;
    // The tick due this tick.
    let mut tick: Option<[f32; HAPTIC_BUMP]> = None;
    if motion_mode.is_some() {
        if ns.aux_f32.len() < motion_at + AREA_MOTION_SLOTS {
            ns.aux_f32.resize(motion_at + AREA_MOTION_SLOTS, 0.0);
        }
        let st = &mut ns.aux_f32[motion_at..motion_at + AREA_MOTION_SLOTS];
        let mut travel = 0.0;
        match point {
            Some(p) => {
                // Landing: the motion starts still, and a rolling ball is caught.
                let landed = st[0] == 0.0;
                if landed {
                    st[..AREA_MOTION_GAINS].fill(0.0);
                    st[..3].copy_from_slice(&[1.0, p.x, p.y]);
                    st[AREA_MOTION_TRAVEL] = 0.0;
                }
                // The point is centred, 2 across: half its move is in pad widths.
                let moved = ((p.x - st[1]) * 0.5, (p.y - st[2]) * 0.5);
                st[1] = p.x;
                st[2] = p.y;
                let m = pad_motion(&mut st[3..5], moved, dt);
                flick_follow(&mut st[AREA_MOTION_FLICK..], (p.x * 0.5, p.y * 0.5), landed, dt);
                motion = Some(Vec2::new(m.0, m.1));
                travel = moved.0.hypot(moved.1);
                st[AREA_MOTION_PAD] = area_haptic_pad(&pads, input, dev_sigs).map_or(0.0, |i| i as f32 + 1.0);
            }
            None => {
                // Lifted: a Trackball flick lets its ball go.
                if st[0] != 0.0 && trackball {
                    let (head, flick) = st.split_at_mut(AREA_MOTION_FLICK);
                    trackball_let_go(&mut head[AREA_MOTION_BALL..AREA_MOTION_GAINS], flick);
                }
                st[0] = 0.0;
                st[3..5].fill(0.0);
                if trackball {
                    let mut gains = [0.0f32; 4];
                    gains.copy_from_slice(&st[AREA_MOTION_GAINS..AREA_MOTION_TRAVEL]);
                    if let Some(b) = trackball_roll(&mut st[AREA_MOTION_BALL..AREA_MOTION_GAINS], friction, dt) {
                        travel = motion_travel(b, dt);
                        ball = Some((Vec2::new(b.0, b.1), gains));
                    }
                } else {
                    st[AREA_MOTION_BALL..AREA_MOTION_GAINS].fill(0.0);
                }
            }
        }
        // Ticks whether or not a cell takes the motion: an Area Mapper can be there
        // only for its haptics, the touchpad passing on.
        if let Some(t) = ticks.filter(|t| trackball_tick(&mut st[AREA_MOTION_TRAVEL], travel, t.density)) {
            tick = Some(t.bump(st[AREA_MOTION_PAD]));
        }
    }

    // ── Border-cross haptics. Each layer's path through its cells at [`CROSS_AT`], the
    // bumps going out at [`PULSE_AT`], both at addresses the layout cannot move. A
    // crossing takes the haptic of the cell it enters, else of the one it leaves; every
    // border the point crossed gives its own bump, however fast. A bump's pad is fixed as
    // it is queued: it stops being "the one touched" if the finger lifts mid-pulse. No
    // pitch = no tone of its own. The bumps go out after the cards, whose press ticks
    // queue behind them; the motion's tick goes in when nothing else is waiting, so it
    // never lags the motion.
    let mut bumps: Vec<[f32; HAPTIC_BUMP]> = Vec::new();
    {
        let (fixed, _) = ns.aux_f32.split_at_mut(pwm_from);
        let (_, crossings) = fixed.split_at_mut(CROSS_AT);
        for (spec, st) in layers.iter().zip(crossings.chunks_mut(HAPTIC_LAYER_SLOTS)) {
            let gated = |id: u32| spec.touch_cells.contains(&id) && !touched;
            let locate = |x: f32, y: f32| Some(spec.layout.locate_id(x, y)).filter(|id| !gated(*id));
            for (from, to) in area_border_crossings(point, locate, st) {
                if let Some(h) = spec.haptics.get(&to).or_else(|| spec.haptics.get(&from)) {
                    let pad = area_haptic_pad(&pads, input, dev_sigs).map_or(0.0, |i| i as f32 + 1.0);
                    let [hz, ms, soft] = h.tone.map_or([0.0; 3], |t| [t.hz, t.ms, t.soft]);
                    bumps.push([h.strength.clamp(0.0, 1.0), pad, hz, ms, soft]);
                }
            }
        }
    }

    // What each output takes of the motion this tick: mouse x, mouse y, left
    // stick, right stick — kept while the finger is down for a ball to roll on.
    let mut motion_gains = [0.0f32; 4];

    // One press mode for all cards, when locked.
    let press_lock = snap.params.get(AREA_PRESS_LOCK_PARAM).and_then(|v| v.as_bool()).unwrap_or(false);
    let global_press = serde_json::json!({
        "mode": snap.params.get(AREA_PRESS_MODE_PARAM).and_then(|v| v.as_str()).unwrap_or("down"),
        "window_ms": snap.params.get(AREA_PRESS_MS_PARAM).and_then(|v| v.as_f64()).unwrap_or(200.0),
        "sustain": snap.params.get(AREA_PRESS_HOLD_PARAM).and_then(|v| v.as_bool()).unwrap_or(false),
        "turbo": snap.params.get(AREA_PRESS_TURBO_PARAM).and_then(|v| v.as_bool()).unwrap_or(false),
    });

    // A trackpad's press, on a pad that reports one, for cards that go by it; and
    // what those cards keep (`pad_press`): reading it, a card owns that pad's click.
    let pad_press: Option<f32> = touched
        .then(|| bus(&format!("{input}_pressure"), collector_sigs))
        .flatten()
        .map(|s| s.as_float().clamp(0.0, 1.0));
    let input_side = match input { "touch1" => Some(0), "touch2" => Some(1), _ => None };
    let mut press_st = ns.pad_press.take();
    let mut press_pass = PadPress::default();

    // ── Cards ──
    let cards = snap.params.get("zone_maps").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]);
    let mut button_on: HashMap<String, bool> = HashMap::new();
    let mut axis_acc: HashMap<&'static str, f32> = HashMap::new();
    let mut mouse: Option<Vec2> = None;
    let mut scroll: Option<Vec2> = None;
    for (i, card) in cards.iter().enumerate() {
        let z = card.get("z").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        // The card's layer (the card list's "field").
        let Some(lay) = live.get(card.get("f").and_then(|v| v.as_u64()).unwrap_or(0) as usize) else { continue };
        let trigger = card.get("in").and_then(|v| v.as_array())
            .and_then(|a| a.first()).and_then(|v| v.as_str()).unwrap_or(AREA_TRIG_IN);
        let inside = lay.hard == Some(z);
        let press = PressParams::from_card(if press_lock { &global_press } else { card });
        let slots = press_state_get(ns, i);
        // Enter / Leave pulse for the card's window as the point crosses the
        // cell's hard border; In follows the cell's digital gate through the
        // card's press mode.
        let (held, analog) = match trigger {
            AREA_TRIG_ENTER | AREA_TRIG_LEAVE => {
                let mode = if trigger == AREA_TRIG_ENTER { PressMode::OnPress } else { PressMode::OnRelease };
                let held = apply_press_mode(inside, mode, press.window_ms, false, slots, dt);
                (held, if held { 1.0 } else { 0.0 })
            }
            _ => {
                let raw = lay.digital.get(&z).copied().unwrap_or(false);
                let share = lay.weights.iter().find(|c| c.id == z).map(|c| c.weight).unwrap_or(0.0);
                // "By press" (`by_press`): the press, through the card's curve,
                // scales its analog outputs, and with a threshold the cell fires
                // only once pressed that hard.
                let by_press = card.get("by_press").and_then(|v| v.as_bool()).unwrap_or(false);
                match pad_press.filter(|_| by_press) {
                    Some(p) => {
                        let shape = MappingShape::from_card(card);
                        let pressed = shape.shaped(p);
                        let raw = raw && shape.threshold.is_none_or(|t| pressed >= t);
                        // While the point is in its cell, it owns the pad's click:
                        // at its threshold, and its ticks through the press.
                        if let (Some(side), true) = (input_side, share > 0.0) {
                            let click = match shape.threshold {
                                Some(at) => ClickPoint::At { value: pressed, at },
                                None => ClickPoint::None,
                            };
                            let st = press_st.get_or_insert_with(Default::default);
                            press_pass.card(st, (0, i), side, p, true, click, PressTicks::read(card).as_ref());
                        }
                        (press.gate(raw, slots, dt), share * pressed)
                    }
                    None => (press.gate(raw, slots, dt), share),
                }
            }
        };
        // The buttons and macros on: all while the cell holds, or those the
        // card's timeline has on. (Its analog outputs follow the cell's share.)
        let outs: Vec<String> = card.get("out").and_then(|v| v.as_array()).into_iter().flatten()
            .filter_map(|v| v.as_str().map(String::from)).collect();
        let on_now: Vec<String> = card_outs_on(card, &outs, held, ns, 0, i, dt)
            .into_iter().cloned().collect();
        for p in outs.iter().map(String::as_str) {
            let held = on_now.iter().any(|o| o == p);
            if is_macro_style_target(p) {
                if held { merge_macro_scalar(collector_sigs, p, Signal::Bool(true)); }
                continue;
            }
            if let Some((axis, sign)) = analog_axis_for_cardinal(p) {
                if analog > 0.0 { *axis_acc.entry(axis).or_insert(0.0) += sign * analog; }
                continue;
            }
            if let Some(trigger_pin) = analog_trigger_out(p) {
                if analog > 0.0 { *axis_acc.entry(trigger_pin).or_insert(0.0) += analog; }
                continue;
            }
            // The point itself, scaled by the cell's share: a whole stick gets
            // it as a stick, the mouse as a velocity, scroll as a rate — so a
            // cell can say "in here, the stick aims".
            let pt = point.filter(|_| analog > 0.0).map(|v| v * analog);
            // Touchpad / Trackball: the finger's motion instead, the card's speed
            // scaling it as Touch Zones' zone speed does.
            let speed = (card.get("mouse_speed").and_then(|s| s.as_f64()).unwrap_or(1.0) as f32).clamp(0.1, 10.0);
            match p {
                "left_stick" | "right_stick" => {
                    let v = match motion {
                        Some(m) => {
                            let g = analog * AREA_MOTION_STICK_GAIN * speed;
                            motion_gains[if p == "left_stick" { 2 } else { 3 }] += g;
                            Some(m * g).filter(|_| analog > 0.0)
                        }
                        None if motion_mode.is_some() => None,
                        None => pt,
                    };
                    if let Some(v) = v {
                        let (x, y) = if p == "left_stick" {
                            ("left_stick_x", "left_stick_y")
                        } else {
                            ("right_stick_x", "right_stick_y")
                        };
                        *axis_acc.entry(x).or_insert(0.0) += v.x;
                        *axis_acc.entry(y).or_insert(0.0) += v.y;
                    }
                    continue;
                }
                "mouse" | "mouse_x" | "mouse_y" => {
                    let v = match motion {
                        Some(m) => {
                            let g = analog * speed;
                            if p != "mouse_y" { motion_gains[0] += g; }
                            if p != "mouse_x" { motion_gains[1] += g; }
                            Some(m * g).filter(|_| analog > 0.0)
                        }
                        None if motion_mode.is_some() => None,
                        None => pt.map(|v| v * speed * AREA_MOUSE_BASE),
                    };
                    if let Some(v) = v {
                        let m = mouse.get_or_insert(Vec2::ZERO);
                        if p != "mouse_y" { m.x += v.x; }
                        if p != "mouse_x" { m.y += v.y; }
                    }
                    continue;
                }
                "scroll_x" | "scroll_y" => {
                    if let Some(v) = pt {
                        let s = scroll.get_or_insert(Vec2::ZERO);
                        if p == "scroll_x" { s.x += v.x; } else { s.y += v.y; }
                    }
                    continue;
                }
                _ => {}
            }
            let e = button_on.entry(p.to_string()).or_insert(false);
            *e = *e || held;
        }
    }

    // The motion's gains kept while the finger is down; a rolling ball carries on
    // through them.
    if motion.is_some() {
        ns.aux_f32[motion_at + AREA_MOTION_GAINS..motion_at + AREA_MOTION_TRAVEL].copy_from_slice(&motion_gains);
    }
    if let Some((b, [mx, my, ls, rs])) = ball {
        if mx > 0.0 || my > 0.0 {
            let m = mouse.get_or_insert(Vec2::ZERO);
            m.x += b.x * mx;
            m.y += b.y * my;
        }
        for (g, x, y) in [(ls, "left_stick_x", "left_stick_y"), (rs, "right_stick_x", "right_stick_y")] {
            if g > 0.0 {
                *axis_acc.entry(x).or_insert(0.0) += b.x * g;
                *axis_acc.entry(y).or_insert(0.0) += b.y * g;
            }
        }
    }

    // The press cards' pad told what they own and pass; then the haptics out, the
    // borders' bumps first, the press's ticks behind them, the motion's tick last.
    if let Some(mut st) = press_st {
        let press_to = [0, 1].map(|side| press_pads(snap, &dev_id, dev_sigs, side));
        let ticks = press_pass.publish(&mut st, press_to, collector_sigs);
        let pad = area_haptic_pad(&pads, input, dev_sigs).map_or(0.0, |i| i as f32 + 1.0);
        for side_ticks in ticks {
            bumps.extend(side_ticks.into_iter().map(|mut b| {
                b[1] = pad;
                b
            }));
        }
        ns.pad_press = Some(st);
    }
    {
        let pulse = &mut ns.aux_f32[PULSE_AT..PULSE_AT + HAPTIC_PULSE_SLOTS];
        if let Some(t) = tick.filter(|_| bumps.is_empty() && haptic_queue_empty(pulse)) {
            bumps.push(t);
        }
        if let Some(bump) = area_haptic_pulses(&bumps, pulse, haptic_min_secs(), dt) {
            play_haptic_bump(collector_sigs, &pads, &dev_id, input, bump);
        }
    }

    // ── Consume the picked pair on our own bus ──
    let mut sticks_touched: HashSet<&'static str> = HashSet::new();
    if !pass_source {
        match input {
            "left_stick" | "right_stick" => {
                let (v, x, y) = if input == "left_stick" {
                    ("left_stick", "left_stick_x", "left_stick_y")
                } else {
                    ("right_stick", "right_stick_x", "right_stick_y")
                };
                collector_sigs.set_pin(&key, &v, Signal::Vec2(Vec2::ZERO));
                collector_sigs.set_pin(&key, &x, Signal::Float(0.0));
                collector_sigs.set_pin(&key, &y, Signal::Float(0.0));
                sticks_touched.insert(v);
            }
            _ => {
                collector_sigs.set_pin(&key, &format!("{input}_active"), Signal::Bool(false));
                collector_sigs.set_pin(&key, &format!("{input}_x"), Signal::Float(0.0));
                collector_sigs.set_pin(&key, &format!("{input}_y"), Signal::Float(0.0));
            }
        }
    }

    // ── Publish card outputs ──
    for (pin, on) in &button_on {
        if flexinput_core::midi::is_midi_pin(pin) {
            let s = if *on { CardMidi::On } else { CardMidi::Off };
            publish_card_midi(&key, pin, s, card_levels_for(&cards, pin), collector_sigs);
            continue;
        }
        let sig_type = automap::ALL_PINS.iter().find(|ap| ap.id == pin.as_str())
            .map(|ap| ap.signal_type).unwrap_or(SignalType::Bool);
        let carried = collector_sigs.has_pin(&key, &pin);
        // Released and on the bus anyway → leave the passthrough value (a real
        // press of the same button still comes through). Released and NOT on
        // the bus → write it off, or a virtual sink latches the last press.
        if !*on && carried { continue; }
        let sig = match (sig_type, *on) {
            (SignalType::Vec2, _) => continue,
            (SignalType::Float, on) => Signal::Float(if on { 1.0 } else { 0.0 }),
            (SignalType::Int, on) => Signal::Int(on as i32),
            (_, on) => Signal::Bool(on),
        };
        collector_sigs.set_pin(&key, &pin, sig);
    }
    for (axis, v) in &axis_acc {
        let clamped = if matches!(*axis, "left_trigger" | "right_trigger") { v.clamp(0.0, 1.0) } else { v.clamp(-1.0, 1.0) };
        collector_sigs.set_pin(&key, &axis, Signal::Float(clamped));
        if let Some(vec_pin) = vec2_pin_for_axis(axis) {
            sticks_touched.insert(vec_pin);
        }
    }
    // Mouse and scroll only while a cell drives them; otherwise the bus's own
    // values pass.
    if let Some(m) = mouse {
        collector_sigs.set_pin(&key, "mouse", Signal::Vec2(m));
        collector_sigs.set_pin(&key, "mouse_x", Signal::Float(m.x));
        collector_sigs.set_pin(&key, "mouse_y", Signal::Float(m.y));
    }
    if let Some(s) = scroll {
        collector_sigs.set_pin(&key, "scroll_x", Signal::Float(s.x));
        collector_sigs.set_pin(&key, "scroll_y", Signal::Float(s.y));
    }
    // Keep each written stick's Vec2 and cardinal pins in step with its axes.
    for stick in sticks_touched {
        let (x, y) = (format!("{stick}_x"), format!("{stick}_y"));
        let ax = collector_sigs.get_pin(&key, &x).map(|s| s.as_float()).unwrap_or(0.0);
        let ay = collector_sigs.get_pin(&key, &y).map(|s| s.as_float()).unwrap_or(0.0);
        if stick != "dpad" {
            collector_sigs.set_pin(&key, &stick, Signal::Vec2(Vec2::new(ax, ay)));
        }
        let mut local: PinSigs = PinSigs::default();
        local.insert(x, Signal::Float(ax));
        local.insert(y, Signal::Float(ay));
        derive_stick_cardinals(&mut local);
        for (k, v) in local.iter() {
            if k.starts_with(stick) && (k.ends_with("_up") || k.ends_with("_down")
                || k.ends_with("_left") || k.ends_with("_right"))
            {
                collector_sigs.set_pin(&key, k, *v);
            }
        }
    }

    // ── Live mirror ──
    let mut out: Vec<Option<Signal>> = vec![None, point.map(Signal::Vec2)];
    for (k, l) in live.iter().enumerate() {
        let tag = k as u32 * AREA_LAYER_STRIDE;
        out.extend(l.weights.iter().map(|c| Some(Signal::Vec2(Vec2::new((tag + c.id) as f32, c.weight)))));
    }
    request_pad_actions(snap, &key, state.entry(uid).or_default(), collector_sigs);
    out
}
