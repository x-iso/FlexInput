//! A mapping card reading a trackpad's press (a Steam Controller's,
//! `automap::TOUCH_PRESSURE_PINS`): the click it owns, and the ticks an analog
//! card gives through the press.
//!
//! The press runs over the sensor's whole range, and a card's curve and
//! threshold over all of it. Where the pad clicks (`TOUCH_CLICK_AT_PINS`, the
//! Calibration window's click force or the pad's own) is a point on it: where a
//! digital card without a threshold fires, and where a threshold starts out.
//!
//! While a card reads a pad's press, that pad's click is the cards': the pad
//! plays its click feedback, as the Calibration window sets it, as the press
//! passes each card's click point and comes back, and not where it clicks by
//! itself. A card's click point is its threshold; without one a digital card's
//! is the pad's own click (where it fires), and an analog card has none. An
//! analog card can also tick at each step of the press's depth.

use super::*;

/// An analog press card's ticks through the press: their strength, 0..1 (0 or
/// none = off); how many steps the press's depth is cut into; their softness,
/// 0..1 (0 = the pad's own click); and a curve of their strength over the
/// press, none for the same all the way.
pub const PRESS_TICK_KEY: &str = "press_tick";
pub const PRESS_STEPS_KEY: &str = "press_steps";
pub const PRESS_SOFT_KEY: &str = "press_soft";
pub const PRESS_TICK_CURVE_KEY: &str = "press_tick_curve";
pub const PRESS_STEPS_DEFAULT: f32 = 8.0;
pub const PRESS_STEPS_MIN: f32 = 2.0;
pub const PRESS_STEPS_MAX: f32 = 32.0;

/// The collector key a module tells a pad its press cards on (`{this}{device}`):
/// pins [`OWN_PINS`] (1 while a card reads that pad's press) and [`PASSED_PINS`]
/// (how many click points the press is past), summed over cards and modules.
pub(crate) const FEEDBACK_PAD_PRESS: &str = "feedback_pad_press:";
pub(crate) const OWN_PINS: [&str; 2] = ["own_l", "own_r"];
pub(crate) const PASSED_PINS: [&str; 2] = ["passed_l", "passed_r"];

/// How far back under a click point the press has to come to let go of it: this
/// share of the point, and at least [`RELEASE_MIN`] of the range, so a press
/// resting on it doesn't buzz.
const RELEASE_SHARE: f32 = 0.15;
const RELEASE_MIN: f32 = 0.02;
/// How far back past a step the press has to come to tick it again, as a share
/// of a step.
const STEP_HYSTERESIS: f32 = 0.25;
/// Each pad's own click, as it reads on the bus: left, right.
const PAD_CLICKS: [&[&str]; 2] = [&["btn_touchpad"], &["btn_touchpad2", "btn_misc2"]];

/// Which pad's press a card input reads, 0 left (first) or 1 right (second): a
/// press pin, or in the Analog press mode a trackpad click, read as its press.
pub(crate) fn press_side(pin: &str, analog: bool) -> Option<usize> {
    let of = |p: &str| automap::TOUCH_PRESSURE_PINS.iter().position(|q| *q == p);
    of(pin).or_else(|| if analog { automap::click_pressure_pin(pin).and_then(of) } else { None })
}

/// A pad's own click, held, on the bus.
pub(crate) fn pad_clicked(upstream: &PinSigs, side: usize) -> bool {
    PAD_CLICKS[side].iter().any(|p| upstream.get(p).is_some_and(|s| s.as_bool()))
}

/// An analog press card's ticks, as its keys set them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PressTicks {
    pub strength: f32,
    pub steps: u32,
    pub soft: f32,
    pub curve: Vec<[f32; 2]>,
}

