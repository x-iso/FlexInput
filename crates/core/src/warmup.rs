//! Gyro warm-up: the neutral-state drift a gamepad's IMU acquires as it
//! warms, and the capture that learns it per pad model.
//!
//! A cold MEMS gyro reads a turn it isn't making: its resting bias moves by
//! fractions of a degree per second over the first 5–10 minutes of use, as
//! self-heating (the MCU, the IMU itself) and hand warmth bring the chip to a
//! new steady temperature. The bias tracks temperature, and temperature
//! follows an exponential approach to its setpoint, so a pad's gyro offset at
//! any moment is a point between a cold offset and a warm offset, at a
//! thermal state in 0..1.
//!
//! [`WarmupCapture`] stores exactly that pair — measured by the "learn
//! warm-up" flow in the UI, which samples the pad's neutral state on the
//! table once a minute while it's used — with the samples between them, the
//! time cold took to reach warm, and the active-use seconds behind each
//! sample. It's saved in the app-data folder keyed by the pad's *model*
//! (its device-type slug), not per patch: the physics belongs to the
//! hardware, like [`crate::paths`] says the per-type calibration defaults do.
//!
//! At runtime, a pad's thermal state is estimated two ways and fused:
//!
//! * **Once, at connect**: lay the pad down, measure its neutral state, and
//!   [`project_state`] says where on the cold→warm segment it is — a pad
//!   picked up warm starts warm, and one that cooled overnight starts cold.
//! * **Continuously**: a pad in hand (moving, sticks deflecting, triggers
//!   pulled) is warming; a pad at rest is cooling back toward ambient.
//!   [`ThermalState`] integrates that with the capture's time constant, so
//!   the estimate keeps moving between put-downs without needing to measure.
//!
//! [`WarmupCapture::offset_at`] maps the state back to an offset to subtract
//! from the raw gyro — which is the whole point: the engine can subtract a
//! warm-up-aware offset, and the pad reads drift-free from the first minute.
//!
//! All gyro values here are in signal units (±1.0 = ±[`GYRO_REF_DPS`] °/s),
//! the same units as `DeviceCal::gyro_offset`, so the numbers are the engine's
//! own.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// ±1.0 in the signal graph is this many °/s — mirrors
/// `flexinput_devices::gyro::GYRO_REF_DPS`, which core must not depend on.
pub const GYRO_REF_DPS: f32 = 2000.0;

/// The file every pad model's capture lives in, beside the settings.
pub const WARMUP_FILE_MARKER: &str = "flexinput_warmup_captures";
pub const WARMUP_FILE_VERSION: u64 = 1;
pub const WARMUP_FILE_NAME: &str = "warmup_captures.json";

// ── Activity detection ─────────────────────────────────────────────────────

/// A gyro triple whose magnitude (after the model's neutral offset) passes
/// this many times the pad's noise floor counts as movement. The floor is
/// measured at rest, so a resting pad sits far under this.
pub const MOVE_FLOOR_K: f32 = 20.0;
/// …and this many °/s at the least, so an impossibly quiet capture doesn't
/// call sensor quantisation "movement".
pub const MOVE_MIN_DPS: f32 = 4.0;
/// A stick counts as used past this deflection (of full travel).
pub const STICK_MOVE: f32 = 0.10;
/// …and a trigger past this (of full travel).
pub const TRIG_MOVE: f32 = 0.20;
/// The pad counts as "in hand" — warming — for this long after its last
/// movement, so play between ticks, a pause of a second, doesn't cool it.
pub const MOVE_HOLD_S: f64 = 2.0;

/// The magnitude a gyro triple must exceed to count as movement, given the
/// pad's noise floor.
pub fn move_gate(floor: f32) -> f32 {
    (floor * MOVE_FLOOR_K).max(MOVE_MIN_DPS / GYRO_REF_DPS)
}

/// The movement gate in °/s, for display.
pub fn move_gate_dps(floor: f32) -> f32 {
    move_gate(floor) * GYRO_REF_DPS
}

/// The three analog axes' magnitudes for the movement gate: the gyro triple's
/// length past its own gate, a stick's deflection past [`STICK_MOVE`], a
/// trigger past [`TRIG_MOVE`].
#[inline]
pub fn moved_gyro(g_cal: &[f32; 3], floor: f32) -> bool {
    let mag = (g_cal[0] * g_cal[0] + g_cal[1] * g_cal[1] + g_cal[2] * g_cal[2]).sqrt();
    mag > move_gate(floor)
}

