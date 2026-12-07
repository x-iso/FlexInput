//! Gyro warm-up at runtime: the per-device thermal state that decides which
//! gyro offset the engine subtracts.
//!
//! The UI owns the captures and their storage (see [`flexinput_core::warmup`]):
//! when a pad connects and its model has a capture, the calibration overlay
//! measures the pad's neutral state once, projects it onto the capture's
//! cold→warm segment, and [`register_warmup`] starts the pad with that state.
//! From then on this module keeps the estimate moving on its own:
//!
//! * [`warmup_tick`] runs every engine tick, in the gyro preprocessing pass
//!   where the raw triple is already in hand. Movement — the gyro past the
//!   capture's noise-floor gate, sticks past a tenth of travel, triggers
//!   past a fifth — marks the pad in hand, and [`ThermalState`] integrates
//!   toward warm; [`MOVE_HOLD_S`] of quiet integrates toward cold. The exact
//!   exponential step makes this frame-rate independent, and it survives a
//!   pad idle for an hour between ticks in one step.
//! * When the pad publishes a `temperature` pin (the IMU's own °C) and the
//!   capture measured a temperature span, the state reads off the sensor
//!   directly — the gyro bias IS a function of that temperature, so the pin
//!   is ground truth and the integrator stands down. Pads without the pin,
//!   and captures without temperatures, stay on the integrator.
//! * The returned offset, the cold→warm lerp at the new state, replaces the
//!   node's static `gyro_offset` for the tick — which is the whole point:
//!   a pad with a capture reads drift-free from its first minute, not only
//!   after the IMU has been warm long enough to settle at whatever the
//!   patch's calibration was taken at.
//!
//! A pad with no registered capture is untouched: the node's own
//! `gyro_offset` keeps applying. The override is per device id, lives only
//! as long as the process, and the UI drops it when the device disappears.
//!
//! This runs on the engine's preprocessing path only (see
//! `device_cal::preprocess_dev_sigs_into`). The UI's own raw-pad consumers —
//! gamepad navigation, the cursor, the 3D viewer, the phase tuner — read
//! gyro through `PadCalibration`, which keeps the static calibration.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use flexinput_core::warmup::{self as warmup_core, ThermalState, WarmupCapture, MOVE_HOLD_S};

/// One pad's live warm-up model: its capture, the thermal state it's at, and
/// the movement integrator that moves the state between put-downs.
#[derive(Clone, Debug)]
pub struct WarmupRuntime {
    capture: WarmupCapture,
    thermal: ThermalState,
    /// Seconds this pad has been registered (and ticking), for the movement
    /// hysteresis clock.
    clock: f64,
    /// `clock` at the last moving tick; far in the past at rest.
    last_move: f64,
    /// Cumulative seconds of active use while registered.
    active_secs: f64,
    /// The offset this model applied on its last tick. The Calibration
    /// window draws its scope with the SAME arithmetic the patch's output
    /// gets: with a live model that offset REPLACES the node's static one,
    /// and a scope showing raw-minus-static would read aligned while the
    /// output drifts — the divergence that made manual calibration look
    /// like it did nothing.
    last_offset: [f32; 3],
}

impl WarmupRuntime {
    fn new(capture: WarmupCapture, initial_state: f32) -> Self {
        Self {
            last_offset: capture.offset_at(initial_state),
            capture,
            thermal: ThermalState::new(initial_state, 0.0),
            clock: 0.0,
            // Never moved: a pad registered and then left alone cools, as it
            // does on the shelf.
            last_move: f64::MIN / 2.0,
            active_secs: 0.0,
        }
    }

    /// One engine tick: read the raw gyro triple, judge movement (the triple
    /// past the capture's gate, plus `extra` from sticks and triggers), move
    /// the thermal state, and return the offset to subtract now.
    ///
    /// When the pad reports a `temperature` pin and the capture measured a
    /// temperature span, the state reads off the sensor directly: the gyro
    /// bias IS a function of that temperature, so the pin is the ground
    /// truth and the movement integrator rests. Without it — the common case
    /// today — the integrator carries the estimate between put-downs.
    fn tick(&mut self, g_raw: [f32; 3], extra: bool, dt: f32, temp: Option<f32>) -> [f32; 3] {
        let dt = dt as f64;
        let floor = self.capture.warm.floor;
        let at = self.capture.offset_at(self.thermal.state);
        let d = [g_raw[0] - at[0], g_raw[1] - at[1], g_raw[2] - at[2]];
        let moving = warmup_core::moved_gyro(&d, floor) || extra;
        self.clock += dt;
        if moving {
            self.last_move = self.clock;
            self.active_secs += dt;
        }
        // τ comes from the capture; the pad's state never resets, so a
        // capture whose time constant is re-measured retimes, not restarts.
        self.thermal.tau_secs = self.capture.tau_secs();
        match temp.and_then(|t| self.capture.temp_state(t)) {
            Some(ts) => self.thermal.state = ts,
            None => {
                let warming = self.clock - self.last_move <= MOVE_HOLD_S;
                self.thermal.step(dt, warming);
            }
        }
        self.last_offset = self.capture.offset_at(self.thermal.state);
        self.last_offset
    }