impl PressTicks {
    /// From a card; None while off.
    pub(crate) fn read(card: &Value) -> Option<PressTicks> {
        let num = |k: &str| card.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
        let strength = num(PRESS_TICK_KEY).unwrap_or(0.0).clamp(0.0, 1.0);
        (strength > 0.0).then(|| PressTicks {
            strength,
            steps: num(PRESS_STEPS_KEY).unwrap_or(PRESS_STEPS_DEFAULT)
                .clamp(PRESS_STEPS_MIN, PRESS_STEPS_MAX).round() as u32,
            soft: num(PRESS_SOFT_KEY).unwrap_or(0.0).clamp(0.0, 1.0),
            curve: card.get(PRESS_TICK_CURVE_KEY).and_then(|v| v.as_array()).map(|a| {
                a.iter().filter_map(|p| {
                    let q = p.as_array()?;
                    Some([q.first()?.as_f64()? as f32, q.get(1)?.as_f64()? as f32])
                }).collect()
            }).unwrap_or_default(),
        })
    }

    /// A tick at press `p`: its strength along the curve, at the set softness,
    /// on pad `pad` (+1, as [`play_haptic_bump`] takes it).
    pub(crate) fn bump(&self, p: f32, pad: f32) -> [f32; HAPTIC_BUMP] {
        let along = if self.curve.len() >= 2 { sample_curve(&self.curve, p.clamp(0.0, 1.0), &[]).clamp(0.0, 1.0) } else { 1.0 };
        TickSet { strength: self.strength * along, density: 0.0, soft: self.soft }.bump(pad)
    }
}

/// Where a card's click point is, this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ClickPoint {
    /// An analog card without a threshold: none.
    None,
    /// A digital card without a threshold: the pad's own click, held or not.
    Pad(bool),
    /// A threshold, `at`, and the card's (shaped) value it compares.
    At { value: f32, at: f32 },
}

/// What one module's press cards keep between ticks: each card's click point
/// passed or not and the steps its ticks have passed, keyed by (card list, card
/// index), and the pulses of a module with no haptic queue of its own.
#[derive(Default)]
pub struct PadPressState {
    cards: HashMap<(u8, usize), CardPress>,
    pulses: [Vec<f32>; 2],
}

#[derive(Default, Clone, Copy, Debug)]
struct CardPress {
    past: bool,
    steps: u32,
}

/// One tick of a module's press cards: what they own and pass on each pad, and
/// the ticks due. Built card by card ([`PadPress::card`]), then published
/// ([`PadPress::publish`]).
#[derive(Default)]
pub(crate) struct PadPress {
    own: [bool; 2],
    passed: [u32; 2],
    /// Each pad's ticks due, at their strength and softness, pad unset (0).
    pub ticks: [Vec<[f32; HAPTIC_BUMP]>; 2],
    seen: HashMap<(u8, usize), CardPress>,
}

impl PadPress {
    /// One card reading pad `side`'s press `p` (0..1, the sensor's whole range),
    /// with a finger on that pad or not: its click point, and its ticks if it's
    /// an analog card with them on.
    pub(crate) fn card(
        &mut self,
        st: &PadPressState,
        key: (u8, usize),
        side: usize,
        p: f32,
        touched: bool,
        click: ClickPoint,
        ticks: Option<&PressTicks>,
    ) {
        let mut c = st.cards.get(&key).copied().unwrap_or_default();
        self.own[side] = true;
        c.past = match click {
            ClickPoint::None => false,
            ClickPoint::Pad(down) => down,
            ClickPoint::At { value, at } if c.past => value >= at - (at * RELEASE_SHARE).max(RELEASE_MIN),
            ClickPoint::At { value, at } => value >= at,
        };
        if c.past {
            self.passed[side] += 1;
        }
        // The press's depth in steps: a tick for each one passed, either way. A
        // finger lifting starts it over without a sound.
        match ticks.filter(|_| touched) {
            Some(t) => {
                let n = t.steps.max(2);
                let at = p.clamp(0.0, 1.0) * n as f32;
                let mut crossed = 0;
                while c.steps + 1 < n && at >= (c.steps + 1) as f32 {
                    c.steps += 1;
                    crossed += 1;
                }
                while c.steps > 0 && at < c.steps as f32 - STEP_HYSTERESIS {
                    c.steps -= 1;
                    crossed += 1;
                }
                for _ in 0..crossed.min(HAPTIC_QUEUE) {
                    self.ticks[side].push(t.bump(p, 0.0));
                }
            }
            None => c.steps = 0,
        }
        self.seen.insert(key, c);
    }

