//! The touchpad: a grid of buttons, a pair of relative sticks, or a mouse.
//!
//! ## Units
//!
//! JSM works in touchpad *points* — `TOUCH_STICK_RADIUS` defaults to 300 and
//! `TOUCHPAD_SENS` counts mouse movement per point — and those defaults were
//! chosen against a DualShock 4 / DualSense touchpad, which reports 1920 × 1080.
//! Our bus normalises a finger to -1..1 on each axis, so the two are bridged by
//! that same nominal size: a config carrying JSM's defaults feels the way it did
//! there. A pad with a differently sized touchpad is scaled to the same -1..1, so
//! a sweep across it is a sweep across this one — the honest choice, since nothing
//! on the bus says how many millimetres that was.
//!
//! The bus's touch y counts *up* the touchpad (top edge is +1), as a stick's and
//! the mouse's do — every pad's backend flips its sensor's downward count to get
//! there — so a drag carries straight across; only the grid, whose row 1 is the
//! top row, counts down from the top edge.

use super::analog::StickCfg;
// The trackball and its ticks, the same primitives the Area Mapper and Touch Zones
// drive a rolling pad with — reused, not re-invented.
use crate::eval::{
    flick_follow, motion_travel, trackball_let_go, trackball_roll, trackball_tick, BALL_SLOTS,
    FLICK_SLOTS, MOTION_PER_WIDTH_S, TRACKBALL_FRICTION_DEFAULT, TRACKBALL_FRICTION_MAX,
    TRACKBALL_FRICTION_MIN, TRACKBALL_TICK_DENSITY_DEFAULT, TRACKBALL_TICK_DENSITY_MAX,
    TRACKBALL_TICK_DENSITY_MIN,
};

/// The touchpad size JSM's own defaults were tuned against.
const NOMINAL_W: f32 = 1920.0;
const NOMINAL_H: f32 = 1080.0;

/// `TOUCHPAD_MODE`, and its per-pad variants `LEFT_TOUCHPAD_MODE` /
/// `RIGHT_TOUCHPAD_MODE`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// The touchpad is a grid of buttons plus a relative stick per finger.
    #[default]
    GridAndStick,
    /// A finger drags the mouse pointer.
    Mouse,
    /// The touchpad is handed to a virtual pad as a touchpad.
    PsTouchpad,
    /// `MIDI`: the first finger's place on the pad goes out as MIDI values, to
    /// `TOUCH_MIDI_X` / `TOUCH_MIDI_Y` — an XY pad for a synth.
    Midi,
    /// As `MOUSE`, and a flick — lifting while the finger is still moving — keeps the
    /// pointer rolling, slowing by the pad's friction: the Area Mapper's and Touch
    /// Zones' Trackball, on a pad of one's own. `TOUCHPAD_MODE = TRACKBALL 4` names
    /// the friction; left off, it is the same 3 the modules start a ball at.
    Trackball,
}

impl Mode {
    /// The mode's word, as the config writes it.
    pub fn word(self) -> &'static str {
        match self {
            Mode::GridAndStick => "GRID_AND_STICK",
            Mode::Mouse => "MOUSE",
            Mode::PsTouchpad => "PS_TOUCHPAD",
            Mode::Midi => "MIDI",
            Mode::Trackball => "TRACKBALL",
        }
    }

    /// The mode moves the pointer: a drag, a ball rolling after the lift, or both.
    pub fn moves_pointer(self) -> bool {
        matches!(self, Mode::Mouse | Mode::Trackball)
    }
}

/// Which of a pad's two haptics settings a number set belongs to: the press, or the
/// finger's travel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HapticsKind {
    /// `TOUCHPAD_HAPTICS_PRESS`: a tick as the pad is pressed harder, over the press
    /// depth — a mapping card's press ticks, on the pad's own actuator.
    Press,
    /// `TOUCHPAD_HAPTICS_TRACK`: a tick as the finger travels, from where it landed.
    Track,
}

