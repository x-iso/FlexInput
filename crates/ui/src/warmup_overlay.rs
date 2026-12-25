//! Gyro warm-up: the guided capture that learns a pad model's warm-up drift,
//! and the connect-time measurement that puts a live pad on that curve.
//!
//! A pad's gyro bias moves with its temperature — cold off the shelf, warm
//! after 5–10 minutes in hand — and [`flexinput_core::warmup`] explains the
//! model. This module is how FlexInput measures it:
//!
//! * [`request_learn`] starts a capture for one pad, from the Calibration
//!   window's "learn warm-up" button. [`show`] runs the session over the game:
//!   a cold soak on the table (the pad untouched, so the first sample really
//!   is cold), then a minute in hand, then a 5 s put-down on a flat table,
//!   then back in hand, once a minute. Each put-down's resting gyro is a
//!   [`WarmupSample`]. When the last three put-downs converge
//!   ([`warmup_core::converged`]) the pad is warm: the capture is saved to
//!   the app-data store — under the model's slug, or `slug#2` … when the
//!   user asked for a separate profile (see the Calibration window's profile
//!   dropdown) — and pinned to the pad that learned it, and the prompt ends.
//!   Between put-downs the pad's movement is integrated, so the capture
//!   carries how much of its time was active use.
//! * [`request_match`] runs at connect, for a pad whose model has a capture:
//!   lay it down once, measure its neutral state, and
//!   [`warmup_core::project_state`] says where between cold and warm it
//!   starts. [`flexinput_engine::eval::register_warmup`] hands the pad to the
//!   engine, whose thermal model carries the estimate from there — every
//!   tick's gyro offset is the cold→warm lerp at the pad's current state, so
//!   a pad with a capture reads drift-free from its first minute.
//!
//! The 5 s windows are sampled from the pad's spike-filter capture, exactly
//! as the Calibrate Gyro overlay samples (see [`crate::gyro_cal_overlay`]):
//! every raw sample at the device's rate, behind the same robust median-then-
//! mean measure that lets a spiky pad still settle.
//!
//! The prompts use the same transparent click-through viewport recipe as the
//! other overlays. A capture is cancelled from the Calibration window's
//! button; a match times out if the pad is never laid down.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use egui::{Align2, Color32, Stroke};
use flexinput_core::warmup::{self as warmup_core, WarmupCapture, WarmupSample};
use flexinput_core::Signal;
use flexinput_devices::spike;

use crate::app::PatchTab;
use crate::gyro_cal_overlay::{
    self as cal, check, cross, lay_down, ring, GyroCal, Sample, Source, STEADY_S,
};
use crate::panels::calibration::SpikeSettings;

type LiveSignals = HashMap<(String, String), Signal>;

const TITLE: &str = "FlexInput Warm-up Overlay";
const CARD_W: f32 = 440.0;
const CARD_H: f32 = 232.0;

const ORANGE: Color32 = Color32::from_rgb(220, 160, 40);
const GREEN: Color32 = Color32::from_rgb(80, 200, 100);

// ── Timings ────────────────────────────────────────────────────────────────

/// The pad must lie untouched on the table this long before the first sample,
/// so the capture's cold point is a cold pad, not the tail of the last
/// session's hand warmth. Any movement restarts it.
pub(crate) const COLD_SOAK_S: f64 = 120.0;
/// How long the pad is in hand between put-downs.
pub(crate) const INTERVAL_S: f64 = 60.0;
/// The continuous stillness a put-down must hold to be a sample.
pub(crate) const DOWN_S: f64 = 5.0;
/// A capture converges once this many put-downs agree.
pub(crate) const MIN_SAMPLES: usize = 5;
/// The prompt keeps asking past a put-down unfinished this long; it restarts
/// the window so the 5 s is measured from a fresh lay-down.
pub(crate) const DOWN_GIVE_UP_S: f64 = 120.0;
/// The whole capture's cap: past it, a pad that never converged is reported
/// as unstabilised and nothing is saved.
pub(crate) const LEARN_MAX_S: f64 = 20.0 * 60.0;
/// The lay-flat window the connect-time neutral measure takes: the pad must
/// lie still this long, and its resting gyro is read off that stretch. Fixed
/// at 3 s — short enough that a pad picked up and set down measures inside
/// the prompt's countdown.
pub(crate) const MATCH_MEASURE_S: f64 = 3.0;
/// The connect-time prompt's fuse: how long it may ask for the pad to be
/// laid flat before giving up, measured from the prompt's start. The app
/// sets it from settings (`gyro_neutral_secs`, 3..=20 s); this is the
/// historical capture-path default, kept for the tests' timing.
#[cfg(test)]
pub(crate) const MATCH_TIMEOUT_S: f64 = 60.0;
/// The same fuse for a pad with no profile: this is plain initialization
/// calibration — the flat measurement the Calibration window's own
/// `start` takes — so the grace to put the pad down is short, and the
/// prompt calls it calibration, not warm-up.
pub(crate) const MATCH_INIT_TIMEOUT_S: f64 = 15.0;
/// No sample for this long: the pad stopped streaming (unplugged, slept).
const LOST_S: f64 = 10.0;
const FADE_S: f64 = 0.4;
/// How long the outcome shows before the prompt fades.
const HOLD_DONE_S: f64 = 3.5;
const HOLD_END_S: f64 = 2.0;

/// The resting gyro of the last `win` seconds of a still stretch `held`
/// seconds long, measured robustly (see [`cal::gyro_cal`]). The start of a
/// stretch carries whatever was still settling when the pad went down.
fn late_cal(stretch: &[Sample], held: f64, win: f64) -> Option<cal::GyroCal> {
    if held <= 0.0 || stretch.is_empty() {
        return None;
    }
    let take = ((stretch.len() as f64 * win / held).round() as usize).clamp(10, stretch.len());
    cal::gyro_cal(&stretch[stretch.len() - take..])
}

// ── The put-down window ────────────────────────────────────────────────────

/// One pad's 5 s on the table: the samples, the running still stretch, and
/// where its offset is measured from. The same collection recipe as the
/// Calibrate Gyro overlay's `PadCal`, without the spike check.
#[derive(Clone)]
struct Down {
    dev: String,
    source: Source,
    armed_at: Option<f64>,
    /// Capture read cursor (samples seen so far).
    cursor: u64,
    last_sample_at: f64,
    /// Samples over the last [`SCOPE_S`]: the still gate.
    recent: VecDeque<(f64, Sample)>,
    /// When the current continuous still stretch began.
    since: Option<f64>,
    stretch: Vec<Sample>,
}

const SCOPE_S: f64 = 6.0;
const STALL_S: f64 = 0.3;
/// How fresh the steady samples must be to count as "the pad is on the
/// table": the lay-down latch's window. Short enough to catch the pad the
/// instant it settles, long enough that one still frame mid-shake doesn't.
const LAY_REST_S: f64 = 0.75;

impl Down {
    fn new(dev: String) -> Self {
        Self {
            dev,
            source: Source::Pending,
            armed_at: None,
            cursor: 0,
            last_sample_at: f64::NEG_INFINITY,
            recent: VecDeque::new(),
            since: None,
            stretch: Vec::new(),
        }
    }

    /// Feed this frame's samples (`(time, raw)`, oldest first). Movement and
    /// a stalled stream restart the still stretch; steady samples extend it.
    fn step(&mut self, now: f64, batch: &[(f64, Sample)]) {
        if !batch.is_empty() {
            self.last_sample_at = now;
        }
        self.recent.extend(batch.iter().copied());
        while self.recent.front().is_some_and(|(t, _)| now - t > SCOPE_S) {
            self.recent.pop_front();
        }
        if now - self.last_sample_at > STALL_S || !self.still(now) {
            self.restart();
            return;
        }
        self.since.get_or_insert(now);
        self.stretch.extend(batch.iter().map(|(_, s)| *s));
    }

    /// The last [`STEADY_S`] are covered and every axis's 5th–95th percentile
    /// spread is inside the auto-calibration's spans (see [`cal::steady`]):
    /// a spike doesn't break the stretch, hand tremor does.
    fn still(&self, now: f64) -> bool {
        let win: Vec<Sample> = self
            .recent
            .iter()
            .filter(|(t, _)| now - t <= STEADY_S)
            .map(|(_, s)| *s)
            .collect();
        let covered = self
            .recent
            .iter()
            .find(|(t, _)| now - t <= STEADY_S)
            .is_some_and(|(t0, _)| now - t0 >= STEADY_S * 0.6);
        covered && cal::steady(&win)
    }

    /// The pad is down NOW: the last [`LAY_REST_S`] of samples are steady.
    /// Deliberately without `still`'s coverage requirement — that gates the
    /// measurement's start, while this only has to notice the hand letting
    /// go, so the lay-down countdown can stop the moment the pad is placed.
    fn at_rest_now(&self, now: f64) -> bool {
        let win: Vec<Sample> = self
            .recent
            .iter()
            .filter(|(t, _)| now - t <= LAY_REST_S)
            .map(|(_, s)| *s)
            .collect();
        win.len() >= 8 && cal::steady(&win)
    }

    fn restart(&mut self) {
        self.since = None;
        self.stretch.clear();
    }

    /// How long the pad has lain still, unbroken.
    fn held(&self, now: f64) -> f64 {
        self.since.map_or(0.0, |s| now - s)
    }

    /// The resting gyro of the last `win` seconds, once the stretch is that
    /// long. `None` when it's too short or the reading isn't plausibly bias.
    fn result(&self, now: f64, win: f64) -> Option<cal::GyroCal> {
        let held = self.held(now);
        if held < win {
            return None;
        }
        late_cal(&self.stretch, held, win)
    }