#[inline]
pub fn moved_stick(x: f32, y: f32) -> bool {
    (x * x + y * y).sqrt() > STICK_MOVE
}

#[inline]
pub fn moved_trigger(v: f32) -> bool {
    v > TRIG_MOVE
}

// ── Convergence ────────────────────────────────────────────────────────────

/// The least distance two put-downs may differ by and still converge, in
/// signal units: 0.1 °/s, so a capture can't conclude on luck when a pad's
/// measured floor is near zero.
pub const CONVERGE_MIN: f32 = 0.1 / GYRO_REF_DPS;

/// How far apart the last three put-downs may be for the capture to have
/// converged — 8× the pad's noise floor, so the spread between put-downs is
/// down inside what a single 5 s sample can't resolve.
pub fn converge_tol(floor: f32) -> f32 {
    (floor * 8.0).max(CONVERGE_MIN)
}

/// Euclidean distance between two neutral-state triples (signal units).
pub fn offset_dist(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (x * x + y * y + z * z).sqrt()
}

/// The capture has converged: the last three put-downs all lie within
/// [`converge_tol`] of each other. (Fewer than three samples: not converged.)
pub fn converged(samples: &[WarmupSample]) -> bool {
    if samples.len() < 3 {
        return false;
    }
    let last = &samples[samples.len() - 3..];
    let tol = converge_tol(last.iter().map(|s| s.floor).fold(0.0f32, f32::max));
    (0..3).all(|i| (0..3).all(|j| offset_dist(&last[i].gyro, &last[j].gyro) <= tol))
}

// ── Thermal model ──────────────────────────────────────────────────────────

/// A pad's thermal state in 0..1 — 0 cold, 1 warm — as it integrates time
/// toward "in hand" (warming) and "at rest" (cooling) with an exponential
/// whose time constant comes from the capture.
///
/// The step is the exact exponential solution, not a per-tick approximation:
/// `state' = setpoint + (state − setpoint) · e^(−dt/τ)`. dt is the tick
/// interval, so the integration is frame-rate independent, and a pad idle for
/// a long dt (a sleeping laptop) cools correctly in one step.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThermalState {
    pub state: f32,
    pub tau_secs: f64,
}

impl ThermalState {
    pub fn new(initial: f32, tau_secs: f64) -> Self {
        Self {
            state: initial.clamp(0.0, 1.0),
            tau_secs: tau_secs.max(1e-3),
        }
    }

    /// Advance `dt` seconds with the pad in hand (`warming = true`) or at
    /// rest.
    pub fn step(&mut self, dt: f64, warming: bool) {
        let setpoint = if warming { 1.0f64 } else { 0.0 };
        let state = self.state as f64;
        let k = (-dt / self.tau_secs).exp();
        self.state = (setpoint + (state - setpoint) * k) as f32;
    }
}

// ── Capture data ───────────────────────────────────────────────────────────

/// One neutral-state measurement, taken with the pad lying flat and still for
/// a few seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarmupSample {
    /// Seconds since the capture started.
    pub t_secs: f64,
    /// The resting gyro triple, in signal units.
    pub gyro: [f32; 3],
    /// RMS of the triple's noise over the window it was measured from.
    pub floor: f32,
    /// Cumulative seconds of active use up to this sample.
    pub active_secs: f64,
}

impl WarmupSample {
    pub fn new(t_secs: f64, gyro: [f32; 3], floor: f32, active_secs: f64) -> Self {
        Self {
            t_secs,
            gyro,
            floor,
            active_secs,
        }
    }
}

/// A pad model's learned warm-up: its cold and warm neutral states, the
/// samples between them, and the time the drift took.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarmupCapture {
    /// The pad model's slug — its device type (`dualsense`, `switch_pro`, …),
    /// the key the capture is stored under.
    pub device_type: String,
    /// When the capture finished, seconds since the Unix epoch.
    pub captured_at: i64,
    /// Every put-down in order, first (coldest) to last.
    pub samples: Vec<WarmupSample>,
    /// The first sample: the pad's cold neutral state.
    pub cold: WarmupSample,
    /// The last sample: its warm, converged one.
    pub warm: WarmupSample,
    /// [`WarmupSample::t_secs`] of `warm`: the measured time cold took to get
    /// to warm.
    pub time_to_warm_secs: f64,
}

