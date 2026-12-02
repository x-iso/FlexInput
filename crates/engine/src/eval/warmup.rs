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
}

impl WarmupRuntime {
    fn new(capture: WarmupCapture, initial_state: f32) -> Self {
        Self {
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
    /// past the capture's gate, plus `extra` from sticks and triggers),
    /// integrate the thermal state, and return the offset to subtract now.
    fn tick(&mut self, g_raw: [f32; 3], extra: bool, dt: f32) -> [f32; 3] {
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
        let warming = self.clock - self.last_move <= MOVE_HOLD_S;
        // τ comes from the capture; the pad's state never resets, so a
        // capture whose time constant is re-measured retimes, not restarts.
        self.thermal.tau_secs = self.capture.tau_secs();
        self.thermal.step(dt, warming);
        self.capture.offset_at(self.thermal.state)
    }

    pub fn state(&self) -> f32 {
        self.thermal.state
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
pub fn warmup_tick(dev: &str, g_raw: [f32; 3], extra: bool, dt: f32) -> Option<[f32; 3]> {
    let mut reg = registry().lock().ok()?;
    let w = reg.get_mut(dev)?;
    Some(w.tick(g_raw, extra, dt))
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
        WarmupCapture::from_samples("testpad", 0, samples).unwrap()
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
            warmup_tick("dev:uncaptured", [0.1, 0.0, 0.0], false, 0.01),
            None
        );
    }

    #[test]
    fn an_idle_pad_stays_cold() {
        let dev = "dev:idle";
        setup(dev, capture(2.0, 10.0), 0.0);
        for _ in 0..6000 {
            // A resting pad inside its own noise: no movement.
            let off = warmup_tick(dev, [1e-5, 0.0, 0.0], false, 0.01).unwrap();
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
            warmup_tick(dev, [5.0, 0.0, 0.0], false, 0.01);
        }
        let off = warmup_tick(dev, [5.0, 0.0, 0.0], false, 0.01).unwrap();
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
            warmup_tick(dev, [0.0, 0.0, 0.0], true, 0.01);
        }
        assert!(warmup_state(dev).unwrap() > 0.99);
        unregister_warmup(dev);
    }

    #[test]
    fn a_warm_pad_left_on_the_table_cools() {
        let dev = "dev:cooling";
        setup(dev, capture(2.0, 10.0), 1.0);
        for _ in 0..120_000 {
            warmup_tick(dev, [0.0, 0.0, 0.0], false, 0.01);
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
        let off = warmup_tick(dev, [1e-5, 0.0, 0.0], false, 0.01).unwrap();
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
        let off = warmup_tick(dev, [0.0, 0.0, 0.0], false, 3600.0).unwrap();
        assert!(off[0].abs() < 1e-7, "cold in one hour-long tick: {off:?}");
        unregister_warmup(dev);
    }
}