/// One of a pad's haptics settings: the ticks it plays, how thick, how soft, and how
/// their strength runs over the press depth / the travel from where the finger landed.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct PadHaptics {
    /// `strength`: 0 to 1, 0 = off.
    pub strength: f32,
    /// The Press setting's ticks across the whole press, or the Track setting's ticks
    /// per pad width travelled.
    pub density: f32,
    /// `smoothness`: 0 to 1, how much of each tick fades in and out.
    pub soft: f32,
    /// `curve`, signed −1 to 1: 0 = every tick as strong as the last, positive lifts
    /// the far end of the press / travel, negative flips the ramp so the near end is
    /// the loud one.
    pub curve: f32,
}

impl PadHaptics {
    /// Ticks are set at all, on this pad?
    pub fn on(self) -> bool {
        self.strength > 0.0
    }

    /// The strength of the tick at `along` (0..1 through the press, or through the
    /// travel). `curve_scale` shapes the low-to-high ramp — positive makes the far
    /// end of it the loud one — and a negative `curve` runs that same ramp in
    /// reverse, so the near end is loud. 0 leaves every tick as strong as the last.
    pub fn strength_at(self, along: f32) -> f32 {
        if self.curve == 0.0 {
            return self.strength;
        }
        let x = along.clamp(0.0, 1.0);
        let ramp = if self.curve > 0.0 {
            crate::eval::curves::curve_scale(x, self.curve)
        } else {
            // The same shape read from the far end, so the ramp runs in reverse and
            // the near end is the loud one.
            1.0 - crate::eval::curves::curve_scale(x, -self.curve)
        };
        (self.strength * ramp).clamp(0.0, 1.0)
    }
}

/// One number of a pad's haptics settings, as the parser checks it, as the Tune panel
/// labels and drags it, and as a line that lacks it is filled in with: the same table
/// read three ways, as the adaptive trigger's `effect_params` is.
pub struct PadParam {
    pub name: &'static str,
    pub lo: f32,
    pub hi: f32,
    pub default: f32,
    pub integral: bool,
}

/// `pp`: a param row.
const fn pp(name: &'static str, lo: f32, hi: f32, default: f32, integral: bool) -> PadParam {
    PadParam { name, lo, hi, default, integral }
}

/// The four numbers of `TOUCHPAD_HAPTICS_PRESS` / `TOUCHPAD_HAPTICS_TRACK` (and their
/// `LEFT_` / `RIGHT_` variants), in the order the config writes them, with the
/// template values a line starts from. The second number means a tick per press step
/// on the Press setting and a tick per pad width on the Track one, so each names it
/// for what it does: the ranges are the modules' own.
pub fn pad_haptics_params(kind: HapticsKind) -> &'static [PadParam] {
    const PRESS: &[PadParam] = &[
        pp("strength", 0.0, 100.0, 60.0, true),
        pp("tick density", 2.0, 32.0, 8.0, true),
        pp("smoothness", 0.0, 100.0, 0.0, true),
        pp("curve", -100.0, 100.0, 0.0, true),
    ];
    const TRACK: &[PadParam] = &[
        pp("strength", 0.0, 100.0, 60.0, true),
        pp("tick density", TRACKBALL_TICK_DENSITY_MIN, TRACKBALL_TICK_DENSITY_MAX,
            TRACKBALL_TICK_DENSITY_DEFAULT, true),
        pp("smoothness", 0.0, 100.0, 0.0, true),
        pp("curve", -100.0, 100.0, 0.0, true),
    ];
    match kind {
        HapticsKind::Press => PRESS,
        HapticsKind::Track => TRACK,
    }
}

/// The one number `TOUCHPAD_MODE = TRACKBALL <friction>` takes: how fast the ball a
/// flick lets go dies away, in the Area Mapper's and Touch Zones' units — the same
/// table read by the parser, the Tune panel's fader and the fill-in, as the haptics
/// settings' is.
pub fn touchpad_mode_params() -> &'static [PadParam] {
    const BALL: &[PadParam] = &[
        pp("friction", TRACKBALL_FRICTION_MIN, TRACKBALL_FRICTION_MAX,
            TRACKBALL_FRICTION_DEFAULT, false),
    ];
    BALL
}