    pub fn state(&self) -> f32 {
        self.thermal.state
    }

    /// The offset applied on the last tick — the value the pad's output
    /// pins currently ride on, for display paths that must agree with it.
    pub fn offset(&self) -> [f32; 3] {
        self.last_offset
    }

    pub fn active_secs(&self) -> f64 {
        self.active_secs
    }

    pub fn capture(&self) -> &WarmupCapture {
        &self.capture
    }
}

fn registry() -> &'static Mutex<HashMap<String, WarmupRuntime>> {
    static REG: OnceLock<Mutex<HashMap<String, WarmupRuntime>>> = OnceLock::new();
    REG.get_or_init(Default::default)
}

/// Start applying a pad model's capture to `dev`, at `initial_state` —
/// the projection of the pad's connect-time neutral measurement onto the
/// capture (0 cold, 1 warm). Re-registering keeps the pad's current state
/// only if you pass it; passing 0.0 is a fresh cold start.
pub fn register_warmup(dev: &str, capture: WarmupCapture, initial_state: f32) {
    let Ok(mut reg) = registry().lock() else {
        return;
    };
    reg.insert(dev.to_string(), WarmupRuntime::new(capture, initial_state));
}

/// The pad disconnected (or its capture was deleted): stop overriding its
/// gyro — the node's own `gyro_offset` takes over again.
pub fn unregister_warmup(dev: &str) {
    let Ok(mut reg) = registry().lock() else {
        return;
    };
    reg.remove(dev);
    if let Ok(mut g) = gates().lock() {
        g.remove(dev);
    }
}

/// Pads whose GYRO OUTPUT IS ZEROED while their connect-time neutral
/// measurement runs. A pad that has not been laid flat has an unmeasured
/// bias — warm in a hand, cold from a shelf, sitting at whatever the last
/// session left it — and a drifting cursor or lean mappings spamming keys
/// is worse than a paused gyro. The UI raises the gate when the lay-flat
/// prompt starts for a pad, and drops it when the session ends (measured,
/// skipped, timed out, disconnected). Accel and buttons keep flowing.
fn gates() -> &'static Mutex<std::collections::HashSet<String>> {
    static G: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    G.get_or_init(Default::default)
}

pub fn set_gyro_gate(dev: &str, on: bool) {
    let Ok(mut g) = gates().lock() else {
        return;
    };
    if on {
        g.insert(dev.to_string());
    } else {
        g.remove(dev);
    }
}

pub fn gyro_gated(dev: &str) -> bool {
    gates().lock().is_ok_and(|g| g.contains(dev))
}

/// The offset the live model is applying for `dev` right now — the value
/// its output pins ride on, replacing the node's static `gyro_offset`.
/// `None` when no model is registered: the static offset is in force.
pub fn warmup_offset(dev: &str) -> Option<[f32; 3]> {
    registry().lock().ok().and_then(|r| r.get(dev).map(|w| w.offset()))
}

/// The ids of every device with a live warm-up model. A deleted profile
/// needs them: the captures live in app data, the models live here, and a
/// model whose capture was deleted goes on biasing the pad's gyro — the
/// override REPLACES the pad's static offset — with a profile that no
/// longer exists. Deletion must reach through to here.
pub fn warmup_registered() -> Vec<String> {
    registry()
        .lock()
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default()
}

/// Drop every pad's model.
pub fn clear_warmup() {
    let Ok(mut reg) = registry().lock() else {
        return;
    };
    reg.clear();
}

/// True while any pad has a live model. The engine runs device
/// preprocessing every tick when this is set — the thermal state moves
/// without new input, so a tick whose signals didn't change is not a tick
/// whose gyro offset didn't.
pub fn warmup_any() -> bool {
    registry().lock().is_ok_and(|r| !r.is_empty())
}

/// A pad's model, read-only, for the UI's status line.
pub fn warmup_state(dev: &str) -> Option<f32> {
    registry()
        .lock()
        .ok()
        .and_then(|r| r.get(dev).map(|w| w.state()))
}