    fn lost(&self, now: f64) -> bool {
        self.last_sample_at.is_finite() && now - self.last_sample_at > LOST_S
    }
}

/// This frame's samples for `down`, from its spike capture — falling back to
/// the live pins when the device thread never armed a filter for it (see
/// [`arm`]).
fn pull(down: &mut Down, live: &LiveSignals, now: f64) -> Vec<(f64, Sample)> {
    match down.source {
        Source::Signals => cal::read_raw(live, &down.dev)
            .map(|s| vec![(now, s)])
            .unwrap_or_default(),
        Source::Pending | Source::Capture => {
            let (got, total) = spike::capture_read(&down.dev, down.cursor);
            down.cursor = total;
            if down.source == Source::Pending {
                if !got.is_empty() {
                    down.source = Source::Capture;
                } else if down
                    .armed_at
                    .is_some_and(|t| now - t > cal::CAPTURE_GRACE_S)
                {
                    spike::capture_stop(&down.dev);
                    down.source = Source::Signals;
                }
            }
            // Capture times onto the frame clock.
            let at = std::time::Instant::now();
            got.into_iter()
                .map(|(t, s)| (now - at.saturating_duration_since(t).as_secs_f64(), s))
                .collect()
        }
    }
}

/// Start capturing `dev`'s spike-filter input. The device thread binds a
/// filter to its id only while the pad has an entry in the settings it
/// pushes, so give it one: its saved settings, else the filter's own
/// defaults, which changes nothing (see the Calibrate Gyro overlay's `arm`).
fn arm(tabs: &[PatchTab], active_tab: usize, spike_settings: &SpikeSettings, dev: &str) {
    if let Ok(mut map) = spike_settings.write() {
        if !map.contains_key(dev) {
            let saved = tabs.get(active_tab).and_then(|t| {
                t.canvas
                    .snarl
                    .node_ids()
                    .find(|(_, n)| {
                        n.module_id == "device.source"
                            && n.params.get("device_id").and_then(|v| v.as_str()) == Some(dev)
                    })
                    .map(|(_, n)| crate::panels::calibration::spike_params(&n.params))
            });
            map.insert(dev.to_string(), saved.unwrap_or((false, 50.0, 3)));
        }
    }
    spike::capture_start(dev);
}

// ── Movement (between put-downs) ───────────────────────────────────────────

/// Is the pad moving — in hand, being played? The gyro past the model's
/// movement gate, a stick past a tenth of travel, a trigger past a fifth.
/// The reading is against `neutral` (the pad's last measured rest), so the
/// pad's own bias doesn't read as motion.
fn pad_moving(live: &LiveSignals, dev: &str, neutral: [f32; 3], floor: f32) -> bool {
    let read = |pin: &str| -> f32 {
        match live.get(&(dev.to_string(), pin.to_string())) {
            Some(Signal::Float(v)) => *v,
            _ => 0.0,
        }
    };
    let g = [
        read("gyro_x") - neutral[0],
        read("gyro_y") - neutral[1],
        read("gyro_z") - neutral[2],
    ];
    if warmup_core::moved_gyro(&g, floor) {
        return true;
    }
    let stick = |pin: &str| -> bool {
        match live.get(&(dev.to_string(), pin.to_string())) {
            Some(Signal::Vec2(v)) => warmup_core::moved_stick(v.x, v.y),
            _ => false,
        }
    };
    stick("left_stick")
        || stick("right_stick")
        || warmup_core::moved_trigger(read("left_trigger"))
        || warmup_core::moved_trigger(read("right_trigger"))
}

// ── The app-data store, cached ─────────────────────────────────────────────

/// The captures file, read once and kept in memory: the Calibration window
/// asks what a pad's model has learned every frame, and the app-data file
/// changes only when a capture is saved, renamed, picked, cleared — all
/// through here.
fn store_cache() -> &'static std::sync::RwLock<warmup_core::WarmupData> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<warmup_core::WarmupData>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(warmup_core::store_load()))
}

/// The capture `dev` runs on and the key it came under: the profile picked
/// for its id (the Calibration window's dropdown), else its model's.
pub(crate) fn effective_capture(dev: &str, device_type: &str) -> Option<(String, WarmupCapture)> {
    let g = store_cache().read().ok()?;
    if let Some(key) = g.picks.get(dev) {
        if let Some(c) = g.captures.get(key) {
            return Some((key.clone(), c.clone()));
        }
    }
    g.captures
        .get(device_type)
        .map(|c| (device_type.to_string(), c.clone()))
}