impl WarmupCapture {
    /// Build a capture from its samples: cold is the first, warm the last,
    /// and the time between them is what's measured. `None` without samples.
    pub fn from_samples(
        device_type: &str,
        captured_at: i64,
        samples: Vec<WarmupSample>,
    ) -> Option<Self> {
        let first = *samples.first()?;
        let last = *samples.last()?;
        Some(Self {
            device_type: device_type.to_string(),
            captured_at,
            time_to_warm_secs: (last.t_secs - first.t_secs).max(0.0),
            cold: first,
            warm: last,
            samples,
        })
    }

    /// The thermal time constant τ: a first-order approach reaches ~95 % of
    /// its step three time constants out, so a pad measured to converge in
    /// `time_to_warm_secs` has τ ≈ time_to_warm / 3. Floored at 30 s and
    /// capped at an hour: a 2-minute "warm" reading mustn't make the runtime
    /// model snap, and a 40-minute capture mustn't strand a pad that heats
    /// faster in hand.
    pub fn tau_secs(&self) -> f64 {
        (self.time_to_warm_secs / 3.0).clamp(30.0, 3600.0)
    }

    pub fn cold_offset(&self) -> [f32; 3] {
        self.cold.gyro
    }

    pub fn warm_offset(&self) -> [f32; 3] {
        self.warm.gyro
    }

    /// The gyro offset to subtract at a thermal state: the cold→warm lerp.
    pub fn offset_at(&self, state: f32) -> [f32; 3] {
        let s = state.clamp(0.0, 1.0);
        let c = self.cold.gyro;
        let w = self.warm.gyro;
        [
            c[0] + (w[0] - c[0]) * s,
            c[1] + (w[1] - c[1]) * s,
            c[2] + (w[2] - c[2]) * s,
        ]
    }

    /// Total drift from cold to warm, in °/s — what the capture bought.
    pub fn drift_dps(&self) -> f32 {
        offset_dist(&self.cold.gyro, &self.warm.gyro) * GYRO_REF_DPS
    }
}

/// Where a measured neutral state lies on the capture's cold→warm segment:
/// the projection of `neutral − cold` onto `warm − cold`, clamped to 0..1.
///
/// This is the connect-time measurement: the pad may already be half warm,
/// fully warm, at a state the capture never saw (clamps handle both). A
/// degenerate segment — a pad with no measurable drift — reports 1.0 when the
/// reading is closer to warm than cold (nothing left to gain), 0.0 at a tie.
pub fn project_state(neutral: &[f32; 3], cold: &[f32; 3], warm: &[f32; 3]) -> f32 {
    let d = [warm[0] - cold[0], warm[1] - cold[1], warm[2] - cold[2]];
    let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if len2 < f32::EPSILON {
        return if offset_dist(neutral, warm) < offset_dist(neutral, cold) {
            1.0
        } else {
            0.0
        };
    }
    let n = [
        neutral[0] - cold[0],
        neutral[1] - cold[1],
        neutral[2] - cold[2],
    ];
    let t = (n[0] * d[0] + n[1] * d[1] + n[2] * d[2]) / len2;
    t.clamp(0.0, 1.0)
}

// ── Persistence ────────────────────────────────────────────────────────────

/// Every pad model's capture, keyed by the model's slug.
pub type WarmupStore = BTreeMap<String, WarmupCapture>;

/// `warmup_captures.json` in the app-data folder, beside `settings.json` and
/// `calibration_defaults.json` — app data, so a capture is shared by every
/// patch and survives a deleted one.
pub fn store_path() -> Option<PathBuf> {
    Some(crate::paths::app_data_dir()?.join(WARMUP_FILE_NAME))
}

/// The store as it serializes: a marker and version, like the calibration
/// defaults file, so a future format change can tell.
fn store_doc(store: &WarmupStore) -> serde_json::Value {
    serde_json::json!({
        WARMUP_FILE_MARKER: WARMUP_FILE_VERSION,
        "captures": store,
    })
}

/// Parse a store file. The marker is required; an unknown version is not an
/// error — best-effort on the captures it can read, like every other FlexInput
/// config file.
pub fn store_parse(text: &str) -> WarmupStore {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(text) else {
        return BTreeMap::new();
    };
    if doc
        .get(WARMUP_FILE_MARKER)
        .and_then(|v| v.as_u64())
        .is_none()
    {
        return BTreeMap::new();
    }
    doc.get("captures")
        .cloned()
        .and_then(|c| serde_json::from_value(c).ok())
        .unwrap_or_default()
}

pub fn store_load() -> WarmupStore {
    store_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| store_parse(&t))
        .unwrap_or_default()
}

