//! Per-device calibration window.
//!
//! Opened from a device.source node's "Calibrate" button. Shows one section per
//! applicable calibration routine for the device family: Gyro, Sticks, Triggers.
//!
//! Live signals come from the I/O thread's raw `device_signals` map. The window
//! displays *calibrated* values by re-applying the node's current params at
//! draw time — same arithmetic the engine uses — so during a Gyro session the
//! user sees the lines visibly close in on 0 as new offsets are written.
//!
//! Per-session UI state lives in `egui::Memory` keyed by NodeId.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use eframe::egui;
use egui::{Color32, Pos2, Sense, Stroke};
use egui_snarl::NodeId;
use flexinput_core::automap;
use flexinput_core::Signal;
use flexinput_devices::click_gate::{
    self, ClickGateConfig, ClickGateSettings, ClickPlot, ClickScope, JoltAnalyzer, PlotPoint,
};
use flexinput_devices::gyro::{ACCEL_REF_G, GYRO_REF_DPS};
use serde_json::Value;

use crate::canvas::viewer::glyphs;
use crate::canvas::Canvas;

// ── Layout / typography constants ────────────────────────────────────────────

/// Fraction of the window width the right widget column (scopes, sticks,
/// triggers) takes. It hugs the window's right edge; the left text column fills
/// whatever is left, wrapping as the window narrows.
const RIGHT_FRAC: f32 = 0.60;
/// Narrowest the right widget column gets.
const RIGHT_MIN_W: f32 = 360.0;
/// Narrowest the left text column gets — the visuals give way below this.
const LEFT_MIN_W: f32 = 240.0;
/// Room kept clear of the window's right edge (the resize grip).
const RIGHT_PAD: f32 = 4.0;

/// Gap between the two side-by-side vectorscopes / triggers.
const SCOPE_GAP_FRAC: f32 = 0.03;

/// Gyro-scope aspect ratio: width / height. Mockup is ~2.6× wider than tall.
const SCOPE_ASPECT: f32 = 2.4;

/// Body / instruction font size. Mockup's instruction text is roughly 3× the
/// default `.small()` (which is ~10 px); 16 px lands close.
const INSTRUCT_SIZE: f32 = 15.0;
/// Orange used to highlight action verbs / key steps in instruction text.
const ORANGE: Color32 = Color32::from_rgb(220, 160, 40);

// Analog-trigger silhouette SVG (gray + black stroke). Used as the
// background glyph behind each trigger's live-fill bar.
const ATRIG_SVG: &[u8] = include_bytes!("../../../../app/assets/Atrig.svg");

// ── Capability detection ─────────────────────────────────────────────────────

#[derive(Clone, Copy)]
pub struct CalCaps {
    pub gyro: bool,
    pub sticks: bool,
    /// Which sticks the device actually has. A Joy-Con half reports ONE, and
    /// drawing both left an empty scope the user could never fill — it looked
    /// like a broken stick rather than a stick that does not exist.
    pub left_stick: bool,
    pub right_stick: bool,
    pub triggers: bool,
    /// Device reports absolute orientation (`orientation` pin) and so can have
    /// a baseline pose captured.
    pub orientation: bool,
}

impl CalCaps {
    pub fn any(self) -> bool {
        self.gyro || self.sticks || self.triggers
    }
}

/// Capabilities for a device, refined by the pins it actually declares.
///
/// The slug table below can only know about hardware someone has already added
/// to it, and every new controller silently lands on the conservative
/// sticks-only fallback — which is exactly how the Joy-Con 2 ended up with no
/// gyro section despite having the best IMU of any pad here. Where a pin
/// answers the question directly, the pin wins.
///
/// Triggers stay out of the pins: layouts declare `left_trigger`/`right_trigger`
/// for digital shoulders too, so their presence does NOT mean the trigger is
/// analog and there is nothing to calibrate.
pub fn caps_for_pins(dev_id: &str, pins: &[String]) -> CalCaps {
    let mut caps = caps_for(dev_id);
    if pins.is_empty() {
        return caps;
    }
    let has = |id: &str| pins.iter().any(|p| p == id);
    caps.gyro = has("gyro_x") || has("gyro_y") || has("gyro_z");
    caps.left_stick = has("left_stick") || has("left_stick_x");
    caps.right_stick = has("right_stick") || has("right_stick_x");
    caps.sticks = caps.left_stick || caps.right_stick;
    caps.orientation = has("orientation");
    caps
}

/// Output pin ids a `device.source` node declares, used to refine capabilities.
fn node_pin_ids(n: &crate::canvas::NodeData) -> Vec<String> {
    n.params
        .get("output_pin_ids")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn caps_for(dev_id: &str) -> CalCaps {
    // Accept both the native (`gilrs:`) and the SDL (`sdl:`) pad-id prefixes: a
    // DualSense routed through SDL gets the same calibration surface as a native
    // one (matches `device_source_caps`, which gates the Calibrate button). Only
    // handling `gilrs:` here is why the button appeared but the window stayed
    // empty for SDL pads.
    if let Some(slug) = crate::canvas::remapper_icons::phys_pad_slug(dev_id) {
        return match slug {
            // XInput: analog sticks + analog triggers, no IMU.
            "xinput" => CalCaps {
                gyro: false,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: true,
                orientation: false,
            },
            // DS4 / DualSense: sticks + IMU + analog triggers.
            "ds4" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: true,
                orientation: false,
            },
            "dualsense" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: true,
                orientation: false,
            },
            // Switch Pro: sticks + IMU, but triggers (ZL/ZR) are pure digital.
            "switch_pro" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: false,
                orientation: false,
            },
            // Joy-Con 2: one stick per half, full IMU, digital shoulders. The
            // firmware fuses orientation itself, so it also gets a baseline.
            "joycon2_l" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: true,
                right_stick: false,
                triggers: false,
                orientation: true,
            },
            "joycon2_r" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: false,
                right_stick: true,
                triggers: false,
                orientation: true,
            },
            // The original Joy-Con, through SDL: the same halves, but no
            // orientation of its own.
            "joycon_l" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: true,
                right_stick: false,
                triggers: false,
                orientation: false,
            },
            "joycon_r" => CalCaps {
                gyro: true,
                sticks: true,
                left_stick: false,
                right_stick: true,
                triggers: false,
                orientation: false,
            },
            // joycond's pair (Linux): both sticks, but joycond forwards no motion.
            "joycon_pair" => CalCaps {
                gyro: false,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: false,
                orientation: false,
            },
            // Anything else: conservative sticks-only. A Steam Controller lands
            // here too (`sdl:generic:<serial>`), and only its USB ids say that its
            // triggers are analog.
            _ => CalCaps {
                gyro: false,
                sticks: true,
                left_stick: true,
                right_stick: true,
                triggers: crate::model::is_steam_controller(dev_id),
                orientation: false,
            },
        };
    }
    CalCaps {
        gyro: false,
        sticks: false,
        left_stick: false,
        right_stick: false,
        triggers: false,
        orientation: false,
    }
}

/// Layout metrics derived from the current `ui.available_width()`. Used to
/// keep all section widgets aligned and scale with the user's window resize.
#[derive(Clone, Copy)]
struct Layout {
    left_w: f32,
    right_w: f32,
    scope_gap: f32,
    /// Single vectorscope / inner-widget cell width (half of right_w minus gap).
    cell_w: f32,
    /// Vectorscope height (cell is square).
    cell_h: f32,
    /// Gyro waterfall height — shorter than the vectorscopes per user spec.
    gyro_h: f32,
    /// Trigger arc box — half-size of a vectorscope, centered under it.
    trig_w: f32,
    trig_h: f32,
}

impl Layout {
    /// Widths from the window's ACTUAL width — never more. Content laid out
    /// wider than the window makes egui grow the window back to fit it, which
    /// is what made it bounce back when dragged narrower.
    fn compute(ui: &egui::Ui) -> Self {
        let avail = ui.available_width();
        // Between the columns: the row's own item spacing.
        let col_gap = ui.spacing().item_spacing.x;
        let usable = (avail - col_gap - RIGHT_PAD).max(0.0);
        let right_w = (usable * RIGHT_FRAC)
            .min(usable - LEFT_MIN_W)
            .max(RIGHT_MIN_W.min(usable));
        let left_w = (usable - right_w).max(0.0);
        let scope_gap = (right_w * SCOPE_GAP_FRAC).clamp(8.0, 24.0);
        let cell_w = ((right_w - scope_gap) * 0.5).max(120.0);
        let cell_h = cell_w; // vectorscope is square
        let gyro_h = (right_w / SCOPE_ASPECT).clamp(100.0, 180.0);
        // Trigger widget gains an outer range-clamp arc, so reserve more
        // box around the inner threshold arc + silhouette.
        let trig_w = cell_w * 0.72;
        let trig_h = trig_w;
        Self {
            left_w,
            right_w,
            scope_gap,
            cell_w,
            cell_h,
            gyro_h,
            trig_w,
            trig_h,
        }
    }
}

// ── Live signal access ───────────────────────────────────────────────────────

type LiveSignals = HashMap<(String, String), Signal>;

fn read_float(live: &LiveSignals, dev: &str, pin: &str) -> f32 {
    match live.get(&(dev.into(), pin.into())) {
        Some(Signal::Float(v)) => *v,
        Some(Signal::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn read_vec2(live: &LiveSignals, dev: &str, x_pin: &str, y_pin: &str) -> (f32, f32) {
    (read_float(live, dev, x_pin), read_float(live, dev, y_pin))
}

/// Whether gyro calibration (manual and auto) leaves the accelerometer alone
/// (`skip_accel_cal`). ON unless the user turned it off: an accel offset is
/// only right when measured on a perfectly level surface — anywhere else it
/// bakes the tilt in and makes things worse — and most uses never need one.
fn skip_accel_cal(params: &HashMap<String, Value>) -> bool {
    params
        .get("skip_accel_cal")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

fn read_param_f32(canvas: &Canvas, node: NodeId, key: &str, fallback: f32) -> f32 {
    canvas
        .snarl
        .get_node(node)
        .and_then(|n| n.params.get(key).and_then(|v| v.as_f64()))
        .map(|f| f as f32)
        .unwrap_or(fallback)
}

fn read_param_arr<const N: usize>(
    canvas: &Canvas,
    node: NodeId,
    key: &str,
    fallback: [f32; N],
) -> [f32; N] {
    let Some(arr) = canvas
        .snarl
        .get_node(node)
        .and_then(|n| n.params.get(key).and_then(|v| v.as_array().cloned()))
    else {
        return fallback;
    };
    if arr.len() < N {
        return fallback;
    }
    let mut out = fallback;
    for i in 0..N {
        if let Some(v) = arr[i].as_f64() {
            out[i] = v as f32;
        }
    }
    out
}

/// Read a 3-element bool array (`[x, y, z]` invert flags) from node params.
fn read_invert3(canvas: &Canvas, node: NodeId, key: &str) -> [bool; 3] {
    let Some(arr) = canvas
        .snarl
        .get_node(node)
        .and_then(|n| n.params.get(key).and_then(|v| v.as_array().cloned()))
    else {
        return [false; 3];
    };
    let mut out = [false; 3];
    for i in 0..3.min(arr.len()) {
        if let Some(b) = arr[i].as_bool() {
            out[i] = b;
        }
    }
    out
}

// ── Per-session state ────────────────────────────────────────────────────────

/// Scope time window in milliseconds. Samples older than this are dropped
/// from the buffer and the view is mapped 0 ms at the top → WIN_MS at the
/// bottom regardless of UI repaint rate. Set to 1 s so a quick controller
/// motion (~0.5–1 s) fits in-frame with room to read its shape.
const SCOPE_WIN_MS: f32 = 1000.0;
const GYRO_SAMPLE_FRAMES: u32 = 250; // ~0.5 s of stable data at the default 500 Hz polling (duration scales with the polling-rate setting)

#[derive(Clone)]
struct ScopeBuffer {
    /// (age in ms relative to now-of-write — re-aged on render, frame channels).
    /// Stored as VecDeque<(Instant, [f32; 5])> so render can compute real age.
    samples: VecDeque<(Instant, [f32; 5])>,
    /// Last value pushed for each channel — used to fill in missed frames when
    /// the UI repaints faster than samples arrive (we just re-emit the prev
    /// reading so the lines are continuous).
    last: [f32; 5],
}
impl Default for ScopeBuffer {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            last: [0.0; 5],
        }
    }
}
impl ScopeBuffer {
    fn push(&mut self, frame: [f32; 5]) {
        self.last = frame;
        let now = Instant::now();
        // Drop samples older than ~1.5× the visible window so we keep some
        // pixels' worth of slack but the buffer never grows unbounded.
        let cutoff = std::time::Duration::from_millis((SCOPE_WIN_MS * 1.5) as u64);
        while let Some(&(t, _)) = self.samples.front() {
            if now.duration_since(t) > cutoff {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        self.samples.push_back((now, frame));
    }
}

#[derive(Clone, Default)]
struct GyroSession {
    sampling: bool,
    /// Frames sampled (the progress).
    n: u32,
    /// Samples each axis kept: an outlier is dropped from its own axis only,
    /// so each axis's mean has to divide by its own count.
    na: [u32; 5],
    /// Welford running mean per axis [gx, gy, gz, ax, ay].
    mean: [f64; 5],
    m2: [f64; 5],
    scope: ScopeBuffer,
    /// When the last calibration (manual or auto) finished — drives the
    /// green completion glow on the start button.
    done_at: Option<Instant>,
}

/// How long the spike check records the pad lying still, from "start" — the
/// gyro's own session is far too short to catch occasional spikes.
const SPIKE_CHECK_S: f32 = 6.0;
/// How long the spike filter gets to deliver its first captured sample
/// before the connection is taken to have none.
const SPIKE_CAPTURE_GRACE_S: f32 = 0.8;
/// Gives up when the pad hasn't lain still long enough by then — and stops
/// capturing, which every bound filter pays for while it runs.
const SPIKE_GIVE_UP_S: f32 = 30.0;

/// The spike check that runs beside a gyro calibration: records everything
/// the device's spike filter is fed (`spike::capture_*`) while the pad lies
/// still, then sets the filter to the least that removes what it found —
/// the same check Calibrate Gyro's prompt runs (`gyro_cal_overlay`).
#[derive(Clone, Default)]
enum SpikeRun {
    #[default]
    Idle,
    Recording {
        /// When the check began.
        begun: Instant,
        /// Start of the current still stretch; moving restarts it.
        started: Instant,
        cursor: u64,
        samples: Vec<crate::gyro_cal_overlay::Sample>,
        /// The last `STEADY_S`, for the stillness test.
        recent: VecDeque<(Instant, crate::gyro_cal_overlay::Sample)>,
        moved_at: Option<Instant>,
    },
    Analysing(crate::gyro_cal_overlay::TuneSlot),
    /// `prev` = the filter settings before, when the check changed them.
    Done {
        tuning: Option<flexinput_devices::spike_tune::Tuning>,
        prev: Option<(bool, f32, u8)>,
    },
    /// The connection has no spike filter.
    Unavailable,
    /// The pad never lay still for long enough.
    GaveUp,
}

impl SpikeRun {
    fn start(dev_id: &str) -> Self {
        flexinput_devices::spike::capture_start(dev_id);
        SpikeRun::Recording {
            begun: Instant::now(),
            started: Instant::now(),
            cursor: 0,
            samples: Vec::new(),
            recent: VecDeque::new(),
            moved_at: None,
        }
    }

    /// Drop a recording in progress (its capture with it).
    fn cancel(&mut self, dev_id: &str) {
        if matches!(self, SpikeRun::Recording { .. }) {
            flexinput_devices::spike::capture_stop(dev_id);
        }
        *self = SpikeRun::Idle;
    }

    /// Advance one frame. Returns what to apply: the gyro offset measured
    /// again from the last seconds of the recording, the moment it completes
    /// (the pad lay still all along, past whatever was still settling when the
    /// calibration took its first one — see `gyro_cal_overlay::late_gyro_cal`);
    /// the spike filter setting once the check has found one.
    fn tick(&mut self, dev_id: &str) -> SpikeTick {
        use crate::gyro_cal_overlay::{steady, STEADY_S};
        match self {
            SpikeRun::Recording {
                begun,
                started,
                cursor,
                samples,
                recent,
                moved_at,
            } => {
                let now = Instant::now();
                if now.duration_since(*begun).as_secs_f32() > SPIKE_GIVE_UP_S {
                    flexinput_devices::spike::capture_stop(dev_id);
                    *self = SpikeRun::GaveUp;
                    return SpikeTick::default();
                }
                let (got, total) = flexinput_devices::spike::capture_read(dev_id, *cursor);
                *cursor = total;
                if total == 0 {
                    if now.duration_since(*started).as_secs_f32() > SPIKE_CAPTURE_GRACE_S
                        && moved_at.is_none()
                    {
                        flexinput_devices::spike::capture_stop(dev_id);
                        *self = SpikeRun::Unavailable;
                    }
                    return SpikeTick::default();
                }
                for (t, x) in got {
                    samples.push(x);
                    recent.push_back((t, x));
                }
                let keep = std::time::Duration::from_secs_f64(STEADY_S);
                while recent
                    .front()
                    .is_some_and(|(t, _)| now.duration_since(*t) > keep)
                {
                    recent.pop_front();
                }
                let covered = recent
                    .front()
                    .is_some_and(|(t, _)| now.duration_since(*t).as_secs_f64() >= STEADY_S * 0.6);
                if covered {
                    let win: Vec<_> = recent.iter().map(|(_, x)| *x).collect();
                    if !steady(&win) {
                        samples.clear();
                        recent.clear();
                        *started = now;
                        *moved_at = Some(now);
                        return SpikeTick::default();
                    }
                }
                let held = now.duration_since(*started).as_secs_f64();
                if held >= SPIKE_CHECK_S as f64 {
                    flexinput_devices::spike::capture_stop(dev_id);
                    let gyro = crate::gyro_cal_overlay::late_gyro_cal(samples, held);
                    *self = match crate::gyro_cal_overlay::spawn_tune(std::mem::take(samples)) {
                        Some(slot) => SpikeRun::Analysing(slot),
                        None => SpikeRun::Done {
                            tuning: None,
                            prev: None,
                        },
                    };
                    return SpikeTick {
                        gyro,
                        setting: None,
                    };
                }
                SpikeTick::default()
            }
            SpikeRun::Analysing(slot) => {
                let Some(result) = slot.lock().ok().and_then(|mut r| r.take()) else {
                    return SpikeTick::default();
                };
                *self = SpikeRun::Done {
                    tuning: result,
                    prev: None,
                };
                SpikeTick {
                    gyro: None,
                    setting: result.and_then(|t| t.setting),
                }
            }
            _ => SpikeTick::default(),
        }
    }

    fn busy(&self) -> bool {
        matches!(self, SpikeRun::Recording { .. } | SpikeRun::Analysing(_))
    }

    /// The status line under the spike filter rows.
    fn line(&self) -> Option<(String, Color32)> {
        const CYAN: Color32 = Color32::from_rgb(90, 190, 235);
        let weak = crate::settings::tinted_gray(140);
        Some(match self {
            SpikeRun::Idle => return None,
            SpikeRun::Recording {
                started, moved_at, ..
            } => {
                if moved_at.is_some_and(|m| m.elapsed().as_secs_f32() < 1.5) {
                    ("Spike check: moved — keep the pad still".into(), ORANGE)
                } else {
                    let pct = (started.elapsed().as_secs_f32() / SPIKE_CHECK_S * 100.0).min(100.0);
                    (
                        format!("Checking for spikes… {pct:.0}% — keep the pad still"),
                        CYAN,
                    )
                }
            }
            SpikeRun::Analysing(_) => ("Analysing spikes…".into(), CYAN),
            SpikeRun::Done { tuning: None, .. } => {
                ("Spike check: too little data to judge".into(), weak)
            }
            SpikeRun::Done {
                tuning: Some(t),
                prev,
            } => {
                let (mut text, col) = crate::gyro_cal_overlay::tuning_summary(t);
                if let Some((on, sens, w)) = prev {
                    if *on {
                        text.push_str(&format!(" (was window {w}, {sens:.0}%)"));
                    } else {
                        text.push_str(" (was off)");
                    }
                }
                (text, col)
            }
            SpikeRun::Unavailable => (
                "Spike check: this connection has no spike filter".into(),
                weak,
            ),
            SpikeRun::GaveUp => (
                "Spike check stopped: the pad didn't stay still".into(),
                ORANGE,
            ),
        })
    }
}

/// What one frame of a [`SpikeRun`] hands back to apply.
#[derive(Default)]
struct SpikeTick {
    gyro: Option<crate::gyro_cal_overlay::GyroCal>,
    setting: Option<(u8, f32)>,
}

/// Per-axis orientation-calibration sample buffer. Each Vec collects raw
/// gyro vectors observed during a single-axis rotation. Mean accel during
/// each pass is averaged across captures and used as a gravity reference
/// to refine the PCA-derived rotation.
#[derive(Clone, Default)]
struct OrientSession {
    /// Which axis is currently being sampled (0=Roll, 1=Pitch, 2=Yaw),
    /// or None if idle.
    sampling_axis: Option<usize>,
    /// Frame counter for the active sampling pass.
    sampling_n: u32,
    /// Per-body-axis raw gyro samples (3-vectors).
    samples: [Vec<[f32; 3]>; 3],
    /// Per-body-axis "captured" flag.
    captured: [bool; 3],
    /// Running mean accel vector recorded during each axis pass (chip
    /// frame). Averaged together to give a clean gravity reference.
    /// `accel_sum[axis] / accel_n[axis]` = mean accel for that pass.
    accel_sum: [[f64; 3]; 3],
    accel_n: [u32; 3],
}

/// Frames to collect for one orientation-axis sampling pass. ~0.5 s at the
/// default 500 Hz polling (longer at lower settings) — fewer is plenty given
/// PCA only needs ~30 samples in different directions to recover an axis
/// confidently.
const ORIENT_SAMPLE_FRAMES: u32 = 250;

const STICK_BUCKETS: usize = 72; // 5° per bucket
const STICK_MIN_BUCKETS: usize = 64;
const STICK_CENTER_THRESHOLD: f32 = 0.05;
const STICK_CENTER_TARGET_N: u32 = 150;
const STICK_TRAIL_LEN: usize = 60;

#[derive(Clone)]
struct StickSession {
    sampling: bool,
    l_edge: [f32; 72],
    r_edge: [f32; 72],
    l_center_sum: [f64; 2],
    l_center_n: u32,
    r_center_sum: [f64; 2],
    r_center_n: u32,
}
impl Default for StickSession {
    fn default() -> Self {
        Self {
            sampling: false,
            l_edge: [0.0; 72],
            r_edge: [0.0; 72],
            l_center_sum: [0.0; 2],
            l_center_n: 0,
            r_center_sum: [0.0; 2],
            r_center_n: 0,
        }
    }
}

const TRIG_QUANTIZE: f32 = 1.0 / 255.0; // ~8-bit step
const TRIG_JITTER_MARGIN_STEPS: f32 = 3.0; // shrink max by ~3 quantization steps

#[derive(Clone, Default)]
struct TriggerSession {
    sampling: bool,
    l_min_obs: f32,
    l_max_obs: f32,
    r_min_obs: f32,
    r_max_obs: f32,
    /// Running mean of the top-1% values seen — used to debias the max from
    /// outlier spikes that happen on full-press impact noise.
    l_max_top_sum: f64,
    l_max_top_n: u32,
    r_max_top_sum: f64,
    r_max_top_n: u32,
    /// Symmetrically debias the min using the bottom-1% (release-rest noise).
    l_min_bot_sum: f64,
    l_min_bot_n: u32,
    r_min_bot_sum: f64,
    r_min_bot_n: u32,
    seen: bool,
}

/// A trackpad edge trace: each pad's reach per direction, uncalibrated.
#[derive(Clone)]
struct TrackpadSession {
    sampling: bool,
    edges: [[f32; STICK_BUCKETS]; 2],
}

impl Default for TrackpadSession {
    fn default() -> Self {
        Self {
            sampling: false,
            edges: [[0.0; STICK_BUCKETS]; 2],
        }
    }
}

#[derive(Clone)]
struct WindowState {
    /// L/R fading dot trail for the stick vectorscopes (unit-circle coords).
    l_trail: VecDeque<[f32; 2]>,
    r_trail: VecDeque<[f32; 2]>,
    gyro: GyroSession,
    stick: StickSession,
    trig: TriggerSession,
    tpad: TrackpadSession,
    /// Each trackpad's recent points as drawn, `None` where the finger lifted.
    tpad_trail: [VecDeque<Option<[f32; 2]>>; 2],
    /// Whether each trackpad's touch counts yet, as the engine has it
    /// (`TrackpadCal::touch_counts`).
    tpad_counted: [bool; 2],
    orient: OrientSession,
    /// The spike check started with the gyro calibration.
    spikes: SpikeRun,
    /// User-selected gyro-scope time window in ms (500 / 1000 / 5000).
    scope_win_ms: f32,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            l_trail: VecDeque::new(),
            r_trail: VecDeque::new(),
            gyro: GyroSession::default(),
            stick: StickSession::default(),
            trig: TriggerSession::default(),
            tpad: TrackpadSession::default(),
            tpad_trail: Default::default(),
            tpad_counted: [false; 2],
            orient: OrientSession::default(),
            spikes: SpikeRun::Idle,
            scope_win_ms: 1000.0,
        }
    }
}

fn state_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_state", node))
}

// ── Physical-unit formatting for the scope ────────────────────────
//
// Trace values are normalized (±1.0 = ±GYRO_REF_DPS deg/s, ±ACCEL_REF_G G),
// which is the right internal representation but an unreadable one to
// calibrate against — "peak ±0.003" says nothing about whether a spike would
// visibly throw your aim. These render the same numbers in the units the
// sensor actually measures in.
//
// Decimals scale with magnitude rather than being fixed, because the scope
// auto-zooms across more than three orders of magnitude: a fixed `{:.2}`
// reads "0.00" on a resting pad, and a fixed `{:.4}` reads "1234.5600" during
// a flick. Holding ~3-4 significant figures keeps the readout informative at
// every zoom depth.
fn fmt_unit(v: f32, unit: &str) -> String {
    let a = v.abs();
    let s = if a >= 100.0 {
        format!("{v:.0}")
    } else if a >= 10.0 {
        format!("{v:.1}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else if a >= 0.1 {
        format!("{v:.3}")
    } else {
        format!("{v:.4}")
    };
    format!("{s} {unit}")
}

/// Normalized gyro value → degrees per second.
fn fmt_dps(norm: f32) -> String {
    fmt_unit(norm * GYRO_REF_DPS, "°/s")
}

/// Normalized accel value → G.
fn fmt_g(norm: f32) -> String {
    fmt_unit(norm * ACCEL_REF_G, "G")
}

// ── Public entry: render all open windows ────────────────────────────────────

/// Per-device spike-filter settings: (enabled, sensitivity %, window width).
/// Shared with the device thread, which pushes them to every backend each
/// tick — see `DeviceBackend::set_spike_filter`.
pub type SpikeSettings = Arc<RwLock<HashMap<String, (bool, f32, u8)>>>;
/// Per-device measured resting gyro drift, deg/s on the device's own rate
/// axes. Shared with the device thread, which pushes it to the backend every
/// tick — see `DeviceBackend::set_gyro_drift`.
///
/// `None` means "revert to whatever the backend compiled in" — an entry
/// that has been cleared, which still has to be PUSHED to undo a
/// calibration already sitting in the decoder. Removing the key instead
/// would only stop repeating it, leaving the old value in place until the
/// app restarted.
pub type GyroDriftSettings = Arc<RwLock<HashMap<String, Option<[f32; 3]>>>>;

/// A `device.source` node's click-jolt settings as the device thread takes them.
pub(crate) fn click_gate_params(params: &HashMap<String, Value>) -> ClickGateConfig {
    ClickGateConfig {
        enabled: params
            .get("click_gate_on")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        buttons: params
            .get("click_gate_buttons")
            .and_then(|v| v.as_object())
            .map(|o| {
                o.iter()
                    .map(|(pin, ms)| {
                        (
                            pin.clone(),
                            ms.as_f64().unwrap_or(click_gate::DEFAULT_HOLD_MS as f64) as f32,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        lookahead_ms: (params
            .get("click_gate_lookahead_ms")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32)
            .clamp(0.0, click_gate::MAX_LOOKAHEAD_MS),
        release_ms: params
            .get("click_gate_release_ms")
            .and_then(|v| v.as_f64())
            .map_or(click_gate::DEFAULT_RELEASE_MS, |v| v as f32),
    }
}

/// A `device.source` node's spike-filter settings as the device thread takes
/// them: (enabled, sensitivity %, window), defaulting like the filter itself.
pub(crate) fn spike_params(params: &HashMap<String, Value>) -> (bool, f32, u8) {
    (
        params
            .get("spike_suppress")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        params
            .get("spike_sensitivity")
            .and_then(|v| v.as_f64())
            .unwrap_or(50.0) as f32,
        params
            .get("spike_window")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as u8,
    )
}

// ── Save / Load ──────────────────────────────────────────────────────────────
//
// A `.fxcal` file holds what this window sets on a device node, and nothing that
// says which device that was beyond a name to show. So it applies to the same pad
// on another patch or PC, or over another dongle or channel, whose id differs.

/// Every node param this window sets, which is what a file saves and a load
/// replaces. A setting added to this window belongs here (a test checks).
const CAL_FILE_KEYS: &[&str] = &[
    "gyro_offset",
    "accel_offset",
    "gyro_calibrated",
    "gyro_noise_floor",
    "accel_noise_floor",
    "skip_accel_cal",
    "gyro_auto_cal",
    "gyro_orient_matrix",
    "gyro_invert",
    "accel_invert",
    "gyro_dz_enabled",
    "gyro_dz_width",
    "spike_suppress",
    "spike_sensitivity",
    "spike_window",
    "click_gate_on",
    "click_gate_buttons",
    "click_gate_lookahead_ms",
    "click_gate_release_ms",
    "click_gate_auto",
    "orientation_baseline",
    "lstick_center",
    "rstick_center",
    "lstick_radial",
    "rstick_radial",
    "lstick_scale",
    "rstick_scale",
    "sticks_calibrated",
    "stick_rebound_enabled",
    "stick_rebound_ms",
    "deadzone",
    "deadzone_r",
    "ltrig_min",
    "ltrig_max",
    "rtrig_min",
    "rtrig_max",
    "triggers_calibrated",
    "ltrig_digital_threshold",
    "rtrig_digital_threshold",
    "ltrig_effect_mode",
    "ltrig_effect_values",
    "rtrig_effect_mode",
    "rtrig_effect_values",
    "trig_click_on",
    "ltrig_click_gain_db",
    "rtrig_click_gain_db",
    "ltrig_click_hz",
    "rtrig_click_hz",
    "ltrig_click_ms",
    "rtrig_click_ms",
    "ltrig_click_soft",
    "rtrig_click_soft",
    "ltrig_click_offset",
    "rtrig_click_offset",
    "trig_hysteresis",
    "trig_debounce_ms",
    "ltrig_press_on",
    "rtrig_press_on",
    "ltrig_release_on",
    "rtrig_release_on",
    "ltrig_release_gain_db",
    "rtrig_release_gain_db",
    "ltrig_release_hz",
    "rtrig_release_hz",
    "ltrig_release_ms",
    "rtrig_release_ms",
    "ltrig_release_soft",
    "rtrig_release_soft",
    "grip_touch",
    "grip_release",
    "pad_click_on",
    "pad_click_release",
    "pad_click_strong",
    "pad_click_gain_db",
    "pad_click_tone",
    "pad_click_hz",
    "pad_click_ms",
    "pad_click_soft",
    "pad_click_split",
    "pad_click_on_l",
    "pad_click_release_l",
    "pad_click_strong_l",
    "pad_click_tone_l",
    "pad_click_gain_db_l",
    "pad_click_hz_l",
    "pad_click_ms_l",
    "pad_click_soft_l",
    "pad_click_on_r",
    "pad_click_release_r",
    "pad_click_strong_r",
    "pad_click_tone_r",
    "pad_click_gain_db_r",
    "pad_click_hz_r",
    "pad_click_ms_r",
    "pad_click_soft_r",
    "tp_stabilize",
    "tp_click_force",
    "tp_click_force_l",
    "tp_click_force_r",
    "tp_click_hold",
    "tpad_l_radial",
    "tpad_r_radial",
    "tpads_calibrated",
    "tpad_l_deadzone",
    "tpad_r_deadzone",
    "tpad_l_offset",
    "tpad_r_offset",
    // The pad's own options, beside its card and node header.
    "digital_triggers",
    "suppress_touch_misc",
];
/// The format's marker, and its version.
const CAL_FILE_MARKER: &str = "flexinput_calibration";
const CAL_FILE_VERSION: u64 = 1;
/// How long the result of a save or load stays up.
const CAL_FILE_STATUS_SECS: f32 = 8.0;

/// A calibration file's contents.
#[derive(Debug, Clone, PartialEq)]
struct CalFile {
    /// The name of the pad it was saved from.
    device: String,
    settings: serde_json::Map<String, Value>,
}

/// What came of a file dialog, which runs on its own thread.
#[derive(Clone)]
enum CalFileEvent {
    Saved(String),
    Loaded(String, CalFile),
    Failed(String),
}

/// The result of a save or load, as the window shows it.
#[derive(Clone)]
struct CalFileStatus {
    text: String,
    failed: bool,
    at: Instant,
}

fn cal_file_event_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_file_event", node))
}
fn cal_file_status_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_file_status", node))
}

fn cal_file_contents(params: &HashMap<String, Value>, device: &str) -> Value {
    serde_json::json!({ CAL_FILE_MARKER: CAL_FILE_VERSION, "device": device, "settings": calibration_of(params) })
}

/// A node's calibration: those of [`CAL_FILE_KEYS`] it has set.
pub(crate) fn calibration_of(params: &HashMap<String, Value>) -> serde_json::Map<String, Value> {
    CAL_FILE_KEYS
        .iter()
        .filter_map(|k| params.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect()
}

// ── Defaults, and a tab's memory ─────────────────────────────────────────────
//
// A pad added to a tab starts from what the tab had for it when it was last taken
// off, by its id, else by its type (the same pad on its cable and on its dongle has
// two ids); else from its type's default, set with Save as default; else stock.

/// What a pad's calibration measured off that one pad. A default for every pad of
/// its type would hand one unit's offsets and centres to another, so Save as
/// default leaves these out.
const CAL_MEASURED_KEYS: &[&str] = &[
    "gyro_offset",
    "accel_offset",
    "gyro_calibrated",
    "gyro_noise_floor",
    "accel_noise_floor",
    "orientation_baseline",
    "lstick_center",
    "rstick_center",
    "lstick_radial",
    "rstick_radial",
    "lstick_scale",
    "rstick_scale",
    "sticks_calibrated",
    "ltrig_min",
    "ltrig_max",
    "rtrig_min",
    "rtrig_max",
    "triggers_calibrated",
];

/// The name a pad's type goes by, for its default and a tab's memory: its id's
/// kind (`dualsense`, `switch_pro`, …), and a Steam Controller's own, whose id
/// says only `generic`.
pub(crate) fn device_type_for(dev_id: &str, steam_controller: bool) -> String {
    if steam_controller {
        return "steam_controller".into();
    }
    crate::canvas::remapper_icons::phys_pad_slug(dev_id)
        .unwrap_or("pad")
        .to_string()
}

/// A node's pad type: as noted when the node was made (`device_type`), else from
/// its id, for a node made before that.
pub(crate) fn device_type(dev_id: &str, params: &HashMap<String, Value>) -> String {
    params
        .get("device_type")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| device_type_for(dev_id, crate::model::is_steam_controller(dev_id)))
}

/// Where each type's default lives: `calibration_defaults.json`, beside the
/// settings.
fn cal_defaults_path() -> Option<std::path::PathBuf> {
    Some(flexinput_core::paths::app_data_dir()?.join("calibration_defaults.json"))
}

type CalDefaults = std::collections::BTreeMap<String, serde_json::Map<String, Value>>;

/// Every type's default, read from its file once.
fn cal_defaults() -> &'static RwLock<CalDefaults> {
    static DEFAULTS: std::sync::OnceLock<RwLock<CalDefaults>> = std::sync::OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let read = cal_defaults_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|doc| doc.get("types").cloned())
            .and_then(|types| serde_json::from_value(types).ok());
        RwLock::new(read.unwrap_or_default())
    })
}

/// A type's default, if one was saved.
fn calibration_default(device_type: &str) -> Option<serde_json::Map<String, Value>> {
    cal_defaults().read().ok()?.get(device_type).cloned()
}

/// Make a node's calibration, past what was measured off it, its type's default,
/// and write every default to the file.
fn save_calibration_default(
    device_type: &str,
    params: &HashMap<String, Value>,
) -> Result<(), String> {
    let mut all = cal_defaults().write().map_err(|e| e.to_string())?;
    all.insert(device_type.to_owned(), default_from(params));
    let doc = serde_json::json!({ "flexinput_calibration_defaults": 1, "types": &*all });
    let path = cal_defaults_path().ok_or("there's no settings folder")?;
    let json = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

/// A node's calibration as a default: all but what was measured off the pad.
fn default_from(params: &HashMap<String, Value>) -> serde_json::Map<String, Value> {
    let mut settings = calibration_of(params);
    settings.retain(|k, _| !CAL_MEASURED_KEYS.contains(&k.as_str()));
    settings
}

/// A new pad node's calibration (see the section's note): `memory` is its tab's.
pub(crate) fn start_calibration(
    params: &mut HashMap<String, Value>,
    memory: &crate::canvas::DeviceMemory,
    dev_id: &str,
    device_type: &str,
) {
    let settings = memory
        .by_id
        .get(dev_id)
        .or_else(|| memory.by_type.get(device_type))
        .cloned()
        .or_else(|| calibration_default(device_type));
    let Some(settings) = settings else { return };
    for key in CAL_FILE_KEYS {
        if let Some(v) = settings.get(*key).filter(|v| !v.is_null()) {
            params.insert(key.to_string(), v.clone());
        }
    }
}

/// A pad's calibration for what reads the pad straight from its device - gamepad navigation,
/// its cursor, the phase tuner - so it answers there as it does in the patch: its source
/// node's on `canvas`, else what a new source node for it would start with (the tab's memory
/// of it, its type's default, stock, at `default_deadzone`).
pub(crate) fn pad_calibration(
    canvas: &crate::canvas::Canvas,
    dev_id: &str,
    device_type: &str,
    default_deadzone: f32,
) -> flexinput_engine::eval::PadCalibration {
    let source = canvas
        .snarl
        .nodes_ids_data()
        .map(|(_, n)| &n.value)
        .find(|n| {
            n.module_id == "device.source"
                && n.params.get("device_id").and_then(|v| v.as_str()) == Some(dev_id)
        });
    if let Some(n) = source {
        return flexinput_engine::eval::PadCalibration::from_params(&n.params);
    }
    let mut params = HashMap::new();
    params.insert("deadzone".to_string(), Value::from(default_deadzone as f64));
    start_calibration(&mut params, &canvas.device_memory, dev_id, device_type);
    flexinput_engine::eval::PadCalibration::from_params(&params)
}

fn cal_file_parse(text: &str) -> Result<CalFile, String> {
    let doc: Value =
        serde_json::from_str(text).map_err(|_| "it isn't a calibration file".to_string())?;
    let version = doc
        .get(CAL_FILE_MARKER)
        .and_then(|v| v.as_u64())
        .ok_or("it isn't a calibration file")?;
    if version > CAL_FILE_VERSION {
        return Err("it was saved by a newer version of FlexInput".to_string());
    }
    Ok(CalFile {
        device: doc
            .get("device")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        settings: doc
            .get("settings")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default(),
    })
}

/// Make a node's calibration what the file says. A setting the file doesn't have
/// was at its default when saved, so it goes back to that here too; nothing but
/// [`CAL_FILE_KEYS`] is touched, whatever the file holds.
fn cal_file_apply(params: &mut HashMap<String, Value>, file: &CalFile) {
    for key in CAL_FILE_KEYS {
        match file.settings.get(*key).filter(|v| !v.is_null()) {
            Some(v) => {
                params.insert(key.to_string(), v.clone());
            }
            None => {
                params.remove(*key);
            }
        }
    }
}

/// A file name to suggest for a pad, whatever its name has in it.
fn cal_file_name(device: &str) -> String {
    let name: String = device
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches('.');
    format!(
        "{}.fxcal",
        if name.is_empty() { "calibration" } else { name }
    )
}

fn cal_file_send(ctx: &egui::Context, node: NodeId, event: CalFileEvent) {
    ctx.data_mut(|d| d.insert_temp(cal_file_event_id(node), event));
    ctx.request_repaint();
}

/// Ask where, and write. The dialog gets its own thread: on the UI thread it
/// starves the overlay viewport until dismissed.
fn cal_file_save(ctx: &egui::Context, node: NodeId, device: String, contents: Value) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let Some(path) = crate::overlay::with_overlay_not_topmost(|| {
            rfd::FileDialog::new()
                .add_filter("FlexInput Calibration", &["fxcal"])
                .set_file_name(cal_file_name(&device))
                .save_file()
        }) else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let written = serde_json::to_string_pretty(&contents)
            .map_err(|e| e.to_string())
            .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()));
        cal_file_send(
            &ctx,
            node,
            match written {
                Ok(()) => CalFileEvent::Saved(name),
                Err(e) => CalFileEvent::Failed(format!("Couldn't save {name}: {e}")),
            },
        );
    });
}

/// Ask which, and read. See [`cal_file_save`] about the thread.
fn cal_file_load(ctx: &egui::Context, node: NodeId) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let Some(path) = crate::overlay::with_overlay_not_topmost(|| {
            rfd::FileDialog::new()
                .add_filter("FlexInput Calibration", &["fxcal"])
                .pick_file()
        }) else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let read = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| cal_file_parse(&text));
        cal_file_send(
            &ctx,
            node,
            match read {
                Ok(file) => CalFileEvent::Loaded(name, file),
                Err(e) => CalFileEvent::Failed(format!("Couldn't load {name}: {e}.")),
            },
        );
    });
}

/// Act on a dialog's result, if one has arrived for this window.
fn cal_file_receive(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    display_name: &str,
) {
    let Some(event) = ctx.data(|d| d.get_temp::<CalFileEvent>(cal_file_event_id(node_id))) else {
        return;
    };
    ctx.data_mut(|d| d.remove::<CalFileEvent>(cal_file_event_id(node_id)));
    let (text, failed) = match event {
        CalFileEvent::Saved(name) => (format!("Saved to {name}."), false),
        CalFileEvent::Failed(text) => (text, true),
        CalFileEvent::Loaded(name, file) => {
            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                cal_file_apply(&mut n.params, &file);
            }
            cal_after_replace(ctx, node_id, dev_id);
            let from = if file.device.is_empty() || file.device == display_name {
                String::new()
            } else {
                format!(" It was saved from {}.", file.device)
            };
            (format!("Loaded {name}.{from}"), false)
        }
    };
    ctx.data_mut(|d| {
        d.insert_temp(
            cal_file_status_id(node_id),
            CalFileStatus {
                text,
                failed,
                at: Instant::now(),
            },
        )
    });
}

/// A node's calibration is now what a file or the type's default says: stop
/// anything running that would land on top of it, drop the window's stale
/// session state, light the completion glow. A learned warm-up capture and
/// the profile picks are app data for the pad's model — a settings file,
/// a default, and this reset all leave them alone.
fn cal_after_replace(ctx: &egui::Context, node_id: NodeId, dev_id: &str) {
    // Nothing running may finish on top of what was just loaded.
    close_click_jolt_window(ctx, node_id, dev_id);
    ctx.data_mut(|d| {
        if let Some(mut st) = d.get_temp::<WindowState>(state_id(node_id)) {
            st.spikes.cancel(dev_id);
            d.insert_temp(
                state_id(node_id),
                WindowState {
                    scope_win_ms: st.scope_win_ms,
                    ..Default::default()
                },
            );
        }
        d.insert_temp(orient_baseline_id(node_id), OrientBaseline::default());
    });
    mark_calibrated(ctx, node_id);
}

/// Put a node back to its type's default: what the default carries goes in,
/// every other [`CAL_FILE_KEYS`] setting goes back to stock — the same rule
/// [`cal_file_apply`] uses for files. What was measured off the pad is in
/// the default's exclusion list, so a reset restores a new pad of the type's
/// starting point, not another unit's offsets.
fn cal_default_apply(
    params: &mut HashMap<String, Value>,
    defaults: &serde_json::Map<String, Value>,
) {
    for key in CAL_FILE_KEYS {
        match defaults.get(*key).filter(|v| !v.is_null()) {
            Some(v) => {
                params.insert(key.to_string(), v.clone());
            }
            None => {
                params.remove(*key);
            }
        }
    }
}

/// The kind name a display name carries: "DualSense #2" → "DualSense", for
/// "the default for every {kind} you add".
fn cal_kind(display_name: &str) -> &str {
    display_name
        .rsplit_once(" #")
        .filter(|(_, n)| n.chars().all(|c| c.is_ascii_digit()))
        .map_or(display_name, |(base, _)| base)
}

/// The result of the last save or load, for a few seconds.
fn cal_file_status_line(ui: &mut egui::Ui, node_id: NodeId) {
    let Some(status) = ui
        .ctx()
        .data(|d| d.get_temp::<CalFileStatus>(cal_file_status_id(node_id)))
    else {
        return;
    };
    if status.at.elapsed().as_secs_f32() > CAL_FILE_STATUS_SECS {
        ui.ctx()
            .data_mut(|d| d.remove::<CalFileStatus>(cal_file_status_id(node_id)));
        return;
    }
    let text = egui::RichText::new(status.text).size(crate::settings::ui_size(INSTRUCT_SIZE));
    ui.label(if status.failed {
        text.color(ORANGE)
    } else {
        text.weak()
    });
}

/// What the title bar's buttons were clicked for this frame.
struct CalFileClicks {
    save: bool,
    load: bool,
    save_default: bool,
    reset: bool,
    /// The buttons' rects, laid out right to left: load, save, star, reset.
    rects: [egui::Rect; 4],
}

impl Default for CalFileClicks {
    fn default() -> Self {
        Self {
            save: false,
            load: false,
            save_default: false,
            reset: false,
            rects: [egui::Rect::NOTHING; 4],
        }
    }
}

/// The gold the star wears when what's set now IS the pad type's default.
const STAR_GOLD: Color32 = Color32::from_rgb(235, 190, 60);

/// Save, Load, Save as default and Reset to default, as the header's icon
/// buttons (the glyphs kit's idiom, [`glyphs`]), in the window's title bar.
///
/// egui has no place for them there, so they go on top once the window is
/// done. Inside the window they would be under its title bar, whose
/// double-click area is laid out after the contents and would take their
/// clicks. Their backdrop cuts off a title too long to fit beside them,
/// rather than drawing over it.
///
/// The star turns gold when the node's settings (past what was measured off
/// this pad) equal its type's saved default — true right after Save as
/// default, so the star says so. The reset arrow puts the node back to that
/// default; a learned warm-up capture is app data for the pad's model, and
/// none of these touch it.
fn cal_file_buttons(
    ctx: &egui::Context,
    window: &egui::Response,
    margin: egui::Margin,
    node_id: NodeId,
    star_gold: bool,
    has_default: bool,
) -> CalFileClicks {
    let style = ctx.style();
    let height = ctx
        .fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)))
        .max(style.spacing.interact_size.y)
        + margin.sum().y;
    // The rest of the title bar's width is the close button, which is square.
    let strip = egui::Rect::from_min_size(
        window.rect.min,
        egui::vec2((window.rect.width() - height).max(0.0), height),
    );
    let mut ui = egui::Ui::new(
        ctx.clone(),
        egui::Id::new(("cal_file_buttons", node_id)),
        egui::UiBuilder::new()
            .layer_id(window.layer_id)
            .max_rect(strip)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let backdrop = ui.painter().add(egui::Shape::Noop);
    ui.spacing_mut().item_spacing.x = 4.0;
    let h = ui.spacing().interact_size.y.max(24.0);
    let mut clicks = CalFileClicks::default();
    let mut icon = |ui: &mut egui::Ui,
                    glyph: glyphs::Glyph,
                    hover: &str,
                    enabled: bool,
                    disabled_hover: &str,
                    idx: usize|
     -> bool {
        let resp = ui.add_enabled(enabled, egui::Button::new("").min_size(egui::vec2(h, h)));
        let resp = if enabled {
            resp.on_hover_text(hover)
        } else {
            resp.on_disabled_hover_text(disabled_hover)
        };
        let colour = if !enabled {
            ui.visuals().weak_text_color()
        } else if glyph == glyphs::Glyph::Star && star_gold {
            STAR_GOLD
        } else {
            ui.style().interact(&resp).text_color()
        };
        // The star wears its fill when it is gold: matching the default is a
        // state, and a filled mark reads as "on" across the UI's idiom.
        let glyph = if enabled && glyph == glyphs::Glyph::Star && star_gold {
            glyphs::Glyph::StarFill
        } else {
            glyph
        };
        glyphs::paint(ui.painter(), resp.rect, glyph, colour);
        clicks.rects[idx] = resp.rect;
        resp.clicked()
    };
    clicks.load = icon(
        &mut ui,
        glyphs::Glyph::Load,
        "Replace this pad's calibration settings with those in a .fxcal file. A learned\n\
         warm-up capture is app data for the pad's model, and a load leaves it alone.",
        true,
        "",
        0,
    );
    clicks.save = icon(
        &mut ui,
        glyphs::Glyph::Save,
        "Save this pad's calibration settings to a .fxcal file, to use them on\n\
         another patch or PC, or when it connects another way.",
        true,
        "",
        1,
    );
    clicks.save_default = icon(
        &mut ui,
        glyphs::Glyph::Star,
        "Start every pad of this type you add from now on with these settings:\n\
         trigger points and clicks, hysteresis, deadzones, filters and the rest.\n\
         What this pad's own calibration measured (gyro and accel offsets, stick\n\
         centres, trigger ranges) stays with this pad, and isn't included.\n\
         Gold when what's set now is already this type's default.",
        true,
        "",
        2,
    );
    clicks.reset = icon(
        &mut ui,
        glyphs::Glyph::Reset,
        "Put this pad's settings back to its type's default.",
        has_default,
        "No default saved for this pad's type yet.",
        3,
    );
    let used = ui.min_rect();
    // Short of the strip's edges: those are the window's border and the title's rule.
    let cover = egui::Rect::from_x_y_ranges(
        (used.left() - 6.0)..=used.right(),
        strip.shrink(2.0).y_range(),
    );
    ui.painter().set(
        backdrop,
        egui::epaint::RectShape::filled(cover, 0, style.visuals.window_fill),
    );
    clicks
}

pub fn show_windows(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    open: &mut HashSet<NodeId>,
    live: &LiveSignals,
    scope_taps: &flexinput_engine::ScopeTaps,
    spike_settings: &SpikeSettings,
    gyro_drift: &GyroDriftSettings,
    click_gates: &ClickGateSettings,
) {
    let entries: Vec<(NodeId, String, String, Vec<String>)> = open
        .iter()
        .filter_map(|&nid| {
            let n = canvas.snarl.get_node(nid)?;
            if n.module_id != "device.source" {
                return None;
            }
            let dev_id = n
                .params
                .get("device_id")
                .and_then(|v| v.as_str())?
                .to_string();
            Some((nid, n.display_name.clone(), dev_id, node_pin_ids(n)))
        })
        .collect();

    let mut to_close: Vec<NodeId> = Vec::new();
    for (node_id, display_name, dev_id, pin_ids) in entries {
        let caps = caps_for_pins(&dev_id, &pin_ids);
        if !caps.any() {
            to_close.push(node_id);
            continue;
        }
        cal_file_receive(ctx, canvas, node_id, &dev_id, &display_name);
        let mut is_open = true;
        let title = format!("{} Calibration", display_name);
        // Default size capped to ~85% of the host window so the cal window
        // always fits inside the main app frame even on smaller monitors.
        let screen = ctx.content_rect();
        // Default to a compact size matching the min, so the window opens
        // as small as it can go and the user can grow it if needed.
        let min_w = (screen.width() * 0.40).clamp(480.0, 700.0);
        let default_w = min_w;
        let default_h = (screen.height() * 0.75).max(CAL_MIN_H);
        // Opaque window frame — without an explicit fill the tab strip's
        // drop-shadow from underneath bleeds through the window content.
        let mut window_frame = egui::Frame::window(&ctx.style());
        window_frame.fill = ctx.style().visuals.window_fill;
        let window = egui::Window::new(title.as_str())
            .id(egui::Id::new(("cal_window", node_id)))
            .open(&mut is_open)
            .collapsible(true)
            .frame(window_frame)
            .default_width(default_w)
            .default_height(default_h)
            .min_width(min_w)
            .min_height(CAL_MIN_H)
            // Both ways, the body scrolling when its sections are taller than
            // the window: a wide window draws them unscaled, so tallest.
            .resizable(true)
            .vscroll(true)
            .show(ctx, |ui| {
                scaled_below_ref_width(ui, |ui| {
                    cal_file_status_line(ui, node_id);
                    draw_window_body(
                        ui,
                        canvas,
                        node_id,
                        &dev_id,
                        caps,
                        live,
                        scope_taps,
                        spike_settings,
                        gyro_drift,
                        click_gates,
                    );
                });
            });
        if let Some(window) = window {
            // The star is gold when what's set now (past what was measured
            // off this pad) IS the type's saved default; the reset arrow has
            // a default to go back to only when one is saved.
            let (star_gold, has_default) = canvas
                .snarl
                .get_node(node_id)
                .map(|n| {
                    let ty = device_type(&dev_id, &n.params);
                    match calibration_default(&ty) {
                        Some(def) => (default_from(&n.params) == def, true),
                        None => (false, false),
                    }
                })
                .unwrap_or((false, false));
            let clicks = cal_file_buttons(
                ctx,
                &window.response,
                window_frame.inner_margin,
                node_id,
                star_gold,
                has_default,
            );
            if clicks.save {
                if let Some(n) = canvas.snarl.get_node(node_id) {
                    cal_file_save(
                        ctx,
                        node_id,
                        display_name.clone(),
                        cal_file_contents(&n.params, &display_name),
                    );
                }
            }
            if clicks.load {
                cal_file_load(ctx, node_id);
            }
            if clicks.save_default {
                if let Some(n) = canvas.snarl.get_node(node_id) {
                    let saved =
                        save_calibration_default(&device_type(&dev_id, &n.params), &n.params);
                    let kind = cal_kind(&display_name);
                    let (text, failed) = match saved {
                        Ok(()) => (
                            format!("Saved as the default for every {kind} you add."),
                            false,
                        ),
                        Err(e) => (format!("Couldn't save the default: {e}."), true),
                    };
                    ctx.data_mut(|d| {
                        d.insert_temp(
                            cal_file_status_id(node_id),
                            CalFileStatus {
                                text,
                                failed,
                                at: Instant::now(),
                            },
                        )
                    });
                }
            }
            if clicks.reset {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    let ty = device_type(&dev_id, &n.params);
                    match calibration_default(&ty) {
                        Some(def) => {
                            cal_default_apply(&mut n.params, &def);
                            cal_after_replace(ctx, node_id, &dev_id);
                            let kind = cal_kind(&display_name);
                            ctx.data_mut(|d| {
                                d.insert_temp(
                                    cal_file_status_id(node_id),
                                    CalFileStatus {
                                        text: format!("Reset to the default for every {kind}."),
                                        failed: false,
                                        at: Instant::now(),
                                    },
                                )
                            });
                        }
                        None => {
                            ctx.data_mut(|d| {
                                d.insert_temp(
                                    cal_file_status_id(node_id),
                                    CalFileStatus {
                                        text: "No default saved for this pad's type.".into(),
                                        failed: true,
                                        at: Instant::now(),
                                    },
                                )
                            });
                        }
                    }
                }
            }
        }
        click_jolt_window(ctx, canvas, node_id, &dev_id, &display_name);
        if !is_open {
            to_close.push(node_id);
            ctx.data_mut(|d| {
                if let Some(mut st) = d.get_temp::<WindowState>(state_id(node_id)) {
                    st.spikes.cancel(&dev_id);
                }
                d.remove::<WindowState>(state_id(node_id));
                d.remove::<CalFileEvent>(cal_file_event_id(node_id));
                d.remove::<CalFileStatus>(cal_file_status_id(node_id));
            });
            close_click_jolt_window(ctx, node_id, &dev_id);
        }
    }
    for nid in to_close {
        open.remove(&nid);
    }
}

/// Content width (points) below which the window body stops reflowing and is
/// drawn at this width, scaled down to fit — smaller text, scopes and controls
/// alike. Narrower than this the two-column layout has no good arrangement left
/// (instruction text a word a line, control rows breaking apart), so shrinking
/// it whole reads better than squeezing it.
const CAL_REF_W: f32 = 780.0;
/// The window's shortest height: its title, the file buttons and a section's
/// header with room to scroll under it.
const CAL_MIN_H: f32 = 240.0;
/// Smallest the body is scaled to, however narrow the window.
const CAL_MIN_SCALE: f32 = 0.35;

/// Run `add_contents` at the window's width when it is at least [`CAL_REF_W`],
/// else at `CAL_REF_W` on a child layer scaled down to the window's width. The
/// layer transform scales input along with painting, so every control keeps
/// working; the parent reserves only the scaled height, so the window never
/// sees the body as wider than itself.
fn scaled_below_ref_width(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let avail = ui.available_width();
    if avail >= CAL_REF_W {
        add_contents(ui);
        return;
    }
    let k = (avail / CAL_REF_W).max(CAL_MIN_SCALE);
    let origin = ui.cursor().min;
    let layer = egui::LayerId::new(ui.layer_id().order, ui.id().with("cal_scaled_body"));
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    let to_global = egui::emath::TSTransform::from_translation(origin.to_vec2())
        * egui::emath::TSTransform::from_scaling(k);
    ui.ctx().set_transform_layer(layer, to_global);
    let mut inner = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(
        egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(CAL_REF_W, f32::INFINITY)),
    ));
    inner.set_clip_rect(to_global.inverse() * ui.clip_rect());
    add_contents(&mut inner);
    let h = inner.min_rect().height() * k;
    ui.allocate_space(egui::vec2(avail, h));
}

// ── Auto-calibration: flat + still watcher ─────────────────────────────────
//
// Runs every app frame (independent of the calibration window) for each
// device.source node that opted in via `gyro_auto_cal`. Keeps a rolling
// 5 s buffer of raw IMU samples; only once every gyro/accel axis holds
// still for the WHOLE window AND gravity unambiguously says the pad lies
// flat on a level surface do the buffer means become the new offsets and
// its variance the new noise floors (one atomic write) — then the watcher
// stays in cooldown until the controller is picked up again.

/// Auto-calibrate is retired as an option: the gyro warm-up capture
/// (`warmup_overlay`) learns the pad model's cold→warm drift and
/// compensates it live, which is the same "recalibrate while it lies
/// still" idea done properly across the whole warm-up — and the two
/// together would only fight over `gyro_offset`. The watcher, its
/// checkbox and the saved `gyro_auto_cal` param are all kept intact in
/// case it comes back; a param saved `true` just sits dormant now.
pub(crate) const AUTO_CAL_ENABLED: bool = false;

/// How long the pad must be flat + still before auto-calibration fires. The
/// stats come from this whole window and apply ATOMICALLY at its end — any
/// violation inside the window keeps poisoning the peak-to-peak checks until
/// it slides out, so a "half-done" calibration can never land.
const AUTOCAL_WINDOW_S: f32 = 5.0;
/// Max peak-to-peak span per gyro axis over the window to count as "still"
/// (normalized units: 0.006 ≈ 12 dps span at the ±2000 dps reference —
/// hand-held tremor is well above this, a table is well below). Also what
/// Calibrate Gyro's prompt counts as "set down" (`gyro_cal_overlay`).
pub(crate) const AUTOCAL_GYRO_P2P: f32 = 0.006;
/// Max peak-to-peak span per accel axis (0.008 ≈ 0.064 G span at ±8 G).
pub(crate) const AUTOCAL_ACCEL_P2P: f32 = 0.008;
/// "Flat" must be UNAMBIGUOUS: mean |ax| / |ay| under this (≈ 3.7° of surface
/// tilt at ±8 G) — a pad held in hands or propped on a stand never passes…
const AUTOCAL_FLAT_XY: f64 = 0.008;
/// …and mean |az| inside this tight band (±1 G ≈ 0.125 at ±8 G, ±8 %).
const AUTOCAL_FLAT_Z: (f32, f32) = (0.115, 0.135);

#[derive(Clone, Default)]
struct AutoCalState {
    /// Rolling raw-sample window [gx, gy, gz, ax, ay, az] at UI frame rate.
    buf: VecDeque<(Instant, [f32; 6])>,
    /// Set after firing; clears once stillness breaks (pad picked up).
    cooldown: bool,
}

fn auto_cal_id(node: NodeId) -> egui::Id {
    egui::Id::new(("auto_cal", node))
}

/// Completion-glow timestamp, separate from `WindowState` so the device-card
/// Calibrate buttons can glow green even when the window is closed (auto-cal).
fn cal_glow_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_done_glow", node))
}

/// Light the completion glow on a device card's Calibrate buttons, for a
/// calibration that finished outside the window (Calibrate Gyro's prompt).
pub(crate) fn mark_calibrated(ctx: &egui::Context, node: NodeId) {
    ctx.data_mut(|d| d.insert_temp(cal_glow_id(node), Instant::now()));
}

/// Border animation for a device card's Calibrate button: orange trail while
/// any calibration session is sampling on that node, green fading glow right
/// after one finishes (manual or auto). Call with the button's rect from any
/// place that renders a Calibrate button for a `device.source` node.
pub fn calibrate_button_activity(ui: &egui::Ui, node: NodeId, rect: egui::Rect) {
    let (sampling, done) = ui.ctx().data(|d| {
        let win = d.get_temp::<WindowState>(state_id(node));
        let sampling = win
            .as_ref()
            .map(|s| {
                s.gyro.sampling
                    || s.stick.sampling
                    || s.trig.sampling
                    || s.orient.sampling_axis.is_some()
            })
            .unwrap_or(false);
        // Manual completions live in WindowState; auto-cal also stamps the
        // standalone key so the glow works with the window closed. Take the
        // most recent so neither can shadow a fresh one with a stale one.
        let done = match (
            d.get_temp::<Instant>(cal_glow_id(node)),
            win.and_then(|s| s.gyro.done_at),
        ) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        (sampling, done)
    });
    if sampling {
        button_border_trail(ui, rect);
    } else if let Some(done) = done {
        button_done_glow(ui, rect, done);
    }
}

pub fn auto_cal_tick(ctx: &egui::Context, canvas: &mut Canvas, live: &LiveSignals) {
    // Retired in favour of the warm-up capture (see [`AUTO_CAL_ENABLED`]).
    if !AUTO_CAL_ENABLED {
        return;
    }
    let candidates: Vec<(NodeId, String, bool, Vec<String>)> = canvas
        .snarl
        .node_ids()
        .filter(|(_, n)| {
            n.module_id == "device.source"
                && n.params
                    .get("gyro_auto_cal")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
        })
        .filter_map(|(id, n)| {
            let dev = n
                .params
                .get("device_id")
                .and_then(|v| v.as_str())?
                .to_string();
            let skip_accel = skip_accel_cal(&n.params);
            Some((id, dev, skip_accel, node_pin_ids(n)))
        })
        .collect();

    for (node_id, dev_id, skip_accel, pin_ids) in candidates {
        if !caps_for_pins(&dev_id, &pin_ids).gyro {
            continue;
        }
        // Device disconnected → its pins vanish; read_float would return
        // steady zeros, which look perfectly "still". Require a live stream.
        if !live.contains_key(&(dev_id.clone(), "gyro_x".to_string())) {
            continue;
        }
        // A manual sampling session owns the offsets while it runs.
        let manual = ctx.data(|d| {
            d.get_temp::<WindowState>(state_id(node_id))
                .map(|s| s.gyro.sampling)
                .unwrap_or(false)
        });
        if manual {
            continue;
        }

        let raw = [
            read_float(live, &dev_id, "gyro_x"),
            read_float(live, &dev_id, "gyro_y"),
            read_float(live, &dev_id, "gyro_z"),
            read_float(live, &dev_id, "accel_x"),
            read_float(live, &dev_id, "accel_y"),
            read_float(live, &dev_id, "accel_z"),
        ];

        let fired = ctx.data_mut(|d| {
            let st = d.get_temp_mut_or_insert_with::<AutoCalState>(
                auto_cal_id(node_id),
                AutoCalState::default,
            );
            let now = Instant::now();
            st.buf.push_back((now, raw));
            let keep = std::time::Duration::from_secs_f32(AUTOCAL_WINDOW_S * 1.25);
            while st
                .buf
                .front()
                .map(|(t, _)| now.duration_since(*t) > keep)
                .unwrap_or(false)
            {
                st.buf.pop_front();
            }
            let span = st
                .buf
                .front()
                .map(|(t, _)| now.duration_since(*t).as_secs_f32())
                .unwrap_or(0.0);
            if span < AUTOCAL_WINDOW_S || st.buf.len() < 30 {
                return None;
            }

            let mut mn = [f32::INFINITY; 6];
            let mut mx = [f32::NEG_INFINITY; 6];
            let mut mean = [0.0_f64; 6];
            for (_, s) in &st.buf {
                for i in 0..6 {
                    mn[i] = mn[i].min(s[i]);
                    mx[i] = mx[i].max(s[i]);
                    mean[i] += s[i] as f64;
                }
            }
            let n = st.buf.len() as f64;
            for m in &mut mean {
                *m /= n;
            }

            let still = (0..3).all(|i| mx[i] - mn[i] < AUTOCAL_GYRO_P2P)
                && (3..6).all(|i| mx[i] - mn[i] < AUTOCAL_ACCEL_P2P);
            if !still {
                // Movement re-arms the watcher for the next put-down.
                st.cooldown = false;
                return None;
            }
            if st.cooldown {
                return None;
            }
            let flat = mean[3].abs() < AUTOCAL_FLAT_XY
                && mean[4].abs() < AUTOCAL_FLAT_XY
                && (AUTOCAL_FLAT_Z.0..=AUTOCAL_FLAT_Z.1).contains(&(mean[5].abs() as f32));
            if !flat {
                return None;
            }

            let mut var = [0.0_f64; 6];
            for (_, s) in &st.buf {
                for i in 0..6 {
                    let dv = s[i] as f64 - mean[i];
                    var[i] += dv * dv;
                }
            }
            for v in &mut var {
                *v /= n;
            }
            st.cooldown = true;
            Some((mean, var))
        });
        let Some((mean, var)) = fired else { continue };

        // The means as measured — no snapping to zero (see the manual path).
        let snap = |v: f64| v as f32;
        let g_floor = (var[0] + var[1] + var[2]).sqrt() as f32;
        let a_floor = ((var[3] + var[4]) * 1.5).sqrt() as f32;
        if let Some(nd) = canvas.snarl.get_node_mut(node_id) {
            nd.params.insert(
                "gyro_offset".into(),
                serde_json::json!([snap(mean[0]), snap(mean[1]), snap(mean[2])]),
            );
            if !skip_accel {
                nd.params.insert(
                    "accel_offset".into(),
                    serde_json::json!([snap(mean[3]), snap(mean[4]), 0.0_f32]),
                );
            }
            nd.params
                .insert("gyro_calibrated".into(), Value::Bool(true));
            nd.params
                .insert("gyro_noise_floor".into(), serde_json::json!(g_floor));
            nd.params
                .insert("accel_noise_floor".into(), serde_json::json!(a_floor));
        }
        // Light the completion glow: on the device-card Calibrate buttons
        // always, and inside the calibration window if it's open.
        ctx.data_mut(|d| {
            d.insert_temp(cal_glow_id(node_id), Instant::now());
            if let Some(mut st) = d.get_temp::<WindowState>(state_id(node_id)) {
                st.gyro.done_at = Some(Instant::now());
                d.insert_temp(state_id(node_id), st);
            }
        });
    }
}

/// Whether a capture in this window's state is running.
fn window_busy(ui: &egui::Ui, node_id: NodeId, busy: impl FnOnce(&WindowState) -> bool) -> bool {
    ui.ctx()
        .data(|d| d.get_temp::<WindowState>(state_id(node_id)))
        .is_some_and(|s| busy(&s))
}

fn draw_window_body(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    caps: CalCaps,
    live: &LiveSignals,
    scope_taps: &flexinput_engine::ScopeTaps,
    spike_settings: &SpikeSettings,
    gyro_drift: &GyroDriftSettings,
    click_gates: &ClickGateSettings,
) {
    let lo = Layout::compute(ui);
    if caps.gyro {
        gyro_section(
            ui,
            canvas,
            node_id,
            dev_id,
            live,
            lo,
            scope_taps,
            spike_settings,
            click_gates,
        );
        ui.separator();
    }
    if caps.orientation {
        orientation_section(ui, canvas, node_id, dev_id, live, gyro_drift);
        ui.separator();
    }
    if caps.sticks {
        sticks_section(ui, canvas, node_id, dev_id, live, lo, caps);
        ui.separator();
    }
    if caps.triggers {
        triggers_section(ui, canvas, node_id, dev_id, live, lo);
    } else if let Some(actuator) = trigger_click_actuator(canvas, node_id, dev_id) {
        trigger_haptics_section(ui, canvas, node_id, dev_id, live, lo, actuator);
    }
    if crate::model::is_steam_controller(dev_id) {
        ui.separator();
        grip_touch_section(ui, canvas, node_id, dev_id, live, lo);
    }
    ui.ctx().request_repaint();
}

// The grip sensors' touch and release levels, the defaults the pad and Steam
// use, and the ranges it takes (settings 34 and 35).
const GRIP_TOUCH_DEFAULT: f32 = 100.0;
const GRIP_RELEASE_DEFAULT: f32 = 80.0;
const GRIP_TOUCH_RANGE: (f32, f32) = (25.0, 400.0);
const GRIP_RELEASE_RANGE: (f32, f32) = (25.0, 100.0);
/// The top of a grip strip, in those levels.
const GRIP_SCALE: f32 = 425.0;

/// A Steam Controller's trackpads, left then right: their touch fields (x, y,
/// contact), their clicks, and the grip beside each.
const TPAD_FIELDS: [[&str; 3]; 2] = [
    ["touch1_x", "touch1_y", "touch1_active"],
    ["touch2_x", "touch2_y", "touch2_active"],
];
/// A Steam Controller's pad clicks and grips, as its own reader names them: this
/// window only opens for the pad read off its own reports, which has no SDL Misc
/// slots to read.
const TPAD_CLICK_PINS: [&str; 2] = ["btn_touchpad", "btn_touchpad2"];
const GRIP_PINS: [&str; 2] = ["btn_grip_l", "btn_grip_r"];
/// Directions a pad's edge trace needs before Stop & save keeps it.
const TPAD_MIN_BUCKETS: usize = 48;
/// How far out a touch has to be to count toward the edge trace.
const TPAD_EDGE_MIN: f32 = 0.4;
const TPAD_TRAIL_LEN: usize = 48;
/// The pressure circle at the sensor's full scale, as a share of the pad's side.
const PRESS_RING: f32 = 0.17;

/// A Steam Controller's trackpads and grip sensors: each pad as the thumb
/// reaches it, calibrated, with its grip's strip on its outer side; then the
/// pads' tracking and click feedback.
fn grip_touch_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    lo: Layout,
) {
    use flexinput_engine::eval::{TrackpadCal, TRACKPAD_DEADZONE_MAX, TRACKPAD_OFFSET_MAX};
    let done = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("tpads_calibrated").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    if !section_header(
        ui,
        node_id,
        "Grip and Touch",
        done,
        window_busy(ui, node_id, |s| s.tpad.sampling),
    ) {
        return;
    }
    let cals: [TrackpadCal; 2] = ["l", "r"].map(|side| {
        canvas
            .snarl
            .get_node(node_id)
            .map(|n| TrackpadCal::from_params(&n.params, side))
            .unwrap_or_default()
    });
    // Each pad's finger as the reader hands it on, before calibration.
    let raw: [Option<[f32; 2]>; 2] = std::array::from_fn(|i| {
        let [px, py, pa] = TPAD_FIELDS[i];
        (read_float(live, dev_id, pa) > 0.5)
            .then(|| [read_float(live, dev_id, px), read_float(live, dev_id, py)])
    });

    // The trace and the trails, a frame at a time. While tracing the pads show
    // the finger as it comes, otherwise as calibration puts it; a touch the
    // outer deadzone keeps from counting stays out of the trail.
    let mut strays: [Option<[f32; 2]>; 2] = [None; 2];
    let (sampling, edges, trails) = ui.ctx().data_mut(|d| {
        let st =
            d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
        for i in 0..2 {
            let clicked = read_float(live, dev_id, TPAD_CLICK_PINS[i]) > 0.5;
            let mut shown = raw[i].map(|[x, y]| {
                if st.tpad.sampling {
                    push_tpad_edge(&mut st.tpad.edges[i], x, y);
                    [x, y]
                } else {
                    cals[i].calibrated(x, y).to_array()
                }
            });
            st.tpad_counted[i] = shown.is_some_and(|p| {
                st.tpad.sampling
                    || cals[i].touch_counts(glam::Vec2::from_array(p), st.tpad_counted[i], clicked)
            });
            if !st.tpad_counted[i] {
                strays[i] = shown.take();
            }
            let trail = &mut st.tpad_trail[i];
            if shown.is_some() || trail.back().is_some_and(Option::is_some) {
                if trail.len() >= TPAD_TRAIL_LEN {
                    trail.pop_front();
                }
                trail.push_back(shown);
            }
        }
        (st.tpad.sampling, st.tpad.edges, st.tpad_trail.clone())
    });
    if sampling {
        ui.ctx().request_repaint();
    }

    // What each pad's click and press go by: its own click force, else the one
    // both pads had before they had their own.
    let force: [f32; 2] = ["tp_click_force_l", "tp_click_force_r"].map(|key| {
        let shared = read_param_f32(
            canvas,
            node_id,
            "tp_click_force",
            automap::TRACKPAD_CLICK_FORCE,
        );
        read_param_f32(canvas, node_id, key, shared)
    });
    let hold = read_param_f32(
        canvas,
        node_id,
        "tp_click_hold",
        automap::TRACKPAD_CLICK_HOLD,
    );
    let grip = (
        read_param_f32(canvas, node_id, "grip_touch", GRIP_TOUCH_DEFAULT),
        read_param_f32(canvas, node_id, "grip_release", GRIP_RELEASE_DEFAULT),
    );

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(lo.left_w);
            instruct_step(ui, 1, &[(false, "Click "), (true, "Start"), (false, ".")]);
            instruct_step(
                ui,
                2,
                &[
                    (false, "Holding the controller as you play, "),
                    (true, "trace each trackpad's edge"),
                    (
                        false,
                        " with your thumb, slowly, all the way round, a few times.",
                    ),
                ],
            );
            instruct_step(
                ui,
                3,
                &[(false, "Click "), (true, "Stop & save"), (false, ".")],
            );
            ui.add_space(6.0);
            instruct_line(ui, &[(false,
                "What your thumb reaches then reads as the whole pad, corners and all. A touch \
                 landing in the orange band doesn't count until it comes inside; Offset widens \
                 the band on the grip side, where a thumb gets close to the pad first.")]);
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if cal_button(ui, if sampling { "Stop & save" } else { "Start" }).clicked() {
                    if sampling {
                        ui.ctx().data_mut(|d| {
                            let st = d.get_temp_mut_or_insert_with::<WindowState>(
                                state_id(node_id),
                                WindowState::default,
                            );
                            st.tpad.sampling = false;
                        });
                        if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                            // A pad traced too little keeps what it had.
                            let mut saved = false;
                            for (side, e) in ["l", "r"].iter().zip(&edges) {
                                if traced_buckets(e) >= TPAD_MIN_BUCKETS {
                                    n.params.insert(
                                        format!("tpad_{side}_radial"),
                                        serde_json::json!(derive_tpad_profile(e).to_vec()),
                                    );
                                    saved = true;
                                }
                            }
                            if saved {
                                n.params
                                    .insert("tpads_calibrated".into(), Value::Bool(true));
                            }
                        }
                    } else {
                        ui.ctx().data_mut(|d| {
                            let st = d.get_temp_mut_or_insert_with::<WindowState>(
                                state_id(node_id),
                                WindowState::default,
                            );
                            st.tpad = TrackpadSession {
                                sampling: true,
                                ..Default::default()
                            };
                        });
                    }
                }
                if cal_button(ui, "Reset").clicked() {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.remove("tpad_l_radial");
                        n.params.remove("tpad_r_radial");
                        n.params
                            .insert("tpads_calibrated".into(), Value::Bool(false));
                    }
                }
            });
            if sampling {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Edge L {}/{}  R {}/{}",
                        traced_buckets(&edges[0]),
                        TPAD_MIN_BUCKETS,
                        traced_buckets(&edges[1]),
                        TPAD_MIN_BUCKETS,
                    ))
                    .size(crate::settings::ui_size(INSTRUCT_SIZE))
                    .color(ORANGE),
                );
            }
            ui.add_space(12.0);
            instruct_line(
                ui,
                &[
                    (false, "On each "),
                    (true, "grip strip"),
                    (
                        false,
                        ", drag the yellow pin to set how near a hand has to come: lower reaches \
                         further. The small mark under it is where the sensor lets go again. One \
                         setting covers both grips.",
                    ),
                ],
            );
            ui.add_space(4.0);
            if cal_button(ui, "Reset grips").clicked() {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    // To the defaults rather than absent, or the pad would keep what it had.
                    n.params
                        .insert("grip_touch".into(), serde_json::json!(GRIP_TOUCH_DEFAULT));
                    n.params.insert(
                        "grip_release".into(),
                        serde_json::json!(GRIP_RELEASE_DEFAULT),
                    );
                }
            }
        });
        // The pads hug the window's right edge like the sticks above them, each
        // with its own rows under it; then the rows both share.
        ui.vertical(|ui| {
            ui.set_width(lo.right_w);
            let mut grip_edit = None;
            let mut rows: Vec<(String, f32)> = Vec::new();
            let label_w = ui
                .painter()
                .layout_no_wrap(
                    "Outer deadzone".into(),
                    crate::settings::ui_font(INSTRUCT_SIZE),
                    ORANGE,
                )
                .size()
                .x;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = lo.scope_gap;
                for (i, side) in ["l", "r"].into_iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.set_width(lo.cell_w);
                        let own_force = read_float(live, dev_id, automap::TOUCH_OWN_FORCE_PINS[i]);
                        let click_at = if force[i] > 0.0 {
                            Some(force[i])
                        } else {
                            (own_force > 0.0).then_some(own_force)
                        };
                        let trace = (0..STICK_BUCKETS)
                            .filter(|&b| edges[i][b] > 0.0)
                            .map(|b| {
                                let a = b as f32 / STICK_BUCKETS as f32 * std::f32::consts::TAU;
                                let p = [edges[i][b] * a.cos(), edges[i][b] * a.sin()];
                                (
                                    b,
                                    if sampling {
                                        p
                                    } else {
                                        cals[i].calibrated(p[0], p[1]).to_array()
                                    },
                                )
                            })
                            .collect();
                        let view = PadView {
                            left: i == 0,
                            label: if i == 0 { "L" } else { "R" },
                            at: trails[i].back().copied().flatten(),
                            stray: strays[i],
                            trail: &trails[i],
                            trace,
                            frame: (!sampling).then_some(&cals[i]),
                            pressure: read_float(live, dev_id, automap::TOUCH_RAW_PRESSURE_PINS[i]),
                            click_at,
                            hold_at: click_at.filter(|_| hold > 0.0).map(|f| f * hold),
                            clicked: read_float(live, dev_id, TPAD_CLICK_PINS[i]) > 0.5,
                            grip_on: read_float(live, dev_id, GRIP_PINS[i]) > 0.5,
                            grip,
                        };
                        if let Some(g) =
                            trackpad_cell(ui, &view, lo, egui::Id::new(("tpad_cell", node_id, i)))
                        {
                            grip_edit = Some(g);
                        }
                        ui.add_space(4.0);
                        let row = |ui: &mut egui::Ui,
                                   name: &str,
                                   v: f32,
                                   max: f32,
                                   zero: Option<&str>,
                                   hover: &str| {
                            pad_row(
                                ui,
                                lo.cell_w,
                                label_w,
                                name,
                                v * 100.0,
                                max * 100.0,
                                zero,
                                hover,
                            )
                            .map(|p| p / 100.0)
                        };
                        if let Some(v) = row(
                            ui,
                            "Outer deadzone",
                            cals[i].deadzone,
                            TRACKPAD_DEADZONE_MAX,
                            None,
                            "The band inside this pad's edge where a touch doesn't count, so a \
                             thumb resting against the side touches nothing. One that started \
                             inside goes on out there, at the edge, and a click counts anywhere. \
                             The square inside reads as the whole pad.",
                        ) {
                            rows.push((format!("tpad_{side}_deadzone"), v));
                        }
                        if let Some(v) = row(
                            ui,
                            "Offset",
                            cals[i].shift.abs(),
                            TRACKPAD_OFFSET_MAX,
                            None,
                            "Moves this pad's live square away from its grip by this much: the \
                             band widens on the grip side, where a thumb gets close to the pad \
                             first, and the middle moves with it.",
                        ) {
                            rows.push((format!("tpad_{side}_offset"), v));
                        }
                        if let Some(v) = row(
                            ui,
                            "Click force",
                            force[i],
                            1.0,
                            Some("Own"),
                            "How hard to press this trackpad for a click, on the scale of its \
                             pressure circle; it lets go a little under it. At Own it clicks where \
                             the pad itself does.",
                        ) {
                            rows.push((format!("tp_click_force_{side}"), v));
                        }
                    });
                }
            });
            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                for (key, v) in rows {
                    n.params.insert(key, serde_json::json!(v));
                }
                if let Some((touch, release)) = grip_edit {
                    n.params
                        .insert("grip_touch".into(), serde_json::json!(touch.round()));
                    n.params
                        .insert("grip_release".into(), serde_json::json!(release.round()));
                }
            }
            ui.add_space(6.0);
            pad_click_rows(ui, canvas, node_id, lo);
            ui.add_space(2.0);
            tracking_row(ui, canvas, node_id, lo.right_w);
        });
    });
}

/// One trackpad's cell, as [`trackpad_cell`] draws it.
struct PadView<'a> {
    /// The left pad, whose grip strip is on its left.
    left: bool,
    label: &'static str,
    /// The finger, in the cell's space.
    at: Option<[f32; 2]>,
    /// A finger the outer deadzone keeps from counting, where it is.
    stray: Option<[f32; 2]>,
    trail: &'a VecDeque<Option<[f32; 2]>>,
    /// The edge trace, by direction, in the cell's space.
    trace: Vec<(usize, [f32; 2])>,
    /// The calibration whose live frame (deadzone and offset) to show; none while
    /// tracing, when the pad is shown as it comes.
    frame: Option<&'a flexinput_engine::eval::TrackpadCal>,
    /// The sensor's pressure, where the pad clicks on that scale, and where
    /// click stabilisation starts.
    pressure: f32,
    click_at: Option<f32>,
    hold_at: Option<f32>,
    clicked: bool,
    /// The grip sensor beside it: whether it senses a hand, and its touch and
    /// release levels.
    grip_on: bool,
    grip: (f32, f32),
}

/// A trackpad as the thumb reaches it: the square pad, its live frame inside the
/// outer deadzone (orange) and moved by the offset, crossed at the middle it
/// reads; the finger and its trail, the edge trace, and around the finger its
/// pressure against where it clicks; its grip's strip on the outer side. Returns
/// the grip's new touch and release levels while one is dragged.
fn trackpad_cell(ui: &mut egui::Ui, v: &PadView, lo: Layout, id: egui::Id) -> Option<(f32, f32)> {
    const STRIP_W: f32 = 12.0;
    const MARGIN: f32 = 10.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(lo.cell_w, lo.cell_h), Sense::hover());
    let strip_zone = STRIP_W + 2.0 * MARGIN;
    let side = (rect.height() - 2.0 * MARGIN)
        .min(rect.width() - strip_zone - MARGIN)
        .max(40.0);
    let (strip_x, pad_cx) = if v.left {
        (
            rect.left() + MARGIN,
            (rect.left() + strip_zone + rect.right()) * 0.5,
        )
    } else {
        (
            rect.right() - MARGIN - STRIP_W,
            (rect.left() + rect.right() - strip_zone) * 0.5,
        )
    };
    let pad =
        egui::Rect::from_center_size(egui::pos2(pad_cx, rect.center().y), egui::vec2(side, side));
    let strip = egui::Rect::from_min_max(
        egui::pos2(strip_x, rect.top() + MARGIN),
        egui::pos2(strip_x + STRIP_W, rect.bottom() - MARGIN),
    );
    let half = side * 0.5;
    let to_screen =
        |p: [f32; 2]| egui::pos2(pad.center().x + p[0] * half, pad.center().y - p[1] * half);
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, crate::settings::tinted_gray(15));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(50)),
        egui::epaint::StrokeKind::Inside,
    );

    // The pad, the deadzone round its live frame, and the frame crossed at the
    // middle it reads.
    let round = |r: egui::Rect| r.width().min(r.height()) * 0.12;
    let live = match v.frame {
        Some(cal) => {
            let [left, right, bottom, top] = cal.live();
            painter.rect_filled(pad, round(pad), Color32::from_rgb(72, 52, 26));
            let live = egui::Rect::from_min_max(to_screen([left, top]), to_screen([right, bottom]));
            painter.rect_filled(live, round(live), crate::settings::tinted_gray(26));
            live
        }
        None => {
            painter.rect_filled(pad, round(pad), crate::settings::tinted_gray(26));
            pad
        }
    };
    let faint = Stroke::new(1.0_f32, crate::settings::tinted_gray(42));
    painter.line_segment(
        [
            egui::pos2(live.left(), live.center().y),
            egui::pos2(live.right(), live.center().y),
        ],
        faint,
    );
    painter.line_segment(
        [
            egui::pos2(live.center().x, live.top()),
            egui::pos2(live.center().x, live.bottom()),
        ],
        faint,
    );
    painter.rect_stroke(
        pad,
        round(pad),
        Stroke::new(1.0_f32, crate::settings::tinted_gray(80)),
        egui::epaint::StrokeKind::Inside,
    );

    // The edge trace, broken where a direction is untraced.
    let green = Stroke::new(1.6_f32, Color32::from_rgb(80, 200, 100));
    for pair in v.trace.windows(2) {
        if pair[1].0 == pair[0].0 + 1 {
            painter.line_segment([to_screen(pair[0].1), to_screen(pair[1].1)], green);
        }
    }
    if let (Some(first), Some(last)) = (v.trace.first(), v.trace.last()) {
        if first.0 == 0 && last.0 == STICK_BUCKETS - 1 {
            painter.line_segment([to_screen(last.1), to_screen(first.1)], green);
        }
    }

    // The finger's trail, fading, broken where it lifted.
    let n = v.trail.len().max(1) as f32;
    for (k, pair) in v.trail.iter().zip(v.trail.iter().skip(1)).enumerate() {
        if let (Some(a), Some(b)) = pair {
            let alpha = (30.0 + 170.0 * k as f32 / n) as u8;
            painter.line_segment(
                [to_screen(*a), to_screen(*b)],
                Stroke::new(
                    1.25_f32,
                    Color32::from_rgba_unmultiplied(220, 80, 80, alpha),
                ),
            );
        }
    }

    // The finger, and around it its pressure: the outer ring the sensor's full
    // scale, the bright one where it clicks, the faint one where click
    // stabilisation holds the pointer.
    if let Some(p) = v.at {
        let c = to_screen(p);
        let full = side * PRESS_RING;
        let radius = |f: f32| full * f.clamp(0.0, 1.0);
        let colour = if v.clicked { ORANGE } else { FILL_LIVE };
        painter.circle_stroke(
            c,
            full,
            Stroke::new(1.0_f32, crate::settings::tinted_gray(70)),
        );
        painter.circle_filled(c, radius(v.pressure), colour.gamma_multiply(0.3));
        painter.circle_stroke(c, radius(v.pressure), Stroke::new(1.5_f32, colour));
        if let Some(h) = v.hold_at {
            painter.circle_stroke(
                c,
                radius(h),
                Stroke::new(1.0_f32, crate::settings::tinted_gray(130)),
            );
        }
        if let Some(f) = v.click_at {
            painter.circle_stroke(
                c,
                radius(f),
                Stroke::new(2.0_f32, crate::settings::tinted_gray(230)),
            );
        }
        painter.circle_filled(
            c,
            4.0,
            if v.clicked {
                ORANGE
            } else {
                Color32::from_rgb(220, 80, 80)
            },
        );
    }
    // A thumb in the band that doesn't count: where it is, and nothing more.
    if let Some(p) = v.stray {
        painter.circle_stroke(
            to_screen(p),
            5.0,
            Stroke::new(1.5_f32, crate::settings::tinted_gray(140)),
        );
    }

    // The pad's name in the corner away from its grip, lit while it clicks.
    let (corner, align) = if v.left {
        (
            rect.right_top() + egui::vec2(-8.0, 4.0),
            egui::Align2::RIGHT_TOP,
        )
    } else {
        (
            rect.left_top() + egui::vec2(8.0, 4.0),
            egui::Align2::LEFT_TOP,
        )
    };
    painter.text(
        corner,
        align,
        v.label,
        crate::settings::ui_font(20.0),
        if v.clicked {
            ORANGE
        } else {
            crate::settings::tinted_gray(80)
        },
    );
    resp.on_hover_text(
        "This trackpad as your thumb reaches it. The circle around your thumb is \
        how hard it presses: the bright ring is where the pad clicks (with the pad's own click, \
        learnt from your first click), the faint one where click stabilisation starts holding \
        the pointer, the outer one the sensor's full scale. A grey ring is a touch in the orange \
        band that doesn't count.",
    );

    grip_strip(ui, strip, id.with("grip"), v.grip_on, v.grip, v.left)
}

/// A grip sensor's strip: lit while it senses a hand, with the pin where it does
/// (its touch level) and a mark under it where it lets go (its release level),
/// both draggable. The pad says only whether a hand is near, not how near, so
/// the strip lights up to the pin. `pins_right`: the pins point right, toward
/// the pad. Returns the new levels while one is dragged.
fn grip_strip(
    ui: &egui::Ui,
    strip: egui::Rect,
    id: egui::Id,
    on: bool,
    (touch, release): (f32, f32),
    pins_right: bool,
) -> Option<(f32, f32)> {
    let y_of = |level: f32| strip.bottom() - (level / GRIP_SCALE).clamp(0.0, 1.0) * strip.height();
    let level_of = |y: f32| (strip.bottom() - y) / strip.height() * GRIP_SCALE;
    let resp = ui.interact(
        strip.expand2(egui::vec2(10.0, 6.0)),
        id,
        Sense::click_and_drag(),
    );
    let painter = ui.painter();
    let r = strip.width() * 0.5;
    let (touch_y, release_y) = (y_of(touch), y_of(release.min(touch)));
    painter.rect_filled(strip, r, crate::settings::tinted_gray(32));
    painter.rect_filled(
        egui::Rect::from_x_y_ranges(strip.x_range(), touch_y..=release_y),
        2.0,
        DIGITAL_LABEL_COLOR.gamma_multiply(0.22),
    );
    if on {
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(strip.left(), touch_y), strip.right_bottom()),
            r,
            DIGITAL_LABEL_COLOR,
        );
    }
    let (near, far, out) = if pins_right {
        (strip.right(), strip.left(), 1.0)
    } else {
        (strip.left(), strip.right(), -1.0)
    };
    let release_head = egui::pos2(near + out * 6.0, release_y);
    painter.line_segment(
        [egui::pos2(far, release_y), release_head],
        Stroke::new(1.5_f32, DIGITAL_LABEL_COLOR.gamma_multiply(0.7)),
    );
    painter.circle_stroke(
        release_head,
        3.0,
        Stroke::new(1.5_f32, DIGITAL_LABEL_COLOR.gamma_multiply(0.7)),
    );
    let touch_head = egui::pos2(near + out * 9.0, touch_y);
    painter.line_segment(
        [egui::pos2(far, touch_y), touch_head],
        Stroke::new(2.0_f32, DIGITAL_LABEL_COLOR),
    );
    painter.circle_filled(touch_head, 4.5, DIGITAL_LABEL_COLOR);
    painter.circle_stroke(
        touch_head,
        4.5,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(30)),
    );

    let mut edit = None;
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            // Sticky: the mark nearer the press when it began stays taken.
            let key = id.with("release");
            let release_taken = if resp.drag_started() || resp.clicked() {
                let taken = (p.y - release_y).abs() < (p.y - touch_y).abs();
                ui.ctx().data_mut(|d| d.insert_temp(key, taken));
                taken
            } else {
                ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false)
            };
            let level = level_of(p.y);
            edit = Some(if release_taken {
                (
                    touch,
                    level.clamp(GRIP_RELEASE_RANGE.0, GRIP_RELEASE_RANGE.1.min(touch)),
                )
            } else {
                // The release mark goes down with the pin rather than sit over it.
                let t = level.clamp(GRIP_TOUCH_RANGE.0, GRIP_TOUCH_RANGE.1);
                (t, release.min(t).max(GRIP_RELEASE_RANGE.0))
            });
        }
    }
    resp.on_hover_text(
        "This grip's sensor, lit while it senses a hand. Drag the yellow pin to set \
        how near a hand has to come: lower reaches further. The small mark under it is where the \
        sensor lets go again: the band between keeps a hand at the edge of its reach from \
        flickering it. One setting covers both grips.",
    );
    edit
}

/// One of a trackpad's rows under its cell: a percentage, 0 shown as `zero`
/// where it means something of its own; `label_w` keeps the sliders of a column
/// lined up. Returns the new percentage when it changed.
#[allow(clippy::too_many_arguments)]
fn pad_row(
    ui: &mut egui::Ui,
    width: f32,
    label_w: f32,
    name: &str,
    pct: f32,
    max: f32,
    zero: Option<&str>,
    hover: &str,
) -> Option<f32> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let h = ui.spacing().interact_size.y;
        let (rect, label) = ui.allocate_exact_size(egui::vec2(label_w, h), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            name,
            crate::settings::ui_font(INSTRUCT_SIZE),
            ORANGE,
        );
        label.on_hover_text(hover);
        let dv_w = 52.0;
        ui.spacing_mut().slider_width = (width - label_w - dv_w - 2.0 * 6.0).max(24.0);
        let mut v = pct;
        ui.add(
            egui::Slider::new(&mut v, 0.0..=max)
                .show_value(false)
                .clamping(egui::SliderClamping::Always),
        )
        .on_hover_text(hover);
        let zero = zero.map(str::to_owned);
        ui.add_sized(
            [dv_w, h],
            egui::DragValue::new(&mut v)
                .speed(0.5)
                .range(0.0..=max)
                .custom_formatter(move |v, _| match &zero {
                    Some(z) if v <= 0.0 => z.clone(),
                    _ => format!("{v:.0}%"),
                })
                .custom_parser(|s| s.trim().trim_end_matches('%').trim().parse().ok()),
        );
        if (v - pct).abs() > 1e-3 {
            out = Some(v.clamp(0.0, max));
        }
    });
    out
}

/// Records a touch at (`x`, `y`) toward a trackpad's edge trace: the farthest
/// reached in its direction. A direction's bucket is centred on it, as
/// `apply_stick_scale` reads a profile.
fn push_tpad_edge(edges: &mut [f32; STICK_BUCKETS], x: f32, y: f32) {
    let r = (x * x + y * y).sqrt();
    if r < TPAD_EDGE_MIN {
        return;
    }
    let turn = (y.atan2(x) / std::f32::consts::TAU + 1.0) % 1.0;
    let b = (turn * STICK_BUCKETS as f32).round() as usize % STICK_BUCKETS;
    edges[b] = edges[b].max(r);
}

fn traced_buckets(edges: &[f32; STICK_BUCKETS]) -> usize {
    edges.iter().filter(|&&r| r > 0.0).count()
}

/// A trackpad's calibration profile from its edge trace: each direction's scale
/// that takes the reach there to the square's edge. Untraced directions take
/// their neighbours' reach.
fn derive_tpad_profile(edges: &[f32; STICK_BUCKETS]) -> [f32; RADIAL_N] {
    let have = edges.map(|r| r > 0.0);
    let reach = fill_and_smooth_ring(*edges, have);
    std::array::from_fn(|i| {
        let a = i as f32 / RADIAL_N as f32 * std::f32::consts::TAU;
        let to_edge = 1.0 / a.cos().abs().max(a.sin().abs());
        if reach[i] > 0.1 {
            (to_edge / reach[i]).clamp(0.5, 2.5)
        } else {
            1.0
        }
    })
}

/// The narrowest a slider's slot gets in the trackpads' wrapping rows, with its
/// value and name; a row as wide as two takes two side by side.
const PAD_SLOT_MIN_W: f32 = 200.0;
/// The click style's box.
const PAD_COMBO_W: f32 = 120.0;

/// How wide each slider's slot is in a wrapping row `width` wide: half of it
/// where two fit, else all of it.
fn pad_slot_w(ui: &egui::Ui, width: f32) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    if width >= 2.0 * PAD_SLOT_MIN_W + gap {
        ((width - gap) * 0.5).floor()
    } else {
        width
    }
}

/// A control in a wrapping row, given exactly `w`: the row wraps by that, as it
/// can't by a slider's or a box's own size, which takes whatever is left of the
/// row and then runs past it.
fn slot<R>(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(w, h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(w);
            add(ui)
        },
    )
    .inner
}

/// The track a slider with its value and name gets in a slot `w` wide: the rest
/// once the name and the widest value it shows (`widest`) are in, with room to
/// spare, as a value can show wider than that while it's dragged.
fn slot_slider_w(ui: &egui::Ui, w: f32, name: &str, widest: &str) -> f32 {
    let text = |s: &str| {
        ui.painter()
            .layout_no_wrap(
                s.to_owned(),
                egui::TextStyle::Body.resolve(ui.style()),
                Color32::WHITE,
            )
            .size()
            .x
    };
    let value =
        (text(widest) + 2.0 * ui.spacing().button_padding.x).max(ui.spacing().interact_size.x);
    (w - text(name) - value - 2.0 * ui.spacing().item_spacing.x - 16.0).max(30.0)
}

/// The trackpads' tracking both pads share (`automap::TRACKPAD_TRACKING`, applied
/// by the Steam Controller's reader to each report): stabilisation and click
/// stabilisation, side by side where they fit.
fn tracking_row(ui: &mut egui::Ui, canvas: &mut Canvas, node_id: NodeId, width: f32) {
    let mut stabilize =
        read_param_f32(canvas, node_id, "tp_stabilize", automap::TRACKPAD_STABILIZE) * 100.0;
    let mut hold = read_param_f32(
        canvas,
        node_id,
        "tp_click_hold",
        automap::TRACKPAD_CLICK_HOLD,
    ) * 100.0;
    let mut changed: Vec<(&str, f32)> = Vec::new();
    let w = pad_slot_w(ui, width);
    ui.horizontal_wrapped(|ui| {
        slot(ui, w, |ui| {
            ui.spacing_mut().slider_width = slot_slider_w(ui, w, "Stabilisation", "100%");
            if ui.add(egui::Slider::new(&mut stabilize, 0.0..=100.0).step_by(5.0).suffix("%").text("Stabilisation"))
                .on_hover_text("Steadies both trackpads' tracking: a resting or slow finger stops \
                    shaking, while a quick swipe still keeps up. Higher is steadier, and a slow move \
                    trails a little more.")
                .changed()
            {
                changed.push(("tp_stabilize", stabilize / 100.0));
            }
        });
        slot(ui, w, |ui| {
            ui.spacing_mut().slider_width = slot_slider_w(ui, w, "Click stabilisation", "100%");
            if ui.add(egui::Slider::new(&mut hold, 0.0..=100.0).step_by(5.0)
                    .custom_formatter(|v, _| if v <= 0.0 { "Off".into() } else { format!("{v:.0}%") })
                    .text("Click stabilisation"))
                .on_hover_text("Holds the pointer still while you press, from this share of the \
                    pad's click force until a moment after you ease off, so pressing doesn't move \
                    it. A move further than a press would roll the thumb lets go at once, so a firm \
                    swipe or a drag still moves, and the pointer then catches up with your thumb. \
                    At a pad's Own click force, its force is learnt from your first clicks.")
                .changed()
            {
                changed.push(("tp_click_hold", hold / 100.0));
            }
        });
    });
    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
        for (key, v) in changed {
            n.params.insert(key.into(), serde_json::json!(v));
        }
    }
}

/// The trackpads' click feedback: one set across both pads, or with Per pad,
/// each pad's own under it (`automap::PAD_CLICK_PARAMS`).
fn pad_click_rows(ui: &mut egui::Ui, canvas: &mut Canvas, node_id: NodeId, lo: Layout) {
    let split = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("pad_click_split").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let mut per_pad = split;
    let per_pad_box = |ui: &mut egui::Ui, per_pad: &mut bool| {
        ui.checkbox(
            per_pad,
            egui::RichText::new("Per pad").size(crate::settings::ui_size(INSTRUCT_SIZE)),
        )
        .on_hover_text(
            "Give each trackpad its own click feedback. Each starts from the \
                shared settings, which come back when this is off.",
        );
    };
    if split {
        let spacing = ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = lo.scope_gap;
            for side in 0..2 {
                ui.vertical(|ui| {
                    ui.set_width(lo.cell_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        pad_click_controls(ui, canvas, node_id, Some(side), lo.cell_w);
                        if side == 1 {
                            per_pad_box(ui, &mut per_pad);
                        }
                    });
                });
            }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            pad_click_controls(ui, canvas, node_id, None, lo.right_w);
            per_pad_box(ui, &mut per_pad);
        });
    }
    if per_pad != split {
        if let Some(n) = canvas.snarl.get_node_mut(node_id) {
            n.params
                .insert("pad_click_split".into(), Value::Bool(per_pad));
        }
    }
}

/// One set of trackpad click feedback, inline, for a row that wraps at `width`:
/// the shared settings, or `side`'s own (0 left, 1 right), which start from the
/// shared.
fn pad_click_controls(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    side: Option<usize>,
    width: f32,
) {
    use automap::{PAD_CLICK_PARAMS, PAD_CLICK_SIDE_PARAMS};
    let keys = side.map_or(PAD_CLICK_PARAMS, |s| PAD_CLICK_SIDE_PARAMS[s]);
    let get = |canvas: &Canvas, k: usize| {
        canvas.snarl.get_node(node_id).and_then(|n| {
            n.params
                .get(keys[k])
                .or_else(|| n.params.get(PAD_CLICK_PARAMS[k]))
                .cloned()
        })
    };
    // The defaults are `feedback::apply_pad_click`'s.
    let flag =
        |k: usize, default: bool| get(canvas, k).and_then(|v| v.as_bool()).unwrap_or(default);
    let num = |k: usize, default: f32| {
        get(canvas, k)
            .and_then(|v| v.as_f64())
            .map_or(default, |v| v as f32)
    };
    let mut on = flag(0, automap::PAD_CLICK_ON_DEFAULT);
    let mut release = flag(1, automap::PAD_CLICK_RELEASE_DEFAULT);
    let mut strong = flag(2, false);
    let mut tone = flag(3, false);
    let mut gain = num(4, automap::PAD_CLICK_DB);
    let mut hz = num(5, automap::PAD_CLICK_HZ);
    let mut ms = num(6, automap::PAD_CLICK_MS);
    let mut soft = num(7, 0.0);
    let name = match side {
        None => "Click feedback",
        Some(0) => "L click feedback",
        Some(_) => "R click feedback",
    };
    let mut changed = ui
        .checkbox(
            &mut on,
            egui::RichText::new(name).size(crate::settings::ui_size(INSTRUCT_SIZE)),
        )
        .on_hover_text(
            "FlexInput plays a click on the trackpad as you press it. With Steam \
            running and using the pad, Steam may play its own as well.",
        )
        .changed();
    if on {
        changed |= ui
            .checkbox(
                &mut release,
                egui::RichText::new("Release").size(crate::settings::ui_size(INSTRUCT_SIZE)),
            )
            .on_hover_text("A softer click as you let go, too.")
            .changed();
        let shown = if tone {
            "Tone"
        } else if strong {
            "Strong click"
        } else {
            "Light click"
        };
        slot(ui, PAD_COMBO_W, |ui| {
            egui::ComboBox::from_id_salt((node_id, "pad_click_style", side))
                .width(PAD_COMBO_W - 8.0)
                .selected_text(
                    egui::RichText::new(shown).size(crate::settings::ui_size(INSTRUCT_SIZE)),
                )
                .show_ui(ui, |ui| {
                    for (name, s, t) in [
                        ("Light click", false, false),
                        ("Strong click", true, false),
                        ("Tone", false, true),
                    ] {
                        if ui
                            .selectable_label(tone == t && (t || strong == s), name)
                            .clicked()
                        {
                            (strong, tone) = (s, t);
                            changed = true;
                        }
                    }
                })
                .response
                .on_hover_text(
                    "Light and Strong are the pad's own built-in clicks. Tone plays the \
                    pitch, length and softness you set.",
                );
        });
        let w = pad_slot_w(ui, width);
        changed |= slot(ui, w, |ui| {
            ui.spacing_mut().slider_width = slot_slider_w(ui, w, "Strength", "-18.0 dB");
            ui.add(
                egui::Slider::new(&mut gain, -18.0..=12.0)
                    .step_by(1.0)
                    .suffix(" dB")
                    .text("Strength"),
            )
            .changed()
        });
        if tone {
            changed |= slot(ui, w, |ui| {
                ui.spacing_mut().slider_width = slot_slider_w(ui, w, "Pitch", "600 Hz");
                click_tone_slider(ui, &mut hz, "Pitch")
            });
            changed |= slot(ui, w, |ui| {
                ui.spacing_mut().slider_width = slot_slider_w(ui, w, "Length", "80 ms");
                click_length_slider(ui, &mut ms, "Length")
            });
            changed |= slot(ui, w, |ui| {
                ui.spacing_mut().slider_width = slot_slider_w(ui, w, "", "100% soft");
                click_soft_slider(ui, &mut soft)
            });
        }
    }
    if changed {
        if let Some(n) = canvas.snarl.get_node_mut(node_id) {
            let values = [
                Value::Bool(on),
                Value::Bool(release),
                Value::Bool(strong),
                Value::Bool(tone),
                serde_json::json!(gain),
                serde_json::json!(hz),
                serde_json::json!(ms),
                serde_json::json!(soft),
            ];
            for (key, v) in keys.into_iter().zip(values) {
                n.params.insert(key.into(), v);
            }
        }
    }
}

/// The pitches a click can take on a DualSense.
const CLICK_HZ_RANGE: std::ops::RangeInclusive<f32> = 60.0..=600.0;
/// And on a Steam Controller: its whole scale.
const STEAM_CLICK_HZ_RANGE: std::ops::RangeInclusive<f32> = automap::WIDE_HZ.0..=automap::WIDE_HZ.1;

/// A Steam Controller trackpad click's pitch. True when it changed.
pub(crate) fn click_tone_slider(ui: &mut egui::Ui, hz: &mut f32, name: &str) -> bool {
    ui.add(
        egui::Slider::new(hz, STEAM_CLICK_HZ_RANGE)
            .logarithmic(true)
            .step_by(1.0)
            .suffix(" Hz")
            .text(name),
    )
    .on_hover_text("The click's pitch. Lower feels like a thud, higher like a tick.")
    .changed()
}

/// How long a click can be, and on rumble motors, which need longer to be felt.
const CLICK_MS_RANGE: std::ops::RangeInclusive<f32> = 4.0..=80.0;
const RUMBLE_CLICK_MS_RANGE: std::ops::RangeInclusive<f32> = 10.0..=150.0;

/// A click's length. True when it changed.
pub(crate) fn click_length_slider(ui: &mut egui::Ui, ms: &mut f32, name: &str) -> bool {
    ui.add(
        egui::Slider::new(ms, CLICK_MS_RANGE)
            .logarithmic(true)
            .step_by(1.0)
            .suffix(" ms")
            .text(name),
    )
    .on_hover_text("The click's length: short feels crisp, long feels more like a pulse.")
    .changed()
}

/// How much of a click fades in and out. True when it changed.
pub(crate) fn click_soft_slider(ui: &mut egui::Ui, soft: &mut f32) -> bool {
    let mut pct = *soft * 100.0;
    let changed = ui
        .add(
            egui::Slider::new(&mut pct, 0.0..=100.0)
                .step_by(5.0)
                .suffix("% soft"),
        )
        .on_hover_text(
            "Sharp to soft. At 0 the click starts and stops dead; higher, more of it \
            fades in and out, until at 100% it swells and dies away.",
        )
        .changed();
    if changed {
        *soft = pct / 100.0;
    }
    changed
}

/// How long a baseline capture averages the pose, in seconds — long enough to
/// smooth a hand's tremor out of a held pose, short enough to feel instant.
const BASELINE_SECS: f32 = 0.4;

/// Baseline-pose capture, for devices reporting absolute orientation.
///
/// The published orientation is world-referenced (on a Joy-Con 2 its yaw is
/// magnetic north), which is almost never what a patch wants. The captured
/// pose is what the engine then reports rotation RELATIVE to: whatever the
/// device was doing at the click reads as identity — level, pointing straight
/// ahead — everywhere downstream (aim modules, the 3D viewer).
///
/// ⭐ This used to be a 60-second resting capture that also measured the gyro's
/// resting drift. The drift is now learned live by the decoder, and the Gyro
/// Calibration section above measures offset and noise floor, so the button is
/// back to the one thing only a person can supply: which way is forward.
fn orientation_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    gyro_drift: &GyroDriftSettings,
) {
    let done = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("orientation_baseline"))
        .and_then(|v| v.as_array())
        .is_some_and(|a| a.len() == 4);
    let busy = ui
        .ctx()
        .data(|d| d.get_temp::<OrientBaseline>(orient_baseline_id(node_id)))
        .is_some_and(|s| s.sampling);
    if !section_header(ui, node_id, "Orientation Baseline", done, busy) {
        return;
    }

    instruct_line(ui, &[
        (false, "Hold the Joy-Con "),
        (true,  "pointing straight forward"),
        (false, " (top end toward the screen, buttons up) — or clip both halves into the charging grip and lay it "),
        (true,  "flat on the table, buttons up, triggers pointing forward"),
        (false, " — then press the button. That pose becomes level and straight ahead."),
    ]);

    let live_q = read_vec4(live, dev_id, "orientation");

    let st = ui.ctx().data_mut(|d| {
        let st = d.get_temp_mut_or_insert_with::<OrientBaseline>(
            orient_baseline_id(node_id),
            OrientBaseline::default,
        );
        if st.sampling {
            if let Some(q) = live_q {
                // Align each sample's sign to the first before averaging: q and
                // -q are the SAME rotation, and a device that flips
                // representation mid-capture would otherwise average toward
                // zero and produce a garbage baseline.
                let dot = st.sum.iter().zip(q).map(|(a, b)| a * b).sum::<f32>();
                let sgn = if st.n > 0 && dot < 0.0 { -1.0 } else { 1.0 };
                for i in 0..4 {
                    st.sum[i] += q[i] * sgn;
                }
                st.n += 1;
            }
            if st.elapsed() >= BASELINE_SECS {
                st.sampling = false;
                st.finished = true;
            }
        }
        *st
    });

    if st.finished {
        let len = st.sum.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len > f32::EPSILON && st.n > 0 {
            let q: Vec<f64> = st.sum.iter().map(|v| (v / len) as f64).collect();
            if let Some(nd) = canvas.snarl.get_node_mut(node_id) {
                nd.params
                    .insert("orientation_baseline".into(), serde_json::json!(q));
            }
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(orient_baseline_id(node_id), OrientBaseline::default());
            d.insert_temp(cal_glow_id(node_id), Instant::now());
        });
    }

    ui.horizontal(|ui| {
        let progress = if st.sampling {
            st.elapsed() / BASELINE_SECS
        } else {
            0.0
        };
        let label = if st.sampling {
            "Capturing…"
        } else {
            "Set Current Orientation as Baseline"
        };
        let enabled = live_q.is_some();
        let resp = ui
            .add_enabled_ui(enabled, |ui| cal_button_with_progress(ui, label, progress))
            .inner;
        if resp.clicked() && !st.sampling {
            let next = OrientBaseline {
                sampling: true,
                started: Some(Instant::now()),
                ..Default::default()
            };
            ui.ctx()
                .data_mut(|d| d.insert_temp(orient_baseline_id(node_id), next));
        }
        if !enabled {
            ui.label(
                egui::RichText::new("no orientation signal from this device")
                    .size(crate::settings::ui_size(INSTRUCT_SIZE))
                    .color(ORANGE),
            );
        }
        if done && !st.sampling && ui.button("Clear").clicked() {
            if let Some(nd) = canvas.snarl.get_node_mut(node_id) {
                nd.params.remove("orientation_baseline");
                // A resting drift measured by the old 60-second capture goes
                // with it, so a pad calibrated that way can still be reset to
                // the decoder's own live estimate.
                nd.params.remove("gyro_field_drift");
            }
            if let Ok(mut map) = gyro_drift.write() {
                map.insert(dev_id.to_string(), None);
            }
        }
    });

    if st.sampling {
        ui.ctx().request_repaint();
    }
}

#[derive(Clone, Copy, Default)]
struct OrientBaseline {
    sampling: bool,
    started: Option<Instant>,
    finished: bool,
    /// Quaternion samples: count, and the sign-aligned sum.
    n: u32,
    sum: [f32; 4],
}

impl OrientBaseline {
    fn elapsed(&self) -> f32 {
        self.started
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0)
    }
}

fn orient_baseline_id(node: NodeId) -> egui::Id {
    egui::Id::new(("orient_baseline", node))
}

/// Read a Vec4 pin, or `None` when the device is not publishing it.
fn read_vec4(live: &LiveSignals, dev: &str, pin: &str) -> Option<[f32; 4]> {
    match live.get(&(dev.to_string(), pin.to_string())) {
        Some(flexinput_core::Signal::Vec4(v)) => Some([v.x, v.y, v.z, v.w]),
        _ => None,
    }
}

/// A section's heading, with a chevron that folds the section away; the caller
/// draws the section's body when this returns true. `busy` = something in it is
/// running, and it only advances while drawn, so it stays open until that's done.
fn section_header(ui: &mut egui::Ui, node_id: NodeId, title: &str, done: bool, busy: bool) -> bool {
    let id = egui::Id::new(("cal_section_open", node_id, title));
    let open = ui
        .ctx()
        .data_mut(|d| *d.get_persisted_mut_or_insert_with(id, || true));
    let row = ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
        ui.label(egui::RichText::new(title).heading());
        if done {
            ui.label(
                egui::RichText::new("✓")
                    .color(Color32::from_rgb(80, 200, 100))
                    .heading(),
            );
        }
        rect
    });
    let resp = ui.interact(row.response.rect, id.with("toggle"), Sense::click());
    let colour = if busy {
        crate::settings::tinted_gray(70)
    } else if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let (c, r) = (row.inner.center(), 4.0);
    let points = if open || busy {
        vec![
            c + egui::vec2(-r, -r * 0.5),
            c + egui::vec2(0.0, r * 0.5),
            c + egui::vec2(r, -r * 0.5),
        ]
    } else {
        vec![
            c + egui::vec2(-r * 0.5, -r),
            c + egui::vec2(r * 0.5, 0.0),
            c + egui::vec2(-r * 0.5, r),
        ]
    };
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(2.0_f32, colour)));
    if busy {
        ui.add_space(2.0);
        return true;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        ui.ctx().data_mut(|d| d.insert_persisted(id, !open));
    }
    ui.add_space(2.0);
    open
}

fn cal_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add_sized(
        [100.0, 30.0],
        egui::Button::new(egui::RichText::new(label).size(crate::settings::ui_size(15.0))),
    )
}

/// Like [`cal_button`] but with an orange progress fill animating left→right
/// on top of the button when `progress` ∈ (0.0, 1.0). Used during gyro
/// calibration so the user gets visual feedback without a separate
/// "Sampling… N/M" label causing layout jitter.
fn cal_button_with_progress(ui: &mut egui::Ui, label: &str, progress: f32) -> egui::Response {
    let resp = cal_button(ui, label);
    let p = progress.clamp(0.0, 1.0);
    if p > 0.0 {
        let rect = resp.rect;
        let fill_w = rect.width() * p;
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
        // Translucent orange so the underlying button glyphs stay visible
        // and the bar reads as a fill rather than a coverup.
        ui.painter().rect_filled(
            fill_rect,
            ui.style().visuals.widgets.active.corner_radius,
            ORANGE.gamma_multiply(0.35),
        );
    }
    resp
}

/// Generic variant — same progress overlay, but for any button (the
/// axis-alignment Roll/Pitch/Yaw rotate buttons aren't the standard cal
/// button). Renders the supplied button and overlays the bar.
fn add_button_with_progress(
    ui: &mut egui::Ui,
    button: egui::Button<'_>,
    progress: f32,
) -> egui::Response {
    let resp = ui.add(button);
    let p = progress.clamp(0.0, 1.0);
    if p > 0.0 {
        let rect = resp.rect;
        let fill_w = rect.width() * p;
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
        ui.painter().rect_filled(
            fill_rect,
            ui.style().visuals.widgets.active.corner_radius,
            ORANGE.gamma_multiply(0.35),
        );
    }
    resp
}

/// Orange trail chasing around a button's border — the "currently
/// calibrating" indicator. Head is brightest, tail fades out over ~30 % of
/// the perimeter; one lap ≈ 1.5 s.
fn button_border_trail(ui: &egui::Ui, rect: egui::Rect) {
    let t = ui.input(|i| i.time) as f32;
    let head = (t * 0.65).fract();
    let w = rect.width();
    let h = rect.height();
    let per = 2.0 * (w + h);
    // Walk the rect perimeter clockwise from the top-left corner, u ∈ 0..1.
    let point_at = |u: f32| -> Pos2 {
        let d = u.rem_euclid(1.0) * per;
        if d < w {
            egui::pos2(rect.left() + d, rect.top())
        } else if d < w + h {
            egui::pos2(rect.right(), rect.top() + (d - w))
        } else if d < 2.0 * w + h {
            egui::pos2(rect.right() - (d - w - h), rect.bottom())
        } else {
            egui::pos2(rect.left(), rect.bottom() - (d - 2.0 * w - h))
        }
    };
    const SEGS: usize = 26;
    const TRAIL: f32 = 0.30;
    let painter = ui.painter();
    for k in 0..SEGS {
        let f0 = k as f32 / SEGS as f32;
        let f1 = (k + 1) as f32 / SEGS as f32;
        let p0 = point_at(head - f0 * TRAIL);
        let p1 = point_at(head - f1 * TRAIL);
        // Segments are short enough that one spanning a corner just cuts it.
        painter.line_segment(
            [p0, p1],
            Stroke::new(2.0_f32, ORANGE.gamma_multiply(1.0 - f1)),
        );
    }
    ui.ctx().request_repaint();
}

/// Green border glow fading out over ~2 s after a calibration finishes.
fn button_done_glow(ui: &egui::Ui, rect: egui::Rect, done_at: Instant) {
    const DUR: f32 = 2.0;
    let el = done_at.elapsed().as_secs_f32();
    if el >= DUR {
        return;
    }
    let a = (1.0 - el / DUR).clamp(0.0, 1.0);
    let g = Color32::from_rgb(80, 200, 100);
    let painter = ui.painter();
    painter.rect_stroke(
        rect.expand(1.0),
        4.0,
        Stroke::new(2.0_f32, g.gamma_multiply(a)),
        egui::epaint::StrokeKind::Outside,
    );
    painter.rect_stroke(
        rect.expand(3.5),
        6.0,
        Stroke::new(3.0_f32, g.gamma_multiply(a * 0.35)),
        egui::epaint::StrokeKind::Outside,
    );
    ui.ctx().request_repaint();
}

/// One paragraph of instruction text at the larger calibration-window size.
/// `segments` is an alternating sequence of (orange, normal) chunks rendered
/// inline. Pass `(true, "...")` for words you want highlighted, `(false, "...")`
/// for the rest.
fn instruct_line(ui: &mut egui::Ui, segments: &[(bool, &str)]) {
    let mut text = egui::text::LayoutJob::default();
    let weak = ui.style().visuals.weak_text_color();
    for (orange, chunk) in segments {
        let color = if *orange { ORANGE } else { weak };
        text.append(
            chunk,
            0.0,
            egui::TextFormat {
                font_id: crate::settings::ui_font(INSTRUCT_SIZE),
                color,
                ..Default::default()
            },
        );
    }
    ui.label(text);
}

/// Same as instruct_line, but with a hanging-indent step number rendered at
/// the start. Used for the numbered "1. Click Start." style lists.
fn instruct_step(ui: &mut egui::Ui, num: u32, segments: &[(bool, &str)]) {
    let mut joined: Vec<(bool, String)> = Vec::with_capacity(segments.len() + 1);
    joined.push((true, format!("{}. ", num)));
    for (o, s) in segments {
        joined.push((*o, (*s).to_string()));
    }
    let refs: Vec<(bool, &str)> = joined.iter().map(|(o, s)| (*o, s.as_str())).collect();
    instruct_line(ui, &refs);
}

/// The profile rename editor's state, for one window: which capture is
/// being relabelled, the name in the box, and whether to grab focus.
#[derive(Clone, Default)]
struct WarmupRename {
    key: Option<String>,
    text: String,
    fresh: bool,
}

fn warmup_rename_id(node: NodeId) -> egui::Id {
    egui::Id::new(("warmup_rename", node))
}

/// Gyro warm-up: the pad model's cold→warm bias drift, learned from a cold
/// start and applied at runtime (`warmup_overlay`, `flexinput_core::warmup`).
/// The capture belongs to the pad's model, saved in the app data beside the
/// calibration defaults — every pad of the model gets the same live
/// cold→warm compensation, patch-free. A `.fxcal` save/load and the
/// default's reset touch only the node's settings; they never reach the
/// captures, their names, or which profile a pad is pinned to.
///
/// Which capture a device runs on is its profile: its model's capture by
/// default, overridable from the dropdown when FlexInput can't tell the pad
/// apart (two identical DualSenses, the same pad wired and wireless). The
/// dropdown's names are the user's, editable here; a capture starts out
/// named after the pad it was learned from.
fn warmup_section(
    ui: &mut egui::Ui,
    canvas: &Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
) {
    let dev_type = canvas
        .snarl
        .get_node(node_id)
        .map(|n| device_type(dev_id, &n.params))
        .unwrap_or_else(|| device_type_for(dev_id, crate::model::is_steam_controller(dev_id)));
    let eff = crate::warmup_overlay::effective_capture(dev_id, &dev_type);
    let learning = crate::warmup_overlay::learning(ui.ctx());
    let matching = crate::warmup_overlay::matching(ui.ctx()).as_deref() == Some(dev_id);
    let learned = eff.is_some();

    ui.horizontal_wrapped(|ui| {
        if learning {
            if let Some((phase, n, secs)) = crate::warmup_overlay::learn_status(ui.ctx()) {
                let label = match phase {
                    crate::warmup_overlay::Phase::ColdSoak => {
                        format!("cold soak · {}", crate::warmup_overlay::fmt_secs(secs))
                    }
                    crate::warmup_overlay::Phase::PickUp => format!(
                        "in hand · {n} put-downs · {}",
                        crate::warmup_overlay::fmt_secs(secs)
                    ),
                    crate::warmup_overlay::Phase::PutDown => format!("lay it down · {n} put-downs"),
                };
                ui.label(
                    egui::RichText::new(label).size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)),
                );
            }
            if cal_button(ui, "stop").clicked() {
                crate::warmup_overlay::cancel_learn(ui.ctx());
            }
        } else if matching {
            // The connect-time measurement runs over the game for this pad;
            // skip it when there's no flat table handy (the pad keeps its
            // static calibration until the next connect). A Steam Controller
            // starts in its waiting stage: its device nodes are being cycled
            // to close what Steam already had open, so it is not on the desk
            // to measure yet.
            let line = if crate::warmup_overlay::match_waiting(ui.ctx()) {
                "taking exclusive control of it · gyro paused"
            } else {
                "measuring its neutral state · gyro paused"
            };
            ui.label(
                egui::RichText::new(line).size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)),
            );
            if cal_button(ui, "skip").clicked() {
                crate::warmup_overlay::cancel_match(ui.ctx());
            }
        } else {
            let eff_key = eff
                .as_ref()
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| dev_type.clone());
            let pad_name = canvas
                .snarl
                .get_node(node_id)
                .map(|n| n.display_name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| dev_id.to_string());
            let btn = egui::Button::new(
                egui::RichText::new(if learned {
                    "warm-up re-learn"
                } else {
                    "warm-up learn"
                })
                .size(crate::settings::ui_size(15.0)),
            );
            let learn_hover = if learned {
                "Relearn this pad's warm-up drift into the profile it is using now,\n\
                 replacing that capture. The pad soaks two minutes cold, then you\n\
                 play with the overlay asking for 5 s on a table every minute,\n\
                 until three put-downs agree."
            } else {
                "Learn this pad model's warm-up drift. Start from a cold controller: it\n\
                 soaks two minutes on the table, then you play with it. Every minute the\n\
                 overlay asks for 5 s flat on a table, and when three put-downs agree the\n\
                 capture is saved for the model — from then on the gyro is tracked live\n\
                 between its cold and warm offsets, drift-free from the first minute."
            };
            if ui
                .add_sized([150.0, 30.0], btn)
                .on_hover_text(learn_hover)
                .clicked()
            {
                crate::warmup_overlay::request_learn(
                    ui.ctx(),
                    live,
                    dev_id,
                    &dev_type,
                    eff_key.clone(),
                    pad_name.clone(),
                );
            }
            if learned {
                // A deliberately SEPARATE capture for this exact connection:
                // the same pad on its cable reading a hair off its dongle, the
                // second of two identical pads. Its own key, pinned to this
                // pad; the existing profile untouched.
                let np = egui::Button::new(
                    egui::RichText::new("new profile").size(crate::settings::ui_size(15.0)),
                );
                if ui
                    .add_sized([96.0, 30.0], np)
                    .on_hover_text(
                        "Learn a separate warm-up capture for this device, under a\n\
                                    new name, and pin this pad to it — for when the same pad\n\
                                    over its cable reads slightly differently than over the\n\
                                    dongle it was learned on, or two identical pads each need\n\
                                    their own. The profile it uses now stays as it is.",
                    )
                    .clicked()
                {
                    let key = crate::warmup_overlay::next_key(&dev_type);
                    crate::warmup_overlay::request_learn(
                        ui.ctx(),
                        live,
                        dev_id,
                        &dev_type,
                        key,
                        pad_name,
                    );
                }
            }
        }
    });

    // The profile dropdown and its rename/clear marks form their own row —
    // a SIBLING of the buttons' row, not nested inside it: a horizontal
    // nested in a horizontal is laid out inline at the parent's cursor,
    // which is what kept pulling the dropdown up onto the buttons' line.
    if !learning && !matching {
        let list = crate::warmup_overlay::capture_list();
        if !list.is_empty() {
            ui.horizontal_wrapped(|ui| {
                // Which saved capture this pad runs on. The list is every capture
                // by its (editable) name: two pads of one model, or a pad at home
                // and its twin elsewhere, pick apart by name.
                //
                // Sized to line the row up with the buttons above: the combo
                // takes the width the two marks and the gaps leave over from
                // `warm-up learn` + `new profile`, and the marks are the same
                // 30 px as those buttons. egui lays the combo out from its
                // selected text, so the height is the text's line height plus
                // the button padding, and a name too long for the box is
                // truncated by hand (the combo's own truncation measures
                // against the row, not the box).
                let sp = ui.spacing().item_spacing.x;
                let pad = ui.spacing().button_padding;
                let h = 30.0f32;
                let dw = 150.0 + 96.0 + sp - 2.0 * sp - 2.0 * h;
                let text_w = dw - 2.0 * pad.x - ui.spacing().icon_width - ui.spacing().icon_spacing;
                let fid = egui::FontId::proportional(crate::settings::ui_size(15.0));
                let fit = |ui: &egui::Ui, s: &str| -> String {
                    let color = ui.visuals().text_color();
                    let fits = |t: &str| {
                        ui.fonts_mut(|f| {
                            f.layout_no_wrap(t.to_owned(), fid.clone(), color).size().x
                        }) <= text_w
                    };
                    if fits(s) {
                        return s.to_owned();
                    }
                    let mut t = s.to_owned();
                    while t.chars().count() > 1 && !fits(&format!("{t}…")) {
                        t.pop();
                    }
                    t.push('…');
                    t
                };
                let cur = eff.as_ref().map(|(k, _)| k.clone());
                let chosen = eff
                    .as_ref()
                    .map(|(_, c)| crate::warmup_overlay::capture_label(c))
                    .unwrap_or_else(|| "no profile".into());
                let shown = fit(ui, &chosen);
                // The galley is laid out by hand so the glyphs sit centred
                // in the 30 px: the combo inflates its button from the text's
                // line height, and RichText in this egui has no valign — a
                // WidgetText built from a finished galley bypasses the
                // combo's own layout and keeps the centring.
                let lh = (h - 2.0 * pad.y).max(1.0);
                let mut job = egui::epaint::text::LayoutJob::simple(
                    shown,
                    fid.clone(),
                    egui::Color32::WHITE,
                    f32::INFINITY,
                );
                // `first_row_min_height`, NOT `TextFormat::line_height`: the
                // override rewrites each glyph's own height, and valign
                // centers by the difference between row and glyph height —
                // equal values would land the text on the row's top side.
                job.first_row_min_height = lh;
                for s in &mut job.sections {
                    s.format.valign = egui::Align::Center;
                }
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                egui::ComboBox::from_id_salt(("warmup_profile", node_id))
                    .width(dw)
                    .selected_text(egui::WidgetText::from(galley))
                    .show_ui(ui, |ui| {
                        for (key, cap) in &list {
                            let name = crate::warmup_overlay::capture_label(cap);
                            if ui
                                .selectable_label(cur.as_deref() == Some(key.as_str()), name)
                                .on_hover_text(
                                    "Run this pad on this saved warm-up capture.\n\
                                     FlexInput can't tell identical pads apart; this\n\
                                     says which one this is, for this connection.",
                                )
                                .clicked()
                            {
                                let _ = crate::warmup_overlay::set_pick(dev_id, key);
                            }
                        }
                    });
                if learned {
                    let key = eff.as_ref().map(|(k, _)| k.clone()).unwrap_or_default();
                    let name = eff
                        .as_ref()
                        .map(|(_, c)| crate::warmup_overlay::capture_label(c))
                        .unwrap_or_default();
                    let mark = |ui: &mut egui::Ui,
                                glyph: crate::canvas::viewer::glyphs::Glyph,
                                hover: &str|
                     -> bool {
                        let resp = ui.add(egui::Button::new("").min_size(egui::vec2(h, h)));
                        let resp = resp.on_hover_text(hover);
                        crate::canvas::viewer::glyphs::paint(
                            ui.painter(),
                            resp.rect,
                            glyph,
                            ui.style().interact(&resp).text_color(),
                        );
                        resp.clicked()
                    };
                    if mark(
                        ui,
                        crate::canvas::viewer::glyphs::Glyph::Rename,
                        "Relabel this saved capture in the profile list.",
                    ) {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                warmup_rename_id(node_id),
                                WarmupRename {
                                    key: Some(key.clone()),
                                    text: name.clone(),
                                    fresh: true,
                                },
                            )
                        });
                    }
                    if mark(
                        ui,
                        crate::canvas::viewer::glyphs::Glyph::Delete,
                        "Delete this saved warm-up capture (and any pad pinned to it).",
                    ) {
                        let _ = crate::warmup_overlay::remove_capture(&key);
                    }
                }
            });
        }
    }

    // The rename editor, under the row while it's open.
    let mut st = ui
        .ctx()
        .data(|d| d.get_temp::<WarmupRename>(warmup_rename_id(node_id)))
        .unwrap_or_default();
    if let Some(key) = st.key.clone() {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("name").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)),
            );
            let mut text = st.text.clone();
            let te = egui::TextEdit::singleline(&mut text)
                .desired_width(150.0)
                .hint_text("profile name");
            let resp = ui.add(te);
            if st.fresh {
                resp.request_focus();
            }
            st.text = text;
            st.fresh = false;
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if esc {
                st = WarmupRename::default();
            } else if enter {
                let name = st.text.trim().to_owned();
                if !name.is_empty() {
                    let _ = crate::warmup_overlay::rename_capture(&key, &name);
                }
                st = WarmupRename::default();
            }
            ui.label(
                egui::RichText::new("enter · esc")
                    .weak()
                    .size(crate::settings::ui_size(INSTRUCT_SIZE - 2.0)),
            );
            let _ = resp;
        });
        ui.ctx()
            .data_mut(|d| d.insert_temp(warmup_rename_id(node_id), st));
    }
    ui.add_space(4.0);

    if crate::warmup_overlay::learning(ui.ctx()) {
        instruct_line(
            ui,
            &[(
                false,
                "The prompt runs over the game; stop ends it from here.",
            )],
        );
    } else if let Some((_, c)) = eff {
        let span = c
            .temp_span()
            .map(|(a, b)| format!(" · {:.0}→{:.0} °C", a, b));
        instruct_line(
            ui,
            &[(
                false,
                &format!(
                    "learned {:.1} °/s over {}{}",
                    c.drift_dps(),
                    crate::warmup_overlay::fmt_secs(c.time_to_warm_secs),
                    span.unwrap_or_default(),
                ),
            )],
        );
        if let Some(st) = flexinput_engine::eval::warmup_state(dev_id) {
            instruct_line(ui, &[(true, &format!("now {:.0}% warm", st * 100.0))]);
        } else {
            let cn = crate::warmup_overlay::connect_neutral(ui.ctx());
            if cn.enabled {
                instruct_line(
                    ui,
                    &[(
                        false,
                        &format!(
                            "applied at connect: lay it down within {:.0} s when it joins · 3 s measured",
                            cn.secs,
                        ),
                    )],
                );
            } else {
                instruct_line(
                    ui,
                    &[(
                        false,
                        "connect-time measure is off · Settings ▸ Controllers",
                    )],
                );
            }
        }
    } else {
        instruct_line(
            ui,
            &[(
                false,
                "not learned · run \u{201c}warm-up learn\u{201d} after a cold start",
            )],
        );
    }
}

// ── Gyro section ─────────────────────────────────────────────────────────────

fn gyro_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    lo: Layout,
    scope_taps: &flexinput_engine::ScopeTaps,
    spike_settings: &SpikeSettings,
    click_gates: &ClickGateSettings,
) {
    let done = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("gyro_calibrated").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    let _ = done; // header check intentionally suppressed per new design
    let busy = window_busy(ui, node_id, |s| {
        s.gyro.sampling || s.orient.sampling_axis.is_some() || s.spikes.busy()
    });
    if !section_header(ui, node_id, "Gyro Calibration", false, busy) {
        return;
    }

    // Raw samples this frame.
    let raw_gx = read_float(live, dev_id, "gyro_x");
    let raw_gy = read_float(live, dev_id, "gyro_y");
    let raw_gz = read_float(live, dev_id, "gyro_z");
    let raw_ax = read_float(live, dev_id, "accel_x");
    let raw_ay = read_float(live, dev_id, "accel_y");

    // Current calibration applied at display time (same math as engine).
    // With a live warm-up model, the engine REPLACES the node's static
    // gyro offset with the model's cold→warm lerp — so the scope shows
    // raw minus THAT. Showing raw-minus-static here is what let a pad
    // with an off profile look aligned in the window while its output
    // drifted in the patch.
    let g_off = flexinput_engine::eval::warmup_offset(dev_id)
        .unwrap_or_else(|| read_param_arr::<3>(canvas, node_id, "gyro_offset", [0.0; 3]));
    let a_off = read_param_arr::<3>(canvas, node_id, "accel_offset", [0.0; 3]);
    let disp = [
        raw_gx - g_off[0],
        raw_gy - g_off[1],
        raw_gz - g_off[2],
        raw_ax - a_off[0],
        raw_ay - a_off[1],
    ];

    // Step the running mean over RAW values; outliers reject 3σ from current mean.
    // While sampling, we push fresh offsets to the node every frame so the
    // displayed scope visibly converges on 0 — all but az, which carries
    // gravity and is never written.
    let (sampling_now, n_now, gyro_done_at) = ui.ctx().data_mut(|d| {
        let st =
            d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
        st.gyro.scope.push(disp);
        let raw = [raw_gx, raw_gy, raw_gz, raw_ax, raw_ay];
        if st.gyro.sampling {
            st.gyro.n += 1;
            for i in 0..5 {
                let x = raw[i] as f64;
                let k = st.gyro.na[i];
                let mean = st.gyro.mean[i];
                let m2 = st.gyro.m2[i];
                let var = if k > 16 { m2 / k as f64 } else { 0.0 };
                let sd = var.sqrt() as f32;
                if k > 32 && sd > 1e-6 && (raw[i] - mean as f32).abs() > 3.0 * sd {
                    continue; // outlier
                }
                let k = k + 1;
                st.gyro.na[i] = k;
                let delta = x - mean;
                let new_mean = mean + delta / k as f64;
                st.gyro.mean[i] = new_mean;
                st.gyro.m2[i] = m2 + delta * (x - new_mean);
            }
            // ⛔ No snapping to zero. A mean over hundreds of noisy samples
            // resolves a bias far finer than one sensor step (~3e-5), and the
            // old "within two steps of zero is zero" rule threw away exactly
            // the bias that shows as a DC offset on a zoomed-in scope.
            let mut writeback = [0.0_f32; 3];
            for i in 0..3 {
                writeback[i] = st.gyro.mean[i] as f32;
            }
            let mut a_write = [0.0_f32; 3];
            for i in 0..2 {
                // ax, ay
                a_write[i] = st.gyro.mean[3 + i] as f32;
            }
            // az carries gravity; it is never written.
            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                n.params
                    .insert("gyro_offset".into(), serde_json::json!(writeback));
                // Skip accelerometer writes if the user toggled that off.
                let skip_accel = skip_accel_cal(&n.params);
                if !skip_accel {
                    n.params
                        .insert("accel_offset".into(), serde_json::json!(a_write));
                }
                // Noise floors from the running Welford variance — written
                // every frame once the estimate is meaningful, so the
                // scope's deadzone brackets visibly converge into place
                // while sampling runs. Gyro floor = RMS magnitude of the
                // 3-axis noise (the engine gates on |g|); accel floor
                // scales the 2 sampled axes up to a 3-axis distance.
                if st.gyro.na.iter().all(|k| *k > 16) {
                    let var = |i: usize| st.gyro.m2[i] / st.gyro.na[i] as f64;
                    let g_floor = (var(0) + var(1) + var(2)).sqrt() as f32;
                    let a_floor = ((var(3) + var(4)) * 1.5).sqrt() as f32;
                    n.params
                        .insert("gyro_noise_floor".into(), serde_json::json!(g_floor));
                    n.params
                        .insert("accel_noise_floor".into(), serde_json::json!(a_floor));
                }
            }
            if st.gyro.n >= GYRO_SAMPLE_FRAMES {
                st.gyro.sampling = false;
                st.gyro.done_at = Some(Instant::now());
                let measured = [
                    st.gyro.mean[0] as f32,
                    st.gyro.mean[1] as f32,
                    st.gyro.mean[2] as f32,
                ];
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("gyro_calibrated".into(), Value::Bool(true));
                }
                // A live warm-up model REPLACES the static offset this
                // sampling wrote, so writing the calibration alone cannot
                // align a pad whose profile sits off its true level. Steer
                // the model: its shape keeps driving the drift, at the
                // level just measured.
                crate::warmup_overlay::steer_live_model(dev_id, measured);
            }
        }
        (st.gyro.sampling, st.gyro.n, st.gyro.done_at)
    });

    // Push the maximum repaint rate during sampling so the scope captures as
    // many of the I/O thread's polling-rate samples as the UI can deliver.
    if sampling_now {
        ui.ctx().request_repaint();
    }

    // Hoist the skip-accel flag so both the inner UI and gyro_scope can see it.
    let skip_accel_initial = canvas
        .snarl
        .get_node(node_id)
        .is_none_or(|n| skip_accel_cal(&n.params));

    // Read axis-alignment state once — used by both the Axis alignment
    // button row in the left column and the sample-collection block at
    // the end of this function.
    let (or_sampling_axis, or_n, or_captured) = ui.ctx().data(|d| {
        d.get_temp::<WindowState>(state_id(node_id))
            .map(|s| {
                (
                    s.orient.sampling_axis,
                    s.orient.sampling_n,
                    s.orient.captured,
                )
            })
            .unwrap_or((None, 0, [false; 3]))
    });
    let axis_names = ["Roll", "Pitch", "Yaw"];
    let axis_hints = [
        "Roll: tilt side-to-side, around this axis alone.",
        "Pitch: rock front-to-back, around this axis alone.",
        "Yaw: rotate like a wheel, around this axis alone.",
    ];

    ui.horizontal(|ui| {
        // ── LEFT COLUMN ────────────────────────────────────────────────
        ui.vertical(|ui| {
            ui.set_width(lo.left_w);

            // Instructions paragraph.
            instruct_line(ui, &[(false, "Before beginning calibration")]);
            instruct_line(ui, &[(true, "put your gamepad flat on level surface.")]);
            ui.add_space(6.0);

            // start / reset / ✓ skip accelerometer — one line, wrapping when
            // the column is narrow. The start button gains an orange progress
            // overlay during sampling so there's no separate "Sampling… N/M"
            // label shifting the layout below.
            ui.horizontal_wrapped(|ui| {
                let gyro_progress = if sampling_now {
                    (n_now as f32 / GYRO_SAMPLE_FRAMES as f32).clamp(0.0, 1.0)
                } else { 0.0 };
                let start_resp = cal_button_with_progress(
                    ui,
                    if sampling_now { "stop" } else { "start" },
                    gyro_progress,
                );
                if sampling_now {
                    button_border_trail(ui, start_resp.rect);
                } else if let Some(done) = gyro_done_at {
                    button_done_glow(ui, start_resp.rect, done);
                }
                if start_resp.clicked() {
                    ui.ctx().data_mut(|d| {
                        let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                        if sampling_now {
                            st.gyro.sampling = false;
                            st.spikes.cancel(dev_id);
                            // A stopped-early sampling steers the live model
                            // too, once its mean is meaningful (same bar as
                            // the noise-floor writes).
                            if st.gyro.na.iter().take(3).all(|k| *k > 16) {
                                let measured = [
                                    st.gyro.mean[0] as f32,
                                    st.gyro.mean[1] as f32,
                                    st.gyro.mean[2] as f32,
                                ];
                                crate::warmup_overlay::steer_live_model(dev_id, measured);
                            }
                        } else {
                            st.gyro = GyroSession { sampling: true, ..Default::default() };
                            // The pad lies still for this anyway: check it for
                            // spikes while it does.
                            st.spikes.cancel(dev_id);
                            st.spikes = SpikeRun::start(dev_id);
                            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                                n.params.insert("gyro_offset".into(), serde_json::json!([0.0_f32, 0.0, 0.0]));
                                n.params.insert("accel_offset".into(), serde_json::json!([0.0_f32, 0.0, 0.0]));
                                n.params.insert("gyro_calibrated".into(), Value::Bool(false));
                            }
                        }
                    });
                }
                if cal_button(ui, "reset").clicked() {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("gyro_offset".into(), serde_json::json!([0.0_f32, 0.0, 0.0]));
                        n.params.insert("accel_offset".into(), serde_json::json!([0.0_f32, 0.0, 0.0]));
                        n.params.insert("gyro_calibrated".into(), Value::Bool(false));
                    }
                }
                let mut skip_accel = skip_accel_initial;
                if ui.checkbox(&mut skip_accel,
                    egui::RichText::new("skip accelerometer").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)))
                    .changed()
                {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("skip_accel_cal".into(), Value::Bool(skip_accel));
                        if skip_accel {
                            n.params.insert("accel_offset".into(), serde_json::json!([0.0_f32, 0.0, 0.0]));
                        }
                    }
                }
            });

            // Hands-free auto-calibration: a watcher on the app frame (runs
            // with this window closed too) recalibrates whenever the pad has
            // been lying flat and motionless for a couple of seconds.
            // Retired — the warm-up capture supersedes it (see
            // [`AUTO_CAL_ENABLED`]); the option is hidden and inert, the
            // watcher and the saved param kept in case it comes back.
            if AUTO_CAL_ENABLED {
                let mut auto_on = canvas.snarl.get_node(node_id)
                    .and_then(|n| n.params.get("gyro_auto_cal").and_then(|v| v.as_bool()))
                    .unwrap_or(false);
                if ui.checkbox(&mut auto_on,
                    egui::RichText::new("auto-calibrate when still").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)))
                    .on_hover_text("Recalibrates hands-free after the controller has been lying\n\
                                    flat on a level surface, fully motionless, for 5 seconds —\n\
                                    even while this window is closed. Any movement during the\n\
                                    wait restarts it; the write is atomic (never half-done).\n\
                                    Re-arms once the controller is picked up again.")
                    .changed()
                {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("gyro_auto_cal".into(), Value::Bool(auto_on));
                    }
                }
            }

            ui.add_space(8.0);

            // Gyro warm-up: the model's cold→warm drift, learned from a cold
            // start and applied live per pad model (`warmup_overlay`).
            warmup_section(ui, canvas, node_id, dev_id, live);

            ui.add_space(8.0);

            click_jolt_row(ui, canvas, node_id, dev_id, live, click_gates);

            ui.add_space(8.0);

            // Axis alignment: rarely needed, so folded away. The fold says when
            // an alignment is in effect, since nothing else would.
            let aligned = canvas.snarl.get_node(node_id)
                .is_some_and(|n| n.params.contains_key("gyro_orient_matrix"));
            egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(), egui::Id::new(("cal_axis_align", node_id)), false,
            )
            .show_header(ui, |ui| {
                ui.label(egui::RichText::new("Axis alignment").size(crate::settings::ui_size(INSTRUCT_SIZE)).strong());
                if aligned {
                    ui.label(egui::RichText::new("applied").size(crate::settings::ui_size(INSTRUCT_SIZE - 2.0)).weak());
                }
            })
            .body(|ui| {
                // Roll / Pitch / Yaw axis-capture buttons. The active button
                // gets an orange progress overlay; the "N/M" sampling text is
                // dropped because the fill IS the progress indicator (and
                // avoids button-label width jitter). Wraps when narrow.
                ui.horizontal_wrapped(|ui| {
                    for ai in 0..3 {
                        let active = or_sampling_axis == Some(ai);
                        let label = if or_captured[ai] {
                            format!("{} ✓", axis_names[ai])
                        } else {
                            axis_names[ai].to_string()
                        };
                        let btn = egui::Button::new(egui::RichText::new(label).size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)));
                        let progress = if active {
                            (or_n as f32 / ORIENT_SAMPLE_FRAMES as f32).clamp(0.0, 1.0)
                        } else { 0.0 };
                        let enabled = or_sampling_axis.is_none() || active;
                        let resp = if enabled {
                            add_button_with_progress(ui, btn, progress)
                        } else {
                            ui.add_enabled(false, btn)
                        };
                        if resp.on_hover_text(axis_hints[ai]).clicked() {
                            ui.ctx().data_mut(|d| {
                                let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                                if active {
                                    st.orient.sampling_axis = None;
                                    st.orient.sampling_n = 0;
                                } else {
                                    st.orient.sampling_axis = Some(ai);
                                    st.orient.sampling_n = 0;
                                    st.orient.samples[ai].clear();
                                    st.orient.captured[ai] = false;
                                }
                            });
                        }
                    }
                });

                // Solve / reset.
                ui.horizontal_wrapped(|ui| {
                    let all = or_captured.iter().all(|c| *c);
                    if ui.add_enabled(all && or_sampling_axis.is_none(),
                        egui::Button::new(egui::RichText::new("solve").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)))).clicked()
                    {
                        let (samples, accel_mean) = ui.ctx().data(|d| {
                            let st = d.get_temp::<WindowState>(state_id(node_id));
                            let samples = st.as_ref().map(|s| s.orient.samples.clone()).unwrap_or_default();
                            let accel_mean = st.as_ref().and_then(|s| {
                                let mut sum = [0.0_f64; 3];
                                let mut n   = 0_u64;
                                for ai in 0..3 {
                                    if !s.orient.captured[ai] || s.orient.accel_n[ai] == 0 { continue; }
                                    let inv = 1.0 / s.orient.accel_n[ai] as f64;
                                    sum[0] += s.orient.accel_sum[ai][0] * inv;
                                    sum[1] += s.orient.accel_sum[ai][1] * inv;
                                    sum[2] += s.orient.accel_sum[ai][2] * inv;
                                    n += 1;
                                }
                                if n == 0 { return None; }
                                let k = 1.0 / n as f64;
                                Some([(sum[0] * k) as f32, (sum[1] * k) as f32, (sum[2] * k) as f32])
                            });
                            (samples, accel_mean)
                        });
                        if let Some(m) = solve_orient_matrix(&samples, accel_mean) {
                            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                                n.params.insert("gyro_orient_matrix".into(), serde_json::json!(m.to_vec()));
                            }
                        }
                    }
                    if ui.button(egui::RichText::new("reset").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0))).clicked() {
                        if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                            n.params.remove("gyro_orient_matrix");
                        }
                        ui.ctx().data_mut(|d| {
                            let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                            st.orient = OrientSession::default();
                        });
                    }
                });

                ui.add_space(4.0);
                ui.label(egui::RichText::new(
                    "if normal calibration method doesn't help\n\
                     or you have some IMU misalignment:\n\
                     do pure single-axis rotation per button, then solve")
                    .size(INSTRUCT_SIZE - 2.0)
                    .color(crate::settings::tinted_gray(140)));
            });
        });

        // ── RIGHT COLUMN ───────────────────────────────────────────────
        ui.vertical(|ui| {
            ui.set_width(lo.right_w);

            // Oscilloscope.
            gyro_scope(ui, node_id, dev_id, lo, skip_accel_initial, canvas, scope_taps);

            // The spike check running beside a calibration: advance it, and
            // apply what it recommends before the row below reads the node.
            let (spike_tick, spike_line, spike_busy) = ui.ctx().data_mut(|d| {
                let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                let tick = st.spikes.tick(dev_id);
                (tick, st.spikes.line(), st.spikes.busy())
            });
            if let (Some(cal), Some(n)) = (spike_tick.gyro, canvas.snarl.get_node_mut(node_id)) {
                n.params.insert("gyro_offset".into(), serde_json::json!(cal.offset));
                n.params.insert("gyro_noise_floor".into(), serde_json::json!(cal.floor));
                n.params.insert("gyro_calibrated".into(), Value::Bool(true));
            }
            if let Some((w, sens)) = spike_tick.setting {
                let prev = canvas.snarl.get_node_mut(node_id).map(|n| {
                    let prev = spike_params(&n.params);
                    n.params.insert("spike_suppress".into(), Value::Bool(true));
                    n.params.insert("spike_sensitivity".into(), serde_json::json!(sens));
                    n.params.insert("spike_window".into(), Value::Number(w.into()));
                    prev
                });
                ui.ctx().data_mut(|d| {
                    let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                    if let SpikeRun::Done { prev: p, .. } = &mut st.spikes {
                        *p = prev;
                    }
                });
            }
            if spike_busy {
                ui.ctx().request_repaint();
            }

            // Outlier spike-filter row — directly beneath the scope so
            // dragging sensitivity gives instant visual feedback on the
            // trace above.
            let (mut enabled, mut sens, mut window) = canvas.snarl.get_node(node_id)
                .map(|n| spike_params(&n.params))
                .unwrap_or((false, 50.0, 3));
            let mut filter_changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(egui::RichText::new("Outlier spike filter")
                    .size(crate::settings::ui_size(INSTRUCT_SIZE)).strong());
                if ui.checkbox(&mut enabled, "")
                    .on_hover_text("Suppress outlier spikes as reports arrive from the pad —\n\
                                    samples that jump off the local trajectory and snap straight\n\
                                    back. Delays the gyro by at least one report. Spikes that get\n\
                                    through still show on the scope above, so tune against it\n\
                                    until the trace is clean.")
                    .changed() { filter_changed = true; }
                ui.add_enabled_ui(enabled, |ui| {
                    ui.label(egui::RichText::new("sensitivity").weak());
                    if ui.add(egui::Slider::new(&mut sens, 0.0..=100.0)
                        .suffix(" %").show_value(true))
                        .on_hover_text("How far off a sample must sit to count as a spike, as a\n\
                                        multiple of THIS device's own measured noise — so one\n\
                                        setting means the same thing on a quiet pad and a noisy\n\
                                        one.\n\
                                        \n\
                                        0 % = permissive (~24× noise; only gross excursions).\n\
                                        100 % = aggressive (~3× noise; just clear of noise peaks).\n\
                                        \n\
                                        This does NOT turn the filter off — use the checkbox.")
                        .changed() { filter_changed = true; }
                });
            });
            // Window width. Sets how long a burst the filter can repair, and
            // costs latency in direct proportion — which is exactly why it is
            // a control and not a constant.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(4.0);
                ui.add_enabled_ui(enabled, |ui| {
                    ui.label(egui::RichText::new("window").size(crate::settings::ui_size(INSTRUCT_SIZE)).weak());
                    for (w, label, hint) in [
                        (3_u8, "3", "Spikes one report long. Lowest latency: the 1 report the\n\
                                     filter always costs — 1 ms at 1000 Hz, 4 ms at 250 Hz,\n\
                                     5-15 ms on a Joy-Con 2."),
                        (5_u8, "5", "Bursts up to 2 reports long. One extra report of delay."),
                        (7_u8, "7", "Bursts up to 3 reports long. Two extra reports of delay."),
                    ] {
                        if ui.selectable_label(window == w, label)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            window = w;
                            filter_changed = true;
                        }
                    }
                    ui.label(egui::RichText::new(match window {
                        3 => "isolated spikes · lowest latency",
                        5 => "bursts to 2 · +1 report",
                        _ => "bursts to 3 · +2 reports",
                    }).size(INSTRUCT_SIZE - 2.0).weak());
                });
            });
            if filter_changed {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("spike_suppress".into(), Value::Bool(enabled));
                    n.params.insert("spike_sensitivity".into(),
                        serde_json::Number::from_f64(sens as f64)
                            .map(Value::Number).unwrap_or(Value::Null));
                    n.params.insert("spike_window".into(), Value::Number(window.into()));
                }
            }
            if let Ok(mut map) = spike_settings.write() {
                map.insert(dev_id.to_string(), (enabled, sens, window));
            }
            if let Some((text, col)) = spike_line {
                ui.label(egui::RichText::new(text).size(crate::settings::ui_size(INSTRUCT_SIZE - 2.0)).color(col));
            }

            // Noise-floor deadzone row: zero out readings inside the measured
            // noise band. The floor itself comes from calibration (manual or
            // auto); the width factor scales how far the brackets sit around
            // it. Gyro gates on the 3-axis magnitude at center; accel gets a
            // dynamic band that follows gravity as the device rotates.
            {
                let (mut dz_on, mut dz_w, g_floor, mut dz_view) = canvas.snarl.get_node(node_id)
                    .map(|n| (
                        n.params.get("gyro_dz_enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                        n.params.get("gyro_dz_width").and_then(|v| v.as_f64()).unwrap_or(2.0) as f32,
                        n.params.get("gyro_noise_floor").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                        n.params.get("dz_view_after").and_then(|v| v.as_bool()).unwrap_or(false),
                    ))
                    .unwrap_or((false, 2.0, 0.0, false));
                let mut dz_changed = false;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(egui::RichText::new("Noise-floor deadzone")
                        .size(crate::settings::ui_size(INSTRUCT_SIZE)).strong());
                    if ui.checkbox(&mut dz_on, "")
                        .on_hover_text("Zero gyro readings whose 3-axis magnitude stays inside the\n\
                                        measured noise band (kills orientation drift and lean bias\n\
                                        at rest), and hold the accel steady inside a band that\n\
                                        follows gravity as the device rotates. The border eases in\n\
                                        exponentially — no snap when crossing it.")
                        .changed() { dz_changed = true; }
                    ui.add_enabled_ui(dz_on, |ui| {
                        ui.label(egui::RichText::new("width ×").weak());
                        if ui.add(egui::DragValue::new(&mut dz_w)
                            .speed(0.05).range(0.05..=10.0))
                            .on_hover_text("Bracket width as a multiple of the measured noise floor.\n\
                                            2.0 clears ~99 % of noise; raise it if drift persists,\n\
                                            lower it if slow motions get eaten.")
                            .changed() { dz_changed = true; }
                        if g_floor > 0.0 {
                            ui.label(egui::RichText::new(format!("±{}", fmt_dps(g_floor * dz_w)))
                                .size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)).weak());
                        } else {
                            ui.label(egui::RichText::new("calibrate first")
                                .size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0))
                                .color(crate::settings::tinted_gray(120)));
                        }
                        if ui.checkbox(&mut dz_view,
                            egui::RichText::new("view filtered").size(crate::settings::ui_size(INSTRUCT_SIZE - 2.0)))
                            .on_hover_text("Show the scope traces AFTER the deadzone (what the\n\
                                            engine outputs) instead of the raw readings.")
                            .changed() { dz_changed = true; }
                    });
                });
                if dz_changed {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("gyro_dz_enabled".into(), Value::Bool(dz_on));
                        n.params.insert("gyro_dz_width".into(),
                            serde_json::Number::from_f64(dz_w as f64)
                                .map(Value::Number).unwrap_or(Value::Null));
                        n.params.insert("dz_view_after".into(), Value::Bool(dz_view));
                    }
                }
            }

            // Invert axis — single row: Gyro: X Y Z   Accel: X Y Z.
            let g_inv = read_invert3(canvas, node_id, "gyro_invert");
            let a_inv = read_invert3(canvas, node_id, "accel_invert");
            let mut g_new = g_inv;
            let mut a_new = a_inv;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Invert axis").size(crate::settings::ui_size(INSTRUCT_SIZE)).strong());
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Gyro:").size(crate::settings::ui_size(INSTRUCT_SIZE)).weak());
                ui.checkbox(&mut g_new[0], egui::RichText::new("X").size(crate::settings::ui_size(INSTRUCT_SIZE)));
                ui.checkbox(&mut g_new[1], egui::RichText::new("Y").size(crate::settings::ui_size(INSTRUCT_SIZE)));
                ui.checkbox(&mut g_new[2], egui::RichText::new("Z").size(crate::settings::ui_size(INSTRUCT_SIZE)));
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Accel:").size(crate::settings::ui_size(INSTRUCT_SIZE)).weak());
                ui.checkbox(&mut a_new[0], egui::RichText::new("X").size(crate::settings::ui_size(INSTRUCT_SIZE)));
                ui.checkbox(&mut a_new[1], egui::RichText::new("Y").size(crate::settings::ui_size(INSTRUCT_SIZE)));
                ui.checkbox(&mut a_new[2], egui::RichText::new("Z").size(crate::settings::ui_size(INSTRUCT_SIZE)));
            });
            if g_new != g_inv {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("gyro_invert".into(), serde_json::json!(g_new));
                }
            }
            if a_new != a_inv {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("accel_invert".into(), serde_json::json!(a_new));
                }
            }
        });
    });
    // Collect samples for the active axis (UI-frame rate is fine — PCA
    // only needs a handful of well-separated vectors). Also accumulate
    // a running mean accel vector so the solver can use gravity as an
    // absolute reference and refine PCA's wobbly axis estimate.
    if let Some(ai) = or_sampling_axis {
        let gx = read_float(live, dev_id, "gyro_x");
        let gy = read_float(live, dev_id, "gyro_y");
        let gz = read_float(live, dev_id, "gyro_z");
        let ax = read_float(live, dev_id, "accel_x");
        let ay = read_float(live, dev_id, "accel_y");
        let az = read_float(live, dev_id, "accel_z");
        let done = ui.ctx().data_mut(|d| {
            let st = d.get_temp_mut_or_insert_with::<WindowState>(
                state_id(node_id),
                WindowState::default,
            );
            let mag = (gx * gx + gy * gy + gz * gz).sqrt();
            if mag > 0.01 {
                st.orient.samples[ai].push([gx, gy, gz]);
            }
            // Accumulate accel UNCONDITIONALLY — even at rest it reads
            // gravity, which is exactly the signal we want for the
            // gravity-alignment refinement.
            st.orient.accel_sum[ai][0] += ax as f64;
            st.orient.accel_sum[ai][1] += ay as f64;
            st.orient.accel_sum[ai][2] += az as f64;
            st.orient.accel_n[ai] += 1;
            st.orient.sampling_n += 1;
            if st.orient.sampling_n >= ORIENT_SAMPLE_FRAMES {
                let enough = st.orient.samples[ai].len() >= 16;
                st.orient.captured[ai] = enough;
                st.orient.sampling_axis = None;
                st.orient.sampling_n = 0;
                true
            } else {
                false
            }
        });
        if !done {
            ui.ctx().request_repaint();
        }
    }
}

// ── Click-jolt filter ────────────────────────────────────────────────────────
//
// See `flexinput_devices::click_gate`. The settings live on the device node;
// the window measures what each button does and picks them.

/// The Click-jolt window's state, while it is open.
struct ClickJoltWindow {
    /// The pad's buttons, and what to call them.
    pins: Vec<(String, String)>,
    analyzer: JoltAnalyzer,
    scope: ClickScope,
    /// Buttons ticked or unticked by hand: measuring leaves that alone.
    ticked_by_hand: HashSet<String>,
    /// Buttons given a hold time by hand: measuring leaves that alone.
    timed_by_hand: HashSet<String>,
    /// Buttons measuring ticked, so that it can untick them.
    auto: HashSet<String>,
}

/// The Click-jolt window's width, and its table's columns. Fixed, so that nothing
/// moves as measurements arrive and a long line can't reach under the scrollbar.
const CLICK_WINDOW_W: f32 = 640.0;
const CLICK_COL_TICK: f32 = 22.0;
const CLICK_COL_BUTTON: f32 = 140.0;
const CLICK_COL_PEAK: f32 = 68.0;
const CLICK_COL_LENGTH: f32 = 54.0;
const CLICK_COL_CLICKS: f32 = 50.0;
const CLICK_COL_HOLD: f32 = 62.0;
const CLICK_COL_PLOT: f32 = 160.0;
const CLICK_ROW_H: f32 = 30.0;
const CLICK_PLOT_H: f32 = 28.0;
const CLICK_PLOT_ZOOM: egui::Vec2 = egui::vec2(480.0, 180.0);
const CLICK_PLOT_RED: Color32 = Color32::from_rgb(235, 80, 80);
const CLICK_PLOT_BLUE: Color32 = Color32::from_rgb(90, 170, 255);
const CLICK_PLOT_AMBER: Color32 = Color32::from_rgb(255, 196, 90);
/// The tightest a graph scales to, normalized (8 °/s), so that the noise of a
/// still pad stays low instead of filling it.
const CLICK_PLOT_MIN_SCALE: f32 = 8.0 / GYRO_REF_DPS;
const CLICK_PLOT_HINT: &str = "Each button's last click, redrawn by the next.\n\
    Red: all the gyro axes added up, as they arrive.\n\
    Blue, in front: what the filter leaves of that with the settings here, on\n\
    ticked buttons. Change a Hold, Release or Look-ahead and it redraws on the\n\
    same click.\n\
    Amber: the button going down or up. Scaled to fit; hover a graph to enlarge it.";

/// One table cell, exactly `width` wide.
fn click_cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, CLICK_ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(width, CLICK_ROW_H));
            ui.set_max_width(width);
            add(ui);
        },
    );
}

/// A measured value, or a dash until there is one.
fn click_value(ui: &mut egui::Ui, text: Option<String>) {
    match text {
        Some(t) => {
            ui.add(egui::Label::new(t).truncate());
        }
        None => {
            ui.label(egui::RichText::new("—").weak());
        }
    }
}

/// One line of a click's graph, at most a few points per pixel however many polls
/// it covers: where each column of pixels comes in, its extremes, where it leaves.
fn click_plot_line(
    points: &[PlotPoint],
    x: impl Fn(f32) -> f32,
    y: impl Fn(f32) -> f32,
    value: fn(&PlotPoint) -> f32,
) -> Vec<Pos2> {
    fn flush(out: &mut Vec<Pos2>, px: f32, first: f32, lo: f32, hi: f32, last: f32) {
        let order = if first <= last {
            [first, lo, hi, last]
        } else {
            [first, hi, lo, last]
        };
        for v in order {
            let p = egui::pos2(px, v);
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    let mut column: Option<(f32, f32, f32, f32, f32)> = None;
    for point in points {
        let (px, v) = (x(point.ms).floor(), y(value(point)));
        match &mut column {
            Some((at, _, lo, hi, last)) if *at == px => {
                *lo = lo.min(v);
                *hi = hi.max(v);
                *last = v;
            }
            _ => {
                if let Some((at, first, lo, hi, last)) = column {
                    flush(&mut out, at, first, lo, hi, last);
                }
                column = Some((px, v, v, v, v));
            }
        }
    }
    if let Some((at, first, lo, hi, last)) = column {
        flush(&mut out, at, first, lo, hi, last);
    }
    out
}

/// A button's last click. `zoomed` adds what's only legible at a larger size.
fn click_plot(painter: &egui::Painter, area: egui::Rect, plot: Option<&ClickPlot>, zoomed: bool) {
    let painter = painter.with_clip_rect(area);
    // Enlarged, the times get a strip of their own: a quiet line runs along the bottom.
    let rect = if zoomed {
        area.with_max_y(area.bottom() - 14.0)
    } else {
        area
    };
    painter.rect_filled(rect, 2.0, crate::settings::tinted_gray(20));
    let span = click_gate::SCOPE_BEFORE_MS + click_gate::SCOPE_AFTER_MS;
    let x = |ms: f32| rect.left() + (ms + click_gate::SCOPE_BEFORE_MS) / span * rect.width();
    let font = crate::settings::ui_font(11.0);
    let mut ms = 0.0;
    while ms < click_gate::SCOPE_AFTER_MS {
        painter.vline(
            x(ms),
            rect.y_range(),
            Stroke::new(
                1.0_f32,
                crate::settings::tinted_gray(if ms == 0.0 { 60 } else { 38 }),
            ),
        );
        if zoomed {
            painter.text(
                egui::pos2(x(ms), area.bottom()),
                egui::Align2::CENTER_BOTTOM,
                format!("{ms:.0} ms"),
                font.clone(),
                crate::settings::tinted_gray(130),
            );
        }
        ms += 50.0;
    }
    let Some(plot) = plot else { return };
    let top = plot
        .points
        .iter()
        .map(|p| p.motion.max(p.filtered))
        .fold(CLICK_PLOT_MIN_SCALE, f32::max);
    let y = |v: f32| rect.bottom() - 1.0 - (v / top).min(1.0) * (rect.height() - 2.0);
    for ms in &plot.edges {
        painter.vline(
            x(*ms),
            rect.y_range(),
            Stroke::new(1.0_f32, CLICK_PLOT_AMBER.gamma_multiply(0.6)),
        );
    }
    let width = if zoomed { 1.5_f32 } else { 1.0 };
    painter.add(egui::Shape::line(
        click_plot_line(&plot.points, x, y, |p| p.motion),
        Stroke::new(width, CLICK_PLOT_RED),
    ));
    if plot.has_filtered {
        painter.add(egui::Shape::line(
            click_plot_line(&plot.points, x, y, |p| p.filtered),
            Stroke::new(width, CLICK_PLOT_BLUE),
        ));
    }
    if zoomed {
        painter.text(
            rect.left_top() + egui::vec2(4.0, 2.0),
            egui::Align2::LEFT_TOP,
            fmt_dps(top),
            font,
            crate::settings::tinted_gray(170),
        );
    }
}

fn click_window_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_click_jolt", node))
}

/// A button's name on this pad: "ZR", not "RT (dig)", on the pads that print it.
fn click_button_name(dev_id: &str, pin: &str) -> String {
    let slug = crate::canvas::remapper_icons::phys_pad_slug(dev_id).map(|s| {
        if s.starts_with("joycon") {
            "switch_pro"
        } else {
            s
        }
    });
    automap::family_label(pin, slug)
        .or_else(|| {
            automap::ALL_PINS
                .iter()
                .find(|p| p.id == pin)
                .map(|p| p.display_name)
        })
        .unwrap_or(pin)
        .to_string()
}

/// The pad's buttons: every on/off pin it declares that a finger clicks.
fn click_buttons(
    canvas: &Canvas,
    node: NodeId,
    dev_id: &str,
    live: &LiveSignals,
) -> Vec<(String, String)> {
    let pins = canvas
        .snarl
        .get_node(node)
        .map(node_pin_ids)
        .unwrap_or_default();
    pins.into_iter()
        .filter(|p| {
            let named = p.starts_with("btn_")
                || matches!(
                    p.as_str(),
                    "dpad_up" | "dpad_down" | "dpad_left" | "dpad_right"
                );
            // A learned pad's extra buttons have no fixed name to go by.
            let on_off = matches!(
                live.get(&(dev_id.to_string(), p.clone())),
                Some(Signal::Bool(_))
            );
            let not_a_click = p.contains("touch") && p != "btn_touchpad"
                || p.contains("contact")
                || p == "charging";
            (named || on_off) && !not_a_click
        })
        .take(64)
        .map(|p| {
            let name = click_button_name(dev_id, &p);
            (p, name)
        })
        .collect()
}

fn write_click_gate(canvas: &mut Canvas, node: NodeId, cfg: &ClickGateConfig) {
    let Some(n) = canvas.snarl.get_node_mut(node) else {
        return;
    };
    let buttons: serde_json::Map<String, Value> = cfg
        .buttons
        .iter()
        .map(|(pin, ms)| (pin.clone(), serde_json::json!(ms)))
        .collect();
    n.params
        .insert("click_gate_on".into(), Value::Bool(cfg.enabled));
    n.params
        .insert("click_gate_buttons".into(), Value::Object(buttons));
    n.params.insert(
        "click_gate_lookahead_ms".into(),
        serde_json::json!(cfg.lookahead_ms),
    );
    n.params.insert(
        "click_gate_release_ms".into(),
        serde_json::json!(cfg.release_ms),
    );
}

/// The filter's row in the gyro section: on/off, the window, what it's set to.
/// Also hands the node's settings to the device thread.
fn click_jolt_row(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    click_gates: &ClickGateSettings,
) {
    let mut cfg = canvas
        .snarl
        .get_node(node_id)
        .map(|n| click_gate_params(&n.params))
        .unwrap_or_default();
    let open = ui
        .ctx()
        .data(|d| d.get_temp::<Arc<Mutex<ClickJoltWindow>>>(click_window_id(node_id)))
        .is_some();
    let mut enabled = cfg.enabled;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            egui::RichText::new("Click-jolt filter")
                .size(crate::settings::ui_size(INSTRUCT_SIZE))
                .strong(),
        );
        ui.checkbox(&mut enabled, "").on_hover_text(
            "For microswitches on the same board as the IMU, which knock\n\
                            the sensor every time they click. Holds the gyro and accel\n\
                            through the jolt of a press or release of the buttons you\n\
                            pick. It only acts on those clicks and delays nothing\n\
                            (unless you add look-ahead).",
        );
        if ui
            .selectable_label(
                open,
                egui::RichText::new("buttons…").size(crate::settings::ui_size(INSTRUCT_SIZE - 1.0)),
            )
            .on_hover_text(
                "Pick the buttons, or press them and let it measure which\n\
                            ones jolt the gyro, and for how long.",
            )
            .clicked()
        {
            if open {
                close_click_jolt_window(ui.ctx(), node_id, dev_id);
            } else {
                let pins = click_buttons(canvas, node_id, dev_id, live);
                let ids: Vec<String> = pins.iter().map(|(p, _)| p.clone()).collect();
                click_gate::measure_start(dev_id, &ids);
                let state = ClickJoltWindow {
                    analyzer: JoltAnalyzer::new(pins.len()),
                    scope: ClickScope::new(ids),
                    pins,
                    ticked_by_hand: HashSet::new(),
                    timed_by_hand: HashSet::new(),
                    auto: HashSet::new(),
                };
                ui.ctx().data_mut(|d| {
                    d.insert_temp(click_window_id(node_id), Arc::new(Mutex::new(state)))
                });
            }
        }
    });
    let summary = if cfg.buttons.is_empty() {
        "no buttons picked".to_string()
    } else {
        let names: Vec<String> = cfg
            .buttons
            .iter()
            .map(|(p, _)| click_button_name(dev_id, p))
            .collect();
        let longest = cfg.buttons.iter().map(|(_, ms)| *ms).fold(0.0, f32::max);
        let ahead = if cfg.lookahead_ms > 0.0 {
            format!(" · look-ahead {:.0} ms", cfg.lookahead_ms)
        } else {
            String::new()
        };
        format!(
            "{} · held up to {longest:.0} ms, {:.0} ms release{ahead}",
            names.join(", "),
            cfg.release_ms
        )
    };
    ui.label(
        egui::RichText::new(summary)
            .size(crate::settings::ui_size(INSTRUCT_SIZE - 2.0))
            .color(crate::settings::tinted_gray(140)),
    );
    if enabled != cfg.enabled {
        cfg.enabled = enabled;
        write_click_gate(canvas, node_id, &cfg);
    }
    let stale = click_gates
        .read()
        .map_or(false, |m| m.get(dev_id).is_none_or(|c| **c != cfg));
    if stale {
        if let Ok(mut m) = click_gates.write() {
            m.insert(dev_id.to_string(), Arc::new(cfg));
        }
    }
}

fn close_click_jolt_window(ctx: &egui::Context, node: NodeId, dev_id: &str) {
    click_gate::measure_stop(dev_id);
    ctx.data_mut(|d| d.remove::<Arc<Mutex<ClickJoltWindow>>>(click_window_id(node)));
}

/// The window behind "buttons…": the pad's buttons, ticked by hand or by
/// pressing them. Measures while it is open, so it holds gamepad nav: those
/// presses are for it.
fn click_jolt_window(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    name: &str,
) {
    let Some(state) =
        ctx.data(|d| d.get_temp::<Arc<Mutex<ClickJoltWindow>>>(click_window_id(node_id)))
    else {
        return;
    };
    let Ok(mut st) = state.lock() else { return };
    let st = &mut *st;
    crate::widgets::hold_nav_for_capture(ctx);
    ctx.request_repaint();

    match click_gate::measure_read(dev_id) {
        Some(samples) => samples.into_iter().for_each(|s| {
            st.analyzer.push(s);
            st.scope.push(s);
        }),
        None => {
            let ids: Vec<String> = st.pins.iter().map(|(p, _)| p.clone()).collect();
            click_gate::measure_start(dev_id, &ids);
        }
    }

    let saved = canvas
        .snarl
        .get_node(node_id)
        .map(|n| click_gate_params(&n.params))
        .unwrap_or_default();
    let mut cfg = saved.clone();
    // Apply what the measuring says, unless asked not to or already set by hand.
    let mut auto_apply = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("click_gate_auto").and_then(|v| v.as_bool()))
        .unwrap_or(true);
    if auto_apply {
        for (i, (pin, _)) in st.pins.iter().enumerate() {
            let r = st.analyzer.report(i);
            if !st.ticked_by_hand.contains(pin) {
                let ticked = cfg.buttons.iter().any(|(p, _)| p == pin);
                if r.jolting() {
                    if !ticked {
                        cfg.buttons.push((pin.clone(), r.hold_ms.ceil()));
                    }
                    st.auto.insert(pin.clone());
                } else if st.auto.remove(pin) {
                    cfg.buttons.retain(|(p, _)| p != pin);
                }
            }
            if r.jolting() && !st.timed_by_hand.contains(pin) {
                if let Some(b) = cfg.buttons.iter_mut().find(|(p, _)| p == pin) {
                    b.1 = r.hold_ms.ceil();
                }
            }
        }
    }

    let mut open = true;
    let mut done = false;
    egui::Window::new(format!("Click jolts: {name}"))
        .id(egui::Id::new(("cal_click_jolt_window", node_id)))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(CLICK_WINDOW_W);
            ui.label("Press each button a few times, keeping the pad as still as you can, \
                      and see how much each click jolts the gyro.");
            if ui.checkbox(&mut auto_apply, "Apply measurements automatically")
                .on_hover_text("Ticks the buttons that jolt the gyro and sets each one's hold\n\
                                time to what it needs. A tick or a time you set by hand stays.")
                .changed()
            {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("click_gate_auto".into(), Value::Bool(auto_apply));
                }
            }
            ui.add_space(6.0);
            let skin = crate::canvas::remapper_icons::skin_from_device_id(dev_id);
            ui.horizontal(|ui| {
                let head = |ui: &mut egui::Ui, text: &str, hint: &str| {
                    ui.add(egui::Label::new(egui::RichText::new(text).weak().small()).truncate())
                        .on_hover_text(hint);
                };
                click_cell(ui, CLICK_COL_TICK, |_| {});
                click_cell(ui, CLICK_COL_BUTTON, |ui| head(ui, "Button", "Lights up while pressed."));
                click_cell(ui, CLICK_COL_PEAK, |ui| head(ui, "Jolt", "The biggest jolt measured."));
                click_cell(ui, CLICK_COL_LENGTH, |ui| head(ui, "Length", "How long a jolt lasts."));
                click_cell(ui, CLICK_COL_CLICKS, |ui| head(ui, "Clicks", "Presses and releases that jolted, of those measured."));
                click_cell(ui, CLICK_COL_HOLD, |ui| head(ui, "Hold", "How long the IMU is held after this button's press or release."));
                click_cell(ui, CLICK_COL_PLOT, |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    head(ui, "Last click:", CLICK_PLOT_HINT);
                    ui.label(egui::RichText::new("gyro").small().color(CLICK_PLOT_RED)).on_hover_text(CLICK_PLOT_HINT);
                    ui.label(egui::RichText::new("filtered").small().color(CLICK_PLOT_BLUE)).on_hover_text(CLICK_PLOT_HINT);
                });
            });
            egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, (pin, label)) in st.pins.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let r = st.analyzer.report(i);
                        click_cell(ui, CLICK_COL_TICK, |ui| {
                            let mut on = cfg.buttons.iter().any(|(p, _)| p == pin);
                            if ui.checkbox(&mut on, "").changed() {
                                st.ticked_by_hand.insert(pin.clone());
                                st.auto.remove(pin);
                                if on {
                                    let ms = if r.jolting() { r.hold_ms.ceil() } else { click_gate::DEFAULT_HOLD_MS };
                                    cfg.buttons.push((pin.clone(), ms));
                                } else {
                                    cfg.buttons.retain(|(p, _)| p != pin);
                                }
                            }
                        });
                        click_cell(ui, CLICK_COL_BUTTON, |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            // Same width with or without a glyph, so the names line up.
                            match crate::canvas::input_viewer::glyph_texture(ui, skin, pin, 18.0) {
                                Some(tex) => { ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(18.0, 18.0))); }
                                None => { ui.allocate_space(egui::vec2(18.0, 18.0)); }
                            }
                            let mut text = egui::RichText::new(label);
                            if st.analyzer.pressed(i) { text = text.color(ORANGE); }
                            ui.add(egui::Label::new(text).truncate());
                        });
                        click_cell(ui, CLICK_COL_PEAK, |ui| {
                            if r.clicks > 0 && r.jolts == 0 {
                                ui.add(egui::Label::new(egui::RichText::new("no jolt").weak()).truncate())
                                    .on_hover_text(format!("The most the gyro moved around a click: {}.", fmt_dps(r.largest)));
                            } else {
                                click_value(ui, (r.jolts > 0).then(|| fmt_dps(r.peak)));
                            }
                        });
                        click_cell(ui, CLICK_COL_LENGTH, |ui| {
                            click_value(ui, (r.jolts > 0).then(|| format!("{:.0} ms", r.length_ms)));
                        });
                        click_cell(ui, CLICK_COL_CLICKS, |ui| {
                            click_value(ui, (r.clicks > 0).then(|| format!("{}/{}", r.jolts, r.clicks)));
                        });
                        click_cell(ui, CLICK_COL_HOLD, |ui| {
                            if let Some(b) = cfg.buttons.iter_mut().find(|(p, _)| p == pin) {
                                let changed = ui.add(egui::DragValue::new(&mut b.1)
                                    .range(1.0..=click_gate::MAX_HOLD_MS)
                                    .speed(0.5)
                                    .fixed_decimals(0)
                                    .suffix(" ms"))
                                    .on_hover_text("How long the IMU is held after this button's press or release.")
                                    .changed();
                                if changed {
                                    st.timed_by_hand.insert(pin.clone());
                                }
                            }
                        });
                        click_cell(ui, CLICK_COL_PLOT, |ui| {
                            let size = egui::vec2(CLICK_COL_PLOT, CLICK_PLOT_H);
                            let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
                            let plot = st.scope.plot(i, &cfg);
                            click_plot(ui.painter(), rect, plot, false);
                            if plot.is_some() {
                                resp.on_hover_ui(|ui| {
                                    let (big, _) = ui.allocate_exact_size(CLICK_PLOT_ZOOM, Sense::hover());
                                    click_plot(ui.painter(), big, plot, true);
                                });
                            }
                        });
                    });
                }
            });
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label("Release");
                ui.add(egui::DragValue::new(&mut cfg.release_ms)
                    .range(0.0..=click_gate::MAX_RELEASE_MS)
                    .speed(0.5)
                    .fixed_decimals(0)
                    .suffix(" ms"))
                    .on_hover_text("After a hold, how long the gyro and accel take to slope back\n\
                                    to the live signal. Fades out what is left of a jolt, and\n\
                                    avoids a step if the pad turned during the hold. For every\n\
                                    button. 0 = straight back.");
                ui.add_space(12.0);
                // Look-ahead: only ever by hand, it costs every sample.
                ui.label("Look-ahead");
                ui.add(egui::DragValue::new(&mut cfg.lookahead_ms)
                    .range(0.0..=click_gate::MAX_LOOKAHEAD_MS)
                    .speed(0.1)
                    .max_decimals(1)
                    .suffix(" ms"))
                    .on_hover_text("Delays the whole gyro and accel stream by this much, to also\n\
                                    hold a jolt that shows up before its click does. Costs this\n\
                                    delay on every sample, all the time, so use as little as\n\
                                    gets rid of the jolt. A couple of ms is often enough.");
            });
            let lead = st.pins.iter().enumerate()
                .filter(|(_, (p, _))| cfg.buttons.iter().any(|(b, _)| b == p))
                .map(|(i, _)| st.analyzer.report(i))
                .filter(|r| r.jolting())
                .map(|r| r.lead_ms)
                .fold(0.0, f32::max);
            let suggest = lead.ceil().min(click_gate::MAX_LOOKAHEAD_MS);
            if suggest > cfg.lookahead_ms + 1.0 {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(format!(
                        "Jolts start about {lead:.0} ms before their click arrives. \
                         Look-ahead can catch that part, and less than this often does.")).weak());
                    if ui.button(format!("Use {suggest:.0} ms")).clicked() {
                        cfg.lookahead_ms = suggest;
                    }
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Measure again").clicked() {
                    st.analyzer.reset();
                    st.scope.clear();
                    st.ticked_by_hand.clear();
                    st.timed_by_hand.clear();
                    st.auto.clear();
                }
                if ui.button("Done").clicked() {
                    done = true;
                }
            });
        });

    if saved.buttons.is_empty() && !cfg.buttons.is_empty() {
        cfg.enabled = true; // the first button picked is what it was opened for
    }
    if cfg != saved {
        write_click_gate(canvas, node_id, &cfg);
    }
    if !open || done {
        close_click_jolt_window(ctx, node_id, dev_id);
    }
}

fn gyro_scope(
    ui: &mut egui::Ui,
    _node_id: NodeId,
    dev_id: &str,
    lo: Layout,
    skip_accel: bool,
    canvas: &Canvas,
    scope_taps: &flexinput_engine::ScopeTaps,
) {
    // Width = right column extent; height = shortened gyro height per spec.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(lo.right_w, lo.gyro_h), Sense::hover());

    // Read the per-window scope-window setting (default 1000 ms).
    let scope_win_ms = ui.ctx().data(|d| {
        d.get_temp::<WindowState>(state_id(_node_id))
            .map(|s| s.scope_win_ms)
            .unwrap_or(1000.0)
    });

    // Bottom strip reserved for legend + clickable time-window indicator.
    const LEGEND_STRIP_H: f32 = 22.0;
    let scope_rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.max.x, rect.max.y - LEGEND_STRIP_H),
    );
    let legend_rect = egui::Rect::from_min_max(egui::pos2(rect.min.x, scope_rect.max.y), rect.max);

    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, crate::settings::tinted_gray(15));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(50)),
        egui::epaint::StrokeKind::Inside,
    );

    // Read raw poll-rate samples directly from the I/O thread's scope-tap rings.
    // Apply the same calibration math the engine uses (offset → matrix → sign)
    // so the trace visibly converges toward 0 as offsets are written during
    // sampling, AND the orientation-matrix solve takes visible effect on the
    // scope right away.
    let g_off = read_param_arr::<3>(canvas, _node_id, "gyro_offset", [0.0; 3]);
    let a_off = read_param_arr::<3>(canvas, _node_id, "accel_offset", [0.0; 3]);
    let g_inv = read_invert3(canvas, _node_id, "gyro_invert");
    let a_inv = read_invert3(canvas, _node_id, "accel_invert");
    let g_sign = [
        if g_inv[0] { -1.0_f32 } else { 1.0 },
        if g_inv[1] { -1.0_f32 } else { 1.0 },
        if g_inv[2] { -1.0_f32 } else { 1.0 },
    ];
    let a_sign = [
        if a_inv[0] { -1.0_f32 } else { 1.0 },
        if a_inv[1] { -1.0_f32 } else { 1.0 },
        if a_inv[2] { -1.0_f32 } else { 1.0 },
    ];

    // Read the 3×3 orientation matrix (row-major). Identity = no-op.
    let mut orient_m: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let mut orient_active = false;
    if let Some(arr) = canvas
        .snarl
        .get_node(_node_id)
        .and_then(|n| n.params.get("gyro_orient_matrix"))
        .and_then(|v| v.as_array())
    {
        if arr.len() == 9 {
            for i in 0..9 {
                if let Some(v) = arr[i].as_f64() {
                    orient_m[i] = v as f32;
                }
            }
            for i in 0..9 {
                let id = if i == 0 || i == 4 || i == 8 { 1.0 } else { 0.0 };
                if (orient_m[i] - id).abs() > 0.01 {
                    orient_active = true;
                    break;
                }
            }
        }
    }
    let apply_m = |v: [f32; 3]| -> [f32; 3] {
        [
            orient_m[0] * v[0] + orient_m[1] * v[1] + orient_m[2] * v[2],
            orient_m[3] * v[0] + orient_m[4] * v[1] + orient_m[5] * v[2],
            orient_m[6] * v[0] + orient_m[7] * v[1] + orient_m[8] * v[2],
        ]
    };

    // The gyro/accel samples need to be matrix-transformed as a TRIPLE,
    // not per-axis. So we pull all 3 gyro pin rings, time-align by index,
    // run them through the matrix, then split back into per-channel lists.
    let pin_for_ch = ["gyro_x", "gyro_y", "gyro_z", "accel_x", "accel_y"];
    let off_for_ch = [g_off[0], g_off[1], g_off[2], a_off[0], a_off[1]];
    let sgn_for_ch = [g_sign[0], g_sign[1], g_sign[2], a_sign[0], a_sign[1]];
    let mut samples_ch: [Vec<(Instant, f32)>; 5] = Default::default();
    {
        flexinput_engine::note_scope_taps_read();
        let taps = scope_taps.read().unwrap();
        if orient_active {
            // Pull gyro_{x,y,z} as parallel rings; matrix-transform per
            // index. Ring lengths should match because they're written
            // in lockstep from the same I/O loop iteration.
            let gx_ring = taps
                .get(&(dev_id.to_string(), "gyro_x".into()))
                .cloned()
                .unwrap_or_default();
            let gy_ring = taps
                .get(&(dev_id.to_string(), "gyro_y".into()))
                .cloned()
                .unwrap_or_default();
            let gz_ring = taps
                .get(&(dev_id.to_string(), "gyro_z".into()))
                .cloned()
                .unwrap_or_default();
            let n = gx_ring.len().min(gy_ring.len()).min(gz_ring.len());
            for i in 0..n {
                let (t, gx) = gx_ring[i];
                let (_, gy) = gy_ring[i];
                let (_, gz) = gz_ring[i];
                let v = [gx - g_off[0], gy - g_off[1], gz - g_off[2]];
                let v = apply_m(v);
                samples_ch[0].push((t, v[0] * g_sign[0]));
                samples_ch[1].push((t, v[1] * g_sign[1]));
                samples_ch[2].push((t, v[2] * g_sign[2]));
            }
            // Accel: same dance but only X/Y are shown.
            let ax_ring = taps
                .get(&(dev_id.to_string(), "accel_x".into()))
                .cloned()
                .unwrap_or_default();
            let ay_ring = taps
                .get(&(dev_id.to_string(), "accel_y".into()))
                .cloned()
                .unwrap_or_default();
            let az_ring = taps
                .get(&(dev_id.to_string(), "accel_z".into()))
                .cloned()
                .unwrap_or_default();
            let n = ax_ring.len().min(ay_ring.len()).min(az_ring.len());
            for i in 0..n {
                let (t, ax) = ax_ring[i];
                let (_, ay) = ay_ring[i];
                let (_, az) = az_ring[i];
                let v = [ax - a_off[0], ay - a_off[1], az - a_off[2]];
                let v = apply_m(v);
                samples_ch[3].push((t, v[0] * a_sign[0]));
                samples_ch[4].push((t, v[1] * a_sign[1]));
            }
        } else {
            for ch in 0..5 {
                if let Some(ring) = taps.get(&(dev_id.to_string(), pin_for_ch[ch].to_string())) {
                    let off = off_for_ch[ch];
                    let sgn = sgn_for_ch[ch];
                    samples_ch[ch] = ring.iter().map(|&(t, v)| (t, (v - off) * sgn)).collect();
                }
            }
        }
    }

    // "View filtered": replay the engine's noise-floor deadzone over the
    // rings so the scope shows what actually leaves the device stage.
    // Gyro = the same magnitude gate + exponential border ease; accel = the
    // same dynamic baseline, simulated chronologically over the visible
    // window (2D — az isn't a scope channel — so it's a close approximation
    // of the engine's 3D distance).
    {
        let node = canvas.snarl.get_node(_node_id);
        let dz_on = node
            .and_then(|n| n.params.get("gyro_dz_enabled").and_then(|v| v.as_bool()))
            .unwrap_or(false);
        let view_after = node
            .and_then(|n| n.params.get("dz_view_after").and_then(|v| v.as_bool()))
            .unwrap_or(false);
        if dz_on && view_after {
            let dz_w = node
                .and_then(|n| n.params.get("gyro_dz_width").and_then(|v| v.as_f64()))
                .unwrap_or(2.0) as f32;
            let g_dz = node
                .and_then(|n| n.params.get("gyro_noise_floor").and_then(|v| v.as_f64()))
                .unwrap_or(0.0) as f32
                * dz_w;
            let a_dz = node
                .and_then(|n| n.params.get("accel_noise_floor").and_then(|v| v.as_f64()))
                .unwrap_or(0.0) as f32
                * dz_w;
            if g_dz > 0.0 {
                let n = samples_ch[0]
                    .len()
                    .min(samples_ch[1].len())
                    .min(samples_ch[2].len());
                for i in 0..n {
                    let (gx, gy, gz) = (samples_ch[0][i].1, samples_ch[1][i].1, samples_ch[2][i].1);
                    let s = flexinput_engine::eval::gyro_dz_ease(
                        (gx * gx + gy * gy + gz * gz).sqrt(),
                        g_dz,
                    );
                    samples_ch[0][i].1 = gx * s;
                    samples_ch[1][i].1 = gy * s;
                    samples_ch[2][i].1 = gz * s;
                }
            }
            if a_dz > 0.0 {
                let n = samples_ch[3].len().min(samples_ch[4].len());
                let mut base: Option<[f32; 2]> = None;
                for i in 0..n {
                    let v = [samples_ch[3][i].1, samples_ch[4][i].1];
                    let b = base.get_or_insert(v);
                    let d = ((v[0] - b[0]).powi(2) + (v[1] - b[1]).powi(2)).sqrt();
                    let s = flexinput_engine::eval::gyro_dz_ease(d, a_dz);
                    if s > 0.0 {
                        b[0] += (v[0] - b[0]) * s;
                        b[1] += (v[1] - b[1]) * s;
                    }
                    samples_ch[3][i].1 = b[0];
                    samples_ch[4][i].1 = b[1];
                }
            }
        }
    }
    // Repaint as fast as possible so new tap samples flow in promptly.
    ui.ctx().request_repaint();

    // Vertical waterfall: newest sample at top (age=0), time flows down.
    // y_position is computed from sample age in ms vs. scope_win_ms so the
    // visual horizon is real-time regardless of UI repaint rate.
    let center_x = scope_rect.center().x;
    let half_w = (scope_rect.width() * 0.5) - 8.0;

    // Gray crosshair guidelines: vertical zero line + two side rails at the
    // dynamic peak (1.0 magnitude) and a horizontal midline at half-window.
    let guide = crate::settings::tinted_gray(55);
    painter.line_segment(
        [
            egui::pos2(center_x, scope_rect.top() + 4.0),
            egui::pos2(center_x, scope_rect.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, guide),
    );
    painter.line_segment(
        [
            egui::pos2(center_x - half_w * 0.5, scope_rect.top() + 4.0),
            egui::pos2(center_x - half_w * 0.5, scope_rect.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(38)),
    );
    painter.line_segment(
        [
            egui::pos2(center_x + half_w * 0.5, scope_rect.top() + 4.0),
            egui::pos2(center_x + half_w * 0.5, scope_rect.bottom() - 4.0),
        ],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(38)),
    );
    let mid_y = scope_rect.top() + scope_rect.height() * 0.5;
    painter.line_segment(
        [
            egui::pos2(scope_rect.left() + 8.0, mid_y),
            egui::pos2(scope_rect.right() - 8.0, mid_y),
        ],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(38)),
    );
    // Active channel set. When the user skips accelerometer calibration the
    // accel rows are hidden entirely so the remaining gyro channels can
    // dominate the peak-scaling and zoom in.
    let active: &[usize] = if skip_accel {
        &[0, 1, 2]
    } else {
        &[0, 1, 2, 3, 4]
    };

    let peak = active
        .iter()
        .flat_map(|&ch| samples_ch[ch].iter().map(|(_, v)| v.abs()))
        .fold(0.0_f32, f32::max);
    // Auto-zoom with 50% padding margin so the visible peak never touches
    // the rails. peak=0.001 → scale fills ±0.0015; floor at ±0.005 so an
    // idle stick still shows some background noise rather than collapsing.
    let display_peak = (peak * 1.5).max(0.005);
    let scale = half_w / display_peak;

    // Calibrate the two side rails in °/s. Without these the rails mark a
    // distance with no magnitude, so the trace reads as a shape rather than a
    // measurement — and since the zoom is dynamic, the same visual excursion
    // means something different from one moment to the next. Gyro units only:
    // the accel rows are secondary here, and their peak is named in the
    // readout below.
    {
        let rail_txt = fmt_dps(display_peak * 0.5);
        let rail_font = crate::settings::ui_font(10.0);
        let rail_col = crate::settings::tinted_gray(90);
        for side in [-1.0_f32, 1.0] {
            painter.text(
                egui::pos2(
                    center_x + side * half_w * 0.5 + side * 4.0,
                    scope_rect.top() + 5.0,
                ),
                if side < 0.0 {
                    egui::Align2::RIGHT_TOP
                } else {
                    egui::Align2::LEFT_TOP
                },
                &rail_txt,
                rail_font.clone(),
                rail_col,
            );
        }
    }

    let colors = [
        Color32::from_rgb(230, 70, 70),   // Roll  (gx)
        Color32::from_rgb(110, 220, 110), // Pitch (gy)
        Color32::from_rgb(120, 170, 255), // Yaw   (gz)
        Color32::from_rgb(235, 220, 70),  // Accel X (ax)
        Color32::from_rgb(120, 220, 220), // Accel Y (ay)
    ];
    let labels = ["Roll", "Pitch", "Yaw", "Accel X", "Accel Y"];

    let now = Instant::now();
    let age_to_y = |age_ms: f32| -> f32 {
        let t = (age_ms / scope_win_ms).clamp(0.0, 1.0);
        scope_rect.top() + t * scope_rect.height()
    };
    // Helper: scale a color toward black by `mul` (0..1), preserving alpha.
    // Floor alpha at 25% so the oldest trace (bottom of the waterfall) is
    // still clearly visible rather than dissolving into the panel.
    let scale_color = |c: Color32, mul: f32| -> Color32 {
        let m = mul.clamp(0.0, 1.0);
        Color32::from_rgba_unmultiplied(
            (c.r() as f32 * m.max(0.40)) as u8,
            (c.g() as f32 * m.max(0.40)) as u8,
            (c.b() as f32 * m.max(0.40)) as u8,
            ((c.a() as f32) * m.max(0.25)) as u8,
        )
    };
    let mut total_pts = 0usize;
    for &ch in active {
        let ring = &samples_ch[ch];
        if ring.is_empty() {
            continue;
        }
        // Build the polyline newest→oldest with per-segment age so we can
        // fade and lay a soft glow under each segment.
        let mut pts: Vec<(Pos2, f32)> = Vec::with_capacity(ring.len());
        for (t, v) in ring.iter().rev() {
            let age_ms = now.duration_since(*t).as_secs_f32() * 1000.0;
            if age_ms > scope_win_ms {
                break;
            }
            let y = age_to_y(age_ms);
            let x = center_x + (v * scale).clamp(-half_w, half_w);
            pts.push((egui::pos2(x, y), age_ms));
        }
        total_pts += pts.len();
        // Glow underlay (wider, dim) + crisp top stroke, both fading with age.
        // Sub-linear fade so the trail stays readable across the full window.
        for i in 1..pts.len() {
            let (pp, ap) = pts[i - 1];
            let (p, a) = pts[i];
            let age = 0.5 * (ap + a);
            let fade = 1.0 - (age / scope_win_ms).clamp(0.0, 1.0);
            // sqrt → faster early decay, longer mid/late visibility.
            let alpha = fade.sqrt();
            let glow = scale_color(colors[ch], alpha * 0.55);
            let core = scale_color(colors[ch], alpha);
            painter.line_segment([pp, p], Stroke::new(3.5_f32, glow));
            painter.line_segment([pp, p], Stroke::new(1.4_f32, core));
        }
        // Edge dot at the newest sample (top of waterfall).
        if let Some(&(head, _)) = pts.first() {
            let halo = Color32::from_rgba_unmultiplied(
                colors[ch].r(),
                colors[ch].g(),
                colors[ch].b(),
                110,
            );
            painter.circle_filled(head, 5.0, halo);
            painter.circle_filled(head, 2.6, colors[ch]);
        }
    }

    // ── Noise-floor deadzone brackets ────────────────────────────────────
    //
    // Vertical borders at ±(floor × width) around the zero line, in the same
    // auto-zoom scale as the traces so they track the zoom. Orange while
    // sampling — converging into place as the floor estimate settles — then
    // green once the deadzone is armed. (Gyro only: the accel band follows
    // gravity dynamically, so it has no fixed place on the scope.)
    {
        let node = canvas.snarl.get_node(_node_id);
        let dz_on = node
            .and_then(|n| n.params.get("gyro_dz_enabled").and_then(|v| v.as_bool()))
            .unwrap_or(false);
        let dz_w = node
            .and_then(|n| n.params.get("gyro_dz_width").and_then(|v| v.as_f64()))
            .unwrap_or(2.0) as f32;
        let g_floor = node
            .and_then(|n| n.params.get("gyro_noise_floor").and_then(|v| v.as_f64()))
            .unwrap_or(0.0) as f32;
        let sampling = ui.ctx().data(|d| {
            d.get_temp::<WindowState>(state_id(_node_id))
                .map(|s| s.gyro.sampling)
                .unwrap_or(false)
        });
        if g_floor > 0.0 && (dz_on || sampling) {
            let dx = (g_floor * dz_w * scale).min(half_w);
            let col = if sampling {
                ORANGE
            } else {
                Color32::from_rgb(90, 190, 120)
            }
            .gamma_multiply(0.85);
            let top = scope_rect.top() + 4.0;
            let bot = scope_rect.bottom() - 4.0;
            for side in [-1.0_f32, 1.0] {
                let x = center_x + side * dx;
                painter.line_segment(
                    [egui::pos2(x, top), egui::pos2(x, bot)],
                    Stroke::new(1.3_f32, col),
                );
                // Bracket feet point inward, toward the zero line.
                let foot = -side * 5.0;
                painter.line_segment(
                    [egui::pos2(x, top), egui::pos2(x + foot, top)],
                    Stroke::new(1.3_f32, col),
                );
                painter.line_segment(
                    [egui::pos2(x, bot), egui::pos2(x + foot, bot)],
                    Stroke::new(1.3_f32, col),
                );
            }
        }
    }

    // ── Bottom legend strip ──────────────────────────────────────────────
    //
    // Channel chips inline on the left, peak readout in the middle, and a
    // clickable time-window indicator on the right that cycles 500 → 1000
    // → 5000 ms.
    let legend_font = crate::settings::ui_font(13.0);
    let legend_y = legend_rect.center().y;

    // Channel chips: small filled circle + label, packed left-to-right.
    let mut chip_x = legend_rect.left() + 8.0;
    for &i in active {
        let dot_c = egui::pos2(chip_x + 5.0, legend_y);
        painter.circle_filled(dot_c, 4.0, colors[i]);
        let text_pos = egui::pos2(dot_c.x + 8.0, legend_y);
        let galley = painter.layout_no_wrap(labels[i].to_string(), legend_font.clone(), colors[i]);
        painter.galley(
            egui::pos2(text_pos.x, text_pos.y - galley.size().y * 0.5),
            galley.clone(),
            colors[i],
        );
        chip_x = text_pos.x + galley.size().x + 12.0;
    }

    // Peak / point-count readout. Anchored just above the scope's bottom-
    // right corner so it never collides with the channel chips on the
    // legend strip — important on the smallest window size where the
    // chips already span most of the legend width.
    painter.text(
        egui::pos2(scope_rect.right() - 10.0, scope_rect.bottom() - 6.0),
        egui::Align2::RIGHT_BOTTOM,
        {
            // The axis is shared but the units are not: gyro traces read in
            // °/s, accel traces in G. Report whichever channels are
            // actually on screen, so the number always names its own unit.
            let ch_peak = |chs: &[usize]| {
                chs.iter()
                    .filter(|c| active.contains(c))
                    .flat_map(|&ch| samples_ch[ch].iter().map(|(_, v)| v.abs()))
                    .fold(0.0_f32, f32::max)
            };
            let mut txt = format!("peak ±{}", fmt_dps(ch_peak(&[0, 1, 2])));
            if active.contains(&3) || active.contains(&4) {
                txt.push_str(&format!("  ·  ±{}", fmt_g(ch_peak(&[3, 4]))));
            }
            txt.push_str(&format!("  ·  {total_pts} pts"));
            txt
        },
        legend_font.clone(),
        crate::settings::tinted_gray(170),
    );

    // Clickable time-window indicator on the right.
    let win_text = format!("{} ms", scope_win_ms as i32);
    let win_galley = painter.layout_no_wrap(
        win_text,
        legend_font.clone(),
        crate::settings::tinted_gray(220),
    );
    let win_size = win_galley.size();
    let pad_x = 8.0;
    let pad_y = 3.0;
    let win_rect = egui::Rect::from_min_size(
        egui::pos2(
            legend_rect.right() - 8.0 - win_size.x - 2.0 * pad_x,
            legend_y - win_size.y * 0.5 - pad_y,
        ),
        egui::vec2(win_size.x + 2.0 * pad_x, win_size.y + 2.0 * pad_y),
    );
    let win_resp = ui.interact(
        win_rect,
        ui.id().with(("scope_win_btn", _node_id)),
        Sense::click(),
    );
    let bg = if win_resp.hovered() {
        crate::settings::tinted_gray(45)
    } else {
        crate::settings::tinted_gray(28)
    };
    let painter = ui.painter();
    painter.rect_filled(win_rect, 3.0, bg);
    painter.rect_stroke(
        win_rect,
        3.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(70)),
        egui::epaint::StrokeKind::Inside,
    );
    let text_color = if win_resp.hovered() {
        Color32::WHITE
    } else {
        crate::settings::tinted_gray(220)
    };
    painter.galley(
        egui::pos2(
            win_rect.center().x - win_size.x * 0.5,
            win_rect.center().y - win_size.y * 0.5,
        ),
        win_galley,
        text_color,
    );
    if win_resp.clicked() {
        let next = match scope_win_ms as i32 {
            x if x <= 500 => 1000.0,
            x if x <= 1000 => 5000.0,
            _ => 500.0,
        };
        ui.ctx().data_mut(|d| {
            let st = d.get_temp_mut_or_insert_with::<WindowState>(
                state_id(_node_id),
                WindowState::default,
            );
            st.scope_win_ms = next;
        });
    }

    // Save-as-picture button, left of the time window it saves. Its label
    // doubles as the status: saving, saved, failed.
    let status = ui
        .ctx()
        .data(|d| d.get_temp::<ExportStatus>(export_status_id(_node_id)));
    let recent = status
        .as_ref()
        .is_some_and(|s| s.at.elapsed().as_secs_f32() < 3.0);
    let (label, label_col) = match &status {
        Some(s) if s.busy => ("Saving…", crate::settings::tinted_gray(200)),
        Some(ExportStatus {
            result: Some(Ok(_)),
            ..
        }) if recent => ("Saved", Color32::from_rgb(90, 200, 110)),
        Some(ExportStatus {
            result: Some(Err(_)),
            ..
        }) if recent => ("Failed", ORANGE),
        _ if chip_x + 120.0 < win_rect.left() => ("Save image", crate::settings::tinted_gray(220)),
        _ => ("PNG", crate::settings::tinted_gray(220)),
    };
    let exp_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), legend_font.clone(), label_col);
    let exp_size = exp_galley.size();
    let exp_rect = egui::Rect::from_min_size(
        egui::pos2(
            win_rect.left() - 6.0 - exp_size.x - 2.0 * pad_x,
            win_rect.top(),
        ),
        egui::vec2(exp_size.x + 2.0 * pad_x, win_rect.height()),
    );
    let exp_resp = ui.interact(
        exp_rect,
        ui.id().with(("scope_export_btn", _node_id)),
        Sense::click(),
    );
    let painter = ui.painter();
    painter.rect_filled(
        exp_rect,
        3.0,
        if exp_resp.hovered() {
            crate::settings::tinted_gray(45)
        } else {
            crate::settings::tinted_gray(28)
        },
    );
    painter.rect_stroke(
        exp_rect,
        3.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(70)),
        egui::epaint::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            exp_rect.center().x - exp_size.x * 0.5,
            exp_rect.center().y - exp_size.y * 0.5,
        ),
        exp_galley,
        label_col,
    );
    let hover = match &status {
        Some(ExportStatus {
            result: Some(Ok(path)),
            ..
        }) => format!("Saved to {}", path.display()),
        Some(ExportStatus {
            result: Some(Err(e)),
            ..
        }) => format!("Couldn't save: {e}"),
        _ => format!(
            "Save the last {} ms of this scope as a picture: about two pixels per sample \
             down the image, with labelled value and time guides.",
            scope_win_ms as i32
        ),
    };
    let exp_resp = exp_resp.on_hover_text(hover);
    if exp_resp.clicked() && !status.as_ref().is_some_and(|s| s.busy) {
        let device = canvas
            .snarl
            .get_node(_node_id)
            .map(|n| n.display_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| dev_id.to_string());
        let newest = active
            .iter()
            .filter_map(|&ch| samples_ch[ch].last().map(|(t, _)| *t))
            .max();
        if let Some(newest) = newest {
            use super::scope_export::{self as se, Channel, Export};
            let channels = active
                .iter()
                .map(|&ch| Channel {
                    name: labels[ch],
                    color: colors[ch],
                    accel: ch >= 3,
                    samples: samples_ch[ch]
                        .iter()
                        .rev()
                        .map(|(t, v)| {
                            (
                                newest.saturating_duration_since(*t).as_secs_f64() * 1000.0,
                                *v,
                            )
                        })
                        .take_while(|(ms, _)| *ms <= scope_win_ms as f64)
                        .collect(),
                })
                .collect();
            let (shown, safe) = se::local_stamp();
            let name = se::file_safe(&format!("{device} gyro {safe}.png"));
            let export = Export {
                device,
                taken: shown,
                window_ms: scope_win_ms as f64,
                channels,
            };
            let path = crate::overlay::with_overlay_not_topmost(|| {
                rfd::FileDialog::new()
                    .add_filter("PNG image", &["png"])
                    .set_file_name(&name)
                    .save_file()
            });
            if let Some(path) = path {
                let id = export_status_id(_node_id);
                let ctx = ui.ctx().clone();
                ctx.data_mut(|d| {
                    d.insert_temp(
                        id,
                        ExportStatus {
                            busy: true,
                            at: Instant::now(),
                            result: None,
                        },
                    )
                });
                // A tall picture takes a moment to render; off the UI thread.
                std::thread::spawn(move || {
                    let (svg, w, h) = se::build_svg(&export);
                    let result = se::render_png(&svg, w, h)
                        .and_then(|png| std::fs::write(&path, png).map_err(|e| e.to_string()))
                        .map(|_| path);
                    ctx.data_mut(|d| {
                        d.insert_temp(
                            id,
                            ExportStatus {
                                busy: false,
                                at: Instant::now(),
                                result: Some(result),
                            },
                        )
                    });
                    ctx.request_repaint();
                });
            }
        }
    }
}

/// Where a gyro scope's picture export stands (ctx temp, per node).
#[derive(Clone)]
struct ExportStatus {
    busy: bool,
    at: Instant,
    result: Option<Result<std::path::PathBuf, String>>,
}

fn export_status_id(node: NodeId) -> egui::Id {
    egui::Id::new(("cal_scope_export", node))
}

// ── Sticks section ───────────────────────────────────────────────────────────

fn sticks_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    lo: Layout,
    caps: CalCaps,
) {
    let done = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("sticks_calibrated").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    if !section_header(
        ui,
        node_id,
        "Stick Calibration",
        done,
        window_busy(ui, node_id, |s| s.stick.sampling),
    ) {
        return;
    }

    let (raw_lx, raw_ly) = read_vec2(live, dev_id, "left_stick_x", "left_stick_y");
    let (raw_rx, raw_ry) = read_vec2(live, dev_id, "right_stick_x", "right_stick_y");
    // Display = calibrated (offset + per-quadrant scale).
    let lc = read_param_arr::<2>(canvas, node_id, "lstick_center", [0.0; 2]);
    let rc = read_param_arr::<2>(canvas, node_id, "rstick_center", [0.0; 2]);
    let ls = read_param_arr::<RADIAL_N>(canvas, node_id, "lstick_radial", [1.0; RADIAL_N]);
    let rs = read_param_arr::<RADIAL_N>(canvas, node_id, "rstick_radial", [1.0; RADIAL_N]);
    let (lx, ly) = apply_stick_view(raw_lx, raw_ly, lc, ls);
    let (rx, ry) = apply_stick_view(raw_rx, raw_ry, rc, rs);
    // Deadzone applied to the displayed dot only (same math the engine uses
    // on the live signal). Lets the user see exactly where their selected
    // deadzone collapses the dot to center. Each stick has its own: the right
    // stick's `deadzone_r` when set, else the device's `deadzone`.
    let dz_l = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("deadzone").and_then(|v| v.as_f64()))
        .map(|v| v as f32)
        .unwrap_or(0.1)
        .clamp(0.0, 0.5);
    let dz_r = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("deadzone_r").and_then(|v| v.as_f64()))
        .map(|v| (v as f32).clamp(0.0, 0.5))
        .unwrap_or(dz_l);
    let apply_dz = |x: f32, y: f32, dz: f32| -> (f32, f32) {
        if dz <= 0.0 {
            return (x, y);
        }
        let len = (x * x + y * y).sqrt();
        if len < dz {
            (0.0, 0.0)
        } else {
            let s = (len - dz) / (1.0 - dz).max(f32::EPSILON) / len;
            (x * s, y * s)
        }
    };
    let (lx, ly) = apply_dz(lx, ly, dz_l);
    let (rx, ry) = apply_dz(rx, ry, dz_r);

    // Step session.
    let (sampling, l_filled, r_filled, l_cn, r_cn, commit) = ui.ctx().data_mut(|d| {
        let st =
            d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
        // Push to fading trails (in calibrated coordinates).
        push_trail(&mut st.l_trail, [lx, ly]);
        push_trail(&mut st.r_trail, [rx, ry]);
        if st.stick.sampling {
            // Edge tracking uses RAW values so we can compute corrective
            // scales relative to the raw signal space.
            push_edge_sample(&mut st.stick.l_edge, raw_lx, raw_ly);
            push_edge_sample(&mut st.stick.r_edge, raw_rx, raw_ry);
            if (raw_lx * raw_lx + raw_ly * raw_ly).sqrt() < STICK_CENTER_THRESHOLD {
                st.stick.l_center_sum[0] += raw_lx as f64;
                st.stick.l_center_sum[1] += raw_ly as f64;
                st.stick.l_center_n += 1;
            }
            if (raw_rx * raw_rx + raw_ry * raw_ry).sqrt() < STICK_CENTER_THRESHOLD {
                st.stick.r_center_sum[0] += raw_rx as f64;
                st.stick.r_center_sum[1] += raw_ry as f64;
                st.stick.r_center_n += 1;
            }
        }
        let l_filled = filled_buckets(&st.stick.l_edge);
        let r_filled = filled_buckets(&st.stick.r_edge);
        // Absent sticks must not hold the commit hostage. On a one-stick pad
        // the missing side never fills a bucket and never accumulates a rest
        // sample, so requiring both meant calibration could NEVER complete —
        // the button just spun forever with no indication why.
        let l_ok = !caps.left_stick
            || (l_filled >= STICK_MIN_BUCKETS && st.stick.l_center_n >= STICK_CENTER_TARGET_N);
        let r_ok = !caps.right_stick
            || (r_filled >= STICK_MIN_BUCKETS && st.stick.r_center_n >= STICK_CENTER_TARGET_N);
        let commit = st.stick.sampling && l_ok && r_ok;
        (
            st.stick.sampling,
            l_filled,
            r_filled,
            st.stick.l_center_n,
            st.stick.r_center_n,
            commit,
        )
    });

    if commit {
        ui.ctx().data_mut(|d| {
            let st = d.get_temp_mut_or_insert_with::<WindowState>(
                state_id(node_id),
                WindowState::default,
            );
            st.stick.sampling = false;
            let lc_new = [
                (st.stick.l_center_sum[0] / st.stick.l_center_n as f64) as f32,
                (st.stick.l_center_sum[1] / st.stick.l_center_n as f64) as f32,
            ];
            let rc_new = [
                (st.stick.r_center_sum[0] / st.stick.r_center_n as f64) as f32,
                (st.stick.r_center_sum[1] / st.stick.r_center_n as f64) as f32,
            ];
            let ls_new = derive_radial_profile(&st.stick.l_edge, lc_new);
            let rs_new = derive_radial_profile(&st.stick.r_edge, rc_new);
            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                n.params
                    .insert("lstick_center".into(), serde_json::json!(lc_new));
                n.params
                    .insert("rstick_center".into(), serde_json::json!(rc_new));
                n.params
                    .insert("lstick_radial".into(), serde_json::json!(ls_new.to_vec()));
                n.params
                    .insert("rstick_radial".into(), serde_json::json!(rs_new.to_vec()));
                // Clear obsolete legacy keys so they don't shadow new profile.
                n.params.remove("lstick_scale");
                n.params.remove("rstick_scale");
                n.params
                    .insert("sticks_calibrated".into(), Value::Bool(true));
            }
        });
    }

    if sampling {
        ui.ctx().request_repaint();
    }

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(lo.left_w);
            instruct_step(ui, 1, &[(false, "Click "), (true, "Start"), (false, ".")]);
            instruct_step(ui, 2, &[
                (true,  "Rotate"),
                (false, " both sticks "),
                (true,  "slowly"),
                (false, ", tracing the edge fully several times."),
            ]);
            instruct_step(ui, 3, &[
                (false, "Let both sticks fully "),
                (true,  "return to rest"),
                (false, " for ~½ second."),
            ]);
            ui.add_space(6.0);
            instruct_line(ui, &[(false,
                "Calibration commits once the edge is mostly traced and a stable rest \
                 position is observed. The inner ring magnifies the centermost 10% of \
                 deflection so drift is easy to spot.")]);
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if cal_button(ui, if sampling { "Stop" } else { "Start" }).clicked() {
                    ui.ctx().data_mut(|d| {
                        let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                        if sampling {
                            st.stick.sampling = false;
                        } else {
                            st.stick = StickSession { sampling: true, ..Default::default() };
                        }
                    });
                }
                if cal_button(ui, "Reset").clicked() {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("lstick_center".into(), serde_json::json!([0.0_f32, 0.0]));
                        n.params.insert("rstick_center".into(), serde_json::json!([0.0_f32, 0.0]));
                        let ones: Vec<f32> = vec![1.0; RADIAL_N];
                        n.params.insert("lstick_radial".into(), serde_json::json!(ones));
                        n.params.insert("rstick_radial".into(), serde_json::json!(ones));
                        n.params.remove("lstick_scale");
                        n.params.remove("rstick_scale");
                        n.params.insert("sticks_calibrated".into(), Value::Bool(false));
                    }
                }
            });
            // Rebound filter, under the buttons — the device-level
            // `stick_rebound_*` params the engine's `filter_stick_rebound`
            // reads: a stick let go that springs past the centre reads as the
            // centre for this long.
            let (rb_on, rb_ms) = canvas.snarl.get_node(node_id).map(|n| (
                n.params.get("stick_rebound_enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                n.params.get("stick_rebound_ms").and_then(|v| v.as_f64()).map(|v| v as f32)
                    .unwrap_or(flexinput_engine::eval::STICK_REBOUND_MS_DEFAULT),
            )).unwrap_or((false, flexinput_engine::eval::STICK_REBOUND_MS_DEFAULT));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let mut on = rb_on;
                let toggled = ui.checkbox(&mut on, egui::RichText::new("Rebound filter")
                    .size(crate::settings::ui_size(INSTRUCT_SIZE)).color(ORANGE))
                    .on_hover_text("A stick let go from a push springs back fast enough to overshoot\n\
                                    the centre — for a moment it reads as pushed the OTHER way. A flick\n\
                                    stick turns back, a stick → key mapping taps the opposite key.\n\n\
                                    With this on, when a stick springs back to the centre (within ~35 ms\n\
                                    of being held out), whatever lands on the far side for the next\n\
                                    window reads as the centre. For three windows more, the smaller\n\
                                    ringing inside the inner 15% still reads as the centre. Pushing back\n\
                                    out the way you let go passes at once; a real push the other way\n\
                                    passes once the window ends. Steering slowly through the centre is\n\
                                    never filtered.")
                    .changed();
                let mut ms = rb_ms;
                let changed = ui.add_enabled(on, egui::DragValue::new(&mut ms)
                    .speed(1.0)
                    .range(5.0_f32..=150.0)
                    .suffix(" ms"))
                    .on_hover_text("How long after a release the far side is held at the centre.")
                    .changed();
                if toggled || changed {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        n.params.insert("stick_rebound_enabled".into(), Value::Bool(on));
                        n.params.insert("stick_rebound_ms".into(), Value::from(ms.round().clamp(5.0, 150.0) as f64));
                    }
                }
            });
            if sampling {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!(
                    "Edge L {}/{} R {}/{}\nRest L {}/{}  R {}/{}",
                    l_filled, STICK_MIN_BUCKETS, r_filled, STICK_MIN_BUCKETS,
                    l_cn, STICK_CENTER_TARGET_N, r_cn, STICK_CENTER_TARGET_N,
                )).size(INSTRUCT_SIZE).color(ORANGE));
            }
        });
        // The scopes hug the window's right edge, each with its stick's own
        // deadzone under it.
        ui.vertical(|ui| {
            ui.set_width(lo.right_w);
            let l_edge_snap = ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id))
                .map(|s| s.stick.l_edge).unwrap_or([0.0; STICK_BUCKETS]));
            let r_edge_snap = ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id))
                .map(|s| s.stick.r_edge).unwrap_or([0.0; STICK_BUCKETS]));
            let l_trail = ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id))
                .map(|s| s.l_trail.clone()).unwrap_or_default());
            let r_trail = ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id))
                .map(|s| s.r_trail.clone()).unwrap_or_default());
            // A one-stick pad's single slider is the device's deadzone; with
            // two, the right stick's is its own (`deadzone_r`).
            let both = caps.left_stick && caps.right_stick;
            let mut new_l: Option<f32> = None;
            let mut new_r: Option<f32> = None;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = lo.scope_gap;
                // Only draw scopes for sticks the device actually has. A
                // Joy-Con half has one, and the missing scope sat permanently
                // centred — indistinguishable from a dead stick, and the
                // "rotate the stick fully" step could never complete for it.
                if caps.left_stick {
                    ui.vertical(|ui| {
                        ui.set_width(lo.cell_w);
                        stick_scope(ui, lx, ly, &l_trail, &l_edge_snap, lc, ls, lo);
                        ui.add_space(4.0);
                        new_l = deadzone_row(ui, lo.cell_w, dz_l, "left");
                    });
                }
                if caps.right_stick {
                    ui.vertical(|ui| {
                        ui.set_width(lo.cell_w);
                        stick_scope(ui, rx, ry, &r_trail, &r_edge_snap, rc, rs, lo);
                        ui.add_space(4.0);
                        new_r = deadzone_row(ui, lo.cell_w, dz_r, "right");
                    });
                }
            });
            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                if !both {
                    if let Some(v) = new_l.or(new_r) {
                        crate::canvas::viewer::set_both_stick_deadzones(&mut n.params, v);
                    }
                } else {
                    if let Some(v) = new_l {
                        // The right stick keeps the value it had.
                        n.params.insert("deadzone_r".into(), Value::from(dz_r as f64));
                        n.params.insert("deadzone".into(), Value::from(v as f64));
                    }
                    if let Some(v) = new_r {
                        n.params.insert("deadzone_r".into(), Value::from(v as f64));
                    }
                }
            }
        });
    });
}

/// One stick's deadzone under its scope: the device.source's `deadzone` /
/// `deadzone_r`, which the gamepad card's single slider sets both of. Tune it
/// down until the displayed dot stops drifting at rest. Returns the new value
/// when it changed.
fn deadzone_row(ui: &mut egui::Ui, width: f32, dz: f32, side: &str) -> Option<f32> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let label = ui.label(
            egui::RichText::new("Deadzone")
                .size(crate::settings::ui_size(INSTRUCT_SIZE))
                .color(ORANGE),
        );
        // The value box keeps its width; the slider takes what is left.
        let dv_w = 52.0;
        ui.spacing_mut().slider_width = (width - label.rect.width() - dv_w - 2.0 * 6.0).max(24.0);
        let mut v = dz;
        ui.add(
            egui::Slider::new(&mut v, 0.0_f32..=0.5)
                .show_value(false)
                .clamping(egui::SliderClamping::Always),
        )
        .on_hover_text(format!("The {side} stick's deadzone."));
        ui.add_sized(
            [dv_w, ui.spacing().interact_size.y],
            egui::DragValue::new(&mut v)
                .speed(0.005)
                .range(0.0_f32..=0.5)
                .fixed_decimals(3),
        );
        if (v - dz).abs() > f32::EPSILON {
            out = Some(v.clamp(0.0, 0.5));
        }
    });
    out
}

/// Number of buckets in the per-stick radial correction profile, mirrored
/// from the engine constant so the UI writes the right-sized array.
/// Same as STICK_BUCKETS so the edge trace maps 1:1 to the engine profile.
const RADIAL_N: usize = STICK_BUCKETS;

fn apply_stick_view(x: f32, y: f32, center: [f32; 2], radial: [f32; RADIAL_N]) -> (f32, f32) {
    let cx = x - center[0];
    let cy = y - center[1];
    let r = (cx * cx + cy * cy).sqrt();
    if r < 1e-5 {
        return (cx, cy);
    }
    let theta = cy.atan2(cx);
    let norm = (theta / std::f32::consts::TAU + 1.0) % 1.0;
    let fpos = norm * RADIAL_N as f32;
    let i0 = fpos.floor() as usize % RADIAL_N;
    let i1 = (i0 + 1) % RADIAL_N;
    let t = fpos - fpos.floor();
    let s = radial[i0] * (1.0 - t) + radial[i1] * t;
    (cx * s, cy * s)
}

fn push_trail(trail: &mut VecDeque<[f32; 2]>, pt: [f32; 2]) {
    if trail.len() >= STICK_TRAIL_LEN {
        trail.pop_front();
    }
    trail.push_back(pt);
}

fn angle_bucket(x: f32, y: f32) -> Option<usize> {
    let r = (x * x + y * y).sqrt();
    if r < 0.5 {
        return None;
    }
    let theta = y.atan2(x);
    let norm = (theta / std::f32::consts::TAU + 1.0) % 1.0;
    Some(((norm * STICK_BUCKETS as f32) as usize).min(STICK_BUCKETS - 1))
}

fn push_edge_sample(edges: &mut [f32; STICK_BUCKETS], x: f32, y: f32) {
    if let Some(b) = angle_bucket(x, y) {
        let r = (x * x + y * y).sqrt();
        if r > edges[b] {
            edges[b] = r;
        }
    }
}

fn filled_buckets(edges: &[f32; STICK_BUCKETS]) -> usize {
    edges.iter().filter(|&&r| r > 0.6).count()
}

/// Reduce the 72-bucket edge-radius profile (raw stick coords) to a
/// 16-bucket centered-radius profile, then invert each entry so multiplying
/// the centered (x, y) by it brings every angle's edge to ~1.0.
///
/// Each output bucket averages the centered radii of the input buckets that
/// fall within its angular span; empty buckets fall back to a smoothed copy
/// of their neighbours so the profile stays continuous.
fn derive_radial_profile(edges: &[f32; STICK_BUCKETS], center: [f32; 2]) -> [f32; RADIAL_N] {
    // Step 1: rebin each observed (angle, radius) into the centered-angle
    // bucket the engine will look up at runtime. Same bucket count as the
    // input so there's no resolution loss.
    let mut radii: [f32; RADIAL_N] = [0.0; RADIAL_N];
    let mut have: [bool; RADIAL_N] = [false; RADIAL_N];
    for (i, &r) in edges.iter().enumerate() {
        if r <= 0.0 {
            continue;
        }
        let theta_raw = (i as f32 + 0.5) / STICK_BUCKETS as f32 * std::f32::consts::TAU;
        let cx = r * theta_raw.cos() - center[0];
        let cy = r * theta_raw.sin() - center[1];
        let rc = (cx * cx + cy * cy).sqrt();
        if rc <= 0.0 {
            continue;
        }
        let theta_c = cy.atan2(cx);
        let norm = (theta_c / std::f32::consts::TAU + 1.0) % 1.0;
        let bin = ((norm * RADIAL_N as f32) as usize).min(RADIAL_N - 1);
        // Keep the LARGEST radius observed in this bucket so we project the
        // outermost edge to the unit circle. Bulges drive the profile down
        // (scale < 1) so the dot can never overshoot, and dips drive it up
        // so they reach the unit circle.
        if rc > radii[bin] {
            radii[bin] = rc;
            have[bin] = true;
        }
    }
    let smooth = fill_and_smooth_ring(radii, have);
    // Step 4: invert and clamp.
    let mut scale = [1.0_f32; RADIAL_N];
    for i in 0..RADIAL_N {
        if smooth[i] > 0.1 {
            scale[i] = (1.0 / smooth[i]).clamp(0.5, 2.5);
        }
    }
    scale
}

/// Steps 2 and 3 of a radial profile: a ring of radii with the empty buckets
/// filled from the nearest known either side, then lightly smoothed.
fn fill_and_smooth_ring(radii: [f32; RADIAL_N], have: [bool; RADIAL_N]) -> [f32; RADIAL_N] {
    // Step 2: fill empty buckets via nearest-known interpolation around the ring.
    let mut filled: [f32; RADIAL_N] = radii;
    if have.iter().any(|h| *h) {
        for i in 0..RADIAL_N {
            if have[i] {
                continue;
            }
            let mut left_d = 0_usize;
            let mut right_d = 0_usize;
            while !have[(i + RADIAL_N - left_d) % RADIAL_N] && left_d < RADIAL_N {
                left_d += 1;
            }
            while !have[(i + right_d) % RADIAL_N] && right_d < RADIAL_N {
                right_d += 1;
            }
            let l = radii[(i + RADIAL_N - left_d) % RADIAL_N];
            let r = radii[(i + right_d) % RADIAL_N];
            let total = (left_d + right_d).max(1) as f32;
            filled[i] = l * (right_d as f32 / total) + r * (left_d as f32 / total);
        }
    }
    // Step 3: smooth lightly with a 3-tap circular kernel so single-bucket
    // spikes don't make the corrected output discontinuous, but the overall
    // shape is preserved.
    let mut smooth: [f32; RADIAL_N] = [0.0; RADIAL_N];
    for i in 0..RADIAL_N {
        let a = filled[(i + RADIAL_N - 1) % RADIAL_N];
        let b = filled[i];
        let c = filled[(i + 1) % RADIAL_N];
        smooth[i] = 0.25 * a + 0.5 * b + 0.25 * c;
    }
    smooth
}

// ── Orientation-matrix solver ─────────────────────────────────────────────────
//
// Workflow:
//   1. User performs three single-axis rotations (Pitch, Yaw, Roll) and we
//      collect the raw gyro 3-vectors for each.
//   2. `principal_axis()` runs PCA via power-iteration on each sample cloud
//      to recover the dominant chip-frame axis. Sign is picked so the axis
//      points the same way as the mean motion vector (otherwise PCA returns
//      either +v or -v arbitrarily).
//   3. The three recovered axes form the columns of M⁻¹ (chip-frame
//      directions that correspond to body Pitch/Yaw/Roll). We invert to get
//      M (chip → body).
//   4. M is not perfectly orthonormal because the user's rotations weren't
//      pure single-axis motions. `orthonormalize_mat3()` runs modified
//      Gram-Schmidt to snap M to the closest rotation matrix, eliminating
//      shear/scale distortion.

/// Run 3D PCA on a sample cloud via power iteration on the covariance
/// matrix. Returns the unit eigenvector with the largest eigenvalue —
/// i.e. the direction of greatest variance, which corresponds to the
/// physical rotation axis the user actually rotated around.
fn principal_axis(samples: &[[f32; 3]]) -> Option<[f32; 3]> {
    if samples.len() < 16 {
        return None;
    }
    // Subtract mean (we're after axis-of-variance, not direction-of-mean).
    let n = samples.len() as f32;
    let mut mean = [0.0_f32; 3];
    for s in samples {
        for i in 0..3 {
            mean[i] += s[i];
        }
    }
    for i in 0..3 {
        mean[i] /= n;
    }
    // 3×3 covariance, row-major.
    let mut c = [0.0_f32; 9];
    for s in samples {
        let dx = s[0] - mean[0];
        let dy = s[1] - mean[1];
        let dz = s[2] - mean[2];
        c[0] += dx * dx;
        c[1] += dx * dy;
        c[2] += dx * dz;
        c[3] += dy * dx;
        c[4] += dy * dy;
        c[5] += dy * dz;
        c[6] += dz * dx;
        c[7] += dz * dy;
        c[8] += dz * dz;
    }
    for v in c.iter_mut() {
        *v /= n;
    }
    // Power iteration: 32 multiplies are plenty for a 3×3 spread case.
    let mut v = [1.0_f32, 1.0, 1.0];
    for _ in 0..48 {
        let nv = [
            c[0] * v[0] + c[1] * v[1] + c[2] * v[2],
            c[3] * v[0] + c[4] * v[1] + c[5] * v[2],
            c[6] * v[0] + c[7] * v[1] + c[8] * v[2],
        ];
        let m = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
        if m < 1e-9 {
            return None;
        }
        v = [nv[0] / m, nv[1] / m, nv[2] / m];
    }
    // Sign convention: pick the orientation matching the overall mean
    // direction so independent solves don't flip signs randomly.
    let dot = mean[0] * v[0] + mean[1] * v[1] + mean[2] * v[2];
    if dot < 0.0 {
        v = [-v[0], -v[1], -v[2]];
    }
    Some(v)
}

/// Modified Gram-Schmidt orthonormalisation of a row-major 3×3 matrix
/// whose ROWS are the three near-orthogonal body axes recovered from
/// PCA. Returns the cleaned matrix (rows orthonormal, determinant +1).
fn orthonormalize_mat3(m: [f32; 9]) -> [f32; 9] {
    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn sub(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
        [a[0] - k * b[0], a[1] - k * b[1], a[2] - k * b[2]]
    }
    fn norm(a: [f32; 3]) -> [f32; 3] {
        let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-9);
        [a[0] / n, a[1] / n, a[2] / n]
    }
    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    let r0 = norm([m[0], m[1], m[2]]);
    let r1 = sub([m[3], m[4], m[5]], r0, dot([m[3], m[4], m[5]], r0));
    let r1 = norm(r1);
    // Force r2 = r0 × r1 so the matrix has determinant +1.
    let r2 = cross(r0, r1);
    [
        r0[0], r0[1], r0[2], r1[0], r1[1], r1[2], r2[0], r2[1], r2[2],
    ]
}

/// Solve a chip-frame → body-frame rotation matrix from three sample
/// clouds + a mean accel (gravity) reference. Returns None if any cloud
/// is too small or degenerate.
///
/// Two-stage solve:
///   1. PCA on the three gyro clouds recovers the chip-frame direction
///      of each body axis. This is the same as the gyro-only solver, but
///      we get a rough answer that may be off by a few degrees due to
///      hand wobble.
///   2. If we have a usable gravity reference, refine by computing the
///      pre-rotation `R_g` that maps the gyro-derived "down" vector to
///      the canonical body-down (`-Y`). Apply `R_g` to every PCA axis.
///      Gravity gives an absolute reference frame the gyro motions
///      can't, so this reduces tilt error substantially.
///
/// Sample-index convention matches the pin order used elsewhere
/// (Roll=gyro_x, Pitch=gyro_y, Yaw=gyro_z):
///   samples[0] = Roll  cloud → body +X
///   samples[1] = Pitch cloud → body +Y
///   samples[2] = Yaw   cloud → body +Z
fn solve_orient_matrix(
    samples: &[Vec<[f32; 3]>; 3],
    accel_mean: Option<[f32; 3]>,
) -> Option<[f32; 9]> {
    let mut a_roll = principal_axis(&samples[0])?;
    let mut a_pitch = principal_axis(&samples[1])?;
    let mut a_yaw = principal_axis(&samples[2])?;

    // Stage 2: gravity refinement.
    //
    // Body convention (matches crates/devices/src/gyro.rs and
    // engine 3DOF math): gravity is +Z when the controller is held
    // face-up. The chip-frame mean accel IS the body-frame +Z axis
    // expressed in chip coordinates — exactly what we want for the
    // Yaw row of M (Yaw is rotation about +Z).
    //
    // Strategy:
    //   - Override the noisy PCA Yaw axis with the chip-frame gravity
    //     direction (absolute, hand-wobble-immune).
    //   - Sign-align PCA Roll and Pitch against the gyro-mean direction
    //     so they at least face a consistent way.
    //   - Project PCA Roll perpendicular to the new Yaw via Gram-Schmidt
    //     so the basis is orthogonal even if hand motion wasn't.
    //   - Pitch = Yaw × Roll, giving a right-handed orthonormal basis.
    if let Some(g) = accel_mean {
        let g_mag = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        if g_mag > 0.1 {
            let g_chip = [g[0] / g_mag, g[1] / g_mag, g[2] / g_mag];

            // Yaw row of M maps chip-frame g_chip → body +Z. For an
            // orthonormal M, the Yaw ROW equals g_chip itself (since
            // M · g_chip = [0, 0, 1] ⇒ row2 · g_chip = 1 ⇒ row2 = g_chip).
            a_yaw = g_chip;

            // Sign-align PCA Roll/Pitch using the mean of their sample
            // clouds — this is more reliable than relying on PCA's
            // arbitrary sign for back-and-forth motion.
            let mean_of = |s: &[[f32; 3]]| -> [f32; 3] {
                if s.is_empty() {
                    return [0.0; 3];
                }
                let n = s.len() as f32;
                let mut m = [0.0_f32; 3];
                for v in s {
                    m[0] += v[0];
                    m[1] += v[1];
                    m[2] += v[2];
                }
                [m[0] / n, m[1] / n, m[2] / n]
            };
            // Only Roll needs sign-aligning: Pitch is rebuilt below as
            // Yaw × Roll, so its sign is fully determined by the other two.
            let m_roll = mean_of(&samples[0]);
            let dot3 = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            if dot3(a_roll, m_roll) < 0.0 {
                a_roll = [-a_roll[0], -a_roll[1], -a_roll[2]];
            }

            // Gram-Schmidt: make Roll perpendicular to Yaw.
            let d = dot3(a_roll, a_yaw);
            a_roll = [
                a_roll[0] - d * a_yaw[0],
                a_roll[1] - d * a_yaw[1],
                a_roll[2] - d * a_yaw[2],
            ];
            let rn = (a_roll[0] * a_roll[0] + a_roll[1] * a_roll[1] + a_roll[2] * a_roll[2])
                .sqrt()
                .max(1e-9);
            a_roll = [a_roll[0] / rn, a_roll[1] / rn, a_roll[2] / rn];

            // Pitch = Yaw × Roll, ensuring right-handed orthonormal basis.
            // (For body axes Roll=+X, Pitch=+Y, Yaw=+Z, we want
            //  Pitch = Yaw × Roll = +Z × +X = +Y. ✓)
            a_pitch = [
                a_yaw[1] * a_roll[2] - a_yaw[2] * a_roll[1],
                a_yaw[2] * a_roll[0] - a_yaw[0] * a_roll[2],
                a_yaw[0] * a_roll[1] - a_yaw[1] * a_roll[0],
            ];
        }
    }

    // Build M with chip directions as ROWS: M·chip = body.
    let m_chip_to_body = [
        a_roll[0], a_roll[1], a_roll[2], a_pitch[0], a_pitch[1], a_pitch[2], a_yaw[0], a_yaw[1],
        a_yaw[2],
    ];
    Some(orthonormalize_mat3(m_chip_to_body))
}

fn stick_scope(
    ui: &mut egui::Ui,
    x: f32,
    y: f32,
    trail: &VecDeque<[f32; 2]>,
    edges: &[f32; STICK_BUCKETS],
    center: [f32; 2],
    scale: [f32; RADIAL_N],
    lo: Layout,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(lo.cell_w, lo.cell_h), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, crate::settings::tinted_gray(15));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(50)),
        egui::epaint::StrokeKind::Inside,
    );

    let center_p = rect.center();
    let r_outer = (rect.width().min(rect.height()) * 0.5) - 8.0;

    // Outer unit circle.
    painter.circle_stroke(
        center_p,
        r_outer,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(80)),
    );
    // Crosshair through the center (no extra grid lines beyond this).
    painter.line_segment(
        [
            egui::pos2(rect.left() + 8.0, center_p.y),
            egui::pos2(rect.right() - 8.0, center_p.y),
        ],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(45)),
    );
    painter.line_segment(
        [
            egui::pos2(center_p.x, rect.top() + 8.0),
            egui::pos2(center_p.x, rect.bottom() - 8.0),
        ],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(45)),
    );
    // Inner magnified region indicator (40% of outer = 10% deflection display).
    let r_inner_visible = r_outer * 0.4;
    painter.circle_stroke(
        center_p,
        r_inner_visible,
        Stroke::new(1.0_f32, Color32::from_rgb(70, 110, 130)),
    );

    // Edge-trace polyline (already-traced circularity).
    {
        let mut prev: Option<Pos2> = None;
        let mut first: Option<Pos2> = None;
        for (i, &r) in edges.iter().enumerate() {
            if r <= 0.0 {
                prev = None;
                continue;
            }
            let theta = (i as f32 + 0.5) / STICK_BUCKETS as f32 * std::f32::consts::TAU;
            let rx_raw = r * theta.cos();
            let ry_raw = r * theta.sin();
            let (vx, vy) = apply_stick_view(rx_raw, ry_raw, center, scale);
            let p = egui::pos2(
                center_p.x + vx.clamp(-1.05, 1.05) * r_outer,
                center_p.y - vy.clamp(-1.05, 1.05) * r_outer,
            );
            if first.is_none() {
                first = Some(p);
            }
            if let Some(pp) = prev {
                painter.line_segment(
                    [pp, p],
                    Stroke::new(1.6_f32, Color32::from_rgb(80, 200, 100)),
                );
            }
            prev = Some(p);
        }
        // Close the loop if the trace is sufficiently complete.
        if let (Some(a), Some(b)) = (prev, first) {
            if filled_buckets(edges) >= (STICK_BUCKETS * 9 / 10) {
                painter.line_segment(
                    [a, b],
                    Stroke::new(1.6_f32, Color32::from_rgb(80, 200, 100)),
                );
            }
        }
    }

    // Fading trail rendered as a small number of polyline chunks with
    // ramped alpha instead of one circle per sample. Matches the
    // vectorscope module's fading-line look and drops the painter shape
    // count from O(trail) to O(FADE_CHUNKS) per chunk.
    //
    // The display applies a 4× magnification inside the inner deadzone
    // ring (`r_xy < 0.10`). A point that crosses that boundary visually
    // jumps, so we split a chunk whenever the inner/outer zone flips —
    // otherwise the polyline would draw a misleading line connecting
    // the magnified inner point to the un-magnified outer point.
    const FADE_CHUNKS: usize = 10;
    let n = trail.len();
    if n >= 2 {
        // Pre-project and tag each point with its zone (inner/outer).
        let pts: Vec<(egui::Pos2, bool)> = trail
            .iter()
            .map(|p| {
                let r_xy = (p[0] * p[0] + p[1] * p[1]).sqrt();
                let inner = r_xy < 0.10;
                let (dx, dy) = if inner {
                    (p[0] * 4.0, -p[1] * 4.0)
                } else {
                    (p[0], -p[1])
                };
                (
                    egui::pos2(
                        center_p.x + dx.clamp(-1.0, 1.0) * r_outer,
                        center_p.y + dy.clamp(-1.0, 1.0) * r_outer,
                    ),
                    inner,
                )
            })
            .collect();

        let per_chunk = (n / FADE_CHUNKS).max(1);
        for c in 0..FADE_CHUNKS {
            let lo_i = c * per_chunk;
            let hi_i = ((c + 1) * per_chunk + 1).min(pts.len()); // share boundary
            if hi_i <= lo_i + 1 {
                continue;
            }
            let age = c as f32 / (FADE_CHUNKS - 1).max(1) as f32;
            let alpha = (40.0 + age * 160.0) as u8;
            let stroke_color = Color32::from_rgba_unmultiplied(220, 80, 80, alpha);
            // Emit sub-polylines within the chunk, splitting whenever the
            // zone flips so we never draw a line across the inner/outer
            // magnification boundary.
            let mut run: Vec<egui::Pos2> = Vec::new();
            let mut run_zone: Option<bool> = None;
            for &(p, inner) in &pts[lo_i..hi_i] {
                match run_zone {
                    Some(z) if z == inner => run.push(p),
                    _ => {
                        if run.len() >= 2 {
                            painter.line(run.clone(), Stroke::new(1.25_f32, stroke_color));
                        }
                        run.clear();
                        run.push(p);
                        run_zone = Some(inner);
                    }
                }
            }
            if run.len() >= 2 {
                painter.line(run, Stroke::new(1.25_f32, stroke_color));
            }
        }
    }

    // Current dot (large in magnified region, small outside).
    let r_xy = (x * x + y * y).sqrt();
    let (dx, dy, dr) = if r_xy < 0.10 {
        (x * 4.0, -y * 4.0, 6.0)
    } else {
        (x, -y, 4.0)
    };
    let pt = egui::pos2(
        center_p.x + dx.clamp(-1.0, 1.0) * r_outer,
        center_p.y + dy.clamp(-1.0, 1.0) * r_outer,
    );
    painter.circle_filled(pt, dr, Color32::from_rgb(220, 80, 80));
}

// ── Triggers section ─────────────────────────────────────────────────────────

const TRIG_THRESHOLD_DEFAULT: f32 = automap::TRIGGER_DIGITAL_THRESHOLD;

fn triggers_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    lo: Layout,
) {
    let done = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| {
            n.params
                .get("triggers_calibrated")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(false);
    if !section_header(
        ui,
        node_id,
        "Analog Trigger Calibration",
        done,
        window_busy(ui, node_id, |s| s.trig.sampling),
    ) {
        return;
    }

    let raw_l = read_float(live, dev_id, "left_trigger");
    let raw_r = read_float(live, dev_id, "right_trigger");

    // The arc shows raw travel, the range's ends on it as flags.
    let lt_min = read_param_f32(canvas, node_id, "ltrig_min", 0.0);
    let lt_max = read_param_f32(canvas, node_id, "ltrig_max", 1.0);
    let rt_min = read_param_f32(canvas, node_id, "rtrig_min", 0.0);
    let rt_max = read_param_f32(canvas, node_id, "rtrig_max", 1.0);
    let lt_thr = read_param_f32(
        canvas,
        node_id,
        "ltrig_digital_threshold",
        TRIG_THRESHOLD_DEFAULT,
    );
    let rt_thr = read_param_f32(
        canvas,
        node_id,
        "rtrig_digital_threshold",
        TRIG_THRESHOLD_DEFAULT,
    );
    let hysteresis = read_param_f32(
        canvas,
        node_id,
        "trig_hysteresis",
        automap::TRIGGER_HYSTERESIS,
    );
    let debounce_ms = read_param_f32(
        canvas,
        node_id,
        "trig_debounce_ms",
        automap::TRIGGER_DEBOUNCE_MS,
    )
    .max(automap::TRIGGER_DEBOUNCE_MS);

    // A pad with adaptive triggers (a DualSense, natively) also gets each
    // trigger's default effect, beside its arc.
    let has_inlet = |pin: &str| {
        canvas
            .snarl
            .get_node(node_id)
            .and_then(|n| {
                n.params
                    .get("input_pin_ids")
                    .and_then(|v| v.as_array())
                    .cloned()
            })
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(pin)))
    };
    let adaptive = [has_inlet("trigger_l_mode"), has_inlet("trigger_r_mode")];

    // The trigger click, placed relative to the yellow pin, on any pad with
    // something to play it on.
    let actuator = trigger_click_actuator(canvas, node_id, dev_id);
    let has_click = actuator.is_some();
    let mut click_on = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("trig_click_on").and_then(|v| v.as_bool()))
        .unwrap_or(false);

    // Step session: track min/max + tally top/bottom 1% for jitter-aware bounds.
    let sampling = ui.ctx().data_mut(|d| {
        let st =
            d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
        if st.trig.sampling {
            if !st.trig.seen {
                st.trig.l_min_obs = raw_l;
                st.trig.l_max_obs = raw_l;
                st.trig.r_min_obs = raw_r;
                st.trig.r_max_obs = raw_r;
                st.trig.seen = true;
            } else {
                if raw_l < st.trig.l_min_obs {
                    st.trig.l_min_obs = raw_l;
                }
                if raw_l > st.trig.l_max_obs {
                    st.trig.l_max_obs = raw_l;
                }
                if raw_r < st.trig.r_min_obs {
                    st.trig.r_min_obs = raw_r;
                }
                if raw_r > st.trig.r_max_obs {
                    st.trig.r_max_obs = raw_r;
                }
                // Top-1% tally: any sample within 1% of the current max contributes.
                let l_top = st.trig.l_max_obs - 0.01;
                let r_top = st.trig.r_max_obs - 0.01;
                if raw_l >= l_top {
                    st.trig.l_max_top_sum += raw_l as f64;
                    st.trig.l_max_top_n += 1;
                }
                if raw_r >= r_top {
                    st.trig.r_max_top_sum += raw_r as f64;
                    st.trig.r_max_top_n += 1;
                }
                let l_bot = st.trig.l_min_obs + 0.01;
                let r_bot = st.trig.r_min_obs + 0.01;
                if raw_l <= l_bot {
                    st.trig.l_min_bot_sum += raw_l as f64;
                    st.trig.l_min_bot_n += 1;
                }
                if raw_r <= r_bot {
                    st.trig.r_min_bot_sum += raw_r as f64;
                    st.trig.r_min_bot_n += 1;
                }
            }
        }
        st.trig.sampling
    });

    if sampling {
        ui.ctx().request_repaint();
    }

    // The trigger click's checkbox goes under the trigger arcs instead of under
    // the text when that leaves the section shorter, by last frame's heights: the
    // text column without it, the arcs without it, and its own.
    let place_id = egui::Id::new(("trig_click_place", node_id));
    let (text_h, arcs_h, click_h, was_under_arcs) = ui
        .ctx()
        .data(|d| d.get_temp::<(f32, f32, f32, bool)>(place_id))
        .unwrap_or_default();
    let beside = (text_h + click_h).max(arcs_h);
    let under = text_h.max(arcs_h + click_h);
    // A few points either way before it moves, so it doesn't flick back and forth.
    let under_arcs = if was_under_arcs {
        under <= beside + 4.0
    } else {
        under + 4.0 < beside
    };
    let click_part = |ui: &mut egui::Ui, canvas: &mut Canvas, click_on: &mut bool| {
        let top = ui.min_rect().bottom();
        if let Some(actuator) = actuator {
            ui.add_space(8.0);
            trigger_click_checkbox(ui, canvas, node_id, dev_id, actuator, click_on);
            if *click_on {
                ui.add_space(4.0);
                instruct_line(ui, &[(false,
                    "Drag the cyan pin to set where each trigger clicks. It moves along with the \
                     yellow pin, and Release plays as the trigger comes back past it.")]);
            }
        }
        ui.min_rect().bottom() - top
    };
    let (mut new_text_h, mut new_arcs_h, mut new_click_h) = (0.0, 0.0, 0.0);

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(lo.left_w);
            let top = ui.min_rect().top();
            instruct_line(ui, &[
                (true,  "Depress"),
                (false, " and then "),
                (true,  "fully press"),
                (false, " on each trigger "),
                (true,  "twice"),
                (false, " to establish full working range."),
            ]);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if cal_button(ui, if sampling { "Stop & save" } else { "Start" }).clicked() {
                    if sampling {
                        let snap = ui.ctx().data_mut(|d| {
                            let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                            st.trig.sampling = false;
                            st.trig.clone()
                        });
                        if snap.seen {
                            let (l_min_c, l_max_c) = debias_range(
                                snap.l_min_obs, snap.l_max_obs,
                                snap.l_min_bot_sum, snap.l_min_bot_n,
                                snap.l_max_top_sum, snap.l_max_top_n,
                            );
                            let (r_min_c, r_max_c) = debias_range(
                                snap.r_min_obs, snap.r_max_obs,
                                snap.r_min_bot_sum, snap.r_min_bot_n,
                                snap.r_max_top_sum, snap.r_max_top_n,
                            );
                            if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                                keep_trigger_points(&mut n.params, "l", (lt_min, lt_max), (l_min_c, l_max_c));
                                keep_trigger_points(&mut n.params, "r", (rt_min, rt_max), (r_min_c, r_max_c));
                                n.params.insert("ltrig_min".into(), serde_json::json!(l_min_c));
                                n.params.insert("ltrig_max".into(), serde_json::json!(l_max_c));
                                n.params.insert("rtrig_min".into(), serde_json::json!(r_min_c));
                                n.params.insert("rtrig_max".into(), serde_json::json!(r_max_c));
                                n.params.insert("triggers_calibrated".into(), Value::Bool(true));
                            }
                        }
                    } else {
                        ui.ctx().data_mut(|d| {
                            let st = d.get_temp_mut_or_insert_with::<WindowState>(state_id(node_id), WindowState::default);
                            st.trig = TriggerSession { sampling: true, ..Default::default() };
                        });
                    }
                }
                if cal_button(ui, "Reset").clicked() {
                    if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                        keep_trigger_points(&mut n.params, "l", (lt_min, lt_max), (0.0, 1.0));
                        keep_trigger_points(&mut n.params, "r", (rt_min, rt_max), (0.0, 1.0));
                        n.params.insert("ltrig_min".into(), serde_json::json!(0.0_f32));
                        n.params.insert("ltrig_max".into(), serde_json::json!(1.0_f32));
                        n.params.insert("rtrig_min".into(), serde_json::json!(0.0_f32));
                        n.params.insert("rtrig_max".into(), serde_json::json!(1.0_f32));
                        n.params.insert("triggers_calibrated".into(), Value::Bool(false));
                    }
                }
            });
            if sampling {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!(
                    "L [{:.3}..{:.3}]   R [{:.3}..{:.3}]",
                    ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id)).map(|s| s.trig.l_min_obs).unwrap_or(0.0)),
                    ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id)).map(|s| s.trig.l_max_obs).unwrap_or(0.0)),
                    ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id)).map(|s| s.trig.r_min_obs).unwrap_or(0.0)),
                    ui.ctx().data(|d| d.get_temp::<WindowState>(state_id(node_id)).map(|s| s.trig.r_max_obs).unwrap_or(0.0)),
                )).size(INSTRUCT_SIZE).color(ORANGE));
            }
            ui.add_space(10.0);
            instruct_line(ui, &[(false,
                "Drag the yellow pin to set the Digital output threshold for each trigger.")]);
            // Only the source's "Digital triggers" puts the pad's digital button
            // there (`device_cal`); without it the backend's own point stands.
            let digital_on = canvas.snarl.get_node(node_id)
                .and_then(|n| n.params.get("digital_triggers").and_then(|v| v.as_bool()))
                .unwrap_or(false);
            if !digital_on {
                ui.add_space(4.0);
                instruct_line(ui, &[
                    (false, "It takes effect with "),
                    (true, "Digital triggers"),
                    (false, " on in this pad's node. Until then its digital button presses where \
                             the pad itself decides, which may not be the yellow pin. Gamepad \
                             navigation presses at the yellow pin either way."),
                ]);
            }
            ui.add_space(6.0);
            let mut pct = hysteresis * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=20.0).step_by(0.5).fixed_decimals(1).suffix("%")
                    .text("Hysteresis"))
                .on_hover_text("A band around the digital trigger's point and the click's, as a share \
                    of the trigger's full travel, however narrow its range, shown faint on the arc. \
                    A pull from rest presses at the \
                    point. Once down, a trigger lets go under the band's bottom, and if it hasn't \
                    gone back to rest, presses again only past its top, so an unsteady pull at the \
                    point doesn't flicker it. Near either end the band shifts to stay its full \
                    width inside the travel.")
                .changed()
            {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("trig_hysteresis".into(), serde_json::json!(pct / 100.0));
                }
            }
            let mut ms = debounce_ms;
            if ui.add(egui::Slider::new(&mut ms, automap::TRIGGER_DEBOUNCE_MS..=50.0).step_by(1.0).suffix(" ms")
                    .text("Debounce"))
                .on_hover_text("How long a trigger has to stay past an edge before it counts, for \
                    the digital trigger and the click: under the band before it lets go, and, for a \
                    point where the band reaches rest, off rest before it presses. A shorter dip or \
                    blip is jitter. Wherever the band has room under the point, the press stays \
                    instant.")
                .changed()
            {
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    n.params.insert("trig_debounce_ms".into(), serde_json::json!(ms));
                }
            }
            if adaptive.iter().any(|&a| a) {
                ui.add_space(8.0);
                instruct_line(ui, &[
                    (false, "Pick each trigger's "),
                    (true,  "default effect"),
                    (false, ": it holds only while nothing else drives that trigger — \
                             no game effects, no module."),
                ]);
            }
            new_text_h = ui.min_rect().bottom() - top;
            if !under_arcs {
                new_click_h = click_part(ui, canvas, &mut click_on);
            }
        });
        ui.vertical(|ui| {
            let top = ui.min_rect().top();
            let arcs = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut fx_l = adaptive[0].then(|| read_trigger_effect(canvas, node_id, "l"));
                let mut fx_r = adaptive[1].then(|| read_trigger_effect(canvas, node_id, "r"));
                // Each trigger widget sits under the matching vectorscope. With
                // effect controls it spans the whole cell, the arc on its right and
                // the controls in the room the half-circle leaves on its left;
                // without, it is a square centered on the vectorscope's axis:
                // [pad-left] [widget] [pad-right], so the cells remain `lo.cell_w`
                // wide and line up with the vectorscopes above.
                let wide = fx_l.is_some() || fx_r.is_some() || has_click;
                let pad = if wide { 0.0 } else { ((lo.cell_w - lo.trig_w) * 0.5).max(0.0) };
                ui.add_space(pad);
                let click = |side| actuator.map(|a| read_trigger_click(canvas, node_id, side, a, click_on));
                let new_l = trigger_widget(ui, "L", raw_l, lt_thr, hysteresis, click("l"), lt_min, lt_max, lo, wide, fx_l.as_mut());
                ui.add_space(pad + lo.scope_gap + pad);
                let new_r = trigger_widget(ui, "R", raw_r, rt_thr, hysteresis, click("r"), rt_min, rt_max, lo, wide, fx_r.as_mut());
                if new_l.effect_changed { if let Some(fx) = &fx_l { write_trigger_effect(canvas, node_id, "l", fx); } }
                if new_r.effect_changed { if let Some(fx) = &fx_r { write_trigger_effect(canvas, node_id, "r", fx); } }
                if let Some(a) = actuator {
                    // A range flag moves both pins at once: the click's offset is from
                    // the digital point as it now stands.
                    write_trigger_click(canvas, node_id, "l", a, &new_l, new_l.threshold.unwrap_or(lt_thr));
                    write_trigger_click(canvas, node_id, "r", a, &new_r, new_r.threshold.unwrap_or(rt_thr));
                }
                if let Some(n) = canvas.snarl.get_node_mut(node_id) {
                    if let Some(t) = new_l.threshold { n.params.insert("ltrig_digital_threshold".into(), serde_json::json!(t)); }
                    if let Some(v) = new_l.range_min { n.params.insert("ltrig_min".into(), serde_json::json!(v)); }
                    if let Some(v) = new_l.range_max { n.params.insert("ltrig_max".into(), serde_json::json!(v)); }
                    if new_l.reset_threshold { n.params.insert("ltrig_digital_threshold".into(), serde_json::json!(TRIG_THRESHOLD_DEFAULT)); }
                    if new_r.reset_threshold { n.params.insert("rtrig_digital_threshold".into(), serde_json::json!(TRIG_THRESHOLD_DEFAULT)); }
                    if let Some(t) = new_r.threshold { n.params.insert("rtrig_digital_threshold".into(), serde_json::json!(t)); }
                    if let Some(v) = new_r.range_min { n.params.insert("rtrig_min".into(), serde_json::json!(v)); }
                    if let Some(v) = new_r.range_max { n.params.insert("rtrig_max".into(), serde_json::json!(v)); }
                }
            });
            new_arcs_h = ui.min_rect().bottom() - top;
            if under_arcs {
                // As wide as the arcs, its text wrapping there.
                ui.set_max_width(arcs.response.rect.width());
                new_click_h = click_part(ui, canvas, &mut click_on);
            }
        });
    });
    ui.ctx()
        .data_mut(|d| d.insert_temp(place_id, (new_text_h, new_arcs_h, new_click_h, under_arcs)));
}

/// Trigger clicks on a pad whose triggers this window doesn't calibrate: digital
/// ones (a Switch Pro's ZL / ZR) click as they are pressed, and a pad known only
/// through SDL clicks at the default digital point.
fn trigger_haptics_section(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    live: &LiveSignals,
    lo: Layout,
    actuator: automap::ClickActuator,
) {
    let outputs = canvas
        .snarl
        .get_node(node_id)
        .map(node_pin_ids)
        .unwrap_or_default();
    let sides: Vec<(&str, &str, [&str; 2])> = [
        ("L", "l", ["left_trigger", "btn_lt_dig"]),
        ("R", "r", ["right_trigger", "btn_rt_dig"]),
    ]
    .into_iter()
    .filter(|(_, _, pins)| outputs.iter().any(|p| pins.contains(&p.as_str())))
    .collect();
    if sides.is_empty() || !section_header(ui, node_id, "Trigger Haptics", false, false) {
        return;
    }
    let mut click_on = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| n.params.get("trig_click_on").and_then(|v| v.as_bool()))
        .unwrap_or(false);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(lo.left_w);
            instruct_line(
                ui,
                &[
                    (false, "Play a click as each trigger is "),
                    (true, "pressed"),
                    (false, " and, under Release, as it "),
                    (true, "lets go"),
                    (false, "."),
                ],
            );
            ui.add_space(8.0);
            trigger_click_checkbox(ui, canvas, node_id, dev_id, actuator, &mut click_on);
        });
        if !click_on {
            return;
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (i, (label, side, pins)) in sides.iter().enumerate() {
                if i > 0 {
                    ui.add_space(lo.scope_gap);
                }
                let click = read_trigger_click(canvas, node_id, side, actuator, click_on);
                // Tabs, then the press's name, reset and four sliders.
                let body_h = FX_ROW_H
                    + FX_ROW_GAP
                    + 2.0
                    + ui.text_style_height(&egui::TextStyle::Small)
                    + FX_ROW_GAP
                    + ui.spacing().interact_size.y
                    + 4.0 * (FX_ROW_H + 2.0 * FX_ROW_GAP);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(lo.cell_w, body_h + 12.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, 4.0, crate::settings::tinted_gray(15));
                painter.rect_stroke(
                    rect,
                    4.0,
                    Stroke::new(1.0_f32, crate::settings::tinted_gray(50)),
                    egui::epaint::StrokeKind::Inside,
                );
                // The trigger's name, lit while it is held.
                let held = pins.iter().any(|p| read_float(live, dev_id, p) > 0.5);
                painter.text(
                    rect.right_top() + egui::vec2(-10.0, 6.0),
                    egui::Align2::RIGHT_TOP,
                    *label,
                    crate::settings::ui_font(22.0),
                    if held {
                        ORANGE
                    } else {
                        crate::settings::tinted_gray(80)
                    },
                );
                let body = egui::Rect::from_min_size(
                    rect.min + egui::vec2(8.0, 6.0),
                    egui::vec2((lo.cell_w - 48.0).max(FX_MIN_W), body_h),
                );
                let mut edit = TriggerWidgetEdit::default();
                trigger_side_panel(ui, body, label, None, Some(click), false, &mut edit);
                write_trigger_click(canvas, node_id, side, actuator, &edit, 0.0);
            }
        });
    });
}

/// A point on a trigger's calibrated range (0–1 of `from`) carried onto the
/// range `to`, keeping its raw distance from whichever end it sat nearer: that
/// end takes it along as it moves, and the other pushes it only on reaching it.
/// Where the range leaves it no room, it sits at the end.
fn keep_trigger_point(t: f32, (mn0, mx0): (f32, f32), (mn1, mx1): (f32, f32)) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let span0 = mx0 - mn0;
    let raw = if t <= 0.5 {
        mn1 + t * span0
    } else {
        mx1 - (1.0 - t) * span0
    };
    ((raw - mn1) / (mx1 - mn1).max(1e-4)).clamp(0.0, 1.0)
}

/// A trigger's digital point and click point, as the device node holds them,
/// kept where they sit on the pad as its range goes from `from` to `to` (see
/// [`keep_trigger_point`]).
fn keep_trigger_points(
    params: &mut HashMap<String, Value>,
    side: &str,
    from: (f32, f32),
    to: (f32, f32),
) {
    let (thr_key, off_key) = (
        format!("{side}trig_digital_threshold"),
        format!("{side}trig_click_offset"),
    );
    let get = |key: &str, default: f32| {
        params
            .get(key)
            .and_then(|v| v.as_f64())
            .map_or(default, |v| v as f32)
    };
    let t = get(&thr_key, TRIG_THRESHOLD_DEFAULT);
    let click = (t + get(&off_key, 0.0)).clamp(0.0, 1.0);
    let (t1, click1) = (
        keep_trigger_point(t, from, to),
        keep_trigger_point(click, from, to),
    );
    params.insert(thr_key, serde_json::json!(t1));
    params.insert(off_key, serde_json::json!(click1 - t1));
}

/// Jitter-aware range debias + quantization.
///
/// - max → snap to mean of top-1% samples, then subtract a small margin
///   (TRIG_JITTER_MARGIN_STEPS × LSB) so post-press impact noise can't
///   cause the normalised output to chatter just below 1.0.
/// - min → analogously: mean of bottom-1% + small margin.
/// - both → quantize to the device's LSB grid.
fn debias_range(
    raw_min: f32,
    raw_max: f32,
    bot_sum: f64,
    bot_n: u32,
    top_sum: f64,
    top_n: u32,
) -> (f32, f32) {
    let mut mn = if bot_n > 0 {
        (bot_sum / bot_n as f64) as f32
    } else {
        raw_min
    };
    let mut mx = if top_n > 0 {
        (top_sum / top_n as f64) as f32
    } else {
        raw_max
    };
    let margin = TRIG_QUANTIZE * TRIG_JITTER_MARGIN_STEPS;
    mn += margin;
    mx -= margin;
    if mx <= mn {
        mx = mn + TRIG_QUANTIZE;
    }
    let mn_q = (mn / TRIG_QUANTIZE).round() * TRIG_QUANTIZE;
    let mx_q = (mx / TRIG_QUANTIZE).round() * TRIG_QUANTIZE;
    (mn_q.clamp(0.0, 1.0), mx_q.clamp(0.0, 1.0))
}

/// Updates returned by `trigger_widget` for the current frame. Any field
/// may be `Some` if the user dragged/clicked that pin.
#[derive(Default)]
struct TriggerWidgetEdit {
    threshold: Option<f32>,
    /// Where the trigger click pin was dragged to, on the same scale as `threshold`.
    click: Option<f32>,
    /// The press's click, then the release's.
    edges: [ClickEdgeEdit; 2],
    press_on: Option<bool>,
    release_on: Option<bool>,
    reset_threshold: bool,
    range_min: Option<f32>,
    range_max: Option<f32>,
    /// The default effect's mode or a number changed (written back by the caller).
    effect_changed: bool,
}

/// One edge of a trigger's click as the device node holds it (see
/// `feedback::apply_trigger_click`, which reads the same keys and defaults).
#[derive(Clone, Copy)]
struct ClickEdge {
    gain_db: f32,
    hz: f32,
    ms: f32,
    soft: f32,
}

/// What changed in one edge this frame; `reset` puts its shape back.
#[derive(Default)]
struct ClickEdgeEdit {
    gain_db: Option<f32>,
    hz: Option<f32>,
    ms: Option<f32>,
    soft: Option<f32>,
    reset: bool,
}

/// One trigger's click, for its box.
#[derive(Clone, Copy)]
struct TriggerClickEdit {
    on: bool,
    /// From the digital threshold, on the same scale.
    offset: f32,
    actuator: automap::ClickActuator,
    press_on: bool,
    press: ClickEdge,
    release_on: bool,
    release: ClickEdge,
}

impl TriggerClickEdit {
    /// Whether this trigger plays anything: the click on, and its press or
    /// release with it.
    fn plays(&self) -> bool {
        self.on && (self.press_on || self.release_on)
    }
}

/// Which edge of a click, as its params name it: `{side}trig_{edge}_…`.
const CLICK_EDGES: [&str; 2] = ["click", "release"];

/// What plays this pad's trigger clicks, if it can play one at all. A Joy-Con 2
/// declares HD pins its backend doesn't encode yet, so it gets none.
fn trigger_click_actuator(
    canvas: &Canvas,
    node_id: NodeId,
    dev_id: &str,
) -> Option<automap::ClickActuator> {
    if crate::canvas::remapper_icons::phys_pad_slug(dev_id)
        .is_some_and(|s| s.starts_with("joycon2"))
    {
        return None;
    }
    let pins = canvas
        .snarl
        .get_node(node_id)
        .and_then(|n| {
            n.params
                .get("input_pin_ids")
                .and_then(|v| v.as_array())
                .cloned()
        })
        .unwrap_or_default();
    automap::click_actuator(pins.iter().filter_map(|v| v.as_str()))
}

fn read_trigger_click(
    canvas: &Canvas,
    node_id: NodeId,
    side: &str,
    actuator: automap::ClickActuator,
    on: bool,
) -> TriggerClickEdit {
    let edge = |edge: &str| {
        let num = |field: &str, default: f32| {
            read_param_f32(
                canvas,
                node_id,
                &format!("{side}trig_{edge}_{field}"),
                default,
            )
        };
        ClickEdge {
            gain_db: num(
                "gain_db",
                if edge == "release" {
                    automap::TRIGGER_RELEASE_DB
                } else {
                    automap::TRIGGER_CLICK_DB
                },
            ),
            hz: num("hz", automap::TRIGGER_CLICK_HZ),
            ms: num("ms", actuator.default_ms()),
            soft: num("soft", 0.0),
        }
    };
    let flag = |key: &str, default: bool| {
        canvas
            .snarl
            .get_node(node_id)
            .and_then(|n| {
                n.params
                    .get(&format!("{side}{key}"))
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(default)
    };
    TriggerClickEdit {
        on,
        offset: read_param_f32(canvas, node_id, &format!("{side}trig_click_offset"), 0.0),
        actuator,
        press_on: flag("trig_press_on", true),
        press: edge("click"),
        release_on: flag("trig_release_on", false),
        release: edge("release"),
    }
}

/// Writes back what a trigger's box changed in its click. `threshold` is the
/// yellow pin's before this frame, which the cyan pin's offset is from.
fn write_trigger_click(
    canvas: &mut Canvas,
    node_id: NodeId,
    side: &str,
    actuator: automap::ClickActuator,
    edit: &TriggerWidgetEdit,
    threshold: f32,
) {
    let Some(n) = canvas.snarl.get_node_mut(node_id) else {
        return;
    };
    let mut put = |key: String, v: Value| {
        n.params.insert(key, v);
    };
    if let Some(t) = edit.click {
        put(
            format!("{side}trig_click_offset"),
            serde_json::json!(t - threshold),
        );
    }
    if let Some(on) = edit.press_on {
        put(format!("{side}trig_press_on"), Value::Bool(on));
    }
    if let Some(on) = edit.release_on {
        put(format!("{side}trig_release_on"), Value::Bool(on));
    }
    for (edge, e) in CLICK_EDGES.iter().zip(&edit.edges) {
        let key = |field: &str| format!("{side}trig_{edge}_{field}");
        for (field, v) in [
            ("gain_db", e.gain_db),
            ("hz", e.hz),
            ("ms", e.ms),
            ("soft", e.soft),
        ] {
            if let Some(v) = v {
                put(key(field), serde_json::json!(v));
            }
        }
        if e.reset {
            if *edge == "click" {
                put(
                    format!("{side}trig_click_offset"),
                    serde_json::json!(0.0_f32),
                );
            }
            put(key("hz"), serde_json::json!(automap::TRIGGER_CLICK_HZ));
            put(key("ms"), serde_json::json!(actuator.default_ms()));
            put(key("soft"), serde_json::json!(0.0_f32));
        }
    }
}

/// The checkbox that turns a pad's trigger clicks on, told what plays them.
fn trigger_click_checkbox(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    node_id: NodeId,
    dev_id: &str,
    actuator: automap::ClickActuator,
    on: &mut bool,
) {
    use automap::ClickActuator;
    let hover = match actuator {
        ClickActuator::Own => {
            "FlexInput plays a click on the grip motor as the trigger passes the \
            cyan pin. While this is on, the pad's own full-pull point is out of reach, so Steam's \
            click stays quiet, and so does anything bound to Full Pull in Steam Input."
        }
        ClickActuator::Hd
            if crate::canvas::remapper_icons::phys_pad_slug(dev_id) == Some("dualsense") =>
        {
            "FlexInput plays a click on the haptics of the trigger's side, on top of the game's. \
            Over Bluetooth a DualSense has no audio for them, so it plays on the rumble it \
            emulates there, with no pitch."
        }
        ClickActuator::Hd => {
            "FlexInput plays a click on the haptics of the trigger's side, on top \
            of the game's."
        }
        ClickActuator::Switch => {
            "FlexInput plays a click on the HD rumble of the trigger's side, on \
            top of the game's, at a pitch from 82 to 1253 Hz. A click shorter than 35 ms isn't \
            played reliably, so none is."
        }
        ClickActuator::Rumble => {
            "FlexInput plays a pulse on the rumble motor of the trigger's side, \
            on top of the game's. A motor has no pitch, so only strength and length apply."
        }
    };
    let toggled = ui
        .checkbox(
            on,
            egui::RichText::new("Trigger click").size(crate::settings::ui_size(INSTRUCT_SIZE)),
        )
        .on_hover_text(hover)
        .changed();
    if toggled {
        if let Some(n) = canvas.snarl.get_node_mut(node_id) {
            n.params.insert("trig_click_on".into(), Value::Bool(*on));
        }
    }
}

const DIGITAL_LABEL_COLOR: Color32 = Color32::from_rgb(240, 220, 60);
const HAPTICS_LABEL_COLOR: Color32 = Color32::from_rgb(90, 220, 230);

/// A tab of the controls beside a trigger.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TriggerTab {
    Effect,
    Press,
    Release,
}

/// The controls beside a trigger, inside `rect`: its default adaptive effect and
/// its click on press and on release, a tab each where there's more than one.
/// `point` shows the yellow pin's name and reset, for a box with an arc.
fn trigger_side_panel(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    effect: Option<&mut TriggerEffect>,
    click: Option<TriggerClickEdit>,
    point: bool,
    out: &mut TriggerWidgetEdit,
) {
    let mut tabs = Vec::new();
    if effect.is_some() {
        tabs.push(TriggerTab::Effect);
    }
    if click.is_some_and(|c| c.on) {
        tabs.extend([TriggerTab::Press, TriggerTab::Release]);
    }
    let tab_id = ui.id().with(("trig_tab", label));
    let mut tab = ui
        .ctx()
        .data(|d| d.get_temp::<TriggerTab>(tab_id))
        .filter(|t| tabs.contains(t))
        .or(tabs.first().copied())
        .unwrap_or(TriggerTab::Press);
    let mut body = rect;
    if tabs.len() > 1 {
        let row = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), FX_ROW_H));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 4.0;
        for t in &tabs {
            let name = match t {
                TriggerTab::Effect => "Effect",
                TriggerTab::Press => "Press",
                TriggerTab::Release => "Release",
            };
            if child
                .selectable_label(tab == *t, egui::RichText::new(name).small())
                .clicked()
            {
                tab = *t;
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(tab_id, tab));
        body.min.y += FX_ROW_H + FX_ROW_GAP + 2.0;
    }
    match (tab, effect, click) {
        (TriggerTab::Effect, Some(fx), _) => {
            out.effect_changed = trigger_effect_controls(ui, body, label, fx)
        }
        (TriggerTab::Release, _, Some(c)) => trigger_release_controls(ui, body, label, c, out),
        (_, _, Some(c)) => trigger_click_controls(ui, body, label, c, point, out),
        (_, Some(fx), None) => out.effect_changed = trigger_effect_controls(ui, body, label, fx),
        _ => {}
    }
}

/// A trigger's digital point, where it has one, and its press click, inside
/// `rect`, each named in its pin's colour.
fn trigger_click_controls(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    click: TriggerClickEdit,
    point: bool,
    out: &mut TriggerWidgetEdit,
) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = FX_ROW_GAP;
    let reset = |ui: &mut egui::Ui| {
        ui.add(egui::Button::new(egui::RichText::new("Reset").small()))
            .clicked()
    };

    if point {
        ui.label(
            egui::RichText::new("Digital trigger")
                .small()
                .color(DIGITAL_LABEL_COLOR),
        );
        out.reset_threshold = reset(ui);
        ui.add_space(6.0);
    }
    if !click.on {
        return;
    }
    let name = if !point || (click.offset * 100.0).round() == 0.0 {
        "Haptics".to_string()
    } else {
        format!("Haptics {:+.0}%", click.offset * 100.0)
    };
    let mut on = click.press_on;
    if ui
        .checkbox(
            &mut on,
            egui::RichText::new(name).small().color(HAPTICS_LABEL_COLOR),
        )
        .on_hover_text(
            "Click as the trigger passes the point. Off, this trigger plays only its \
            release, if that's on.",
        )
        .changed()
    {
        out.press_on = Some(on);
    }
    out.edges[0].reset = reset(ui);
    ui.push_id((label, "press"), |ui| {
        ui.add_enabled_ui(on, |ui| {
            click_edge_faders(
                ui,
                rect.width(),
                click.actuator,
                click.press,
                &mut out.edges[0],
            );
        });
    });
}

/// A trigger's release click, inside `rect`.
fn trigger_release_controls(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    click: TriggerClickEdit,
    out: &mut TriggerWidgetEdit,
) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = FX_ROW_GAP;
    let mut on = click.release_on;
    if ui
        .checkbox(
            &mut on,
            egui::RichText::new("On release")
                .small()
                .color(HAPTICS_LABEL_COLOR),
        )
        .on_hover_text(
            "Also click as the trigger comes back past the point, with a feel of its own.",
        )
        .changed()
    {
        out.release_on = Some(on);
    }
    out.edges[1].reset = ui
        .add(egui::Button::new(egui::RichText::new("Reset").small()))
        .clicked();
    ui.push_id((label, "release"), |ui| {
        ui.add_enabled_ui(on, |ui| {
            click_edge_faders(
                ui,
                rect.width(),
                click.actuator,
                click.release,
                &mut out.edges[1],
            );
        });
    });
}

/// One edge's strength and, where the pad can play them, its pitch and softness,
/// and its length, as faders like the adaptive effect's numbers.
fn click_edge_faders(
    ui: &mut egui::Ui,
    width: f32,
    actuator: automap::ClickActuator,
    edge: ClickEdge,
    out: &mut ClickEdgeEdit,
) {
    use automap::ClickActuator;
    // The Steam Controller's tone takes a boost; elsewhere 0 dB is the actuator's full.
    let (gain_range, gain_hover) = match actuator {
        ClickActuator::Own => (-18.0..=12.0, "How hard this trigger clicks."),
        // A Switch Pro's quietest step is about −40 dB of its full.
        ClickActuator::Switch => (
            -40.0..=0.0,
            "How hard this trigger clicks: 0 dB is the actuator's full strength.",
        ),
        _ => (
            -24.0..=0.0,
            "How hard this trigger clicks: 0 dB is the actuator's full strength.",
        ),
    };
    out.gain_db = value_fader(
        ui,
        width,
        "Strength",
        edge.gain_db,
        gain_range,
        false,
        1.0,
        |v| format!("{v:.0} dB"),
        gain_hover,
    );
    // What the pad can play: a pitch, how short, and a fade.
    let (pitches, lengths, fades) = match actuator {
        ClickActuator::Own => (Some(STEAM_CLICK_HZ_RANGE), CLICK_MS_RANGE, true),
        ClickActuator::Hd => (Some(CLICK_HZ_RANGE), CLICK_MS_RANGE, true),
        ClickActuator::Switch => {
            let (lo, hi) = automap::SWITCH_HD_HZ;
            (
                Some(lo..=hi),
                automap::SWITCH_CLICK_MIN_MS..=*RUMBLE_CLICK_MS_RANGE.end(),
                true,
            )
        }
        ClickActuator::Rumble => (None, RUMBLE_CLICK_MS_RANGE, false),
    };
    if let Some(pitches) = pitches {
        out.hz = value_fader(
            ui,
            width,
            "Pitch",
            edge.hz,
            pitches,
            true,
            1.0,
            |v| format!("{v:.0} Hz"),
            "The click's pitch. Lower feels like a thud, higher like a tick.",
        );
    }
    out.ms = value_fader(
        ui,
        width,
        "Length",
        edge.ms,
        lengths,
        true,
        1.0,
        |v| format!("{v:.0} ms"),
        "The click's length: short feels crisp, long feels more like a pulse.",
    );
    if fades {
        out.soft = value_fader(
            ui,
            width,
            "Soft",
            edge.soft,
            0.0..=1.0,
            false,
            0.05,
            |v| format!("{:.0}%", v * 100.0),
            "Sharp to soft. At 0 the click starts and stops dead; higher, more of it fades in \
             and out, until at 100% it swells and dies away.",
        );
    }
}

// ── Default adaptive-trigger effect ──────────────────────────────────────────

/// A trigger's default adaptive effect, as the device node stores it
/// (`{l,r}trig_effect_mode` / `{l,r}trig_effect_values`): a JSM effect word and
/// its numbers, read through JSM's own table so the two cannot disagree. The
/// engine applies it only while nothing else — game, peer, module or wire —
/// gives the trigger any instruction (`eval/feedback.rs`). `OFF` is "None".
#[derive(Clone, PartialEq)]
struct TriggerEffect {
    mode: String,
    values: Vec<u8>,
}

/// The picker's entries: JSM's effect word and what the dropdown calls it.
const TRIG_EFFECT_MODES: [(&str, &str); 7] = [
    ("OFF", "None"),
    ("RESISTANCE", "Resistance"),
    ("BOW", "Bow"),
    ("GALLOPING", "Galloping"),
    ("SEMI_AUTOMATIC", "Semi-automatic"),
    ("AUTOMATIC", "Automatic"),
    ("MACHINE", "Machine"),
];

/// Height of one effect fader, and the gap under it.
const FX_ROW_H: f32 = 18.0;
const FX_ROW_GAP: f32 = 4.0;
/// Narrowest the controls get beside the arc, just room for a fader's name and
/// number; a narrower cell shrinks the arc.
const FX_MIN_W: f32 = 96.0;
/// Widest they get: the rest of the box goes to the arc.
const FX_MAX_W: f32 = 150.0;
/// Most numbers an effect takes (`MACHINE`): the controls reserve room for all
/// of them, so the box keeps its size as the mode changes.
const FX_MAX_ROWS: usize = 6;

fn read_trigger_effect(canvas: &Canvas, node: NodeId, side: &str) -> TriggerEffect {
    let params = canvas.snarl.get_node(node).map(|n| &n.params);
    let mode = params
        .and_then(|p| {
            p.get(&format!("{side}trig_effect_mode"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("OFF")
        .to_ascii_uppercase();
    let values = params
        .and_then(|p| {
            p.get(&format!("{side}trig_effect_values"))
                .and_then(|v| v.as_array())
        })
        .map(|a| {
            a.iter()
                .map(|v| v.as_u64().unwrap_or(0).min(255) as u8)
                .collect()
        })
        .unwrap_or_default();
    TriggerEffect { mode, values }
}

fn write_trigger_effect(canvas: &mut Canvas, node: NodeId, side: &str, fx: &TriggerEffect) {
    if let Some(n) = canvas.snarl.get_node_mut(node) {
        n.params.insert(
            format!("{side}trig_effect_mode"),
            Value::String(fx.mode.clone()),
        );
        n.params.insert(
            format!("{side}trig_effect_values"),
            serde_json::json!(fx.values),
        );
    }
}

fn fx_controls_h(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Small)
        + FX_ROW_GAP
        + ui.spacing().interact_size.y
        + FX_ROW_GAP
        + FX_MAX_ROWS as f32 * (FX_ROW_H + FX_ROW_GAP)
}

/// After number `moved` changed, put the mode's ordered pairs (an end past its
/// start, a second foot after the first) back in order by moving the OTHER
/// number of the pair — the one the user is dragging goes where they put it.
fn keep_effect_order(
    mode: &str,
    params: &[flexinput_engine::eval::JsmEffectParam],
    v: &mut [u8],
    moved: usize,
) {
    for &(early, late) in flexinput_engine::eval::jsm_effect_orderings(mode) {
        if v[late] > v[early] {
            continue;
        }
        if moved == late {
            v[early] = v[late].saturating_sub(1).max(params[early].lo);
            if v[late] <= v[early] {
                v[late] = (v[early] + 1).min(params[late].hi);
            }
        } else {
            v[late] = (v[early] + 1).min(params[late].hi);
            if v[late] <= v[early] {
                v[early] = v[late].saturating_sub(1).max(params[early].lo);
            }
        }
    }
}

/// The mode dropdown and one fader per number the mode takes, inside `rect`.
/// True when anything changed.
fn trigger_effect_controls(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    fx: &mut TriggerEffect,
) -> bool {
    let mut changed = false;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.y = FX_ROW_GAP;

    ui.add(
        egui::Label::new(
            egui::RichText::new("Default adaptive mode")
                .small()
                .color(crate::settings::tinted_gray(170)),
        )
        .truncate(),
    );
    let shown = TRIG_EFFECT_MODES
        .iter()
        .find(|(word, _)| fx.mode.eq_ignore_ascii_case(word))
        .map(|(_, name)| *name)
        .unwrap_or("None");
    let mut pick: Option<&str> = None;
    egui::ComboBox::from_id_salt((ui.id(), "trig_effect_mode", label))
        .width(rect.width())
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (word, name) in TRIG_EFFECT_MODES {
                if ui
                    .selectable_label(fx.mode.eq_ignore_ascii_case(word), name)
                    .clicked()
                {
                    pick = Some(word);
                }
            }
        })
        .response
        .on_hover_text(
            "Default adaptive-trigger effect. It holds only while nothing else \
            drives this trigger: the game doesn't use adaptive triggers (or the virtual pad \
            isn't a DualSense), no module sets the trigger, and no wire feeds it. Anything \
            that does — even asking for no effect — wins.",
        );
    if let Some(word) = pick.filter(|w| !fx.mode.eq_ignore_ascii_case(w)) {
        // Numbers the two modes share by name carry over; the new mode's others
        // get JSM's defaults — what JSM's editor does when a mode is switched.
        let old: Vec<u32> = fx.values.iter().map(|&v| v as u32).collect();
        fx.values = flexinput_engine::eval::jsm_settle_effect_values(word, Some(&fx.mode), &old)
            .unwrap_or_default();
        fx.mode = word.to_string();
        changed = true;
    }

    let Some(params) = flexinput_engine::eval::jsm_effect_params(&fx.mode) else {
        return changed;
    };
    if params.is_empty() {
        ui.label(
            egui::RichText::new("Left to the game")
                .small()
                .color(crate::settings::tinted_gray(120)),
        );
        return changed;
    }
    if fx.values.len() != params.len() {
        let old: Vec<u32> = fx.values.iter().map(|&v| v as u32).collect();
        fx.values = flexinput_engine::eval::jsm_settle_effect_values(&fx.mode, None, &old)
            .unwrap_or_default();
        changed = true;
    }
    for (i, prm) in params.iter().enumerate() {
        if let Some(v) = effect_fader(ui, rect.width(), prm, fx.values[i]) {
            if v != fx.values[i] {
                fx.values[i] = v;
                keep_effect_order(&fx.mode, params, &mut fx.values, i);
                changed = true;
            }
        }
    }
    changed
}

/// One effect number as a slim fader with its name and value inside the bar —
/// the box beside the arc has no room for a caption row per number. Drag (or
/// click) anywhere on it: the value follows the pointer. Returns the value while
/// it is being set.
fn effect_fader(
    ui: &mut egui::Ui,
    width: f32,
    prm: &flexinput_engine::eval::JsmEffectParam,
    value: u8,
) -> Option<u8> {
    let (rect, resp, at) = fader_input(ui, width);
    let span = (prm.hi.saturating_sub(prm.lo)).max(1) as f32;
    let out = at.map(|t| (prm.lo as f32 + t * span).round() as u8);
    let shown = out.unwrap_or(value).clamp(prm.lo, prm.hi);
    let mut name = prm.name.to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    fader_paint(
        ui,
        rect,
        &resp,
        &name,
        (shown - prm.lo) as f32 / span,
        &shown.to_string(),
    );
    resp.on_hover_text(format!("{} — {} to {}", prm.name, prm.lo, prm.hi));
    out
}

/// A fader's room, and where along it (0..1) the pointer sets it while held.
fn fader_input(ui: &mut egui::Ui, width: f32) -> (egui::Rect, egui::Response, Option<f32>) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, FX_ROW_H), Sense::click_and_drag());
    let at = (resp.dragged() || resp.clicked())
        .then(|| resp.interact_pointer_pos())
        .flatten()
        .map(|p| ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0));
    (rect, resp, at)
}

/// A fader filled to `t` (0..1), its name on the left and its value on the right.
fn fader_paint(
    ui: &egui::Ui,
    rect: egui::Rect,
    resp: &egui::Response,
    name: &str,
    t: f32,
    value: &str,
) {
    let active = resp.hovered() || resp.dragged();
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        3.0,
        crate::settings::tinted_gray(if active { 34 } else { 26 }),
    );
    if t > 0.0 {
        let fill = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.left() + rect.width() * t.min(1.0), rect.bottom()),
        );
        painter.rect_filled(fill, 3.0, Color32::from_rgb(52, 92, 128));
    }
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(
            1.0_f32,
            crate::settings::tinted_gray(if active { 80 } else { 50 }),
        ),
        egui::epaint::StrokeKind::Inside,
    );
    let font = crate::settings::ui_font(11.5);
    let dim = !ui.is_enabled();
    painter.text(
        egui::pos2(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        font.clone(),
        crate::settings::tinted_gray(if dim { 110 } else { 200 }),
    );
    painter.text(
        egui::pos2(rect.right() - 6.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        value,
        font,
        if dim {
            crate::settings::tinted_gray(130)
        } else {
            Color32::WHITE
        },
    );
}

/// A number on a fader of the effect faders' kind: `log` spaces it by ratio,
/// and it moves in `step`s. Returns the value while it is being set.
#[allow(clippy::too_many_arguments)]
fn value_fader(
    ui: &mut egui::Ui,
    width: f32,
    name: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    log: bool,
    step: f32,
    unit: impl Fn(f32) -> String,
    hover: &str,
) -> Option<f32> {
    let (lo, hi) = (*range.start(), *range.end());
    let to_t = |v: f32| {
        if log {
            (v / lo).ln() / (hi / lo).ln()
        } else {
            (v - lo) / (hi - lo)
        }
    };
    let from_t = |t: f32| {
        if log {
            lo * (hi / lo).powf(t)
        } else {
            lo + t * (hi - lo)
        }
    };
    let (rect, resp, at) = fader_input(ui, width);
    let out = at.map(|t| ((from_t(t) / step).round() * step).clamp(lo, hi));
    let shown = out.unwrap_or(value).clamp(lo, hi);
    fader_paint(
        ui,
        rect,
        &resp,
        name,
        to_t(shown).clamp(0.0, 1.0),
        &unit(shown),
    );
    resp.on_hover_text(hover);
    out
}

/// Trigger arc with an Atrig SVG silhouette, and — given `effect` or `click` —
/// the controls beside it.
///
/// One thick half-circle on the right, cup opening leftward, in the trigger's
/// RAW travel from the top: what the pad reports, before its range applies.
///   * Orange flags: the range's ends, the inner and outer deadzones. Travel
///     outside them is thrown away, and its fill shows red.
///   * Yellow pin, the digital point, and cyan pin, the click's: heads outside
///     the track, the cyan one further out so both stay grabbable at one angle,
///     each with a line of its colour across the track. Both sit on the range,
///     so they move with the flags. The fill past each takes its colour, and
///     past both it runs in two lanes.
///   * The click's distance from the digital point, as a number inside the arc.
/// A press takes the handle whose head is under it, else the one nearest along
/// the arc, and keeps it for the whole drag.
///
/// `wide` puts the arc on the right of a box spanning the whole vectorscope
/// cell, the effect controls on its left (set for both triggers when either has
/// effect controls, so the two boxes match). A cell too narrow for the controls
/// beside the arc shrinks the arc rather than moving them or widening the box.
#[allow(clippy::too_many_arguments)]
fn trigger_widget(
    ui: &mut egui::Ui,
    label: &str,
    raw: f32,
    threshold: f32,
    hysteresis: f32,
    click: Option<TriggerClickEdit>,
    range_min: f32,
    range_max: f32,
    lo: Layout,
    wide: bool,
    effect: Option<&mut TriggerEffect>,
) -> TriggerWidgetEdit {
    // Width the arc takes for an arc box `h` tall: the arc, the room right of
    // it as the square box leaves it (centre 6% left), and the silhouette that
    // pokes out left of its centre.
    let arc_block = |h: f32| {
        let r_out = h * 0.5 - 10.0;
        h * 0.06 + 10.0 + r_out * 1.45 + 8.0
    };
    // The click's controls, under their tabs, run a little taller than an effect's.
    let fx_h = fx_controls_h(ui)
        + if click.is_some() {
            2.0 * (FX_ROW_H + FX_ROW_GAP)
        } else {
            0.0
        };
    // The box is always one cell wide. Beside the controls the arc takes what
    // their column leaves, as tall as their rows make the box or the scopes'
    // cell, whichever is taller; when the cell is narrow the ARC gives way, never
    // the box, which would push the window wider than the user dragged it.
    let panel_w = (lo.cell_w * 0.36).clamp(FX_MIN_W, FX_MAX_W);
    let arc_h = if wide {
        let (b, a) = (arc_block(0.0), arc_block(1.0) - arc_block(0.0));
        lo.trig_h
            .max(fx_h + 12.0)
            .min((lo.cell_w - 12.0 - panel_w - b) / a)
            .max(48.0)
    } else {
        lo.trig_h
    };
    // The pins' reach; the track inside it, thick enough to read the fill's
    // zones; the silhouette inside that.
    let r_out = arc_h * 0.5 - 10.0;
    let w = (r_out * 0.18).clamp(8.0, 14.0);
    let r = r_out - 8.0 - w * 0.5;
    let r_in = r - w * 0.5 - 4.0;
    let right_margin = arc_h * 0.06 + 10.0;

    // Width of the controls on the arc's left; `None` = square box. Room the
    // arc can't use stays between the two.
    let side_w = wide.then(|| (lo.cell_w - arc_block(arc_h) - 8.0).clamp(0.0, panel_w));
    let size = match side_w {
        None => egui::vec2(lo.trig_w, arc_h),
        Some(_) => egui::vec2(lo.cell_w, arc_h.max(fx_h + 12.0)),
    };
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let (cx, cy, arc_rect, fx_rect) = match side_w {
        None => (
            rect.center().x - rect.width() * 0.06,
            rect.center().y,
            rect,
            None,
        ),
        Some(w) => {
            let fx = egui::Rect::from_min_size(
                rect.min + egui::vec2(8.0, 6.0),
                egui::vec2(w, rect.height() - 12.0),
            );
            let arc = egui::Rect::from_min_max(egui::pos2(fx.right() + 4.0, rect.top()), rect.max);
            (
                rect.right() - right_margin - r_out,
                rect.center().y,
                arc,
                Some(fx),
            )
        }
    };
    // Only the arc's part of the box drags the pins, so clicks among the effect
    // controls never move them.
    let resp = ui.interact(
        arc_rect,
        ui.id().with(("trig_arc", label)),
        Sense::click_and_drag(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, crate::settings::tinted_gray(15));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(50)),
        egui::epaint::StrokeKind::Inside,
    );

    let start = -std::f32::consts::FRAC_PI_2;
    let end = std::f32::consts::FRAC_PI_2;
    let c = egui::pos2(cx, cy);
    let angle = |t: f32| start + (end - start) * arc_place(t);

    // Trigger silhouette — inside the track, a little left of its centre so the
    // 10% mark fits on its right.
    let sil_h = r_in * 1.15;
    let sil = egui::Rect::from_center_size(
        egui::pos2(cx - r_in * 0.1, cy + r_in * 0.05),
        egui::vec2(sil_h * (69.0 / 82.0), sil_h),
    );
    if let Some(tex) = load_atrig_texture(ui, (r_in * 2.0) as u32) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let mut mesh = egui::epaint::Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(sil, uv, Color32::WHITE);
        painter.add(egui::Shape::mesh(mesh));
    }

    // L/R glyph.
    let glyph_size = (r_in * 0.7).clamp(18.0, 56.0);
    painter.text(
        sil.center(),
        egui::Align2::CENTER_CENTER,
        label,
        crate::settings::ui_font(glyph_size),
        crate::settings::tinted_gray(80),
    );

    // Each mark in raw travel. The digital and click points live on the range.
    let mn = range_min.clamp(0.0, 1.0);
    let mx = range_max.clamp(mn, 1.0);
    let span = (mx - mn).max(1e-4);
    let to_raw = |calibrated: f32| mn + calibrated.clamp(0.0, 1.0) * (mx - mn);
    let digital = to_raw(threshold);
    let on_click = click.filter(TriggerClickEdit::plays);
    let haptic_point = on_click.map(|c| (threshold + c.offset).clamp(0.0, 1.0));
    let haptic = haptic_point.map(to_raw);

    // The track, discarded travel tinted red, each point's band faint in its
    // colour, then the live fill over it.
    arc_stroke(painter, c, r, angle(0.0), angle(mn), w, TRACK_DISCARDED);
    arc_stroke(
        painter,
        c,
        r,
        angle(mn),
        angle(mx),
        w,
        crate::settings::tinted_gray(44),
    );
    arc_stroke(painter, c, r, angle(mx), angle(1.0), w, TRACK_DISCARDED);
    let band = |point: f32, color: Color32| {
        let (lo, hi) =
            automap::trigger_band(point, automap::trigger_band_width(hysteresis, (mn, mx)));
        arc_stroke(
            painter,
            c,
            r,
            angle(to_raw(lo)),
            angle(to_raw(hi)),
            w,
            color.gamma_multiply(0.22),
        );
    };
    band(threshold, DIGITAL_LABEL_COLOR);
    if let Some(p) = haptic_point {
        band(p, HAPTICS_LABEL_COLOR);
    }
    trigger_fill(
        painter,
        c,
        r,
        w,
        raw.clamp(0.0, 1.0),
        (mn, mx),
        digital,
        haptic,
        angle,
    );

    // Where the scale turns: half the arc is the first tenth of travel. The
    // mark's number sits on a line to the track, between it and the silhouette;
    // in the rare box too small for both, the line alone.
    let mid = angle(ARC_MIDPOINT_TRAVEL);
    let inner = r - w * 0.5;
    let font = crate::settings::ui_font((r_in * 0.22).clamp(10.0, 12.0));
    let galley = painter.layout_no_wrap(
        format!("{:.0}%", ARC_MIDPOINT_TRAVEL * 100.0),
        font,
        crate::settings::tinted_gray(140),
    );
    let at = polar(c, inner - 4.0, mid) - galley.size();
    let from = if at.x >= sil.right() {
        at.x
    } else {
        inner + cx - 8.0
    };
    painter.line_segment(
        [egui::pos2(from, cy), polar(c, inner, mid)],
        Stroke::new(1.0_f32, crate::settings::tinted_gray(110)),
    );
    if at.x >= sil.right() {
        painter.galley(at, galley, crate::settings::tinted_gray(140));
    }

    let flag_min = trigger_flag(painter, c, r, w, angle(mn), -1.0);
    let flag_max = trigger_flag(painter, c, r, w, angle(mx), 1.0);
    let digital_head = trigger_pin(painter, c, r, w, angle(digital), 5.0, DIGITAL_LABEL_COLOR);
    let haptic_head =
        haptic.map(|h| trigger_pin(painter, c, r, w, angle(h), 13.0, HAPTICS_LABEL_COLOR));

    let mut out = TriggerWidgetEdit::default();

    if resp.dragged() || resp.clicked() {
        // The pointer's place along the arc, and the raw travel there. Left of
        // the centre counts as the nearer end.
        let pointer = resp.interact_pointer_pos().unwrap_or(c);
        let (dx, dy) = (pointer.x - cx, pointer.y - cy);
        let a = if dx < 0.0 {
            if dy < 0.0 {
                start
            } else {
                end
            }
        } else {
            dy.atan2(dx).clamp(start, end)
        };
        let place = ((a - start) / (end - start)).clamp(0.0, 1.0);
        let t = arc_travel(place);
        // Sticky: the handle taken when the press began stays taken.
        let target_key = egui::Id::new(("trig_drag_target", label, resp.id));
        // The range and both points as the press began: a flag carries the
        // points from there, so dragging it back puts them back.
        let snap_key = egui::Id::new(("trig_drag_snap", label, resp.id));
        let click_point = click.map(|c| (threshold + c.offset).clamp(0.0, 1.0));
        if resp.drag_started() || resp.clicked() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(snap_key, (mn, mx, threshold, click_point)));
        }
        let target_now = if resp.drag_started() || resp.clicked() {
            // 0 digital point, 1 range start, 2 range end, 3 click — in this order
            // of preference where two are as near.
            let mut handles = vec![
                (0u8, digital_head, digital),
                (1, flag_min, mn),
                (2, flag_max, mx),
            ];
            if let (Some(head), Some(h)) = (haptic_head, haptic) {
                handles.push((3, head, h));
            }
            let under = handles
                .iter()
                .filter(|h| h.1.distance(pointer) <= 10.0)
                .min_by(|x, y| x.1.distance(pointer).total_cmp(&y.1.distance(pointer)));
            let along = |h: &(u8, Pos2, f32)| (arc_place(h.2) - place).abs();
            let target = under
                .or_else(|| handles.iter().min_by(|x, y| along(x).total_cmp(&along(y))))
                .map_or(0, |h| h.0);
            ui.ctx().data_mut(|d| d.insert_temp(target_key, target));
            target
        } else {
            ui.ctx().data(|d| d.get_temp::<u8>(target_key)).unwrap_or(0)
        };
        // A range flag leaves the points where they sit on the pad, as far as it
        // can (`keep_trigger_point`), instead of squeezing them along.
        let move_range = |to: (f32, f32), out: &mut TriggerWidgetEdit| {
            let snap = ui
                .ctx()
                .data(|d| d.get_temp::<(f32, f32, f32, Option<f32>)>(snap_key));
            if let Some((mn0, mx0, t0, click0)) = snap {
                out.threshold = Some(keep_trigger_point(t0, (mn0, mx0), to));
                out.click = click0.map(|c| keep_trigger_point(c, (mn0, mx0), to));
            }
        };
        match target_now {
            0 => out.threshold = Some(((t - mn) / span).clamp(0.0, 1.0)),
            1 => {
                let to = t.min(mx - 0.01).max(0.0);
                out.range_min = Some(to);
                move_range((to, mx), &mut out);
            }
            2 => {
                let to = t.max(mn + 0.01).min(1.0);
                out.range_max = Some(to);
                move_range((mn, to), &mut out);
            }
            // Within a few pixels of the yellow pin it lands exactly on it, so
            // "the same spot" is the same point, not one a pixel's travel off.
            3 if ((a - angle(digital)).abs() * r) < 5.0 => {
                out.click = Some(threshold.clamp(0.0, 1.0))
            }
            3 => out.click = Some(((t - mn) / span).clamp(0.0, 1.0)),
            _ => {}
        }
    }
    if let Some(fx_rect) = fx_rect {
        trigger_side_panel(ui, fx_rect, label, effect, click, true, &mut out);
    }
    out
}

fn polar(c: Pos2, r: f32, a: f32) -> Pos2 {
    egui::pos2(c.x + r * a.cos(), c.y + r * a.sin())
}

/// The trigger track's colours: travel the range throws away, and the live fill
/// before any pin and in that thrown-away travel.
const TRACK_DISCARDED: Color32 = Color32::from_rgb(58, 32, 32);
const FILL_LIVE: Color32 = Color32::from_rgb(80, 190, 110);
const FILL_DISCARDED: Color32 = Color32::from_rgb(200, 80, 70);
const FLAG_COLOR: Color32 = Color32::from_rgb(230, 140, 40);

/// A stretch of arc from angle `a0` to `a1`, `w` thick, as one stroked line so it
/// joins and edges cleanly however thick it is.
fn arc_stroke(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    a0: f32,
    a1: f32,
    w: f32,
    color: Color32,
) {
    if a1 <= a0 {
        return;
    }
    let n = ((a1 - a0) / 0.03).ceil().max(1.0) as usize;
    let points = (0..=n)
        .map(|i| polar(center, radius, a0 + (a1 - a0) * i as f32 / n as f32))
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(w, color)));
}

/// The live fill to raw travel `raw`, each stretch coloured by its zone: red
/// outside the range `(mn, mx)`, yellow past the digital point, cyan past the
/// click's, the two side by side past both, green before either.
#[allow(clippy::too_many_arguments)]
fn trigger_fill(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    w: f32,
    raw: f32,
    (mn, mx): (f32, f32),
    digital: f32,
    haptic: Option<f32>,
    angle: impl Fn(f32) -> f32,
) {
    let mut cuts = vec![0.0, mn, mx, digital, raw];
    cuts.extend(haptic);
    cuts.retain(|&v| v <= raw);
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    for pair in cuts.windows(2) {
        let (a0, a1) = (angle(pair[0]), angle(pair[1]));
        let mid = (pair[0] + pair[1]) * 0.5;
        let lane = |color| arc_stroke(painter, center, r, a0, a1, w, color);
        if mid < mn || mid > mx {
            lane(FILL_DISCARDED);
            continue;
        }
        match (mid > digital, haptic.is_some_and(|h| mid > h)) {
            (true, true) => {
                arc_stroke(
                    painter,
                    center,
                    r - w * 0.25,
                    a0,
                    a1,
                    w * 0.5,
                    DIGITAL_LABEL_COLOR,
                );
                arc_stroke(
                    painter,
                    center,
                    r + w * 0.25,
                    a0,
                    a1,
                    w * 0.5,
                    HAPTICS_LABEL_COLOR,
                );
            }
            (true, false) => lane(DIGITAL_LABEL_COLOR),
            (false, true) => lane(HAPTICS_LABEL_COLOR),
            (false, false) => lane(FILL_LIVE),
        }
    }
}

/// Where raw travel `t` (0..1) sits along the arc, 0..1: a log scale with the
/// first [`ARC_MIDPOINT_TRAVEL`] of travel on the first half, where a light
/// pull and the deadzones need the room.
fn arc_place(t: f32) -> f32 {
    (1.0 + ARC_SKEW * t.clamp(0.0, 1.0)).ln() / (1.0 + ARC_SKEW).ln()
}

/// The raw travel at place `p` along the arc: the inverse of [`arc_place`].
fn arc_travel(p: f32) -> f32 {
    ((1.0 + ARC_SKEW).powf(p.clamp(0.0, 1.0)) - 1.0) / ARC_SKEW
}

const ARC_MIDPOINT_TRAVEL: f32 = 0.1;
/// The log scale's bend that puts [`ARC_MIDPOINT_TRAVEL`] halfway:
/// (1 + 0.1·k)² = 1 + k.
const ARC_SKEW: f32 = 80.0;

/// A range end's flag at angle `a`: a pole across the track and in past it, its
/// pennant pointing along the travel (`toward` +1) or back (−1), to the side
/// that is thrown away. Inside, clear of the pins. Returns the pennant's
/// centre, where it's grabbed.
fn trigger_flag(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    w: f32,
    a: f32,
    toward: f32,
) -> Pos2 {
    let foot = polar(center, r + w * 0.5 + 1.0, a);
    let tip = polar(center, r - w * 0.5 - 11.0, a);
    painter.line_segment([foot, tip], Stroke::new(2.0_f32, FLAG_COLOR));
    let low = polar(center, r - w * 0.5 - 4.0, a);
    let along = egui::vec2(-a.sin(), a.cos()) * toward * 9.0;
    painter.add(egui::Shape::convex_polygon(
        vec![tip, tip + along, low + along, low],
        FLAG_COLOR,
        Stroke::NONE,
    ));
    egui::pos2((tip.x + low.x) * 0.5, (tip.y + low.y) * 0.5) + along * 0.5
}

/// A pin at angle `a`: a line of its colour across the track and out to its
/// head, `reach` past the track's edge. Returns the head.
fn trigger_pin(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    w: f32,
    a: f32,
    reach: f32,
    color: Color32,
) -> Pos2 {
    let head = polar(center, r + w * 0.5 + reach, a);
    painter.line_segment(
        [polar(center, r - w * 0.5, a), head],
        Stroke::new(2.0_f32, color),
    );
    painter.circle_filled(head, 4.5, color);
    painter.circle_stroke(
        head,
        4.5,
        Stroke::new(1.0_f32, crate::settings::tinted_gray(30)),
    );
    head
}

fn load_atrig_texture(ui: &egui::Ui, h_px: u32) -> Option<egui::TextureHandle> {
    let key = egui::Id::new(("cal_atrig_svg", h_px));
    if let Some(h) = crate::widgets::tex_cache::get(ui.ctx(), key) {
        return Some(h);
    }
    let text = std::str::from_utf8(ATRIG_SVG).ok()?;
    let img = crate::canvas::viewer::rasterize_svg_recolored(
        text,
        h_px,
        h_px,
        "override",
        Color32::TRANSPARENT,
    )?;
    let handle = ui.ctx().load_texture(
        format!("cal_atrig_{}", h_px),
        img,
        egui::TextureOptions::LINEAR,
    );
    crate::widgets::tex_cache::put(ui.ctx(), key, handle.clone());
    Some(handle)
}

#[cfg(test)]
mod unit_fmt_tests {
    use super::*;

    fn params(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    // The trackpads' click feedback and tracking keep to their width, shared or
    // per pad (each pad's in the column under it), at whatever width the window
    // gives them.
    #[test]
    fn trackpad_rows_keep_to_their_columns() {
        for (cell_w, split) in [180.0_f32, 260.0, 380.0]
            .into_iter()
            .flat_map(|w| [(w, true), (w, false)])
        {
            let ctx = egui::Context::default();
            let mut canvas = Canvas::default();
            let node = canvas.snarl.insert_node(
                egui::pos2(0.0, 0.0),
                crate::canvas::NodeData {
                    module_id: "device.source".into(),
                    display_name: "SC".into(),
                    category: "".into(),
                    inputs: vec![],
                    outputs: vec![],
                    params: params(&[
                        ("pad_click_split", Value::Bool(split)),
                        ("pad_click_tone", Value::Bool(true)),
                    ]),
                    subpatch: None,
                    extra: Default::default(),
                },
            );
            let lo = Layout {
                left_w: 300.0,
                right_w: cell_w * 2.0 + 12.0,
                scope_gap: 12.0,
                cell_w,
                cell_h: cell_w,
                gyro_h: 100.0,
                trig_w: cell_w * 0.72,
                trig_h: cell_w * 0.72,
            };
            let mut width = 0.0;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(lo.right_w);
                            width = ui
                                .scope(|ui| {
                                    pad_click_rows(ui, &mut canvas, node, lo);
                                    tracking_row(ui, &mut canvas, node, lo.right_w);
                                })
                                .response
                                .rect
                                .width();
                        });
                    });
                });
            }
            assert!(
                width <= lo.right_w + 0.5,
                "cell {cell_w}, split {split}: {width} across {}",
                lo.right_w
            );
        }
    }

    // Every trackpad click setting, shared and each pad's, goes with Save, Load
    // and the default.
    #[test]
    fn every_trackpad_click_setting_is_saved() {
        let side = automap::PAD_CLICK_SIDE_PARAMS.iter().flatten();
        for key in automap::PAD_CLICK_PARAMS
            .iter()
            .chain(side)
            .chain(["pad_click_split"].iter())
        {
            assert!(CAL_FILE_KEYS.contains(key), "{key}");
        }
        for (key, _) in automap::TRACKPAD_TRACKING {
            assert!(CAL_FILE_KEYS.contains(&key), "{key}");
        }
    }

    // A trace that reaches the square's edge all round leaves a trackpad near
    // enough as it is; one short of a corner stretches that way out to it.
    #[test]
    fn a_trackpad_trace_stretches_a_short_reach_out_to_the_edge() {
        let mut edges = [0.0; STICK_BUCKETS];
        for b in 0..STICK_BUCKETS {
            let a = b as f32 / STICK_BUCKETS as f32 * std::f32::consts::TAU;
            let to_edge = 1.0 / a.cos().abs().max(a.sin().abs());
            push_tpad_edge(&mut edges, to_edge * a.cos(), to_edge * a.sin());
        }
        assert_eq!(traced_buckets(&edges), STICK_BUCKETS);
        let full = derive_tpad_profile(&edges);
        assert!(full.iter().all(|s| (s - 1.0).abs() < 0.05), "{full:?}");
        // The top right corner reached only as far as the side's distance.
        let corner = STICK_BUCKETS / 8;
        edges[corner] = 1.0;
        let short = derive_tpad_profile(&edges);
        assert!(short[corner] > 1.15, "{}", short[corner]);
        assert!(
            (short[0] - full[0]).abs() < 1e-6,
            "the other directions keep theirs"
        );
        // Too near the middle to say where the edge is: no trace.
        let mut none = [0.0; STICK_BUCKETS];
        push_tpad_edge(&mut none, 0.2, 0.1);
        assert_eq!(traced_buckets(&none), 0);
    }

    // A pad picked again starts from what its tab had for it: its own id first,
    // then its type; nothing past the calibration's own keys.
    #[test]
    fn a_pad_picked_again_gets_its_tabs_calibration_back() {
        let mut memory = crate::canvas::DeviceMemory::default();
        let mine = params(&[
            ("ltrig_digital_threshold", Value::from(0.3)),
            ("device_id", Value::from("x")),
        ]);
        let other = params(&[("ltrig_digital_threshold", Value::from(0.6))]);
        memory
            .by_id
            .insert("sdl:generic:a".into(), calibration_of(&mine));
        memory
            .by_type
            .insert("steam_controller".into(), calibration_of(&other));
        assert!(
            !memory.by_id["sdl:generic:a"].contains_key("device_id"),
            "not a calibration key"
        );

        let mut fresh = params(&[("deadzone", Value::from(0.1))]);
        start_calibration(&mut fresh, &memory, "sdl:generic:a", "steam_controller");
        assert_eq!(
            fresh["ltrig_digital_threshold"],
            Value::from(0.3),
            "its own, by id"
        );
        assert_eq!(
            fresh["deadzone"],
            Value::from(0.1),
            "what the memory doesn't have stays"
        );

        let mut cabled = HashMap::new();
        start_calibration(&mut cabled, &memory, "sdl:generic:b", "steam_controller");
        assert_eq!(
            cabled["ltrig_digital_threshold"],
            Value::from(0.6),
            "its type's, by another id"
        );
    }

    // A default keeps the preferences and leaves what was measured off the pad.
    #[test]
    fn a_default_leaves_out_what_was_measured_off_the_pad() {
        let p = params(&[
            ("trig_hysteresis", Value::from(0.02)),
            ("ltrig_click_hz", Value::from(300.0)),
            ("gyro_offset", serde_json::json!([0.1, 0.2, 0.3])),
            ("lstick_center", serde_json::json!([0.01, 0.0])),
            ("ltrig_min", Value::from(0.05)),
        ]);
        let d = default_from(&p);
        assert!(d.contains_key("trig_hysteresis") && d.contains_key("ltrig_click_hz"));
        for measured in ["gyro_offset", "lstick_center", "ltrig_min"] {
            assert!(!d.contains_key(measured), "{measured}");
        }
        assert!(
            CAL_MEASURED_KEYS.iter().all(|k| CAL_FILE_KEYS.contains(k)),
            "only calibration keys"
        );
    }

    /// A range end takes the points nearer it along, keeping their raw
    /// distance from it, and pushes the far ones only on reaching them.
    #[test]
    fn a_range_end_carries_near_points_and_pushes_far_ones() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let full = (0.0, 1.0);
        // The start moves up 0.2: a point 0.3 in goes with it, one at 0.9
        // stays where it is on the pad.
        assert!(near(keep_trigger_point(0.3, full, (0.2, 1.0)), 0.3 / 0.8));
        assert!(near(keep_trigger_point(0.9, full, (0.2, 1.0)), 0.7 / 0.8));
        // Past a far point, the start pushes it along at the range's start.
        assert_eq!(keep_trigger_point(0.6, full, (0.7, 1.0)), 0.0);
        // The end comes down past a point nearer the start: it sits at the end.
        assert_eq!(keep_trigger_point(0.3, full, (0.0, 0.25)), 1.0);
        // Back where it began, the point is where it began.
        assert!(near(keep_trigger_point(0.3, full, full), 0.3));
    }

    /// Significant figures, not decimal places. The scope auto-zooms across
    /// several orders of magnitude, so a fixed precision is unreadable at one
    /// end or the other; this pins that every zoom depth keeps a usable
    /// number of digits.
    #[test]
    fn keeps_three_or_four_significant_figures_at_every_scale() {
        for (norm, want) in [
            (1.0_f32, "2000 °/s"), // full scale
            (0.1, "200 °/s"),
            (0.01, "20.0 °/s"),
            (0.0028, "5.60 °/s"),  // the spike from the bug report
            (0.0003, "0.600 °/s"), // a quiet pad's noise floor
            (0.00002, "0.0400 °/s"),
        ] {
            assert_eq!(fmt_dps(norm), want, "fmt_dps({norm})");
        }
    }

    /// Accel shares the axis but not the unit, so it gets its own reference.
    #[test]
    fn accel_uses_its_own_reference() {
        assert_eq!(fmt_g(1.0), "8.00 G");
        assert_eq!(fmt_g(0.125), "1.00 G");
    }

    /// The trigger arc's first half is the first tenth of travel, its ends the
    /// ends, and a place on it reads back as the travel it shows.
    #[test]
    fn the_trigger_arc_gives_a_light_pull_half_its_length() {
        assert_eq!(arc_place(0.0), 0.0);
        assert!((arc_place(1.0) - 1.0).abs() < 1e-6);
        assert!((arc_place(ARC_MIDPOINT_TRAVEL) - 0.5).abs() < 1e-6);
        for t in [0.0, 0.02, 0.1, 0.37, 0.9, 1.0] {
            assert!((arc_travel(arc_place(t)) - t).abs() < 1e-5, "{t}");
        }
    }

    /// Negative values keep their sign and their precision bracket.
    #[test]
    fn the_spike_filter_is_off_until_something_turns_it_on() {
        let mut params = HashMap::new();
        assert_eq!(spike_params(&params), (false, 50.0, 3));
        params.insert("spike_suppress".to_string(), Value::Bool(true));
        assert!(spike_params(&params).0, "saved settings keep what they had");
    }

    #[test]
    fn negatives_format_like_their_magnitude() {
        assert_eq!(fmt_dps(-0.0028), "-5.60 °/s");
    }

    // ── Save / Load ──────────────────────────────────────────────────────────

    fn calibrated_params() -> HashMap<String, Value> {
        HashMap::from([
            (
                "device_id".to_string(),
                serde_json::json!("jc2:right:aa:bb"),
            ),
            ("output_pin_ids".to_string(), serde_json::json!(["gyro_x"])),
            (
                "gyro_offset".to_string(),
                serde_json::json!([0.1, 0.2, 0.3]),
            ),
            ("deadzone".to_string(), serde_json::json!(0.07)),
            (
                "click_gate_buttons".to_string(),
                serde_json::json!({"btn_rb": 28.0}),
            ),
            (
                "rtrig_effect_mode".to_string(),
                serde_json::json!("RESISTANCE"),
            ),
        ])
    }

    #[test]
    fn a_file_carries_the_calibration_and_not_the_device() {
        let doc = cal_file_contents(&calibrated_params(), "M12-S");
        let text = serde_json::to_string(&doc).unwrap();
        assert!(!text.contains("jc2:right"), "{text}");
        assert!(!text.contains("output_pin_ids"), "{text}");
        let file = cal_file_parse(&text).unwrap();
        assert_eq!(file.device, "M12-S");
        assert_eq!(file.settings.len(), 4);
    }

    #[test]
    fn a_saved_file_makes_another_node_the_same() {
        let text =
            serde_json::to_string(&cal_file_contents(&calibrated_params(), "M12-S")).unwrap();
        let file = cal_file_parse(&text).unwrap();
        // The same pad, connected another way: another id, and its own settings.
        let mut other = HashMap::from([
            ("device_id".to_string(), serde_json::json!("sdl:dongle:1")),
            (
                "gyro_offset".to_string(),
                serde_json::json!([9.0, 9.0, 9.0]),
            ),
            ("sticks_calibrated".to_string(), serde_json::json!(true)),
            ("spike_suppress".to_string(), serde_json::json!(true)),
        ]);
        cal_file_apply(&mut other, &file);
        assert_eq!(other["device_id"], "sdl:dongle:1", "still that pad");
        for key in CAL_FILE_KEYS {
            assert_eq!(other.get(*key), calibrated_params().get(*key), "{key}");
        }
    }

    #[test]
    fn a_file_cant_set_anything_else_on_the_node() {
        let file = cal_file_parse(
            r#"{"flexinput_calibration": 1, "settings": {
            "device_id": "someone_elses", "module_id": "x", "gyro_offset": null
        }}"#,
        )
        .unwrap();
        let mut params = calibrated_params();
        cal_file_apply(&mut params, &file);
        assert_eq!(params["device_id"], "jc2:right:aa:bb");
        assert!(!params.contains_key("module_id"));
        assert!(!params.contains_key("gyro_offset"), "null is no value");
    }

    #[test]
    fn only_a_calibration_file_loads() {
        assert!(cal_file_parse("not json").is_err());
        assert!(
            cal_file_parse(r#"{"points": [], "biases": []}"#).is_err(),
            "a curve"
        );
        assert!(cal_file_parse(r#"[1, 2]"#).is_err());
        assert!(
            cal_file_parse(r#"{"flexinput_calibration": 2, "settings": {}}"#).is_err(),
            "from a newer version"
        );
        assert!(cal_file_parse(r#"{"flexinput_calibration": 1}"#).is_ok());
    }

    #[test]
    fn every_setting_the_window_writes_is_in_a_file() {
        // Only what can't be told from the signal stays out: which view is showing.
        let view_only = ["dz_view_after"];
        let source = include_str!("calibration.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let needle = concat!("params.ins", "ert(\"");
        let mut seen = 0;
        for part in source.split(needle).skip(1) {
            let key = part.split('"').next().unwrap();
            assert!(
                CAL_FILE_KEYS.contains(&key) || view_only.contains(&key),
                "{key} is not saved"
            );
            seen += 1;
        }
        assert!(seen > 30, "{seen}");
    }

    #[test]
    fn a_suggested_file_name_is_a_valid_one() {
        assert_eq!(cal_file_name("Mobapad M12-S"), "Mobapad M12-S.fxcal");
        assert_eq!(cal_file_name("Pad: \"A/B\"?"), "Pad_ _A_B__.fxcal");
        assert_eq!(cal_file_name("  "), "calibration.fxcal");
    }

    #[test]
    fn a_loaded_file_takes_over_from_whatever_the_window_was_doing() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let mut params = calibrated_params();
        params.insert("sticks_calibrated".into(), Value::Bool(true));
        let node = canvas.snarl.insert_node(
            egui::pos2(0.0, 0.0),
            crate::canvas::NodeData {
                module_id: "device.source".into(),
                display_name: "M12-S".into(),
                category: "".into(),
                inputs: vec![],
                outputs: vec![],
                params,
                subpatch: None,
                extra: Default::default(),
            },
        );
        let mut st = WindowState {
            scope_win_ms: 5000.0,
            ..Default::default()
        };
        st.stick.sampling = true;
        ctx.data_mut(|d| {
            d.insert_temp(state_id(node), st);
            d.insert_temp(
                click_window_id(node),
                Arc::new(Mutex::new(ClickJoltWindow {
                    analyzer: JoltAnalyzer::new(0),
                    scope: ClickScope::new(Vec::new()),
                    pins: Vec::new(),
                    ticked_by_hand: HashSet::new(),
                    timed_by_hand: HashSet::new(),
                    auto: HashSet::new(),
                })),
            );
        });
        let settings = serde_json::Map::from_iter([(
            "gyro_offset".to_string(),
            serde_json::json!([1.0, 2.0, 3.0]),
        )]);
        let file = CalFile {
            device: "Another pad".into(),
            settings,
        };
        cal_file_send(&ctx, node, CalFileEvent::Loaded("a.fxcal".into(), file));

        cal_file_receive(&ctx, &mut canvas, node, "jc2:right:aa:bb", "M12-S");

        let n = canvas.snarl.get_node(node).unwrap();
        assert_eq!(n.params["gyro_offset"], serde_json::json!([1.0, 2.0, 3.0]));
        assert!(
            !n.params.contains_key("sticks_calibrated"),
            "not in the file: back to its default"
        );
        assert_eq!(n.params["device_id"], "jc2:right:aa:bb");
        let st = ctx
            .data(|d| d.get_temp::<WindowState>(state_id(node)))
            .unwrap();
        assert!(!st.stick.sampling, "a capture can't finish on top of it");
        assert_eq!(st.scope_win_ms, 5000.0, "the view stays as it was");
        assert!(ctx
            .data(|d| d.get_temp::<Arc<Mutex<ClickJoltWindow>>>(click_window_id(node)))
            .is_none());
        let status = ctx
            .data(|d| d.get_temp::<CalFileStatus>(cal_file_status_id(node)))
            .unwrap();
        assert!(!status.failed);
        assert!(
            status.text.contains("a.fxcal") && status.text.contains("Another pad"),
            "{}",
            status.text
        );
    }

    #[test]
    fn a_failed_load_changes_nothing() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::default();
        let node = canvas.snarl.insert_node(
            egui::pos2(0.0, 0.0),
            crate::canvas::NodeData {
                module_id: "device.source".into(),
                display_name: "M12-S".into(),
                category: "".into(),
                inputs: vec![],
                outputs: vec![],
                params: calibrated_params(),
                subpatch: None,
                extra: Default::default(),
            },
        );
        cal_file_send(
            &ctx,
            node,
            CalFileEvent::Failed("Couldn't load x: nope.".into()),
        );
        cal_file_receive(&ctx, &mut canvas, node, "jc2:right:aa:bb", "M12-S");
        assert_eq!(
            canvas.snarl.get_node(node).unwrap().params,
            calibrated_params()
        );
        assert!(
            ctx.data(|d| d.get_temp::<CalFileStatus>(cal_file_status_id(node)))
                .unwrap()
                .failed
        );
    }

    #[test]
    fn the_title_bar_buttons_take_their_clicks() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let title = "Mobapad Calibration";
        let node = NodeId(1);
        let rects_cell = std::cell::Cell::new([egui::Rect::NOTHING; 4]);
        let frame = |events: Vec<egui::Event>, time: f64| {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut got = (false, false, false, false);
            let _ = ctx.run(raw, |ctx| {
                let f = egui::Frame::window(&ctx.style());
                let w = egui::Window::new(title)
                    .id(egui::Id::new("w"))
                    .frame(f)
                    .fixed_pos(egui::pos2(20.0, 20.0))
                    .fixed_size(egui::vec2(500.0, 200.0))
                    .show(ctx, |ui| {
                        ui.set_min_width(500.0);
                        ui.label("body");
                    })
                    .unwrap();
                // A default exists, so the reset arrow is enabled and clickable.
                let c = cal_file_buttons(ctx, &w.response, f.inner_margin, node, false, true);
                rects_cell.set(c.rects);
                got = (c.save, c.load, c.save_default, c.reset);
            });
            got
        };
        frame(vec![], 0.0);
        frame(vec![], 0.1);
        let click = |at: egui::Pos2, pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let rects = rects_cell.get();
        for r in rects {
            assert!(r.is_positive(), "the icon buttons are laid out");
        }
        let click_at = |at: egui::Pos2, t: f64| {
            let mut got = frame(vec![egui::Event::PointerMoved(at)], t);
            let mut add = |r: (bool, bool, bool, bool)| {
                got = (got.0 || r.0, got.1 || r.1, got.2 || r.2, got.3 || r.3)
            };
            for (i, pressed) in [true, false].into_iter().enumerate() {
                add(frame(vec![click(at, pressed)], t + 0.05 * (i + 1) as f64));
            }
            add(frame(vec![], t + 0.2));
            got
        };
        // The strip lays out right to left: load, save, star, reset.
        assert_eq!(
            click_at(rects[0].center(), 1.0),
            (false, true, false, false),
            "Load"
        );
        assert_eq!(
            click_at(rects[1].center(), 2.0),
            (true, false, false, false),
            "Save"
        );
        assert_eq!(
            click_at(rects[2].center(), 3.0),
            (false, false, true, false),
            "Save as default"
        );
        assert_eq!(
            click_at(rects[3].center(), 4.0),
            (false, false, false, true),
            "Reset to default"
        );
        // Well left of the strip: the title, which must take no button's click.
        assert_eq!(
            click_at(egui::pos2(rects[3].min.x - 120.0, rects[1].center().y), 5.0),
            (false, false, false, false),
            "the title itself"
        );
    }
}