/// Every saved profile by key, for the dropdown.
pub(crate) fn capture_list() -> Vec<(String, WarmupCapture)> {
    store_cache()
        .read()
        .map(|g| {
            g.captures
                .iter()
                .map(|(k, c)| (k.clone(), c.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// A display name for a capture: its label, falling back to its model.
pub(crate) fn capture_label(c: &WarmupCapture) -> String {
    if c.name.is_empty() {
        c.device_type.clone()
    } else {
        c.name.clone()
    }
}

/// Re-read the file, after a write from outside this module.
pub(crate) fn refresh_store() {
    if let Ok(mut g) = store_cache().write() {
        *g = warmup_core::store_load();
    }
}

/// Tell `dev` to run on the capture under `key`. The dropdown writes this.
pub(crate) fn set_pick(dev: &str, key: &str) -> Result<(), String> {
    warmup_core::set_pick(dev, key)?;
    refresh_store();
    repin_live_model(dev, key);
    Ok(())
}

/// A pad that already carries a live model switches it to the newly picked
/// capture, at the state the pad stands at now: choosing a profile in the
/// dropdown reshapes the pad's output this second, not at the next connect.
fn repin_live_model(dev: &str, key: &str) {
    let Some(state) = flexinput_engine::eval::warmup_state(dev) else {
        return; // never seeded (no connect-time match): the next connect picks up the new profile
    };
    let cap = store_cache()
        .read()
        .ok()
        .and_then(|g| g.captures.get(key).cloned());
    if let Some(cap) = cap {
        flexinput_engine::eval::register_warmup(dev, cap, state);
    }
}

/// Relabel a capture (the dropdown's editable names).
pub(crate) fn rename_capture(key: &str, name: &str) -> Result<(), String> {
    warmup_core::rename_capture(key, name)?;
    refresh_store();
    Ok(())
}

/// A manual gyro calibration on a pad with a live model steers the model:
/// the measured rest says what the pad's bias IS right now, so the capture
/// shifts to pass through it — the shape the learning bought keeps driving
/// the pad as it warms and cools, only at the level the pad actually sits
/// at. Without this, a pad whose live profile is off its true level cannot
/// be fixed by calibrating: the profile's offset REPLACES the static one
/// the calibration writes, and the pad keeps drifting behind a scope that
/// reads aligned.
pub(crate) fn steer_live_model(dev: &str, measured: [f32; 3]) {
    let (Some(state), Some(applied), Some(cap)) = (
        flexinput_engine::eval::warmup_state(dev),
        flexinput_engine::eval::warmup_offset(dev),
        flexinput_engine::eval::warmup_capture(dev),
    ) else {
        return; // no live model: the static calibration is the whole story
    };
    if warmup_core::offset_dist(&measured, &applied) <= warmup_core::converge_tol(cap.warm.floor) {
        return; // the calibration confirms the model; nothing to move
    }
    let d = [
        measured[0] - applied[0],
        measured[1] - applied[1],
        measured[2] - applied[2],
    ];
    let steered = cap.shifted(&d);
    flexinput_engine::eval::register_warmup(dev, steered.clone(), state);
    // Persist when the profile is a stored one (the live model above is
    // what the pad rides on either way; the file keeps it for next time).
    if warmup_core::update_capture(&steered).is_ok() {
        refresh_store();
    }
}

/// Delete a capture, for the Calibration window's bin. Picks pointing at it
/// go with it (core prunes them) — and so does every pad whose live model
/// runs on it. The engine's override REPLACES the pad's static gyro offset,
/// so a model left registered after its capture is deleted keeps biasing the
/// pad's output by the offsets of a profile that no longer exists, out of
/// reach of the Calibration window and of the pad's own calibration.
pub(crate) fn remove_capture(key: &str) -> Result<(), String> {
    drop_live_models_of(key);
    warmup_core::remove_capture(key)?;
    refresh_store();
    Ok(())
}

/// Unregister every live model that resolves to the capture under `key` —
/// reached through a pick, or through its model's default entry. Reads the
/// store as it stands BEFORE the delete, while the capture is still there
/// to resolve against.
fn drop_live_models_of(key: &str) {
    for dev in flexinput_engine::eval::warmup_registered() {
        let dev_type = crate::panels::calibration::device_type_for(
            &dev,
            crate::model::is_steam_controller(&dev),
        );
        if effective_capture(&dev, &dev_type).is_some_and(|(k, _)| k == key) {
            flexinput_engine::eval::unregister_warmup(&dev);
        }
    }
}

/// The key a fresh capture of this model would take: the slug, or `slug#2`
/// when the slug is taken — the new-profile path for a pad whose connection
/// reads differently than the capture it inherited.
pub(crate) fn next_key(device_type: &str) -> String {
    store_cache()
        .read()
        .map(|g| warmup_core::next_capture_key(&g.captures, device_type))
        .unwrap_or_else(|_| device_type.to_string())
}

// ── Sessions ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Phase {
    /// The pad lies untouched on the table; the clock runs toward the first
    /// (cold) sample.
    ColdSoak,
    /// The pad is in hand, being used; the movement integrator runs.
    PickUp,
    /// The pad is due on the table for a 5 s sample.
    PutDown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LearnEnd {
    Saved,
    /// Never converged by the cap: nothing saved.
    NotConverged,
    Cancelled,
    /// The pad stopped streaming.
    Lost,
}

#[derive(Clone)]
struct Learn {
    dev: String,
    device_type: String,
    /// The store key this capture will be saved under: the model slug for
    /// the model's first capture, `slug#2` … for deliberate extras.
    key: String,
    name: String,
    phase: Phase,
    /// When the current phase began.
    phase_at: f64,
    started: f64,
    prev: f64,
    down: Down,
    samples: Vec<WarmupSample>,
    active_secs: f64,
    /// The last measured neutral state and its noise floor: the movement
    /// gate's reference.
    last_neutral: [f32; 3],
    floor: f32,
    /// When the pad was last picked up mid-prompt, for the "moved" note.
    moved_at: Option<f64>,
    result: Option<WarmupCapture>,
    /// True once the finished capture has been written to the store.
    saved: bool,
    end: Option<(f64, LearnEnd)>,
    armed: bool,
}

impl Learn {
    fn new(dev: String, device_type: String, key: String, name: String, now: f64) -> Self {
        Self {
            dev: dev.clone(),
            device_type,
            key,
            name,
            phase: Phase::ColdSoak,
            phase_at: now,
            started: now,
            prev: now,
            down: Down::new(dev),
            samples: Vec::new(),
            active_secs: 0.0,
            last_neutral: [0.0; 3],
            floor: warmup_core::CONVERGE_MIN,
            moved_at: None,
            result: None,
            saved: false,
            end: None,
            armed: false,
        }
    }

    /// Record a put-down's measurement as a sample, with the pad's IMU
    /// temperature if it's reporting one. `show` writes it to the app-data
    /// store, so the session itself has no side effects to test around.
    fn sample(&mut self, now: f64, c: cal::GyroCal, temp: Option<f32>) {
        self.samples.push(WarmupSample {
            temp,
            ..WarmupSample::new(now - self.started, c.offset, c.floor, self.active_secs)
        });
        self.last_neutral = c.offset;
        self.floor = c.floor.max(warmup_core::CONVERGE_MIN);
    }

    fn finish(&mut self, now: f64, e: LearnEnd) {
        self.end = Some((now, e));
    }

    /// The converged capture is built and the session ends; [`show`] writes
    /// it to the app-data store, so the flow itself has no side effects to
    /// test around. It carries the pad's name as its label.
    fn save(&mut self, now: f64) {
        match WarmupCapture::from_samples(
            &self.key,
            &self.device_type,
            warmup_core::now_epoch_secs(),
            self.samples.clone(),
            self.name.clone(),
        ) {
            Some(capture) => {
                self.result = Some(capture);
                self.finish(now, LearnEnd::Saved);
            }
            None => self.finish(now, LearnEnd::NotConverged),
        }
    }
}

impl Default for Learn {
    /// The placeholder `remove_temp` needs; a real session comes from
    /// [`request_learn`].
    fn default() -> Self {
        Self::new(
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            0.0,
        )
    }
}

fn learn_id() -> egui::Id {
    egui::Id::new("fxi_warmup_learn")
}
impl Default for Match {
    /// The placeholder `remove_temp` needs; a real session comes from
    /// [`request_match`].
    fn default() -> Self {
        Self {
            dev: String::new(),
            device_type: String::new(),
            name: String::new(),
            capture: None,
            fuse_s: MATCH_INIT_TIMEOUT_S,
            laid: false,
            waiting: false,
            down: Down::new(String::new()),
            started: 0.0,
            end: None,
            percent: None,
            armed: false,
            cal: None,
            shifted: None,
            mismatch: false,
            applied: false,
        }
    }
}

fn match_id() -> egui::Id {
    egui::Id::new("fxi_warmup_match")
}
fn passthrough_id() -> egui::Id {
    egui::Id::new("fxi_warmup_passthrough_applied")
}

/// Advance a running capture one frame.
fn step_learn(
    ctx: &egui::Context,
    s: &mut Learn,
    tabs: &mut [PatchTab],
    active_tab: usize,
    live: &LiveSignals,
    spike_settings: &SpikeSettings,
    now: f64,
) {
    if s.down.armed_at.is_none() {
        arm(tabs, active_tab, spike_settings, &s.dev);
        s.down.armed_at = Some(now);
        s.armed = true;
    }
    let dt = (now - s.prev).clamp(0.0, 1.0);
    s.prev = now;
    let batch = pull(&mut s.down, live, now);
    s.down.step(now, &batch);
    let moving = pad_moving(live, &s.dev, s.last_neutral, s.floor);
    // The pad's IMU temperature, if it publishes one (°C): recorded on every
    // sample so the runtime model can read its state off the sensor
    // (see `eval::warmup`).
    let temp = match live.get(&(s.dev.clone(), "temperature".to_string())) {
        Some(Signal::Float(t)) => Some(*t),
        _ => None,
    };

    if s.down.lost(now) {
        s.finish(now, LearnEnd::Lost);
        return;
    }

    match s.phase {
        Phase::ColdSoak => {
            // Restart on the window's own instability: a warm pad at rest is
            // steady at a NEW offset, and judging movement against the last
            // sample would restart the soak forever as the pad drifts warm.
            if !s.down.still(now) {
                s.moved_at = Some(now);
                s.down.restart();
            }
            if s.down.held(now) >= COLD_SOAK_S {
                // The soak's last 5 s is the cold sample: the pad has lain
                // untouched for two minutes. It doubles as the pad's gyro
                // calibration — the cold baseline lands on the nodes right
                // away, so a learned pad is a calibrated pad from its first
                // minute and the capture's endpoints sit on that baseline.
                match s.down.result(now, DOWN_S) {
                    Some(c) => {
                        s.sample(now, c, temp);
                        cal::apply_gyro(ctx, tabs, active_tab, &s.dev, c);
                        s.phase = Phase::PickUp;
                        s.phase_at = now;
                    }
                    None => s.down.restart(),
                }
            }
        }
        Phase::PickUp => {
            if moving {
                s.active_secs += dt;
            }
            if now - s.phase_at >= INTERVAL_S {
                s.phase = Phase::PutDown;
                s.phase_at = now;
                s.down.restart();
            }
        }
        Phase::PutDown => {
            // Steadiness is judged by the put-down window itself (its own
            // spread), not against the last sample: the point of a put-down
            // is that the pad has come to rest AT WHATEVER its current bias
            // is. A lift off the table breaks the stretch.
            if !s.down.still(now) {
                s.moved_at = Some(now);
                s.down.restart();
            }
            if now - s.phase_at > DOWN_GIVE_UP_S {
                // The prompt has been asking for two minutes: start the
                // window fresh so a half-moved pad can't complete it.
                s.down.restart();
                s.phase_at = now;
            }
            if let Some(c) = s.down.result(now, DOWN_S) {
                s.sample(now, c, temp);
                if s.samples.len() >= MIN_SAMPLES && warmup_core::converged(&s.samples) {
                    s.save(now);
                } else {
                    s.phase = Phase::PickUp;
                    s.phase_at = now;
                }
            }
        }
    }

    if s.end.is_none() && now - s.started > LEARN_MAX_S {
        if s.samples.len() >= MIN_SAMPLES && warmup_core::converged(&s.samples) {
            s.save(now);
        } else {
            s.finish(now, LearnEnd::NotConverged);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MatchEnd {
    Done,
    Cancelled,
    TimedOut,
    Lost,
}

/// A connect-time prompt started while a Steam Controller is being taken over shows
/// this stage first: FlexInput is cycling the pad's device nodes so the mask can close
/// the handles another program already has on it, which drops the pad out of
/// enumeration for a moment. Measuring a pad that is about to vanish is how the gyro
/// ends up uncalibrated after startup, so the prompt waits and says why. Where the
/// hand-over stands comes from the app each frame — it is the one that can see the pad
/// come back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Takeover {
    /// Its nodes are being cycled: the pad is out of enumeration, or on its way out.
    Pending,
    /// It is back and streaming; the measurement proper can begin.
    Back,
}

#[derive(Clone)]
struct Match {
    dev: String,
    device_type: String,
    name: String,
    /// True for as long as the pad is being handed over: the prompt draws the wait,
    /// nothing is sampled, and the timing windows restart when it ends.
    waiting: bool,
    /// The capture the pad runs on, and the key it came under. `None` for
    /// a pad whose model has never been learned: the session still lays it
    /// flat — the measured neutral state becomes the pad's static gyro
    /// calibration, so it joins with aligned axes — and its gyro stays
    /// gated out of the patch until then.
    capture: Option<(String, WarmupCapture)>,
    /// How long the prompt may ask for the pad to be laid flat, taken from
    /// settings (`gyro_neutral_secs`) when the prompt starts. The fuse is
    /// only the lay-down DETECTION window: once the pad is seen lying still
    /// it disarms and the [`MATCH_MEASURE_S`] measurement runs to its end.
    fuse_s: f64,
    /// Sticky: a still stretch has been seen — the pad is on the table, the
    /// countdown is over, and the measure is what is left.
    laid: bool,
    down: Down,
    started: f64,
    end: Option<(f64, MatchEnd)>,
    /// The state the pad was measured at, once it has been.
    percent: Option<f32>,
    armed: bool,
    /// The rest a profile-less pad ended with: `show` writes it as the
    /// pad's gyro calibration.
    cal: Option<GyroCal>,
    /// The capture re-anchored to the pad's measured level: `show` persists
    /// it; the engine already runs on it.
    shifted: Option<WarmupCapture>,
    /// The measured level sat further from the profile than ambient drift
    /// explains: the prompt says so, the profile stays as it was.
    mismatch: bool,
    /// The end's side effects (cal write, persist, gate) have run, once.
    applied: bool,
}

fn step_match(
    m: &mut Match,
    tabs: &[PatchTab],
    active_tab: usize,
    live: &LiveSignals,
    spike_settings: &SpikeSettings,
    now: f64,
    takeover: Option<Takeover>,
) {
    if m.waiting {
        // Nothing to sample yet: the pad is being taken away and handed back, and
        // arming its capture now would only be undone by the cycle. `None` means no
        // hand-over is being watched any more — the helper did not cycle this pad,
        // or the wait ran out — so the prompt carries on like any other.
        match takeover {
            Some(Takeover::Pending) => return,
            _ => {
                m.waiting = false;
                m.started = now;
                m.laid = false;
                m.down = Down::new(m.dev.clone());
            }
        }
    }
    if m.down.armed_at.is_none() {
        arm(tabs, active_tab, spike_settings, &m.dev);
        m.down.armed_at = Some(now);
        m.armed = true;
    }
    let batch = pull(&mut m.down, live, now);
    m.down.step(now, &batch);
    if m.down.lost(now) {
        m.end = Some((now, MatchEnd::Lost));
    } else if let Some(c) = m.down.result(now, MATCH_MEASURE_S) {
        if let Some((_, capture)) = &m.capture {
            let state =
                warmup_core::project_state(&c.offset, &capture.cold.gyro, &capture.warm.gyro);
            match capture.reanchor(&c.offset, c.floor, state) {
                // The pad's rest sits off the profile — a warmer room, a
                // winter bench: the whole curve moves to pass through the
                // measurement, so the axes are aligned from this second
                // and the cold→warm travel keeps following the pad.
                warmup_core::Reanchor::Shifted(c2) => {
                    flexinput_engine::eval::register_warmup(&m.dev, c2.clone(), state);
                    m.shifted = Some(c2);
                }
                // Off the profile by more than ambient explains: this is
                // another pad's capture. Register it as-is, say so, and
                // leave the file for the user to re-learn or re-pick.
                warmup_core::Reanchor::WayOff(_) => {
                    m.mismatch = true;
                    flexinput_engine::eval::register_warmup(&m.dev, capture.clone(), state);
                }
                warmup_core::Reanchor::Keep => {
                    flexinput_engine::eval::register_warmup(&m.dev, capture.clone(), state);
                }
            }
            m.percent = Some(state);
        } else {
            // No profile: the measured rest IS the calibration — `show`
            // writes it as the pad's static gyro offset.
            m.cal = Some(c);
        }
        m.end = Some((now, MatchEnd::Done));
    } else {
        if m.down.held(now) > 0.0 || m.down.at_rest_now(now) {
            // The pad is down — the last instant of samples are steady. The
            // countdown existed only to detect that; it disarms, and the
            // [`MATCH_MEASURE_S`] measure runs its full length even past
            // the fuse. A pad picked up again restarts the stretch, not the
            // countdown.
            m.laid = true;
        }
        if !m.laid && now - m.started > m.fuse_s {
            m.end = Some((now, MatchEnd::TimedOut));
        }
    }
}

// ── Entry points ───────────────────────────────────────────────────────────

/// The connect-time neutral measurement's settings, as the app publishes
/// them every frame: whether the flow runs at all, and its lay-down
/// countdown. Read by the Calibration window to say where the pad's warm-up
/// stands.
#[derive(Clone, Copy)]
pub(crate) struct ConnectNeutral {
    pub enabled: bool,
    pub secs: f32,
}

fn connect_neutral_id() -> egui::Id {
    egui::Id::new("fxi_gyro_neutral_connect")
}

pub(crate) fn set_connect_neutral(ctx: &egui::Context, s: ConnectNeutral) {
    ctx.data_mut(|d| d.insert_temp(connect_neutral_id(), s));
}

pub(crate) fn connect_neutral(ctx: &egui::Context) -> ConnectNeutral {
    ctx.data(|d| {
        d.get_temp::<ConnectNeutral>(connect_neutral_id()).unwrap_or(ConnectNeutral {
            enabled: true,
            secs: crate::settings::GYRO_NEUTRAL_SECS_MIN,
        })
    })
}

/// A pad's name as its device node shows it, for the prompt.
fn pad_name(tabs: &[PatchTab], active_tab: usize, dev: &str) -> String {
    tabs.get(active_tab)
        .and_then(|t| {
            t.canvas.snarl.node_ids().find(|(_, n)| {
                n.module_id == "device.source"
                    && n.params.get("device_id").and_then(|v| v.as_str()) == Some(dev)
            })
        })
        .map(|(_, n)| n.display_name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| dev.to_string())
}

/// Start a warm-up capture for `dev`, intended for a pad that has been
/// resting cold. `name` is the pad's, as its node shows it, and becomes the
/// capture's label; `key` is the store key to save under — the model slug
/// for the model's primary capture, `slug#2` … for a deliberate extra
/// (a wired connection that reads differently, a twin pad). [`cancel_learn`]
/// stops a running one; starting a second replaces the first.
pub(crate) fn request_learn(
    ctx: &egui::Context,
    live: &LiveSignals,
    dev: &str,
    device_type: &str,
    key: String,
    name: String,
) {
    if !live.contains_key(&(dev.to_string(), "gyro_x".to_string())) {
        return; // no gyro: nothing to learn
    }
    // A capture supersedes any connect-time measurement: one guided flow
    // owns a pad's capture at a time.
    cancel_match(ctx);
    let now = ctx.input(|i| i.time);
    let s = Learn::new(dev.to_string(), device_type.to_string(), key, name, now);
    ctx.data_mut(|d| d.insert_temp(learn_id(), s));
    ctx.request_repaint();
}

/// Stop a running capture. A capture that has converged (five agreeing
/// put-downs) is saved; an unfinished one is dropped.
pub(crate) fn cancel_learn(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        if let Some(mut s) = d.get_temp::<Learn>(learn_id()) {
            if s.end.is_none() {
                if s.samples.len() >= MIN_SAMPLES && warmup_core::converged(&s.samples) {
                    s.save(now);
                } else {
                    s.finish(now, LearnEnd::Cancelled);
                }
                d.insert_temp(learn_id(), s);
            }
        }
    });
}

pub(crate) fn learning(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<Learn>(learn_id())
            .is_some_and(|s| s.end.is_none())
    })
}

/// The pad whose connect-time measurement is running, for the Calibration
/// window's "skip".
pub(crate) fn matching(ctx: &egui::Context) -> Option<String> {
    ctx.data(|d| {
        d.get_temp::<Match>(match_id())
            .filter(|m| m.end.is_none())
            .map(|m| m.dev)
    })
}

/// Whether that measurement is still in its waiting stage — a Steam Controller whose
/// device nodes are being cycled, so the pad is off the desk and nothing is being
/// measured yet. The Calibration window words its status line accordingly.
pub(crate) fn match_waiting(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<Match>(match_id())
            .is_some_and(|m| m.end.is_none() && m.waiting)
    })
}

/// One line on the running capture, for the Calibration window: the phase,
/// the samples measured so far, and the seconds elapsed.
pub(crate) fn learn_status(ctx: &egui::Context) -> Option<(Phase, usize, f64)> {
    ctx.data(|d| {
        let s = d.get_temp::<Learn>(learn_id())?;
        (s.end.is_none()).then(|| (s.phase, s.samples.len(), s.prev - s.started))
    })
}

/// At connect: measure a gyro pad's neutral state once — the overlay lays
/// it flat, and its gyro stays gated out of the patch until the measurement
/// lands (a pad whose bias is unmeasured drifts cursors and chatters lean
/// mappings). With a capture, the measurement projects the pad onto the
/// cold→warm segment and registers the live model, re-anchoring the
/// profile's level to the measured state when the pad sits off it. Without
/// one, the measurement becomes the pad's static gyro calibration. No-op
/// when a match is already running, or the pad streams no gyro.
///
/// `takeover` starts the prompt in its waiting stage: the pad is a Steam
/// Controller whose device nodes are about to be cycled, so it is not on the desk to
/// lay flat yet and its gyro is not streaming to measure. The live- gyro check is
/// skipped for that case — the whole point is to show the prompt before the pad goes.
///
/// `fuse_s` is how long the prompt may ask for the pad to be laid flat
/// before it gives up (settings: `gyro_neutral_secs`, 3..=20 s); the
/// measurement itself is the fixed [`MATCH_MEASURE_S`] flat stretch. The app
/// never calls this when the feature is off (`gyro_neutral_on_connect`).
pub(crate) fn request_match(
    ctx: &egui::Context,
    tabs: &[PatchTab],
    active_tab: usize,
    live: &LiveSignals,
    dev: &str,
    device_type: &str,
    takeover: bool,
    fuse_s: f64,
) {
    if !takeover && !live.contains_key(&(dev.to_string(), "gyro_x".to_string())) {
        return;
    }
    if ctx.data(|d| {
        d.get_temp::<Match>(match_id())
            .is_some_and(|m| m.end.is_none())
    }) {
        return; // one pad is already measuring
    }
    let capture = effective_capture(dev, device_type);
    let now = ctx.input(|i| i.time);
    let name = pad_name(tabs, active_tab, dev);
    flexinput_engine::eval::set_gyro_gate(dev, true);
    let m = Match {
        dev: dev.to_string(),
        device_type: device_type.to_string(),
        name,
        capture,
        fuse_s: fuse_s.max(1.0),
        laid: false,
        waiting: takeover,
        down: Down::new(dev.to_string()),
        started: now,
        end: None,
        percent: None,
        armed: false,
        cal: None,
        shifted: None,
        mismatch: false,
        applied: false,
    };
    ctx.data_mut(|d| d.insert_temp(match_id(), m));
    ctx.request_repaint();
}

pub(crate) fn cancel_match(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        if let Some(mut m) = d.get_temp::<Match>(match_id()) {
            if m.end.is_none() {
                m.end = Some((now, MatchEnd::Cancelled));
                d.insert_temp(match_id(), m);
            }
        }
    });
}