/// Write the store. Atomic: a crash mid-save must not eat the captures, and
/// this runs at UI-thread speed.
pub fn store_save(store: &WarmupStore) -> Result<(), String> {
    let path = store_path().ok_or("there's no settings folder")?;
    let json = serde_json::to_string_pretty(&store_doc(store)).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn get_capture(device_type: &str) -> Option<WarmupCapture> {
    store_load().remove(device_type)
}

/// Add or replace one model's capture and write the file.
pub fn insert_capture(capture: WarmupCapture) -> Result<(), String> {
    let mut store = store_load();
    store.insert(capture.device_type.clone(), capture);
    store_save(&store)
}

/// Drop one model's capture and write the file.
pub fn remove_capture(device_type: &str) -> Result<(), String> {
    let mut store = store_load();
    store.remove(device_type);
    store_save(&store)
}

/// Seconds since the Unix epoch, for a capture's `captured_at`.
pub fn now_epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(g: [f32; 3]) -> WarmupSample {
        WarmupSample::new(0.0, g, 1e-4, 0.0)
    }

    #[test]
    fn projection_anchors_at_both_ends() {
        let cold = [-0.001, 0.0, 0.0];
        let warm = [0.001, 0.0, 0.0];
        assert_eq!(project_state(&cold, &cold, &warm), 0.0);
        assert_eq!(project_state(&warm, &cold, &warm), 1.0);
        let mid = project_state(&[0.0, 0.0, 0.0], &cold, &warm);
        assert!((mid - 0.5).abs() < 1e-6, "midpoint: {mid}");
    }

    #[test]
    fn projection_clamps_past_the_ends() {
        let cold = [0.0; 3];
        let warm = [0.001, 0.0, 0.0];
        // Warmer than warm, and colder than cold (a pad cooling below its
        // cold-start baseline).
        assert_eq!(project_state(&[0.002, 0.0, 0.0], &cold, &warm), 1.0);
        assert_eq!(project_state(&[-0.001, 0.0, 0.0], &cold, &warm), 0.0);
    }

    #[test]
    fn projection_reads_2d_drift_as_one_axis() {
        // The drift is roll + yaw together; a neutral that's half of each
        // projects to half.
        let cold = [0.0, 0.0, 0.0];
        let warm = [0.002, 0.0, 0.002];
        let t = project_state(&[0.001, 0.0, 0.001], &cold, &warm);
        assert!((t - 0.5).abs() < 1e-6, "diagonal midpoint: {t}");
    }

    #[test]
    fn projection_on_a_zero_span_reports_cold() {
        // cold == warm: every reading is equidistant from both, so the tie
        // resolves to 0.0 — the state can't matter, offset_at is a constant.
        let flat = [0.001, 0.001, 0.001];
        assert_eq!(project_state(&flat, &flat, &flat), 0.0);
        assert_eq!(project_state(&[0.002, 0.002, 0.002], &flat, &flat), 0.0);
        assert_eq!(flat, flat);
    }

    #[test]
    fn state_reaches_95_percent_at_three_tau() {
        let mut th = ThermalState::new(0.0, 100.0);
        for _ in 0..300 {
            th.step(1.0, true);
        }
        assert!((th.state - 0.9502).abs() < 1e-3, "3τ: {}", th.state);
        // And cools symmetrically.
        for _ in 0..300 {
            th.step(1.0, false);
        }
        assert!(th.state < 0.05, "cooled back: {}", th.state);
    }

    #[test]
    fn state_step_is_frame_rate_independent() {
        let a = |dt: f64| {
            let mut th = ThermalState::new(0.0, 100.0);
            th.step(3.0 * 60.0, true); // one 3-minute idle, then…
            let mut b = ThermalState::new(0.0, 100.0);
            for _ in 0..(180.0 / dt) as u32 {
                b.step(dt, true);
            }
            (th.state, b.state)
        };
        let (one, many) = a(0.016);
        assert!(
            (one - many).abs() < 1e-4,
            "one {one}-s step = {one}, 60 fps = {many}"
        );
    }

    #[test]
    fn a_long_idle_cools_in_one_step() {
        let mut th = ThermalState::new(1.0, 100.0);
        th.step(3600.0, false); // an hour on the shelf
        assert!(th.state < 1e-5, "cold after an hour: {}", th.state);
    }

    #[test]
    fn three_putdowns_within_tol_converge() {
        let tol = converge_tol(1e-4);
        let a = s([0.0, 0.0, 0.0]);
        let mut b = a;
        b.gyro = [tol * 0.3, 0.0, 0.0];
        let mut c = a;
        c.gyro = [-tol * 0.3, tol * 0.3, 0.0];
        assert!(converged(&[a, b, c]));
        // The fourth one moves further apart: last three of the list are
        // b, c, d — d sits outside.
        let mut d = a;
        d.gyro = [tol * 3.0, 0.0, 0.0];
        assert!(!converged(&[a, b, c, d]));
        // Two samples never converge.
        assert!(!converged(&[a, b]));
    }

    #[test]
    fn convergence_floor_scales_with_noise() {
        // A noisy pad (1 °/s RMS floor) converges 8 °/s apart at most; a quiet
        // one never below CONVERGE_MIN (0.1 °/s).
        assert!((converge_tol(5e-4) - 4e-3).abs() < 1e-9);
        assert_eq!(converge_tol(1e-6), CONVERGE_MIN);
    }

    #[test]
    fn movement_gate_floors_at_4dps() {
        assert_eq!(move_gate(0.0), MOVE_MIN_DPS / GYRO_REF_DPS);
        assert_eq!(move_gate(1e-4), 2e-3);
        assert!(!moved_gyro(&[1e-5, 0.0, 0.0], 1e-4));
        assert!(moved_gyro(&[1e-2, 0.0, 0.0], 1e-4));
    }

    #[test]
    fn capture_reads_cold_first_warm_last() {
        let samples = vec![
            WarmupSample::new(0.0, [0.0; 3], 1e-4, 0.0),
            WarmupSample::new(120.0, [1e-4, 0.0, 0.0], 1e-4, 115.0),
            WarmupSample::new(360.0, [2e-4, 0.0, 0.0], 1e-4, 350.0),
        ];
        let cap = WarmupCapture::from_samples("dualsense", 1_700_000_000, samples.clone()).unwrap();
        assert_eq!(cap.cold, samples[0]);
        assert_eq!(cap.warm, samples[2]);
        assert_eq!(cap.time_to_warm_secs, 360.0);
        assert!((cap.tau_secs() - 120.0).abs() < 1e-9);
        assert!(
            (cap.drift_dps() - 0.4).abs() < 1e-5,
            "drift: {}",
            cap.drift_dps()
        );
        // Midway between the endpoints, in all three axes.
        let m = cap.offset_at(0.5);
        assert_eq!(m, [1e-4, 0.0, 0.0]);
        // Clamped.
        assert_eq!(cap.offset_at(2.0), cap.warm.gyro);
        assert_eq!(cap.offset_at(-1.0), cap.cold.gyro);
        assert!(WarmupCapture::from_samples("d", 0, vec![]).is_none());
    }

    #[test]
    fn tau_is_clamped() {
        let samples = vec![
            WarmupSample::new(0.0, [0.0; 3], 1e-4, 0.0),
            WarmupSample::new(10.0, [1e-4, 0.0, 0.0], 1e-4, 10.0),
        ];
        let cap = WarmupCapture::from_samples("dualsense", 0, samples).unwrap();
        assert_eq!(cap.tau_secs(), 30.0, "10 s time_to_warm floors at 30 s");
    }

    #[test]
    fn a_store_round_trips() {
        let samples = vec![
            WarmupSample::new(0.0, [0.0, 0.0, 1e-5], 1e-4, 0.0),
            WarmupSample::new(300.0, [1e-4, -1e-5, 1e-4], 1.5e-4, 290.0),
        ];
        let cap = WarmupCapture::from_samples("switch_pro", 1_700_000_000, samples).unwrap();
        let mut store = WarmupStore::new();
        store.insert("switch_pro".into(), cap.clone());
        let text = serde_json::to_string(&store_doc(&store)).unwrap();
        let back = store_parse(&text);
        assert_eq!(back.get("switch_pro"), Some(&cap));
    }

    #[test]
    fn a_file_without_the_marker_is_empty() {
        assert!(store_parse("{}").is_empty());
        assert!(store_parse(r#"{"captures": {"x": 1}}"#).is_empty());
        // Unknown fields inside a capture: serde ignores them.
        let ok = r#"{"flexinput_warmup_captures": 1, "captures": {"pad": {
            "device_type": "pad", "captured_at": 1, "samples": [], "cold": null, "warm": null,
            "time_to_warm_secs": 0
        }}}"#;
        assert!(
            !store_parse(ok).contains_key("pad"),
            "garbage capture: rejected"
        );
    }
}