    /// Keep this tick's cards (a card gone forgets its state) and tell each pad
    /// whose press a card read what it owns and passes. `pads`: the devices behind
    /// the module that report that press. Returns the ticks due.
    pub(crate) fn publish(
        self,
        st: &mut PadPressState,
        pads: [Vec<&str>; 2],
        collector_sigs: &mut BusMap,
    ) -> [Vec<[f32; HAPTIC_BUMP]>; 2] {
        st.cards = self.seen;
        for side in 0..2 {
            if !self.own[side] {
                continue;
            }
            let passed = self.passed[side] as f32;
            for pad in &pads[side] {
                let key = format!("{FEEDBACK_PAD_PRESS}{pad}");
                collector_sigs.set_pin(&key, OWN_PINS[side], Signal::Float(1.0));
                collector_sigs.merge_pin(&key, PASSED_PINS[side], Signal::Float(passed),
                    |cur| *cur = Signal::Float(cur.as_float() + passed));
            }
        }
        self.ticks
    }
}

/// The devices behind a node that report pad `side`'s press: its upstream pads
/// and its own, those carrying the press pin; else its own.
pub(crate) fn press_pads<'a>(snap: &'a NodeSnap, dev_id: &'a str, dev_sigs: &BusMap, side: usize) -> Vec<&'a str> {
    let pin = automap::TOUCH_PRESSURE_PINS[side];
    let mut out: Vec<&str> = Vec::new();
    for d in haptic_pads(snap).into_iter().chain((!dev_id.is_empty()).then_some(dev_id)) {
        if dev_sigs.get_pin(&d, &pin).is_some() && !out.contains(&d) {
            out.push(d);
        }
    }
    if out.is_empty() && !dev_id.is_empty() {
        out.push(dev_id);
    }
    out
}