/// What the touch side of a config is configured with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    /// `TOUCHPAD_MODE` and its per-pad variants, [left, right]: 0 is the pad the bus
    /// calls `touch1` — the left trackpad of a Steam Controller — and 1 is `touch2`.
    /// The unprefixed line sets both, as it always did.
    pub modes: [Mode; 2],
    /// The friction each pad's Trackball ball slows by, from `TRACKBALL <friction>`:
    /// how fast the ball a flick lets go dies away, in the modules' units.
    pub friction: [f32; 2],
    /// `TOUCHPAD_HAPTICS_PRESS` and its per-pad variants: the ticks a press plays.
    pub press_haptics: [PadHaptics; 2],
    /// `TOUCHPAD_HAPTICS_TRACK` and its per-pad variants: the ticks a travelling
    /// finger plays.
    pub track_haptics: [PadHaptics; 2],
    /// `GRID_SIZE`: columns then rows. Their product is 1..=25, because the grid
    /// buttons are named `T1`…`T25`.
    pub grid: (u8, u8),
    /// `TOUCHPAD_SENS`: mouse counts per touchpad point.
    pub sens: (f32, f32),
    /// `TOUCH_STICK_RADIUS`: how far a finger travels, in points, for the touch
    /// stick to read full deflection.
    pub stick_radius: f32,
}

impl Settings {
    /// The mode of one pad: 0 left (`touch1`), 1 right (`touch2`).
    pub fn mode(&self, side: usize) -> Mode {
        self.modes[side]
    }

    /// Any pad in a mode matching `f`? The settings that take no pad name — publishing
    /// the pointer, claiming the touch pins — ask this.
    pub fn any_mode(&self, f: impl Fn(Mode) -> bool) -> bool {
        self.modes.iter().copied().any(f)
    }

    /// The first pad in a mode matching `f`, as 0/1.
    pub fn side_in(&self, f: impl Fn(Mode) -> bool) -> Option<usize> {
        (0..2).find(|i| f(self.modes[*i]))
    }

    /// A pad's friction, clamped to what a ball can be slowed by.
    pub fn friction(&self, side: usize) -> f32 {
        self.friction[side].clamp(TRACKBALL_FRICTION_MIN, TRACKBALL_FRICTION_MAX)
    }
}

impl Default for Settings {
    fn default() -> Self {
        // JSM's defaults: a 2x1 grid, no mouse scaling, 300-point stick radius; both
        // pads in the one mode, and no pad haptics until a line asks for them.
        Settings {
            modes: [Mode::default(); 2],
            friction: [TRACKBALL_FRICTION_DEFAULT; 2],
            press_haptics: [PadHaptics::default(); 2],
            track_haptics: [PadHaptics::default(); 2],
            grid: (2, 1),
            sens: (1.0, 1.0),
            stick_radius: 300.0,
        }
    }
}

/// One finger as the bus reports it: -1..1 on each axis, y up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Finger {
    pub active: bool,
    pub x: f32,
    pub y: f32,
}

/// What the touchpad produced this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out {
    /// The grid cell each finger is in, 1-based to match `T1`…`T25`.
    pub cells: [Option<u8>; 2],
    /// Each finger's touch stick, as a stick position (-1..1, y up).
    pub sticks: [(f32, f32); 2],
    /// Mouse movement for a pointer-moving mode, in the bus's pixels (y up).
    pub mouse: glam::Vec2,
    /// The haptic ticks each pad earned this tick, as `(strength, smoothness)`. The
    /// pad is this same index — 0 the left, 1 the right — and the caller plays them,
    /// since only it knows which device behind the node owns that pad.
    pub ticks: [Vec<(f32, f32)>; 2],
}

/// One finger's running state.
#[derive(Default, Clone, Copy)]
struct Run {
    was_down: bool,
    prev: (f32, f32),
    /// Where the touch stick has been dragged to, in touchpad points, y up.
    loc: (f32, f32),
    /// Where this touch landed, in bus units (-1..1, y up): a tracking tick's strength
    /// runs from here to a pad width away.
    from: (f32, f32),
    /// The travel banked toward the next tracking tick, in pad widths.
    travel: f32,
    /// The ball a flick lets go — `[vx, vy, rolling]` in pad widths a second, +Y up —
    /// and the flick it was thrown with, in the two disjoint halves `trackball_let_go`
    /// and `flick_follow` want them.
    ball_flick: [f32; BALL_SLOTS + FLICK_SLOTS],
}