/// The alpha a session's prompt draws at: 1 while it runs, fading out past
/// its outcome's hold. `None` once it's gone, and the session is dropped.
fn learn_alpha(s: &Learn, now: f64) -> Option<f32> {
    let (t, e) = match s.end {
        Some(x) => x,
        None => return Some(1.0),
    };
    let hold = if e == LearnEnd::Saved {
        HOLD_DONE_S
    } else {
        HOLD_END_S
    };
    let past = now - t - hold;
    (past < FADE_S).then(|| 1.0 - past.max(0.0) as f32 / FADE_S as f32)
}

fn match_alpha(m: &Match, now: f64) -> Option<f32> {
    let (t, e) = match m.end {
        Some(x) => x,
        None => return Some(1.0),
    };
    let hold = if e == MatchEnd::Done {
        HOLD_DONE_S
    } else {
        HOLD_END_S
    };
    let past = now - t - hold;
    (past < FADE_S).then(|| 1.0 - past.max(0.0) as f32 / FADE_S as f32)
}

/// Run the capture and the connect-time measurement, and draw their prompts
/// (call once per frame from `FlexInputApp::update`, beside the other
/// overlays). No-op without a session. `takeover` is where a Steam Controller's
/// hand-over stands, for a prompt that started in its waiting stage.
pub(crate) fn show(
    ctx: &egui::Context,
    tabs: &mut [PatchTab],
    active_tab: usize,
    live: &LiveSignals,
    spike_settings: &SpikeSettings,
    overlay_fps: u32,
    takeover: Option<Takeover>,
) {
    let now = ctx.input(|i| i.time);
    let mut learn = ctx.data_mut(|d| d.remove_temp::<Learn>(learn_id()));
    let mut matched = ctx.data_mut(|d| d.remove_temp::<Match>(match_id()));

    if let Some(s) = learn.as_mut() {
        if s.end.is_none() {
            step_learn(ctx, s, tabs, active_tab, live, spike_settings, now);
        }
        if s.end.is_some() && s.armed {
            spike::capture_stop(&s.dev);
            s.armed = false;
        }
        // The capture's file write happens here, once, when the converged
        // session ends — the session itself is pure. The pad that learned
        // the capture is pinned to it: of two identical models, the ten
        // minutes were spent on this one.
        if s.end.is_some() && s.result.is_some() && !s.saved {
            if let Some(c) = s.result.clone() {
                let _ = warmup_core::learn_capture(&s.dev, c.clone());
                refresh_store();
                // The pad that just finished its capture is warm: start its
                // live model at 100 % right away, so learning a capture
                // calibrates this pad, not just the model.
                flexinput_engine::eval::register_warmup(&s.dev, c, 1.0);
            }
            s.saved = true;
        }
    }
    if let Some(m) = matched.as_mut() {
        if m.end.is_none() {
            step_match(m, &*tabs, active_tab, live, spike_settings, now, takeover);
        }
        if m.end.is_some() && m.armed {
            spike::capture_stop(&m.dev);
            m.armed = false;
        }
        if m.end.is_some() && !m.applied {
            m.applied = true;
            // Measured, skipped, timed out or lost: the pad is done being
            // unmeasured, and its gyro goes back to the patch.
            flexinput_engine::eval::set_gyro_gate(&m.dev, false);
            if let Some(gcal) = m.cal {
                cal::apply_gyro(ctx, tabs, active_tab, &m.dev, gcal);
            }
            if let Some(c) = m.shifted.clone() {
                let _ = warmup_core::update_capture(&c);
                refresh_store();
            }
        }
    }

    // The capture owns the prompt while it runs (the user asked for it); a
    // connect-time measurement only shows when nothing is capturing.
    let l_alpha = learn.as_ref().and_then(|s| learn_alpha(s, now));
    let m_alpha = if l_alpha.is_some() {
        None
    } else {
        matched.as_ref().and_then(|m| match_alpha(m, now))
    };

    if l_alpha.is_none() && m_alpha.is_none() {
        // Nothing to draw: drop the sessions (already out of the data) so a
        // fresh one starts clean, and let a new viewport latch passthrough.
        ctx.data_mut(|d| d.remove_temp::<bool>(passthrough_id()));
        return;
    }

    let alpha = l_alpha.or(m_alpha).unwrap_or(1.0);
    let (overlay_pos, monitor_size) = crate::monitors::overlay_geometry(ctx);
    let viewport_id = egui::ViewportId::from_hash_of("fxi_warmup_overlay");
    let builder = egui::ViewportBuilder::default()
        .with_app_id(crate::APP_ID)
        .with_title(TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_mouse_passthrough(true)
        .with_active(false)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_position(overlay_pos)
        .with_inner_size(monitor_size);

    let learn_ref = learn.as_ref();
    let match_ref = matched.as_ref();

    ctx.show_viewport_immediate(viewport_id, builder, |vctx, _class| {
        // Geometry self-correction from inside the viewport (see overlay.rs).
        crate::monitors::keep_overlay_on_monitor(vctx);
        if vctx
            .data(|d| d.get_temp::<bool>(passthrough_id()))
            .is_none()
        {
            vctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
            vctx.data_mut(|d| d.insert_temp(passthrough_id(), true));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(vctx, |ui| {
                ui.set_opacity(alpha);
                let screen = ui.max_rect();
                if let Some(s) = learn_ref {
                    paint_learn(ui, screen, s, now);
                } else if let Some(m) = match_ref {
                    paint_match(ui, screen, m, now);
                }
            });
    });

    // Keep the sessions that still have a prompt to show; a faded-out one is
    // gone (its capture, if saved, is already on disk).
    if let Some(s) = learn.filter(|s| learn_alpha(s, now).is_some()) {
        ctx.data_mut(|d| d.insert_temp(learn_id(), s));
    }
    if let Some(m) = matched.filter(|m| match_alpha(m, now).is_some()) {
        ctx.data_mut(|d| d.insert_temp(match_id(), m));
    }
    // Pace the parent context (immediate viewports render with the parent);
    // this is also the rate the pads are read at.
    ctx.request_repaint_after(Duration::from_secs_f64(1.0 / overlay_fps.max(1) as f64));
}

// ── Prompts ────────────────────────────────────────────────────────────────

/// Seconds as `m:ss`.
/// Seconds as `m:ss`.
pub(crate) fn fmt_secs(secs: f64) -> String {
    let s = secs.max(0.0).round() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Degrees per second, to a useful precision.
fn fmt_dps(dps: f32) -> String {
    if dps.abs() >= 10.0 {
        format!("{dps:.0}")
    } else if dps.abs() >= 1.0 {
        format!("{dps:.1}")
    } else {
        format!("{dps:.2}")
    }
}

fn card_frame(p: &egui::Painter, screen: egui::Rect) -> egui::Rect {
    let card = egui::Rect::from_center_size(
        egui::pos2(screen.center().x, screen.top() + screen.height() * 0.42),
        egui::vec2(CARD_W, CARD_H),
    );
    p.rect_filled(card, 14.0, Color32::from_rgba_unmultiplied(18, 20, 24, 228));
    p.rect_stroke(
        card,
        14.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
        egui::StrokeKind::Inside,
    );
    card
}

fn center_text(p: &egui::Painter, card: egui::Rect, y: f32, msg: &str, size: f32, col: Color32) {
    p.text(
        egui::pos2(card.center().x, card.top() + y),
        Align2::CENTER_CENTER,
        msg,
        crate::settings::ui_font(size),
        col,
    );
}

fn paint_learn(ui: &egui::Ui, screen: egui::Rect, s: &Learn, now: f64) {
    let p = ui.painter();
    let card = card_frame(&p, screen);
    let vis = egui::pos2(card.center().x, card.top() + 98.0);
    let t = ui.input(|i| i.time);
    center_text(
        &p,
        card,
        26.0,
        "Gyro Warm-up",
        19.0,
        crate::settings::tinted_gray(235),
    );

    let moved = s.moved_at.is_some_and(|m| now - m < 1.5);
    let sample_line = format!(
        "{} put-downs · {} used",
        s.samples.len(),
        fmt_secs(s.active_secs)
    );
    let (msg, msg_col, sub, sub_col): (&str, Color32, String, Color32) = match s.end {
        Some((t_end, LearnEnd::Saved)) => {
            ring(&p, vis, 1.0, 1.0, None);
            check(&p, vis, ((now - t_end) / 0.3).clamp(0.0, 1.0) as f32);
            let cap = s.result.as_ref().unwrap();
            (
                "Warm-up learned",
                GREEN,
                format!(
                    "{} °/s of drift in {} · saved for {}",
                    fmt_dps(cap.drift_dps()),
                    fmt_secs(cap.time_to_warm_secs),
                    cap.device_type,
                ),
                crate::settings::tinted_gray(170),
            )
        }
        Some((_, LearnEnd::NotConverged)) => {
            ring(&p, vis, 1.0, 1.0, None);
            cross(&p, vis, ORANGE);
            (
                "It didn't stabilise",
                ORANGE,
                format!("{} put-downs · nothing saved", s.samples.len()),
                crate::settings::tinted_gray(150),
            )
        }
        Some((_, LearnEnd::Cancelled)) => {
            cross(&p, vis, crate::settings::tinted_gray(170));
            (
                "Warm-up capture cancelled",
                crate::settings::tinted_gray(210),
                String::new(),
                crate::settings::tinted_gray(150),
            )
        }
        Some((_, LearnEnd::Lost)) => {
            cross(&p, vis, crate::settings::tinted_gray(170));
            (
                "The controller stopped streaming",
                crate::settings::tinted_gray(210),
                "Nothing saved".into(),
                crate::settings::tinted_gray(150),
            )
        }
        None if s.phase == Phase::ColdSoak => {
            lay_down(ui, &p, vis, t);
            let left = (COLD_SOAK_S - s.down.held(now)).max(0.0);
            (
                if moved {
                    "Moved — the cold soak starts over"
                } else {
                    "Leave it on the table, untouched"
                },
                if moved {
                    ORANGE
                } else {
                    crate::settings::tinted_gray(230)
                },
                format!("cold soak · {} · {}", fmt_secs(left), sample_line),
                crate::settings::tinted_gray(150),
            )
        }
        None if s.phase == Phase::PickUp => {
            ring(
                &p,
                vis,
                ((now - s.phase_at) / INTERVAL_S).clamp(0.0, 1.0) as f32,
                1.0,
                Some(t),
            );
            (
                "Take it in hand and play",
                crate::settings::tinted_gray(230),
                format!(
                    "{} · put-down in {}",
                    sample_line,
                    fmt_secs((INTERVAL_S - (now - s.phase_at)).max(0.0))
                ),
                crate::settings::tinted_gray(150),
            )
        }
        None => {
            lay_down(ui, &p, vis, t);
            (
                if moved {
                    "Picked up — lay it down again"
                } else {
                    "Put it down on a flat table"
                },
                if moved {
                    ORANGE
                } else {
                    crate::settings::tinted_gray(230)
                },
                format!("keep it down · {}", sample_line),
                crate::settings::tinted_gray(150),
            )
        }
    };
    center_text(&p, card, 164.0, msg, 16.0, msg_col);
    if !sub.is_empty() {
        center_text(&p, card, 187.0, &sub, 13.0, sub_col);
    }
    center_text(
        &p,
        card,
        212.0,
        &s.name,
        12.0,
        crate::settings::tinted_gray(140),
    );
}

fn paint_match(ui: &egui::Ui, screen: egui::Rect, m: &Match, now: f64) {
    let p = ui.painter();
    let card = card_frame(&p, screen);
    let vis = egui::pos2(card.center().x, card.top() + 98.0);
    let t = ui.input(|i| i.time);
    // A pad whose model has a capture gets a WARM-UP measurement: the
    // reading says where on the cold→warm curve it stands. A pad without
    // one gets an INITIALIZATION calibration — same 5 s flat window the
    // Calibration window's own calibration uses, and a short grace to put
    // the pad down: nothing thermal is being measured, so nothing is being
    // named that isn't.
    center_text(
        &p,
        card,
        26.0,
        if m.capture.is_some() {
            "Gyro Warm-up"
        } else {
            "Gyro Calibration"
        },
        19.0,
        crate::settings::tinted_gray(235),
    );

    let (msg, msg_col, sub, sub_col): (String, Color32, String, Color32) = match m.end {
        Some((t_end, MatchEnd::Done)) => {
            ring(&p, vis, 1.0, 1.0, None);
            check(&p, vis, ((now - t_end) / 0.3).clamp(0.0, 1.0) as f32);
            if m.capture.is_none() {
                (
                    "Neutral state measured".into(),
                    GREEN,
                    "its gyro starts calibrated from here".into(),
                    crate::settings::tinted_gray(170),
                )
            } else if m.mismatch {
                (
                    "Warm-up state measured".into(),
                    GREEN,
                    "the saved profile doesn't fit this pad · re-learn advised".into(),
                    crate::settings::tinted_gray(170),
                )
            } else if m.shifted.is_some() {
                let pct = (m.percent.unwrap_or(0.0) * 100.0).round() as i32;
                (
                    "Warm-up state measured".into(),
                    GREEN,
                    format!("the profile moved to its level · the pad is {pct}% warm"),
                    crate::settings::tinted_gray(170),
                )
            } else {
                let pct = (m.percent.unwrap_or(0.0) * 100.0).round() as i32;
                (
                    "Warm-up state measured".into(),
                    GREEN,
                    format!("the pad is {pct}% warm · its calibration follows"),
                    crate::settings::tinted_gray(170),
                )
            }
        }
        Some((_, MatchEnd::TimedOut)) => {
            cross(&p, vis, crate::settings::tinted_gray(170));
            (
                "It wasn't laid down".into(),
                crate::settings::tinted_gray(210),
                format!("using {}'s saved calibration", m.device_type),
                crate::settings::tinted_gray(150),
            )
        }
        Some((_, MatchEnd::Cancelled)) => {
            cross(&p, vis, crate::settings::tinted_gray(170));
            (
                "Skipped".into(),
                crate::settings::tinted_gray(210),
                String::new(),
                Color32::GRAY,
            )
        }
        Some((_, MatchEnd::Lost)) => {
            cross(&p, vis, crate::settings::tinted_gray(170));
            (
                "The controller stopped streaming".into(),
                crate::settings::tinted_gray(210),
                String::new(),
                Color32::GRAY,
            )
        }
        None if m.waiting => {
            // The pad is being handed over rather than laid flat: FlexInput is cycling
            // its device nodes so the mask can close the handles another program
            // already had on it, which takes the controller out and back again. No
            // countdown: how long that takes is Windows' business, and the stage ends
            // when the pad is seen back on the desk.
            ring(&p, vis, 0.0, 1.0, Some(t));
            (
                "Taking exclusive control".into(),
                crate::settings::tinted_gray(230),
                "the controller drops out and comes back · its calibration follows".into(),
                crate::settings::tinted_gray(150),
            )
        }
        None => {
            lay_down(ui, &p, vis, t);
            let held = m.down.held(now);
            ring(
                &p,
                vis,
                (held / MATCH_MEASURE_S).clamp(0.0, 1.0) as f32,
                1.0,
                Some(t),
            );
            let (title, sub) = if m.laid {
                // Down and being measured: the lay-down countdown is over,
                // the ring carries the last seconds of the flat measure.
                (
                    "Measuring".into(),
                    format!(
                        "keep it flat · {}",
                        fmt_secs((MATCH_MEASURE_S - held).max(0.0))
                    ),
                )
            } else {
                (
                    "Lay the controller flat".into(),
                    if m.capture.is_some() {
                        format!(
                            "measuring where its warm-up stands · {}",
                            fmt_secs((m.fuse_s - (now - m.started)).max(0.0))
                        )
                    } else {
                        format!(
                            "measuring its neutral state · gyro paused · {}",
                            fmt_secs((m.fuse_s - (now - m.started)).max(0.0))
                        )
                    },
                )
            };
            (
                title,
                crate::settings::tinted_gray(230),
                sub,
                crate::settings::tinted_gray(150),
            )
        }
    };
    center_text(&p, card, 164.0, &msg, 16.0, msg_col);
    if !sub.is_empty() {
        center_text(&p, card, 187.0, &sub, 13.0, sub_col);
    }
    center_text(
        &p,
        card,
        212.0,
        &m.name,
        12.0,
        crate::settings::tinted_gray(140),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, RwLock};

    const DT: f64 = 1.0 / 60.0;

    fn settings() -> SpikeSettings {
        Arc::new(RwLock::new(HashMap::new()))
    }

    /// A pad at rest at `off`, with gravity on z.
    fn live_at(dev: &str, off: [f32; 3]) -> LiveSignals {
        let mut m = LiveSignals::new();
        for (pin, v) in [
            ("gyro_x", off[0]),
            ("gyro_y", off[1]),
            ("gyro_z", off[2]),
            ("accel_x", 0.0),
            ("accel_y", 0.0),
            ("accel_z", 0.125),
        ] {
            m.insert((dev.to_string(), pin.to_string()), Signal::Float(v));
        }
        m
    }

    /// Run a capture from `from` to `to`: every frame reads `a`, or `a` and
    /// `b` alternating when `flip` — a pad being shaken.
    fn run_learn(
        ctx: &egui::Context,
        s: &mut Learn,
        st: &SpikeSettings,
        a: &LiveSignals,
        b: &LiveSignals,
        flip: bool,
        from: f64,
        to: f64,
    ) -> f64 {
        let mut t = from;
        let mut n = 0;
        while t < to {
            t += DT;
            let live = if flip && n % 2 == 1 { b } else { a };
            step_learn(ctx, s, &mut [], 0, live, st, t);
            n += 1;
            if s.end.is_some() {
                break;
            }
        }
        t
    }

    fn run_match(
        m: &mut Match,
        st: &SpikeSettings,
        a: &LiveSignals,
        b: &LiveSignals,
        flip: bool,
        from: f64,
        to: f64,
    ) -> f64 {
        let mut t = from;
        let mut n = 0;
        while t < to {
            t += DT;
            let live = if flip && n % 2 == 1 { b } else { a };
            step_match(m, &[], 0, live, st, t, None);
            n += 1;
            if m.end.is_some() {
                break;
            }
        }
        t
    }

    /// A model whose drift is 10 °/s of yaw, warm in 5 minutes.
    fn test_match(dev: &str) -> Match {
        let samples = vec![
            WarmupSample::new(0.0, [0.0; 3], 1e-4, 0.0),
            WarmupSample::new(300.0, [0.01, 0.0, 0.0], 1e-4, 290.0),
        ];
        let cap =
            WarmupCapture::from_samples("testpad", "testpad", 0, samples, "Testpad").unwrap();
        Match {
            dev: dev.to_string(),
            device_type: "testpad".into(),
            name: "Pad".into(),
            capture: Some(("testpad".into(), cap)),
            fuse_s: MATCH_TIMEOUT_S,
            laid: false,
            waiting: false,
            down: Down::new(dev.to_string()),
            started: 0.0,
            end: None,
            percent: None,
            armed: false,
            cal: None,
            shifted: None,
            mismatch: false,
            applied: false,
        }
    }

    #[test]
    fn the_cold_soak_yields_the_first_sample() {
        let ctx = egui::Context::default();
        let st = settings();
        let dev = "gilrs:soak:0";
        let cold = [0.001, 0.0, -0.001];
        let live = live_at(dev, cold);
        let mut s = Learn::new(
            dev.into(),
            "testpad".into(),
            "testpad".into(),
            "Pad".into(),
            0.0,
        );
        let t = run_learn(&ctx, &mut s, &st, &live, &live, false, 0.0, 125.0);
        assert_eq!(s.phase, Phase::PickUp, "the soak completes");
        assert_eq!(s.samples.len(), 1);
        for i in 0..3 {
            assert!(
                (s.samples[0].gyro[i] - cold[i]).abs() < 1e-5,
                "cold offset measured: {:?}",
                s.samples[0]
            );
        }
        assert!(
            s.samples[0].t_secs >= COLD_SOAK_S,
            "sample only after the soak: {}",
            s.samples[0].t_secs
        );
        assert!(s.end.is_none() && t > 120.0);
    }

    #[test]
    fn a_full_capture_converges_and_ends_saved() {
        let ctx = egui::Context::default();
        let st = settings();
        let dev = "gilrs:full:0";
        let cold = [0.001, 0.0, 0.0];
        let warm = [0.004, 0.0, 0.0];
        let cold_live = live_at(dev, cold);
        let mut s = Learn::new(
            dev.into(),
            "testpad".into(),
            "testpad".into(),
            "Pad".into(),
            0.0,
        );
        let mut t = run_learn(&ctx, &mut s, &st, &cold_live, &cold_live, false, 0.0, 125.0);
        // Four put-downs, each after a minute in hand. The warm rest sits
        // 6 °/s from the cold one: past the movement gate, so the old
        // "moving = far from the last sample" rule would have restarted
        // every put-down — a put-down is judged by its own steadiness.
        for k in 0..4 {
            let moving = live_at(dev, [cold[0] + 0.02, 0.0, 0.0]);
            let to = s.phase_at + INTERVAL_S + 0.5;
            t = run_learn(&ctx, &mut s, &st, &moving, &moving, false, t, to);
            assert_eq!(s.phase, Phase::PutDown, "a put-down is due (cycle {k})");
            let warm_live = live_at(dev, warm);
            let to = s.phase_at + DOWN_S + 2.0;
            t = run_learn(&ctx, &mut s, &st, &warm_live, &warm_live, false, t, to);
        }
        assert_eq!(s.samples.len(), 5);
        assert_eq!(s.end.map(|(_, e)| e), Some(LearnEnd::Saved));
        let cap = s.result.clone().unwrap();
        assert_eq!(cap.name, "Pad", "the capture carries the pad's name");
        assert_eq!(cap.device_type, "testpad", "keyed by the model");
        assert_eq!(cap.key, "testpad", "the primary capture wears the slug");
        assert!(
            (cap.cold.gyro[0] - 0.001).abs() < 1e-5,
            "cold: {:?}",
            cap.cold
        );
        assert!(
            (cap.warm.gyro[0] - 0.004).abs() < 1e-5,
            "warm: {:?}",
            cap.warm
        );
        assert!(
            (cap.drift_dps() - 6.0).abs() < 0.2,
            "drift: {}",
            cap.drift_dps()
        );
        assert!(!s.saved, "the file write is show()'s, not the session's");
    }

    #[test]
    fn shaking_the_pad_mid_soak_restarts_the_clock() {
        let ctx = egui::Context::default();
        let st = settings();
        let dev = "gilrs:shake:0";
        let cold = [0.001, 0.0, 0.0];
        let a = live_at(dev, cold);
        let b = live_at(dev, [0.06, 0.0, 0.0]);
        let mut s = Learn::new(
            dev.into(),
            "testpad".into(),
            "testpad".into(),
            "Pad".into(),
            0.0,
        );
        let t = run_learn(&ctx, &mut s, &st, &a, &b, false, 0.0, 60.0);
        assert!(
            s.down.held(t) > 55.0,
            "a steady soak clock: {}",
            s.down.held(t)
        );
        let t = run_learn(&ctx, &mut s, &st, &a, &b, true, t, 75.0);
        assert!(s.down.held(t) < 1.0, "shaking resets the soak clock");
        assert_eq!(s.samples.len(), 0, "no sample mid-soak");
        assert_eq!(s.phase, Phase::ColdSoak);
    }

    #[test]
    fn putdowns_that_never_agree_end_unsaved() {
        let ctx = egui::Context::default();
        let st = settings();
        let dev = "gilrs:drift:0";
        let mut s = Learn::new(
            dev.into(),
            "testpad".into(),
            "testpad".into(),
            "Pad".into(),
            0.0,
        );
        let a = live_at(dev, [0.001, 0.0, 0.0]);
        let mut t = run_learn(&ctx, &mut s, &st, &a, &a, false, 0.0, 125.0);
        // The pad's rest walks in a 2 °/s cycle: every three put-downs
        // disagree, so the capture never converges and the cap ends it with
        // nothing saved. Rests stay under the 10 °/s bias-plausibility guard
        // (above it, `gyro_cal` rejects the rest and no put-down lands at all
        // — the production session is bounded by `LEARN_MAX_S` either way).
        let moving = live_at(dev, [0.03, 0.0, 0.0]);
        let rests: Vec<LiveSignals> = [0.001f32, 0.002, 0.003]
            .iter()
            .map(|r| live_at(dev, [*r, 0.0, 0.0]))
            .collect();
        let mut k = 0;
        while t < LEARN_MAX_S && s.end.is_none() {
            t = run_learn(&ctx, &mut s, &st, &moving, &moving, false, t, t + 65.0);
            t = run_learn(
                &ctx,
                &mut s,
                &st,
                &rests[k % 3],
                &rests[k % 3],
                false,
                t,
                t + 7.0,
            );
            k += 1;
        }
        assert_eq!(s.end.map(|(_, e)| e), Some(LearnEnd::NotConverged));
        assert!(
            s.result.is_none(),
            "a capture that never agrees saves nothing"
        );
        assert!(s.samples.len() >= 5, "many put-downs: {}", s.samples.len());
    }

    #[test]
    fn the_connect_measurement_projects_and_registers() {
        let st = settings();
        let dev = "gilrs:match:0";
        let mut m = test_match(dev);
        let live = live_at(dev, [0.005, 0.0, 0.0]);
        run_match(&mut m, &st, &live, &live, false, 0.0, 20.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::Done));
        let pct = m.percent.unwrap();
        assert!((pct - 0.5).abs() < 0.05, "half warm: {pct}");
        // The engine's model for the pad starts at that state.
        assert_eq!(flexinput_engine::eval::warmup_state(dev), Some(pct));
        flexinput_engine::eval::unregister_warmup(dev);
    }

    /// A pad whose model has never been learned still gets the connect
    /// gate: lay flat, and the measured rest becomes its static gyro
    /// calibration — the pad joins with aligned axes, its gyro unmapped
    /// until then, instead of drifting a cursor on an unmeasured bias.
    #[test]
    fn a_profile_less_match_lands_a_calibration() {
        let st = settings();
        let dev = "gilrs:noprof:0";
        let mut m = test_match(dev);
        m.capture = None;
        let live = live_at(dev, [0.004, 0.001, 0.0]);
        run_match(&mut m, &st, &live, &live, false, 0.0, 20.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::Done));
        let cal = m.cal.expect("the rest was measured");
        assert!((cal.offset[0] - 0.004).abs() < 1e-4, "rest taken as calibration");
        assert_eq!(
            flexinput_engine::eval::warmup_state(dev),
            None,
            "no profile: no live model"
        );
    }

    /// Ambient shift: the pad rests off the profile's curve. The live
    /// model moves to pass through the measurement — aligned axes from
    /// the first second, the learned shape still driving the travel.
    #[test]
    fn a_stale_profile_reanchors_to_the_pad() {
        let st = settings();
        let dev = "gilrs:reanchor:0";
        let mut m = test_match(dev);
        let live = live_at(dev, [0.0033, 0.002, 0.0]);
        run_match(&mut m, &st, &live, &live, false, 0.0, 20.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::Done));
        assert!(m.shifted.is_some(), "the profile moved");
        assert!(!m.mismatch, "within ambient");
        let cap = flexinput_engine::eval::warmup_capture(dev).expect("model live");
        let state = m.percent.unwrap();
        let off = cap.offset_at(state);
        assert!((off[1] - 0.002).abs() < 1e-6, "the model passes through the rest");
        flexinput_engine::eval::unregister_warmup(dev);
    }

    /// A reading miles off the profile is another pad's capture, not an
    /// ambient move: the model runs on the profile as-is and the session
    /// says so, instead of silently rewriting it.
    #[test]
    fn a_way_off_profile_is_left_as_it_is() {
        let st = settings();
        let dev = "gilrs:wayoff:0";
        let mut m = test_match(dev);
        // 0.0026 units ≈ 5.2 °/s off the curve: past the ambient cap, and
        // inside the 10 °/s plausibility guard that rejects absurd rests.
        let live = live_at(dev, [0.005, 0.0026, 0.0]);
        run_match(&mut m, &st, &live, &live, false, 0.0, 20.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::Done));
        assert!(m.mismatch, "the prompt will say re-learn");
        assert!(m.shifted.is_none(), "the capture is not rewritten");
        flexinput_engine::eval::unregister_warmup(dev);
    }

    /// A manual gyro calibration on a pad with a live model steers the
    /// model, not just the static param the model replaces: the measured
    /// rest moves the whole curve to pass through it, shape intact.
    #[test]
    fn a_manual_calibration_steers_the_live_model() {
        let dev = "gilrs:steer:0";
        let samples = vec![
            WarmupSample::new(0.0, [0.0; 3], 1e-4, 0.0),
            WarmupSample::new(300.0, [0.01, 0.0, 0.0], 1e-4, 290.0),
        ];
        let cap =
            WarmupCapture::from_samples("steerpad", "steerpad", 0, samples, "Steer").unwrap();
        flexinput_engine::eval::register_warmup(dev, cap, 0.0);

        steer_live_model(dev, [0.001, 0.002, 0.0]);

        let moved = flexinput_engine::eval::warmup_capture(dev).expect("model live");
        assert!((moved.cold.gyro[1] - 0.002).abs() < 1e-6, "cold at the measurement");
        assert!((moved.warm.gyro[1] - 0.002).abs() < 1e-6, "warm moved with it");
        assert!(
            (moved.warm.gyro[0] - moved.cold.gyro[0] - 0.01).abs() < 1e-6,
            "the learned drift survives"
        );
        assert_eq!(
            flexinput_engine::eval::warmup_state(dev),
            Some(0.0),
            "the pad keeps its state"
        );
        flexinput_engine::eval::unregister_warmup(dev);
    }

    #[test]
    fn a_pad_never_laid_down_times_out() {
        let st = settings();
        let dev = "gilrs:late:0";
        let mut m = test_match(dev);
        let a = live_at(dev, [0.05, 0.0, 0.0]);
        let b = live_at(dev, [-0.05, 0.0, 0.0]);
        run_match(&mut m, &st, &a, &b, true, 0.0, 70.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::TimedOut));
        assert_eq!(flexinput_engine::eval::warmup_state(dev), None);
    }

    /// The fuse is only the lay-down DETECTION window: a pad put down inside
    /// the countdown disarms it, and the full 3 s flat measure runs to its
    /// end — well past the fuse — instead of being cut off mid-stretch.
    #[test]
    fn a_pad_laid_down_inside_the_countdown_finishes_past_it() {
        let st = settings();
        let dev = "gilrs:laid_late:0";
        let mut m = test_match(dev);
        m.capture = None;
        m.fuse_s = 3.0;
        let a = live_at(dev, [0.05, 0.0, 0.0]);
        let b = live_at(dev, [-0.05, 0.0, 0.0]);
        let rest = live_at(dev, [0.002, 0.001, 0.0]);
        // Shaken for 2 s — inside the 3 s fuse — then laid flat and left.
        let mut t = 0.0;
        let mut n = 0;
        while t < 20.0 && m.end.is_none() {
            t += DT;
            let live = if t < 2.0 {
                if n % 2 == 1 {
                    &b
                } else {
                    &a
                }
            } else {
                &rest
            };
            step_match(&mut m, &[], 0, live, &st, t, None);
            n += 1;
        }
        assert!(m.laid, "the pad went down inside the fuse");
        assert_eq!(
            m.end.map(|(_, e)| e),
            Some(MatchEnd::Done),
            "the measure ran its full 3 s past the fuse, it was not cut off"
        );
        assert!(m.cal.is_some(), "the rest landed as calibration");
    }

    /// A Steam Controller being handed over is not on the desk to be laid flat: its
    /// prompt waits out the cycle. Far past the measurement's fuse, nothing has been
    /// sampled, nothing has been armed and nothing has timed out — the wait ends when
    /// the app says the pad is back, not when a clock runs down, because the clock would
    /// expire on a pad that is merely absent.
    #[test]
    fn a_waiting_prompt_measures_nothing_until_the_pad_is_back() {
        let st = settings();
        let dev = "gilrs:takeover:0";
        let mut m = test_match(dev);
        m.capture = None;
        m.waiting = true;
        let live = live_at(dev, [0.05, 0.0, 0.0]);
        let mut t = 0.0;
        while t < MATCH_TIMEOUT_S * 2.0 {
            t += DT;
            step_match(&mut m, &[], 0, &live, &st, t, Some(Takeover::Pending));
        }
        assert!(m.waiting, "the wait is the app's to end, not a timeout's");
        assert!(m.end.is_none(), "a pad that was never on the desk cannot have timed out");
        assert!(m.cal.is_none() && !m.armed, "nothing sampled, no capture armed");
        assert_eq!(flexinput_engine::eval::warmup_state(dev), None);
        // The pad is back: the stage ends, and its own window starts from here rather
        // than from the prompt's first frame — otherwise the wait alone would have
        // spent the fuse.
        step_match(&mut m, &[], 0, &live, &st, t, Some(Takeover::Back));
        assert!(!m.waiting, "measuring now");
        assert_eq!(m.started, t, "the fuse restarts at the hand-over");
        assert!(m.armed, "the capture is armed now that the pad is here");
    }

    /// A prompt that was started waiting but whose hand-over never materialised (the
    /// apply cycled nothing for this pad) must not sit out the session: with no
    /// hand-over being watched any more it measures like any other pad.
    #[test]
    fn a_waiting_prompt_without_a_hand_over_carries_on() {
        let st = settings();
        let dev = "gilrs:takeover_none:0";
        let mut m = test_match(dev);
        m.capture = None;
        m.waiting = true;
        let live = live_at(dev, [0.0; 3]);
        step_match(&mut m, &[], 0, &live, &st, 1.0, None);
        assert!(!m.waiting, "nothing to wait for");
        assert_eq!(m.started, 1.0);
    }

    /// Initialization calibration is not a warm-up measurement: a pad with
    /// no profile gets the short fuse, not the 60 s the thermal projection
    /// is worth. The measurement itself is the fixed [`MATCH_MEASURE_S`]
    /// flat stretch either way.
    #[test]
    fn a_profile_less_init_gives_up_early() {
        let st = settings();
        let dev = "gilrs:late_init:0";
        let mut m = test_match(dev);
        m.capture = None;
        m.fuse_s = MATCH_INIT_TIMEOUT_S;
        let a = live_at(dev, [0.05, 0.0, 0.0]);
        let b = live_at(dev, [-0.05, 0.0, 0.0]);
        let t = run_match(&mut m, &st, &a, &b, true, 0.0, 20.0);
        assert_eq!(m.end.map(|(_, e)| e), Some(MatchEnd::TimedOut));
        assert!(
            t >= MATCH_INIT_TIMEOUT_S && t < MATCH_TIMEOUT_S,
            "the init fuse is short: ran to {t}"
        );
        assert!(m.cal.is_none(), "no rest measured");
    }

    /// A seeded capture, and its key doubles as the device type so a pick
    /// resolves it through the store cache alone.
    fn seeded(key: &str) -> WarmupCapture {
        WarmupCapture::from_samples(
            key,
            key,
            0,
            vec![
                WarmupSample::new(0.0, [0.0; 3], 0.01, 0.0),
                WarmupSample::new(300.0, [0.0, 0.5, 0.5], 0.01, 280.0),
            ],
            "Seed",
        )
        .expect("two samples make a capture")
    }

    /// Deleting a capture must drop the live model that ran on it. The
    /// engine's override replaces the pad's static gyro offset, so a model
    /// left registered after its profile is deleted keeps biasing the pad's
    /// output by offsets from a capture that no longer exists — and is out
    /// of reach of both the Calibration window and the pad's own calibration.
    #[test]
    fn a_deleted_capture_drops_the_live_model() {
        let dev = "gilrs:drop_test:0";
        let keep = "gilrs:keep_test:0";
        let key = "drop_test_model";
        let other = "keep_test_model";
        {
            let mut g = store_cache().write().unwrap();
            g.captures.insert(key.into(), seeded(key));
            g.captures.insert(other.into(), seeded(other));
            g.picks.insert(dev.into(), key.into());
            g.picks.insert(keep.into(), other.into());
        }
        flexinput_engine::eval::register_warmup(dev, seeded(key), 1.0);
        flexinput_engine::eval::register_warmup(keep, seeded(other), 1.0);

        drop_live_models_of(key);

        assert_eq!(
            flexinput_engine::eval::warmup_state(dev),
            None,
            "model dropped"
        );
        assert!(
            flexinput_engine::eval::warmup_state(keep).is_some(),
            "the other pad lives"
        );

        // Leave the global cache as it was for the tests running beside this.
        flexinput_engine::eval::unregister_warmup(keep);
        let mut g = store_cache().write().unwrap();
        g.captures.remove(key);
        g.captures.remove(other);
        g.picks.remove(dev);
        g.picks.remove(keep);
    }

    /// Picking a different profile for a live pad moves the engine's model
    /// to the new capture at the pad's current state: the dropdown acts on
    /// the pad's output immediately, not at the next connect.
    #[test]
    fn a_new_pick_moves_the_live_model_to_it() {
        let dev = "gilrs:repin_test:0";
        let (a, b) = ("repin_a", "repin_b");
        {
            let mut g = store_cache().write().unwrap();
            g.captures.insert(a.into(), seeded(a));
            g.captures.insert(b.into(), seeded(b));
        }
        flexinput_engine::eval::register_warmup(dev, seeded(a), 0.5);

        repin_live_model(dev, b);

        let cap = flexinput_engine::eval::warmup_capture(dev).expect("pad still live");
        assert_eq!(cap.key, b, "the new capture drives the pad");
        assert_eq!(
            flexinput_engine::eval::warmup_state(dev),
            Some(0.5),
            "at its state"
        );

        flexinput_engine::eval::unregister_warmup(dev);
        let mut g = store_cache().write().unwrap();
        g.captures.remove(a);
        g.captures.remove(b);
    }
}