/// Ticks out on a module with no haptic queue of its own (a Remapper): each pad's
/// one after another, on its click pin, the first of `pads`.
pub(crate) fn play_press_ticks(
    st: &mut PadPressState,
    ticks: [Vec<[f32; HAPTIC_BUMP]>; 2],
    pads: &[Vec<&str>; 2],
    collector_sigs: &mut BusMap,
    dt: f32,
) {
    let min_secs = haptic_min_secs();
    for (side, mut new) in ticks.into_iter().enumerate() {
        let pulse = &mut st.pulses[side];
        if pulse.len() < HAPTIC_PULSE_SLOTS {
            pulse.resize(HAPTIC_PULSE_SLOTS, 0.0);
        }
        for b in &mut new {
            b[1] = 1.0;
        }
        if let Some(bump) = area_haptic_pulses(&new, pulse, min_secs, dt) {
            play_haptic_bump(collector_sigs, &pads[side], "", ["touch1", "touch2"][side], bump);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks(steps: u32) -> PressTicks {
        PressTicks { strength: 0.5, steps, soft: 0.0, curve: Vec::new() }
    }

    /// A threshold passes as the press reaches it and lets go a little under it;
    /// a pad's own click passes while held; an analog card without one never.
    #[test]
    fn a_click_point_passes_at_its_threshold_and_lets_go_under_it() {
        let mut st = PadPressState::default();
        let mut passed = |p: f32, click: ClickPoint| {
            let mut pass = PadPress::default();
            pass.card(&st, (0, 0), 0, p, true, click, None);
            let n = pass.passed[0];
            st.cards = pass.seen;
            n
        };
        let at = |v: f32| ClickPoint::At { value: v, at: 0.5 };
        assert_eq!(passed(0.49, at(0.49)), 0);
        assert_eq!(passed(0.5, at(0.5)), 1);
        assert_eq!(passed(0.45, at(0.45)), 1, "resting just under: still past");
        assert_eq!(passed(0.42, at(0.42)), 0, "back under the release");
        assert_eq!(passed(0.3, ClickPoint::Pad(true)), 1);
        assert_eq!(passed(0.9, ClickPoint::None), 0);
    }

    /// The press ticks once per step passed, either way, with a little room at
    /// each step, and a lift starts it over without a tick.
    #[test]
    fn the_press_ticks_once_per_step_either_way() {
        let mut st = PadPressState::default();
        let t = ticks(4);
        let mut run = |p: f32, touched: bool| {
            let mut pass = PadPress::default();
            pass.card(&st, (0, 0), 1, p, touched, ClickPoint::None, Some(&t));
            st.cards = pass.seen;
            pass.ticks[1].len()
        };
        assert_eq!(run(0.2, true), 0);
        assert_eq!(run(0.26, true), 1, "past a quarter");
        assert_eq!(run(0.24, true), 0, "a hair back: no tick");
        assert_eq!(run(0.8, true), 2, "two more steps at once");
        assert_eq!(run(1.0, true), 0, "the top is no step");
        assert_eq!(run(0.6, true), 1, "back past three quarters");
        assert_eq!(run(0.0, false), 0, "lifted: quiet");
        assert_eq!(run(0.3, true), 1, "and it starts over");
    }

    /// The strength follows the curve over the press; softness makes a tone.
    #[test]
    fn a_tick_takes_its_strength_from_the_curve() {
        let mut t = ticks(8);
        t.curve = vec![[0.0, 0.2], [1.0, 1.0]];
        assert!((t.bump(0.5, 1.0)[0] - 0.3).abs() < 1e-5, "{:?}", t.bump(0.5, 1.0));
        assert_eq!(t.bump(0.5, 1.0)[2], 0.0, "no softness: the pad's own click");
        t.soft = 0.4;
        let b = t.bump(1.0, 1.0);
        assert!((b[0] - 0.5).abs() < 1e-5 && b[2] > 0.0 && (b[4] - 0.4).abs() < 1e-6, "{b:?}");
        let card = serde_json::json!({ PRESS_TICK_KEY: 0.0 });
        assert_eq!(PressTicks::read(&card), None, "off");
        let card = serde_json::json!({ PRESS_TICK_KEY: 0.7, PRESS_STEPS_KEY: 100 });
        assert_eq!(PressTicks::read(&card).map(|t| t.steps), Some(PRESS_STEPS_MAX as u32));
    }

    /// A card's click point and ownership reach every pad that reports that press,
    /// summed over the cards; a pad nobody reads gets nothing.
    #[test]
    fn press_cards_tell_their_pad() {
        let mut st = PadPressState::default();
        let mut pass = PadPress::default();
        pass.card(&st, (0, 0), 0, 0.6, true, ClickPoint::At { value: 0.6, at: 0.4 }, None);
        pass.card(&st, (0, 1), 0, 0.6, true, ClickPoint::Pad(true), None);
        let mut sigs = BusMap::default();
        let _ = pass.publish(&mut st, [vec!["pad"], vec!["pad"]], &mut sigs);
        let key = format!("{FEEDBACK_PAD_PRESS}pad");
        assert_eq!(sigs.get_pin(&key, &OWN_PINS[0]), Some(&Signal::Float(1.0)));
        assert_eq!(sigs.get_pin(&key, &PASSED_PINS[0]), Some(&Signal::Float(2.0)));
        assert_eq!(sigs.get_pin(&key, &OWN_PINS[1]), None);
        assert_eq!(st.cards.len(), 2);
    }
}