/// The touch side's running state.
pub struct Touch {
    fingers: [Run; 2],
    /// The step of the press each pad last ticked at: a tick per step, pressing in and
    /// easing off, as a mapping card's press ticks do. -1 = nothing to tick from, so
    /// the step a touch lands in is not a tick.
    press_step: [i32; 2],
}

impl Default for Touch {
    fn default() -> Self {
        Touch { fingers: [Run::default(); 2], press_step: [-1, -1] }
    }
}

impl Touch {
    /// One tick of the touchpads. `two_pads` says the device has two of them (a Steam
    /// Controller), rather than one with two fingers on it: on a pad of its own each
    /// pointer-moving pad drives the pointer, while on a single pad JSM's rule stands —
    /// the first finger down is the pointer and a second finger is ignored.
    pub fn tick(
        &mut self,
        s: &Settings,
        fingers: [Finger; 2],
        touch_cfg: StickCfg,
        two_pads: bool,
        dt: f32,
    ) -> Out {
        let mut out = Out::default();
        // Columns times rows, kept inside what `T1`…`T25` can name. A config that
        // asks for more is told so when it compiles; this is the belt and braces.
        let cols = s.grid.0.clamp(1, 25) as f32;
        let rows = s.grid.1.clamp(1, 25) as f32;

        for i in 0..2 {
            let f = fingers[i];
            let mode = s.mode(i);
            let run = &mut self.fingers[i];

            if !f.active {
                // Lifting resets the stick to centre, so the next touch starts
                // wherever it lands rather than from where the last one ended.
                if run.was_down {
                    run.loc = (0.0, 0.0);
                    // A Trackball lets its ball go at the finger's flick, which is
                    // what keeps the pointer moving after the lift.
                    if mode == Mode::Trackball {
                        let (ball, flick) = run.ball_flick.split_at_mut(BALL_SLOTS);
                        trackball_let_go(ball, flick);
                    }
                }
                run.was_down = false;

                // A Trackball's ball rolls on after the lift, slowed by the pad's
                // friction, moving the pointer as it goes and ticking as it travels.
                if mode == Mode::Trackball {
                    let (ball, _) = run.ball_flick.split_at_mut(BALL_SLOTS);
                    if ball[2] != 0.0 {
                        if let Some((vx, vy)) = trackball_roll(ball, s.friction(i), dt) {
                            // The roll comes back on the motion's scale, so the pointer
                            // moves by as many pad widths as a finger going that fast
                            // moves — the same travel the ticks count below.
                            let (wx, wy) = (vx / MOTION_PER_WIDTH_S, vy / MOTION_PER_WIDTH_S);
                            out.mouse += glam::Vec2::new(
                                wx * dt * NOMINAL_W / 2.0 * s.sens.0,
                                wy * dt * NOMINAL_H / 2.0 * s.sens.1,
                            );
                            let h = s.track_haptics[i];
                            let moved = motion_travel((vx, vy), dt);
                            if h.on() && moved > 0.0 && trackball_tick(&mut run.travel, moved, h.density) {
                                // The ball is the tail of the gesture: it ticks at the
                                // far end of the curve, however that curve runs.
                                out.ticks[i].push((h.strength_at(1.0), h.soft));
                            }
                        }
                    } else {
                        run.travel = 0.0;
                    }
                } else {
                    run.travel = 0.0;
                }
                continue;
            }

            // How far the finger moved since last tick, in touchpad points, y up.
            let landed = !run.was_down;
            let (dx, dy) = if run.was_down {
                (
                    (f.x - run.prev.0) * NOMINAL_W / 2.0,
                    (f.y - run.prev.1) * NOMINAL_H / 2.0,
                )
            } else {
                // The tick a finger lands is not a drag — a first frame counted as
                // movement would jump the stick or the pointer by however far the
                // finger is from where the last one left off.
                (0.0, 0.0)
            };
            if landed {
                // A new touch starts its own travel, from where it landed.
                run.from = (f.x, f.y);
                run.travel = 0.0;
            }
            run.prev = (f.x, f.y);
            run.was_down = true;

            // Its tracking haptics: a tick every so often as the finger travels, its
            // strength running from where the finger landed to a pad width away.
            let h = s.track_haptics[i];
            if h.on() {
                // A pad width is the span of the bus's -1..1, so the points a finger
                // moved divide back by the nominal pad size to get it.
                let widths = ((dx / NOMINAL_W).powi(2) + (dy / NOMINAL_H).powi(2)).sqrt();
                let along = (((f.x - run.from.0).powi(2) + (f.y - run.from.1).powi(2)).sqrt() / 2.0)
                    .clamp(0.0, 1.0);
                if widths > 0.0 && trackball_tick(&mut run.travel, widths, h.density) {
                    out.ticks[i].push((h.strength_at(along), h.soft));
                }
            }

            match mode {
                Mode::GridAndStick => {
                    // The grid, from where the finger is: row 1 at the top, so
                    // rows count down from the top edge.
                    let px = ((f.x + 1.0) / 2.0).clamp(0.0, 1.0);
                    let py = ((1.0 - f.y) / 2.0).clamp(0.0, 1.0);
                    let col = ((px * cols).ceil() - 1.0).clamp(0.0, cols - 1.0);
                    let row = ((py * rows).ceil() - 1.0).clamp(0.0, rows - 1.0);
                    out.cells[i] = Some((row * cols + col) as u8 + 1);

                    // The stick, from how far the finger has been dragged.
                    run.loc.0 += dx;
                    run.loc.1 += dy;
                    let r = s.stick_radius.max(1e-6);
                    let mut sx = (run.loc.0 / r).clamp(-1.0, 1.0);
                    let mut sy = (run.loc.1 / r).clamp(-1.0, 1.0);
                    if touch_cfg.invert_x { sx = -sx; }
                    if touch_cfg.invert_y { sy = -sy; }
                    out.sticks[i] = (sx, sy);
                }
                Mode::Mouse => {
                    // JSM takes the first finger down and ignores the second, so
                    // resting a second finger doesn't double the pointer speed. Two
                    // pads are two pads: each drives the pointer on its own.
                    if i == 0 || two_pads || !fingers[0].active {
                        out.mouse = glam::Vec2::new(dx * s.sens.0, dy * s.sens.1);
                    }
                }
                Mode::Trackball => {
                    // As MOUSE while the finger is down, and the flick it may lift
                    // with is banked for the ball below.
                    if i == 0 || two_pads || !fingers[0].active {
                        out.mouse = glam::Vec2::new(dx * s.sens.0, dy * s.sens.1);
                        let (_, flick) = run.ball_flick.split_at_mut(BALL_SLOTS);
                        flick_follow(flick, (f.x, f.y), landed, dt);
                    }
                }
                // The pad's own touchpad passes through to a virtual pad, which is
                // what the bus already does with `touch1_*` — nothing to do here.
                // The finger's position is read straight off the bus by the
                // publish side; nothing here builds on it.
                Mode::PsTouchpad | Mode::Midi => {}
            }
        }
        out
    }

    /// `TOUCHPAD_HAPTICS_PRESS`'s tick for one pad, at this press depth (0..1 through
    /// the press): one tick per step, on the way in and on the way out, its strength
    /// along the curve the setting names. `on` = the pad is touched at all, so a press
    /// that starts from nothing gets no tick for the step it lands in.
    pub fn press_tick(&mut self, s: &Settings, side: usize, depth: f32, touched: bool) -> Option<(f32, f32)> {
        let h = s.press_haptics[side];
        if !h.on() {
            self.press_step[side] = -1;
            return None;
        }
        if !touched {
            self.press_step[side] = -1;
            return None;
        }
        let steps = h.density.clamp(2.0, 32.0).round() as i32;
        let step = ((depth.clamp(0.0, 1.0) * steps as f32).floor() as i32 + 1).min(steps);
        let last = self.press_step[side];
        self.press_step[side] = step;
        if last < 0 || step == last {
            return None;
        }
        Some((h.strength_at(depth), h.soft))
    }
}