pub fn warmup_active_secs(dev: &str) -> Option<f64> {
    registry()
        .lock()
        .ok()
        .and_then(|r| r.get(dev).map(|w| w.active_secs()))
}

/// The capture a pad's model runs on, for display.
pub fn warmup_capture(dev: &str) -> Option<WarmupCapture> {
    registry()
        .lock()
        .ok()
        .and_then(|r| r.get(dev).map(|w| w.capture().clone()))
}

/// Advance `dev`'s model one tick and return the gyro offset to subtract,
/// or `None` for a pad without a capture. `extra` says a stick or trigger
/// moved, which the gyro alone wouldn't show (thumb on a stick, pad still).
/// `temp` is the pad's IMU temperature in °C, when it reports one — see
/// [`WarmupRuntime::tick`].
pub fn warmup_tick(
    dev: &str,
    g_raw: [f32; 3],
    extra: bool,
    dt: f32,
    temp: Option<f32>,
) -> Option<[f32; 3]> {
    let mut reg = registry().lock().ok()?;
    let w = reg.get_mut(dev)?;
    Some(w.tick(g_raw, extra, dt, temp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexinput_core::warmup::WarmupSample;

    fn capture(dps: f32, mins: f64) -> WarmupCapture {
        let d = dps / 2000.0;
        let samples = vec![
            WarmupSample::new(0.0, [0.0, 0.0, 0.0], 1e-4, 0.0),
            WarmupSample::new(mins * 60.0, [d, 0.0, 0.0], 1e-4, mins * 55.0),
        ];
        WarmupCapture::from_samples("testpad", "testpad", 0, samples, "Testpad").unwrap()
    }

    /// The same capture, with IMU temperatures on its ends (24 → 36 °C).
    fn capture_temp(dps: f32, mins: f64) -> WarmupCapture {
        let mut c = capture(dps, mins);
        c.cold.temp = Some(24.0);
        c.warm.temp = Some(36.0);
        c.samples[0].temp = Some(24.0);
        c.samples[1].temp = Some(36.0);
        c
    }

    /// The registry is global, and the harness runs tests in parallel, so
    /// every test registers under its own device id and leaves the others'
    /// models alone.
    fn setup(dev: &str, capture: WarmupCapture, state: f32) {
        register_warmup(dev, capture, state);
    }

    #[test]
    fn a_pad_without_a_capture_is_left_alone() {
        assert_eq!(
            warmup_tick("dev:uncaptured", [0.1, 0.0, 0.0], false, 0.01, None),
            None
        );
    }

    #[test]
    fn an_idle_pad_stays_cold() {
        let dev = "dev:idle";
        setup(dev, capture(2.0, 10.0), 0.0);
        for _ in 0..6000 {
            // A resting pad inside its own noise: no movement.
            let off = warmup_tick(dev, [1e-5, 0.0, 0.0], false, 0.01, None).unwrap();
            assert!(off[0].abs() < 1e-5, "offset stays cold: {off:?}");
        }
        assert_eq!(warmup_state(dev), Some(0.0));
        unregister_warmup(dev);
    }

    #[test]
    fn a_pad_in_hand_warms_toward_the_warm_offset() {
        let dev = "dev:warming";
        setup(dev, capture(2.0, 10.0), 0.0);
        // 20 minutes of movement: past 3τ, fully warm.
        for _ in 0..120_000 {
            warmup_tick(dev, [5.0, 0.0, 0.0], false, 0.01, None);
        }
        let off = warmup_tick(dev, [5.0, 0.0, 0.0], false, 0.01, None).unwrap();
        let state = warmup_state(dev).unwrap();
        assert!(state > 0.99, "warm after 20 min of use: {state}");
        assert!(
            (off[0] - 2.0 / 2000.0).abs() < 1e-5,
            "offset ≈ warm at 6τ: {off:?}"
        );
        assert!(warmup_active_secs(dev).unwrap() > 1200.0);
        unregister_warmup(dev);
    }

    #[test]
    fn sticks_and_triggers_count_as_movement() {
        let dev = "dev:sticks";
        setup(dev, capture(2.0, 10.0), 0.0);
        // The gyro reads rest (pad on the lap, thumb moving), `extra` says a
        // stick moved: the pad warms.
        for _ in 0..120_000 {
            warmup_tick(dev, [0.0, 0.0, 0.0], true, 0.01, None);
        }
        assert!(warmup_state(dev).unwrap() > 0.99);
        unregister_warmup(dev);
    }

    #[test]
    fn a_warm_pad_left_on_the_table_cools() {
        let dev = "dev:cooling";
        setup(dev, capture(2.0, 10.0), 1.0);
        for _ in 0..120_000 {
            warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01, None);
        }
        assert!(warmup_state(dev).unwrap() < 0.01, "cold after 20 min idle");
        unregister_warmup(dev);
    }

    #[test]
    fn the_connect_time_projection_seeds_the_model() {
        let dev = "dev:seeded";
        // A pad measured half warm at connect starts half warm, with the
        // capture's endpoints on both sides.
        setup(dev, capture(2.0, 10.0), 0.5);
        let off = warmup_tick(dev, [1e-5, 0.0, 0.0], false, 0.01, None).unwrap();
        assert!(
            (off[0] - 1.0 / 2000.0).abs() < 1e-5,
            "halfway offset: {off:?}"
        );
        unregister_warmup(dev);
    }

    #[test]
    fn a_long_idle_between_ticks_cools_in_one_step() {
        let dev = "dev:bigstep";
        setup(dev, capture(2.0, 10.0), 1.0);
        // A sleeping machine wakes: one huge dt, fully cold, no snap from
        // iterating many steps.
        let off = warmup_tick(dev, [0.0, 0.0, 0.0], false, 3600.0, None).unwrap();
        assert!(off[0].abs() < 1e-7, "cold in one hour-long tick: {off:?}");
        unregister_warmup(dev);
    }

    #[test]
    fn the_temperature_pin_reads_state_directly() {
        let dev = "dev:temp";
        setup(dev, capture_temp(2.0, 10.0), 0.0);
        // At the capture's warm temperature: fully warm, no usage minutes
        // needed — the pin is the ground truth the integrator only guesses at.
        let off = warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01, Some(36.0)).unwrap();
        assert!(off[0] > 1.99 / 2000.0, "warm at warm temp: {off:?}");
        assert!(warmup_state(dev).unwrap() > 0.99);
        // Halfway between the capture's temperatures, halfway along the drift.
        warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01, Some(30.0));
        let st = warmup_state(dev).unwrap();
        assert!((st - 0.5).abs() < 0.02, "midpoint temp: {st}");
        // A cold snap reads cold: a pad taken off the radiator cools for real.
        warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01, Some(24.0));
        assert!(warmup_state(dev).unwrap() < 0.01, "cold at cold temp");
        unregister_warmup(dev);
    }

    #[test]
    fn no_temperature_falls_back_to_the_integrator() {
        let dev = "dev:notemp";
        setup(dev, capture_temp(2.0, 10.0), 0.0);
        // The capture has temperatures; this pad never streams them (a
        // firmware without the sensor, say): the movement integrator carries
        // the estimate, exactly as for a capture with no temperatures at all.
        for _ in 0..120_000 {
            warmup_tick(dev, [5.0, 0.0, 0.0], false, 0.01, None);
        }
        assert!(
            warmup_state(dev).unwrap() > 0.99,
            "the integrator carries it"
        );
        unregister_warmup(dev);
    }

    #[test]
    fn a_pin_outside_the_capture_span_clamps() {
        // A capture learned in a warm room, played in a cold one: the pad
        // sits below the capture's cold end; state floors at 0 and the
        // offset is the cold one, the best the capture knows.
        let dev = "dev:clamp";
        setup(dev, capture_temp(2.0, 10.0), 1.0);
        warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01, Some(10.0));
        assert!(warmup_state(dev).unwrap() < 1e-3, "colder than cold: 0");
        unregister_warmup(dev);
    }

    /// The Calibration window needs two readings on a live model: the
    /// offset it is applying now (so its scope matches the patch's output,
    /// not the static offset the model replaced), and the gate so a pad
    /// mid-measurement can be found by id at disconnect.
    #[test]
    fn the_gate_and_the_applied_offset_reach_the_ui() {
        let dev = "dev:gate";
        assert!(!gyro_gated(dev), "not gated by default");
        assert_eq!(warmup_offset(dev), None, "no model: no offset");

        set_gyro_gate(dev, true);
        assert!(gyro_gated(dev));

        let cap = capture(2.0, 10.0);
        register_warmup(dev, cap.clone(), 0.5);
        assert_eq!(warmup_offset(dev), Some(cap.offset_at(0.5)), "the lerp at state");
        warmup_tick(dev, [1e-5, 0.0, 0.0], false, 0.01, None);
        assert!(warmup_offset(dev).is_some(), "the offset keeps up with the state");

        unregister_warmup(dev);
        assert!(!gyro_gated(dev), "disconnect clears the gate");
        assert!(warmup_offset(dev).is_none());
        set_gyro_gate(dev, false); // re-releasing is inert
    }
}
